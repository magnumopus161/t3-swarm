use std::collections::{HashMap, HashSet};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use serde_json::json;
use t3_swarm_core::{
    repo::{self, PostBoardRequest},
    v2_repo, MemberRole, MemberState, PostKind, Swarm, SwarmSnapshot, SwarmStatus,
    SwarmTelemetry, TaskStatus,
};

use crate::state::AppState;

const TICK_SECS: u64 = 30;
const BASE_BACKOFF_SECS: u64 = 120;
const MAX_BACKOFF_SECS: u64 = 900;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StallCandidate {
    pub reason: &'static str,
    pub target: String,
    pub stalled_task_ids: Vec<String>,
}

#[derive(Debug, Clone, Hash, PartialEq, Eq)]
struct StallKey {
    swarm_id: String,
    reason: &'static str,
    target: String,
}

struct NudgeRecord {
    attempt: u32,
    last_sent: Instant,
    last_event_seq: i64,
}

pub fn detect_stall(
    snap: &SwarmSnapshot,
    now_utc: chrono::DateTime<chrono::Utc>,
) -> Option<StallCandidate> {
    if snap.swarm.status != SwarmStatus::Active || !snap.swarm.auto_monitor_enabled {
        return None;
    }

    let idle_limit = i64::from(snap.swarm.monitor_idle_secs.max(30));
    let last_event_age = snap
        .events
        .last()
        .and_then(|e| chrono::DateTime::parse_from_rfc3339(&e.created_at).ok())
        .map(|dt| (now_utc - dt.with_timezone(&chrono::Utc)).num_seconds())
        .unwrap_or(0);

    let open_tasks: Vec<String> = snap
        .tasks
        .iter()
        .filter(|t| {
            matches!(
                t.status,
                TaskStatus::Pending | TaskStatus::InProgress | TaskStatus::InReview
            )
        })
        .map(|t| t.task_id.clone())
        .collect();
    if open_tasks.is_empty() {
        return None;
    }

    // Rule 1: Member paused_quota blocking in_progress/in_review task
    let quota_blocked: Vec<String> = snap
        .tasks
        .iter()
        .filter(|t| matches!(t.status, TaskStatus::InProgress | TaskStatus::InReview))
        .filter(|t| {
            snap.members.iter().any(|m| {
                Some(m.member_id.as_str()) == t.owner_member_id.as_deref()
                    && m.state == MemberState::PausedQuota
            })
        })
        .map(|t| t.task_id.clone())
        .collect();

    // Rule 2: Pending approvals stale
    let has_stale_approvals = snap
        .members
        .iter()
        .any(|m| m.pending_approval_count > 0 && m.state != MemberState::Killed)
        && last_event_age >= idle_limit;

    // Rule 3: All non-monitor active members are waiting while open tasks exist
    let workers_alive: Vec<_> = snap
        .members
        .iter()
        .filter(|m| m.role != MemberRole::Monitor)
        .filter(|m| !matches!(m.state, MemberState::PausedQuota | MemberState::Killed))
        .collect();
    let all_waiting = !workers_alive.is_empty()
        && workers_alive.iter().all(|m| m.state == MemberState::Waiting)
        && last_event_age >= idle_limit;

    let (reason, target, stalled_task_ids) =
        if !quota_blocked.is_empty() && last_event_age >= idle_limit / 2 {
            ("member_paused_quota_blocking", "coordinator", quota_blocked)
        } else if has_stale_approvals {
            ("pending_approval_timeout", "coordinator", vec![])
        } else if all_waiting {
            ("all_waiting_with_open_tasks", "coordinator", open_tasks)
        } else {
            return None;
        };

    let has_target = snap.members.iter().any(|m| {
        m.name == target && !matches!(m.state, MemberState::PausedQuota | MemberState::Killed)
    });
    if !has_target {
        return None;
    }

    Some(StallCandidate {
        reason,
        target: target.to_string(),
        stalled_task_ids,
    })
}

fn evaluate_nudge_backoff(
    nudges: &HashMap<StallKey, NudgeRecord>,
    key: &StallKey,
    latest_event_seq: i64,
    now_mono: Instant,
) -> (u32, bool, u64) {
    match nudges.get(key) {
        Some(prev) if prev.last_event_seq != latest_event_seq => {
            // Progress happened since last nudge -> reset backoff
            (1u32, true, BASE_BACKOFF_SECS)
        }
        Some(prev) => {
            let backoff =
                (BASE_BACKOFF_SECS * (1u64 << prev.attempt.saturating_sub(1).min(4)))
                    .min(MAX_BACKOFF_SECS);
            if now_mono.duration_since(prev.last_sent).as_secs() >= backoff {
                (prev.attempt + 1, true, (backoff * 2).min(MAX_BACKOFF_SECS))
            } else {
                (prev.attempt, false, backoff)
            }
        }
        None => (1u32, true, BASE_BACKOFF_SECS),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct BudgetAlertCandidate {
    pub reason: &'static str,
    pub metric: &'static str,
    pub utilization_pct: f64,
    pub message: String,
}

pub fn detect_budget_alerts(
    swarm: &Swarm,
    telemetry: &SwarmTelemetry,
) -> Vec<BudgetAlertCandidate> {
    if swarm.status != SwarmStatus::Active {
        return Vec::new();
    }

    let mut alerts = Vec::new();
    if let Some(limit) = swarm.cost_budget_usd.filter(|b| *b > 0.0) {
        let pct = (telemetry.total_cost_usd * 100.0) / limit;
        if pct >= 100.0 {
            alerts.push(BudgetAlertCandidate {
                reason: "cost_budget_100pct",
                metric: "cost_usd",
                utilization_pct: pct,
                message: format!(
                    "@coordinator [budget alert] USD cost budget reached/exceeded: ${:.4} / ${:.4} ({:.1}%). Pause non-critical workers or raise cost_budget_usd.",
                    telemetry.total_cost_usd, limit, pct
                ),
            });
        } else if pct >= 90.0 {
            alerts.push(BudgetAlertCandidate {
                reason: "cost_budget_90pct",
                metric: "cost_usd",
                utilization_pct: pct,
                message: format!(
                    "@coordinator [budget alert] USD cost budget crossed 90%: ${:.4} / ${:.4} ({:.1}%). Shift routine work to lower-cost models.",
                    telemetry.total_cost_usd, limit, pct
                ),
            });
        }
    }

    if let Some(limit) = swarm.token_budget.filter(|b| *b > 0) {
        let pct = (telemetry.total_tokens as f64 * 100.0) / (limit as f64);
        if telemetry.total_tokens >= limit {
            alerts.push(BudgetAlertCandidate {
                reason: "token_budget_100pct",
                metric: "tokens",
                utilization_pct: pct,
                message: format!(
                    "@coordinator [budget alert] Token budget reached/exceeded: {} / {} tokens ({:.1}%). Save checkpoints and pause non-critical workers.",
                    telemetry.total_tokens, limit, pct
                ),
            });
        } else if telemetry.total_tokens.saturating_mul(10) >= limit.saturating_mul(9) {
            alerts.push(BudgetAlertCandidate {
                reason: "token_budget_90pct",
                metric: "tokens",
                utilization_pct: pct,
                message: format!(
                    "@coordinator [budget alert] Token budget crossed 90%: {} / {} tokens ({:.1}%). Prefer compact checkpoints and delta reads.",
                    telemetry.total_tokens, limit, pct
                ),
            });
        }
    }

    alerts
}

fn check_budgets(state: &AppState, sent_alerts: &mut HashSet<(String, &'static str)>) {
    let Ok(summaries) = repo::list_swarms(&state.db, Some(SwarmStatus::Active)) else {
        return;
    };

    for summary in summaries {
        let swarm = &summary.swarm;
        if swarm.cost_budget_usd.is_none() && swarm.token_budget.is_none() {
            continue;
        }
        let Ok(telemetry) = v2_repo::get_swarm_telemetry(&state.db, &swarm.swarm_id) else {
            continue;
        };

        let alerts = detect_budget_alerts(swarm, &telemetry);
        let sid = swarm.swarm_id.clone();

        if !alerts.iter().any(|a| a.metric == "cost_usd") {
            sent_alerts.remove(&(sid.clone(), "cost_budget_90pct"));
            sent_alerts.remove(&(sid.clone(), "cost_budget_100pct"));
        }
        if !alerts.iter().any(|a| a.metric == "tokens") {
            sent_alerts.remove(&(sid.clone(), "token_budget_90pct"));
            sent_alerts.remove(&(sid.clone(), "token_budget_100pct"));
        }

        for alert in alerts {
            let key = (sid.clone(), alert.reason);
            if !sent_alerts.insert(key.clone()) {
                continue;
            }
            match repo::post_board(
                &state.db,
                &PostBoardRequest {
                    swarm_id: sid.clone(),
                    author: Some("monitor".to_string()),
                    kind: PostKind::Alert,
                    body: alert.message,
                    task_id: None,
                    reply_to_seq: None,
                    metadata: Some(json!({
                        "source": "watchdog_budget",
                        "reason": alert.reason,
                        "metric": alert.metric,
                        "utilization_pct": alert.utilization_pct,
                        "total_tokens": telemetry.total_tokens,
                        "token_budget": swarm.token_budget,
                        "total_cost_usd": telemetry.total_cost_usd,
                        "cost_budget_usd": swarm.cost_budget_usd,
                    })),
                    client_request_id: None,
                },
            ) {
                Ok(outcome) => {
                    state.publish_events(&outcome.events);
                    state.wake_dispatcher.enqueue_from_post(
                        &state.db,
                        Some(&state.event_hub),
                        &outcome.data.post,
                        &outcome.data.wake_targets,
                    );
                }
                Err(err) => {
                    sent_alerts.remove(&key);
                    tracing::warn!(error = %err, "watchdog failed to emit budget alert");
                }
            }
        }
    }
}

pub fn spawn_watchdog(state: AppState) {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(TICK_SECS));
        let mut nudges: HashMap<StallKey, NudgeRecord> = HashMap::new();
        let mut budget_alerts: HashSet<(String, &'static str)> = HashSet::new();

        loop {
            tokio::select! {
                _ = state.shutdown_token.cancelled() => break,
                _ = interval.tick() => {
                    check_stalls(&state, &mut nudges);
                    check_budgets(&state, &mut budget_alerts);
                    check_idle_exit(&state);
                }
            }
        }
    });
}

fn check_stalls(state: &AppState, nudges: &mut HashMap<StallKey, NudgeRecord>) {
    check_stalls_at(state, nudges, chrono::Utc::now());
}

fn check_stalls_at(
    state: &AppState,
    nudges: &mut HashMap<StallKey, NudgeRecord>,
    now_utc: chrono::DateTime<chrono::Utc>,
) {
    let Ok(summaries) = repo::list_swarms(&state.db, Some(SwarmStatus::Active)) else {
        return;
    };
    let now_mono = Instant::now();

    for summary in summaries {
        if !summary.swarm.auto_monitor_enabled {
            continue;
        }
        let Ok(snap) = repo::get_snapshot(&state.db, &summary.swarm.swarm_id) else {
            continue;
        };

        let Some(candidate) = detect_stall(&snap, now_utc) else {
            continue;
        };

        let key = StallKey {
            swarm_id: snap.swarm.swarm_id.clone(),
            reason: candidate.reason,
            target: candidate.target.clone(),
        };

        let (attempt, should_send, next_backoff) =
            evaluate_nudge_backoff(nudges, &key, snap.latest_event_seq, now_mono);

        if should_send {
            match repo::emit_monitor_nudge(
                &state.db,
                &snap.swarm.swarm_id,
                &candidate.target,
                candidate.reason,
                attempt,
                next_backoff,
                &candidate.stalled_task_ids,
            ) {
                Ok(outcome) => {
                    let latest = outcome
                        .events
                        .last()
                        .map(|e| e.event_seq)
                        .unwrap_or(snap.latest_event_seq);
                    nudges.insert(
                        key,
                        NudgeRecord {
                            attempt,
                            last_sent: now_mono,
                            last_event_seq: latest,
                        },
                    );
                    state.publish_events(&outcome.events);
                    state.wake_dispatcher.enqueue_from_post(
                        &state.db,
                        Some(&state.event_hub),
                        &outcome.data.post,
                        &outcome.data.wake_targets,
                    );
                }
                Err(err) => {
                    tracing::warn!(error = %err, "monitor failed to emit nudge");
                }
            }
        }
    }
}

fn check_idle_exit(state: &AppState) {
    if state.idle_timeout_secs == 0 {
        return;
    }
    if state.active_ws_clients.load(Ordering::Relaxed) > 0 {
        return;
    }
    let last = state.last_activity_epoch_secs.load(Ordering::Relaxed);
    let elapsed = chrono::Utc::now().timestamp().saturating_sub(last);
    if elapsed < state.idle_timeout_secs as i64 {
        return;
    }
    let active_swarms = repo::list_swarms(&state.db, Some(SwarmStatus::Active))
        .map(|v| v.len())
        .unwrap_or(1);
    if active_swarms == 0 {
        tracing::info!(elapsed_secs = elapsed, "idle timeout reached with no active swarms; shutting down");
        state.shutdown_token.cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use t3_swarm_core::{
        repo::{AddMemberRequest, CreateTaskRequest, InitSwarmRequest, UpdateMemberRequest, UpdateTaskRequest},
        SwarmDb, WorkspaceMode,
    };

    fn base_snapshot() -> (SwarmSnapshot, String) {
        let db = SwarmDb::open_in_memory().unwrap();
        let swarm = repo::init_swarm(
            &db,
            &InitSwarmRequest {
                title: "Watchdog Test Swarm".into(),
                monitor_idle_secs: Some(60),
                auto_monitor_enabled: Some(true),
                ..Default::default()
            },
        )
        .unwrap()
        .data;
        let sid = swarm.swarm_id.clone();

        repo::add_members(
            &db,
            &AddMemberRequest {
                swarm_id: sid.clone(),
                name: "coordinator".into(),
                role: MemberRole::Coordinator,
                group_name: None,
                count: None,
                tasks: None,
                workspace_mode: Some(WorkspaceMode::Shared),
                worktree_path: None,
                worktree_branch: None,
                provider: None,
                model: None,
                model_options: None,
                t3_thread_id: Some("thr_coord".into()),
                t3_task_id: None,
                brief: String::new(),
                post_brief: Some(false),
                metadata: None,
                client_request_id: None,
                parent_member: None,
                can_spawn_helpers: None,
                profile_id: None,
                forked_from_member: None,
            },
        )
        .unwrap();
        repo::add_members(
            &db,
            &AddMemberRequest {
                swarm_id: sid.clone(),
                name: "worker-1".into(),
                role: MemberRole::Worker,
                group_name: None,
                count: None,
                tasks: None,
                workspace_mode: Some(WorkspaceMode::Shared),
                worktree_path: None,
                worktree_branch: None,
                provider: None,
                model: None,
                model_options: None,
                t3_thread_id: Some("thr_w1".into()),
                t3_task_id: None,
                brief: String::new(),
                post_brief: Some(false),
                metadata: None,
                client_request_id: None,
                parent_member: None,
                can_spawn_helpers: None,
                profile_id: None,
                forked_from_member: None,
            },
        )
        .unwrap();

        let task = repo::create_task(
            &db,
            &CreateTaskRequest {
                swarm_id: sid.clone(),
                task_id: None,
                parent_task_id: None,
                title: "Implement feature".into(),
                description: String::new(),
                priority: Some(1),
                owner: Some("worker-1".into()),
                reviewer: None,
                owned_paths: vec![],
                verification_cmd: None,
                max_attempts: None,
                depends_on: vec![],
                metadata: None,
                client_request_id: None,
                stage: None,
                merge_status: None,
                branch_name: None,
                head_sha: None,
                pr_url: None,
            },
        )
        .unwrap()
        .data;

        repo::update_task(
            &db,
            &UpdateTaskRequest {
                expected_status: None,
                swarm_id: sid.clone(),
                task_id: task.task_id.clone(),
                title: None,
                description: None,
                status: Some(TaskStatus::InProgress),
                priority: None,
                owner: None,
                reviewer: None,
                owned_paths: None,
                verification_cmd: None,
                attempt_count: None,
                max_attempts: None,
                blocked_reason: None,
                result_summary: None,
                metadata: None,
                client_request_id: None,
                stage: None,
                merge_status: None,
                branch_name: None,
                head_sha: None,
                pr_url: None,
            },
        )
        .unwrap();

        repo::update_member(
            &db,
            &UpdateMemberRequest {
                swarm_id: sid.clone(),
                member: "coordinator".into(),
                state: Some(MemberState::Active),
                group_name: None,
                workspace_mode: None,
                worktree_path: None,
                worktree_branch: None,
                has_unlanded_changes: None,
                provider: None,
                model: None,
                model_options: None,
                t3_thread_id: None,
                t3_task_id: None,
                pending_approval_count: None,
                quota_reason: None,
                brief: None,
                metadata: None,
                profile_id: None,
                client_request_id: None,
            },
        )
        .unwrap();

        (repo::get_snapshot(&db, &sid).unwrap(), task.task_id)
    }

    fn set_last_event_age(snap: &mut SwarmSnapshot, now: chrono::DateTime<chrono::Utc>, age_secs: i64) {
        if let Some(last) = snap.events.last_mut() {
            last.created_at = (now - chrono::Duration::seconds(age_secs))
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        }
    }

    #[test]
    fn detects_member_paused_quota_blocking() {
        let now = chrono::Utc::now();
        let (mut snap, task_id) = base_snapshot();
        if let Some(worker) = snap.members.iter_mut().find(|m| m.name == "worker-1") {
            worker.state = MemberState::PausedQuota;
        }
        // idle_limit = 60s, half = 30s
        set_last_event_age(&mut snap, now, 20);
        assert_eq!(detect_stall(&snap, now), None);

        set_last_event_age(&mut snap, now, 35);
        assert_eq!(
            detect_stall(&snap, now),
            Some(StallCandidate {
                reason: "member_paused_quota_blocking",
                target: "coordinator".to_string(),
                stalled_task_ids: vec![task_id],
            })
        );
    }

    #[test]
    fn detects_pending_approval_timeout() {
        let now = chrono::Utc::now();
        let (mut snap, _) = base_snapshot();
        if let Some(worker) = snap.members.iter_mut().find(|m| m.name == "worker-1") {
            worker.pending_approval_count = 1;
        }
        set_last_event_age(&mut snap, now, 45);
        assert_eq!(detect_stall(&snap, now), None);

        set_last_event_age(&mut snap, now, 65);
        assert_eq!(
            detect_stall(&snap, now),
            Some(StallCandidate {
                reason: "pending_approval_timeout",
                target: "coordinator".to_string(),
                stalled_task_ids: vec![],
            })
        );
    }

    #[test]
    fn detects_all_waiting_with_open_tasks() {
        let now = chrono::Utc::now();
        let (mut snap, task_id) = base_snapshot();
        for m in &mut snap.members {
            m.state = MemberState::Waiting;
        }
        set_last_event_age(&mut snap, now, 59);
        assert_eq!(detect_stall(&snap, now), None);

        set_last_event_age(&mut snap, now, 60);
        assert_eq!(
            detect_stall(&snap, now),
            Some(StallCandidate {
                reason: "all_waiting_with_open_tasks",
                target: "coordinator".to_string(),
                stalled_task_ids: vec![task_id],
            })
        );
    }

    #[test]
    fn resets_backoff_when_last_event_seq_advances() {
        let key = StallKey {
            swarm_id: "swm_test00000001".to_string(),
            reason: "all_waiting_with_open_tasks",
            target: "coordinator".to_string(),
        };
        let t0 = Instant::now();
        let mut nudges = HashMap::new();

        // First nudge always fires with base backoff
        assert_eq!(evaluate_nudge_backoff(&nudges, &key, 10, t0), (1, true, BASE_BACKOFF_SECS));
        nudges.insert(
            key.clone(),
            NudgeRecord {
                attempt: 1,
                last_sent: t0,
                last_event_seq: 10,
            },
        );

        // Same event_seq within backoff -> suppressed
        assert_eq!(
            evaluate_nudge_backoff(&nudges, &key, 10, t0 + Duration::from_secs(60)),
            (1, false, BASE_BACKOFF_SECS)
        );

        // Same event_seq after base backoff -> attempt increments & doubles next backoff
        assert_eq!(
            evaluate_nudge_backoff(&nudges, &key, 10, t0 + Duration::from_secs(BASE_BACKOFF_SECS)),
            (2, true, BASE_BACKOFF_SECS * 2)
        );

        // Simulate attempt 2 stored; still same seq -> next backoff is 240s
        nudges.insert(
            key.clone(),
            NudgeRecord {
                attempt: 2,
                last_sent: t0,
                last_event_seq: 10,
            },
        );
        assert_eq!(
            evaluate_nudge_backoff(&nudges, &key, 10, t0 + Duration::from_secs(150)),
            (2, false, BASE_BACKOFF_SECS * 2)
        );

        // New event_seq -> resets attempt back to 1 and fires immediately
        assert_eq!(
            evaluate_nudge_backoff(&nudges, &key, 11, t0 + Duration::from_secs(150)),
            (1, true, BASE_BACKOFF_SECS)
        );
    }

    #[tokio::test]
    async fn check_stalls_dispatches_monitor_nudge_to_wake_bridge() {
        use std::future::Future;
        use std::pin::Pin;
        use std::sync::{Arc, Mutex};
        use tokio_util::sync::CancellationToken;
        use crate::wake_bridge::{WakeBridge, WakeDispatcher, WakeGuardConfig, WakeMode, WakeRequest, WakeSendMode};

        #[derive(Clone, Default)]
        struct RecordingBridge {
            calls: Arc<Mutex<Vec<WakeRequest>>>,
        }

        impl WakeBridge for RecordingBridge {
            fn send_wake<'a>(
                &'a self,
                req: &'a WakeRequest,
            ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>> {
                let calls = self.calls.clone();
                let cloned = req.clone();
                Box::pin(async move {
                    calls.lock().unwrap().push(cloned);
                    Ok(())
                })
            }
        }

        // Scenario 1: coordinator Active, worker paused_quota blocking -> WakeSendMode::Steer
        let bridge_active = RecordingBridge::default();
        let db1 = SwarmDb::open_in_memory().unwrap();
        let sw1 = repo::init_swarm(
            &db1,
            &InitSwarmRequest {
                title: "Watchdog Bridge Steer".into(),
                monitor_idle_secs: Some(60),
                auto_monitor_enabled: Some(true),
                ..Default::default()
            },
        )
        .unwrap()
        .data;
        repo::add_members(
            &db1,
            &AddMemberRequest {
                swarm_id: sw1.swarm_id.clone(),
                name: "coordinator".into(),
                role: MemberRole::Coordinator,
                group_name: None,
                count: None,
                tasks: None,
                workspace_mode: Some(WorkspaceMode::Shared),
                worktree_path: None,
                worktree_branch: None,
                provider: None,
                model: None,
                model_options: None,
                t3_thread_id: Some("thr_coord".into()),
                t3_task_id: None,
                brief: String::new(),
                post_brief: Some(false),
                metadata: None,
                client_request_id: None,
                parent_member: None,
                can_spawn_helpers: None,
                profile_id: None,
                forked_from_member: None,
            },
        )
        .unwrap();
        repo::add_members(
            &db1,
            &AddMemberRequest {
                swarm_id: sw1.swarm_id.clone(),
                name: "worker-1".into(),
                role: MemberRole::Worker,
                group_name: None,
                count: None,
                tasks: None,
                workspace_mode: Some(WorkspaceMode::Shared),
                worktree_path: None,
                worktree_branch: None,
                provider: None,
                model: None,
                model_options: None,
                t3_thread_id: Some("thr_w1".into()),
                t3_task_id: None,
                brief: String::new(),
                post_brief: Some(false),
                metadata: None,
                client_request_id: None,
                parent_member: None,
                can_spawn_helpers: None,
                profile_id: None,
                forked_from_member: None,
            },
        )
        .unwrap();
        let t1 = repo::create_task(
            &db1,
            &CreateTaskRequest {
                swarm_id: sw1.swarm_id.clone(),
                task_id: None,
                parent_task_id: None,
                title: "Blocked task".into(),
                description: String::new(),
                priority: Some(1),
                owner: Some("worker-1".into()),
                reviewer: None,
                owned_paths: vec![],
                verification_cmd: None,
                max_attempts: None,
                depends_on: vec![],
                metadata: None,
                client_request_id: None,
                stage: None,
                merge_status: None,
                branch_name: None,
                head_sha: None,
                pr_url: None,
            },
        )
        .unwrap()
        .data;
        repo::update_task(
            &db1,
            &UpdateTaskRequest {
                expected_status: None,
                swarm_id: sw1.swarm_id.clone(),
                task_id: t1.task_id,
                title: None,
                description: None,
                status: Some(TaskStatus::InProgress),
                priority: None,
                owner: None,
                reviewer: None,
                owned_paths: None,
                verification_cmd: None,
                attempt_count: None,
                max_attempts: None,
                blocked_reason: None,
                result_summary: None,
                metadata: None,
                client_request_id: None,
                stage: None,
                merge_status: None,
                branch_name: None,
                head_sha: None,
                pr_url: None,
            },
        )
        .unwrap();
        repo::update_member(
            &db1,
            &UpdateMemberRequest {
                swarm_id: sw1.swarm_id.clone(),
                member: "coordinator".into(),
                state: Some(MemberState::Active),
                group_name: None,
                workspace_mode: None,
                worktree_path: None,
                worktree_branch: None,
                has_unlanded_changes: None,
                provider: None,
                model: None,
                model_options: None,
                t3_thread_id: None,
                t3_task_id: None,
                pending_approval_count: None,
                quota_reason: None,
                brief: None,
                metadata: None,
                profile_id: None,
                client_request_id: None,
            },
        )
        .unwrap();
        repo::update_member(
            &db1,
            &UpdateMemberRequest {
                swarm_id: sw1.swarm_id.clone(),
                member: "worker-1".into(),
                state: Some(MemberState::PausedQuota),
                group_name: None,
                workspace_mode: None,
                worktree_path: None,
                worktree_branch: None,
                has_unlanded_changes: None,
                provider: None,
                model: None,
                model_options: None,
                t3_thread_id: None,
                t3_task_id: None,
                pending_approval_count: None,
                quota_reason: Some("429".into()),
                brief: None,
                metadata: None,
                profile_id: None,
                client_request_id: None,
            },
        )
        .unwrap();

        let mut st1 = AppState::new(db1, "tok".into(), 0, CancellationToken::new());
        st1.wake_dispatcher = WakeDispatcher::with_bridge(
            WakeMode::Bridge,
            WakeGuardConfig {
                debounce: Duration::from_millis(20),
                ..Default::default()
            },
            Arc::new(bridge_active.clone()),
        );
        let mut nudges1 = HashMap::new();
        check_stalls_at(&st1, &mut nudges1, chrono::Utc::now() + chrono::Duration::seconds(90));
        tokio::time::sleep(Duration::from_millis(80)).await;
        let recorded1 = bridge_active.calls.lock().unwrap().clone();
        assert_eq!(recorded1.len(), 1);
        assert_eq!(recorded1[0].member_name, "coordinator");
        assert_eq!(recorded1[0].mode, WakeSendMode::Steer);

        // Scenario 2: all waiting -> WakeSendMode::Auto
        let bridge_wait = RecordingBridge::default();
        let db2 = SwarmDb::open_in_memory().unwrap();
        let sw2 = repo::init_swarm(
            &db2,
            &InitSwarmRequest {
                title: "Watchdog Bridge Auto".into(),
                monitor_idle_secs: Some(60),
                auto_monitor_enabled: Some(true),
                ..Default::default()
            },
        )
        .unwrap()
        .data;
        repo::add_members(
            &db2,
            &AddMemberRequest {
                swarm_id: sw2.swarm_id.clone(),
                name: "coordinator".into(),
                role: MemberRole::Coordinator,
                group_name: None,
                count: None,
                tasks: None,
                workspace_mode: Some(WorkspaceMode::Shared),
                worktree_path: None,
                worktree_branch: None,
                provider: None,
                model: None,
                model_options: None,
                t3_thread_id: Some("thr_coord2".into()),
                t3_task_id: None,
                brief: String::new(),
                post_brief: Some(false),
                metadata: None,
                client_request_id: None,
                parent_member: None,
                can_spawn_helpers: None,
                profile_id: None,
                forked_from_member: None,
            },
        )
        .unwrap();
        repo::create_task(
            &db2,
            &CreateTaskRequest {
                swarm_id: sw2.swarm_id.clone(),
                task_id: None,
                parent_task_id: None,
                title: "Open task".into(),
                description: String::new(),
                priority: Some(1),
                owner: None,
                reviewer: None,
                owned_paths: vec![],
                verification_cmd: None,
                max_attempts: None,
                depends_on: vec![],
                metadata: None,
                client_request_id: None,
                stage: None,
                merge_status: None,
                branch_name: None,
                head_sha: None,
                pr_url: None,
            },
        )
        .unwrap();
        repo::update_member(
            &db2,
            &UpdateMemberRequest {
                swarm_id: sw2.swarm_id.clone(),
                member: "coordinator".into(),
                state: Some(MemberState::Waiting),
                group_name: None,
                workspace_mode: None,
                worktree_path: None,
                worktree_branch: None,
                has_unlanded_changes: None,
                provider: None,
                model: None,
                model_options: None,
                t3_thread_id: None,
                t3_task_id: None,
                pending_approval_count: None,
                quota_reason: None,
                brief: None,
                metadata: None,
                profile_id: None,
                client_request_id: None,
            },
        )
        .unwrap();
        let mut st2 = AppState::new(db2, "tok".into(), 0, CancellationToken::new());
        st2.wake_dispatcher = WakeDispatcher::with_bridge(
            WakeMode::Bridge,
            WakeGuardConfig {
                debounce: Duration::from_millis(20),
                ..Default::default()
            },
            Arc::new(bridge_wait.clone()),
        );
        let mut nudges2 = HashMap::new();
        check_stalls_at(&st2, &mut nudges2, chrono::Utc::now() + chrono::Duration::seconds(90));
        tokio::time::sleep(Duration::from_millis(80)).await;
        let recorded2 = bridge_wait.calls.lock().unwrap().clone();
        assert_eq!(recorded2.len(), 1);
        assert_eq!(recorded2[0].member_name, "coordinator");
        assert_eq!(recorded2[0].mode, WakeSendMode::Auto);
    }

    #[test]
    fn detects_budget_alerts_at_90_and_100_percent() {
        let (snap, _) = base_snapshot();
        let mut swarm = snap.swarm;
        swarm.cost_budget_usd = Some(10.0);
        swarm.token_budget = Some(10_000);

        let make_telemetry = |total_tokens: i64, total_cost_usd: f64| SwarmTelemetry {
            swarm_id: swarm.swarm_id.clone(),
            turns: 1,
            input_tokens: total_tokens,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
            output_tokens: 0,
            reasoning_tokens: 0,
            total_tokens,
            cache_hit_pct: 0.0,
            total_cost_usd,
            cost_budget_usd: swarm.cost_budget_usd,
            cost_budget_pct: None,
            token_budget: swarm.token_budget,
            token_budget_pct: None,
            by_member: vec![],
            optimization_hints: vec![],
        };

        // Below 90% -> no alerts
        assert!(detect_budget_alerts(&swarm, &make_telemetry(8_999, 8.99)).is_empty());

        // At 90% -> warn alerts for both metrics
        let alerts_90 = detect_budget_alerts(&swarm, &make_telemetry(9_000, 9.0));
        let reasons_90: Vec<&str> = alerts_90.iter().map(|a| a.reason).collect();
        assert_eq!(reasons_90, vec!["cost_budget_90pct", "token_budget_90pct"]);

        // At 100%+ -> reached/exceeded alerts for both metrics
        let alerts_100 = detect_budget_alerts(&swarm, &make_telemetry(10_000, 10.5));
        let reasons_100: Vec<&str> = alerts_100.iter().map(|a| a.reason).collect();
        assert_eq!(reasons_100, vec!["cost_budget_100pct", "token_budget_100pct"]);

        // Paused swarm -> suppressed
        swarm.status = SwarmStatus::Paused;
        assert!(detect_budget_alerts(&swarm, &make_telemetry(12_000, 15.0)).is_empty());
    }

    #[tokio::test]
    async fn check_budgets_emits_alert_once_and_wakes_coordinator() {
        use std::future::Future;
        use std::pin::Pin;
        use std::sync::{Arc, Mutex};
        use tokio_util::sync::CancellationToken;
        use crate::wake_bridge::{WakeBridge, WakeDispatcher, WakeGuardConfig, WakeMode, WakeRequest};

        #[derive(Clone, Default)]
        struct RecordingBridge {
            calls: Arc<Mutex<Vec<WakeRequest>>>,
        }

        impl WakeBridge for RecordingBridge {
            fn send_wake<'a>(
                &'a self,
                req: &'a WakeRequest,
            ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>> {
                let calls = self.calls.clone();
                let cloned = req.clone();
                Box::pin(async move {
                    calls.lock().unwrap().push(cloned);
                    Ok(())
                })
            }
        }

        let db = SwarmDb::open_in_memory().unwrap();
        let sw = repo::init_swarm(
            &db,
            &InitSwarmRequest {
                title: "Budget Guard Swarm".into(),
                token_budget: Some(10_000),
                cost_budget_usd: Some(1.00),
                ..Default::default()
            },
        )
        .unwrap()
        .data;
        repo::add_members(
            &db,
            &AddMemberRequest {
                swarm_id: sw.swarm_id.clone(),
                name: "coordinator".into(),
                role: MemberRole::Coordinator,
                group_name: None,
                count: None,
                tasks: None,
                workspace_mode: Some(WorkspaceMode::Shared),
                worktree_path: None,
                worktree_branch: None,
                provider: Some("anthropic".into()),
                model: Some("claude-sonnet-4".into()),
                model_options: None,
                t3_thread_id: Some("thr_coord_budget".into()),
                t3_task_id: None,
                brief: String::new(),
                post_brief: Some(false),
                metadata: None,
                client_request_id: None,
                parent_member: None,
                can_spawn_helpers: None,
                profile_id: None,
                forked_from_member: None,
            },
        )
        .unwrap();

        let bridge = RecordingBridge::default();
        let mut state = AppState::new(db, "tok".into(), 0, CancellationToken::new());
        state.wake_dispatcher = WakeDispatcher::with_bridge(
            WakeMode::Bridge,
            WakeGuardConfig {
                debounce: Duration::from_millis(20),
                ..Default::default()
            },
            Arc::new(bridge.clone()),
        );
        let mut sent_alerts = HashSet::new();

        // Usage below 90% -> no alert emitted
        v2_repo::record_usage(
            &state.db,
            &v2_repo::RecordUsageRequest {
                swarm_id: sw.swarm_id.clone(),
                member: Some("coordinator".into()),
                task_id: None,
                provider: Some("anthropic".into()),
                model: Some("claude-sonnet-4".into()),
                source: Some("manual".into()),
                turn_ref: Some("turn-1".into()),
                input_tokens: 5_000,
                cache_read_tokens: 0,
                cache_write_tokens: 0,
                output_tokens: 0,
                reasoning_tokens: 0,
                cost_usd: Some(0.50),
            },
        )
        .unwrap();
        check_budgets(&state, &mut sent_alerts);
        let (posts_before, _) = repo::read_board(&state.db, &sw.swarm_id, Some(0), Some(50), Some(PostKind::Alert), None, None, false).unwrap();
        assert!(posts_before.is_empty());

        // Push both tokens and USD cost above 90% -> alerts posted and coordinator woken
        v2_repo::record_usage(
            &state.db,
            &v2_repo::RecordUsageRequest {
                swarm_id: sw.swarm_id.clone(),
                member: Some("coordinator".into()),
                task_id: None,
                provider: Some("anthropic".into()),
                model: Some("claude-sonnet-4".into()),
                source: Some("manual".into()),
                turn_ref: Some("turn-2".into()),
                input_tokens: 4_100,
                cache_read_tokens: 0,
                cache_write_tokens: 0,
                output_tokens: 0,
                reasoning_tokens: 0,
                cost_usd: Some(0.41),
            },
        )
        .unwrap();
        check_budgets(&state, &mut sent_alerts);
        tokio::time::sleep(Duration::from_millis(80)).await;

        let (posts_after, _) = repo::read_board(&state.db, &sw.swarm_id, Some(0), Some(50), Some(PostKind::Alert), None, None, false).unwrap();
        assert_eq!(posts_after.len(), 2);
        let reasons: HashSet<&str> = posts_after
            .iter()
            .filter_map(|p| p.metadata.get("reason").and_then(|v| v.as_str()))
            .collect();
        assert!(reasons.contains("cost_budget_90pct"));
        assert!(reasons.contains("token_budget_90pct"));
        let recorded = bridge.calls.lock().unwrap().clone();
        assert_eq!(recorded.len(), 1);
        assert_eq!(recorded[0].member_name, "coordinator");

        // Second check without threshold change must not duplicate alerts
        check_budgets(&state, &mut sent_alerts);
        tokio::time::sleep(Duration::from_millis(60)).await;
        let (posts_repeat, _) = repo::read_board(&state.db, &sw.swarm_id, Some(0), Some(50), Some(PostKind::Alert), None, None, false).unwrap();
        assert_eq!(posts_repeat.len(), 2);
        assert_eq!(bridge.calls.lock().unwrap().len(), 1);
    }
}
