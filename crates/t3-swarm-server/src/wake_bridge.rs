use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::json;
use t3_swarm_core::{
    repo::{self, PostBoardRequest},
    BoardPost, MemberState, PostKind, SwarmDb, SwarmStatus, WakeTarget,
};
use tokio::process::Command;

use crate::event_hub::EventHub;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WakeMode {
    Coordinator,
    Bridge,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WakeSendMode {
    Auto,
    Steer,
    Queue,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WakeRequest {
    pub swarm_id: String,
    pub member_id: String,
    pub member_name: String,
    pub t3_thread_id: String,
    pub from_post_seq: i64,
    pub to_post_seq: i64,
    pub post_kind: PostKind,
    pub wake_depth: u32,
    pub mode: WakeSendMode,
    pub client_request_id: String,
    pub message: String,
}

#[derive(Debug, Clone)]
pub struct WakeCandidate {
    pub swarm_id: String,
    pub member_id: String,
    pub member_name: String,
    pub t3_thread_id: String,
    pub post_seq: i64,
    pub post_kind: PostKind,
    pub author_label: String,
    pub body_excerpt: String,
    pub wake_depth: u32,
    pub swarm_status: SwarmStatus,
    pub member_state: MemberState,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuardDecision {
    Allow {
        mode: WakeSendMode,
    },
    Suppress {
        reason: &'static str,
    },
    EscalateBudgetExceeded {
        target_coordinator: String,
        wake_depth: u32,
    },
}

#[derive(Debug, Clone)]
pub struct WakeGuardConfig {
    pub debounce: Duration,
    pub member_cooldown: Duration,
    pub max_wakes_per_minute: usize,
    pub max_wake_depth: u32,
    pub breaker_threshold: u32,
    pub breaker_open_for: Duration,
}

impl Default for WakeGuardConfig {
    fn default() -> Self {
        Self {
            debounce: Duration::from_millis(2000),
            member_cooldown: Duration::from_secs(15),
            max_wakes_per_minute: 10,
            max_wake_depth: 6,
            breaker_threshold: 3,
            breaker_open_for: Duration::from_secs(60),
        }
    }
}

#[derive(Debug, Default)]
pub struct WakeGuardState {
    last_wake_by_member: HashMap<(String, String), Instant>,
    swarm_windows: HashMap<String, Vec<Instant>>,
    consecutive_failures: u32,
    breaker_opened_at: Option<Instant>,
}

impl WakeGuardState {
    pub fn record_success(&mut self) {
        self.consecutive_failures = 0;
        self.breaker_opened_at = None;
    }

    /// Record an adapter failure. Returns `true` when the circuit breaker transitions to open.
    pub fn record_failure(&mut self, cfg: &WakeGuardConfig, now: Instant) -> bool {
        self.consecutive_failures = self.consecutive_failures.saturating_add(1);
        if self.consecutive_failures >= cfg.breaker_threshold && self.breaker_opened_at.is_none() {
            self.breaker_opened_at = Some(now);
            return true;
        }
        false
    }

    pub fn is_breaker_open(&self, cfg: &WakeGuardConfig, now: Instant) -> bool {
        self.breaker_opened_at
            .is_some_and(|opened| now.duration_since(opened) < cfg.breaker_open_for)
    }

    pub fn consecutive_failures(&self) -> u32 {
        self.consecutive_failures
    }
}

pub fn format_client_request_id(
    swarm_id: &str,
    member_id: &str,
    from_seq: i64,
    to_seq: i64,
) -> String {
    format!("wake:{swarm_id}:{member_id}:{from_seq}-{to_seq}")
}

/// Escape all non-ASCII characters as `\uXXXX` (UTF-16 code units) for safe Windows pipe transport.
pub fn to_ascii_safe_json<T: Serialize>(value: &T) -> Result<String, serde_json::Error> {
    let raw = serde_json::to_string(value)?;
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if ch.is_ascii() {
            out.push(ch);
        } else {
            let mut buf = [0u16; 2];
            for unit in ch.encode_utf16(&mut buf) {
                out.push_str(&format!("\\u{unit:04x}"));
            }
        }
    }
    Ok(out)
}

pub fn evaluate_guard(
    cfg: &WakeGuardConfig,
    state: &mut WakeGuardState,
    swarm_status: SwarmStatus,
    member_state: MemberState,
    req: &WakeRequest,
    now: Instant,
) -> GuardDecision {
    // 1. Swarm lifecycle suppression
    if swarm_status != SwarmStatus::Active {
        return GuardDecision::Suppress {
            reason: "swarm_not_active",
        };
    }

    // 2. Member state suppression & active send mode selection
    let mode = match member_state {
        MemberState::PausedQuota => {
            return GuardDecision::Suppress {
                reason: "paused_quota",
            };
        }
        MemberState::Killed => {
            return GuardDecision::Suppress {
                reason: "member_killed",
            };
        }
        MemberState::Active => {
            if matches!(req.post_kind, PostKind::User | PostKind::Alert) {
                WakeSendMode::Steer
            } else {
                WakeSendMode::Queue
            }
        }
        MemberState::Waiting => WakeSendMode::Auto,
    };

    // 3. Circuit breaker check
    if let Some(opened_at) = state.breaker_opened_at {
        if now.duration_since(opened_at) < cfg.breaker_open_for {
            return GuardDecision::Suppress {
                reason: "circuit_breaker_open",
            };
        }
        state.breaker_opened_at = None;
        state.consecutive_failures = 0;
    }

    // 4. Causal wake_depth limit
    if req.wake_depth >= cfg.max_wake_depth {
        return GuardDecision::EscalateBudgetExceeded {
            target_coordinator: "coordinator".to_string(),
            wake_depth: req.wake_depth,
        };
    }

    // 5. Per-member cooldown (bypassed for PostKind::User)
    let member_key = (req.swarm_id.clone(), req.member_id.clone());
    if req.post_kind != PostKind::User {
        if let Some(last) = state.last_wake_by_member.get(&member_key) {
            if now.duration_since(*last) < cfg.member_cooldown {
                return GuardDecision::Suppress {
                    reason: "cooldown_active",
                };
            }
        }
    }

    // 6. Per-swarm rolling 60s rate limit
    let window = state
        .swarm_windows
        .entry(req.swarm_id.clone())
        .or_default();
    window.retain(|t| now.duration_since(*t) < Duration::from_secs(60));
    if window.len() >= cfg.max_wakes_per_minute {
        return GuardDecision::Suppress {
            reason: "swarm_rate_limit",
        };
    }

    state.last_wake_by_member.insert(member_key, now);
    window.push(now);
    GuardDecision::Allow { mode }
}

pub trait WakeBridge: Send + Sync {
    fn send_wake<'a>(
        &'a self,
        req: &'a WakeRequest,
    ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>>;
}

pub struct NoopWakeBridge;

impl WakeBridge for NoopWakeBridge {
    fn send_wake<'a>(
        &'a self,
        _req: &'a WakeRequest,
    ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>> {
        Box::pin(async { Ok(()) })
    }
}

pub struct T3AcpCliWakeBridge {
    pub win_mcp_call_bin: Option<String>,
    pub node_bin: Option<String>,
    pub entrypoint: Option<String>,
}

impl WakeBridge for T3AcpCliWakeBridge {
    fn send_wake<'a>(
        &'a self,
        req: &'a WakeRequest,
    ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>> {
        Box::pin(async move {
            let payload = json!({
                "threadId": req.t3_thread_id,
                "mode": req.mode,
                "clientRequestId": req.client_request_id,
                "message": req.message,
            });
            let json = to_ascii_safe_json(&payload)
                .map_err(|e| format!("failed to serialize wake payload: {e}"))?;

            #[cfg(windows)]
            let output = {
                use tokio::io::AsyncWriteExt;

                let bin = self
                    .win_mcp_call_bin
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| "missing T3_ACP_MCP_CALL".to_string())?;
                let mut cmd = Command::new(bin);
                cmd.args(["t3_thread_send", "-"])
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped());
                const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                cmd.creation_flags(CREATE_NO_WINDOW);
                let mut child = cmd
                    .spawn()
                    .map_err(|e| format!("failed to spawn T3_ACP_MCP_CALL '{bin}': {e}"))?;
                if let Some(mut stdin) = child.stdin.take() {
                    stdin
                        .write_all(json.as_bytes())
                        .await
                        .map_err(|e| format!("failed writing wake payload to stdin: {e}"))?;
                    stdin
                        .shutdown()
                        .await
                        .map_err(|e| format!("failed closing wake payload stdin: {e}"))?;
                }
                child
                    .wait_with_output()
                    .await
                    .map_err(|e| format!("failed waiting for T3_ACP_MCP_CALL: {e}"))?
            };

            #[cfg(not(windows))]
            let output = {
                let node = self
                    .node_bin
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| "missing T3_ACP_MCP_NODE".to_string())?;
                let mut cmd = Command::new(node);
                cmd.env("ELECTRON_RUN_AS_NODE", "1")
                    .stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped());
                if let Some(ep) = self.entrypoint.as_deref().filter(|s| !s.is_empty()) {
                    cmd.arg(ep);
                }
                cmd.args(["acp-mcp-call", "t3_thread_send", &json]);
                cmd.output()
                    .await
                    .map_err(|e| format!("failed running T3_ACP_MCP_NODE '{node}': {e}"))?
            };

            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr);
                return Err(format!(
                    "ACP wake bridge exited with {}: {}",
                    output.status,
                    stderr.trim()
                ));
            }
            Ok(())
        })
    }
}

fn is_loopback_url(raw: &str) -> Result<(), String> {
    let url = reqwest::Url::parse(raw).map_err(|e| format!("invalid wake RPC URL '{raw}': {e}"))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(format!(
            "unsupported wake RPC scheme '{}'; expected http or https",
            url.scheme()
        ));
    }
    let host = url
        .host_str()
        .ok_or_else(|| format!("wake RPC URL '{raw}' is missing a host"))?;
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    if !matches!(
        bare.to_ascii_lowercase().as_str(),
        "127.0.0.1" | "localhost" | "::1"
    ) {
        return Err(format!(
            "wake RPC URL host '{host}' must be loopback (127.0.0.1, localhost, or ::1)"
        ));
    }
    Ok(())
}

pub struct LocalRpcWakeBridge {
    pub url: String,
    pub token: Option<String>,
    client: reqwest::Client,
}

impl LocalRpcWakeBridge {
    pub fn new(url: String, token: Option<String>) -> Result<Self, String> {
        is_loopback_url(&url)?;
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
            .map_err(|e| format!("failed to build wake RPC HTTP client: {e}"))?;
        Ok(Self { url, token, client })
    }
}

impl WakeBridge for LocalRpcWakeBridge {
    fn send_wake<'a>(
        &'a self,
        req: &'a WakeRequest,
    ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>> {
        Box::pin(async move {
            let rpc_body = json!({
                "jsonrpc": "2.0",
                "id": req.client_request_id,
                "method": "t3_thread_send",
                "params": {
                    "threadId": req.t3_thread_id,
                    "mode": req.mode,
                    "clientRequestId": req.client_request_id,
                    "message": req.message,
                }
            });
            let mut http_req = self.client.post(&self.url).json(&rpc_body);
            if let Some(tok) = self.token.as_deref().filter(|s| !s.is_empty()) {
                http_req = http_req.header("Authorization", format!("Bearer {tok}"));
            }
            let resp = http_req
                .send()
                .await
                .map_err(|e| format!("wake RPC request failed: {e}"))?;
            let status = resp.status();
            let text = resp
                .text()
                .await
                .map_err(|e| format!("failed reading wake RPC response: {e}"))?;
            if !status.is_success() {
                return Err(format!("wake RPC returned HTTP {status}: {}", text.trim()));
            }
            if !text.trim().is_empty() {
                if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(&text) {
                    if let Some(err) = parsed.get("error").filter(|v| !v.is_null()) {
                        return Err(format!("wake RPC JSON-RPC error: {err}"));
                    }
                }
            }
            Ok(())
        })
    }
}

fn post_kind_priority(kind: PostKind) -> u8 {
    match kind {
        PostKind::User => 3,
        PostKind::Alert => 2,
        _ => 1,
    }
}

fn truncate_excerpt(body: &str, max_chars: usize) -> String {
    let single_line = body.replace(['\r', '\n'], " ");
    let trimmed = single_line.trim();
    if trimmed.chars().count() <= max_chars {
        trimmed.to_string()
    } else {
        let mut s: String = trimmed.chars().take(max_chars.saturating_sub(1)).collect();
        s.push('…');
        s
    }
}

#[derive(Debug, Clone)]
struct PendingEntry {
    post_seq: i64,
    kind: PostKind,
    author_label: String,
    excerpt: String,
}

#[derive(Debug, Clone)]
struct PendingBatch {
    swarm_id: String,
    member_id: String,
    member_name: String,
    t3_thread_id: String,
    from_post_seq: i64,
    to_post_seq: i64,
    post_kind: PostKind,
    wake_depth: u32,
    swarm_status: SwarmStatus,
    member_state: MemberState,
    entries: Vec<PendingEntry>,
}

impl PendingBatch {
    fn from_candidate(c: WakeCandidate) -> Self {
        Self {
            swarm_id: c.swarm_id,
            member_id: c.member_id,
            member_name: c.member_name,
            t3_thread_id: c.t3_thread_id,
            from_post_seq: c.post_seq,
            to_post_seq: c.post_seq,
            post_kind: c.post_kind,
            wake_depth: c.wake_depth,
            swarm_status: c.swarm_status,
            member_state: c.member_state,
            entries: vec![PendingEntry {
                post_seq: c.post_seq,
                kind: c.post_kind,
                author_label: c.author_label,
                excerpt: c.body_excerpt,
            }],
        }
    }

    fn merge(&mut self, c: WakeCandidate) {
        self.from_post_seq = self.from_post_seq.min(c.post_seq);
        self.to_post_seq = self.to_post_seq.max(c.post_seq);
        self.wake_depth = self.wake_depth.max(c.wake_depth);
        if post_kind_priority(c.post_kind) > post_kind_priority(self.post_kind) {
            self.post_kind = c.post_kind;
        }
        self.t3_thread_id = c.t3_thread_id;
        self.swarm_status = c.swarm_status;
        self.member_state = c.member_state;
        self.entries.push(PendingEntry {
            post_seq: c.post_seq,
            kind: c.post_kind,
            author_label: c.author_label,
            excerpt: c.body_excerpt,
        });
    }

    fn into_request(mut self) -> (WakeRequest, SwarmStatus, MemberState) {
        self.entries.sort_by_key(|e| e.post_seq);
        let since_seq = self.from_post_seq.saturating_sub(1);
        let mut lines = Vec::with_capacity(self.entries.len() + 3);
        lines.push(format!(
            "[t3-swarm wake] swarm={} target=@{} posts=[{}..{}]",
            self.swarm_id, self.member_name, self.from_post_seq, self.to_post_seq
        ));
        for entry in &self.entries {
            lines.push(format!(
                "- #{} ({}) @{}: {}",
                entry.post_seq,
                entry.kind.as_str(),
                entry.author_label,
                entry.excerpt
            ));
        }
        lines.push(format!(
            "Read full updates via swarm_board_read(swarm_id: \"{}\", since_seq: {since_seq}).",
            self.swarm_id
        ));

        let client_request_id = format_client_request_id(
            &self.swarm_id,
            &self.member_id,
            self.from_post_seq,
            self.to_post_seq,
        );
        let initial_mode = if self.member_state == MemberState::Active {
            if matches!(self.post_kind, PostKind::User | PostKind::Alert) {
                WakeSendMode::Steer
            } else {
                WakeSendMode::Queue
            }
        } else {
            WakeSendMode::Auto
        };
        let req = WakeRequest {
            swarm_id: self.swarm_id,
            member_id: self.member_id,
            member_name: self.member_name,
            t3_thread_id: self.t3_thread_id,
            from_post_seq: self.from_post_seq,
            to_post_seq: self.to_post_seq,
            post_kind: self.post_kind,
            wake_depth: self.wake_depth,
            mode: initial_mode,
            client_request_id,
            message: lines.join("\n"),
        };
        (req, self.swarm_status, self.member_state)
    }
}

#[derive(Clone)]
pub struct WakeDispatcher {
    mode: WakeMode,
    config: WakeGuardConfig,
    bridge: Arc<dyn WakeBridge>,
    guard_state: Arc<Mutex<WakeGuardState>>,
    pending: Arc<Mutex<HashMap<(String, String), PendingBatch>>>,
}

impl WakeDispatcher {
    pub fn from_env() -> Self {
        Self::from_env_lookup(|k| std::env::var(k).ok())
    }

    pub fn from_env_lookup<F>(lookup: F) -> Self
    where
        F: Fn(&str) -> Option<String>,
    {
        let non_empty = |key: &str| {
            lookup(key)
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        };
        let raw_mode = non_empty("T3_SWARM_WAKE_MODE")
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();

        let resolve_bridge = |warn_if_missing: bool| -> (WakeMode, Arc<dyn WakeBridge>) {
            if let Some(rpc_url) = non_empty("T3_SWARM_WAKE_RPC_URL") {
                let token = non_empty("T3_SWARM_WAKE_RPC_TOKEN");
                match LocalRpcWakeBridge::new(rpc_url, token) {
                    Ok(rpc) => (WakeMode::Bridge, Arc::new(rpc)),
                    Err(err) => {
                        tracing::warn!(error = %err, "invalid T3_SWARM_WAKE_RPC_URL; falling back to coordinator mode");
                        (WakeMode::Coordinator, Arc::new(NoopWakeBridge))
                    }
                }
            } else {
                let win_bin = non_empty("T3_ACP_MCP_CALL");
                let node_bin = non_empty("T3_ACP_MCP_NODE");
                if win_bin.is_some() || node_bin.is_some() {
                    let entrypoint = non_empty("T3_ACP_MCP_ENTRYPOINT");
                    (
                        WakeMode::Bridge,
                        Arc::new(T3AcpCliWakeBridge {
                            win_mcp_call_bin: win_bin,
                            node_bin,
                            entrypoint,
                        }),
                    )
                } else {
                    if warn_if_missing {
                        tracing::warn!(
                            "T3_SWARM_WAKE_MODE=bridge set without T3_SWARM_WAKE_RPC_URL, T3_ACP_MCP_CALL, or T3_ACP_MCP_NODE; falling back to coordinator mode"
                        );
                    }
                    (WakeMode::Coordinator, Arc::new(NoopWakeBridge))
                }
            }
        };

        let (mode, bridge): (WakeMode, Arc<dyn WakeBridge>) = match raw_mode.as_str() {
            "" | "auto" => resolve_bridge(false),
            "coordinator" => (WakeMode::Coordinator, Arc::new(NoopWakeBridge)),
            "bridge" => resolve_bridge(true),
            other => {
                tracing::warn!(
                    mode = other,
                    "unknown T3_SWARM_WAKE_MODE; falling back to coordinator mode"
                );
                (WakeMode::Coordinator, Arc::new(NoopWakeBridge))
            }
        };

        Self::with_bridge(mode, WakeGuardConfig::default(), bridge)
    }

    pub fn with_bridge(
        mode: WakeMode,
        config: WakeGuardConfig,
        bridge: Arc<dyn WakeBridge>,
    ) -> Self {
        Self {
            mode,
            config,
            bridge,
            guard_state: Arc::new(Mutex::new(WakeGuardState::default())),
            pending: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn mode(&self) -> WakeMode {
        self.mode
    }

    pub fn enqueue_from_post(
        &self,
        db: &SwarmDb,
        event_hub: Option<&EventHub>,
        post: &BoardPost,
        wake_targets: &[WakeTarget],
    ) {
        if self.mode != WakeMode::Bridge || wake_targets.is_empty() {
            return;
        }
        let swarm_status = repo::get_snapshot(db, &post.swarm_id)
            .map(|s| s.swarm.status)
            .unwrap_or(SwarmStatus::Active);
        let wake_depth = if post.kind == PostKind::User {
            0
        } else {
            post.metadata
                .get("wake_depth")
                .and_then(|v| v.as_u64())
                .map(|n| n.min(u64::from(u32::MAX)) as u32)
                .unwrap_or(0)
        };
        let excerpt = truncate_excerpt(&post.body, 160);

        for target in wake_targets {
            let Some(thread_id) = target.t3_thread_id.as_deref().filter(|s| !s.is_empty()) else {
                continue;
            };
            let candidate = WakeCandidate {
                swarm_id: post.swarm_id.clone(),
                member_id: target.member_id.clone(),
                member_name: target.name.clone(),
                t3_thread_id: thread_id.to_string(),
                post_seq: post.post_seq,
                post_kind: post.kind,
                author_label: post.author_label.clone(),
                body_excerpt: excerpt.clone(),
                wake_depth,
                swarm_status,
                member_state: target.state,
            };
            self.enqueue_candidate(candidate, Some(db.clone()), event_hub.cloned());
        }
    }

    pub fn enqueue_candidate(
        &self,
        candidate: WakeCandidate,
        db: Option<SwarmDb>,
        event_hub: Option<EventHub>,
    ) {
        if self.mode != WakeMode::Bridge {
            return;
        }
        let key = (candidate.swarm_id.clone(), candidate.member_id.clone());
        let should_spawn = {
            let mut map = self.pending.lock().expect("wake pending lock poisoned");
            if let Some(batch) = map.get_mut(&key) {
                batch.merge(candidate);
                false
            } else {
                map.insert(key.clone(), PendingBatch::from_candidate(candidate));
                true
            }
        };

        if should_spawn {
            let dispatcher = self.clone();
            let debounce = self.config.debounce;
            tokio::spawn(async move {
                tokio::time::sleep(debounce).await;
                let batch = {
                    let mut map = dispatcher
                        .pending
                        .lock()
                        .expect("wake pending lock poisoned");
                    map.remove(&key)
                };
                if let Some(b) = batch {
                    let (req, swarm_status, member_state) = b.into_request();
                    let _ = dispatcher
                        .dispatch_request(req, swarm_status, member_state, db, event_hub)
                        .await;
                }
            });
        }
    }

    pub async fn dispatch_request(
        &self,
        mut req: WakeRequest,
        fallback_swarm_status: SwarmStatus,
        fallback_member_state: MemberState,
        db: Option<SwarmDb>,
        event_hub: Option<EventHub>,
    ) -> GuardDecision {
        let (swarm_status, member_state) = if let Some(ref db_ref) = db {
            match repo::get_snapshot(db_ref, &req.swarm_id) {
                Ok(snap) => {
                    let ms = snap
                        .members
                        .iter()
                        .find(|m| m.member_id == req.member_id)
                        .map(|m| m.state)
                        .unwrap_or(fallback_member_state);
                    (snap.swarm.status, ms)
                }
                Err(_) => (fallback_swarm_status, fallback_member_state),
            }
        } else {
            (fallback_swarm_status, fallback_member_state)
        };

        let decision = {
            let mut guard = self.guard_state.lock().expect("wake guard lock poisoned");
            evaluate_guard(
                &self.config,
                &mut guard,
                swarm_status,
                member_state,
                &req,
                Instant::now(),
            )
        };

        match decision.clone() {
            GuardDecision::Suppress { reason } => {
                tracing::debug!(
                    swarm_id = %req.swarm_id,
                    member = %req.member_name,
                    reason,
                    "wake suppressed by guard"
                );
            }
            GuardDecision::EscalateBudgetExceeded {
                target_coordinator,
                wake_depth,
            } => {
                tracing::warn!(
                    swarm_id = %req.swarm_id,
                    member = %req.member_name,
                    wake_depth,
                    target = %target_coordinator,
                    "wake depth limit reached; escalating to coordinator"
                );
                if let Some(ref db_ref) = db {
                    let alert_body = format!(
                        "@{target_coordinator} [wake-bridge] causal wake_depth={wake_depth} reached limit ({}) for @{} posts [{}..{}]; peer wake blocked.",
                        self.config.max_wake_depth,
                        req.member_name,
                        req.from_post_seq,
                        req.to_post_seq
                    );
                    emit_system_alert(db_ref, event_hub.as_ref(), &req.swarm_id, &alert_body, "wake_depth_exceeded");
                }
            }
            GuardDecision::Allow { mode } => {
                req.mode = mode;
                match self.bridge.send_wake(&req).await {
                    Ok(()) => {
                        let mut guard = self.guard_state.lock().expect("wake guard lock poisoned");
                        guard.record_success();
                    }
                    Err(err) => {
                        let opened = {
                            let mut guard =
                                self.guard_state.lock().expect("wake guard lock poisoned");
                            guard.record_failure(&self.config, Instant::now())
                        };
                        tracing::warn!(
                            swarm_id = %req.swarm_id,
                            member = %req.member_name,
                            error = %err,
                            breaker_opened = opened,
                            "wake bridge delivery failed"
                        );
                        if opened {
                            tracing::error!(
                                swarm_id = %req.swarm_id,
                                open_secs = self.config.breaker_open_for.as_secs(),
                                "wake bridge circuit breaker opened; falling back to coordinator mode"
                            );
                            if let Some(ref db_ref) = db {
                                let alert_body = format!(
                                    "@coordinator [wake-bridge] circuit breaker OPEN for {}s after {} consecutive failures; falling back to Mode A (coordinator wake). Last error: {err}",
                                    self.config.breaker_open_for.as_secs(),
                                    self.config.breaker_threshold
                                );
                                emit_system_alert(
                                    db_ref,
                                    event_hub.as_ref(),
                                    &req.swarm_id,
                                    &alert_body,
                                    "circuit_breaker_open",
                                );
                            }
                        }
                    }
                }
            }
        }

        decision
    }
}

fn emit_system_alert(
    db: &SwarmDb,
    event_hub: Option<&EventHub>,
    swarm_id: &str,
    body: &str,
    reason: &'static str,
) {
    let req = PostBoardRequest {
        swarm_id: swarm_id.to_string(),
        author: Some("system".to_string()),
        kind: PostKind::Alert,
        body: body.to_string(),
        task_id: None,
        reply_to_seq: None,
        metadata: Some(json!({ "source": "wake_bridge", "reason": reason })),
        client_request_id: None,
    };
    if let Ok(out) = repo::post_board(db, &req) {
        if let Some(hub) = event_hub {
            hub.publish_all(&out.events);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct RecordingBridge {
        calls: Mutex<Vec<WakeRequest>>,
        fail_remaining: Mutex<u32>,
    }

    impl RecordingBridge {
        fn failing(times: u32) -> Arc<Self> {
            Arc::new(Self {
                calls: Mutex::new(Vec::new()),
                fail_remaining: Mutex::new(times),
            })
        }

        fn recording() -> Arc<Self> {
            Arc::new(Self::default())
        }

        fn recorded(&self) -> Vec<WakeRequest> {
            self.calls.lock().unwrap().clone()
        }
    }

    impl WakeBridge for RecordingBridge {
        fn send_wake<'a>(
            &'a self,
            req: &'a WakeRequest,
        ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>> {
            self.calls.lock().unwrap().push(req.clone());
            let should_fail = {
                let mut rem = self.fail_remaining.lock().unwrap();
                if *rem > 0 {
                    *rem -= 1;
                    true
                } else {
                    false
                }
            };
            Box::pin(async move {
                if should_fail {
                    Err("simulated adapter error".to_string())
                } else {
                    Ok(())
                }
            })
        }
    }

    fn sample_request(
        swarm_id: &str,
        member_id: &str,
        kind: PostKind,
        wake_depth: u32,
    ) -> WakeRequest {
        WakeRequest {
            swarm_id: swarm_id.to_string(),
            member_id: member_id.to_string(),
            member_name: "verifier".to_string(),
            t3_thread_id: "thr_ver".to_string(),
            from_post_seq: 1,
            to_post_seq: 1,
            post_kind: kind,
            wake_depth,
            mode: WakeSendMode::Auto,
            client_request_id: format_client_request_id(swarm_id, member_id, 1, 1),
            message: "ping".to_string(),
        }
    }

    #[tokio::test]
    async fn debounce_coalesces_consecutive_mentions_into_single_wake() {
        let bridge = RecordingBridge::recording();
        let cfg = WakeGuardConfig {
            debounce: Duration::from_millis(60),
            ..Default::default()
        };
        let dispatcher = WakeDispatcher::with_bridge(WakeMode::Bridge, cfg, bridge.clone());

        for (seq, kind, body) in [
            (10, PostKind::Update, "first mention"),
            (11, PostKind::Review, "second mention"),
            (12, PostKind::Alert, "urgent third mention"),
        ] {
            dispatcher.enqueue_candidate(
                WakeCandidate {
                    swarm_id: "swm_test00000001".to_string(),
                    member_id: "mem_ver000000001".to_string(),
                    member_name: "verifier".to_string(),
                    t3_thread_id: "thr_ver".to_string(),
                    post_seq: seq,
                    post_kind: kind,
                    author_label: "backend-1".to_string(),
                    body_excerpt: body.to_string(),
                    wake_depth: 1,
                    swarm_status: SwarmStatus::Active,
                    member_state: MemberState::Waiting,
                },
                None,
                None,
            );
        }

        tokio::time::sleep(Duration::from_millis(180)).await;
        let calls = bridge.recorded();
        assert_eq!(calls.len(), 1, "expected 3 mentions to coalesce into 1 wake");
        let req = &calls[0];
        assert_eq!(req.from_post_seq, 10);
        assert_eq!(req.to_post_seq, 12);
        assert_eq!(req.post_kind, PostKind::Alert);
        assert_eq!(
            req.client_request_id,
            "wake:swm_test00000001:mem_ver000000001:10-12"
        );
        assert!(req.message.contains("[10..12]"));
    }

    #[test]
    fn suppresses_non_active_swarm_and_paused_quota_and_killed_members() {
        let cfg = WakeGuardConfig::default();
        let now = Instant::now();

        let mut state = WakeGuardState::default();
        let req_review = sample_request("swm_1", "mem_1", PostKind::Review, 0);
        assert_eq!(
            evaluate_guard(
                &cfg,
                &mut state,
                SwarmStatus::Paused,
                MemberState::Waiting,
                &req_review,
                now
            ),
            GuardDecision::Suppress {
                reason: "swarm_not_active"
            }
        );
        assert_eq!(
            evaluate_guard(
                &cfg,
                &mut state,
                SwarmStatus::Active,
                MemberState::PausedQuota,
                &req_review,
                now
            ),
            GuardDecision::Suppress {
                reason: "paused_quota"
            }
        );
        assert_eq!(
            evaluate_guard(
                &cfg,
                &mut state,
                SwarmStatus::Active,
                MemberState::Killed,
                &req_review,
                now
            ),
            GuardDecision::Suppress {
                reason: "member_killed"
            }
        );

        // Active member: normal post uses Queue, User/Alert use Steer; Waiting uses Auto.
        assert_eq!(
            evaluate_guard(
                &cfg,
                &mut WakeGuardState::default(),
                SwarmStatus::Active,
                MemberState::Active,
                &req_review,
                now
            ),
            GuardDecision::Allow {
                mode: WakeSendMode::Queue
            }
        );
        let req_user = sample_request("swm_1", "mem_1", PostKind::User, 0);
        assert_eq!(
            evaluate_guard(
                &cfg,
                &mut WakeGuardState::default(),
                SwarmStatus::Active,
                MemberState::Active,
                &req_user,
                now
            ),
            GuardDecision::Allow {
                mode: WakeSendMode::Steer
            }
        );
        let req_alert = sample_request("swm_1", "mem_1", PostKind::Alert, 0);
        assert_eq!(
            evaluate_guard(
                &cfg,
                &mut WakeGuardState::default(),
                SwarmStatus::Active,
                MemberState::Active,
                &req_alert,
                now
            ),
            GuardDecision::Allow {
                mode: WakeSendMode::Steer
            }
        );
        assert_eq!(
            evaluate_guard(
                &cfg,
                &mut WakeGuardState::default(),
                SwarmStatus::Active,
                MemberState::Waiting,
                &req_review,
                now
            ),
            GuardDecision::Allow {
                mode: WakeSendMode::Auto
            }
        );
    }

    #[test]
    fn cooldown_and_swarm_rate_limit_enforced() {
        let cfg = WakeGuardConfig::default();
        let mut state = WakeGuardState::default();
        let t0 = Instant::now();

        let req_review = sample_request("swm_rate", "mem_a", PostKind::Review, 0);
        assert_eq!(
            evaluate_guard(
                &cfg,
                &mut state,
                SwarmStatus::Active,
                MemberState::Waiting,
                &req_review,
                t0
            ),
            GuardDecision::Allow {
                mode: WakeSendMode::Auto
            }
        );

        // Within 15s cooldown for same member -> suppressed
        assert_eq!(
            evaluate_guard(
                &cfg,
                &mut state,
                SwarmStatus::Active,
                MemberState::Waiting,
                &req_review,
                t0 + Duration::from_secs(5)
            ),
            GuardDecision::Suppress {
                reason: "cooldown_active"
            }
        );

        // PostKind::User bypasses cooldown
        let req_user = sample_request("swm_rate", "mem_a", PostKind::User, 0);
        assert_eq!(
            evaluate_guard(
                &cfg,
                &mut state,
                SwarmStatus::Active,
                MemberState::Waiting,
                &req_user,
                t0 + Duration::from_secs(6)
            ),
            GuardDecision::Allow {
                mode: WakeSendMode::Auto
            }
        );

        // Fill remaining 8 slots (total 10 in 60s window) with distinct members
        for i in 0..8 {
            let r = sample_request("swm_rate", &format!("mem_{i}"), PostKind::Review, 0);
            assert_eq!(
                evaluate_guard(
                    &cfg,
                    &mut state,
                    SwarmStatus::Active,
                    MemberState::Waiting,
                    &r,
                    t0 + Duration::from_secs(10 + i)
                ),
                GuardDecision::Allow {
                    mode: WakeSendMode::Auto
                }
            );
        }

        // 11th wake in the same 60s window -> rate limited
        let req_extra = sample_request("swm_rate", "mem_overflow", PostKind::Review, 0);
        assert_eq!(
            evaluate_guard(
                &cfg,
                &mut state,
                SwarmStatus::Active,
                MemberState::Waiting,
                &req_extra,
                t0 + Duration::from_secs(20)
            ),
            GuardDecision::Suppress {
                reason: "swarm_rate_limit"
            }
        );

        // After 61s the rolling window slides and allows again
        assert_eq!(
            evaluate_guard(
                &cfg,
                &mut state,
                SwarmStatus::Active,
                MemberState::Waiting,
                &req_extra,
                t0 + Duration::from_secs(61)
            ),
            GuardDecision::Allow {
                mode: WakeSendMode::Auto
            }
        );
    }

    #[test]
    fn wake_depth_limit_escalates_at_six() {
        let cfg = WakeGuardConfig::default();
        let mut state = WakeGuardState::default();
        let now = Instant::now();

        let req_ok = sample_request("swm_depth", "mem_w", PostKind::Review, 5);
        assert_eq!(
            evaluate_guard(
                &cfg,
                &mut state,
                SwarmStatus::Active,
                MemberState::Waiting,
                &req_ok,
                now
            ),
            GuardDecision::Allow {
                mode: WakeSendMode::Auto
            }
        );

        let req_limit = sample_request("swm_depth", "mem_x", PostKind::Review, 6);
        assert_eq!(
            evaluate_guard(
                &cfg,
                &mut state,
                SwarmStatus::Active,
                MemberState::Waiting,
                &req_limit,
                now
            ),
            GuardDecision::EscalateBudgetExceeded {
                target_coordinator: "coordinator".to_string(),
                wake_depth: 6
            }
        );
    }

    #[tokio::test]
    async fn circuit_breaker_opens_after_three_consecutive_failures_and_recovers() {
        let bridge = RecordingBridge::failing(3);
        let cfg = WakeGuardConfig {
            member_cooldown: Duration::from_secs(0),
            breaker_threshold: 3,
            breaker_open_for: Duration::from_millis(80),
            ..Default::default()
        };
        let dispatcher = WakeDispatcher::with_bridge(WakeMode::Bridge, cfg, bridge.clone());

        for i in 1..=3 {
            let req = sample_request("swm_brk", &format!("mem_{i}"), PostKind::Review, 0);
            let decision = dispatcher
                .dispatch_request(req, SwarmStatus::Active, MemberState::Waiting, None, None)
                .await;
            assert_eq!(
                decision,
                GuardDecision::Allow {
                    mode: WakeSendMode::Auto
                }
            );
        }
        assert_eq!(bridge.recorded().len(), 3);

        // 4th attempt while breaker is open -> suppressed without invoking bridge
        let req4 = sample_request("swm_brk", "mem_4", PostKind::Review, 0);
        let suppressed = dispatcher
            .dispatch_request(req4, SwarmStatus::Active, MemberState::Waiting, None, None)
            .await;
        assert_eq!(
            suppressed,
            GuardDecision::Suppress {
                reason: "circuit_breaker_open"
            }
        );
        assert_eq!(bridge.recorded().len(), 3);

        // After breaker_open_for elapses, breaker resets and allows again
        tokio::time::sleep(Duration::from_millis(100)).await;
        let req5 = sample_request("swm_brk", "mem_5", PostKind::Review, 0);
        let recovered = dispatcher
            .dispatch_request(req5, SwarmStatus::Active, MemberState::Waiting, None, None)
            .await;
        assert_eq!(
            recovered,
            GuardDecision::Allow {
                mode: WakeSendMode::Auto
            }
        );
        assert_eq!(bridge.recorded().len(), 4);
    }

    #[test]
    fn to_ascii_safe_json_escapes_non_ascii_unicode() {
        let payload = json!({
            "message": "Status check: caf\u{00e9} \u{2014} ready! \u{1f680}",
            "ok": true
        });
        let encoded = to_ascii_safe_json(&payload).unwrap();
        assert!(encoded.is_ascii(), "encoded output must be pure ASCII: {encoded}");
        assert!(encoded.contains("\\u"));
        let decoded: serde_json::Value = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, payload);
    }

    #[test]
    fn from_env_lookup_auto_mode_b_detection() {
        let d_unset_empty = WakeDispatcher::from_env_lookup(|_| None);
        assert_eq!(d_unset_empty.mode(), WakeMode::Coordinator);

        let d_unset_acp_call = WakeDispatcher::from_env_lookup(|k| match k {
            "T3_ACP_MCP_CALL" => Some("t3-acp-call.exe".to_string()),
            _ => None,
        });
        assert_eq!(d_unset_acp_call.mode(), WakeMode::Bridge);

        let d_unset_acp_node = WakeDispatcher::from_env_lookup(|k| match k {
            "T3_ACP_MCP_NODE" => Some("node".to_string()),
            _ => None,
        });
        assert_eq!(d_unset_acp_node.mode(), WakeMode::Bridge);

        let d_unset_rpc = WakeDispatcher::from_env_lookup(|k| match k {
            "T3_SWARM_WAKE_RPC_URL" => Some("http://127.0.0.1:9999/rpc".to_string()),
            _ => None,
        });
        assert_eq!(d_unset_rpc.mode(), WakeMode::Bridge);

        let d_unset_non_loopback = WakeDispatcher::from_env_lookup(|k| match k {
            "T3_SWARM_WAKE_RPC_URL" => Some("https://example.com/rpc".to_string()),
            _ => None,
        });
        assert_eq!(d_unset_non_loopback.mode(), WakeMode::Coordinator);

        let d_empty_mode_acp_call = WakeDispatcher::from_env_lookup(|k| match k {
            "T3_SWARM_WAKE_MODE" => Some("".to_string()),
            "T3_ACP_MCP_CALL" => Some("t3-acp-call.exe".to_string()),
            _ => None,
        });
        assert_eq!(d_empty_mode_acp_call.mode(), WakeMode::Bridge);

        let d_auto_upper_acp_node = WakeDispatcher::from_env_lookup(|k| match k {
            "T3_SWARM_WAKE_MODE" => Some("AUTO".to_string()),
            "T3_ACP_MCP_NODE" => Some("node".to_string()),
            _ => None,
        });
        assert_eq!(d_auto_upper_acp_node.mode(), WakeMode::Bridge);

        let d_auto_no_transport = WakeDispatcher::from_env_lookup(|k| match k {
            "T3_SWARM_WAKE_MODE" => Some("auto".to_string()),
            _ => None,
        });
        assert_eq!(d_auto_no_transport.mode(), WakeMode::Coordinator);

        let d_force_coord = WakeDispatcher::from_env_lookup(|k| match k {
            "T3_SWARM_WAKE_MODE" => Some("coordinator".to_string()),
            "T3_SWARM_WAKE_RPC_URL" => Some("http://127.0.0.1:9999/rpc".to_string()),
            "T3_ACP_MCP_CALL" => Some("t3-acp-call.exe".to_string()),
            "T3_ACP_MCP_NODE" => Some("node".to_string()),
            _ => None,
        });
        assert_eq!(d_force_coord.mode(), WakeMode::Coordinator);

        let d_force_coord_upper = WakeDispatcher::from_env_lookup(|k| match k {
            "T3_SWARM_WAKE_MODE" => Some("COORDINATOR".to_string()),
            "T3_SWARM_WAKE_RPC_URL" => Some("http://127.0.0.1:9999/rpc".to_string()),
            "T3_ACP_MCP_CALL" => Some("t3-acp-call.exe".to_string()),
            "T3_ACP_MCP_NODE" => Some("node".to_string()),
            _ => None,
        });
        assert_eq!(d_force_coord_upper.mode(), WakeMode::Coordinator);
    }

    #[test]
    fn from_env_lookup_selects_expected_mode_and_adapter() {
        let d_default = WakeDispatcher::from_env_lookup(|_| None);
        assert_eq!(d_default.mode(), WakeMode::Coordinator);

        let d_coord = WakeDispatcher::from_env_lookup(|k| match k {
            "T3_SWARM_WAKE_MODE" => Some("coordinator".to_string()),
            _ => None,
        });
        assert_eq!(d_coord.mode(), WakeMode::Coordinator);

        let d_rpc = WakeDispatcher::from_env_lookup(|k| match k {
            "T3_SWARM_WAKE_MODE" => Some("bridge".to_string()),
            "T3_SWARM_WAKE_RPC_URL" => Some("http://127.0.0.1:9999/rpc".to_string()),
            "T3_SWARM_WAKE_RPC_TOKEN" => Some("secret".to_string()),
            _ => None,
        });
        assert_eq!(d_rpc.mode(), WakeMode::Bridge);

        let d_acp = WakeDispatcher::from_env_lookup(|k| match k {
            "T3_SWARM_WAKE_MODE" => Some("bridge".to_string()),
            "T3_ACP_MCP_CALL" => Some("t3-acp-call.exe".to_string()),
            _ => None,
        });
        assert_eq!(d_acp.mode(), WakeMode::Bridge);

        let d_missing_cfg = WakeDispatcher::from_env_lookup(|k| match k {
            "T3_SWARM_WAKE_MODE" => Some("bridge".to_string()),
            _ => None,
        });
        assert_eq!(d_missing_cfg.mode(), WakeMode::Coordinator);
    }
}
