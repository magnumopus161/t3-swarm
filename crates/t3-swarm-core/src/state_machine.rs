use crate::domain::{MemberState, SwarmStatus, TaskStatus};
use crate::error::CoreError;

pub fn can_transition_swarm(from: SwarmStatus, to: SwarmStatus) -> bool {
    if from == to {
        return true;
    }
    match (from, to) {
        (SwarmStatus::Active, SwarmStatus::Paused | SwarmStatus::Completed | SwarmStatus::Closed) => true,
        (SwarmStatus::Paused, SwarmStatus::Active | SwarmStatus::Closed) => true,
        (SwarmStatus::Completed, SwarmStatus::Active | SwarmStatus::Closed) => true,
        (SwarmStatus::Closed, _) => false,
        _ => false,
    }
}

pub fn ensure_swarm_transition(from: SwarmStatus, to: SwarmStatus) -> Result<(), CoreError> {
    if can_transition_swarm(from, to) {
        Ok(())
    } else {
        Err(CoreError::InvalidStateTransition(format!(
            "cannot transition swarm from '{}' to '{}'",
            from.as_str(),
            to.as_str()
        )))
    }
}

pub fn can_transition_member(from: MemberState, to: MemberState) -> bool {
    if from == to {
        return true;
    }
    match (from, to) {
        (MemberState::Killed, _) => false,
        (_, MemberState::Killed) => true,
        (MemberState::Active, MemberState::Waiting | MemberState::PausedQuota) => true,
        (MemberState::Waiting, MemberState::Active | MemberState::PausedQuota) => true,
        (MemberState::PausedQuota, MemberState::Active | MemberState::Waiting) => true,
        _ => false,
    }
}

pub fn ensure_member_transition(from: MemberState, to: MemberState) -> Result<(), CoreError> {
    if can_transition_member(from, to) {
        Ok(())
    } else {
        Err(CoreError::InvalidStateTransition(format!(
            "cannot transition member from '{}' to '{}'",
            from.as_str(),
            to.as_str()
        )))
    }
}

pub fn can_transition_task(from: TaskStatus, to: TaskStatus) -> bool {
    if from == to {
        return true;
    }
    match (from, to) {
        (TaskStatus::Cancelled, _) => false,
        (TaskStatus::Done, TaskStatus::InProgress | TaskStatus::InReview) => true,
        (TaskStatus::Done, _) => false,
        (
            TaskStatus::Pending,
            TaskStatus::InProgress | TaskStatus::InReview | TaskStatus::Blocked | TaskStatus::Done | TaskStatus::Cancelled,
        ) => true,
        (
            TaskStatus::InProgress,
            TaskStatus::Pending | TaskStatus::InReview | TaskStatus::Blocked | TaskStatus::Done | TaskStatus::Cancelled,
        ) => true,
        (
            TaskStatus::InReview,
            TaskStatus::InProgress | TaskStatus::Blocked | TaskStatus::Done | TaskStatus::Cancelled,
        ) => true,
        (
            TaskStatus::Blocked,
            TaskStatus::Pending | TaskStatus::InProgress | TaskStatus::InReview | TaskStatus::Cancelled,
        ) => true,
        _ => false,
    }
}

pub fn ensure_task_transition(from: TaskStatus, to: TaskStatus) -> Result<(), CoreError> {
    if can_transition_task(from, to) {
        Ok(())
    } else {
        Err(CoreError::InvalidStateTransition(format!(
            "cannot transition task from '{}' to '{}'",
            from.as_str(),
            to.as_str()
        )))
    }
}
