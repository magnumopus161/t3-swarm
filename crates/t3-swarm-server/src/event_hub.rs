use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use t3_swarm_core::EventEnvelope;
use tokio::sync::broadcast;

const CHANNEL_CAPACITY: usize = 512;

#[derive(Clone, Default)]
pub struct EventHub {
    channels: Arc<RwLock<HashMap<String, broadcast::Sender<EventEnvelope>>>>,
}

impl EventHub {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn subscribe(&self, swarm_id: &str) -> broadcast::Receiver<EventEnvelope> {
        {
            let guard = self.channels.read().expect("event hub lock poisoned");
            if let Some(tx) = guard.get(swarm_id) {
                return tx.subscribe();
            }
        }
        let mut guard = self.channels.write().expect("event hub lock poisoned");
        guard
            .entry(swarm_id.to_string())
            .or_insert_with(|| broadcast::channel(CHANNEL_CAPACITY).0)
            .subscribe()
    }

    pub fn publish(&self, event: EventEnvelope) {
        let sender = {
            let guard = self.channels.read().expect("event hub lock poisoned");
            guard.get(&event.swarm_id).cloned()
        };
        if let Some(tx) = sender {
            let _ = tx.send(event);
        }
    }

    pub fn publish_all(&self, events: &[EventEnvelope]) {
        for ev in events {
            self.publish(ev.clone());
        }
    }
}
