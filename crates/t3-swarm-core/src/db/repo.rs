use std::collections::{BTreeMap, HashSet};

use rusqlite::{params, Connection, OptionalExtension, Row, Transaction};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::bounce::evaluate_bounce;
use crate::dag::{check_add_dependency, ready_tasks};
use crate::db::SwarmDb;
use crate::domain::*;
use crate::error::CoreError;
use crate::ids::*;
use crate::mention::{parse_mentions, resolve_mentions};
use crate::optimizer::{CpmTask, compute_cpm_schedule};
use crate::resource_governor::WorkloadTier;
use crate::state_machine::*;

#[derive(Debug, Clone)]
pub struct MutationOutcome<T> {
    pub data: T,
    pub events: Vec<EventEnvelope>,
    pub idempotent_replay: bool,
}

fn canonicalize_json(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut sorted = BTreeMap::new();
            for (k, v) in map {
                sorted.insert(k.clone(), canonicalize_json(v));
            }
            Value::Object(sorted.into_iter().collect())
        }
        Value::Array(arr) => Value::Array(arr.iter().map(canonicalize_json).collect()),
        other => other.clone(),
    }
}

fn hash_request<T: Serialize>(req: &T) -> Result<String, CoreError> {
    let mut v = serde_json::to_value(req)?;
    if let Value::Object(map) = &mut v {
        map.remove("client_request_id");
    }
    let canon = serde_json::to_string(&canonicalize_json(&v))?;
    let digest = Sha256::digest(canon.as_bytes());
    Ok(hex::encode(digest))
}

fn check_idempotency<R: DeserializeOwned>(
    tx: &Transaction<'_>,
    tool_name: &str,
    scope_id: &str,
    client_request_id: Option<&str>,
    req_hash: &str,
) -> Result<Option<R>, CoreError> {
    let Some(key) = client_request_id else {
        return Ok(None);
    };
    validate_client_request_id(key)?;
    let row: Option<(String, String)> = tx
        .query_row(
            "SELECT request_hash, response_json FROM idempotency_keys
             WHERE tool_name = ?1 AND scope_id = ?2 AND client_request_id = ?3",
            params![tool_name, scope_id, key],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    if let Some((stored_hash, resp_json)) = row {
        if stored_hash != req_hash {
            return Err(CoreError::IdempotencyConflict(format!(
                "client_request_id '{key}' reused with different payload"
            )));
        }
        let data: R = serde_json::from_str(&resp_json)?;
        return Ok(Some(data));
    }
    Ok(None)
}

fn save_idempotency<R: Serialize>(
    tx: &Transaction<'_>,
    tool_name: &str,
    scope_id: &str,
    client_request_id: Option<&str>,
    req_hash: &str,
    data: &R,
    now: &str,
) -> Result<(), CoreError> {
    let Some(key) = client_request_id else {
        return Ok(());
    };
    tx.execute(
        "INSERT INTO idempotency_keys (tool_name, scope_id, client_request_id, request_hash, response_json, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            tool_name,
            scope_id,
            key,
            req_hash,
            serde_json::to_string(data)?,
            now
        ],
    )?;
    Ok(())
}

fn alloc_post_seq(tx: &Transaction<'_>, swarm_id: &str, now: &str) -> Result<i64, CoreError> {
    tx.query_row(
        "UPDATE swarms SET next_post_seq = next_post_seq + 1, updated_at = ?2
         WHERE swarm_id = ?1 RETURNING next_post_seq",
        params![swarm_id, now],
        |r| r.get(0),
    )
    .map_err(|e| match e {
        rusqlite::Error::QueryReturnedNoRows => CoreError::SwarmNotFound(swarm_id.to_string()),
        other => CoreError::Sqlite(other),
    })
}

fn alloc_task_num(tx: &Transaction<'_>, swarm_id: &str, now: &str) -> Result<i64, CoreError> {
    tx.query_row(
        "UPDATE swarms SET next_task_num = next_task_num + 1, updated_at = ?2
         WHERE swarm_id = ?1 RETURNING next_task_num",
        params![swarm_id, now],
        |r| r.get(0),
    )
    .map_err(|e| match e {
        rusqlite::Error::QueryReturnedNoRows => CoreError::SwarmNotFound(swarm_id.to_string()),
        other => CoreError::Sqlite(other),
    })
}

fn append_event(
    tx: &Transaction<'_>,
    swarm_id: &str,
    event_type: EventType,
    actor_member_id: Option<&str>,
    entity_id: Option<&str>,
    payload: Value,
    now: &str,
) -> Result<EventEnvelope, CoreError> {
    let event_seq: i64 = tx.query_row(
        "UPDATE swarms SET next_event_seq = next_event_seq + 1, updated_at = ?2
         WHERE swarm_id = ?1 RETURNING next_event_seq",
        params![swarm_id, now],
        |r| r.get(0),
    )?;
    tx.execute(
        "INSERT INTO events (swarm_id, event_seq, event_type, actor_member_id, entity_id, payload_json, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            swarm_id,
            event_seq,
            event_type.as_str(),
            actor_member_id,
            entity_id,
            serde_json::to_string(&payload)?,
            now
        ],
    )?;
    Ok(EventEnvelope {
        swarm_id: swarm_id.to_string(),
        event_seq,
        event_type,
        actor_member_id: actor_member_id.map(str::to_string),
        entity_id: entity_id.map(str::to_string),
        payload,
        created_at: now.to_string(),
    })
}

fn map_swarm(row: &Row<'_>) -> rusqlite::Result<Swarm> {
    let status_s: String = row.get("status")?;
    let ws_s: String = row.get("default_workspace_mode")?;
    let meta_s: String = row.get("metadata_json")?;
    let qp_s: String = row.get("quota_policy_json").unwrap_or_else(|_| "{}".to_string());
    Ok(Swarm {
        swarm_id: row.get("swarm_id")?,
        title: row.get("title")?,
        goal: row.get("goal")?,
        status: SwarmStatus::parse(&status_s).unwrap_or(SwarmStatus::Active),
        repo_root: row.get("repo_root")?,
        base_branch: row.get("base_branch")?,
        max_bounce_budget: row.get::<_, i64>("max_bounce_budget")? as u32,
        bounce_window_secs: row.get::<_, i64>("bounce_window_secs")? as u32,
        monitor_idle_secs: row.get::<_, i64>("monitor_idle_secs")? as u32,
        auto_monitor_enabled: row.get::<_, i64>("auto_monitor_enabled")? != 0,
        default_workspace_mode: WorkspaceMode::parse(&ws_s).unwrap_or(WorkspaceMode::Shared),
        next_post_seq: row.get("next_post_seq")?,
        next_event_seq: row.get("next_event_seq")?,
        next_task_num: row.get("next_task_num")?,
        metadata: serde_json::from_str(&meta_s).unwrap_or_else(|_| json!({})),
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
        closed_at: row.get("closed_at")?,
        max_spawn_depth: row.get::<_, i64>("max_spawn_depth").unwrap_or(2) as u32,
        max_active_members: row.get::<_, i64>("max_active_members").unwrap_or(8) as u32,
        cost_budget_usd: row.get("cost_budget_usd").unwrap_or(None),
        token_budget: row.get("token_budget").unwrap_or(None),
        quota_policy: serde_json::from_str(&qp_s).unwrap_or_else(|_| json!({})),
        pipeline_template: row.get("pipeline_template").unwrap_or(None),
    })
}

fn map_member(row: &Row<'_>) -> rusqlite::Result<Member> {
    let role_s: String = row.get("role")?;
    let state_s: String = row.get("state")?;
    let ws_s: String = row.get("workspace_mode")?;
    let opts_s: String = row.get("model_options_json")?;
    let meta_s: String = row.get("metadata_json")?;
    Ok(Member {
        member_id: row.get("member_id")?,
        swarm_id: row.get("swarm_id")?,
        name: row.get("name")?,
        group_name: row.get("group_name")?,
        role: MemberRole::parse(&role_s).unwrap_or(MemberRole::Worker),
        state: MemberState::parse(&state_s).unwrap_or(MemberState::Waiting),
        workspace_mode: WorkspaceMode::parse(&ws_s).unwrap_or(WorkspaceMode::Shared),
        worktree_path: row.get("worktree_path")?,
        worktree_branch: row.get("worktree_branch")?,
        has_unlanded_changes: row.get::<_, i64>("has_unlanded_changes")? != 0,
        provider: row.get("provider")?,
        model: row.get("model")?,
        model_options: serde_json::from_str(&opts_s).unwrap_or_else(|_| json!({})),
        t3_thread_id: row.get("t3_thread_id")?,
        t3_task_id: row.get("t3_task_id")?,
        brief: row.get("brief")?,
        brief_post_seq: row.get("brief_post_seq")?,
        last_read_post_seq: row.get("last_read_post_seq")?,
        pending_approval_count: row.get::<_, i64>("pending_approval_count")? as u32,
        quota_reason: row.get("quota_reason")?,
        metadata: serde_json::from_str(&meta_s).unwrap_or_else(|_| json!({})),
        last_active_at: row.get("last_active_at")?,
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
        killed_at: row.get("killed_at")?,
        parent_member_id: row.get("parent_member_id").unwrap_or(None),
        spawn_depth: row.get::<_, i64>("spawn_depth").unwrap_or(0) as u32,
        can_spawn_helpers: row.get::<_, i64>("can_spawn_helpers").unwrap_or(0) != 0,
        profile_id: row.get("profile_id").unwrap_or(None),
        forked_from_member_id: row.get("forked_from_member_id").unwrap_or(None),
    })
}

fn map_task(row: &Row<'_>) -> rusqlite::Result<Task> {
    let status_s: String = row.get("status")?;
    let paths_s: String = row.get("owned_paths_json")?;
    let meta_s: String = row.get("metadata_json")?;
    Ok(Task {
        swarm_id: row.get("swarm_id")?,
        task_id: row.get("task_id")?,
        parent_task_id: row.get("parent_task_id")?,
        title: row.get("title")?,
        description: row.get("description")?,
        status: TaskStatus::parse(&status_s).unwrap_or(TaskStatus::Pending),
        priority: row.get::<_, i64>("priority")? as u8,
        owner_member_id: row.get("owner_member_id")?,
        reviewer_member_id: row.get("reviewer_member_id")?,
        owned_paths: serde_json::from_str(&paths_s).unwrap_or_default(),
        verification_cmd: row.get("verification_cmd")?,
        attempt_count: row.get::<_, i64>("attempt_count")? as u32,
        max_attempts: row.get::<_, i64>("max_attempts")? as u32,
        blocked_reason: row.get("blocked_reason")?,
        auto_blocked_by_dep: row.get::<_, i64>("auto_blocked_by_dep")? != 0,
        result_summary: row.get("result_summary")?,
        metadata: serde_json::from_str(&meta_s).unwrap_or_else(|_| json!({})),
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
        started_at: row.get("started_at")?,
        completed_at: row.get("completed_at")?,
        stage: row.get("stage").unwrap_or(None),
        merge_status: row.get::<_, String>("merge_status").unwrap_or_else(|_| "none".to_string()),
        branch_name: row.get("branch_name").unwrap_or(None),
        head_sha: row.get("head_sha").unwrap_or(None),
        pr_url: row.get("pr_url").unwrap_or(None),
    })
}

fn map_dep(row: &Row<'_>) -> rusqlite::Result<TaskDependency> {
    Ok(TaskDependency {
        swarm_id: row.get("swarm_id")?,
        task_id: row.get("task_id")?,
        depends_on_task_id: row.get("depends_on_task_id")?,
        created_at: row.get("created_at")?,
    })
}

fn map_post(row: &Row<'_>) -> rusqlite::Result<BoardPost> {
    let kind_s: String = row.get("kind")?;
    let mentions_s: String = row.get("mentions_json")?;
    let resolved_s: String = row.get("resolved_member_ids_json")?;
    let meta_s: String = row.get("metadata_json")?;
    Ok(BoardPost {
        swarm_id: row.get("swarm_id")?,
        post_seq: row.get("post_seq")?,
        author_member_id: row.get("author_member_id")?,
        author_label: row.get("author_label")?,
        kind: PostKind::parse(&kind_s).unwrap_or(PostKind::Update),
        body: row.get("body")?,
        task_id: row.get("task_id")?,
        reply_to_seq: row.get("reply_to_seq")?,
        mentions: serde_json::from_str(&mentions_s).unwrap_or_default(),
        resolved_member_ids: serde_json::from_str(&resolved_s).unwrap_or_default(),
        bounce_exceeded: row.get::<_, i64>("bounce_exceeded")? != 0,
        idempotency_key: row.get("idempotency_key")?,
        metadata: serde_json::from_str(&meta_s).unwrap_or_else(|_| json!({})),
        created_at: row.get("created_at")?,
    })
}

fn map_event(row: &Row<'_>) -> rusqlite::Result<EventEnvelope> {
    let et_s: String = row.get("event_type")?;
    let payload_s: String = row.get("payload_json")?;
    Ok(EventEnvelope {
        swarm_id: row.get("swarm_id")?,
        event_seq: row.get("event_seq")?,
        event_type: EventType::parse(&et_s).unwrap_or(EventType::SwarmUpdated),
        actor_member_id: row.get("actor_member_id")?,
        entity_id: row.get("entity_id")?,
        payload: serde_json::from_str(&payload_s).unwrap_or_else(|_| json!({})),
        created_at: row.get("created_at")?,
    })
}

fn fetch_swarm_conn(conn: &Connection, swarm_id: &str) -> Result<Swarm, CoreError> {
    conn.query_row(
        "SELECT * FROM swarms WHERE swarm_id = ?1",
        params![swarm_id],
        map_swarm,
    )
    .optional()?
    .ok_or_else(|| CoreError::SwarmNotFound(swarm_id.to_string()))
}

fn fetch_members_conn(conn: &Connection, swarm_id: &str) -> Result<Vec<Member>, CoreError> {
    let mut stmt = conn.prepare(
        "SELECT * FROM members WHERE swarm_id = ?1 ORDER BY created_at ASC, name ASC",
    )?;
    let rows = stmt
        .query_map(params![swarm_id], map_member)?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub(crate) fn get_member_by_name_or_id(
    conn: &Connection,
    swarm_id: &str,
    member_ref: &str,
) -> Result<Option<Member>, CoreError> {
    conn.query_row(
        "SELECT * FROM members WHERE swarm_id = ?1 AND (member_id = ?2 OR name = ?2)",
        params![swarm_id, member_ref],
        map_member,
    )
    .optional()
    .map_err(CoreError::from)
}

fn resolve_member_ref_conn(
    conn: &Connection,
    swarm_id: &str,
    member_ref: &str,
) -> Result<Member, CoreError> {
    get_member_by_name_or_id(conn, swarm_id, member_ref)?
        .ok_or_else(|| CoreError::MemberNotFound(format!("{swarm_id}/{member_ref}")))
}

fn fetch_tasks_conn(conn: &Connection, swarm_id: &str) -> Result<Vec<Task>, CoreError> {
    let mut stmt = conn.prepare(
        "SELECT * FROM tasks WHERE swarm_id = ?1 ORDER BY priority ASC, task_id ASC",
    )?;
    let rows = stmt
        .query_map(params![swarm_id], map_task)?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

fn fetch_task_conn(conn: &Connection, swarm_id: &str, task_id: &str) -> Result<Task, CoreError> {
    conn.query_row(
        "SELECT * FROM tasks WHERE swarm_id = ?1 AND task_id = ?2",
        params![swarm_id, task_id],
        map_task,
    )
    .optional()?
    .ok_or_else(|| CoreError::TaskNotFound(format!("{swarm_id}/{task_id}")))
}

fn fetch_deps_conn(conn: &Connection, swarm_id: &str) -> Result<Vec<TaskDependency>, CoreError> {
    let mut stmt = conn.prepare(
        "SELECT * FROM task_dependencies WHERE swarm_id = ?1 ORDER BY task_id ASC, depends_on_task_id ASC",
    )?;
    let rows = stmt
        .query_map(params![swarm_id], map_dep)?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

fn fetch_posts_conn(
    conn: &Connection,
    swarm_id: &str,
    since_seq: Option<i64>,
    limit: Option<usize>,
) -> Result<Vec<BoardPost>, CoreError> {
    let lim = limit.unwrap_or(500).min(1000) as i64;
    let since = since_seq.unwrap_or(0);
    let mut stmt = conn.prepare(
        "SELECT * FROM board_posts WHERE swarm_id = ?1 AND post_seq > ?2
         ORDER BY post_seq ASC LIMIT ?3",
    )?;
    let rows = stmt
        .query_map(params![swarm_id, since, lim], map_post)?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

fn fetch_events_conn(
    conn: &Connection,
    swarm_id: &str,
    since_seq: i64,
    limit: Option<usize>,
) -> Result<Vec<EventEnvelope>, CoreError> {
    let lim = limit.unwrap_or(2000).min(5000) as i64;
    let mut stmt = conn.prepare(
        "SELECT * FROM events WHERE swarm_id = ?1 AND event_seq > ?2
         ORDER BY event_seq ASC LIMIT ?3",
    )?;
    let rows = stmt
        .query_map(params![swarm_id, since_seq, lim], map_event)?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

fn ensure_writable_swarm(swarm: &Swarm) -> Result<(), CoreError> {
    match swarm.status {
        SwarmStatus::Active | SwarmStatus::Completed => Ok(()),
        SwarmStatus::Paused => Err(CoreError::SwarmPaused(swarm.swarm_id.clone())),
        SwarmStatus::Closed => Err(CoreError::InvalidStateTransition(format!(
            "swarm '{}' is closed",
            swarm.swarm_id
        ))),
    }
}

#[allow(clippy::too_many_arguments)]
fn insert_post_internal(
    tx: &Transaction<'_>,
    swarm: &Swarm,
    author: Option<&Member>,
    author_label: &str,
    kind: PostKind,
    body: &str,
    task_id: Option<&str>,
    reply_to_seq: Option<i64>,
    metadata: Value,
    idempotency_key: Option<&str>,
    now: &str,
) -> Result<(BoardPost, Vec<WakeTarget>, Vec<EventEnvelope>), CoreError> {
    if body.trim().is_empty() {
        return Err(CoreError::InvalidArgument("post body cannot be empty".into()));
    }
    if let Some(tid) = task_id {
        let _ = fetch_task_conn(tx, &swarm.swarm_id, tid)?;
    }

    let members = fetch_members_conn(tx, &swarm.swarm_id)?;
    let mentions = parse_mentions(body);
    let author_id = author.map(|m| m.member_id.as_str());
    let resolved_members = resolve_mentions(&mentions, &members, author_id);
    let resolved_ids: Vec<String> = resolved_members.iter().map(|m| m.member_id.clone()).collect();

    // Check anti-ping-pong bounce budget for peer-to-peer posts
    let mut bounce_exceeded = false;
    let mut exceeded_pairs: Vec<(String, String, u32)> = Vec::new();
    let mut suppressed_ids: HashSet<String> = HashSet::new();

    if let Some(auth_m) = author
        && !matches!(kind, PostKind::System | PostKind::User | PostKind::Alert)
        && !matches!(auth_m.role, MemberRole::Coordinator | MemberRole::Monitor)
    {
        let window_start = (chrono::Utc::now()
            - chrono::Duration::seconds(i64::from(swarm.bounce_window_secs)))
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let mut stmt = tx.prepare(
            "SELECT * FROM board_posts WHERE swarm_id = ?1 AND created_at >= ?2 ORDER BY post_seq ASC",
        )?;
        let recent: Vec<BoardPost> = stmt
            .query_map(params![swarm.swarm_id, window_start], map_post)?
            .collect::<Result<Vec<_>, _>>()?;

        for target in &resolved_members {
            if target.role == MemberRole::Coordinator || target.role == MemberRole::Monitor {
                continue;
            }
            let (reversals, exceeded) = evaluate_bounce(
                &recent,
                &auth_m.member_id,
                &target.member_id,
                task_id,
                swarm.max_bounce_budget,
            );
            if exceeded {
                bounce_exceeded = true;
                suppressed_ids.insert(target.member_id.clone());
                exceeded_pairs.push((auth_m.name.clone(), target.name.clone(), reversals));
            }
        }
    }

    let post_seq = alloc_post_seq(tx, &swarm.swarm_id, now)?;
    if let Some(rseq) = reply_to_seq
        && (rseq >= post_seq || rseq < 1)
    {
        return Err(CoreError::InvalidArgument(format!(
            "reply_to_seq {rseq} must be between 1 and {}",
            post_seq - 1
        )));
    }

    let post = BoardPost {
        swarm_id: swarm.swarm_id.clone(),
        post_seq,
        author_member_id: author_id.map(str::to_string),
        author_label: author_label.to_string(),
        kind,
        body: body.to_string(),
        task_id: task_id.map(str::to_string),
        reply_to_seq,
        mentions: mentions.clone(),
        resolved_member_ids: resolved_ids.clone(),
        bounce_exceeded,
        idempotency_key: idempotency_key.map(str::to_string),
        metadata,
        created_at: now.to_string(),
    };

    tx.execute(
        "INSERT INTO board_posts (
            swarm_id, post_seq, author_member_id, author_label, kind, body, task_id,
            reply_to_seq, mentions_json, resolved_member_ids_json, bounce_exceeded,
            idempotency_key, metadata_json, created_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
        params![
            post.swarm_id,
            post.post_seq,
            post.author_member_id,
            post.author_label,
            post.kind.as_str(),
            post.body,
            post.task_id,
            post.reply_to_seq,
            serde_json::to_string(&post.mentions)?,
            serde_json::to_string(&post.resolved_member_ids)?,
            i64::from(post.bounce_exceeded),
            post.idempotency_key,
            serde_json::to_string(&post.metadata)?,
            post.created_at,
        ],
    )?;

    if let Some(auth_id) = author_id {
        tx.execute(
            "UPDATE members SET last_active_at = ?3, updated_at = ?3 WHERE swarm_id = ?1 AND member_id = ?2",
            params![swarm.swarm_id, auth_id, now],
        )?;
    }

    let mut events = Vec::new();
    events.push(append_event(
        tx,
        &swarm.swarm_id,
        EventType::BoardPosted,
        author_id,
        Some(&post_seq.to_string()),
        json!({
            "post": post,
            "from": author_label,
            "mentions": mentions,
            "resolved_member_ids": resolved_ids,
        }),
        now,
    )?);

    let mut wake_targets: Vec<WakeTarget> = Vec::new();
    let mut wake_seen: HashSet<String> = HashSet::new();

    for target in &resolved_members {
        if matches!(target.state, MemberState::PausedQuota | MemberState::Killed) {
            continue;
        }
        if suppressed_ids.contains(&target.member_id) {
            continue;
        }
        if wake_seen.insert(target.member_id.clone()) {
            wake_targets.push(WakeTarget {
                member_id: target.member_id.clone(),
                name: target.name.clone(),
                role: target.role,
                state: target.state,
                t3_thread_id: target.t3_thread_id.clone(),
                t3_task_id: target.t3_task_id.clone(),
                reason: format!("mentioned in post #{post_seq} ({})", kind.as_str()),
            });
        }
    }

    if bounce_exceeded {
        for (a, b, reversals) in &exceeded_pairs {
            events.push(append_event(
                tx,
                &swarm.swarm_id,
                EventType::BudgetExceeded,
                author_id,
                task_id.or(Some(&post_seq.to_string())),
                json!({
                    "a": a,
                    "b": b,
                    "task_id": task_id,
                    "reversals": reversals,
                    "max_bounce_budget": swarm.max_bounce_budget,
                    "post_seq": post_seq,
                }),
                now,
            )?);
        }
        // Escalate to coordinator instead of waking bouncing peer
        if let Some(coord) = members
            .iter()
            .find(|m| m.role == MemberRole::Coordinator && m.state != MemberState::Killed)
            && wake_seen.insert(coord.member_id.clone())
        {
            wake_targets.push(WakeTarget {
                member_id: coord.member_id.clone(),
                name: coord.name.clone(),
                role: coord.role,
                state: coord.state,
                t3_thread_id: coord.t3_thread_id.clone(),
                t3_task_id: coord.t3_task_id.clone(),
                reason: format!("bounce budget exceeded at post #{post_seq}; escalation required"),
            });
        }
    }

    Ok((post, wake_targets, events))
}

// ============================================================================
// Request DTOs
// ============================================================================

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct InitSwarmRequest {
    pub title: String,
    #[serde(default)]
    pub goal: String,
    pub repo_root: Option<String>,
    pub base_branch: Option<String>,
    pub max_bounce_budget: Option<u32>,
    pub bounce_window_secs: Option<u32>,
    pub monitor_idle_secs: Option<u32>,
    pub auto_monitor_enabled: Option<bool>,
    pub default_workspace_mode: Option<WorkspaceMode>,
    pub metadata: Option<Value>,
    pub client_request_id: Option<String>,
    #[serde(default)]
    pub max_spawn_depth: Option<u32>,
    #[serde(default)]
    pub max_active_members: Option<u32>,
    #[serde(default)]
    pub cost_budget_usd: Option<f64>,
    #[serde(default)]
    pub token_budget: Option<i64>,
    #[serde(default)]
    pub quota_policy: Option<Value>,
    #[serde(default)]
    pub pipeline_template: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UpdateSwarmRequest {
    pub swarm_id: String,
    pub title: Option<String>,
    pub goal: Option<String>,
    pub repo_root: Option<String>,
    pub base_branch: Option<String>,
    pub max_bounce_budget: Option<u32>,
    pub bounce_window_secs: Option<u32>,
    pub monitor_idle_secs: Option<u32>,
    pub auto_monitor_enabled: Option<bool>,
    pub default_workspace_mode: Option<WorkspaceMode>,
    pub metadata: Option<Value>,
    pub client_request_id: Option<String>,
    #[serde(default)]
    pub max_spawn_depth: Option<u32>,
    #[serde(default)]
    pub max_active_members: Option<u32>,
    #[serde(default)]
    pub cost_budget_usd: Option<f64>,
    #[serde(default)]
    pub token_budget: Option<i64>,
    #[serde(default)]
    pub quota_policy: Option<Value>,
    #[serde(default)]
    pub pipeline_template: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AddMemberRequest {
    pub swarm_id: String,
    pub name: String,
    pub role: MemberRole,
    pub group_name: Option<String>,
    #[serde(default)]
    pub count: Option<u32>,
    #[serde(default)]
    pub tasks: Option<Vec<String>>,
    #[serde(default)]
    pub workspace_mode: Option<WorkspaceMode>,
    pub worktree_path: Option<String>,
    pub worktree_branch: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub model_options: Option<Value>,
    pub t3_thread_id: Option<String>,
    pub t3_task_id: Option<String>,
    #[serde(default)]
    pub brief: String,
    #[serde(default)]
    pub post_brief: Option<bool>,
    pub metadata: Option<Value>,
    pub client_request_id: Option<String>,
    #[serde(default)]
    pub parent_member: Option<String>,
    #[serde(default)]
    pub can_spawn_helpers: Option<bool>,
    #[serde(default)]
    pub profile_id: Option<String>,
    #[serde(default)]
    pub forked_from_member: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateMemberRequest {
    pub swarm_id: String,
    pub member: String,
    pub state: Option<MemberState>,
    pub group_name: Option<String>,
    pub workspace_mode: Option<WorkspaceMode>,
    pub worktree_path: Option<String>,
    pub worktree_branch: Option<String>,
    pub has_unlanded_changes: Option<bool>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub model_options: Option<Value>,
    pub t3_thread_id: Option<String>,
    pub t3_task_id: Option<String>,
    pub pending_approval_count: Option<u32>,
    pub quota_reason: Option<String>,
    pub brief: Option<String>,
    pub metadata: Option<Value>,
    #[serde(default)]
    pub profile_id: Option<String>,
    pub client_request_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KillMemberRequest {
    pub swarm_id: String,
    pub member: String,
    pub reason: Option<String>,
    #[serde(default)]
    pub worktree_landed: bool,
    #[serde(default)]
    pub force: bool,
    pub client_request_id: Option<String>,
    #[serde(default)]
    pub actor_member: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PostBoardRequest {
    pub swarm_id: String,
    pub author: Option<String>,
    pub kind: PostKind,
    pub body: String,
    pub task_id: Option<String>,
    pub reply_to_seq: Option<i64>,
    pub metadata: Option<Value>,
    pub client_request_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PostBoardResult {
    pub post: BoardPost,
    pub wake_targets: Vec<WakeTarget>,
    pub bounce_exceeded: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateTaskRequest {
    pub swarm_id: String,
    pub task_id: Option<String>,
    pub parent_task_id: Option<String>,
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub priority: Option<u8>,
    pub owner: Option<String>,
    pub reviewer: Option<String>,
    #[serde(default)]
    pub owned_paths: Vec<String>,
    pub verification_cmd: Option<String>,
    #[serde(default)]
    pub max_attempts: Option<u32>,
    #[serde(default)]
    pub depends_on: Vec<String>,
    pub metadata: Option<Value>,
    pub client_request_id: Option<String>,
    #[serde(default)]
    pub stage: Option<String>,
    #[serde(default)]
    pub merge_status: Option<String>,
    #[serde(default)]
    pub branch_name: Option<String>,
    #[serde(default)]
    pub head_sha: Option<String>,
    #[serde(default)]
    pub pr_url: Option<String>,
}

/// A task in a coordinator-proposed backlog. Dependencies use plan-local keys.
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlannedTask {
    pub key: String,
    pub title: String,
    pub description: String,
    pub acceptance_criteria: Vec<String>,
    #[serde(default)]
    pub depends_on: Vec<String>,
    #[serde(default)]
    pub owned_paths: Vec<String>,
    pub profile_id: Option<String>,
    pub workload_tier: Option<WorkloadTier>,
    pub est_duration_secs: Option<f64>,
    pub verification_cmd: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ApplyPlanRequest {
    pub swarm_id: String,
    pub plan: Vec<PlannedTask>,
    pub client_request_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppliedPlan {
    pub tasks: Vec<Task>,
    pub task_ids: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateTaskRequest {
    pub swarm_id: String,
    pub task_id: String,
    pub title: Option<String>,
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_status: Option<TaskStatus>,
    pub status: Option<TaskStatus>,
    pub priority: Option<u8>,
    pub owner: Option<String>,
    pub reviewer: Option<String>,
    pub owned_paths: Option<Vec<String>>,
    pub verification_cmd: Option<String>,
    pub attempt_count: Option<u32>,
    pub max_attempts: Option<u32>,
    pub blocked_reason: Option<String>,
    pub result_summary: Option<String>,
    pub metadata: Option<Value>,
    pub client_request_id: Option<String>,
    #[serde(default)]
    pub stage: Option<String>,
    #[serde(default)]
    pub merge_status: Option<String>,
    #[serde(default)]
    pub branch_name: Option<String>,
    #[serde(default)]
    pub head_sha: Option<String>,
    #[serde(default)]
    pub pr_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskDepRequest {
    pub swarm_id: String,
    pub task_id: String,
    pub depends_on_task_id: String,
    pub op: String, // "add" | "remove"
    pub client_request_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ControlRequest {
    pub swarm_id: String,
    pub action: ControlAction,
    pub client_request_id: Option<String>,
}

// ============================================================================
// Repository Implementation
// ============================================================================

pub fn init_swarm(db: &SwarmDb, req: &InitSwarmRequest) -> Result<MutationOutcome<Swarm>, CoreError> {
    if req.title.trim().is_empty() {
        return Err(CoreError::InvalidArgument("swarm title cannot be empty".into()));
    }
    let req_hash = hash_request(req)?;
    db.write(|tx| {
        if let Some(cached) = check_idempotency::<Swarm>(
            tx,
            "swarm_init",
            "_global_",
            req.client_request_id.as_deref(),
            &req_hash,
        )? {
            return Ok(MutationOutcome {
                data: cached,
                events: vec![],
                idempotent_replay: true,
            });
        }

        let now = now_rfc3339();
        let swarm_id = SwarmId::generate();
        let max_bounce_budget = req.max_bounce_budget.unwrap_or(6).clamp(1, 100);
        let bounce_window_secs = req.bounce_window_secs.unwrap_or(600).clamp(30, 86400);
        let monitor_idle_secs = req.monitor_idle_secs.unwrap_or(180).clamp(30, 86400);
        let auto_monitor_enabled = req.auto_monitor_enabled.unwrap_or(true);
        let default_workspace_mode = req.default_workspace_mode.unwrap_or(WorkspaceMode::Shared);
        let metadata = req.metadata.clone().unwrap_or_else(|| json!({}));

        let max_spawn_depth = req.max_spawn_depth.unwrap_or(2).clamp(0, 6);
        let max_active_members = req.max_active_members.unwrap_or(8).clamp(1, 64);
        let quota_policy = req.quota_policy.clone().unwrap_or_else(|| json!({}));

        tx.execute(
            "INSERT INTO swarms (
                swarm_id, title, goal, status, repo_root, base_branch,
                max_bounce_budget, bounce_window_secs, monitor_idle_secs, auto_monitor_enabled,
                default_workspace_mode, next_post_seq, next_event_seq, next_task_num,
                metadata_json, created_at, updated_at, closed_at,
                max_spawn_depth, max_active_members, cost_budget_usd, token_budget,
                quota_policy_json, pipeline_template
             ) VALUES (?1, ?2, ?3, 'active', ?4, ?5, ?6, ?7, ?8, ?9, ?10, 0, 0, 0, ?11, ?12, ?12, NULL, ?13, ?14, ?15, ?16, ?17, ?18)",
            params![
                swarm_id.as_str(),
                req.title.trim(),
                req.goal,
                req.repo_root,
                req.base_branch,
                i64::from(max_bounce_budget),
                i64::from(bounce_window_secs),
                i64::from(monitor_idle_secs),
                i64::from(auto_monitor_enabled),
                default_workspace_mode.as_str(),
                serde_json::to_string(&metadata)?,
                now,
                i64::from(max_spawn_depth),
                i64::from(max_active_members),
                req.cost_budget_usd,
                req.token_budget,
                serde_json::to_string(&quota_policy)?,
                req.pipeline_template,
            ],
        )?;

        let mut swarm = fetch_swarm_conn(tx, swarm_id.as_str())?;
        let ev = append_event(
            tx,
            &swarm.swarm_id,
            EventType::SwarmCreated,
            None,
            Some(&swarm.swarm_id),
            json!({ "swarm": swarm }),
            &now,
        )?;
        swarm.next_event_seq = ev.event_seq;
        save_idempotency(
            tx,
            "swarm_init",
            "_global_",
            req.client_request_id.as_deref(),
            &req_hash,
            &swarm,
            &now,
        )?;

        Ok(MutationOutcome {
            data: swarm,
            events: vec![ev],
            idempotent_replay: false,
        })
    })
}

pub fn update_swarm(db: &SwarmDb, req: &UpdateSwarmRequest) -> Result<MutationOutcome<Swarm>, CoreError> {
    let req_hash = hash_request(req)?;
    db.write(|tx| {
        if let Some(cached) = check_idempotency::<Swarm>(
            tx,
            "swarm_update",
            &req.swarm_id,
            req.client_request_id.as_deref(),
            &req_hash,
        )? {
            return Ok(MutationOutcome {
                data: cached,
                events: vec![],
                idempotent_replay: true,
            });
        }

        let mut swarm = fetch_swarm_conn(tx, &req.swarm_id)?;
        if swarm.status == SwarmStatus::Closed {
            return Err(CoreError::InvalidStateTransition("cannot update a closed swarm".into()));
        }

        if let Some(ref title) = req.title {
            if title.trim().is_empty() {
                return Err(CoreError::InvalidArgument("title cannot be empty".into()));
            }
            swarm.title = title.trim().to_string();
        }
        if let Some(ref goal) = req.goal {
            swarm.goal = goal.clone();
        }
        if req.repo_root.is_some() {
            swarm.repo_root = req.repo_root.clone();
        }
        if req.base_branch.is_some() {
            swarm.base_branch = req.base_branch.clone();
        }
        if let Some(v) = req.max_bounce_budget {
            swarm.max_bounce_budget = v.clamp(1, 100);
        }
        if let Some(v) = req.bounce_window_secs {
            swarm.bounce_window_secs = v.clamp(30, 86400);
        }
        if let Some(v) = req.monitor_idle_secs {
            swarm.monitor_idle_secs = v.clamp(30, 86400);
        }
        if let Some(v) = req.auto_monitor_enabled {
            swarm.auto_monitor_enabled = v;
        }
        if let Some(v) = req.default_workspace_mode {
            swarm.default_workspace_mode = v;
        }
        if let Some(ref meta) = req.metadata {
            swarm.metadata = meta.clone();
        }
        if let Some(v) = req.max_spawn_depth {
            swarm.max_spawn_depth = v.clamp(0, 6);
        }
        if let Some(v) = req.max_active_members {
            swarm.max_active_members = v.clamp(1, 64);
        }
        if req.cost_budget_usd.is_some() {
            swarm.cost_budget_usd = req.cost_budget_usd;
        }
        if req.token_budget.is_some() {
            swarm.token_budget = req.token_budget;
        }
        if let Some(ref qp) = req.quota_policy {
            swarm.quota_policy = qp.clone();
        }
        if req.pipeline_template.is_some() {
            swarm.pipeline_template = req.pipeline_template.clone();
        }

        let now = now_rfc3339();
        tx.execute(
            "UPDATE swarms SET
                title = ?2, goal = ?3, repo_root = ?4, base_branch = ?5,
                max_bounce_budget = ?6, bounce_window_secs = ?7, monitor_idle_secs = ?8,
                auto_monitor_enabled = ?9, default_workspace_mode = ?10, metadata_json = ?11,
                updated_at = ?12, max_spawn_depth = ?13, max_active_members = ?14,
                cost_budget_usd = ?15, token_budget = ?16, quota_policy_json = ?17,
                pipeline_template = ?18
             WHERE swarm_id = ?1",
            params![
                swarm.swarm_id,
                swarm.title,
                swarm.goal,
                swarm.repo_root,
                swarm.base_branch,
                i64::from(swarm.max_bounce_budget),
                i64::from(swarm.bounce_window_secs),
                i64::from(swarm.monitor_idle_secs),
                i64::from(swarm.auto_monitor_enabled),
                swarm.default_workspace_mode.as_str(),
                serde_json::to_string(&swarm.metadata)?,
                now,
                i64::from(swarm.max_spawn_depth),
                i64::from(swarm.max_active_members),
                swarm.cost_budget_usd,
                swarm.token_budget,
                serde_json::to_string(&swarm.quota_policy)?,
                swarm.pipeline_template,
            ],
        )?;
        swarm.updated_at = now.clone();
        let ev = append_event(
            tx,
            &swarm.swarm_id,
            EventType::SwarmUpdated,
            None,
            Some(&swarm.swarm_id),
            json!({ "swarm": swarm }),
            &now,
        )?;
        swarm.next_event_seq = ev.event_seq;
        save_idempotency(
            tx,
            "swarm_update",
            &swarm.swarm_id,
            req.client_request_id.as_deref(),
            &req_hash,
            &swarm,
            &now,
        )?;
        Ok(MutationOutcome {
            data: swarm,
            events: vec![ev],
            idempotent_replay: false,
        })
    })
}

pub fn list_swarms(db: &SwarmDb, status_filter: Option<SwarmStatus>) -> Result<Vec<SwarmSummary>, CoreError> {
    db.read(|conn| {
        let swarms: Vec<Swarm> = if let Some(st) = status_filter {
            let mut stmt = conn.prepare(
                "SELECT * FROM swarms WHERE status = ?1 ORDER BY updated_at DESC",
            )?;
            stmt.query_map(params![st.as_str()], map_swarm)?
                .collect::<Result<Vec<_>, _>>()?
        } else {
            let mut stmt = conn.prepare("SELECT * FROM swarms ORDER BY updated_at DESC")?;
            stmt.query_map([], map_swarm)?
                .collect::<Result<Vec<_>, _>>()?
        };

        let mut summaries = Vec::with_capacity(swarms.len());
        for s in swarms {
            let members = fetch_members_conn(conn, &s.swarm_id)?;
            let posts = fetch_posts_conn(conn, &s.swarm_id, Some(0), Some(1000))?;
            let tasks = fetch_tasks_conn(conn, &s.swarm_id)?;
            let events = fetch_events_conn(conn, &s.swarm_id, 0, Some(5000))?;
            let stats = compute_stats(&s, &members, &posts, &tasks, &events);
            summaries.push(SwarmSummary { swarm: s, stats });
        }
        Ok(summaries)
    })
}

pub fn get_snapshot(db: &SwarmDb, swarm_id: &str) -> Result<SwarmSnapshot, CoreError> {
    db.read(|conn| {
        let swarm = fetch_swarm_conn(conn, swarm_id)?;
        let members = fetch_members_conn(conn, swarm_id)?;
        let posts = fetch_posts_conn(conn, swarm_id, Some(0), Some(1000))?;
        let tasks = fetch_tasks_conn(conn, swarm_id)?;
        let task_dependencies = fetch_deps_conn(conn, swarm_id)?;
        let events = fetch_events_conn(conn, swarm_id, 0, Some(5000))?;
        let latest_event_seq = swarm.next_event_seq;
        let stats = compute_stats(&swarm, &members, &posts, &tasks, &events);
        Ok(SwarmSnapshot {
            swarm,
            stats,
            members,
            posts,
            tasks,
            task_dependencies,
            events,
            latest_event_seq,
        })
    })
}

pub fn get_events_since(
    db: &SwarmDb,
    swarm_id: &str,
    since_seq: i64,
    limit: Option<usize>,
) -> Result<(i64, Vec<EventEnvelope>), CoreError> {
    if since_seq < 0 {
        return Err(CoreError::EventSeqOutOfRange("since_seq must be >= 0".into()));
    }
    db.read(|conn| {
        let swarm = fetch_swarm_conn(conn, swarm_id)?;
        let events = fetch_events_conn(conn, swarm_id, since_seq, limit)?;
        Ok((swarm.next_event_seq, events))
    })
}

pub fn add_members(
    db: &SwarmDb,
    req: &AddMemberRequest,
) -> Result<MutationOutcome<Vec<Member>>, CoreError> {
    if req.count.is_some() && req.tasks.is_some() {
        return Err(CoreError::InvalidArgument(
            "cannot specify both 'count' and 'tasks' on swarm_add_member".into(),
        ));
    }
    let req_hash = hash_request(req)?;
    db.write(|tx| {
        if let Some(cached) = check_idempotency::<Vec<Member>>(
            tx,
            "swarm_add_member",
            &req.swarm_id,
            req.client_request_id.as_deref(),
            &req_hash,
        )? {
            return Ok(MutationOutcome {
                data: cached,
                events: vec![],
                idempotent_replay: true,
            });
        }

        let swarm = fetch_swarm_conn(tx, &req.swarm_id)?;
        ensure_writable_swarm(&swarm)?;

        let specs: Vec<(String, Option<String>, String)> = if let Some(ref shards) = req.tasks {
            if shards.is_empty() {
                return Err(CoreError::InvalidArgument("tasks array cannot be empty".into()));
            }
            if shards.len() > 20 {
                return Err(CoreError::InvalidArgument("sharded pool cannot exceed 20 workers".into()));
            }
            shards
                .iter()
                .enumerate()
                .map(|(i, slice)| {
                    let name = format!("{}-{}", req.name, i + 1);
                    let brief = if req.brief.is_empty() {
                        slice.clone()
                    } else {
                        format!("{}\n\nAssigned slice: {slice}", req.brief)
                    };
                    (name, Some(req.name.clone()), brief)
                })
                .collect()
        } else if let Some(n) = req.count {
            if !(1..=20).contains(&n) {
                return Err(CoreError::InvalidArgument("count must be between 1 and 20".into()));
            }
            if n == 1 {
                vec![(req.name.clone(), req.group_name.clone(), req.brief.clone())]
            } else {
                (1..=n)
                    .map(|i| (format!("{}-{i}", req.name), Some(req.name.clone()), req.brief.clone()))
                    .collect()
            }
        } else {
            vec![(req.name.clone(), req.group_name.clone(), req.brief.clone())]
        };

        // Pre-validate all names & conflicts before inserting
        for (name, grp, _) in &specs {
            validate_member_name(name, req.role)?;
            if let Some(g) = grp {
                validate_group_name(g)?;
            }
            let exists: Option<String> = tx
                .query_row(
                    "SELECT member_id FROM members WHERE swarm_id = ?1 AND name = ?2",
                    params![req.swarm_id, name],
                    |r| r.get(0),
                )
                .optional()?;
            if exists.is_some() {
                return Err(CoreError::MemberNameConflict(format!(
                    "member '{name}' already exists in swarm '{}'",
                    req.swarm_id
                )));
            }
        }

        let now = now_rfc3339();
        let workspace_mode = req.workspace_mode.unwrap_or(swarm.default_workspace_mode);
        let model_options = req.model_options.clone().unwrap_or_else(|| json!({}));
        let metadata = req.metadata.clone().unwrap_or_else(|| json!({}));
        let post_brief = req.post_brief.unwrap_or(true);

        let all_members = fetch_members_conn(tx, &req.swarm_id)?;
        let active_count = all_members
            .iter()
            .filter(|m| m.state != MemberState::Killed)
            .count();
        if active_count + specs.len() > swarm.max_active_members as usize {
            return Err(CoreError::Conflict(format!(
                "max_active_members ({}) would be exceeded (current={active_count}, adding={})",
                swarm.max_active_members,
                specs.len()
            )));
        }

        // Enforce token/cost budget cap before spawning new agents
        if swarm.cost_budget_usd.is_some() || swarm.token_budget.is_some() {
            let (used_tok, used_cost) = super::v2_repo::swarm_usage_totals_conn(tx, &swarm.swarm_id)?;
            if let Some(cb) = swarm.cost_budget_usd.filter(|b| *b > 0.0)
                && used_cost >= cb
            {
                return Err(CoreError::Conflict(format!(
                    "swarm cost budget exceeded ({used_cost:.4} >= {cb:.4} USD)"
                )));
            }
            if let Some(tb) = swarm.token_budget.filter(|b| *b > 0)
                && used_tok >= tb
            {
                return Err(CoreError::Conflict(format!(
                    "swarm token budget exceeded ({used_tok} >= {tb} tokens)"
                )));
            }
        }

        // Enforce dynamic recursive spawning guardrails
        let (parent_member_id, spawn_depth) = if let Some(ref pref) = req.parent_member {
            let parent = resolve_member_ref_conn(tx, &req.swarm_id, pref.trim().trim_start_matches('@'))?;
            if parent.state == MemberState::Killed {
                return Err(CoreError::InvalidStateTransition(format!(
                    "parent member '{}' is killed",
                    parent.name
                )));
            }
            if parent.role != MemberRole::Coordinator && !parent.can_spawn_helpers {
                return Err(CoreError::Forbidden(format!(
                    "member '{}' is not permitted to spawn helpers (can_spawn_helpers=false)",
                    parent.name
                )));
            }
            let next_depth = parent.spawn_depth.saturating_add(1);
            if next_depth > swarm.max_spawn_depth {
                return Err(CoreError::Conflict(format!(
                    "max_spawn_depth ({}) exceeded by child of '{}' (depth={next_depth})",
                    swarm.max_spawn_depth, parent.name
                )));
            }
            (Some(parent.member_id), next_depth)
        } else {
            (None, 0u32)
        };

        let forked_from_member_id = if let Some(ref fref) = req.forked_from_member {
            Some(
                resolve_member_ref_conn(tx, &req.swarm_id, fref.trim().trim_start_matches('@'))?
                    .member_id,
            )
        } else {
            None
        };
        let can_spawn_helpers = req.can_spawn_helpers.unwrap_or(req.role == MemberRole::Coordinator);

        let coord_member = all_members
            .into_iter()
            .find(|m| m.role == MemberRole::Coordinator && m.state != MemberState::Killed);

        let mut added = Vec::with_capacity(specs.len());
        let mut events = Vec::new();

        for (name, grp, brief) in specs {
            let member_id = MemberId::generate();
            tx.execute(
                "INSERT INTO members (
                    member_id, swarm_id, name, group_name, role, state, workspace_mode,
                    worktree_path, worktree_branch, has_unlanded_changes, provider, model,
                    model_options_json, t3_thread_id, t3_task_id, brief, brief_post_seq,
                    last_read_post_seq, pending_approval_count, quota_reason, metadata_json,
                    last_active_at, created_at, updated_at, killed_at,
                    parent_member_id, spawn_depth, can_spawn_helpers, profile_id, forked_from_member_id
                 ) VALUES (?1, ?2, ?3, ?4, ?5, 'active', ?6, ?7, ?8, 0, ?9, ?10, ?11, ?12, ?13, ?14, NULL, 0, 0, NULL, ?15, ?16, ?16, ?16, NULL, ?17, ?18, ?19, ?20, ?21)",
                params![
                    member_id.as_str(),
                    req.swarm_id,
                    name,
                    grp,
                    req.role.as_str(),
                    workspace_mode.as_str(),
                    req.worktree_path,
                    req.worktree_branch,
                    req.provider,
                    req.model,
                    serde_json::to_string(&model_options)?,
                    req.t3_thread_id,
                    req.t3_task_id,
                    brief,
                    serde_json::to_string(&metadata)?,
                    now,
                    parent_member_id,
                    i64::from(spawn_depth),
                    i64::from(can_spawn_helpers),
                    req.profile_id,
                    forked_from_member_id,
                ],
            )?;

            let mut member = resolve_member_ref_conn(tx, &req.swarm_id, member_id.as_str())?;
            events.push(append_event(
                tx,
                &req.swarm_id,
                EventType::MemberAdded,
                coord_member.as_ref().map(|c| c.member_id.as_str()),
                Some(&member.member_id),
                json!({ "member": member }),
                &now,
            )?);

            if post_brief && !brief.trim().is_empty() && req.role != MemberRole::Coordinator {
                let body = format!("@{name} brief:\n{brief}");
                let (post, _, post_events) = insert_post_internal(
                    tx,
                    &swarm,
                    coord_member.as_ref(),
                    coord_member.as_ref().map(|c| c.name.as_str()).unwrap_or("system"),
                    PostKind::Brief,
                    &body,
                    None,
                    None,
                    json!({ "brief_for": name }),
                    None,
                    &now,
                )?;
                tx.execute(
                    "UPDATE members SET brief_post_seq = ?3, updated_at = ?4 WHERE swarm_id = ?1 AND member_id = ?2",
                    params![req.swarm_id, member.member_id, post.post_seq, now],
                )?;
                member.brief_post_seq = Some(post.post_seq);
                events.extend(post_events);
            }

            added.push(member);
        }

        save_idempotency(
            tx,
            "swarm_add_member",
            &req.swarm_id,
            req.client_request_id.as_deref(),
            &req_hash,
            &added,
            &now,
        )?;

        Ok(MutationOutcome {
            data: added,
            events,
            idempotent_replay: false,
        })
    })
}

pub fn update_member(
    db: &SwarmDb,
    req: &UpdateMemberRequest,
) -> Result<MutationOutcome<Member>, CoreError> {
    if req.state == Some(MemberState::Killed) {
        return Err(CoreError::InvalidArgument(
            "cannot set state='killed' via swarm_update_member; use swarm_kill_member".into(),
        ));
    }
    let req_hash = hash_request(req)?;
    db.write(|tx| {
        if let Some(cached) = check_idempotency::<Member>(
            tx,
            "swarm_update_member",
            &req.swarm_id,
            req.client_request_id.as_deref(),
            &req_hash,
        )? {
            return Ok(MutationOutcome {
                data: cached,
                events: vec![],
                idempotent_replay: true,
            });
        }

        let _swarm = fetch_swarm_conn(tx, &req.swarm_id)?;
        let mut member = resolve_member_ref_conn(tx, &req.swarm_id, &req.member)?;
        if member.state == MemberState::Killed {
            return Err(CoreError::InvalidStateTransition(format!(
                "member '{}' is killed and cannot be updated",
                member.name
            )));
        }

        let now = now_rfc3339();
        let old_state = member.state;
        let old_provider = member.provider.clone();
        let old_model = member.model.clone();
        let mut state_changed = false;
        let mut model_switched = false;
        let mut updated_fields = false;

        if let Some(new_state) = req.state {
            ensure_member_transition(member.state, new_state)?;
            if new_state != member.state {
                member.state = new_state;
                state_changed = true;
            }
        }
        if let Some(ref g) = req.group_name {
            validate_group_name(g)?;
            member.group_name = Some(g.clone());
            updated_fields = true;
        }
        if let Some(ws) = req.workspace_mode {
            member.workspace_mode = ws;
            updated_fields = true;
        }
        if req.worktree_path.is_some() {
            member.worktree_path = req.worktree_path.clone();
            updated_fields = true;
        }
        if req.worktree_branch.is_some() {
            member.worktree_branch = req.worktree_branch.clone();
            updated_fields = true;
        }
        if let Some(unlanded) = req.has_unlanded_changes {
            member.has_unlanded_changes = unlanded;
            updated_fields = true;
        }
        if req.provider.is_some() || req.model.is_some() {
            if let Some(ref p) = req.provider {
                member.provider = Some(p.clone());
            }
            if let Some(ref m) = req.model {
                member.model = Some(m.clone());
            }
            if member.provider != old_provider || member.model != old_model {
                model_switched = true;
            }
        }
        if let Some(ref opts) = req.model_options {
            member.model_options = opts.clone();
            updated_fields = true;
        }
        if req.t3_thread_id.is_some() {
            member.t3_thread_id = req.t3_thread_id.clone();
            updated_fields = true;
        }
        if req.t3_task_id.is_some() {
            member.t3_task_id = req.t3_task_id.clone();
            updated_fields = true;
        }
        if let Some(cnt) = req.pending_approval_count {
            member.pending_approval_count = cnt;
            updated_fields = true;
        }
        if req.quota_reason.is_some() {
            member.quota_reason = req.quota_reason.clone();
            updated_fields = true;
        }
        if let Some(ref brief) = req.brief {
            member.brief = brief.clone();
            updated_fields = true;
        }
        if let Some(ref meta) = req.metadata {
            member.metadata = meta.clone();
            updated_fields = true;
        }
        if let Some(ref pid) = req.profile_id {
            let trimmed = pid.trim();
            member.profile_id = if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            };
            updated_fields = true;
        }

        if member.state == MemberState::Active {
            member.last_active_at = now.clone();
        }
        member.updated_at = now.clone();

        tx.execute(
            "UPDATE members SET
                state = ?3, group_name = ?4, workspace_mode = ?5, worktree_path = ?6,
                worktree_branch = ?7, has_unlanded_changes = ?8, provider = ?9, model = ?10,
                model_options_json = ?11, t3_thread_id = ?12, t3_task_id = ?13,
                pending_approval_count = ?14, quota_reason = ?15, brief = ?16,
                metadata_json = ?17, last_active_at = ?18, updated_at = ?19, profile_id = ?20
             WHERE swarm_id = ?1 AND member_id = ?2",
            params![
                member.swarm_id,
                member.member_id,
                member.state.as_str(),
                member.group_name,
                member.workspace_mode.as_str(),
                member.worktree_path,
                member.worktree_branch,
                i64::from(member.has_unlanded_changes),
                member.provider,
                member.model,
                serde_json::to_string(&member.model_options)?,
                member.t3_thread_id,
                member.t3_task_id,
                i64::from(member.pending_approval_count),
                member.quota_reason,
                member.brief,
                serde_json::to_string(&member.metadata)?,
                member.last_active_at,
                member.updated_at,
                member.profile_id,
            ],
        )?;

        let mut events = Vec::new();
        if state_changed {
            events.push(append_event(
                tx,
                &member.swarm_id,
                EventType::MemberStateChanged,
                Some(&member.member_id),
                Some(&member.member_id),
                json!({
                    "member_id": member.member_id,
                    "name": member.name,
                    "from_state": old_state.as_str(),
                    "to_state": member.state.as_str(),
                    "quota_reason": member.quota_reason,
                    "member": member,
                }),
                &now,
            )?);
        }
        if model_switched {
            events.push(append_event(
                tx,
                &member.swarm_id,
                EventType::MemberModelSwitched,
                Some(&member.member_id),
                Some(&member.member_id),
                json!({
                    "member_id": member.member_id,
                    "name": member.name,
                    "from_provider": old_provider,
                    "from_model": old_model,
                    "to_provider": member.provider,
                    "to_model": member.model,
                    "provider": member.provider,
                    "model": member.model,
                    "member": member,
                }),
                &now,
            )?);
        }
        if updated_fields || (!state_changed && !model_switched) {
            events.push(append_event(
                tx,
                &member.swarm_id,
                EventType::MemberUpdated,
                Some(&member.member_id),
                Some(&member.member_id),
                json!({ "member": member }),
                &now,
            )?);
        }

        save_idempotency(
            tx,
            "swarm_update_member",
            &member.swarm_id,
            req.client_request_id.as_deref(),
            &req_hash,
            &member,
            &now,
        )?;
        Ok(MutationOutcome {
            data: member,
            events,
            idempotent_replay: false,
        })
    })
}

pub fn kill_member(
    db: &SwarmDb,
    req: &KillMemberRequest,
) -> Result<MutationOutcome<Member>, CoreError> {
    let req_hash = hash_request(req)?;
    db.write(|tx| {
        if let Some(cached) = check_idempotency::<Member>(
            tx,
            "swarm_kill_member",
            &req.swarm_id,
            req.client_request_id.as_deref(),
            &req_hash,
        )? {
            return Ok(MutationOutcome {
                data: cached,
                events: vec![],
                idempotent_replay: true,
            });
        }

        let _swarm = fetch_swarm_conn(tx, &req.swarm_id)?;
        let mut member = resolve_member_ref_conn(tx, &req.swarm_id, &req.member)?;
        if let Some(ref actor_ref) = req.actor_member {
            let actor = resolve_member_ref_conn(
                tx,
                &req.swarm_id,
                actor_ref.trim().trim_start_matches('@'),
            )?;
            if actor.role != MemberRole::Coordinator
                && member.parent_member_id.as_deref() != Some(actor.member_id.as_str())
            {
                return Err(CoreError::Forbidden(format!(
                    "member '{}' can only kill helpers it spawned (target '{}' has a different parent)",
                    actor.name, member.name
                )));
            }
        }
        if member.role == MemberRole::Coordinator && !req.force {
            return Err(CoreError::Forbidden(
                "cannot kill coordinator without force=true".into(),
            ));
        }
        if member.state == MemberState::Killed {
            return Ok(MutationOutcome {
                data: member,
                events: vec![],
                idempotent_replay: false,
            });
        }

        // Worktree safety guard
        if member.workspace_mode == WorkspaceMode::Worktree && !req.worktree_landed && !req.force {
            return Err(CoreError::InvalidStateTransition(format!(
                "member '{}' uses worktree isolation; set worktree_landed=true after merging/landing changes or force=true to discard",
                member.name
            )));
        }

        let now = now_rfc3339();
        let had_unlanded = member.has_unlanded_changes && !req.worktree_landed;
        if req.worktree_landed {
            member.has_unlanded_changes = false;
        }
        member.state = MemberState::Killed;
        member.killed_at = Some(now.clone());
        member.updated_at = now.clone();

        tx.execute(
            "UPDATE members SET state = 'killed', has_unlanded_changes = ?3, killed_at = ?4, updated_at = ?4
             WHERE swarm_id = ?1 AND member_id = ?2",
            params![member.swarm_id, member.member_id, i64::from(member.has_unlanded_changes), now],
        )?;

        let ev = append_event(
            tx,
            &member.swarm_id,
            EventType::MemberKilled,
            None,
            Some(&member.member_id),
            json!({
                "member_id": member.member_id,
                "name": member.name,
                "reason": req.reason,
                "worktree_landed": req.worktree_landed,
                "had_unlanded_changes": had_unlanded,
                "member": member,
            }),
            &now,
        )?;
        save_idempotency(
            tx,
            "swarm_kill_member",
            &member.swarm_id,
            req.client_request_id.as_deref(),
            &req_hash,
            &member,
            &now,
        )?;
        Ok(MutationOutcome {
            data: member,
            events: vec![ev],
            idempotent_replay: false,
        })
    })
}

pub fn post_board(
    db: &SwarmDb,
    req: &PostBoardRequest,
) -> Result<MutationOutcome<PostBoardResult>, CoreError> {
    let req_hash = hash_request(req)?;
    db.write(|tx| {
        if let Some(cached) = check_idempotency::<PostBoardResult>(
            tx,
            "swarm_post",
            &req.swarm_id,
            req.client_request_id.as_deref(),
            &req_hash,
        )? {
            return Ok(MutationOutcome {
                data: cached,
                events: vec![],
                idempotent_replay: true,
            });
        }

        let swarm = fetch_swarm_conn(tx, &req.swarm_id)?;
        // Allow user/system/alert posts even while paused
        if !matches!(req.kind, PostKind::User | PostKind::System | PostKind::Alert) {
            ensure_writable_swarm(&swarm)?;
        } else if swarm.status == SwarmStatus::Closed {
            return Err(CoreError::InvalidStateTransition("swarm is closed".into()));
        }

        let author = if let Some(ref a) = req.author {
            if matches!(a.as_str(), "user" | "system" | "monitor") && matches!(req.kind, PostKind::User | PostKind::System | PostKind::Alert) {
                None
            } else {
                Some(resolve_member_ref_conn(tx, &req.swarm_id, a)?)
            }
        } else {
            None
        };

        let author_label = author
            .as_ref()
            .map(|m| m.name.clone())
            .or_else(|| req.author.clone())
            .unwrap_or_else(|| match req.kind {
                PostKind::User => "user".to_string(),
                _ => "system".to_string(),
            });

        let now = now_rfc3339();
        let (post, wake_targets, events) = insert_post_internal(
            tx,
            &swarm,
            author.as_ref(),
            &author_label,
            req.kind,
            &req.body,
            req.task_id.as_deref(),
            req.reply_to_seq,
            req.metadata.clone().unwrap_or_else(|| json!({})),
            req.client_request_id.as_deref(),
            &now,
        )?;
        let result = PostBoardResult {
            bounce_exceeded: post.bounce_exceeded,
            post,
            wake_targets,
        };
        save_idempotency(
            tx,
            "swarm_post",
            &req.swarm_id,
            req.client_request_id.as_deref(),
            &req_hash,
            &result,
            &now,
        )?;
        Ok(MutationOutcome {
            data: result,
            events,
            idempotent_replay: false,
        })
    })
}

#[allow(clippy::too_many_arguments)]
pub fn read_board(
    db: &SwarmDb,
    swarm_id: &str,
    since_seq: Option<i64>,
    limit: Option<usize>,
    kind: Option<PostKind>,
    task_id: Option<&str>,
    reader_member: Option<&str>,
    advance_cursor: bool,
) -> Result<(Vec<BoardPost>, i64), CoreError> {
    let posts = db.read(|conn| {
        let _swarm = fetch_swarm_conn(conn, swarm_id)?;
        let all = fetch_posts_conn(conn, swarm_id, since_seq, limit)?;
        let filtered: Vec<BoardPost> = all
            .into_iter()
            .filter(|p| kind.is_none_or(|k| p.kind == k))
            .filter(|p| task_id.is_none_or(|t| p.task_id.as_deref() == Some(t)))
            .collect();
        let latest = filtered.last().map(|p| p.post_seq).unwrap_or(since_seq.unwrap_or(0));
        Ok((filtered, latest))
    })?;

    if advance_cursor
        && let Some(reader) = reader_member
    {
        let max_seq = posts.1;
        let _ = db.write(|tx| {
            let m = resolve_member_ref_conn(tx, swarm_id, reader)?;
            if max_seq > m.last_read_post_seq {
                tx.execute(
                    "UPDATE members SET last_read_post_seq = ?3, updated_at = ?4
                     WHERE swarm_id = ?1 AND member_id = ?2",
                    params![swarm_id, m.member_id, max_seq, now_rfc3339()],
                )?;
            }
            Ok(())
        });
    }

    Ok(posts)
}

pub fn create_task(db: &SwarmDb, req: &CreateTaskRequest) -> Result<MutationOutcome<Task>, CoreError> {
    if req.title.trim().is_empty() {
        return Err(CoreError::InvalidArgument("task title cannot be empty".into()));
    }
    let req_hash = hash_request(req)?;
    db.write(|tx| {
        if let Some(cached) = check_idempotency::<Task>(
            tx,
            "swarm_task_create",
            &req.swarm_id,
            req.client_request_id.as_deref(),
            &req_hash,
        )? {
            return Ok(MutationOutcome {
                data: cached,
                events: vec![],
                idempotent_replay: true,
            });
        }

        let swarm = fetch_swarm_conn(tx, &req.swarm_id)?;
        ensure_writable_swarm(&swarm)?;
        let now = now_rfc3339();

        let (task, events) = insert_task(tx, req, &now)?;

        save_idempotency(
            tx,
            "swarm_task_create",
            &req.swarm_id,
            req.client_request_id.as_deref(),
            &req_hash,
            &task,
            &now,
        )?;
        Ok(MutationOutcome {
            data: task,
            events,
            idempotent_replay: false,
        })
    })
}

fn insert_task(
    tx: &Transaction<'_>,
    req: &CreateTaskRequest,
    now: &str,
) -> Result<(Task, Vec<EventEnvelope>), CoreError> {
    let task_id = if let Some(ref custom) = req.task_id {
        validate_task_id(custom)?;
        let exists: Option<String> = tx
            .query_row(
                "SELECT task_id FROM tasks WHERE swarm_id = ?1 AND task_id = ?2",
                params![req.swarm_id, custom],
                |r| r.get(0),
            )
            .optional()?;
        if exists.is_some() {
            return Err(CoreError::TaskIdConflict(format!(
                "task_id '{custom}' already exists in swarm '{}'",
                req.swarm_id
            )));
        }
        custom.clone()
    } else {
        let num = alloc_task_num(tx, &req.swarm_id, now)?;
        TaskId::from_seq(num).0
    };

    let owner_id = if let Some(ref o) = req.owner {
        Some(resolve_member_ref_conn(tx, &req.swarm_id, o)?.member_id)
    } else {
        None
    };
    let reviewer_id = if let Some(ref r) = req.reviewer {
        Some(resolve_member_ref_conn(tx, &req.swarm_id, r)?.member_id)
    } else {
        None
    };

    let priority = req.priority.unwrap_or(2).min(4);
    let max_attempts = req.max_attempts.unwrap_or(3).clamp(1, 20);
    let metadata = req.metadata.clone().unwrap_or_else(|| json!({}));

    let merge_status = req.merge_status.clone().unwrap_or_else(|| "none".to_string());
    tx.execute(
        "INSERT INTO tasks (
            swarm_id, task_id, parent_task_id, title, description, status, priority,
            owner_member_id, reviewer_member_id, owned_paths_json, verification_cmd,
            attempt_count, max_attempts, blocked_reason, auto_blocked_by_dep,
            result_summary, metadata_json, created_at, updated_at, started_at, completed_at,
            stage, merge_status, branch_name, head_sha, pr_url
         ) VALUES (?1, ?2, ?3, ?4, ?5, 'pending', ?6, ?7, ?8, ?9, ?10, 0, ?11, NULL, 0, NULL, ?12, ?13, ?13, NULL, NULL, ?14, ?15, ?16, ?17, ?18)",
        params![
            req.swarm_id,
            task_id,
            req.parent_task_id,
            req.title.trim(),
            req.description,
            i64::from(priority),
            owner_id,
            reviewer_id,
            serde_json::to_string(&req.owned_paths)?,
            req.verification_cmd,
            i64::from(max_attempts),
            serde_json::to_string(&metadata)?,
            now,
            req.stage,
            merge_status,
            req.branch_name,
            req.head_sha,
            req.pr_url,
        ],
    )?;

    let task = fetch_task_conn(tx, &req.swarm_id, &task_id)?;
    let mut events = vec![append_event(
        tx,
        &req.swarm_id,
        EventType::TaskCreated,
        None,
        Some(&task.task_id),
        json!({ "task": task }),
        now,
    )?];

    if !req.depends_on.is_empty() {
        let mut deps = fetch_deps_conn(tx, &req.swarm_id)?;
        for up in &req.depends_on {
            let _ = fetch_task_conn(tx, &req.swarm_id, up)?;
            check_add_dependency(&deps, &task_id, up)?;
            tx.execute(
                "INSERT OR IGNORE INTO task_dependencies (swarm_id, task_id, depends_on_task_id, created_at)
                 VALUES (?1, ?2, ?3, ?4)",
                params![req.swarm_id, task_id, up, now],
            )?;
            let dep = TaskDependency {
                swarm_id: req.swarm_id.clone(),
                task_id: task_id.clone(),
                depends_on_task_id: up.clone(),
                created_at: now.to_string(),
            };
            deps.push(dep.clone());
            events.push(append_event(
                tx,
                &req.swarm_id,
                EventType::TaskDepAdded,
                None,
                Some(&task_id),
                json!({ "dependency": dep, "task_id": task_id, "depends_on_task_id": up }),
                now,
            )?);
        }
    }
    Ok((task, events))
}

pub fn apply_plan(
    db: &SwarmDb,
    req: &ApplyPlanRequest,
) -> Result<MutationOutcome<AppliedPlan>, CoreError> {
    const TOOL: &str = "swarm_apply_plan";
    let order = validate_plan(&req.plan)?;
    let req_hash = hash_request(req)?;
    let by_key: BTreeMap<_, _> = req.plan.iter().map(|task| (task.key.as_str(), task)).collect();

    db.write(|tx| {
        if let Some(cached) = check_idempotency::<AppliedPlan>(
            tx,
            TOOL,
            &req.swarm_id,
            req.client_request_id.as_deref(),
            &req_hash,
        )? {
            return Ok(MutationOutcome {
                data: cached,
                events: vec![],
                idempotent_replay: true,
            });
        }

        ensure_writable_swarm(&fetch_swarm_conn(tx, &req.swarm_id)?)?;
        let now = now_rfc3339();
        let mut data = AppliedPlan { tasks: Vec::new(), task_ids: BTreeMap::new() };
        let mut events = Vec::new();

        for key in &order {
            let planned = by_key[key.as_str()];
            if let Some(profile_id) = &planned.profile_id {
                let exists: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM skills_catalog WHERE skill_id = ?1)",
                    [profile_id],
                    |row| row.get(0),
                )?;
                if !exists {
                    return Err(CoreError::InvalidArgument(format!(
                        "Task '{}' references unknown profile '{}'",
                        planned.key, profile_id,
                    )));
                }
            }

            let mut seen = HashSet::new();
            let depends_on = planned.depends_on.iter()
                .filter(|dependency| seen.insert(dependency.as_str()))
                .map(|dependency| data.task_ids[dependency].clone())
                .collect();

            let create = CreateTaskRequest {
                swarm_id: req.swarm_id.clone(),
                task_id: None,
                parent_task_id: None,
                title: planned.title.clone(),
                description: planned.description.clone(),
                priority: None,
                owner: None,
                reviewer: None,
                owned_paths: planned.owned_paths.clone(),
                verification_cmd: planned.verification_cmd.clone(),
                max_attempts: None,
                depends_on,
                metadata: Some(json!({
                    "plan_key": planned.key,
                    "acceptance_criteria": planned.acceptance_criteria,
                    "profile_id": planned.profile_id,
                    "workload_tier": planned.workload_tier,
                    "est_duration_secs": planned.est_duration_secs,
                })),
                client_request_id: None,
                stage: None,
                merge_status: None,
                branch_name: None,
                head_sha: None,
                pr_url: None,
            };
            let (task, created_events) = insert_task(tx, &create, &now)?;
            data.task_ids.insert(key.clone(), task.task_id.clone());
            data.tasks.push(task);
            events.extend(created_events);
        }

        save_idempotency(
            tx, TOOL, &req.swarm_id, req.client_request_id.as_deref(), &req_hash, &data, &now,
        )?;
        Ok(MutationOutcome { data, events, idempotent_replay: false })
    })
}

fn validate_plan(plan: &[PlannedTask]) -> Result<Vec<String>, CoreError> {
    if plan.is_empty() || plan.len() > 64 {
        return Err(CoreError::InvalidArgument("A plan must contain 1 to 64 tasks".into()));
    }

    let mut paths_by_key = BTreeMap::new();
    for task in plan {
        if !(1..=48).contains(&task.key.len())
            || !task.key.bytes().next().is_some_and(|c| c.is_ascii_lowercase())
            || !task.key.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-' || c == b'_')
        {
            return Err(CoreError::InvalidArgument(format!("Invalid plan task key '{}'", task.key)));
        }
        if task.title.trim().is_empty() || task.description.trim().is_empty()
            || task.acceptance_criteria.is_empty()
            || task.acceptance_criteria.iter().any(|criterion| criterion.trim().is_empty())
        {
            return Err(CoreError::InvalidArgument(format!(
                "Task '{}' requires a title, description, and nonempty acceptance criteria",
                task.key,
            )));
        }

        let mut normalized = Vec::new();
        for raw in &task.owned_paths {
            let path = raw.replace('\\', "/");
            let path = path.trim_end_matches('/');
            let path = path.strip_prefix("./").unwrap_or(path);
            if raw.trim() != raw || raw.chars().any(char::is_control)
                || path.contains([':', '*', '?'])
                || path.split('/').any(|part| part.is_empty() || part == "." || part == "..")
            {
                return Err(CoreError::InvalidArgument(format!(
                    "Task '{}' must use concrete workspace-relative owned paths",
                    task.key,
                )));
            }
            normalized.push(path.to_lowercase());
        }
        paths_by_key.insert(task.key.as_str(), normalized);
    }

    let schedule = compute_cpm_schedule(&plan.iter().map(|task| CpmTask {
        task_id: task.key.clone(),
        duration: task.est_duration_secs.unwrap_or(0.0),
        depends_on: task.depends_on.clone(),
    }).collect::<Vec<_>>())?;

    let by_key: BTreeMap<_, _> = plan.iter().map(|task| (task.key.as_str(), task)).collect();
    let mut ancestors: BTreeMap<&str, HashSet<&str>> = BTreeMap::new();
    for key in &schedule.topological_order {
        let task = by_key[key.as_str()];
        let mut upstream = HashSet::new();
        for dependency in &task.depends_on {
            upstream.insert(dependency.as_str());
            upstream.extend(&ancestors[dependency.as_str()]);
        }
        for other in ancestors.keys() {
            if upstream.contains(other) {
                continue;
            }
            if paths_by_key[key.as_str()].iter().any(|a| {
                paths_by_key[other].iter().any(|b| {
                    a == b
                        || a.strip_prefix(b.as_str()).is_some_and(|suffix| suffix.starts_with('/'))
                        || b.strip_prefix(a.as_str()).is_some_and(|suffix| suffix.starts_with('/'))
                })
            }) {
                return Err(CoreError::InvalidArgument(format!(
                    "Unordered tasks '{}' and '{}' have overlapping owned paths; add a dependency or split ownership",
                    other, key,
                )));
            }
        }
        ancestors.insert(task.key.as_str(), upstream);
    }

    Ok(schedule.topological_order)
}

pub fn update_task(db: &SwarmDb, req: &UpdateTaskRequest) -> Result<MutationOutcome<Task>, CoreError> {
    let req_hash = hash_request(req)?;
    db.write(|tx| {
        if let Some(cached) = check_idempotency::<Task>(
            tx,
            "swarm_task_update",
            &req.swarm_id,
            req.client_request_id.as_deref(),
            &req_hash,
        )? {
            return Ok(MutationOutcome {
                data: cached,
                events: vec![],
                idempotent_replay: true,
            });
        }

        let swarm = fetch_swarm_conn(tx, &req.swarm_id)?;
        ensure_writable_swarm(&swarm)?;
        let mut task = fetch_task_conn(tx, &req.swarm_id, &req.task_id)?;
        if let Some(expected) = req.expected_status {
            if task.status != expected {
                return Err(CoreError::Conflict(format!(
                    "Task '{}' has status {}, expected {}",
                    task.task_id,
                    task.status.as_str(),
                    expected.as_str(),
                )));
            }
        }
        if req.status == Some(TaskStatus::InProgress) && task.status != TaskStatus::InProgress {
            let waiting: bool = tx.query_row(
                "SELECT EXISTS(
                    SELECT 1 FROM task_dependencies d
                    LEFT JOIN tasks upstream
                      ON upstream.swarm_id = d.swarm_id
                     AND upstream.task_id = d.depends_on_task_id
                    WHERE d.swarm_id = ?1 AND d.task_id = ?2
                      AND (upstream.status IS NULL OR upstream.status NOT IN ('done', 'cancelled'))
                )",
                params![req.swarm_id, req.task_id],
                |row| row.get(0),
            )?;
            if waiting {
                return Err(CoreError::Conflict(format!(
                    "Task '{}' has unfinished dependencies",
                    task.task_id,
                )));
            }
        }
        let now = now_rfc3339();
        let old_status = task.status;
        if req.status == Some(TaskStatus::InProgress) && old_status != TaskStatus::InProgress {
            let gate_pending: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM stage_gates
                  WHERE swarm_id = ?1 AND stage = ?2 AND status != 'passed')",
                params![req.swarm_id, crate::delivery::READINESS_STAGE],
                |row| row.get(0),
            )?;
            if gate_pending {
                return Err(CoreError::Conflict(
                    "Implementation readiness must pass before starting work".into(),
                ));
            }
        }

        if let Some(ref title) = req.title {
            if title.trim().is_empty() {
                return Err(CoreError::InvalidArgument("task title cannot be empty".into()));
            }
            task.title = title.trim().to_string();
        }
        if let Some(ref desc) = req.description {
            task.description = desc.clone();
        }
        if let Some(st) = req.status {
            ensure_task_transition(task.status, st)?;
            task.status = st;
            if st == TaskStatus::InProgress {
                if task.started_at.is_none() {
                    task.started_at = Some(now.clone());
                }
                if old_status != TaskStatus::InProgress && req.attempt_count.is_none() {
                    task.attempt_count = task.attempt_count.saturating_add(1);
                }
            }
            if st == TaskStatus::Done {
                task.completed_at = Some(now.clone());
            } else {
                task.completed_at = None;
            }
        }
        if let Some(p) = req.priority {
            task.priority = p.min(4);
        }
        if let Some(ref o) = req.owner {
            task.owner_member_id = Some(resolve_member_ref_conn(tx, &req.swarm_id, o)?.member_id);
        }
        if let Some(ref r) = req.reviewer {
            task.reviewer_member_id = Some(resolve_member_ref_conn(tx, &req.swarm_id, r)?.member_id);
        }
        if let Some(ref paths) = req.owned_paths {
            task.owned_paths = paths.clone();
        }
        if req.verification_cmd.is_some() {
            task.verification_cmd = req.verification_cmd.clone();
        }
        if let Some(ac) = req.attempt_count {
            task.attempt_count = ac;
        }
        if let Some(ma) = req.max_attempts {
            task.max_attempts = ma.clamp(1, 20);
        }
        if req.blocked_reason.is_some() {
            task.blocked_reason = req.blocked_reason.clone();
        }
        if req.result_summary.is_some() {
            task.result_summary = req.result_summary.clone();
        }
        if let Some(ref meta) = req.metadata {
            task.metadata = meta.clone();
        }
        if req.stage.is_some() {
            task.stage = req.stage.clone();
        }
        if let Some(ref ms) = req.merge_status {
            task.merge_status = ms.clone();
        }
        if req.branch_name.is_some() {
            task.branch_name = req.branch_name.clone();
        }
        if req.head_sha.is_some() {
            task.head_sha = req.head_sha.clone();
        }
        if req.pr_url.is_some() {
            task.pr_url = req.pr_url.clone();
        }
        task.updated_at = now.clone();

        tx.execute(
            "UPDATE tasks SET
                title = ?3, description = ?4, status = ?5, priority = ?6,
                owner_member_id = ?7, reviewer_member_id = ?8, owned_paths_json = ?9,
                verification_cmd = ?10, attempt_count = ?11, max_attempts = ?12,
                blocked_reason = ?13, result_summary = ?14, metadata_json = ?15,
                updated_at = ?16, started_at = ?17, completed_at = ?18,
                stage = ?19, merge_status = ?20, branch_name = ?21, head_sha = ?22, pr_url = ?23
             WHERE swarm_id = ?1 AND task_id = ?2",
            params![
                task.swarm_id,
                task.task_id,
                task.title,
                task.description,
                task.status.as_str(),
                i64::from(task.priority),
                task.owner_member_id,
                task.reviewer_member_id,
                serde_json::to_string(&task.owned_paths)?,
                task.verification_cmd,
                i64::from(task.attempt_count),
                i64::from(task.max_attempts),
                task.blocked_reason,
                task.result_summary,
                serde_json::to_string(&task.metadata)?,
                task.updated_at,
                task.started_at,
                task.completed_at,
                task.stage,
                task.merge_status,
                task.branch_name,
                task.head_sha,
                task.pr_url,
            ],
        )?;

        let ev = append_event(
            tx,
            &task.swarm_id,
            EventType::TaskUpdated,
            None,
            Some(&task.task_id),
            json!({
                "task_id": task.task_id,
                "from_status": old_status.as_str(),
                "to_status": task.status.as_str(),
                "task": task,
            }),
            &now,
        )?;
        save_idempotency(
            tx,
            "swarm_task_update",
            &task.swarm_id,
            req.client_request_id.as_deref(),
            &req_hash,
            &task,
            &now,
        )?;
        Ok(MutationOutcome {
            data: task,
            events: vec![ev],
            idempotent_replay: false,
        })
    })
}

pub fn update_task_dep(
    db: &SwarmDb,
    req: &TaskDepRequest,
) -> Result<MutationOutcome<Vec<TaskDependency>>, CoreError> {
    if !matches!(req.op.as_str(), "add" | "remove") {
        return Err(CoreError::InvalidArgument("op must be 'add' or 'remove'".into()));
    }
    let req_hash = hash_request(req)?;
    db.write(|tx| {
        if let Some(cached) = check_idempotency::<Vec<TaskDependency>>(
            tx,
            "swarm_task_dep",
            &req.swarm_id,
            req.client_request_id.as_deref(),
            &req_hash,
        )? {
            return Ok(MutationOutcome {
                data: cached,
                events: vec![],
                idempotent_replay: true,
            });
        }

        let swarm = fetch_swarm_conn(tx, &req.swarm_id)?;
        ensure_writable_swarm(&swarm)?;
        let _ = fetch_task_conn(tx, &req.swarm_id, &req.task_id)?;
        let _ = fetch_task_conn(tx, &req.swarm_id, &req.depends_on_task_id)?;
        let now = now_rfc3339();
        let existing = fetch_deps_conn(tx, &req.swarm_id)?;
        let mut events = Vec::new();

        if req.op == "add" {
            check_add_dependency(&existing, &req.task_id, &req.depends_on_task_id)?;
            let changed = tx.execute(
                "INSERT OR IGNORE INTO task_dependencies (swarm_id, task_id, depends_on_task_id, created_at)
                 VALUES (?1, ?2, ?3, ?4)",
                params![req.swarm_id, req.task_id, req.depends_on_task_id, now],
            )?;
            if changed > 0 {
                let dep = TaskDependency {
                    swarm_id: req.swarm_id.clone(),
                    task_id: req.task_id.clone(),
                    depends_on_task_id: req.depends_on_task_id.clone(),
                    created_at: now.clone(),
                };
                events.push(append_event(
                    tx,
                    &req.swarm_id,
                    EventType::TaskDepAdded,
                    None,
                    Some(&req.task_id),
                    json!({
                        "dependency": dep,
                        "task_id": req.task_id,
                        "depends_on_task_id": req.depends_on_task_id,
                    }),
                    &now,
                )?);
            }
        } else {
            let changed = tx.execute(
                "DELETE FROM task_dependencies
                 WHERE swarm_id = ?1 AND task_id = ?2 AND depends_on_task_id = ?3",
                params![req.swarm_id, req.task_id, req.depends_on_task_id],
            )?;
            if changed > 0 {
                events.push(append_event(
                    tx,
                    &req.swarm_id,
                    EventType::TaskDepRemoved,
                    None,
                    Some(&req.task_id),
                    json!({
                        "task_id": req.task_id,
                        "depends_on_task_id": req.depends_on_task_id,
                    }),
                    &now,
                )?);
            }
        }

        let deps = fetch_deps_conn(tx, &req.swarm_id)?;
        save_idempotency(
            tx,
            "swarm_task_dep",
            &req.swarm_id,
            req.client_request_id.as_deref(),
            &req_hash,
            &deps,
            &now,
        )?;
        Ok(MutationOutcome {
            data: deps,
            events,
            idempotent_replay: false,
        })
    })
}

pub fn list_tasks(
    db: &SwarmDb,
    swarm_id: &str,
    status: Option<TaskStatus>,
    owner: Option<&str>,
) -> Result<(Vec<Task>, Vec<TaskDependency>), CoreError> {
    db.read(|conn| {
        let _swarm = fetch_swarm_conn(conn, swarm_id)?;
        let owner_id = if let Some(o) = owner {
            Some(resolve_member_ref_conn(conn, swarm_id, o)?.member_id)
        } else {
            None
        };
        let tasks: Vec<Task> = fetch_tasks_conn(conn, swarm_id)?
            .into_iter()
            .filter(|t| status.is_none_or(|s| t.status == s))
            .filter(|t| owner_id.as_ref().is_none_or(|id| t.owner_member_id.as_deref() == Some(id.as_str())))
            .collect();
        let deps = fetch_deps_conn(conn, swarm_id)?;
        Ok((tasks, deps))
    })
}

pub fn get_ready_tasks(db: &SwarmDb, swarm_id: &str) -> Result<Vec<Task>, CoreError> {
    db.read(|conn| {
        let _swarm = fetch_swarm_conn(conn, swarm_id)?;
        let tasks = fetch_tasks_conn(conn, swarm_id)?;
        let deps = fetch_deps_conn(conn, swarm_id)?;
        Ok(ready_tasks(&tasks, &deps).into_iter().cloned().collect())
    })
}

pub fn apply_control(
    db: &SwarmDb,
    req: &ControlRequest,
) -> Result<MutationOutcome<Value>, CoreError> {
    let req_hash = hash_request(req)?;
    match &req.action {
        ControlAction::Pause { reason } => db.write(|tx| {
            if let Some(cached) = check_idempotency::<Value>(
                tx,
                "swarm_control",
                &req.swarm_id,
                req.client_request_id.as_deref(),
                &req_hash,
            )? {
                return Ok(MutationOutcome {
                    data: cached,
                    events: vec![],
                    idempotent_replay: true,
                });
            }
            let mut swarm = fetch_swarm_conn(tx, &req.swarm_id)?;
            ensure_swarm_transition(swarm.status, SwarmStatus::Paused)?;
            let now = now_rfc3339();
            swarm.status = SwarmStatus::Paused;
            swarm.updated_at = now.clone();
            tx.execute(
                "UPDATE swarms SET status = 'paused', updated_at = ?2 WHERE swarm_id = ?1",
                params![swarm.swarm_id, now],
            )?;
            let ev = append_event(
                tx,
                &swarm.swarm_id,
                EventType::SwarmPaused,
                None,
                Some(&swarm.swarm_id),
                json!({ "reason": reason, "swarm": swarm }),
                &now,
            )?;
            let data = json!({ "status": "paused", "swarm": swarm });
            save_idempotency(tx, "swarm_control", &swarm.swarm_id, req.client_request_id.as_deref(), &req_hash, &data, &now)?;
            Ok(MutationOutcome { data, events: vec![ev], idempotent_replay: false })
        }),
        ControlAction::Resume => db.write(|tx| {
            if let Some(cached) = check_idempotency::<Value>(
                tx,
                "swarm_control",
                &req.swarm_id,
                req.client_request_id.as_deref(),
                &req_hash,
            )? {
                return Ok(MutationOutcome {
                    data: cached,
                    events: vec![],
                    idempotent_replay: true,
                });
            }
            let mut swarm = fetch_swarm_conn(tx, &req.swarm_id)?;
            ensure_swarm_transition(swarm.status, SwarmStatus::Active)?;
            let now = now_rfc3339();
            swarm.status = SwarmStatus::Active;
            swarm.updated_at = now.clone();
            tx.execute(
                "UPDATE swarms SET status = 'active', updated_at = ?2 WHERE swarm_id = ?1",
                params![swarm.swarm_id, now],
            )?;
            let ev = append_event(
                tx,
                &swarm.swarm_id,
                EventType::SwarmResumed,
                None,
                Some(&swarm.swarm_id),
                json!({ "swarm": swarm }),
                &now,
            )?;
            let data = json!({ "status": "active", "swarm": swarm });
            save_idempotency(tx, "swarm_control", &swarm.swarm_id, req.client_request_id.as_deref(), &req_hash, &data, &now)?;
            Ok(MutationOutcome { data, events: vec![ev], idempotent_replay: false })
        }),
        ControlAction::Complete { summary } => db.write(|tx| {
            if let Some(cached) = check_idempotency::<Value>(
                tx,
                "swarm_control",
                &req.swarm_id,
                req.client_request_id.as_deref(),
                &req_hash,
            )? {
                return Ok(MutationOutcome {
                    data: cached,
                    events: vec![],
                    idempotent_replay: true,
                });
            }
            let mut swarm = fetch_swarm_conn(tx, &req.swarm_id)?;
            ensure_swarm_transition(swarm.status, SwarmStatus::Completed)?;
            let now = now_rfc3339();
            swarm.status = SwarmStatus::Completed;
            swarm.updated_at = now.clone();
            tx.execute(
                "UPDATE swarms SET status = 'completed', updated_at = ?2 WHERE swarm_id = ?1",
                params![swarm.swarm_id, now],
            )?;
            let ev = append_event(
                tx,
                &swarm.swarm_id,
                EventType::SwarmUpdated,
                None,
                Some(&swarm.swarm_id),
                json!({ "summary": summary, "swarm": swarm }),
                &now,
            )?;
            let data = json!({ "status": "completed", "swarm": swarm });
            save_idempotency(tx, "swarm_control", &swarm.swarm_id, req.client_request_id.as_deref(), &req_hash, &data, &now)?;
            Ok(MutationOutcome { data, events: vec![ev], idempotent_replay: false })
        }),
        ControlAction::Close { reason } => db.write(|tx| {
            if let Some(cached) = check_idempotency::<Value>(
                tx,
                "swarm_control",
                &req.swarm_id,
                req.client_request_id.as_deref(),
                &req_hash,
            )? {
                return Ok(MutationOutcome {
                    data: cached,
                    events: vec![],
                    idempotent_replay: true,
                });
            }
            let mut swarm = fetch_swarm_conn(tx, &req.swarm_id)?;
            ensure_swarm_transition(swarm.status, SwarmStatus::Closed)?;
            let now = now_rfc3339();
            swarm.status = SwarmStatus::Closed;
            swarm.closed_at = Some(now.clone());
            swarm.updated_at = now.clone();
            tx.execute(
                "UPDATE swarms SET status = 'closed', closed_at = ?2, updated_at = ?2 WHERE swarm_id = ?1",
                params![swarm.swarm_id, now],
            )?;
            let ev = append_event(
                tx,
                &swarm.swarm_id,
                EventType::SwarmClosed,
                None,
                Some(&swarm.swarm_id),
                json!({ "reason": reason, "swarm": swarm }),
                &now,
            )?;
            let data = json!({ "status": "closed", "swarm": swarm });
            save_idempotency(tx, "swarm_control", &swarm.swarm_id, req.client_request_id.as_deref(), &req_hash, &data, &now)?;
            Ok(MutationOutcome { data, events: vec![ev], idempotent_replay: false })
        }),
        ControlAction::UserPost {
            body,
            kind,
            task_id,
            reply_to_seq,
        } => {
            let out = post_board(
                db,
                &PostBoardRequest {
                    swarm_id: req.swarm_id.clone(),
                    author: Some("user".to_string()),
                    kind: kind.unwrap_or(PostKind::User),
                    body: body.clone(),
                    task_id: task_id.clone(),
                    reply_to_seq: *reply_to_seq,
                    metadata: Some(json!({ "source": "control" })),
                    client_request_id: req.client_request_id.clone(),
                },
            )?;
            Ok(MutationOutcome {
                data: serde_json::to_value(out.data)?,
                events: out.events,
                idempotent_replay: out.idempotent_replay,
            })
        }
        ControlAction::KillMember {
            name,
            reason,
            worktree_landed,
            force,
        } => {
            let out = kill_member(
                db,
                &KillMemberRequest {
                    swarm_id: req.swarm_id.clone(),
                    member: name.clone(),
                    reason: reason.clone(),
                    worktree_landed: *worktree_landed,
                    force: *force,
                    client_request_id: req.client_request_id.clone(),
                    actor_member: None,
                },
            )?;
            Ok(MutationOutcome {
                data: serde_json::to_value(out.data)?,
                events: out.events,
                idempotent_replay: out.idempotent_replay,
            })
        }
        ControlAction::SwitchModel {
            name,
            provider,
            model,
            model_options,
        } => {
            let out = update_member(
                db,
                &UpdateMemberRequest {
                    swarm_id: req.swarm_id.clone(),
                    member: name.clone(),
                    state: None,
                    group_name: None,
                    workspace_mode: None,
                    worktree_path: None,
                    worktree_branch: None,
                    has_unlanded_changes: None,
                    provider: provider.clone(),
                    model: Some(model.clone()),
                    model_options: model_options.clone(),
                    t3_thread_id: None,
                    t3_task_id: None,
                    pending_approval_count: None,
                    quota_reason: None,
                    brief: None,
                    metadata: None,
                    profile_id: None,
                    client_request_id: req.client_request_id.clone(),
                },
            )?;
            Ok(MutationOutcome {
                data: serde_json::to_value(out.data)?,
                events: out.events,
                idempotent_replay: out.idempotent_replay,
            })
        }
        ControlAction::UpdateTask {
            task_id,
            status,
            owner,
            reviewer,
            result_summary,
            blocked_reason,
        } => {
            let out = update_task(
                db,
                &UpdateTaskRequest {
                    swarm_id: req.swarm_id.clone(),
                    task_id: task_id.clone(),
                    title: None,
                    description: None,
                    status: *status,
                    expected_status: None,
                    priority: None,
                    owner: owner.clone(),
                    reviewer: reviewer.clone(),
                    owned_paths: None,
                    verification_cmd: None,
                    attempt_count: None,
                    max_attempts: None,
                    blocked_reason: blocked_reason.clone(),
                    result_summary: result_summary.clone(),
                    metadata: None,
                    client_request_id: req.client_request_id.clone(),
                    stage: None,
                    merge_status: None,
                    branch_name: None,
                    head_sha: None,
                    pr_url: None,
                },
            )?;
            Ok(MutationOutcome {
                data: serde_json::to_value(out.data)?,
                events: out.events,
                idempotent_replay: out.idempotent_replay,
            })
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct MonitorNudgeResult {
    pub event: EventEnvelope,
    pub post: BoardPost,
    pub wake_targets: Vec<WakeTarget>,
}

pub fn emit_monitor_nudge(
    db: &SwarmDb,
    swarm_id: &str,
    target_member: &str,
    reason: &str,
    attempt: u32,
    next_backoff_secs: u64,
    stalled_task_ids: &[String],
) -> Result<MutationOutcome<MonitorNudgeResult>, CoreError> {
    db.write(|tx| {
        let swarm = fetch_swarm_conn(tx, swarm_id)?;
        let now = now_rfc3339();
        let body = format!(
            "@{target_member} [monitor nudge #{attempt}] {reason} (tasks: {})",
            if stalled_task_ids.is_empty() {
                "none".to_string()
            } else {
                stalled_task_ids.join(", ")
            }
        );
        let (post, wake_targets, mut events) = insert_post_internal(
            tx,
            &swarm,
            None,
            "monitor",
            PostKind::Alert,
            &body,
            stalled_task_ids.first().map(String::as_str),
            None,
            json!({ "monitor_reason": reason, "attempt": attempt }),
            None,
            &now,
        )?;
        let nudge_ev = append_event(
            tx,
            swarm_id,
            EventType::MonitorNudged,
            None,
            Some(target_member),
            json!({
                "target_member": target_member,
                "reason": reason,
                "attempt": attempt,
                "next_backoff_secs": next_backoff_secs,
                "stalled_task_ids": stalled_task_ids,
                "post_seq": post.post_seq,
            }),
            &now,
        )?;
        events.push(nudge_ev.clone());
        Ok(MutationOutcome {
            data: MonitorNudgeResult {
                event: nudge_ev,
                post,
                wake_targets,
            },
            events,
            idempotent_replay: false,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_swarm_lifecycle_and_invariants() {
        let db = SwarmDb::open_in_memory().unwrap();

        // Init + idempotency replay & conflict
        let init_req = InitSwarmRequest {
            title: "Demo Swarm".into(),
            goal: "Ship t3-swarm".into(),
            client_request_id: Some("req-init-0001".into()),
            ..Default::default()
        };
        let created = init_swarm(&db, &init_req).unwrap();
        assert!(!created.idempotent_replay);
        let sid = created.data.swarm_id.clone();

        let replay = init_swarm(&db, &init_req).unwrap();
        assert!(replay.idempotent_replay);
        assert_eq!(replay.data.swarm_id, sid);

        let mut conflict_req = init_req.clone();
        conflict_req.title = "Different".into();
        assert!(matches!(
            init_swarm(&db, &conflict_req),
            Err(CoreError::IdempotencyConflict(_))
        ));

        // Add coordinator + sharded worker pool + verifier
        add_members(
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
                provider: Some("antigravity".into()),
                model: Some("gemini-pro-orchestrator-neon".into()),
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

        let pool = add_members(
            &db,
            &AddMemberRequest {
                swarm_id: sid.clone(),
                name: "fix".into(),
                role: MemberRole::Worker,
                group_name: None,
                count: None,
                tasks: Some(vec!["Fix parser".into(), "Fix api".into()]),
                workspace_mode: Some(WorkspaceMode::Worktree),
                worktree_path: None,
                worktree_branch: None,
                provider: Some("codex".into()),
                model: Some("gpt-6-luna".into()),
                model_options: None,
                t3_thread_id: None,
                t3_task_id: None,
                brief: "Own only assigned module".into(),
                post_brief: Some(true),
                metadata: None,
                client_request_id: None,
                parent_member: None,
                can_spawn_helpers: None,
                profile_id: None,
                forked_from_member: None,
            },
        )
        .unwrap();
        assert_eq!(pool.data.len(), 2);
        assert_eq!(pool.data[0].name, "fix-1");
        assert_eq!(pool.data[1].name, "fix-2");

        add_members(
            &db,
            &AddMemberRequest {
                swarm_id: sid.clone(),
                name: "verifier".into(),
                role: MemberRole::Verifier,
                group_name: None,
                count: None,
                tasks: None,
                workspace_mode: Some(WorkspaceMode::Shared),
                worktree_path: None,
                worktree_branch: None,
                provider: Some("claudeAgent".into()),
                model: Some("claude-sonnet-5-6".into()),
                model_options: None,
                t3_thread_id: Some("thr_ver".into()),
                t3_task_id: None,
                brief: "Review diffs".into(),
                post_brief: Some(true),
                metadata: None,
                client_request_id: None,
                parent_member: None,
                can_spawn_helpers: None,
                profile_id: None,
                forked_from_member: None,
            },
        )
        .unwrap();

        // Worktree kill guard blocks kill until worktree_landed=true
        let kill_blocked = kill_member(
            &db,
            &KillMemberRequest {
                swarm_id: sid.clone(),
                member: "fix-2".into(),
                reason: Some("done".into()),
                worktree_landed: false,
                force: false,
                client_request_id: None,
                actor_member: None,
            },
        );
        assert!(matches!(kill_blocked, Err(CoreError::InvalidStateTransition(_))));

        let killed = kill_member(
            &db,
            &KillMemberRequest {
                swarm_id: sid.clone(),
                member: "fix-2".into(),
                reason: Some("merged".into()),
                worktree_landed: true,
                force: false,
                client_request_id: None,
                actor_member: None,
            },
        )
        .unwrap();
        assert_eq!(killed.data.state, MemberState::Killed);

        // Tasks & DAG cycle guard
        let t1 = create_task(
            &db,
            &CreateTaskRequest {
                swarm_id: sid.clone(),
                task_id: None,
                parent_task_id: None,
                title: "Task 1".into(),
                description: String::new(),
                priority: Some(1),
                owner: Some("fix-1".into()),
                reviewer: Some("verifier".into()),
                owned_paths: vec!["src/a.rs".into()],
                verification_cmd: Some("cargo test".into()),
                max_attempts: Some(3),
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
        let t2 = create_task(
            &db,
            &CreateTaskRequest {
                swarm_id: sid.clone(),
                task_id: None,
                parent_task_id: None,
                title: "Task 2".into(),
                description: String::new(),
                priority: Some(2),
                owner: Some("fix-1".into()),
                reviewer: Some("verifier".into()),
                owned_paths: vec![],
                verification_cmd: None,
                max_attempts: Some(3),
                depends_on: vec![t1.data.task_id.clone()],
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
        assert!(matches!(
            update_task_dep(
                &db,
                &TaskDepRequest {
                    swarm_id: sid.clone(),
                    task_id: t1.data.task_id.clone(),
                    depends_on_task_id: t2.data.task_id.clone(),
                    op: "add".into(),
                    client_request_id: None,
                }
            ),
            Err(CoreError::CycleDetected { .. })
        ));
        assert_eq!(get_ready_tasks(&db, &sid).unwrap().len(), 1);

        // Ordinary updates and control actions must obey the same DAG invariant as claims.
        let start: UpdateTaskRequest = serde_json::from_value(json!({
            "swarm_id": sid, "task_id": t2.data.task_id, "status": "in_progress"
        }))
        .unwrap();
        assert!(matches!(
            update_task(&db, &start),
            Err(CoreError::Conflict(_))
        ));
        let control: ControlRequest = serde_json::from_value(json!({
            "swarm_id": sid,
            "action": {"type": "update_task", "task_id": t2.data.task_id, "status": "in_progress"}
        }))
        .unwrap();
        assert!(matches!(
            apply_control(&db, &control),
            Err(CoreError::Conflict(_))
        ));
        assert_eq!(
            list_tasks(&db, &sid, None, None)
                .unwrap()
                .0
                .into_iter()
                .find(|t| t.task_id == t2.data.task_id)
                .unwrap()
                .status,
            TaskStatus::Pending
        );

        // Anti-ping-pong budget escalates to coordinator at 6th reversal
        let mut last_post_res = None;
        for i in 1..=7 {
            let (author, target) = if i % 2 == 1 {
                ("fix-1", "@verifier")
            } else {
                ("verifier", "@fix-1")
            };
            let res = post_board(
                &db,
                &PostBoardRequest {
                    swarm_id: sid.clone(),
                    author: Some(author.into()),
                    kind: PostKind::Review,
                    body: format!("{target} round {i}"),
                    task_id: Some(t1.data.task_id.clone()),
                    reply_to_seq: None,
                    metadata: None,
                    client_request_id: None,
                },
            )
            .unwrap();
            last_post_res = Some(res);
        }
        let hit = last_post_res.unwrap();
        assert!(hit.data.bounce_exceeded);
        assert!(hit.events.iter().any(|e| e.event_type == EventType::BudgetExceeded));
        assert!(hit.data.wake_targets.iter().any(|w| w.name == "coordinator"));
        assert!(!hit.data.wake_targets.iter().any(|w| w.name == "verifier"));

        // Verify snapshot & incremental events
        let snap = get_snapshot(&db, &sid).unwrap();
        assert_eq!(snap.members.len(), 4);
        assert_eq!(snap.tasks.len(), 2);
        assert!(snap.stats.bounce_alerts >= 1);
        let (latest, evs) = get_events_since(&db, &sid, 2, None).unwrap();
        assert_eq!(latest, snap.latest_event_seq);
        assert_eq!(evs.len() as i64, latest - 2);
    }

    #[test]
    fn emit_monitor_nudge_returns_coordinator_wake_target_unless_paused_quota() {
        let db = SwarmDb::open_in_memory().unwrap();
        let swarm = init_swarm(
            &db,
            &InitSwarmRequest {
                title: "Nudge Target Test".into(),
                ..Default::default()
            },
        )
        .unwrap()
        .data;
        let sid = swarm.swarm_id;
        add_members(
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

        create_task(
            &db,
            &CreateTaskRequest {
                swarm_id: sid.clone(),
                task_id: Some("tsk_01".into()),
                parent_task_id: None,
                title: "Stalled task".into(),
                description: String::new(),
                priority: Some(1),
                owner: Some("coordinator".into()),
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

        let nudge = emit_monitor_nudge(
            &db,
            &sid,
            "coordinator",
            "all_waiting_with_open_tasks",
            1,
            120,
            &["tsk_01".into()],
        )
        .unwrap();
        assert_eq!(nudge.data.post.kind, PostKind::Alert);
        assert!(nudge.data.wake_targets.iter().any(|w| w.name == "coordinator"));
        assert_eq!(nudge.data.wake_targets[0].t3_thread_id.as_deref(), Some("thr_coord"));

        // Pause coordinator on quota -> must omit from wake_targets
        update_member(
            &db,
            &UpdateMemberRequest {
                swarm_id: sid.clone(),
                member: "coordinator".into(),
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
                quota_reason: Some("HTTP 429".into()),
                brief: None,
                metadata: None,
                profile_id: None,
                client_request_id: None,
            },
        )
        .unwrap();
        let skipped = emit_monitor_nudge(
            &db,
            &sid,
            "coordinator",
            "all_waiting_with_open_tasks",
            2,
            240,
            &[],
        )
        .unwrap();
        assert!(!skipped.data.wake_targets.iter().any(|w| w.name == "coordinator"));
    }

    #[test]
    fn recursive_spawn_guardrails_and_parent_scoped_kill() {
        let db = SwarmDb::open_in_memory().unwrap();
        let sw = init_swarm(
            &db,
            &InitSwarmRequest {
                title: "Spawn Guardrail Test".into(),
                max_spawn_depth: Some(2),
                max_active_members: Some(4),
                token_budget: Some(1_000),
                ..Default::default()
            },
        )
        .unwrap()
        .data;
        let sid = sw.swarm_id;

        let mk = |name: &str, role: MemberRole, parent: Option<&str>, can_spawn: bool| AddMemberRequest {
            swarm_id: sid.clone(),
            name: name.into(),
            role,
            group_name: None,
            count: None,
            tasks: None,
            workspace_mode: Some(WorkspaceMode::Shared),
            worktree_path: None,
            worktree_branch: None,
            provider: None,
            model: None,
            model_options: None,
            t3_thread_id: None,
            t3_task_id: None,
            brief: String::new(),
            post_brief: Some(false),
            metadata: None,
            client_request_id: None,
            parent_member: parent.map(String::from),
            can_spawn_helpers: Some(can_spawn),
            profile_id: None,
            forked_from_member: None,
        };

        add_members(&db, &mk("coordinator", MemberRole::Coordinator, None, true)).unwrap();
        let lead = add_members(&db, &mk("lead", MemberRole::Worker, Some("coordinator"), true))
            .unwrap()
            .data[0]
            .clone();
        assert_eq!(lead.spawn_depth, 1);

        // Helper at depth 2 allowed, cannot spawn depth 3
        let helper = add_members(&db, &mk("helper-a", MemberRole::Worker, Some("lead"), true))
            .unwrap()
            .data[0]
            .clone();
        assert_eq!(helper.spawn_depth, 2);
        assert!(add_members(&db, &mk("too-deep", MemberRole::Worker, Some("helper-a"), false)).is_err());

        // Plain worker without permission cannot spawn
        add_members(&db, &mk("plain", MemberRole::Worker, Some("coordinator"), false)).unwrap();
        assert!(add_members(&db, &mk("illegal-child", MemberRole::Worker, Some("plain"), false)).is_err());

        // Ownership-scoped kill: plain cannot kill helper-a (spawned by lead), lead CAN kill helper-a
        assert!(matches!(
            kill_member(
                &db,
                &KillMemberRequest {
                    swarm_id: sid.clone(),
                    member: "helper-a".into(),
                    reason: None,
                    worktree_landed: false,
                    force: false,
                    client_request_id: None,
                    actor_member: Some("plain".into()),
                }
            ),
            Err(CoreError::Forbidden(_))
        ));
        let killed = kill_member(
            &db,
            &KillMemberRequest {
                swarm_id: sid.clone(),
                member: "helper-a".into(),
                reason: Some("done".into()),
                worktree_landed: false,
                force: false,
                client_request_id: None,
                actor_member: Some("lead".into()),
            },
        )
        .unwrap();
        assert_eq!(killed.data.state, MemberState::Killed);

        // Exceed token budget -> blocks new member spawn
        super::super::v2_repo::record_usage(
            &db,
            &super::super::v2_repo::RecordUsageRequest {
                swarm_id: sid.clone(),
                member: Some("lead".into()),
                task_id: None,
                provider: Some("openai".into()),
                model: Some("gpt-5".into()),
                source: Some("manual".into()),
                turn_ref: Some("t-budget".into()),
                input_tokens: 1_200,
                cache_read_tokens: 0,
                cache_write_tokens: 0,
                output_tokens: 100,
                reasoning_tokens: 0,
                cost_usd: None,
            },
        )
        .unwrap();
        assert!(matches!(
            add_members(&db, &mk("after-budget", MemberRole::Worker, Some("coordinator"), false)),
            Err(CoreError::Conflict(_))
        ));
    }

    #[test]
    fn update_member_sets_and_clears_profile_id() {
        let db = SwarmDb::open_in_memory().unwrap();
        let sw = init_swarm(
            &db,
            &InitSwarmRequest {
                title: "Profile Update Test".into(),
                ..Default::default()
            },
        )
        .unwrap()
        .data;
        let sid = sw.swarm_id;

        add_members(
            &db,
            &AddMemberRequest {
                swarm_id: sid.clone(),
                name: "backend".into(),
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
                t3_thread_id: None,
                t3_task_id: None,
                brief: String::new(),
                post_brief: Some(false),
                metadata: None,
                client_request_id: None,
                parent_member: None,
                can_spawn_helpers: Some(false),
                profile_id: Some("profile-backend-rust".into()),
                forked_from_member: None,
            },
        )
        .unwrap();

        let updated = update_member(
            &db,
            &UpdateMemberRequest {
                swarm_id: sid.clone(),
                member: "backend".into(),
                state: None,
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
                profile_id: Some("  profile-backend-general  ".into()),
                client_request_id: None,
            },
        )
        .unwrap();
        assert_eq!(
            updated.data.profile_id.as_deref(),
            Some("profile-backend-general")
        );
        let snap = get_snapshot(&db, &sid).unwrap();
        let persisted = snap.members.iter().find(|m| m.name == "backend").unwrap();
        assert_eq!(
            persisted.profile_id.as_deref(),
            Some("profile-backend-general")
        );

        let cleared = update_member(
            &db,
            &UpdateMemberRequest {
                swarm_id: sid.clone(),
                member: "backend".into(),
                state: None,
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
                profile_id: Some("   ".into()),
                client_request_id: None,
            },
        )
        .unwrap();
        assert_eq!(cleared.data.profile_id, None);
        let snap2 = get_snapshot(&db, &sid).unwrap();
        let persisted2 = snap2.members.iter().find(|m| m.name == "backend").unwrap();
        assert_eq!(persisted2.profile_id, None);
    }
}
