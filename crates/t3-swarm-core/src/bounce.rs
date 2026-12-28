use crate::domain::BoardPost;

/// Count direction reversals between `author_id` and `peer_id` on the same `task_id`
/// within the bounce window, including the candidate new post `author_id -> peer_id`.
///
/// Unified convention: `max_bounce_budget = 6` reversals == 3 full back-and-forth rounds.
/// Returns `(reversals, exceeded)`.
pub fn evaluate_bounce(
    recent_posts: &[BoardPost],
    author_id: &str,
    peer_id: &str,
    task_id: Option<&str>,
    max_bounce_budget: u32,
) -> (u32, bool) {
    let mut seq: Vec<&str> = Vec::new();
    for p in recent_posts {
        if task_id.is_some() && p.task_id.as_deref() != task_id {
            continue;
        }
        let Some(p_author) = p.author_member_id.as_deref() else {
            continue;
        };
        if p_author == author_id && p.resolved_member_ids.iter().any(|r| r == peer_id) {
            seq.push(author_id);
        } else if p_author == peer_id && p.resolved_member_ids.iter().any(|r| r == author_id) {
            seq.push(peer_id);
        }
    }
    seq.push(author_id);

    let mut reversals: u32 = 0;
    for pair in seq.windows(2) {
        if pair[0] != pair[1] {
            reversals = reversals.saturating_add(1);
        }
    }

    (reversals, reversals >= max_bounce_budget)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::PostKind;
    use serde_json::json;

    fn post(seq: i64, author: &str, target: &str, task: &str) -> BoardPost {
        BoardPost {
            swarm_id: "swm_000000000001".into(),
            post_seq: seq,
            author_member_id: Some(author.into()),
            author_label: author.into(),
            kind: PostKind::Review,
            body: "msg".into(),
            task_id: Some(task.into()),
            reply_to_seq: None,
            mentions: vec![target.into()],
            resolved_member_ids: vec![target.into()],
            bounce_exceeded: false,
            idempotency_key: None,
            metadata: json!({}),
            created_at: "2026-12-28T00:00:00.000Z".into(),
        }
    }

    #[test]
    fn triggers_budget_at_six_reversals() {
        let mut history = vec![];
        // Build 6 alternating posts (5 reversals)
        for i in 1..=6 {
            let (a, b) = if i % 2 == 1 {
                ("mem_worker", "mem_verifier")
            } else {
                ("mem_verifier", "mem_worker")
            };
            history.push(post(i, a, b, "tsk_01"));
        }
        let (rev_ok, ex_ok) = evaluate_bounce(&history[..5], "mem_verifier", "mem_worker", Some("tsk_01"), 6);
        assert_eq!(rev_ok, 5);
        assert!(!ex_ok);

        let (rev_hit, ex_hit) = evaluate_bounce(&history, "mem_worker", "mem_verifier", Some("tsk_01"), 6);
        assert_eq!(rev_hit, 6);
        assert!(ex_hit);
    }
}
