use std::collections::{HashMap, HashSet};

use crate::domain::{Task, TaskDependency, TaskStatus};
use crate::error::CoreError;

/// Verify whether adding edge (`task_id` depends on `depends_on_task_id`) introduces a cycle.
/// If a cycle exists, returns `CoreError::CycleDetected { cycle }`.
pub fn check_add_dependency(
    existing_deps: &[TaskDependency],
    task_id: &str,
    depends_on_task_id: &str,
) -> Result<(), CoreError> {
    if task_id == depends_on_task_id {
        return Err(CoreError::CycleDetected {
            cycle: vec![task_id.to_string(), depends_on_task_id.to_string()],
        });
    }

    // Build adjacency: node -> Vec<depends_on>
    let mut adj: HashMap<&str, Vec<&str>> = HashMap::new();
    for d in existing_deps {
        adj.entry(d.task_id.as_str())
            .or_default()
            .push(d.depends_on_task_id.as_str());
    }

    // If `task_id` is reachable from `depends_on_task_id`, adding task_id -> depends_on_task_id creates a cycle.
    let mut path: Vec<String> = vec![task_id.to_string()];
    let mut visited: HashSet<&str> = HashSet::new();

    if dfs_find_target(&adj, depends_on_task_id, task_id, &mut visited, &mut path) {
        return Err(CoreError::CycleDetected { cycle: path });
    }

    Ok(())
}

fn dfs_find_target<'a>(
    adj: &HashMap<&'a str, Vec<&'a str>>,
    current: &'a str,
    target: &str,
    visited: &mut HashSet<&'a str>,
    path: &mut Vec<String>,
) -> bool {
    path.push(current.to_string());
    if current == target {
        return true;
    }
    if !visited.insert(current) {
        path.pop();
        return false;
    }
    if let Some(nexts) = adj.get(current) {
        for &n in nexts {
            if dfs_find_target(adj, n, target, visited, path) {
                return true;
            }
        }
    }
    path.pop();
    false
}

/// Compute tasks that are currently `pending` and have all upstream dependencies in `done` or `cancelled`.
pub fn ready_tasks<'a>(tasks: &'a [Task], deps: &[TaskDependency]) -> Vec<&'a Task> {
    let status_map: HashMap<&str, TaskStatus> =
        tasks.iter().map(|t| (t.task_id.as_str(), t.status)).collect();

    let mut upstream_map: HashMap<&str, Vec<&str>> = HashMap::new();
    for d in deps {
        upstream_map
            .entry(d.task_id.as_str())
            .or_default()
            .push(d.depends_on_task_id.as_str());
    }

    let mut ready: Vec<&'a Task> = tasks
        .iter()
        .filter(|t| t.status == TaskStatus::Pending)
        .filter(|t| {
            upstream_map
                .get(t.task_id.as_str())
                .map(|ups| {
                    ups.iter().all(|up| {
                        status_map
                            .get(up)
                            .is_some_and(|s| s.is_terminal())
                    })
                })
                .unwrap_or(true)
        })
        .collect();

    ready.sort_by_key(|t| (t.priority, t.task_id.as_str()));
    ready
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn dep(task_id: &str, depends_on: &str) -> TaskDependency {
        TaskDependency {
            swarm_id: "swm_000000000001".into(),
            task_id: task_id.into(),
            depends_on_task_id: depends_on.into(),
            created_at: "2026-12-28T00:00:00.000Z".into(),
        }
    }

    fn task(id: &str, status: TaskStatus, priority: u8) -> Task {
        Task {
            swarm_id: "swm_000000000001".into(),
            task_id: id.into(),
            parent_task_id: None,
            title: id.into(),
            description: String::new(),
            status,
            priority,
            owner_member_id: None,
            reviewer_member_id: None,
            owned_paths: vec![],
            verification_cmd: None,
            attempt_count: 0,
            max_attempts: 3,
            blocked_reason: None,
            auto_blocked_by_dep: false,
            result_summary: None,
            metadata: json!({}),
            created_at: "2026-12-28T00:00:00.000Z".into(),
            updated_at: "2026-12-28T00:00:00.000Z".into(),
            started_at: None,
            completed_at: None,
            stage: None,
            merge_status: "none".into(),
            branch_name: None,
            head_sha: None,
            pr_url: None,
        }
    }

    #[test]
    fn detects_self_and_three_node_cycle() {
        assert!(matches!(
            check_add_dependency(&[], "tsk_01", "tsk_01"),
            Err(CoreError::CycleDetected { .. })
        ));
        let deps = vec![dep("tsk_01", "tsk_02"), dep("tsk_02", "tsk_03")];
        let err = check_add_dependency(&deps, "tsk_03", "tsk_01").unwrap_err();
        assert!(matches!(err, CoreError::CycleDetected { cycle } if cycle == vec!["tsk_03", "tsk_01", "tsk_02", "tsk_03"]));
    }

    #[test]
    fn allows_diamond_and_computes_ready() {
        let deps = vec![
            dep("tsk_02", "tsk_01"),
            dep("tsk_03", "tsk_01"),
            dep("tsk_04", "tsk_02"),
        ];
        assert!(check_add_dependency(&deps, "tsk_04", "tsk_03").is_ok());

        let tasks = vec![
            task("tsk_01", TaskStatus::Done, 2),
            task("tsk_02", TaskStatus::Pending, 1),
            task("tsk_03", TaskStatus::Pending, 2),
            task("tsk_04", TaskStatus::Pending, 0),
        ];
        let all_deps = vec![
            dep("tsk_02", "tsk_01"),
            dep("tsk_03", "tsk_01"),
            dep("tsk_04", "tsk_02"),
            dep("tsk_04", "tsk_03"),
        ];
        let ready: Vec<&str> = ready_tasks(&tasks, &all_deps)
            .into_iter()
            .map(|t| t.task_id.as_str())
            .collect();
        assert_eq!(ready, vec!["tsk_02", "tsk_03"]);
    }
}
