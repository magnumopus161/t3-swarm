use std::collections::HashSet;

use crate::domain::{Member, MemberState};

/// Strip fenced code blocks (``` ... ```) and inline code spans (`...`)
/// so `@mentions` inside code examples are ignored.
fn strip_code(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;
    let mut in_fence = false;
    let mut in_inline = false;

    while i < bytes.len() {
        if !in_inline && bytes[i..].starts_with(b"```") {
            in_fence = !in_fence;
            i += 3;
            out.push(' ');
            continue;
        }
        if !in_fence && bytes[i] == b'`' {
            in_inline = !in_inline;
            i += 1;
            out.push(' ');
            continue;
        }
        if in_fence || in_inline {
            let ch = input[i..].chars().next().unwrap();
            if ch == '\n' {
                out.push('\n');
            } else {
                out.push(' ');
            }
            i += ch.len_utf8();
        } else {
            let ch = input[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

/// Extract unique lowercase `@token` handles (without leading `@`),
/// ignoring code blocks and email addresses.
pub fn parse_mentions(body: &str) -> Vec<String> {
    let cleaned = strip_code(body);
    let chars: Vec<char> = cleaned.chars().collect();
    let mut seen = HashSet::new();
    let mut result = Vec::new();
    let mut i = 0usize;

    while i < chars.len() {
        if chars[i] == '@' {
            let preceded_by_word = i > 0
                && (chars[i - 1].is_ascii_alphanumeric()
                    || matches!(chars[i - 1], '_' | '-' | '.'));
            if !preceded_by_word && i + 1 < chars.len() && chars[i + 1].is_ascii_alphanumeric() {
                let start = i + 1;
                let mut end = start;
                while end < chars.len()
                    && (chars[end].is_ascii_lowercase()
                        || chars[end].is_ascii_digit()
                        || matches!(chars[end], '_' | '-'))
                {
                    end += 1;
                }
                let token: String = chars[start..end].iter().collect();
                if !token.is_empty() && token.len() <= 24 && seen.insert(token.clone()) {
                    result.push(token);
                }
                i = end;
                continue;
            }
        }
        i += 1;
    }

    result
}

/// Resolve mention tokens (`@name`, `@group`, `@all`) against swarm members.
/// Excludes `killed` members and the author itself.
pub fn resolve_mentions<'a>(
    mentions: &[String],
    members: &'a [Member],
    author_member_id: Option<&str>,
) -> Vec<&'a Member> {
    let mut seen_ids = HashSet::new();
    let mut resolved = Vec::new();

    for token in mentions {
        if token == "system" {
            continue;
        }
        if token == "all" {
            for m in members {
                if m.state == MemberState::Killed {
                    continue;
                }
                if author_member_id == Some(m.member_id.as_str()) {
                    continue;
                }
                if seen_ids.insert(m.member_id.as_str()) {
                    resolved.push(m);
                }
            }
            continue;
        }
        for m in members {
            if m.state == MemberState::Killed {
                continue;
            }
            if author_member_id == Some(m.member_id.as_str()) {
                continue;
            }
            let matched = m.name == *token || m.group_name.as_deref() == Some(token.as_str());
            if matched && seen_ids.insert(m.member_id.as_str()) {
                resolved.push(m);
            }
        }
    }

    resolved
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ignores_code_and_emails() {
        let text = "Hey @verifier check `foo @ghost` and email a@b.com.\n```rust\n// @hidden\n```\nAlso @fix-1 and @all!";
        let mentions = parse_mentions(text);
        assert_eq!(mentions, vec!["verifier", "fix-1", "all"]);
    }
}
