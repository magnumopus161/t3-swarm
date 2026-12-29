use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParsedUsageTurn {
    pub turn_ref: String,
    pub provider: String,
    pub model: Option<String>,
    pub input_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
    pub output_tokens: i64,
    pub reasoning_tokens: i64,
    pub source: String,
}

fn get_i64(obj: &Value, keys: &[&str]) -> i64 {
    for k in keys {
        if let Some(v) = obj.get(*k).and_then(|x| x.as_i64()) {
            return v.max(0);
        }
    }
    0
}

/// Parse usage lines from Claude (`~/.claude/projects/**/*.jsonl`),
/// Codex (`~/.codex/sessions/**/*.jsonl`), or Antigravity (`transcript.jsonl`).
pub fn parse_transcript_jsonl(content: &str, file_hint: &str) -> Vec<ParsedUsageTurn> {
    let mut out = Vec::new();
    for (idx, line) in content.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() || !trimmed.starts_with('{') {
            continue;
        }
        let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };

        // Case 1: Claude JSONL (`message.usage` or top-level `usage`)
        if let Some(usage) = val.pointer("/message/usage").or_else(|| val.get("usage")) {
            let input = get_i64(usage, &["input_tokens", "prompt_tokens", "promptTokenCount"]);
            let cache_read = get_i64(
                usage,
                &[
                    "cache_read_input_tokens",
                    "cached_input_tokens",
                    "cached_tokens",
                    "cachedContentTokenCount",
                ],
            );
            let cache_write = get_i64(usage, &["cache_creation_input_tokens"]);
            let output = get_i64(
                usage,
                &["output_tokens", "completion_tokens", "candidatesTokenCount"],
            );
            let reasoning = get_i64(
                usage,
                &["reasoning_output_tokens", "reasoning_tokens", "thoughtsTokenCount"],
            );
            if input + cache_read + cache_write + output + reasoning > 0 {
                let model = val
                    .pointer("/message/model")
                    .or_else(|| val.get("model"))
                    .and_then(|v| v.as_str())
                    .map(String::from);
                let provider = if model.as_deref().is_some_and(|m| m.contains("claude")) {
                    "anthropic"
                } else if model.as_deref().is_some_and(|m| m.contains("gemini")) {
                    "antigravity"
                } else if model
                    .as_deref()
                    .is_some_and(|m| m.contains("gpt") || m.contains("codex") || m.starts_with("o3") || m.starts_with("o4"))
                    || file_hint.to_ascii_lowercase().contains("codex")
                {
                    "openai"
                } else if file_hint.to_ascii_lowercase().contains("antigravity") {
                    "antigravity"
                } else {
                    "anthropic"
                };
                let turn_id = val
                    .get("uuid")
                    .or_else(|| val.pointer("/message/id"))
                    .or_else(|| val.get("id"))
                    .and_then(|v| v.as_str())
                    .map(|s| format!("{file_hint}:{s}"))
                    .unwrap_or_else(|| format!("{file_hint}:line:{idx}"));
                out.push(ParsedUsageTurn {
                    turn_ref: turn_id,
                    provider: provider.to_string(),
                    model,
                    input_tokens: input,
                    cache_read_tokens: cache_read,
                    cache_write_tokens: cache_write,
                    output_tokens: output,
                    reasoning_tokens: reasoning,
                    source: "transcript_sync".to_string(),
                });
                continue;
            }
        }

        // Case 2: Codex session event (`payload.info.last_token_usage`)
        if let Some(usage) = val.pointer("/payload/info/last_token_usage") {
            let input = get_i64(usage, &["input_tokens"]);
            let cache_read = get_i64(usage, &["cached_input_tokens", "cache_read_input_tokens"]);
            let output = get_i64(usage, &["output_tokens"]);
            let reasoning = get_i64(usage, &["reasoning_output_tokens"]);
            let fresh_input = input.saturating_sub(cache_read);
            if fresh_input + cache_read + output + reasoning > 0 {
                let model = val
                    .pointer("/payload/model")
                    .or_else(|| val.get("model"))
                    .and_then(|v| v.as_str())
                    .map(String::from);
                let ts = val
                    .get("timestamp")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                out.push(ParsedUsageTurn {
                    turn_ref: format!("{file_hint}:codex:{idx}:{ts}"),
                    provider: "openai".to_string(),
                    model,
                    input_tokens: fresh_input,
                    cache_read_tokens: cache_read,
                    cache_write_tokens: 0,
                    output_tokens: output,
                    reasoning_tokens: reasoning,
                    source: "transcript_sync".to_string(),
                });
            }
        }

        // Case 3: Antigravity usageMetadata
        if let Some(usage) = val.get("usageMetadata") {
            let input = get_i64(usage, &["promptTokenCount"]);
            let cache_read = get_i64(usage, &["cachedContentTokenCount"]);
            let output = get_i64(usage, &["candidatesTokenCount"]);
            let reasoning = get_i64(usage, &["thoughtsTokenCount"]);
            let fresh_input = input.saturating_sub(cache_read);
            if fresh_input + cache_read + output + reasoning > 0 {
                let model = val.get("model").and_then(|v| v.as_str()).map(String::from);
                out.push(ParsedUsageTurn {
                    turn_ref: format!("{file_hint}:agy:{idx}"),
                    provider: "antigravity".to_string(),
                    model,
                    input_tokens: fresh_input,
                    cache_read_tokens: cache_read,
                    cache_write_tokens: 0,
                    output_tokens: output,
                    reasoning_tokens: reasoning,
                    source: "transcript_sync".to_string(),
                });
            }
        }
    }
    out
}

pub fn scan_usage_file(path: &Path) -> Result<Vec<ParsedUsageTurn>, String> {
    let content = std::fs::read_to_string(path)
        .map_err(|e| format!("failed to read {}: {e}", path.display()))?;
    let hint = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("transcript.jsonl");
    Ok(parse_transcript_jsonl(&content, hint))
}

pub fn scan_usage_dir(root: &Path, max_files: usize) -> Vec<ParsedUsageTurn> {
    let mut files = Vec::new();
    collect_jsonl(root, &mut files, 0, max_files);
    let mut turns = Vec::new();
    for f in files {
        if let Ok(parsed) = scan_usage_file(&f) {
            turns.extend(parsed);
        }
    }
    turns
}

fn collect_jsonl(dir: &Path, out: &mut Vec<std::path::PathBuf>, depth: usize, max_files: usize) {
    if depth > 4 || out.len() >= max_files {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if out.len() >= max_files {
            break;
        }
        let path = entry.path();
        if path.is_dir() {
            collect_jsonl(&path, out, depth + 1, max_files);
        } else if path.extension().and_then(|e| e.to_str()) == Some("jsonl") {
            out.push(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_claude_codex_and_antigravity_usage_fixtures() {
        let claude = r#"{"uuid":"msg-1","message":{"model":"claude-sonnet-4","usage":{"input_tokens":1200,"cache_read_input_tokens":8000,"cache_creation_input_tokens":500,"output_tokens":300}}}"#;
        let parsed_c = parse_transcript_jsonl(claude, "claude-session.jsonl");
        assert_eq!(parsed_c.len(), 1);
        assert_eq!(parsed_c[0].provider, "anthropic");
        assert_eq!(parsed_c[0].cache_read_tokens, 8000);
        assert_eq!(parsed_c[0].cache_write_tokens, 500);

        let codex = r#"{"timestamp":"2026-12-29T00:00:00Z","payload":{"model":"gpt-5-codex","info":{"last_token_usage":{"input_tokens":10000,"cached_input_tokens":7500,"output_tokens":450,"reasoning_output_tokens":150}}}}"#;
        let parsed_x = parse_transcript_jsonl(codex, "codex-rollout.jsonl");
        assert_eq!(parsed_x.len(), 1);
        assert_eq!(parsed_x[0].provider, "openai");
        assert_eq!(parsed_x[0].input_tokens, 2500);
        assert_eq!(parsed_x[0].cache_read_tokens, 7500);
        assert_eq!(parsed_x[0].reasoning_tokens, 150);

        let agy = r#"{"model":"gemini-2.5-pro","usageMetadata":{"promptTokenCount":5000,"cachedContentTokenCount":3500,"candidatesTokenCount":200,"thoughtsTokenCount":100}}"#;
        let parsed_a = parse_transcript_jsonl(agy, "antigravity/transcript.jsonl");
        assert_eq!(parsed_a.len(), 1);
        assert_eq!(parsed_a[0].provider, "antigravity");
        assert_eq!(parsed_a[0].input_tokens, 1500);
        assert_eq!(parsed_a[0].cache_read_tokens, 3500);
        assert_eq!(parsed_a[0].reasoning_tokens, 100);
    }
}
