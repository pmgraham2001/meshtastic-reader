//! Turns raw MQTT payloads into readable, serializable packets.

use std::fmt;

use anyhow::{Context, Result};
use prost::Message;
use serde::Serialize;

use crate::crypto::ChannelKey;
use crate::proto::*;

pub const BROADCAST: u32 = u32::MAX;

#[derive(Debug, Serialize)]
pub struct Packet {
    #[serde(serialize_with = "ser_id")]
    pub from: u32,
    #[serde(serialize_with = "ser_id")]
    pub to: u32,
    pub id: u32,
    pub channel: String,
    pub gateway: String,
    /// MQTT topic it arrived on; set by the caller.
    pub topic: String,
    pub rx_time: Option<u32>,
    pub snr: f32,
    pub rssi: Option<i32>,
    /// Hops travelled before reaching the gateway, when the sender reports it.
    pub hops: Option<u32>,
    /// Replayed from the broker's storage rather than received live.
    pub retained: bool,
    #[serde(flatten)]
    pub payload: Payload,
}

#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Payload {
    Text { text: String },
    Position { latitude: f64, longitude: f64, altitude: Option<i32>, ground_speed: Option<u32>, satellites: u32, precision_bits: u32 },
    NodeInfo { long_name: String, short_name: String, hw_model: i32, role: i32 },
    DeviceTelemetry(DeviceMetrics),
    EnvironmentTelemetry(EnvironmentMetrics),
    Waypoint { waypoint_id: u32, name: String, description: String, latitude: Option<f64>, longitude: Option<f64> },
    NeighborInfo { neighbors: Vec<NeighborEntry> },
    Traceroute { route: Vec<String>, route_back: Vec<String> },
    Routing { request_id: u32, error: i32 },
    MapReport { long_name: String, short_name: String, firmware: String, latitude: f64, longitude: f64, altitude: i32, online_nodes: u32 },
    /// Decrypted, but not a type this app knows how to read.
    Other { port: i32, bytes: usize },
    /// No matching key.
    Encrypted { bytes: usize, pki: bool },
}

#[derive(Debug, Serialize)]
pub struct NeighborEntry {
    pub node: String,
    pub snr: f32,
}

pub fn node_id(n: u32) -> String {
    format!("!{n:08x}")
}

fn ser_id<S: serde::Serializer>(n: &u32, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&node_id(*n))
}

fn degrees(i: i32) -> f64 {
    f64::from(i) / 1e7
}

pub fn decode(raw: &[u8], keys: &[ChannelKey]) -> Result<Packet> {
    let env = ServiceEnvelope::decode(raw).context("not a ServiceEnvelope")?;
    let p = env.packet.context("envelope has no packet")?;

    let payload = match &p.body {
        Some(PacketBody::Decoded(data)) => read_data(data),
        Some(PacketBody::Encrypted(bytes)) => keys
            .iter()
            .filter(|_| !p.pki_encrypted)
            .filter_map(|k| k.decrypt(&env.channel_id, p.channel, p.from, p.id, bytes))
            .filter_map(|plain| Data::decode(plain.as_slice()).ok())
            // Port 0 is never sent, so it means the key was wrong.
            .find(|data| data.portnum != 0)
            .map(|data| read_data(&data))
            .unwrap_or(Payload::Encrypted {
                bytes: bytes.len(),
                pki: p.pki_encrypted || env.channel_id == "PKI",
            }),
        None => anyhow::bail!("packet has no body"),
    };

    Ok(Packet {
        from: p.from,
        to: p.to,
        id: p.id,
        channel: env.channel_id,
        gateway: env.gateway_id,
        topic: String::new(),
        rx_time: p.rx_time.filter(|t| *t != 0),
        snr: p.rx_snr,
        rssi: p.rx_rssi.filter(|r| *r != 0),
        hops: (p.hop_start != 0).then(|| p.hop_start.saturating_sub(p.hop_limit)),
        retained: false, // known only from the MQTT message; set by the caller
        payload,
    })
}

fn read_data(data: &Data) -> Payload {
    read_known(data).unwrap_or(Payload::Other { port: data.portnum, bytes: data.payload.len() })
}

/// `None` if the port is unknown or its payload does not parse.
fn read_known(data: &Data) -> Option<Payload> {
    let b = data.payload.as_slice();
    let ids = |v: Vec<u32>| v.into_iter().map(node_id).collect();
    Some(match data.portnum {
        1 => Payload::Text { text: String::from_utf8_lossy(b).into_owned() },
        3 => {
            let p = Position::decode(b).ok()?;
            Payload::Position {
                latitude: degrees(p.latitude_i?),
                longitude: degrees(p.longitude_i?),
                altitude: p.altitude,
                ground_speed: p.ground_speed,
                satellites: p.sats_in_view,
                precision_bits: p.precision_bits,
            }
        }
        4 => {
            let u = User::decode(b).ok()?;
            Payload::NodeInfo { long_name: u.long_name, short_name: u.short_name, hw_model: u.hw_model, role: u.role }
        }
        5 => match Routing::decode(b).ok()?.variant {
            Some(RoutingVariant::RouteRequest(r) | RoutingVariant::RouteReply(r)) => {
                Payload::Traceroute { route: ids(r.route), route_back: ids(r.route_back) }
            }
            Some(RoutingVariant::ErrorReason(error)) => Payload::Routing { request_id: data.request_id, error },
            None => Payload::Routing { request_id: data.request_id, error: 0 },
        },
        8 => {
            let w = Waypoint::decode(b).ok()?;
            Payload::Waypoint {
                waypoint_id: w.id,
                name: w.name,
                description: w.description,
                latitude: w.latitude_i.map(degrees),
                longitude: w.longitude_i.map(degrees),
            }
        }
        67 => match Telemetry::decode(b).ok()?.variant? {
            TelemetryVariant::Device(m) => Payload::DeviceTelemetry(m),
            TelemetryVariant::Environment(m) => Payload::EnvironmentTelemetry(m),
        },
        70 => {
            let r = RouteDiscovery::decode(b).ok()?;
            Payload::Traceroute { route: ids(r.route), route_back: ids(r.route_back) }
        }
        71 => Payload::NeighborInfo {
            neighbors: NeighborInfo::decode(b).ok()?.neighbors.into_iter()
                .map(|n| NeighborEntry { node: node_id(n.node_id), snr: n.snr })
                .collect(),
        },
        73 => {
            let m = MapReport::decode(b).ok()?;
            Payload::MapReport {
                long_name: m.long_name,
                short_name: m.short_name,
                firmware: m.firmware_version,
                latitude: degrees(m.latitude_i),
                longitude: degrees(m.longitude_i),
                altitude: m.altitude,
                online_nodes: m.num_online_local_nodes,
            }
        }
        _ => return None,
    })
}

impl Payload {
    pub fn kind(&self) -> Kind {
        match self {
            Self::Text { .. } => Kind::Text,
            Self::Position { .. } => Kind::Position,
            Self::NodeInfo { .. } => Kind::NodeInfo,
            Self::DeviceTelemetry(_) | Self::EnvironmentTelemetry(_) => Kind::Telemetry,
            Self::Waypoint { .. } => Kind::Waypoint,
            Self::NeighborInfo { .. } => Kind::NeighborInfo,
            Self::Traceroute { .. } => Kind::Traceroute,
            Self::Routing { .. } => Kind::Routing,
            Self::MapReport { .. } => Kind::MapReport,
            Self::Other { .. } => Kind::Other,
            Self::Encrypted { .. } => Kind::Encrypted,
        }
    }

    /// The sender's long name, when this packet announces it.
    pub fn announced_name(&self) -> Option<&str> {
        match self {
            Self::NodeInfo { long_name, .. } | Self::MapReport { long_name, .. } if !long_name.is_empty() => Some(long_name),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum Kind {
    Text,
    Position,
    #[value(name = "nodeinfo")]
    NodeInfo,
    Telemetry,
    Waypoint,
    #[value(name = "neighborinfo")]
    NeighborInfo,
    Traceroute,
    Routing,
    #[value(name = "mapreport")]
    MapReport,
    Other,
    Encrypted,
}

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        // `pad` honours width, so columns line up.
        f.pad(&format!("{self:?}").to_uppercase())
    }
}

impl fmt::Display for Payload {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let mut parts: Vec<String> = Vec::new();
        macro_rules! opt {
            ($value:expr, $($fmt:tt)+) => { if let Some(v) = $value { parts.push(format!($($fmt)+, v)); } };
        }
        match self {
            Self::Text { text } => parts.push(format!("\"{text}\"")),
            Self::Position { latitude, longitude, altitude, ground_speed, satellites, .. } => {
                parts.push(format!("{latitude:.5}, {longitude:.5}"));
                opt!(altitude, "alt {}m");
                opt!(ground_speed.filter(|s| *s > 0), "speed {}m/s");
                opt!(Some(satellites).filter(|s| **s > 0), "{} sats");
            }
            Self::NodeInfo { long_name, short_name, hw_model, .. } => {
                parts.push(format!("{long_name} [{short_name}] hw {hw_model}"));
            }
            Self::DeviceTelemetry(m) => {
                match m.battery_level {
                    // The firmware reports >100 when on external power.
                    Some(b) if b > 100 => parts.push("powered".into()),
                    b => opt!(b, "battery {}%"),
                }
                opt!(m.voltage, "{:.2}V");
                opt!(m.channel_utilization, "channel {:.1}%");
                opt!(m.air_util_tx, "tx {:.1}%");
                opt!(m.uptime_seconds.map(|s| s / 3600), "up {}h");
            }
            Self::EnvironmentTelemetry(m) => {
                opt!(m.temperature, "{:.1}°C");
                opt!(m.relative_humidity, "{:.0}% RH");
                opt!(m.barometric_pressure, "{:.1}hPa");
                opt!(m.wind_speed, "wind {:.1}m/s");
                opt!(m.wind_direction, "from {}°");
            }
            Self::Waypoint { name, description, latitude, longitude, .. } => {
                parts.push(format!("{name} {description}").trim().to_owned());
                if let (Some(lat), Some(lon)) = (latitude, longitude) {
                    parts.push(format!("{lat:.5}, {lon:.5}"));
                }
            }
            Self::NeighborInfo { neighbors } => {
                parts.push(format!("{} neighbors", neighbors.len()));
                parts.extend(neighbors.iter().map(|n| format!("{} ({:.1}dB)", n.node, n.snr)));
            }
            Self::Traceroute { route, route_back } => {
                let show = |r: &[String]| if r.is_empty() { "direct".to_owned() } else { r.join(" > ") };
                parts.push(format!("via {}", show(route)));
                if !route_back.is_empty() {
                    parts.push(format!("back via {}", show(route_back)));
                }
            }
            Self::Routing { error: 0, request_id } => parts.push(format!("ack for {request_id:08x}")),
            Self::Routing { error, request_id } => parts.push(format!("error {error} for {request_id:08x}")),
            Self::MapReport { long_name, firmware, latitude, longitude, online_nodes, .. } => {
                parts.push(format!("{long_name} fw {firmware}"));
                parts.push(format!("{latitude:.5}, {longitude:.5}"));
                parts.push(format!("{online_nodes} nodes online"));
            }
            Self::Other { port, bytes } => parts.push(format!("port {port}, {bytes} bytes")),
            Self::Encrypted { bytes, pki } => {
                parts.push(format!("{bytes} bytes{}", if *pki { " (direct message)" } else { "" }));
            }
        }
        f.write_str(&parts.join(" | "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::{default_hash, encrypt_default};

    fn envelope(channel: &str, body: PacketBody) -> Vec<u8> {
        ServiceEnvelope {
            packet: Some(MeshPacket {
                from: 0x1234abcd,
                to: BROADCAST,
                channel: default_hash(channel),
                body: Some(body),
                id: 42,
                hop_start: 3,
                hop_limit: 1,
                ..Default::default()
            }),
            channel_id: channel.into(),
            gateway_id: "!00000001".into(),
        }
        .encode_to_vec()
    }

    fn data(portnum: i32, payload: Vec<u8>) -> Data {
        Data { portnum, payload, ..Default::default() }
    }

    #[test]
    fn decrypts_text() {
        let plain = data(1, b"hello mesh".to_vec()).encode_to_vec();
        let raw = envelope("LongFast", PacketBody::Encrypted(encrypt_default(0x1234abcd, 42, &plain)));
        let p = decode(&raw, &[ChannelKey::default_key()]).unwrap();
        assert!(matches!(&p.payload, Payload::Text { text } if text == "hello mesh"));
        assert_eq!(p.hops, Some(2));
        let json = serde_json::to_value(&p).unwrap();
        assert_eq!(json["from"], "!1234abcd");
        assert_eq!(json["type"], "text");
    }

    #[test]
    fn no_key_stays_encrypted() {
        let p = decode(&envelope("LongFast", PacketBody::Encrypted(vec![1, 2, 3])), &[]).unwrap();
        assert_eq!(p.payload.kind(), Kind::Encrypted);
    }

    #[test]
    fn reads_plain_position() {
        let pos = Position { latitude_i: Some(515_000_000), longitude_i: Some(-1_250_000), ..Default::default() };
        let p = decode(&envelope("LongFast", PacketBody::Decoded(data(3, pos.encode_to_vec()))), &[]).unwrap();
        assert!(matches!(p.payload, Payload::Position { latitude, longitude, .. } if latitude == 51.5 && longitude == -0.125));
    }

    #[test]
    fn malformed_input_does_not_panic() {
        assert!(decode(b"garbage", &[]).is_err());
        assert!(decode(b"", &[]).is_err());
        let p = decode(&envelope("LongFast", PacketBody::Decoded(data(3, vec![0xff]))), &[]).unwrap();
        assert_eq!(p.payload.kind(), Kind::Other);
    }
}
