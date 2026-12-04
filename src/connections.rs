//! Controller connection snapshots and per-frame calculations.

use std::collections::HashMap;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

mod table;

pub use table::{ConnectionRow, ConnectionTable, VisibleConnections};

use crate::wire::{lenient_timestamp, null_as_default, serialize_timestamp};

/// One `/connections` frame, also the reply of `GET /connections`: the
/// totals since the kernel started and the connections open right now.
///
/// Only what the stat cards, the connections table and its detail popup
/// show is read.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ConnectionSnapshot {
    pub upload_total: u64,
    pub download_total: u64,
    /// mihomo sends `null` rather than `[]` when nothing is open.
    #[serde(deserialize_with = "null_as_default")]
    pub connections: Vec<Connection>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct Connection {
    pub id: String,
    pub metadata: Metadata,
    /// Bytes sent so far, over the connection's whole life.
    pub upload: u64,
    /// Bytes received so far, over the connection's whole life.
    pub download: u64,
    /// When the connection opened. `None` when the kernel's timestamp is
    /// missing or unreadable: one odd value must not cost the whole frame.
    #[serde(
        deserialize_with = "lenient_timestamp",
        serialize_with = "serialize_timestamp"
    )]
    pub start: Option<Timestamp>,
    /// The route, innermost first: `[Node 1, Auto, Proxy]`.
    #[serde(deserialize_with = "null_as_default")]
    pub chains: Vec<String>,
    /// The type of the rule that matched, without its payload.
    pub rule: String,
    /// What the rule matched on (`example.com` for a domain suffix rule);
    /// empty for rules without one, such as `Match`.
    #[serde(rename = "rulePayload")]
    pub rule_payload: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct Metadata {
    /// `tcp` or `udp`.
    pub network: String,
    /// The name the client asked for; empty when it connected by address.
    pub host: String,
    #[serde(rename = "destinationIP")]
    pub destination_ip: String,
    /// A string in both mihomo and original Clash, as are the other ports.
    #[serde(rename = "destinationPort")]
    pub destination_port: String,
    #[serde(rename = "sourceIP")]
    pub source_ip: String,
    #[serde(rename = "sourcePort")]
    pub source_port: String,
    /// How it came in: `HTTPS`, `Socks5`, `Tun` …
    #[serde(rename = "type")]
    pub kind: String,
    /// The local process that opened it. mihomo only, and only when it can
    /// tell; empty otherwise.
    pub process: String,
    /// Where that process's executable lives; empty along with `process`.
    #[serde(rename = "processPath")]
    pub process_path: String,
}

/// What a connection had transferred in total, as of one frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Totals {
    pub upload: u64,
    pub download: u64,
}

/// The totals of every connection in the last frame, by connection id: what
/// the next frame is measured against.
pub type Baseline = HashMap<String, Totals>;

/// Bytes per frame of one connection, which is bytes per second at the
/// kernel's default of one frame a second.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rate {
    pub up: u64,
    pub down: u64,
}

/// What the stat cards keep of a [`ConnectionSnapshot`] frame: counts, not the
/// connections themselves.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ConnectionStats {
    pub upload_total: u64,
    pub download_total: u64,
    /// Open connections, whatever their network.
    pub active: u64,
    pub tcp: u64,
    pub udp: u64,
}

impl ConnectionSnapshot {
    #[must_use]
    pub fn stats(&self) -> ConnectionStats {
        let mut stats = ConnectionStats {
            upload_total: self.upload_total,
            download_total: self.download_total,
            ..ConnectionStats::default()
        };
        for connection in &self.connections {
            stats.active += 1;
            let network = &connection.metadata.network;
            if network.eq_ignore_ascii_case("tcp") {
                stats.tcp += 1;
            } else if network.eq_ignore_ascii_case("udp") {
                stats.udp += 1;
            }
        }
        stats
    }

    /// What each connection of this frame moved since `previous`, and the
    /// baseline for the frame after this one. Pure: the caller owns the state.
    ///
    /// The rates come in the order of `self.connections`:
    /// - in both frames: this frame's totals minus the last one's (0 when the
    ///   total shrank, which a live connection never does);
    /// - new in this frame: `None`, there is nothing to compare with.
    ///
    /// A connection that went away is in neither the rates nor the new
    /// baseline, so the baseline never outgrows the open connections.
    #[must_use]
    pub fn rates(&self, previous: &Baseline) -> (Vec<Option<Rate>>, Baseline) {
        let mut baseline = Baseline::with_capacity(self.connections.len());
        let rates = self
            .connections
            .iter()
            .map(|connection| {
                baseline.insert(
                    connection.id.clone(),
                    Totals {
                        upload: connection.upload,
                        download: connection.download,
                    },
                );
                previous.get(&connection.id).map(|before| Rate {
                    up: connection.upload.saturating_sub(before.upload),
                    down: connection.download.saturating_sub(before.download),
                })
            })
            .collect();
        (rates, baseline)
    }
}
