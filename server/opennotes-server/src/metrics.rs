//! `/metrics` in the Prometheus text format, without a metrics library: request counters by
//! status, the number of open WebSockets and storage totals.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::sync::Mutex;
use std::sync::atomic::{AtomicI64, Ordering};

use crate::storage::Stats;

#[derive(Default)]
pub struct Metrics {
    responses: Mutex<BTreeMap<u16, u64>>,
    pub websockets: AtomicI64,
}

impl Metrics {
    pub fn count_response(&self, status: u16) {
        *self
            .responses
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .entry(status)
            .or_default() += 1;
    }

    pub fn render(&self, stats: &Stats) -> String {
        let mut out = String::new();
        let mut gauge = |name: &str, help: &str, value: i64| {
            let _ = writeln!(
                out,
                "# HELP {name} {help}\n# TYPE {name} gauge\n{name} {value}"
            );
        };
        gauge("opennotes_accounts", "Registered accounts.", stats.accounts);
        gauge("opennotes_devices", "Logged-in devices.", stats.devices);
        gauge(
            "opennotes_records",
            "Stored record envelopes.",
            stats.records,
        );
        gauge(
            "opennotes_record_bytes",
            "Ciphertext bytes of stored envelopes.",
            stats.record_bytes,
        );
        gauge("opennotes_blobs", "Stored attachment blobs.", stats.blobs);
        gauge(
            "opennotes_blob_bytes",
            "Bytes of stored attachment blobs.",
            stats.blob_bytes,
        );
        gauge(
            "opennotes_websockets",
            "Open notification WebSockets.",
            self.websockets.load(Ordering::Relaxed),
        );
        let _ = writeln!(
            out,
            "# HELP opennotes_http_responses_total HTTP responses by status.\n# TYPE opennotes_http_responses_total counter"
        );
        for (status, count) in self
            .responses
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
        {
            let _ = writeln!(
                out,
                "opennotes_http_responses_total{{status=\"{status}\"}} {count}"
            );
        }
        out
    }
}
