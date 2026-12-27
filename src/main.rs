mod crypto;
mod daily_log;
mod decode;
mod proto;

use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, Write};
use std::path::PathBuf;
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use chrono::{DateTime, Local};
use clap::Parser;
use rumqttc::{Client, ConnectionError, Event, MqttOptions, Packet as Mqtt, QoS, Transport};

use crypto::ChannelKey;
use daily_log::DailyLog;
use decode::{BROADCAST, Kind, Packet, decode, node_id};

/// Read, decrypt and print Meshtastic traffic from an MQTT broker.
///
/// With no options this reads the US region of the public Meshtastic broker.
/// It only subscribes; it never publishes to the mesh.
#[derive(Parser)]
#[command(version)]
struct Args {
    #[arg(long, default_value = "mqtt.meshtastic.org")]
    host: String,
    /// Defaults to 1883, or 8883 with --tls
    #[arg(long)]
    port: Option<u16>,
    /// Connect with TLS, using the system's trusted certificates
    #[arg(long)]
    tls: bool,
    // The defaults are the public broker's published, shared login.
    #[arg(long, env = "MQTT_USERNAME", default_value = "meshdev")]
    username: String,
    #[arg(long, env = "MQTT_PASSWORD", default_value = "large4cats", hide_env_values = true)]
    password: String,

    /// Region to read, e.g. US, EU_868, EU_433, ANZ
    #[arg(short, long, default_value = "US")]
    region: String,
    /// Subscribe to this exact topic filter instead of a region (repeatable)
    #[arg(short, long, conflicts_with = "region")]
    topic: Vec<String>,
    /// Extra channel key, as BASE64 or CHANNEL:BASE64 (repeatable).
    /// The default key is always tried.
    #[arg(short, long, value_parser = |s: &str| ChannelKey::parse(s).map_err(|e| format!("{e:#}")))]
    key: Vec<ChannelKey>,

    /// Show only these packet types, comma separated
    #[arg(long = "type", value_enum, value_delimiter = ',')]
    kinds: Vec<Kind>,
    /// Show only packets from this node, e.g. !a1b2c3d4 (repeatable)
    #[arg(short, long, value_parser = parse_node)]
    node: Vec<u32>,
    /// Print one JSON object per line
    #[arg(long)]
    json: bool,
    /// Also show repeats of a packet uploaded by several gateways
    #[arg(long)]
    duplicates: bool,
    /// Also show old messages the broker stored and replays on connecting
    #[arg(long)]
    retained: bool,
    /// Also print messages that are not Meshtastic packets, such as plain
    /// text or JSON. --type and --node do not apply to them.
    #[arg(long)]
    raw: bool,
    /// Also append everything printed, with the date, to one file per day in
    /// this directory. Connection messages are included, to explain any gaps.
    #[arg(long, value_name = "DIR", conflicts_with = "json")]
    log_dir: Option<PathBuf>,
    /// Exit after printing this many packets
    #[arg(long, value_parser = clap::value_parser!(u64).range(1..))]
    count: Option<u64>,
}

fn parse_node(s: &str) -> Result<u32, String> {
    u32::from_str_radix(s.trim_start_matches('!'), 16)
        .map_err(|_| "expected a hex node ID such as !a1b2c3d4".into())
}

/// Remembers recent packets so each one is shown once.
#[derive(Default)]
struct Seen {
    set: HashSet<(u32, u64)>,
    order: VecDeque<(u32, u64)>,
}

impl Seen {
    const CAPACITY: usize = 10_000;

    /// Returns false if the packet was already recorded.
    fn insert(&mut self, key: (u32, u64)) -> bool {
        if !self.set.insert(key) {
            return false;
        }
        self.order.push_back(key);
        if self.order.len() > Self::CAPACITY
            && let Some(old) = self.order.pop_front()
        {
            self.set.remove(&old);
        }
        true
    }
}

/// What makes a packet the same as an earlier one: its sender and ID. Map
/// reports all have ID 0, so those are compared by content instead.
fn identity(p: &Packet) -> Result<(u32, u64)> {
    if p.id != 0 {
        return Ok((p.from, p.id.into()));
    }
    let mut hasher = DefaultHasher::new();
    serde_json::to_string(&p.payload)?.hash(&mut hasher);
    // The top bit keeps hashes apart from real 32-bit IDs.
    Ok((p.from, hasher.finish() | 1 << 63))
}

/// Strangers choose the names and messages, so stop them from sending
/// control sequences to the terminal.
fn printable(s: &str) -> String {
    s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect()
}

fn format_line(p: &Packet, names: &HashMap<u32, String>, now: DateTime<Local>) -> String {
    let name = |n: u32| match names.get(&n) {
        _ if n == BROADCAST => "all".to_owned(),
        Some(name) => format!("{name} ({})", node_id(n)),
        None => node_id(n),
    };
    let mut line = format!(
        "{} {:<12} [{}] {} -> {}: {}",
        now.format("%H:%M:%S"),
        p.payload.kind(),
        p.channel,
        name(p.from),
        name(p.to),
        p.payload,
    );
    if let Some(rssi) = p.rssi {
        line += &format!("  ({rssi}dBm, {:.1}dB)", p.snr);
    }
    if p.retained {
        line += "  (stored)";
    }
    printable(&line)
}

/// Formats a message that is not a mesh packet: as text if it is valid UTF-8,
/// otherwise as hex.
fn format_raw(topic: &str, payload: &[u8], retained: bool, json: bool, now: DateTime<Local>) -> String {
    let (encoding, body) = match std::str::from_utf8(payload) {
        Ok(text) => ("text", text.to_owned()),
        Err(_) => ("hex", payload.iter().map(|b| format!("{b:02x}")).collect()),
    };
    if json {
        return serde_json::json!({
            "type": "raw", "topic": topic, "retained": retained, "encoding": encoding, "payload": body,
        })
        .to_string();
    }
    let stored = if retained { "  (stored)" } else { "" };
    let kind = if encoding == "hex" { "RAW HEX" } else { "RAW" };
    printable(&format!("{} {kind:<12} [{topic}] {body}{stored}", now.format("%H:%M:%S")))
}

/// Reports on the connection: to stderr, and to the log if there is one.
fn status(log: &mut Option<DailyLog>, message: &str) -> Result<()> {
    eprintln!("{message}");
    let now = Local::now();
    match log {
        Some(log) => log.write(now, &printable(&format!("{} {message}", now.format("%H:%M:%S")))),
        None => Ok(()),
    }
}

fn main() -> Result<()> {
    let mut args = Args::parse();
    args.key.push(ChannelKey::default_key());
    let topics = if args.topic.is_empty() {
        vec![format!("msh/{}/#", args.region)]
    } else {
        args.topic.clone()
    };

    let mut log = args.log_dir.as_deref().map(DailyLog::new).transpose()?;

    let port = args.port.unwrap_or(if args.tls { 8883 } else { 1883 });
    // Brokers drop the older of two clients with the same ID, so make it unique.
    let client_id = format!("mesh-reader-{:x}", Local::now().timestamp_micros());
    let mut options = MqttOptions::new(client_id, &args.host, port);
    options.set_credentials(&args.username, &args.password);
    options.set_keep_alive(Duration::from_secs(30));
    options.set_max_packet_size(256 * 1024, 16 * 1024);
    if args.tls {
        options.set_transport(Transport::tls_with_default_config());
    }

    let (client, mut connection) = Client::new(options, 32);
    let mut stdout = io::stdout().lock();
    let mut names: HashMap<u32, String> = HashMap::new();
    let mut seen = Seen::default();
    let mut printed = 0;

    status(&mut log, &format!("Connecting to {}:{port} ...", args.host))?;
    for event in connection.iter() {
        let message = match event {
            Ok(Event::Incoming(Mqtt::ConnAck(_))) => {
                // Subscribing here, not once at startup, also covers reconnects.
                for topic in &topics {
                    client.try_subscribe(topic, QoS::AtMostOnce).context("could not subscribe")?;
                }
                status(&mut log, &format!("Connected. Reading {}", topics.join(", ")))?;
                continue;
            }
            Ok(Event::Incoming(Mqtt::SubAck(ack))) => {
                if ack.return_codes.contains(&rumqttc::SubscribeReasonCode::Failure) {
                    bail!("the broker refused a subscription to {}", topics.join(", "));
                }
                continue;
            }
            Ok(Event::Incoming(Mqtt::Publish(message))) => message,
            Ok(_) => continue,
            Err(ConnectionError::ConnectionRefused(code)) => bail!("the broker refused the connection: {code:?}"),
            Err(e) => {
                status(&mut log, &format!("Connection lost: {e}. Retrying in 5s ..."))?;
                thread::sleep(Duration::from_secs(5));
                continue;
            }
        };

        let now = Local::now();

        // Stored messages can be months old and would look like live traffic,
        // so they are only shown on request.
        let hidden = message.retain && !args.retained;

        // Only the protobuf topics (e = packets, map = map reports) hold mesh
        // packets. Gateways may also publish JSON copies and status messages.
        let is_mesh = message.topic.contains("/2/e/") || message.topic.contains("/2/map/");
        let decoded = if is_mesh { decode(&message.payload, &args.key).ok() } else { None };

        let line = if let Some(mut packet) = decoded {
            // Learn names even from packets that are not shown.
            if let Some(name) = packet.payload.announced_name() {
                names.insert(packet.from, name.to_owned());
            }
            packet.retained = message.retain;
            packet.topic = message.topic;
            if hidden
                || !args.duplicates && !seen.insert(identity(&packet)?)
                || !args.kinds.is_empty() && !args.kinds.contains(&packet.payload.kind())
                || !args.node.is_empty() && !args.node.contains(&packet.from)
            {
                continue;
            }
            if args.json { serde_json::to_string(&packet)? } else { format_line(&packet, &names, now) }
        } else if args.raw && !hidden {
            format_raw(&message.topic, &message.payload, message.retain, args.json, now)
        } else {
            continue;
        };
        if let Some(log) = &mut log {
            log.write(now, &line)?;
        }
        match writeln!(stdout, "{line}") {
            // The reader went away, e.g. `| head`.
            Err(e) if e.kind() == io::ErrorKind::BrokenPipe => return Ok(()),
            result => result?,
        }
        printed += 1;
        if args.count == Some(printed) {
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn args_are_valid() {
        use clap::CommandFactory;
        Args::command().debug_assert();
    }

    #[test]
    fn seen_rejects_repeats_and_stays_bounded() {
        let mut seen = Seen::default();
        assert!(seen.insert((1, 1)));
        assert!(!seen.insert((1, 1)));
        for i in 0..Seen::CAPACITY as u32 {
            seen.insert((2, i.into()));
        }
        assert_eq!(seen.set.len(), Seen::CAPACITY);
        assert!(seen.insert((1, 1)), "oldest entry was evicted");
    }

    #[test]
    fn packets_without_an_id_are_compared_by_content() {
        let packet = |id, text: &str| Packet {
            from: 1,
            to: BROADCAST,
            id,
            channel: String::new(),
            gateway: String::new(),
            topic: String::new(),
            rx_time: None,
            snr: 0.0,
            rssi: None,
            hops: None,
            retained: false,
            payload: decode::Payload::Text { text: text.into() },
        };
        let key = |id, text| identity(&packet(id, text)).unwrap();
        assert_eq!(key(0, "a"), key(0, "a"));
        assert_ne!(key(0, "a"), key(0, "b"));
        assert_eq!(key(7, "a"), key(7, "b"));
    }

    #[test]
    fn raw_messages() {
        let now = Local::now();
        let line = format_raw("a/b", b"temp=21\x1b[2J", false, false, now);
        assert!(line.ends_with("RAW          [a/b] temp=21 [2J"), "{line}");
        assert!(format_raw("a/b", &[0xff, 0x01], true, false, now).ends_with("[a/b] ff01  (stored)"));
        let json: serde_json::Value = serde_json::from_str(&format_raw("a/b", b"{}", false, true, now)).unwrap();
        assert_eq!((&json["encoding"], &json["payload"]), (&"text".into(), &"{}".into()));
    }

    #[test]
    fn control_characters_are_removed() {
        assert_eq!(printable("a\x1b[2Jb\n"), "a [2Jb ");
    }

    #[test]
    fn node_ids() {
        assert_eq!(parse_node("!a1b2c3d4"), Ok(0xa1b2c3d4));
        assert!(parse_node("bob").is_err());
    }
}
