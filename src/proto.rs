//! The subset of the Meshtastic protobuf schema this app reads, written by
//! hand so that building does not need `protoc`. Unknown fields are skipped.
//! Source: https://github.com/meshtastic/protobufs

use prost::{Message, Oneof};

#[derive(Clone, PartialEq, Message)]
pub struct ServiceEnvelope {
    #[prost(message, optional, tag = "1")]
    pub packet: Option<MeshPacket>,
    #[prost(string, tag = "2")]
    pub channel_id: String,
    #[prost(string, tag = "3")]
    pub gateway_id: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct MeshPacket {
    #[prost(fixed32, tag = "1")]
    pub from: u32,
    #[prost(fixed32, tag = "2")]
    pub to: u32,
    /// For encrypted packets this is the channel hash, not an index.
    #[prost(uint32, tag = "3")]
    pub channel: u32,
    #[prost(oneof = "PacketBody", tags = "4, 5")]
    pub body: Option<PacketBody>,
    #[prost(fixed32, tag = "6")]
    pub id: u32,
    #[prost(fixed32, optional, tag = "7")]
    pub rx_time: Option<u32>,
    #[prost(float, tag = "8")]
    pub rx_snr: f32,
    #[prost(uint32, tag = "9")]
    pub hop_limit: u32,
    #[prost(int32, optional, tag = "12")]
    pub rx_rssi: Option<i32>,
    #[prost(uint32, tag = "15")]
    pub hop_start: u32,
    #[prost(bool, tag = "17")]
    pub pki_encrypted: bool,
}

#[derive(Clone, PartialEq, Oneof)]
pub enum PacketBody {
    #[prost(message, tag = "4")]
    Decoded(Data),
    #[prost(bytes, tag = "5")]
    Encrypted(Vec<u8>),
}

#[derive(Clone, PartialEq, Message)]
pub struct Data {
    #[prost(int32, tag = "1")]
    pub portnum: i32,
    #[prost(bytes = "vec", tag = "2")]
    pub payload: Vec<u8>,
    #[prost(fixed32, tag = "6")]
    pub request_id: u32,
    #[prost(fixed32, tag = "7")]
    pub reply_id: u32,
}

#[derive(Clone, PartialEq, Message)]
pub struct Position {
    #[prost(sfixed32, optional, tag = "1")]
    pub latitude_i: Option<i32>,
    #[prost(sfixed32, optional, tag = "2")]
    pub longitude_i: Option<i32>,
    #[prost(int32, optional, tag = "3")]
    pub altitude: Option<i32>,
    #[prost(uint32, optional, tag = "15")]
    pub ground_speed: Option<u32>,
    #[prost(uint32, tag = "19")]
    pub sats_in_view: u32,
    #[prost(uint32, tag = "23")]
    pub precision_bits: u32,
}

#[derive(Clone, PartialEq, Message)]
pub struct User {
    #[prost(string, tag = "1")]
    pub id: String,
    #[prost(string, tag = "2")]
    pub long_name: String,
    #[prost(string, tag = "3")]
    pub short_name: String,
    #[prost(int32, tag = "5")]
    pub hw_model: i32,
    #[prost(int32, tag = "7")]
    pub role: i32,
}

#[derive(Clone, PartialEq, Message)]
pub struct Waypoint {
    #[prost(uint32, tag = "1")]
    pub id: u32,
    #[prost(sfixed32, optional, tag = "2")]
    pub latitude_i: Option<i32>,
    #[prost(sfixed32, optional, tag = "3")]
    pub longitude_i: Option<i32>,
    #[prost(string, tag = "6")]
    pub name: String,
    #[prost(string, tag = "7")]
    pub description: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct NeighborInfo {
    #[prost(uint32, tag = "1")]
    pub node_id: u32,
    #[prost(message, repeated, tag = "4")]
    pub neighbors: Vec<Neighbor>,
}

#[derive(Clone, PartialEq, Message)]
pub struct Neighbor {
    #[prost(uint32, tag = "1")]
    pub node_id: u32,
    #[prost(float, tag = "2")]
    pub snr: f32,
}

#[derive(Clone, PartialEq, Message)]
pub struct RouteDiscovery {
    #[prost(fixed32, repeated, tag = "1")]
    pub route: Vec<u32>,
    #[prost(fixed32, repeated, tag = "3")]
    pub route_back: Vec<u32>,
}

#[derive(Clone, PartialEq, Message)]
pub struct Routing {
    #[prost(oneof = "RoutingVariant", tags = "1, 2, 3")]
    pub variant: Option<RoutingVariant>,
}

#[derive(Clone, PartialEq, Oneof)]
pub enum RoutingVariant {
    #[prost(message, tag = "1")]
    RouteRequest(RouteDiscovery),
    #[prost(message, tag = "2")]
    RouteReply(RouteDiscovery),
    #[prost(int32, tag = "3")]
    ErrorReason(i32),
}

#[derive(Clone, PartialEq, Message)]
pub struct Telemetry {
    #[prost(oneof = "TelemetryVariant", tags = "2, 3")]
    pub variant: Option<TelemetryVariant>,
}

#[derive(Clone, PartialEq, Oneof)]
pub enum TelemetryVariant {
    #[prost(message, tag = "2")]
    Device(DeviceMetrics),
    #[prost(message, tag = "3")]
    Environment(EnvironmentMetrics),
}

#[derive(Clone, PartialEq, Message, serde::Serialize)]
pub struct DeviceMetrics {
    #[prost(uint32, optional, tag = "1")]
    pub battery_level: Option<u32>,
    #[prost(float, optional, tag = "2")]
    pub voltage: Option<f32>,
    #[prost(float, optional, tag = "3")]
    pub channel_utilization: Option<f32>,
    #[prost(float, optional, tag = "4")]
    pub air_util_tx: Option<f32>,
    #[prost(uint32, optional, tag = "5")]
    pub uptime_seconds: Option<u32>,
}

#[derive(Clone, PartialEq, Message, serde::Serialize)]
pub struct EnvironmentMetrics {
    #[prost(float, optional, tag = "1")]
    pub temperature: Option<f32>,
    #[prost(float, optional, tag = "2")]
    pub relative_humidity: Option<f32>,
    #[prost(float, optional, tag = "3")]
    pub barometric_pressure: Option<f32>,
    #[prost(uint32, optional, tag = "13")]
    pub wind_direction: Option<u32>,
    #[prost(float, optional, tag = "14")]
    pub wind_speed: Option<f32>,
}

#[derive(Clone, PartialEq, Message)]
pub struct MapReport {
    #[prost(string, tag = "1")]
    pub long_name: String,
    #[prost(string, tag = "2")]
    pub short_name: String,
    #[prost(string, tag = "5")]
    pub firmware_version: String,
    #[prost(sfixed32, tag = "9")]
    pub latitude_i: i32,
    #[prost(sfixed32, tag = "10")]
    pub longitude_i: i32,
    #[prost(int32, tag = "11")]
    pub altitude: i32,
    #[prost(uint32, tag = "13")]
    pub num_online_local_nodes: u32,
}
