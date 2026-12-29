# meshtastic-reader

Reads Meshtastic traffic from an MQTT broker, decrypts what it has keys for, and
prints it as text or JSON. It only subscribes; it never publishes to the mesh.

## Run

```bash
cargo run --release
```

With no options it reads the US region of the public broker,
`mqtt.meshtastic.org`, using that broker's published shared login.

Put options after `--`:

```bash
cargo run --release -- --region EU_868 --type text,position
```

| Option | Purpose |
| --- | --- |
| `--region EU_868` | Region to read (default `US`) |
| `--topic 'msh/US/CA/#'` | Exact topic filter instead of a region; repeatable |
| `--type text,nodeinfo` | Show only these packet types |
| `--node '!a1b2c3d4'` | Show only packets sent by this node; repeatable |
| `--key 'Home:BASE64KEY'` | Key for a private channel; repeatable |
| `--json` | One JSON object per line, including the MQTT topic |
| `--raw` | Also print messages that are not Meshtastic packets, such as text or JSON |
| `--log-dir logs` | Also save the output, with dates, to one file per day in `logs`; not with `--json` |
| `--retained` | Include old messages the broker has stored |
| `--duplicates` | Include repeats uploaded by several gateways |
| `--count 10` | Exit after 10 packets |
| `--host`, `--port`, `--tls` | Use another broker, or TLS (port 8883) |

For a broker of your own, set `MQTT_USERNAME` and `MQTT_PASSWORD` in the
environment, which keeps the password out of your shell history.

`cargo run --release -- --help` lists everything.

## Logging

```bash
cargo run --release -- --region EU_868 --raw --log-dir logs
```

This adds to `logs/meshtastic-2026-12-27.log`, and starts a new file at midnight,
local time. Lost connections are recorded too. If a log cannot be written, for
example because the disk is full, the program stops with an error.

To run it all the time on a Raspberry Pi, see [pi/README.md](pi/README.md).

## What can be read

- Channels using the default key (`AQ==`) are decrypted automatically.
- Private channels show as `ENCRYPTED` unless you pass their key.
- Direct messages (`PKI`) are encrypted to the recipient and cannot be read.

Text, position, node info, device and environment telemetry, waypoints,
neighbor info, traceroutes, routing and map reports are decoded. Anything else
appears as `OTHER` with its port number.

## Code

- `src/main.rs`: options, MQTT connection, filtering, output
- `src/daily_log.rs`: dated log files
- `src/decode.rs`: packets to readable types
- `src/crypto.rs`: channel keys and AES-CTR
- `src/proto.rs`: the parts of the Meshtastic protobuf schema in use
- `pi/`: Raspberry Pi logging server: installer, services and node watcher

## License

[MIT](LICENSE)
