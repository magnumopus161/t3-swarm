use std::sync::atomic::{AtomicI64, AtomicU16, AtomicUsize, Ordering};

use t3_swarm_core::{
    config::{hash_human_passphrase, HUMAN_PASSPHRASE_META_KEY},
    v2_repo, EventEnvelope, SwarmDb,
};
use tokio_util::sync::CancellationToken;

use crate::event_hub::EventHub;
use crate::wake_bridge::WakeDispatcher;

#[derive(Clone)]
pub struct AppState {
    pub db: SwarmDb,
    pub event_hub: EventHub,
    pub bound_port: std::sync::Arc<AtomicU16>,
    pub auth_token: String,
    pub human_approval_token: String,
    pub human_passphrase_hash: Option<String>,
    pub started_at: String,
    pub last_activity_epoch_secs: std::sync::Arc<AtomicI64>,
    pub active_ws_clients: std::sync::Arc<AtomicUsize>,
    pub shutdown_token: CancellationToken,
    pub idle_timeout_secs: u64,
    pub wake_dispatcher: WakeDispatcher,
}

impl AppState {
    pub fn new(
        db: SwarmDb,
        auth_token: String,
        idle_timeout_secs: u64,
        shutdown_token: CancellationToken,
    ) -> Self {
        let human_passphrase_hash = std::env::var("T3_SWARM_HUMAN_PASSPHRASE")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .map(|raw| hash_human_passphrase(&raw))
            .or_else(|| {
                v2_repo::get_meta(&db, HUMAN_PASSPHRASE_META_KEY)
                    .ok()
                    .flatten()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
            });
        Self {
            db,
            event_hub: EventHub::new(),
            bound_port: std::sync::Arc::new(AtomicU16::new(0)),
            auth_token,
            human_approval_token: t3_swarm_core::generate_auth_token(),
            human_passphrase_hash,
            started_at: t3_swarm_core::now_rfc3339(),
            last_activity_epoch_secs: std::sync::Arc::new(AtomicI64::new(
                chrono::Utc::now().timestamp(),
            )),
            active_ws_clients: std::sync::Arc::new(AtomicUsize::new(0)),
            shutdown_token,
            idle_timeout_secs,
            wake_dispatcher: WakeDispatcher::from_env(),
        }
    }

    pub fn human_passphrase_required(&self) -> bool {
        self.human_passphrase_hash.is_some()
    }

    pub fn set_bound_port(&self, port: u16) {
        self.bound_port.store(port, Ordering::SeqCst);
    }

    pub fn port(&self) -> u16 {
        self.bound_port.load(Ordering::SeqCst)
    }

    pub fn touch_activity(&self) {
        self.last_activity_epoch_secs
            .store(chrono::Utc::now().timestamp(), Ordering::Relaxed);
    }

    pub fn publish_events(&self, events: &[EventEnvelope]) {
        if !events.is_empty() {
            self.touch_activity();
            self.event_hub.publish_all(events);
        }
    }
}
