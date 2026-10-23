//! Real-time notifications (spec/SYNC.md, "Real-time notifications"): one broadcast channel per
//! account with connected devices. A write publishes the account's new seq together with the
//! device that wrote it; each WebSocket forwards it unless it belongs to that device. Across
//! several server instances this would go through PostgreSQL LISTEN/NOTIFY instead.

use std::collections::HashMap;
use std::sync::Mutex;

use tokio::sync::broadcast;

#[derive(Clone, Debug)]
pub enum HubEvent {
    /// A write moved the account to `seq`; not sent back to the device that wrote.
    Seq { seq: i64, origin_device: String },
    /// Devices, the administrator role or the key changed; sent to every device.
    Account,
}

#[derive(Default)]
pub struct Hub {
    accounts: Mutex<HashMap<String, broadcast::Sender<HubEvent>>>,
}

impl Hub {
    pub fn subscribe(&self, account_id: &str) -> broadcast::Receiver<HubEvent> {
        let mut accounts = self.accounts.lock().unwrap_or_else(|p| p.into_inner());
        accounts
            .entry(account_id.to_owned())
            .or_insert_with(|| broadcast::channel(16).0)
            .subscribe()
    }

    pub fn publish(&self, account_id: &str, seq: i64, origin_device: &str) {
        self.send(
            account_id,
            HubEvent::Seq {
                seq,
                origin_device: origin_device.to_owned(),
            },
        );
    }

    /// Tells every connected device of the account that its devices or keys changed.
    pub fn account_changed(&self, account_id: &str) {
        self.send(account_id, HubEvent::Account);
    }

    fn send(&self, account_id: &str, event: HubEvent) {
        let mut accounts = self.accounts.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(sender) = accounts.get(account_id) {
            if sender.send(event).is_err() {
                // Nobody listens any more.
                accounts.remove(account_id);
            }
        }
    }
}
