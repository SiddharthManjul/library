//! Delivers notifications to connected devices and disconnects revoked ones. One live connection per
//! device: a new connection replaces the old one.

use std::{
    collections::HashMap,
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

use library_core::DeviceId;
use tokio::sync::mpsc;

/// What the gateway sends down a socket besides responses.
#[derive(Debug, Clone, PartialEq)]
pub enum Push {
    /// A notification such as `sync.delta` or `scope.revoked`.
    Notify {
        name: String,
        payload: serde_json::Value,
    },
    /// Close the connection, for example after the device was revoked.
    Disconnect,
}

struct Entry {
    generation: u64,
    tx: mpsc::Sender<Push>,
}

#[derive(Default)]
pub struct Hub {
    next: AtomicU64,
    devices: Mutex<HashMap<DeviceId, Entry>>,
}

impl Hub {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a device. Returns its inbox and a generation number to unregister with.
    /// Any earlier connection of the same device is told to leave.
    pub fn register(&self, device: DeviceId) -> (mpsc::Receiver<Push>, u64) {
        let (tx, rx) = mpsc::channel(256);
        let mut entries = self
            .devices
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let generation = self.next.fetch_add(1, Ordering::Relaxed) + 1;
        if let Some(old) = entries.insert(device, Entry { generation, tx }) {
            let _ = old.tx.try_send(Push::Disconnect);
        }
        (rx, generation)
    }

    /// Removes the registration only if it is still the caller's. A newer connection that replaced it stays.
    pub fn unregister(&self, device: DeviceId, generation: u64) {
        if let Ok(mut m) = self.devices.lock()
            && m.get(&device).is_some_and(|e| e.generation == generation)
        {
            m.remove(&device);
        }
    }

    pub(crate) fn is_current(&self, device: DeviceId, generation: u64) -> bool {
        self.devices
            .lock()
            .is_ok_and(|m| m.get(&device).is_some_and(|e| e.generation == generation))
    }

    fn sender(&self, device: DeviceId, generation: Option<u64>) -> Option<mpsc::Sender<Push>> {
        self.devices.lock().ok().and_then(|m| {
            let entry = m.get(&device)?;
            generation
                .is_none_or(|g| g == entry.generation)
                .then(|| entry.tx.clone())
        })
    }

    /// Returns false when the device is not connected or its inbox is full (the client will resync).
    pub fn notify(&self, device: DeviceId, name: &str, payload: serde_json::Value) -> bool {
        self.enqueue(device, None, name, payload)
    }

    pub fn notify_generation(
        &self,
        device: DeviceId,
        generation: u64,
        name: &str,
        payload: serde_json::Value,
    ) -> bool {
        self.enqueue(device, Some(generation), name, payload)
    }

    fn enqueue(
        &self,
        device: DeviceId,
        generation: Option<u64>,
        name: &str,
        payload: serde_json::Value,
    ) -> bool {
        self.sender(device, generation).is_some_and(|tx| {
            tx.try_send(Push::Notify {
                name: name.to_string(),
                payload,
            })
            .is_ok()
        })
    }

    pub fn disconnect(&self, device: DeviceId) -> bool {
        self.disconnect_generation(device, None)
    }

    pub(crate) fn disconnect_generation(&self, device: DeviceId, generation: Option<u64>) -> bool {
        let Ok(mut entries) = self.devices.lock() else {
            return false;
        };
        if entries
            .get(&device)
            .is_some_and(|e| generation.is_none_or(|g| g == e.generation))
            && let Some(old) = entries.remove(&device)
        {
            // Removing ownership invalidates queued work even when this queue is full.
            let _ = old.tx.try_send(Push::Disconnect);
            return true;
        }
        false
    }

    pub fn connected(&self) -> usize {
        self.devices.lock().map_or(0, |m| m.len())
    }
}

impl library_core::PushSink for Hub {
    fn push(&self, device: library_core::DeviceId, name: &str, payload: serde_json::Value) -> bool {
        self.notify(device, name, payload)
    }

    fn push_to(
        &self,
        device: DeviceId,
        generation: u64,
        name: &str,
        payload: serde_json::Value,
    ) -> bool {
        self.notify_generation(device, generation, name, payload)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn replacing_a_full_inbox_invalidates_only_the_old_connection() {
        let hub = Hub::new();
        let device = DeviceId::new();
        let (_old_inbox, old) = hub.register(device);
        while hub.notify_generation(device, old, "ping", json!({})) {}
        let (mut inbox, new) = hub.register(device);
        hub.unregister(device, old);
        assert!(!hub.disconnect_generation(device, Some(old)));
        assert!(!hub.is_current(device, old));
        assert!(!hub.notify_generation(device, old, "ping", json!({})));
        assert!(inbox.try_recv().is_err());
        assert!(hub.notify_generation(device, new, "ping", json!({})));
        assert!(matches!(inbox.try_recv(), Ok(Push::Notify { .. })));
        while hub.notify_generation(device, new, "ping", json!({})) {}
        assert!(hub.disconnect(device));
        assert!(!hub.is_current(device, new));
    }
}
