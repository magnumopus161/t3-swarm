use std::collections::VecDeque;
use std::sync::atomic::{AtomicI64, AtomicU16, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use t3_swarm_core::{
    config::{hash_human_passphrase, HUMAN_PASSPHRASE_META_KEY},
    v2_repo, EventEnvelope, SwarmDb,
};
use tokio_util::sync::CancellationToken;

use crate::event_hub::EventHub;
use crate::wake_bridge::WakeDispatcher;

const MAX_FAILED_PASSPHRASE_ATTEMPTS: usize = 5;
const PASSPHRASE_FAILURE_WINDOW: Duration = Duration::from_secs(60);

#[derive(Clone)]
pub struct AppState {
    pub db: SwarmDb,
    pub event_hub: EventHub,
    pub bound_port: std::sync::Arc<AtomicU16>,
    pub auth_token: String,
    pub human_approval_token: String,
    pub human_passphrase_hash: Option<String>,
    passphrase_failures: std::sync::Arc<Mutex<VecDeque<Instant>>>,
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
                // Fail closed if reading persisted passphrase hash fails: never silently downgrade
                // from passphrase mode to zero-config HTML meta-token mode.
                match v2_repo::get_meta(&db, HUMAN_PASSPHRASE_META_KEY) {
                    Ok(val) => val
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty()),
                    Err(e) => {
                        panic!("Failed to read {HUMAN_PASSPHRASE_META_KEY} from SQLite (refusing to fail open to zero-config mode): {e}");
                    }
                }
            });
        Self {
            db,
            event_hub: EventHub::new(),
            bound_port: std::sync::Arc::new(AtomicU16::new(0)),
            auth_token,
            human_approval_token: t3_swarm_core::generate_auth_token(),
            human_passphrase_hash,
            passphrase_failures: std::sync::Arc::new(Mutex::new(VecDeque::new())),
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

    /// Returns `Some(retry_after_secs)` when too many failed passphrase attempts occurred recently.
    pub fn passphrase_retry_after_secs(&self) -> Option<u64> {
        let mut guard = self.passphrase_failures.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        while let Some(&front) = guard.front() {
            if now.duration_since(front) >= PASSPHRASE_FAILURE_WINDOW {
                guard.pop_front();
            } else {
                break;
            }
        }
        if guard.len() >= MAX_FAILED_PASSPHRASE_ATTEMPTS {
            let oldest = guard.front().copied().unwrap_or(now);
            let remaining = PASSPHRASE_FAILURE_WINDOW
                .saturating_sub(now.duration_since(oldest))
                .as_secs()
                .max(1);
            Some(remaining)
        } else {
            None
        }
    }

    pub fn record_passphrase_failure(&self) {
        let mut guard = self.passphrase_failures.lock().unwrap_or_else(|e| e.into_inner());
        guard.push_back(Instant::now());
    }

    pub fn clear_passphrase_failures(&self) {
        let mut guard = self.passphrase_failures.lock().unwrap_or_else(|e| e.into_inner());
        guard.clear();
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
