//! Real-time notifications (spec/SYNC.md, "Real-time notifications"): one broadcast channel per
//! account with connected devices. A write publishes the account's new seq together with the
//! device that wrote it; each WebSocket forwards it unless it belongs to that device. Across
//! several server instances this would go through PostgreSQL LISTEN/NOTIFY instead.

use std::collections::HashMap;
use std::sync::Mutex;

use tokio::sync::broadcast;

#[derive(Clone, Debug)]
pub struct SeqEvent {
    pub seq: i64,
    pub origin_device: String,
}

#[derive(Default)]
pub struct Hub {
    accounts: Mutex<HashMap<String, broadcast::Sender<SeqEvent>>>,
}

impl Hub {
    pub fn subscribe(&self, account_id: &str) -> broadcast::Receiver<SeqEvent> {
        let mut accounts = self.accounts.lock().unwrap_or_else(|p| p.into_inner());
        accounts
            .entry(account_id.to_owned())
            .or_insert_with(|| broadcast::channel(16).0)
            .subscribe()
    }

    pub fn publish(&self, account_id: &str, seq: i64, origin_device: &str) {
        let mut accounts = self.accounts.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(sender) = accounts.get(account_id) {
            let event = SeqEvent {
                seq,
                origin_device: origin_device.to_owned(),
            };
            if sender.send(event).is_err() {
                // Nobody listens any more.
                accounts.remove(account_id);
            }
        }
    }
}
