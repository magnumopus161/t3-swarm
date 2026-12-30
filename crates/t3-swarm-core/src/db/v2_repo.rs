use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::db::SwarmDb;
use crate::domain::{now_rfc3339, Member, PostKind};
use crate::error::CoreError;
use crate::ids::generate_prefixed_id;
use crate::pricing::{cache_hit_pct, calculate_cost_usd};
use crate::profiles::BUILTIN_PROFILES;
use crate::v2_domain::*;

fn json_vec_str(raw: &str) -> Vec<String> {
    serde_json::from_str::<Vec<String>>(raw).unwrap_or_default()
}

fn json_val(raw: &str) -> Value {
    serde_json::from_str::<Value>(raw).unwrap_or_else(|_| json!({}))
}

fn map_artifact(row: &Row<'_>) -> rusqlite::Result<Artifact> {
    let kind_s: String = row.get("kind")?;
    let meta_s: String = row.get("metadata_json")?;
    Ok(Artifact {
        artifact_id: row.get("artifact_id")?,
        swarm_id: row.get("swarm_id")?,
        task_id: row.get("task_id")?,
        member_id: row.get("member_id")?,
        kind: ArtifactKind::parse(&kind_s).unwrap_or(ArtifactKind::Other),
        title: row.get("title")?,
        path_or_url: row.get("path_or_url")?,
        mime_type: row.get("mime_type")?,
        caption: row.get("caption")?,
        metadata: json_val(&meta_s),
        event_seq: row.get("event_seq")?,
        created_at: row.get("created_at")?,
    })
}

fn map_memory(row: &Row<'_>) -> rusqlite::Result<MemoryEntry> {
    let tier_s: String = row.get("tier")?;
    let tags_s: String = row.get("tags_json")?;
    let paths_s: String = row.get("touched_paths_json")?;
    Ok(MemoryEntry {
        memory_id: row.get("memory_id")?,
        repo_scope: row.get("repo_scope")?,
        tier: MemoryTier::parse(&tier_s).unwrap_or(MemoryTier::Semantic),
        title: row.get("title")?,
        content: row.get("content")?,
        tags: json_vec_str(&tags_s),
        touched_paths: json_vec_str(&paths_s),
        verified_commit: row.get("verified_commit")?,
        confidence: row.get("confidence")?,
        hit_count: row.get("hit_count")?,
        stale: row.get::<_, i64>("stale")? != 0,
        source_swarm_id: row.get("source_swarm_id")?,
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
    })
}

fn map_skill(row: &Row<'_>) -> rusqlite::Result<SkillCatalogEntry> {
    let src_s: String = row.get("source_type")?;
    let tags_s: String = row.get("tags_json")?;
    Ok(SkillCatalogEntry {
        skill_id: row.get("skill_id")?,
        domain: row.get("domain")?,
        title: row.get("title")?,
        source_type: SkillSourceType::parse(&src_s).unwrap_or(SkillSourceType::Harvested),
        source_uri: row.get("source_uri")?,
        content_md: row.get("content_md")?,
        tags: json_vec_str(&tags_s),
        recommended_role: row.get("recommended_role")?,
        recommended_model_tier: row.get("recommended_model_tier")?,
        installed_path: row.get("installed_path")?,
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
    })
}

fn map_quota(row: &Row<'_>) -> rusqlite::Result<ProviderQuota> {
    let st_s: String = row.get("status")?;
    Ok(ProviderQuota {
        provider: row.get("provider")?,
        model: row.get("model")?,
        status: QuotaStatus::parse(&st_s).unwrap_or(QuotaStatus::Available),
        reason: row.get("reason")?,
        reset_at: row.get("reset_at")?,
        scheduled_resume_task_id: row.get("scheduled_resume_task_id")?,
        updated_at: row.get("updated_at")?,
    })
}

fn map_stage_gate(row: &Row<'_>) -> rusqlite::Result<StageGate> {
    let st_s: String = row.get("status")?;
    Ok(StageGate {
        gate_id: row.get("gate_id")?,
        swarm_id: row.get("swarm_id")?,
        stage: row.get("stage")?,
        name: row.get("name")?,
        status: StageGateStatus::parse(&st_s).unwrap_or(StageGateStatus::Pending),
        requires_human_approval: row.get::<_, i64>("requires_human_approval")? != 0,
        approved_by_human: row.get::<_, i64>("approved_by_human")? != 0,
        required_cmd: row.get("required_cmd")?,
        evidence_artifact_id: row.get("evidence_artifact_id")?,
        checked_by_member_id: row.get("checked_by_member_id")?,
        notes: row.get("notes")?,
        updated_at: row.get("updated_at")?,
    })
}

fn resolve_member_opt(conn: &Connection, swarm_id: &str, name_or_id: Option<&str>) -> Option<Member> {
    let key = name_or_id?.trim().trim_start_matches('@');
    if key.is_empty() {
        return None;
    }
    super::repo::get_member_by_name_or_id(conn, swarm_id, key).ok().flatten()
}

#[allow(clippy::too_many_arguments)]
fn format_rehydration_prompt(
    member_name: Option<&str>,
    task_id: Option<&str>,
    summary: &str,
    touched_files: &[String],
    verified_cmds: &[String],
    next_steps: &[String],
    branch: Option<&str>,
    head_sha: Option<&str>,
) -> String {
    let mut lines = Vec::new();
    lines.push(format!(
        "[Compact Handoff Checkpoint]{}{}",
        member_name.map(|n| format!(" member=@{n}")).unwrap_or_default(),
        task_id.map(|t| format!(" task={t}")).unwrap_or_default(),
    ));
    if branch.is_some() || head_sha.is_some() {
        lines.push(format!(
            "Git: branch={} sha={}",
            branch.unwrap_or("n/a"),
            head_sha.unwrap_or("n/a")
        ));
    }
    lines.push(format!("Summary: {}", summary.trim()));
    if !touched_files.is_empty() {
        lines.push(format!("Touched: {}", touched_files.join(", ")));
    }
    if !verified_cmds.is_empty() {
        lines.push(format!("Verified: {}", verified_cmds.join(" | ")));
    }
    if !next_steps.is_empty() {
        lines.push("Next:".to_string());
        for s in next_steps {
            lines.push(format!("- {s}"));
        }
    }
    lines.join("\n")
}

// ============================================================================
// Artifacts (incl. Visual Screenshot Timeline)
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AddArtifactRequest {
    pub swarm_id: String,
    pub task_id: Option<String>,
    pub member: Option<String>,
    pub kind: ArtifactKind,
    pub title: String,
    pub path_or_url: String,
    pub mime_type: Option<String>,
    pub caption: Option<String>,
    pub metadata: Option<Value>,
    pub event_seq: Option<i64>,
    #[serde(default)]
    pub slot: Option<String>,
    #[serde(default)]
    pub viewport: Option<String>,
    #[serde(default)]
    pub comparison_group: Option<String>,
    #[serde(default)]
    pub how_to_test: Option<String>,
    #[serde(default)]
    pub scope_summary: Option<String>,
    #[serde(default)]
    pub implementation_notes: Option<String>,
}

fn normalize_artifact_slot(raw: &str) -> Result<String, CoreError> {
    let normalized = raw.trim().to_ascii_lowercase();
    match normalized.as_str() {
        "before" | "after" => Ok(normalized),
        _ => Err(CoreError::InvalidArgument(
            "artifact slot must be 'before' or 'after'".into(),
        )),
    }
}

fn normalize_artifact_viewport(raw: &str) -> Result<String, CoreError> {
    let normalized = raw.trim().to_ascii_lowercase();
    match normalized.as_str() {
        "desktop" | "mobile" | "tablet" | "cli" => Ok(normalized),
        _ => Err(CoreError::InvalidArgument(
            "artifact viewport must be 'desktop', 'mobile', 'tablet', or 'cli'".into(),
        )),
    }
}

fn normalize_dossier_metadata(req: &AddArtifactRequest) -> Result<Value, CoreError> {
    let has_dossier_fields = req.slot.is_some()
        || req.viewport.is_some()
        || req.comparison_group.is_some()
        || req.how_to_test.is_some()
        || req.scope_summary.is_some()
        || req.implementation_notes.is_some();

    let mut meta = match &req.metadata {
        None | Some(Value::Null) => json!({}),
        Some(v) => v.clone(),
    };

    if has_dossier_fields && !meta.is_object() {
        return Err(CoreError::InvalidArgument(
            "artifact metadata must be a JSON object when dossier fields are provided".into(),
        ));
    }

    if let Some(map) = meta.as_object_mut() {
        if let Some(ref raw) = req.slot {
            map.insert("slot".into(), Value::String(normalize_artifact_slot(raw)?));
        } else if let Some(existing) = map.get("slot")
            && !existing.is_null()
        {
            let raw = existing.as_str().ok_or_else(|| {
                CoreError::InvalidArgument("artifact slot must be 'before' or 'after'".into())
            })?;
            map.insert("slot".into(), Value::String(normalize_artifact_slot(raw)?));
        }

        if let Some(ref raw) = req.viewport {
            map.insert(
                "viewport".into(),
                Value::String(normalize_artifact_viewport(raw)?),
            );
        } else if let Some(existing) = map.get("viewport")
            && !existing.is_null()
        {
            let raw = existing.as_str().ok_or_else(|| {
                CoreError::InvalidArgument(
                    "artifact viewport must be 'desktop', 'mobile', 'tablet', or 'cli'".into(),
                )
            })?;
            map.insert(
                "viewport".into(),
                Value::String(normalize_artifact_viewport(raw)?),
            );
        }

        for (key, value) in [
            ("comparison_group", &req.comparison_group),
            ("how_to_test", &req.how_to_test),
            ("scope_summary", &req.scope_summary),
            ("implementation_notes", &req.implementation_notes),
        ] {
            if let Some(raw) = value {
                let trimmed = raw.trim();
                if !trimmed.is_empty() {
                    map.insert(key.into(), Value::String(trimmed.to_string()));
                }
            }
        }
    }

    Ok(meta)
}

pub fn add_artifact(db: &SwarmDb, req: &AddArtifactRequest) -> Result<Artifact, CoreError> {
    if req.title.trim().is_empty() || req.path_or_url.trim().is_empty() {
        return Err(CoreError::InvalidArgument(
            "artifact title and path_or_url must be non-empty".into(),
        ));
    }
    let artifact_id = generate_prefixed_id("art");
    let now = now_rfc3339();
    let meta = normalize_dossier_metadata(req)?;
    db.write(|tx| {
        let member_id = resolve_member_opt(tx, &req.swarm_id, req.member.as_deref()).map(|m| m.member_id);
        let event_seq = req.event_seq.or_else(|| {
            tx.query_row(
                "SELECT next_event_seq FROM swarms WHERE swarm_id = ?1",
                params![req.swarm_id],
                |r| r.get::<_, i64>(0),
            )
            .ok()
        });
        tx.execute(
            "INSERT INTO artifacts (artifact_id, swarm_id, task_id, member_id, kind, title, path_or_url, mime_type, caption, metadata_json, event_seq, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                artifact_id,
                req.swarm_id,
                req.task_id,
                member_id,
                req.kind.as_str(),
                req.title.trim(),
                req.path_or_url.trim(),
                req.mime_type,
                req.caption,
                serde_json::to_string(&meta)?,
                event_seq,
                now,
            ],
        )?;
        Ok(Artifact {
            artifact_id: artifact_id.clone(),
            swarm_id: req.swarm_id.clone(),
            task_id: req.task_id.clone(),
            member_id,
            kind: req.kind,
            title: req.title.trim().to_string(),
            path_or_url: req.path_or_url.trim().to_string(),
            mime_type: req.mime_type.clone(),
            caption: req.caption.clone(),
            metadata: meta.clone(),
            event_seq,
            created_at: now.clone(),
        })
    })
}

pub fn list_artifacts(
    db: &SwarmDb,
    swarm_id: &str,
    kind: Option<ArtifactKind>,
) -> Result<Vec<Artifact>, CoreError> {
    db.read(|conn| {
        let mut out = Vec::new();
        if let Some(k) = kind {
            let mut stmt = conn.prepare(
                "SELECT * FROM artifacts WHERE swarm_id = ?1 AND kind = ?2 ORDER BY created_at ASC, artifact_id ASC",
            )?;
            let rows = stmt.query_map(params![swarm_id, k.as_str()], map_artifact)?;
            for r in rows {
                out.push(r?);
            }
        } else {
            let mut stmt = conn.prepare(
                "SELECT * FROM artifacts WHERE swarm_id = ?1 ORDER BY created_at ASC, artifact_id ASC",
            )?;
            let rows = stmt.query_map(params![swarm_id], map_artifact)?;
            for r in rows {
                out.push(r?);
            }
        }
        Ok(out)
    })
}

pub fn get_artifact(db: &SwarmDb, artifact_id: &str) -> Result<Option<Artifact>, CoreError> {
    db.read(|conn| {
        conn.query_row(
            "SELECT * FROM artifacts WHERE artifact_id = ?1",
            params![artifact_id],
            map_artifact,
        )
        .optional()
        .map_err(CoreError::from)
    })
}

// ============================================================================
// Token / Cache Hit / Cost Telemetry
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecordUsageRequest {
    pub swarm_id: String,
    pub member: Option<String>,
    pub task_id: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub source: Option<String>,
    pub turn_ref: Option<String>,
    #[serde(default)]
    pub input_tokens: i64,
    #[serde(default)]
    pub cache_read_tokens: i64,
    #[serde(default)]
    pub cache_write_tokens: i64,
    #[serde(default)]
    pub output_tokens: i64,
    #[serde(default)]
    pub reasoning_tokens: i64,
    pub cost_usd: Option<f64>,
}

pub fn record_usage(db: &SwarmDb, req: &RecordUsageRequest) -> Result<UsageEntry, CoreError> {
    let now = now_rfc3339();
    let source = req.source.clone().unwrap_or_else(|| "manual".to_string());
    db.write(|tx| {
        let member = resolve_member_opt(tx, &req.swarm_id, req.member.as_deref());
        let member_id = member.as_ref().map(|m| m.member_id.clone());
        let provider = req
            .provider
            .clone()
            .or_else(|| member.as_ref().and_then(|m| m.provider.clone()));
        let model = req
            .model
            .clone()
            .or_else(|| member.as_ref().and_then(|m| m.model.clone()));
        let cost = req.cost_usd.unwrap_or_else(|| {
            calculate_cost_usd(
                provider.as_deref(),
                model.as_deref(),
                req.input_tokens,
                req.cache_read_tokens,
                req.cache_write_tokens,
                req.output_tokens + req.reasoning_tokens,
            )
        });
        let inserted = tx.execute(
            "INSERT OR IGNORE INTO usage_ledger (
                swarm_id, member_id, task_id, provider, model, source, turn_ref,
                input_tokens, cache_read_tokens, cache_write_tokens, output_tokens, reasoning_tokens,
                cost_usd, created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
            params![
                req.swarm_id,
                member_id,
                req.task_id,
                provider,
                model,
                source,
                req.turn_ref,
                req.input_tokens.max(0),
                req.cache_read_tokens.max(0),
                req.cache_write_tokens.max(0),
                req.output_tokens.max(0),
                req.reasoning_tokens.max(0),
                cost,
                now,
            ],
        )?;
        if inserted == 0
            && let Some(ref turn_ref) = req.turn_ref
            && let Some(existing) = tx
                .query_row(
                    "SELECT usage_id, swarm_id, member_id, task_id, provider, model, source, turn_ref,
                            input_tokens, cache_read_tokens, cache_write_tokens, output_tokens,
                            reasoning_tokens, cost_usd, created_at
                     FROM usage_ledger
                     WHERE swarm_id = ?1 AND member_id IS ?2 AND turn_ref = ?3
                     LIMIT 1",
                    params![req.swarm_id, member_id, turn_ref],
                    |r| {
                        Ok(UsageEntry {
                            usage_id: r.get("usage_id")?,
                            swarm_id: r.get("swarm_id")?,
                            member_id: r.get("member_id")?,
                            task_id: r.get("task_id")?,
                            provider: r.get("provider")?,
                            model: r.get("model")?,
                            source: r.get("source")?,
                            turn_ref: r.get("turn_ref")?,
                            input_tokens: r.get("input_tokens")?,
                            cache_read_tokens: r.get("cache_read_tokens")?,
                            cache_write_tokens: r.get("cache_write_tokens")?,
                            output_tokens: r.get("output_tokens")?,
                            reasoning_tokens: r.get("reasoning_tokens")?,
                            cost_usd: r.get("cost_usd")?,
                            created_at: r.get("created_at")?,
                        })
                    },
                )
                .optional()?
        {
            return Ok(existing);
        }
        let usage_id = tx.last_insert_rowid();
        Ok(UsageEntry {
            usage_id,
            swarm_id: req.swarm_id.clone(),
            member_id,
            task_id: req.task_id.clone(),
            provider,
            model,
            source: source.clone(),
            turn_ref: req.turn_ref.clone(),
            input_tokens: req.input_tokens.max(0),
            cache_read_tokens: req.cache_read_tokens.max(0),
            cache_write_tokens: req.cache_write_tokens.max(0),
            output_tokens: req.output_tokens.max(0),
            reasoning_tokens: req.reasoning_tokens.max(0),
            cost_usd: cost,
            created_at: now.clone(),
        })
    })
}

pub fn swarm_usage_totals_conn(conn: &Connection, swarm_id: &str) -> Result<(i64, f64), CoreError> {
    let (tok, cost): (i64, f64) = conn.query_row(
        "SELECT COALESCE(SUM(input_tokens + cache_read_tokens + cache_write_tokens + output_tokens + reasoning_tokens), 0),
                COALESCE(SUM(cost_usd), 0.0)
         FROM usage_ledger WHERE swarm_id = ?1",
        params![swarm_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    Ok((tok, cost))
}

pub fn get_swarm_telemetry(db: &SwarmDb, swarm_id: &str) -> Result<SwarmTelemetry, CoreError> {
    db.read(|conn| {
        let (cost_budget_usd, token_budget): (Option<f64>, Option<i64>) = conn
            .query_row(
                "SELECT cost_budget_usd, token_budget FROM swarms WHERE swarm_id = ?1",
                params![swarm_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .ok_or_else(|| CoreError::SwarmNotFound(swarm_id.to_string()))?;

        let mut stmt = conn.prepare(
            "SELECT
                u.member_id,
                COALESCE(m.name, 'unassigned') AS member_name,
                m.role,
                COALESCE(MAX(u.provider), m.provider) AS provider,
                COALESCE(MAX(u.model), m.model) AS model,
                COUNT(*) AS turns,
                COALESCE(SUM(u.input_tokens), 0) AS input_tokens,
                COALESCE(SUM(u.cache_read_tokens), 0) AS cache_read_tokens,
                COALESCE(SUM(u.cache_write_tokens), 0) AS cache_write_tokens,
                COALESCE(SUM(u.output_tokens), 0) AS output_tokens,
                COALESCE(SUM(u.reasoning_tokens), 0) AS reasoning_tokens,
                COALESCE(SUM(u.cost_usd), 0.0) AS cost_usd
             FROM usage_ledger u
             LEFT JOIN members m ON m.swarm_id = u.swarm_id AND m.member_id = u.member_id
             WHERE u.swarm_id = ?1
             GROUP BY u.member_id, member_name
             ORDER BY cost_usd DESC, member_name ASC",
        )?;

        let mut by_member = Vec::new();
        let mut turns = 0i64;
        let mut input_tokens = 0i64;
        let mut cache_read_tokens = 0i64;
        let mut cache_write_tokens = 0i64;
        let mut output_tokens = 0i64;
        let mut reasoning_tokens = 0i64;
        let mut total_cost_usd = 0.0f64;

        let rows = stmt.query_map(params![swarm_id], |r| {
            let inp: i64 = r.get("input_tokens")?;
            let cr: i64 = r.get("cache_read_tokens")?;
            let cw: i64 = r.get("cache_write_tokens")?;
            let out: i64 = r.get("output_tokens")?;
            let reas: i64 = r.get("reasoning_tokens")?;
            let cost: f64 = r.get("cost_usd")?;
            Ok(MemberTelemetry {
                member_id: r.get("member_id")?,
                member_name: r.get("member_name")?,
                role: r.get("role")?,
                provider: r.get("provider")?,
                model: r.get("model")?,
                turns: r.get("turns")?,
                input_tokens: inp,
                cache_read_tokens: cr,
                cache_write_tokens: cw,
                output_tokens: out,
                reasoning_tokens: reas,
                total_tokens: inp + cr + cw + out + reas,
                cache_hit_pct: cache_hit_pct(inp, cr, cw),
                cost_usd: (cost * 1_000_000.0).round() / 1_000_000.0,
            })
        })?;
        for r in rows {
            let mt = r?;
            turns += mt.turns;
            input_tokens += mt.input_tokens;
            cache_read_tokens += mt.cache_read_tokens;
            cache_write_tokens += mt.cache_write_tokens;
            output_tokens += mt.output_tokens;
            reasoning_tokens += mt.reasoning_tokens;
            total_cost_usd += mt.cost_usd;
            by_member.push(mt);
        }

        let total_tokens =
            input_tokens + cache_read_tokens + cache_write_tokens + output_tokens + reasoning_tokens;
        let overall_cache = cache_hit_pct(input_tokens, cache_read_tokens, cache_write_tokens);
        let total_cost_usd = (total_cost_usd * 1_000_000.0).round() / 1_000_000.0;
        let cost_budget_pct = cost_budget_usd
            .filter(|b| *b > 0.0)
            .map(|b| ((total_cost_usd * 100.0) / b * 10.0).round() / 10.0);
        let token_budget_pct = token_budget
            .filter(|b| *b > 0)
            .map(|b| ((total_tokens as f64 * 100.0) / b as f64 * 10.0).round() / 10.0);

        let mut hints = Vec::new();
        for mt in &by_member {
            if mt.input_tokens + mt.cache_read_tokens + mt.cache_write_tokens >= 5_000
                && mt.cache_hit_pct < 40.0
            {
                hints.push(OptimizationHint {
                    code: "low_cache_hit".into(),
                    severity: "warn".into(),
                    target_member: Some(mt.member_name.clone()),
                    message: format!(
                        "@{} cache hit is {:.1}% (<40%). Pin static prefix/skills first and append delta board posts at the end.",
                        mt.member_name, mt.cache_hit_pct
                    ),
                });
            }
            if mt.turns >= 4 && mt.total_tokens >= 120_000 {
                hints.push(OptimizationHint {
                    code: "consider_compact_handoff".into(),
                    severity: "info".into(),
                    target_member: Some(mt.member_name.clone()),
                    message: format!(
                        "@{} has used {} tokens across {} turns. Save a compact checkpoint and send freshContext: true.",
                        mt.member_name, mt.total_tokens, mt.turns
                    ),
                });
            }
        }
        if let Some(pct) = cost_budget_pct.filter(|p| *p >= 80.0) {
            hints.push(OptimizationHint {
                code: "cost_budget_high".into(),
                severity: if pct >= 100.0 { "error".into() } else { "warn".into() },
                target_member: None,
                message: format!("Swarm cost budget is at {pct:.1}%. Shift routine work to faster/cheaper models."),
            });
        }
        if let Some(pct) = token_budget_pct.filter(|p| *p >= 80.0) {
            hints.push(OptimizationHint {
                code: "token_budget_high".into(),
                severity: if pct >= 100.0 { "error".into() } else { "warn".into() },
                target_member: None,
                message: format!("Swarm token budget is at {pct:.1}%."),
            });
        }

        Ok(SwarmTelemetry {
            swarm_id: swarm_id.to_string(),
            turns,
            input_tokens,
            cache_read_tokens,
            cache_write_tokens,
            output_tokens,
            reasoning_tokens,
            total_tokens,
            cache_hit_pct: overall_cache,
            total_cost_usd,
            cost_budget_usd,
            cost_budget_pct,
            token_budget,
            token_budget_pct,
            by_member,
            optimization_hints: hints,
        })
    })
}

// ============================================================================
// Adversarial Debate / Critique Protocol
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PostCritiqueRequest {
    pub swarm_id: String,
    pub task_id: Option<String>,
    pub author: Option<String>,
    pub target: Option<String>,
    pub stance: CritiqueStance,
    pub severity: CritiqueSeverity,
    pub evidence_ref: String,
    pub claim: String,
    pub repro_or_fix: Option<String>,
    pub round: Option<u32>,
    pub parent_critique_id: Option<String>,
    pub resolution_status: Option<CritiqueStatus>,
}

pub fn post_critique(
    db: &SwarmDb,
    req: &PostCritiqueRequest,
) -> Result<(Critique, crate::db::repo::PostBoardResult, Vec<crate::domain::EventEnvelope>), CoreError> {
    if req.evidence_ref.trim().is_empty() {
        return Err(CoreError::InvalidArgument(
            "critique requires a concrete non-empty evidence_ref (e.g. file:line, log, or test)".into(),
        ));
    }
    if req.claim.trim().is_empty() {
        return Err(CoreError::InvalidArgument(
            "critique claim must be non-empty".into(),
        ));
    }

    if let Some(parent_id) = req.parent_critique_id.as_deref() {
        let parent_exists = db.read(|conn| {
            conn.query_row(
                "SELECT 1 FROM critiques WHERE critique_id = ?1 AND swarm_id = ?2",
                params![parent_id, req.swarm_id],
                |_| Ok(()),
            )
            .optional()
            .map_err(CoreError::from)
        })?;
        if parent_exists.is_none() {
            return Err(CoreError::InvalidArgument(format!(
                "parent_critique_id '{parent_id}' not found in swarm '{}'",
                req.swarm_id
            )));
        }
    }

    let target_mention = req
        .target
        .as_deref()
        .map(|s| format!("@{} ", s.trim().trim_start_matches('@')))
        .unwrap_or_default();
    let tag = format!(
        "[{} · {} · r{}]",
        req.stance.as_str().to_uppercase(),
        req.severity.as_str().to_uppercase(),
        req.round.unwrap_or(1)
    );
    let body = format!(
        "{target_mention}{tag} `{}` — {}{}",
        req.evidence_ref.trim(),
        req.claim.trim(),
        req.repro_or_fix
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(|s| format!("\nRepro/Fix: {}", s.trim()))
            .unwrap_or_default()
    );
    let post_kind = match req.stance {
        CritiqueStance::Ruling => PostKind::Verdict,
        CritiqueStance::Critique => PostKind::Review,
        CritiqueStance::Rebuttal => PostKind::Update,
    };
    let board_out = super::repo::post_board(
        db,
        &super::repo::PostBoardRequest {
            swarm_id: req.swarm_id.clone(),
            author: req.author.clone(),
            kind: post_kind,
            body,
            task_id: req.task_id.clone(),
            reply_to_seq: None,
            metadata: Some(json!({
                "debate": true,
                "stance": req.stance.as_str(),
                "severity": req.severity.as_str(),
                "evidence_ref": req.evidence_ref.trim(),
            })),
            client_request_id: None,
        },
    )?;

    let critique_id = generate_prefixed_id("crt");
    let now = now_rfc3339();
    let round = req.round.unwrap_or(1).max(1);
    let status = req.resolution_status.unwrap_or(match req.stance {
        CritiqueStance::Ruling => CritiqueStatus::Resolved,
        CritiqueStance::Rebuttal => CritiqueStatus::Rebutted,
        CritiqueStance::Critique => CritiqueStatus::Open,
    });
    let resolved_at = matches!(status, CritiqueStatus::Resolved | CritiqueStatus::Accepted | CritiqueStatus::Overruled)
        .then(|| now.clone());

    let critique = db.write(|tx| {
        let author_m = resolve_member_opt(tx, &req.swarm_id, req.author.as_deref());
        let target_m = resolve_member_opt(tx, &req.swarm_id, req.target.as_deref());
        let author_id = author_m.as_ref().map(|m| m.member_id.clone());
        let author_name = author_m.as_ref().map(|m| m.name.clone()).or_else(|| req.author.clone());
        let target_id = target_m.as_ref().map(|m| m.member_id.clone());
        let target_name = target_m.as_ref().map(|m| m.name.clone()).or_else(|| req.target.clone());

        tx.execute(
            "INSERT INTO critiques (
                critique_id, swarm_id, task_id, post_seq, author_member_id, target_member_id,
                stance, severity, evidence_ref, claim, repro_or_fix, round, status,
                parent_critique_id, created_at, resolved_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
            params![
                critique_id,
                req.swarm_id,
                req.task_id,
                board_out.data.post.post_seq,
                author_id,
                target_id,
                req.stance.as_str(),
                req.severity.as_str(),
                req.evidence_ref.trim(),
                req.claim.trim(),
                req.repro_or_fix,
                i64::from(round),
                status.as_str(),
                req.parent_critique_id,
                now,
                resolved_at,
            ],
        )?;

        if let Some(parent_id) = req.parent_critique_id.as_deref() {
            match req.stance {
                CritiqueStance::Rebuttal => {
                    tx.execute(
                        "UPDATE critiques SET status = 'rebutted' WHERE critique_id = ?1 AND swarm_id = ?2 AND status = 'open'",
                        params![parent_id, req.swarm_id],
                    )?;
                }
                CritiqueStance::Ruling => {
                    let ps = req
                        .resolution_status
                        .unwrap_or(CritiqueStatus::Resolved)
                        .as_str();
                    let res_ts = (ps != "rebutted").then_some(now.as_str());
                    tx.execute(
                        "UPDATE critiques SET status = ?2, resolved_at = COALESCE(?3, resolved_at) WHERE (critique_id = ?1 OR parent_critique_id = ?1) AND swarm_id = ?4 AND status IN ('open', 'rebutted')",
                        params![parent_id, ps, res_ts, req.swarm_id],
                    )?;
                }
                CritiqueStance::Critique => {}
            }
        }

        Ok(Critique {
            critique_id: critique_id.clone(),
            swarm_id: req.swarm_id.clone(),
            task_id: req.task_id.clone(),
            post_seq: Some(board_out.data.post.post_seq),
            author_member_id: author_id,
            author_name,
            target_member_id: target_id,
            target_name,
            stance: req.stance,
            severity: req.severity,
            evidence_ref: req.evidence_ref.trim().to_string(),
            claim: req.claim.trim().to_string(),
            repro_or_fix: req.repro_or_fix.clone(),
            round,
            status,
            parent_critique_id: req.parent_critique_id.clone(),
            created_at: now.clone(),
            resolved_at: resolved_at.clone(),
        })
    })?;

    Ok((critique, board_out.data, board_out.events))
}

pub fn list_critiques(db: &SwarmDb, swarm_id: &str) -> Result<Vec<Critique>, CoreError> {
    db.read(|conn| {
        let mut stmt = conn.prepare(
            "SELECT c.*, a.name AS author_name, t.name AS target_name
             FROM critiques c
             LEFT JOIN members a ON a.swarm_id = c.swarm_id AND a.member_id = c.author_member_id
             LEFT JOIN members t ON t.swarm_id = c.swarm_id AND t.member_id = c.target_member_id
             WHERE c.swarm_id = ?1
             ORDER BY c.created_at DESC, c.critique_id DESC",
        )?;
        let rows = stmt.query_map(params![swarm_id], |r| {
            let stance_s: String = r.get("stance")?;
            let sev_s: String = r.get("severity")?;
            let st_s: String = r.get("status")?;
            Ok(Critique {
                critique_id: r.get("critique_id")?,
                swarm_id: r.get("swarm_id")?,
                task_id: r.get("task_id")?,
                post_seq: r.get("post_seq")?,
                author_member_id: r.get("author_member_id")?,
                author_name: r.get("author_name")?,
                target_member_id: r.get("target_member_id")?,
                target_name: r.get("target_name")?,
                stance: CritiqueStance::parse(&stance_s).unwrap_or(CritiqueStance::Critique),
                severity: CritiqueSeverity::parse(&sev_s).unwrap_or(CritiqueSeverity::Major),
                evidence_ref: r.get("evidence_ref")?,
                claim: r.get("claim")?,
                repro_or_fix: r.get("repro_or_fix")?,
                round: r.get::<_, i64>("round")? as u32,
                status: CritiqueStatus::parse(&st_s).unwrap_or(CritiqueStatus::Open),
                parent_critique_id: r.get("parent_critique_id")?,
                created_at: r.get("created_at")?,
                resolved_at: r.get("resolved_at")?,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    })
}

// ============================================================================
// Compact Handoff Checkpoints (freshContext: true / Auto-Compact / Failover)
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SaveCheckpointRequest {
    pub swarm_id: String,
    pub member: Option<String>,
    pub task_id: Option<String>,
    pub reason: Option<String>,
    pub summary: String,
    #[serde(default)]
    pub touched_files: Vec<String>,
    #[serde(default)]
    pub verified_cmds: Vec<String>,
    #[serde(default)]
    pub next_steps: Vec<String>,
    pub git_branch: Option<String>,
    pub git_head_sha: Option<String>,
    pub est_context_tokens: Option<i64>,
}

pub fn save_checkpoint(db: &SwarmDb, req: &SaveCheckpointRequest) -> Result<Checkpoint, CoreError> {
    if req.summary.trim().is_empty() {
        return Err(CoreError::InvalidArgument("checkpoint summary must be non-empty".into()));
    }
    let id = generate_prefixed_id("chk");
    let reason = req.reason.clone().unwrap_or_else(|| "manual".to_string());
    let now = now_rfc3339();
    db.write(|tx| {
        let member = resolve_member_opt(tx, &req.swarm_id, req.member.as_deref());
        let member_id = member.as_ref().map(|m| m.member_id.clone());
        let member_name = member.as_ref().map(|m| m.name.clone()).or_else(|| req.member.clone());
        tx.execute(
            "INSERT INTO checkpoints (
                checkpoint_id, swarm_id, member_id, task_id, reason, summary,
                touched_files_json, verified_cmds_json, next_steps_json,
                git_branch, git_head_sha, est_context_tokens, created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![
                id,
                req.swarm_id,
                member_id,
                req.task_id,
                reason,
                req.summary.trim(),
                serde_json::to_string(&req.touched_files)?,
                serde_json::to_string(&req.verified_cmds)?,
                serde_json::to_string(&req.next_steps)?,
                req.git_branch,
                req.git_head_sha,
                req.est_context_tokens,
                now,
            ],
        )?;
        let prompt = format_rehydration_prompt(
            member_name.as_deref(),
            req.task_id.as_deref(),
            &req.summary,
            &req.touched_files,
            &req.verified_cmds,
            &req.next_steps,
            req.git_branch.as_deref(),
            req.git_head_sha.as_deref(),
        );
        Ok(Checkpoint {
            checkpoint_id: id.clone(),
            swarm_id: req.swarm_id.clone(),
            member_id,
            member_name,
            task_id: req.task_id.clone(),
            reason: reason.clone(),
            summary: req.summary.trim().to_string(),
            touched_files: req.touched_files.clone(),
            verified_cmds: req.verified_cmds.clone(),
            next_steps: req.next_steps.clone(),
            git_branch: req.git_branch.clone(),
            git_head_sha: req.git_head_sha.clone(),
            est_context_tokens: req.est_context_tokens,
            rehydration_prompt: prompt,
            created_at: now.clone(),
        })
    })
}

pub fn list_checkpoints(db: &SwarmDb, swarm_id: &str) -> Result<Vec<Checkpoint>, CoreError> {
    db.read(|conn| {
        let mut stmt = conn.prepare(
            "SELECT c.*, m.name AS member_name
             FROM checkpoints c
             LEFT JOIN members m ON m.swarm_id = c.swarm_id AND m.member_id = c.member_id
             WHERE c.swarm_id = ?1
             ORDER BY c.created_at DESC, c.checkpoint_id DESC
             LIMIT 20",
        )?;
        let rows = stmt.query_map(params![swarm_id], |r| {
            let member_name: Option<String> = r.get("member_name")?;
            let task_id: Option<String> = r.get("task_id")?;
            let summary: String = r.get("summary")?;
            let touched = json_vec_str(&r.get::<_, String>("touched_files_json")?);
            let verified = json_vec_str(&r.get::<_, String>("verified_cmds_json")?);
            let next = json_vec_str(&r.get::<_, String>("next_steps_json")?);
            let branch: Option<String> = r.get("git_branch")?;
            let sha: Option<String> = r.get("git_head_sha")?;
            let prompt = format_rehydration_prompt(
                member_name.as_deref(),
                task_id.as_deref(),
                &summary,
                &touched,
                &verified,
                &next,
                branch.as_deref(),
                sha.as_deref(),
            );
            Ok(Checkpoint {
                checkpoint_id: r.get("checkpoint_id")?,
                swarm_id: r.get("swarm_id")?,
                member_id: r.get("member_id")?,
                member_name,
                task_id,
                reason: r.get("reason")?,
                summary,
                touched_files: touched,
                verified_cmds: verified,
                next_steps: next,
                git_branch: branch,
                git_head_sha: sha,
                est_context_tokens: r.get("est_context_tokens")?,
                rehydration_prompt: prompt,
                created_at: r.get("created_at")?,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    })
}

// ============================================================================
// Persistent Memory (FTS5 + safe LIKE fallback) & Swarm Blackboard KV
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryPutRequest {
    pub repo_scope: Option<String>,
    pub tier: MemoryTier,
    pub title: String,
    pub content: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub touched_paths: Vec<String>,
    pub verified_commit: Option<String>,
    pub confidence: Option<f64>,
    pub source_swarm_id: Option<String>,
}

pub fn memory_put(db: &SwarmDb, req: &MemoryPutRequest) -> Result<MemoryEntry, CoreError> {
    if req.title.trim().is_empty() || req.content.trim().is_empty() {
        return Err(CoreError::InvalidArgument("memory title and content must be non-empty".into()));
    }
    let id = generate_prefixed_id("memy");
    let scope = req
        .repo_scope
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("_global_")
        .to_string();
    let now = now_rfc3339();
    let conf = req.confidence.unwrap_or(0.85).clamp(0.0, 1.0);
    let tags_joined = req.tags.join(" ");

    db.write(|tx| {
        tx.execute(
            "INSERT INTO memories (
                memory_id, repo_scope, tier, title, content, tags_json, touched_paths_json,
                verified_commit, confidence, hit_count, stale, source_swarm_id, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 0, 0, ?10, ?11, ?11)",
            params![
                id,
                scope,
                req.tier.as_str(),
                req.title.trim(),
                req.content.trim(),
                serde_json::to_string(&req.tags)?,
                serde_json::to_string(&req.touched_paths)?,
                req.verified_commit,
                conf,
                req.source_swarm_id,
                now,
            ],
        )?;
        let _ = tx.execute(
            "INSERT INTO memories_fts (memory_id, repo_scope, title, content, tags) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![id, scope, req.title.trim(), req.content.trim(), tags_joined],
        );
        Ok(MemoryEntry {
            memory_id: id.clone(),
            repo_scope: scope.clone(),
            tier: req.tier,
            title: req.title.trim().to_string(),
            content: req.content.trim().to_string(),
            tags: req.tags.clone(),
            touched_paths: req.touched_paths.clone(),
            verified_commit: req.verified_commit.clone(),
            confidence: conf,
            hit_count: 0,
            stale: false,
            source_swarm_id: req.source_swarm_id.clone(),
            created_at: now.clone(),
            updated_at: now.clone(),
        })
    })
}

fn fts_query_escape(raw: &str) -> Option<String> {
    let tokens: Vec<String> = raw
        .split_whitespace()
        .map(|w| {
            w.chars()
                .filter(|c| c.is_alphanumeric() || *c == '_' || *c == '-')
                .collect::<String>()
        })
        .filter(|t| !t.is_empty())
        .map(|t| format!("\"{t}\"*"))
        .collect();
    if tokens.is_empty() {
        None
    } else {
        Some(tokens.join(" OR "))
    }
}

pub fn memory_search(
    db: &SwarmDb,
    query: &str,
    repo_scope: Option<&str>,
    tier: Option<MemoryTier>,
    limit: usize,
) -> Result<Vec<MemoryEntry>, CoreError> {
    let lim = limit.clamp(1, 50) as i64;
    let q = query.trim();
    let entries = db.read(|conn| {
        if q.is_empty() {
            let mut stmt = conn.prepare(
                "SELECT * FROM memories
                 WHERE (?1 IS NULL OR repo_scope = ?1 OR repo_scope = '_global_')
                   AND (?2 IS NULL OR tier = ?2)
                 ORDER BY stale ASC, updated_at DESC
                 LIMIT ?3",
            )?;
            let rows = stmt.query_map(
                params![repo_scope, tier.map(|t| t.as_str()), lim],
                map_memory,
            )?;
            let mut out = Vec::new();
            for r in rows {
                out.push(r?);
            }
            return Ok(out);
        }

        // Try FTS5 MATCH first; fall back to LIKE if FTS query syntax misses symbols
        let fts_res: Result<Vec<MemoryEntry>, CoreError> = (|| {
            let Some(match_expr) = fts_query_escape(q) else {
                return Ok(Vec::new());
            };
            let mut stmt = conn.prepare(
                "SELECT m.* FROM memories_fts f
                 JOIN memories m ON m.memory_id = f.memory_id
                 WHERE memories_fts MATCH ?1
                   AND (?2 IS NULL OR m.repo_scope = ?2 OR m.repo_scope = '_global_')
                   AND (?3 IS NULL OR m.tier = ?3)
                 ORDER BY m.stale ASC, bm25(memories_fts)
                 LIMIT ?4",
            )?;
            let rows = stmt.query_map(
                params![match_expr, repo_scope, tier.map(|t| t.as_str()), lim],
                map_memory,
            )?;
            let mut out = Vec::new();
            for r in rows {
                out.push(r?);
            }
            Ok(out)
        })();

        if let Ok(list) = fts_res
            && !list.is_empty()
        {
            return Ok(list);
        }

        let like_pat = format!("%{}%", escape_like(q));
        let mut stmt = conn.prepare(
            "SELECT * FROM memories
             WHERE (title LIKE ?1 ESCAPE '\\' OR content LIKE ?1 ESCAPE '\\' OR tags_json LIKE ?1 ESCAPE '\\')
               AND (?2 IS NULL OR repo_scope = ?2 OR repo_scope = '_global_')
               AND (?3 IS NULL OR tier = ?3)
             ORDER BY stale ASC, updated_at DESC
             LIMIT ?4",
        )?;
        let rows = stmt.query_map(
            params![like_pat, repo_scope, tier.map(|t| t.as_str()), lim],
            map_memory,
        )?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    })?;

    if !entries.is_empty() {
        let ids: Vec<String> = entries.iter().map(|e| e.memory_id.clone()).collect();
        let _ = db.write(|tx| {
            for id in &ids {
                tx.execute(
                    "UPDATE memories SET hit_count = hit_count + 1 WHERE memory_id = ?1",
                    params![id],
                )?;
            }
            Ok(())
        });
    }
    Ok(entries)
}

pub fn kv_set(
    db: &SwarmDb,
    swarm_id: &str,
    key: &str,
    value: Value,
    member: Option<&str>,
) -> Result<SwarmKvEntry, CoreError> {
    if key.trim().is_empty() {
        return Err(CoreError::InvalidArgument("kv key must be non-empty".into()));
    }
    let now = now_rfc3339();
    db.write(|tx| {
        let mid = resolve_member_opt(tx, swarm_id, member).map(|m| m.member_id);
        tx.execute(
            "INSERT INTO swarm_kv (swarm_id, key, value_json, updated_by_member_id, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(swarm_id, key) DO UPDATE SET
               value_json = excluded.value_json,
               updated_by_member_id = excluded.updated_by_member_id,
               updated_at = excluded.updated_at",
            params![swarm_id, key.trim(), serde_json::to_string(&value)?, mid, now],
        )?;
        Ok(SwarmKvEntry {
            swarm_id: swarm_id.to_string(),
            key: key.trim().to_string(),
            value: value.clone(),
            updated_by_member_id: mid,
            updated_at: now.clone(),
        })
    })
}

pub fn kv_list(db: &SwarmDb, swarm_id: &str) -> Result<Vec<SwarmKvEntry>, CoreError> {
    db.read(|conn| {
        let mut stmt = conn.prepare(
            "SELECT * FROM swarm_kv WHERE swarm_id = ?1 ORDER BY key ASC",
        )?;
        let rows = stmt.query_map(params![swarm_id], |r| {
            let val_s: String = r.get("value_json")?;
            Ok(SwarmKvEntry {
                swarm_id: r.get("swarm_id")?,
                key: r.get("key")?,
                value: json_val(&val_s),
                updated_by_member_id: r.get("updated_by_member_id")?,
                updated_at: r.get("updated_at")?,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    })
}

// ============================================================================
// Specialist Profiles & Skills Catalog
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpsertSkillRequest {
    pub skill_id: String,
    pub domain: String,
    pub title: String,
    pub source_type: SkillSourceType,
    pub source_uri: Option<String>,
    pub content_md: String,
    #[serde(default)]
    pub tags: Vec<String>,
    pub recommended_role: Option<String>,
    pub recommended_model_tier: Option<String>,
    pub installed_path: Option<String>,
}

pub fn skill_upsert(db: &SwarmDb, req: &UpsertSkillRequest) -> Result<SkillCatalogEntry, CoreError> {
    if req.skill_id.trim().is_empty() || req.title.trim().is_empty() {
        return Err(CoreError::InvalidArgument("skill_id and title must be non-empty".into()));
    }
    let now = now_rfc3339();
    db.write(|tx| {
        tx.execute(
            "INSERT INTO skills_catalog (
                skill_id, domain, title, source_type, source_uri, content_md,
                tags_json, recommended_role, recommended_model_tier, installed_path,
                created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?11)
             ON CONFLICT(skill_id) DO UPDATE SET
               domain = excluded.domain,
               title = excluded.title,
               source_type = excluded.source_type,
               source_uri = excluded.source_uri,
               content_md = excluded.content_md,
               tags_json = excluded.tags_json,
               recommended_role = excluded.recommended_role,
               recommended_model_tier = excluded.recommended_model_tier,
               installed_path = excluded.installed_path,
               updated_at = excluded.updated_at",
            params![
                req.skill_id.trim(),
                req.domain.trim(),
                req.title.trim(),
                req.source_type.as_str(),
                req.source_uri,
                req.content_md,
                serde_json::to_string(&req.tags)?,
                req.recommended_role,
                req.recommended_model_tier,
                req.installed_path,
                now,
            ],
        )?;
        tx.query_row(
            "SELECT * FROM skills_catalog WHERE skill_id = ?1",
            params![req.skill_id.trim()],
            map_skill,
        )
        .map_err(CoreError::from)
    })
}

pub fn seed_builtin_profiles(db: &SwarmDb) -> Result<usize, CoreError> {
    let mut count = 0usize;
    for p in BUILTIN_PROFILES {
        skill_upsert(
            db,
            &UpsertSkillRequest {
                skill_id: p.skill_id.to_string(),
                domain: p.domain.to_string(),
                title: p.title.to_string(),
                source_type: SkillSourceType::BuiltinProfile,
                source_uri: Some("builtin://profiles".to_string()),
                content_md: p.content_md.to_string(),
                tags: p.tags.iter().map(|s| (*s).to_string()).collect(),
                recommended_role: Some(p.recommended_role.to_string()),
                recommended_model_tier: Some(p.recommended_model_tier.to_string()),
                installed_path: None,
            },
        )?;
        count += 1;
    }
    Ok(count)
}

fn escape_like(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if matches!(ch, '\\' | '%' | '_') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

pub fn skill_search(
    db: &SwarmDb,
    query: Option<&str>,
    domain: Option<&str>,
) -> Result<Vec<SkillCatalogEntry>, CoreError> {
    let like_q = query
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| format!("%{}%", escape_like(s)));
    let dom = domain.map(str::trim).filter(|s| !s.is_empty());
    db.read(|conn| {
        let mut stmt = conn.prepare(
            "SELECT * FROM skills_catalog
             WHERE (?1 IS NULL OR domain = ?1)
               AND (?2 IS NULL OR skill_id LIKE ?2 ESCAPE '\\' OR title LIKE ?2 ESCAPE '\\' OR content_md LIKE ?2 ESCAPE '\\' OR tags_json LIKE ?2 ESCAPE '\\')
             ORDER BY source_type ASC, domain ASC, skill_id ASC
             LIMIT 1000",
        )?;
        let rows = stmt.query_map(params![dom, like_q], map_skill)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    })
}

pub const DEFAULT_SKILL_PAGE_SIZE: usize = 100;

/// List summaries in stable pages. An exact skill ID query also returns that
/// skill's full instructions, so discovery does not send every matching prompt.
pub fn skill_search_page(
    db: &SwarmDb,
    query: Option<&str>,
    domain: Option<&str>,
    limit: Option<usize>,
    offset: Option<usize>,
) -> Result<(Vec<SkillCatalogEntry>, Option<usize>), CoreError> {
    let query = query.map(str::trim).filter(|s| !s.is_empty());
    let pattern = query.map(|s| format!("%{}%", escape_like(s)));
    let domain = domain.map(str::trim).filter(|s| !s.is_empty());
    let limit = limit.unwrap_or(DEFAULT_SKILL_PAGE_SIZE).clamp(1, 1000);
    let offset = offset.unwrap_or(0);
    let sql_offset = i64::try_from(offset)
        .map_err(|_| CoreError::InvalidArgument("skill search offset is too large".into()))?;
    db.read(|conn| {
        let mut stmt = conn.prepare(
            "SELECT skill_id, domain, title, source_type, source_uri,
                    CASE WHEN lower(skill_id) = lower(?3) THEN content_md ELSE '' END AS content_md,
                    tags_json, recommended_role, recommended_model_tier, installed_path,
                    created_at, updated_at
             FROM skills_catalog
             WHERE (?1 IS NULL OR domain = ?1)
               AND (?2 IS NULL OR skill_id LIKE ?2 ESCAPE '\\' OR title LIKE ?2 ESCAPE '\\' OR content_md LIKE ?2 ESCAPE '\\' OR tags_json LIKE ?2 ESCAPE '\\')
             ORDER BY CASE WHEN lower(skill_id) = lower(?3) THEN 0 ELSE 1 END, source_type, domain, skill_id
             LIMIT ?4 OFFSET ?5",
        )?;
        let mut skills = stmt
            .query_map(params![domain, pattern, query, (limit + 1) as i64, sql_offset], map_skill)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let next_offset = if skills.len() > limit {
            offset.checked_add(limit)
        } else {
            None
        };
        skills.truncate(limit);
        Ok((skills, next_offset))
    })
}

// ============================================================================
// Provider Quotas, Auto-Failover & Auto-Resume Scheduling
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QuotaReportRequest {
    pub provider: String,
    pub model: String,
    pub status: QuotaStatus,
    pub reason: Option<String>,
    pub reset_at: Option<String>,
    pub scheduled_resume_task_id: Option<String>,
}

pub fn quota_report(db: &SwarmDb, req: &QuotaReportRequest) -> Result<ProviderQuota, CoreError> {
    let now = now_rfc3339();
    db.write(|tx| {
        tx.execute(
            "INSERT INTO provider_quotas (provider, model, status, reason, reset_at, scheduled_resume_task_id, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(provider, model) DO UPDATE SET
               status = excluded.status,
               reason = excluded.reason,
               reset_at = excluded.reset_at,
               scheduled_resume_task_id = COALESCE(excluded.scheduled_resume_task_id, provider_quotas.scheduled_resume_task_id),
               updated_at = excluded.updated_at",
            params![
                req.provider.trim(),
                req.model.trim(),
                req.status.as_str(),
                req.reason,
                req.reset_at,
                req.scheduled_resume_task_id,
                now,
            ],
        )?;
        tx.query_row(
            "SELECT * FROM provider_quotas WHERE provider = ?1 AND model = ?2",
            params![req.provider.trim(), req.model.trim()],
            map_quota,
        )
        .map_err(CoreError::from)
    })
}

pub fn quota_list(db: &SwarmDb) -> Result<Vec<ProviderQuota>, CoreError> {
    // Auto-recover quotas whose reset_at timestamp has passed
    let now_dt = chrono::Utc::now();
    let now = now_rfc3339();
    let _ = db.write(|tx| {
        let mut stmt = tx.prepare(
            "SELECT provider, model, reset_at FROM provider_quotas WHERE status = 'exhausted' AND reset_at IS NOT NULL",
        )?;
        let expired: Vec<(String, String)> = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?
            .filter_map(|res| res.ok())
            .filter(|(_, _, reset)| {
                chrono::DateTime::parse_from_rfc3339(reset)
                    .map(|dt| dt.with_timezone(&chrono::Utc) <= now_dt)
                    .unwrap_or(false)
            })
            .map(|(p, m, _)| (p, m))
            .collect();
        drop(stmt);
        for (p, m) in expired {
            tx.execute(
                "UPDATE provider_quotas SET status = 'available', reason = NULL, reset_at = NULL, updated_at = ?3
                 WHERE provider = ?1 AND model = ?2",
                params![p, m, now],
            )?;
        }
        Ok(())
    });

    db.read(|conn| {
        let mut stmt = conn.prepare(
            "SELECT * FROM provider_quotas ORDER BY status DESC, updated_at DESC",
        )?;
        let rows = stmt.query_map([], map_quota)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    })
}

pub fn quota_next_route(
    db: &SwarmDb,
    swarm_id: &str,
    role_or_profile: &str,
    fallback_candidates: &[QuotaRouteTarget],
) -> Result<QuotaRouteDecision, CoreError> {
    let quotas = quota_list(db)?;
    let policy_json: String = db.read(|conn| {
        conn.query_row(
            "SELECT quota_policy_json FROM swarms WHERE swarm_id = ?1",
            params![swarm_id],
            |r| r.get(0),
        )
        .optional()?
        .ok_or_else(|| CoreError::SwarmNotFound(swarm_id.to_string()))
    })?;
    let policy: Value = json_val(&policy_json);

    let mut chain: Vec<QuotaRouteTarget> = Vec::new();
    if let Some(arr) = policy.get(role_or_profile).or_else(|| policy.get("default")).and_then(|v| v.as_array()) {
        for item in arr {
            if let Ok(t) = serde_json::from_value::<QuotaRouteTarget>(item.clone()) {
                chain.push(t);
            }
        }
    }
    if chain.is_empty() {
        chain.extend(fallback_candidates.iter().cloned());
    }

    let mut earliest_reset: Option<String> = None;
    for target in &chain {
        let match_q = quotas
            .iter()
            .find(|q| q.provider == target.provider && q.model == target.model);
        match match_q {
            Some(q) if q.status == QuotaStatus::Exhausted => {
                if let Some(ref rs) = q.reset_at
                    && earliest_reset.as_ref().is_none_or(|cur| rs < cur)
                {
                    earliest_reset = Some(rs.clone());
                }
            }
            _ => {
                return Ok(QuotaRouteDecision::Failover {
                    provider: target.provider.clone(),
                    model: target.model.clone(),
                    options: target.options.clone(),
                    reason: format!("Selected first available model in policy '{role_or_profile}'"),
                });
            }
        }
    }

    let run_at = earliest_reset
        .clone()
        .unwrap_or_else(|| (chrono::Utc::now() + chrono::Duration::minutes(30)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true));
    Ok(QuotaRouteDecision::PauseAndSchedule {
        earliest_reset_at: earliest_reset,
        reason: format!("All candidate models for '{role_or_profile}' are currently exhausted"),
        schedule_task_payload: json!({
            "title": format!("Resume swarm {swarm_id} after quota reset"),
            "bindToCurrentThread": true,
            "sendMode": "auto",
            "schedule": {
                "type": "once",
                "runAt": run_at,
            },
            "prompt": format!(
                "Quota reset window reached for swarm {swarm_id}. Call swarm_quota_route and resume paused_quota members from their latest checkpoints."
            )
        }),
    })
}

// ============================================================================
// Software Factory Stage-Gate Pipeline
// ============================================================================

const SOFTWARE_FACTORY_GATES: &[(&str, &str, bool)] = &[
    ("intake", "Intake & Goal Scope", false),
    ("spec", "Architecture & Spec", false),
    ("design_review", "Adversarial Design Review", false),
    ("implement", "Parallel Worktree Implementation", false),
    ("verify", "Cross-Provider QA & Security Verification", false),
    ("pdd_prove", "PDD Proof-Driven Invariant & Mutant Gate", false),
    ("merge", "Merge Train & Full Suite", false),
    ("release", "PR / Release Packaging", false),
];

const TRADING_QUANT_GATES: &[(&str, &str, bool)] = &[
    ("market_data", "Market Data & Filing Ingestion", false),
    ("thesis_analysis", "Quant Thesis & Valuation", false),
    ("risk_audit", "Risk Officer Drawdown & Sizing Audit", false),
    ("backtest_sim", "Backtest & Paper-Trade Simulation", false),
    ("human_approval_gate", "Human Approval Before Live Order", true),
    ("execute_order", "Broker Order Execution", false),
    ("post_trade_journal", "Post-Trade Journal & Lesson Memory", false),
];

const CONTENT_AUTOMATION_GATES: &[(&str, &str, bool)] = &[
    ("topic_research", "Audience & Trend Research", false),
    ("outline_brief", "Editorial Outline & Angle", false),
    ("draft_copy", "Multi-Channel Draft Copy", false),
    ("fact_check_critic", "Fact Check & Policy Review", false),
    ("media_visual", "Visuals & Screenshot Assets", false),
    ("human_approval_gate", "Human Approval Before Publishing", true),
    ("schedule_publish", "Scheduled Publishing & Metrics", false),
];

const MATH_RESEARCH_GATES: &[(&str, &str, bool)] = &[
    ("problem_formalize", "Problem Formalization", false),
    ("parallel_solvers", "Parallel Diverse Solvers", false),
    ("counterexample_hunt", "Counterexample Search (SymPy/Scripts)", false),
    ("formal_proof", "Formal Proof (Lean 4 / Verus / PDD)", false),
    ("independent_verify", "Independent Referee Verification", false),
    ("final_writeup", "Final Verified Solution & Writeup", false),
];

pub fn init_factory_pipeline(
    db: &SwarmDb,
    swarm_id: &str,
    template: Option<&str>,
    custom_stages: Option<&[CustomStageSpec]>,
) -> Result<Vec<StageGate>, CoreError> {
    let now = now_rfc3339();
    let tpl = template
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("software_factory");
    let specs: Vec<(String, String, bool)> =
        if let Some(custom) = custom_stages {
            if custom.is_empty() {
                return Err(CoreError::InvalidArgument(
                    "custom_stages must not be empty when provided".into(),
                ));
            }
            custom
                .iter()
                .map(|c| {
                    (
                        c.stage.trim().to_string(),
                        c.name.trim().to_string(),
                        c.requires_human_approval,
                    )
                })
                .collect()
        } else {
            let preset = match tpl {
                "software_factory" => SOFTWARE_FACTORY_GATES,
                "trading_quant" => TRADING_QUANT_GATES,
                "content_automation" => CONTENT_AUTOMATION_GATES,
                "math_research" => MATH_RESEARCH_GATES,
                other => {
                    return Err(CoreError::InvalidArgument(format!(
                        "unknown factory pipeline template '{other}'; expected software_factory, trading_quant, content_automation, or math_research"
                    )));
                }
            };
            preset
                .iter()
                .map(|(st, name, req_human)| ((*st).to_string(), (*name).to_string(), *req_human))
                .collect()
        };

    let mut seen = std::collections::HashSet::new();
    for (stage, name, _) in &specs {
        if stage.is_empty() || name.is_empty() || !seen.insert(stage.as_str()) {
            return Err(CoreError::InvalidArgument(
                "Factory stages need unique nonempty keys and nonempty names".into(),
            ));
        }
    }

    db.write(|tx| {
        let swarm_exists: Option<i64> = tx
            .query_row(
                "SELECT 1 FROM swarms WHERE swarm_id = ?1",
                params![swarm_id],
                |r| r.get(0),
            )
            .optional()?;
        if swarm_exists.is_none() {
            return Err(CoreError::SwarmNotFound(swarm_id.to_string()));
        }
        let existing = {
            let mut stmt = tx.prepare("SELECT * FROM stage_gates WHERE swarm_id = ?1 ORDER BY rowid ASC")?;
            stmt.query_map(params![swarm_id], map_stage_gate)?
                .collect::<Result<Vec<_>, _>>()?
        };
        if !existing.is_empty() {
            return Ok(existing);
        }
        tx.execute(
            "UPDATE swarms SET pipeline_template = ?2, updated_at = ?3 WHERE swarm_id = ?1",
            params![swarm_id, tpl, now],
        )?;
        let mut out = Vec::with_capacity(specs.len());
        for (stage, name, req_human) in &specs {
            let gid = generate_prefixed_id("gat");
            tx.execute(
                "INSERT INTO stage_gates (gate_id, swarm_id, stage, name, status, requires_human_approval, approved_by_human, updated_at)
                 VALUES (?1, ?2, ?3, ?4, 'pending', ?5, 0, ?6)",
                params![gid, swarm_id, stage, name, i64::from(*req_human), now],
            )?;
            out.push(StageGate {
                gate_id: gid,
                swarm_id: swarm_id.to_string(),
                stage: stage.clone(),
                name: name.clone(),
                status: StageGateStatus::Pending,
                requires_human_approval: *req_human,
                approved_by_human: false,
                required_cmd: None,
                evidence_artifact_id: None,
                checked_by_member_id: None,
                notes: None,
                updated_at: now.clone(),
            });
        }
        Ok(out)
    })
}

#[allow(clippy::too_many_arguments)]
pub fn update_stage_gate(
    db: &SwarmDb,
    swarm_id: &str,
    stage_or_id: &str,
    status: StageGateStatus,
    evidence_artifact_id: Option<&str>,
    member: Option<&str>,
    notes: Option<&str>,
    human_approved: bool,
) -> Result<StageGate, CoreError> {
    let now = now_rfc3339();
    db.write(|tx| {
        let existing: StageGate = tx
            .query_row(
                "SELECT * FROM stage_gates WHERE swarm_id = ?1 AND (gate_id = ?2 OR stage = ?2)",
                params![swarm_id, stage_or_id],
                map_stage_gate,
            )
            .optional()?
            .ok_or_else(|| CoreError::InvalidArgument(format!("stage gate '{stage_or_id}' not found")))?;

        if existing.requires_human_approval && !human_approved {
            if matches!(status, StageGateStatus::Passed | StageGateStatus::Waived)
                && !existing.approved_by_human
            {
                return Err(CoreError::Conflict(
                    "stage gate requires explicit human approval and cannot be self-approved by an agent".into(),
                ));
            }
            if existing.approved_by_human
                && (status != existing.status
                    || evidence_artifact_id.is_some()
                    || notes.is_some()
                    || member.is_some())
            {
                return Err(CoreError::Conflict(
                    "human-approved stage gate cannot be modified by an agent; human re-approval required".into(),
                ));
            }
        }

        if let Some(art_id) = evidence_artifact_id {
            let art_ok: Option<i64> = tx
                .query_row(
                    "SELECT 1 FROM artifacts WHERE artifact_id = ?1 AND swarm_id = ?2",
                    params![art_id, swarm_id],
                    |r| r.get(0),
                )
                .optional()?;
            if art_ok.is_none() {
                return Err(CoreError::InvalidArgument(format!(
                    "evidence artifact '{art_id}' not found in swarm '{swarm_id}'"
                )));
            }
        }

        let mid = resolve_member_opt(tx, swarm_id, member).map(|m| m.member_id);
        if existing.stage == crate::delivery::READINESS_STAGE
            && status == StageGateStatus::Passed
            && ((mid.is_none() && !human_approved) || notes.is_none_or(|notes| notes.trim().is_empty()))
        {
            return Err(CoreError::InvalidArgument(
                "Implementation readiness needs a recorded reviewer and evidence notes".into(),
            ));
        }

        // Enforce live Conformal / SPRT reliability snapshots targeting this Tier 2 gate.
        // Ignore partial blind-vote snapshots so allow_partial=true cannot shadow a full eval,
        // and match target_id case-insensitively against both stage and gate_id.
        // Humans may still explicitly choose 'waived' to override after reviewing the abstention.
        if existing.requires_human_approval && status == StageGateStatus::Passed {
            let latest_full_eval: Option<(i64, Option<String>, String)> = tx
                .query_row(
                    "SELECT conformal_abstain, sprt_decision, eval_id
                     FROM reliability_evals
                     WHERE swarm_id = ?1
                       AND (LOWER(target_id) = LOWER(?2) OR LOWER(target_id) = LOWER(?3))
                       AND COALESCE(json_extract(metadata_json, '$.partial'), 0) = 0
                     ORDER BY created_at DESC, eval_id DESC
                     LIMIT 1",
                    params![swarm_id, existing.stage, existing.gate_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?;
            if let Some((abstain, sprt_dec, eval_id)) = latest_full_eval {
                if abstain != 0 {
                    return Err(CoreError::Conflict(format!(
                        "Tier 2 gate '{}' blocked by Conformal abstention in eval '{eval_id}'; record additional calibration evidence or waive explicitly",
                        existing.stage
                    )));
                }
                if sprt_dec.as_deref() == Some("reject") {
                    return Err(CoreError::Conflict(format!(
                        "Tier 2 gate '{}' blocked by SPRT rejection in eval '{eval_id}'; resolve defects or waive explicitly",
                        existing.stage
                    )));
                }
                if sprt_dec.as_deref() == Some("continue") {
                    return Err(CoreError::Conflict(format!(
                        "Tier 2 gate '{}' blocked by inconclusive SPRT decision ('continue') in eval '{eval_id}'; collect more evidence or waive explicitly",
                        existing.stage
                    )));
                }
            } else {
                let partial_eval_id: Option<String> = tx
                    .query_row(
                        "SELECT eval_id
                         FROM reliability_evals
                         WHERE swarm_id = ?1
                           AND (LOWER(target_id) = LOWER(?2) OR LOWER(target_id) = LOWER(?3))
                           AND COALESCE(json_extract(metadata_json, '$.partial'), 0) != 0
                         ORDER BY created_at DESC, eval_id DESC
                         LIMIT 1",
                        params![swarm_id, existing.stage, existing.gate_id],
                        |r| r.get(0),
                    )
                    .optional()?;
                if let Some(eval_id) = partial_eval_id {
                    return Err(CoreError::Conflict(format!(
                        "Tier 2 gate '{}' has only partial blind-vote eval '{eval_id}'; complete all reveals and re-evaluate or waive explicitly",
                        existing.stage
                    )));
                }
            }
        }

        // An approval only lasts while the gate stays passed or waived.
        let next_human_approved = matches!(status, StageGateStatus::Passed | StageGateStatus::Waived)
            && (existing.approved_by_human || human_approved);
        tx.execute(
            "UPDATE stage_gates
             SET status = ?3,
                 approved_by_human = ?4,
                 evidence_artifact_id = COALESCE(?5, evidence_artifact_id),
                 checked_by_member_id = COALESCE(?6, checked_by_member_id),
                 notes = COALESCE(?7, notes),
                 updated_at = ?8
             WHERE swarm_id = ?1 AND gate_id = ?2",
            params![
                swarm_id,
                existing.gate_id,
                status.as_str(),
                i64::from(next_human_approved),
                evidence_artifact_id,
                mid,
                notes,
                now
            ],
        )?;
        tx.query_row(
            "SELECT * FROM stage_gates WHERE swarm_id = ?1 AND gate_id = ?2",
            params![swarm_id, existing.gate_id],
            map_stage_gate,
        )
        .map_err(CoreError::from)
    })
}

pub fn list_stage_gates(db: &SwarmDb, swarm_id: &str) -> Result<Vec<StageGate>, CoreError> {
    db.read(|conn| {
        let mut stmt = conn.prepare(
            "SELECT * FROM stage_gates WHERE swarm_id = ?1 ORDER BY rowid ASC",
        )?;
        let rows = stmt.query_map(params![swarm_id], map_stage_gate)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    })
}

// ============================================================================
// Aggregated v2 Bundle for Dashboard UI
// ============================================================================

pub fn get_swarm_v2_bundle(db: &SwarmDb, swarm_id: &str) -> Result<SwarmV2Bundle, CoreError> {
    let telemetry = get_swarm_telemetry(db, swarm_id)?;
    let artifacts = list_artifacts(db, swarm_id, None)?;
    let critiques = list_critiques(db, swarm_id)?;
    let checkpoints = list_checkpoints(db, swarm_id)?;
    let stage_gates = list_stage_gates(db, swarm_id)?;
    let quotas = quota_list(db)?;
    let kv = kv_list(db, swarm_id)?;
    Ok(SwarmV2Bundle {
        swarm_id: swarm_id.to_string(),
        telemetry,
        artifacts,
        critiques,
        checkpoints,
        stage_gates,
        quotas,
        kv,
    })
}

pub fn get_meta(db: &SwarmDb, key: &str) -> Result<Option<String>, CoreError> {
    db.read(|conn| {
        conn.query_row(
            "SELECT value FROM kv_meta WHERE key = ?1",
            params![key],
            |r| r.get::<_, String>(0),
        )
        .optional()
        .map_err(CoreError::from)
    })
}

pub fn set_meta(db: &SwarmDb, key: &str, value: &str) -> Result<(), CoreError> {
    let now = now_rfc3339();
    db.write(|tx| {
        tx.execute(
            "INSERT INTO kv_meta (key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            params![key, value, now],
        )?;
        Ok(())
    })
}

pub fn delete_meta(db: &SwarmDb, key: &str) -> Result<(), CoreError> {
    db.write(|tx| {
        tx.execute("DELETE FROM kv_meta WHERE key = ?1", params![key])?;
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::repo::{self, AddMemberRequest, InitSwarmRequest};
    use crate::domain::{MemberRole, WorkspaceMode};

    #[test]
    fn factory_init_rejects_duplicate_keys_and_is_atomic_under_concurrency() {
        let db = SwarmDb::open_in_memory().unwrap();
        let sid = repo::init_swarm(
            &db,
            &InitSwarmRequest {
                title: "Concurrent factory".into(),
                ..Default::default()
            },
        )
        .unwrap()
        .data
        .swarm_id;
        let stages = vec![
            CustomStageSpec {
                stage: "spec".into(),
                name: "Spec".into(),
                requires_human_approval: false,
            },
            CustomStageSpec {
                stage: " spec ".into(),
                name: "Other spec".into(),
                requires_human_approval: true,
            },
        ];
        assert!(init_factory_pipeline(&db, &sid, None, Some(&stages)).is_err());
        assert!(list_stage_gates(&db, &sid).unwrap().is_empty());
        let blank = vec![CustomStageSpec {
            stage: " ".into(),
            name: "Blank".into(),
            requires_human_approval: false,
        }];
        assert!(init_factory_pipeline(&db, &sid, None, Some(&blank)).is_err());
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(4));
        let handles: Vec<_> = (0..4)
            .map(|_| {
                let db = db.clone();
                let sid = sid.clone();
                let barrier = barrier.clone();
                std::thread::spawn(move || {
                    barrier.wait();
                    init_factory_pipeline(&db, &sid, None, None).unwrap()
                })
            })
            .collect();
        let results: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        assert_eq!(
            list_stage_gates(&db, &sid).unwrap().len(),
            SOFTWARE_FACTORY_GATES.len()
        );
        for result in &results {
            assert_eq!(
                result.iter().map(|g| &g.gate_id).collect::<Vec<_>>(),
                results[0].iter().map(|g| &g.gate_id).collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn v2_artifacts_telemetry_critique_checkpoint_memory_skills_quota_and_gates() {
        let db = SwarmDb::open_in_memory().unwrap();
        let sw = repo::init_swarm(
            &db,
            &InitSwarmRequest {
                title: "Factory v2 Test".into(),
                ..Default::default()
            },
        )
        .unwrap()
        .data;
        let sid = sw.swarm_id;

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
                provider: Some("anthropic".into()),
                model: Some("claude-sonnet-4".into()),
                model_options: None,
                t3_thread_id: Some("thr_c".into()),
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

        // 1. Built-in profiles (16 universal multi-domain profiles incl. PDD Prover, Quant, Risk, Content, Fact Checker, Math)
        assert_eq!(seed_builtin_profiles(&db).unwrap(), BUILTIN_PROFILES.len());
        assert!(skill_search(&db, Some("Red Team"), None).unwrap().len() == 1);
        let pdd_skills = skill_search(&db, Some("pdd-kit"), None).unwrap();
        assert!(pdd_skills.len() >= 2 && pdd_skills.iter().any(|s| s.skill_id == "profile-prover"));
        assert!(skill_search(&db, Some("drawdown"), Some("finance")).unwrap().len() == 1);

        // 2. Artifact timeline
        let art = add_artifact(
            &db,
            &AddArtifactRequest {
                swarm_id: sid.clone(),
                task_id: None,
                member: Some("coordinator".into()),
                kind: ArtifactKind::Screenshot,
                title: "Overview screenshot".into(),
                path_or_url: "C:/tmp/overview.png".into(),
                mime_type: Some("image/png".into()),
                caption: Some("Initial layout".into()),
                metadata: None,
                event_seq: None,
                slot: None,
                viewport: None,
                comparison_group: None,
                how_to_test: None,
                scope_summary: None,
                implementation_notes: None,
            },
        )
        .unwrap();
        assert_eq!(list_artifacts(&db, &sid, Some(ArtifactKind::Screenshot)).unwrap().len(), 1);
        assert!(get_artifact(&db, &art.artifact_id).unwrap().is_some());

        // 3. Telemetry & low-cache optimization hint + turn_ref dedupe
        record_usage(
            &db,
            &RecordUsageRequest {
                swarm_id: sid.clone(),
                member: Some("coordinator".into()),
                task_id: None,
                provider: Some("anthropic".into()),
                model: Some("claude-sonnet-4".into()),
                source: Some("manual".into()),
                turn_ref: Some("t1".into()),
                input_tokens: 10_000,
                cache_read_tokens: 2_000,
                cache_write_tokens: 0,
                output_tokens: 500,
                reasoning_tokens: 0,
                cost_usd: None,
            },
        )
        .unwrap();
        // Duplicate turn_ref must be ignored
        record_usage(
            &db,
            &RecordUsageRequest {
                swarm_id: sid.clone(),
                member: Some("coordinator".into()),
                task_id: None,
                provider: Some("anthropic".into()),
                model: Some("claude-sonnet-4".into()),
                source: Some("manual".into()),
                turn_ref: Some("t1".into()),
                input_tokens: 10_000,
                cache_read_tokens: 2_000,
                cache_write_tokens: 0,
                output_tokens: 500,
                reasoning_tokens: 0,
                cost_usd: None,
            },
        )
        .unwrap();
        let tel = get_swarm_telemetry(&db, &sid).unwrap();
        assert_eq!(tel.turns, 1);
        assert!(tel.cache_hit_pct < 40.0);
        assert!(tel.optimization_hints.iter().any(|h| h.code == "low_cache_hit"));

        // 4. Critique requires evidence_ref
        assert!(post_critique(
            &db,
            &PostCritiqueRequest {
                swarm_id: sid.clone(),
                task_id: None,
                author: Some("coordinator".into()),
                target: None,
                stance: CritiqueStance::Critique,
                severity: CritiqueSeverity::Major,
                evidence_ref: "   ".into(),
                claim: "Missing check".into(),
                repro_or_fix: None,
                round: Some(1),
                parent_critique_id: None,
                resolution_status: None,
            }
        )
        .is_err());

        let (crit, _, _) = post_critique(
            &db,
            &PostCritiqueRequest {
                swarm_id: sid.clone(),
                task_id: None,
                author: Some("coordinator".into()),
                target: Some("coordinator".into()),
                stance: CritiqueStance::Critique,
                severity: CritiqueSeverity::Blocker,
                evidence_ref: "src/auth.rs:42".into(),
                claim: "Missing CSRF check".into(),
                repro_or_fix: Some("Add Origin header validation".into()),
                round: Some(1),
                parent_critique_id: None,
                resolution_status: None,
            },
        )
        .unwrap();
        assert_eq!(crit.status, CritiqueStatus::Open);

        let (rebut, _, _) = post_critique(
            &db,
            &PostCritiqueRequest {
                swarm_id: sid.clone(),
                task_id: None,
                author: Some("coordinator".into()),
                target: Some("coordinator".into()),
                stance: CritiqueStance::Rebuttal,
                severity: CritiqueSeverity::Blocker,
                evidence_ref: "src/http/api.rs:88".into(),
                claim: "CSRF validation already wired".into(),
                repro_or_fix: None,
                round: Some(1),
                parent_critique_id: Some(crit.critique_id.clone()),
                resolution_status: None,
            },
        )
        .unwrap();
        assert_eq!(rebut.status, CritiqueStatus::Rebutted);

        let (ruling, _, _) = post_critique(
            &db,
            &PostCritiqueRequest {
                swarm_id: sid.clone(),
                task_id: None,
                author: Some("coordinator".into()),
                target: Some("coordinator".into()),
                stance: CritiqueStance::Ruling,
                severity: CritiqueSeverity::Blocker,
                evidence_ref: "tests/v2_http_integration.rs".into(),
                claim: "Verified and resolved".into(),
                repro_or_fix: None,
                round: Some(1),
                parent_critique_id: Some(crit.critique_id.clone()),
                resolution_status: None,
            },
        )
        .unwrap();
        assert_eq!(ruling.status, CritiqueStatus::Resolved);
        let all_crits = list_critiques(&db, &sid).unwrap();
        assert!(all_crits.iter().all(|c| c.status == CritiqueStatus::Resolved));

        // 5. Checkpoint & rehydration prompt
        let ck = save_checkpoint(
            &db,
            &SaveCheckpointRequest {
                swarm_id: sid.clone(),
                member: Some("coordinator".into()),
                task_id: None,
                reason: Some("context_high".into()),
                summary: "Implemented v2 schema and repo".into(),
                touched_files: vec!["migrations/0002_v2_factory.sql".into()],
                verified_cmds: vec!["cargo test".into()],
                next_steps: vec!["Add UI tab".into()],
                git_branch: Some("main".into()),
                git_head_sha: Some("abc1234".into()),
                est_context_tokens: Some(92_000),
            },
        )
        .unwrap();
        assert!(ck.rehydration_prompt.contains("Implemented v2 schema"));

        // 6. Persistent FTS5 memory & KV
        memory_put(
            &db,
            &MemoryPutRequest {
                repo_scope: Some("t3-swarm".into()),
                tier: MemoryTier::Lesson,
                title: "PowerShell 5.1 chaining".into(),
                content: "Never use && or || on Windows PowerShell 5.1; use semicolons.".into(),
                tags: vec!["windows".into(), "powershell".into()],
                touched_paths: vec![],
                verified_commit: Some("abc1234".into()),
                confidence: Some(0.95),
                source_swarm_id: Some(sid.clone()),
            },
        )
        .unwrap();
        let found = memory_search(&db, "PowerShell", Some("t3-swarm"), None, 10).unwrap();
        assert_eq!(found.len(), 1);
        kv_set(&db, &sid, "api_contract", json!({"v": 2}), Some("coordinator")).unwrap();
        assert_eq!(kv_list(&db, &sid).unwrap().len(), 1);

        // 7. Quota failover & pause-and-schedule
        let future_reset = (chrono::Utc::now() + chrono::Duration::minutes(20)).to_rfc3339();
        quota_report(
            &db,
            &QuotaReportRequest {
                provider: "openai".into(),
                model: "gpt-5".into(),
                status: QuotaStatus::Exhausted,
                reason: Some("429".into()),
                reset_at: Some(future_reset.clone()),
                scheduled_resume_task_id: None,
            },
        )
        .unwrap();
        let dec = quota_next_route(
            &db,
            &sid,
            "worker",
            &[
                QuotaRouteTarget { provider: "openai".into(), model: "gpt-5".into(), options: json!({}) },
                QuotaRouteTarget { provider: "anthropic".into(), model: "claude-sonnet-4".into(), options: json!({}) },
            ],
        )
        .unwrap();
        assert!(matches!(dec, QuotaRouteDecision::Failover { ref provider, .. } if provider == "anthropic"));

        quota_report(
            &db,
            &QuotaReportRequest {
                provider: "anthropic".into(),
                model: "claude-sonnet-4".into(),
                status: QuotaStatus::Exhausted,
                reason: Some("429".into()),
                reset_at: Some(future_reset),
                scheduled_resume_task_id: None,
            },
        )
        .unwrap();
        let dec2 = quota_next_route(
            &db,
            &sid,
            "worker",
            &[
                QuotaRouteTarget { provider: "openai".into(), model: "gpt-5".into(), options: json!({}) },
                QuotaRouteTarget { provider: "anthropic".into(), model: "claude-sonnet-4".into(), options: json!({}) },
            ],
        )
        .unwrap();
        assert!(matches!(dec2, QuotaRouteDecision::PauseAndSchedule { .. }));

        // 8. Stage gates (software_factory = 8 stages incl. PDD Prove gate)
        let gates = init_factory_pipeline(&db, &sid, None, None).unwrap();
        assert_eq!(gates.len(), 8);
        let updated = update_stage_gate(&db, &sid, "spec", StageGateStatus::Passed, Some(&art.artifact_id), Some("coordinator"), Some("Looks good"), false).unwrap();
        assert_eq!(updated.status, StageGateStatus::Passed);

        let bundle = get_swarm_v2_bundle(&db, &sid).unwrap();
        assert_eq!(bundle.stage_gates.len(), 8);
        assert_eq!(bundle.artifacts.len(), 1);

        // 9. Universal trading_quant pipeline enforces human approval gate
        let sw_trade = repo::init_swarm(
            &db,
            &InitSwarmRequest {
                title: "Quant Swing Analysis".into(),
                ..Default::default()
            },
        )
        .unwrap()
        .data;
        let t_gates = init_factory_pipeline(&db, &sw_trade.swarm_id, Some("trading_quant"), None).unwrap();
        assert_eq!(t_gates.len(), 7);
        assert!(t_gates.iter().any(|g| g.stage == "human_approval_gate" && g.requires_human_approval));
        // Agent cannot self-approve
        assert!(update_stage_gate(
            &db,
            &sw_trade.swarm_id,
            "human_approval_gate",
            StageGateStatus::Passed,
            None,
            None,
            Some("self"),
            false,
        )
        .is_err());
        // Waiving is not a way around the human gate
        assert!(update_stage_gate(
            &db,
            &sw_trade.swarm_id,
            "human_approval_gate",
            StageGateStatus::Waived,
            None,
            None,
            Some("skip"),
            false,
        )
        .is_err());
        // Human approval unlocks gate
        let approved = update_stage_gate(
            &db,
            &sw_trade.swarm_id,
            "human_approval_gate",
            StageGateStatus::Passed,
            None,
            None,
            Some("Approved in UI"),
            true,
        )
        .unwrap();
        // Leaving passed/waived revokes the approval, so an agent cannot replay it
        let gate = |status, human| {
            update_stage_gate(&db, &sw_trade.swarm_id, "human_approval_gate", status, None, None, None, human)
        };
        gate(StageGateStatus::Failed, true).unwrap();
        assert!(gate(StageGateStatus::Passed, false).is_err(), "stale human approval was reused");
        gate(StageGateStatus::Passed, true).unwrap();
        assert_eq!(approved.status, StageGateStatus::Passed);
        assert!(approved.approved_by_human);
    }

    #[test]
    fn v2_audit_fixes_dedupe_not_found_and_parent_critique_scoping() {
        let db = SwarmDb::open_in_memory().unwrap();
        let sw1 = repo::init_swarm(
            &db,
            &InitSwarmRequest {
                title: "Swarm One".into(),
                ..Default::default()
            },
        )
        .unwrap()
        .data;
        let sw2 = repo::init_swarm(
            &db,
            &InitSwarmRequest {
                title: "Swarm Two".into(),
                ..Default::default()
            },
        )
        .unwrap()
        .data;

        repo::add_members(
            &db,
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
                provider: Some("anthropic".into()),
                model: Some("claude-sonnet-4".into()),
                model_options: None,
                t3_thread_id: None,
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

        // 1. Duplicate turn_ref returns original persisted UsageEntry instead of usage_id=0
        let first = record_usage(
            &db,
            &RecordUsageRequest {
                swarm_id: sw1.swarm_id.clone(),
                member: Some("coordinator".into()),
                task_id: None,
                provider: Some("anthropic".into()),
                model: Some("claude-sonnet-4".into()),
                source: Some("manual".into()),
                turn_ref: Some("dup-ref".into()),
                input_tokens: 1_000,
                cache_read_tokens: 0,
                cache_write_tokens: 0,
                output_tokens: 200,
                reasoning_tokens: 0,
                cost_usd: Some(0.123),
            },
        )
        .unwrap();
        let replay = record_usage(
            &db,
            &RecordUsageRequest {
                swarm_id: sw1.swarm_id.clone(),
                member: Some("coordinator".into()),
                task_id: None,
                provider: Some("anthropic".into()),
                model: Some("claude-sonnet-4".into()),
                source: Some("manual".into()),
                turn_ref: Some("dup-ref".into()),
                input_tokens: 9_999,
                cache_read_tokens: 0,
                cache_write_tokens: 0,
                output_tokens: 9_999,
                reasoning_tokens: 0,
                cost_usd: Some(9.99),
            },
        )
        .unwrap();
        assert_eq!(replay.usage_id, first.usage_id);
        assert_eq!(replay.input_tokens, 1_000);
        assert!((replay.cost_usd - 0.123).abs() < 1e-9);

        // 2. Missing swarm returns SwarmNotFound (404), not Sqlite error (500)
        assert!(matches!(
            get_swarm_telemetry(&db, "swm_doesnotexist"),
            Err(CoreError::SwarmNotFound(_))
        ));
        assert!(matches!(
            quota_next_route(&db, "swm_doesnotexist", "worker", &[]),
            Err(CoreError::SwarmNotFound(_))
        ));

        // 3. Cross-swarm or missing parent_critique_id is rejected before posting to board
        let (crit_sw1, _, _) = post_critique(
            &db,
            &PostCritiqueRequest {
                swarm_id: sw1.swarm_id.clone(),
                task_id: None,
                author: Some("coordinator".into()),
                target: None,
                stance: CritiqueStance::Critique,
                severity: CritiqueSeverity::Major,
                evidence_ref: "src/lib.rs:1".into(),
                claim: "Initial finding".into(),
                repro_or_fix: None,
                round: Some(1),
                parent_critique_id: None,
                resolution_status: None,
            },
        )
        .unwrap();

        let cross_err = post_critique(
            &db,
            &PostCritiqueRequest {
                swarm_id: sw2.swarm_id.clone(),
                task_id: None,
                author: None,
                target: None,
                stance: CritiqueStance::Ruling,
                severity: CritiqueSeverity::Major,
                evidence_ref: "src/lib.rs:1".into(),
                claim: "Cross-swarm ruling attempt".into(),
                repro_or_fix: None,
                round: Some(2),
                parent_critique_id: Some(crit_sw1.critique_id.clone()),
                resolution_status: Some(CritiqueStatus::Overruled),
            },
        );
        assert!(matches!(cross_err, Err(CoreError::InvalidArgument(_))));

        // Ensure sw1 critique remains Open and sw2 board has zero orphaned posts
        let sw1_list = list_critiques(&db, &sw1.swarm_id).unwrap();
        assert_eq!(sw1_list[0].status, CritiqueStatus::Open);
        let (sw2_posts, _) = repo::read_board(&db, &sw2.swarm_id, Some(0), None, None, None, None, false).unwrap();
        assert!(sw2_posts.is_empty());
    }

    #[test]
    fn add_artifact_validates_and_normalizes_dossier_fields() {
        let db = SwarmDb::open_in_memory().unwrap();
        let sw = repo::init_swarm(
            &db,
            &repo::InitSwarmRequest {
                title: "Dossier Metadata Test".into(),
                ..Default::default()
            },
        )
        .unwrap()
        .data;
        let sid = sw.swarm_id;

        let art = add_artifact(
            &db,
            &AddArtifactRequest {
                swarm_id: sid.clone(),
                task_id: None,
                member: None,
                kind: ArtifactKind::Screenshot,
                title: "Mobile after".into(),
                path_or_url: "docs/images/after-mobile.png".into(),
                mime_type: Some("image/png".into()),
                caption: None,
                metadata: Some(json!({ "existing": true })),
                event_seq: None,
                slot: Some("  After ".into()),
                viewport: Some("MOBILE".into()),
                comparison_group: Some("  settings-panel  ".into()),
                how_to_test: Some("  Open Settings at 390px  ".into()),
                scope_summary: Some("  Tighten card spacing  ".into()),
                implementation_notes: Some("  With @ui-dev in ui/src/App.tsx:42  ".into()),
            },
        )
        .unwrap();
        assert_eq!(art.metadata["existing"], true);
        assert_eq!(art.metadata["slot"], "after");
        assert_eq!(art.metadata["viewport"], "mobile");
        assert_eq!(art.metadata["comparison_group"], "settings-panel");
        assert_eq!(art.metadata["how_to_test"], "Open Settings at 390px");
        assert_eq!(art.metadata["scope_summary"], "Tighten card spacing");
        assert_eq!(
            art.metadata["implementation_notes"],
            "With @ui-dev in ui/src/App.tsx:42"
        );
        let reloaded = get_artifact(&db, &art.artifact_id).unwrap().unwrap();
        assert_eq!(reloaded.metadata, art.metadata);

        // Normalizes metadata["slot"] / metadata["viewport"] and skips blank optional text fields
        let from_meta = add_artifact(
            &db,
            &AddArtifactRequest {
                swarm_id: sid.clone(),
                task_id: None,
                member: None,
                kind: ArtifactKind::Screenshot,
                title: "Desktop before".into(),
                path_or_url: "docs/images/before-desktop.png".into(),
                mime_type: Some("image/png".into()),
                caption: None,
                metadata: Some(json!({ "slot": "BEFORE", "viewport": "Desktop" })),
                event_seq: None,
                slot: None,
                viewport: None,
                comparison_group: Some("   ".into()),
                how_to_test: Some("".into()),
                scope_summary: Some(" ".into()),
                implementation_notes: Some("\t".into()),
            },
        )
        .unwrap();
        assert_eq!(from_meta.metadata["slot"], "before");
        assert_eq!(from_meta.metadata["viewport"], "desktop");
        assert!(from_meta.metadata.get("comparison_group").is_none());
        assert!(from_meta.metadata.get("how_to_test").is_none());
        assert!(from_meta.metadata.get("scope_summary").is_none());
        assert!(from_meta.metadata.get("implementation_notes").is_none());

        // Reject invalid slot, blank slot, invalid viewport, invalid metadata slot/viewport, and non-object metadata
        for bad in [
            AddArtifactRequest {
                swarm_id: sid.clone(),
                task_id: None,
                member: None,
                kind: ArtifactKind::Screenshot,
                title: "Bad slot".into(),
                path_or_url: "a.png".into(),
                mime_type: None,
                caption: None,
                metadata: None,
                event_seq: None,
                slot: Some("mid".into()),
                viewport: None,
                comparison_group: None,
                how_to_test: None,
                scope_summary: None,
                implementation_notes: None,
            },
            AddArtifactRequest {
                swarm_id: sid.clone(),
                task_id: None,
                member: None,
                kind: ArtifactKind::Screenshot,
                title: "Blank slot".into(),
                path_or_url: "a.png".into(),
                mime_type: None,
                caption: None,
                metadata: None,
                event_seq: None,
                slot: Some("   ".into()),
                viewport: None,
                comparison_group: None,
                how_to_test: None,
                scope_summary: None,
                implementation_notes: None,
            },
            AddArtifactRequest {
                swarm_id: sid.clone(),
                task_id: None,
                member: None,
                kind: ArtifactKind::Screenshot,
                title: "Bad viewport".into(),
                path_or_url: "a.png".into(),
                mime_type: None,
                caption: None,
                metadata: None,
                event_seq: None,
                slot: None,
                viewport: Some("watch".into()),
                comparison_group: None,
                how_to_test: None,
                scope_summary: None,
                implementation_notes: None,
            },
            AddArtifactRequest {
                swarm_id: sid.clone(),
                task_id: None,
                member: None,
                kind: ArtifactKind::Screenshot,
                title: "Bad metadata slot".into(),
                path_or_url: "a.png".into(),
                mime_type: None,
                caption: None,
                metadata: Some(json!({ "slot": "during" })),
                event_seq: None,
                slot: None,
                viewport: None,
                comparison_group: None,
                how_to_test: None,
                scope_summary: None,
                implementation_notes: None,
            },
            AddArtifactRequest {
                swarm_id: sid.clone(),
                task_id: None,
                member: None,
                kind: ArtifactKind::Screenshot,
                title: "Non-string metadata viewport".into(),
                path_or_url: "a.png".into(),
                mime_type: None,
                caption: None,
                metadata: Some(json!({ "viewport": 42 })),
                event_seq: None,
                slot: None,
                viewport: None,
                comparison_group: None,
                how_to_test: None,
                scope_summary: None,
                implementation_notes: None,
            },
            AddArtifactRequest {
                swarm_id: sid,
                task_id: None,
                member: None,
                kind: ArtifactKind::Screenshot,
                title: "Non-object metadata".into(),
                path_or_url: "a.png".into(),
                mime_type: None,
                caption: None,
                metadata: Some(json!(["not-an-object"])),
                event_seq: None,
                slot: Some("before".into()),
                viewport: None,
                comparison_group: None,
                how_to_test: None,
                scope_summary: None,
                implementation_notes: None,
            },
        ] {
            assert!(
                matches!(add_artifact(&db, &bad), Err(CoreError::InvalidArgument(_))),
                "expected InvalidArgument for {}",
                bad.title
            );
        }
    }
}
