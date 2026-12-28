use serde_json::{json, Value};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum CoreError {
    #[error("Invalid argument: {0}")]
    InvalidArgument(String),

    #[error("Swarm not found: {0}")]
    SwarmNotFound(String),

    #[error("Member not found: {0}")]
    MemberNotFound(String),

    #[error("Task not found: {0}")]
    TaskNotFound(String),

    #[error("Member name conflict: {0}")]
    MemberNameConflict(String),

    #[error("Task ID conflict: {0}")]
    TaskIdConflict(String),

    #[error("Invalid state transition: {0}")]
    InvalidStateTransition(String),

    #[error("Idempotency conflict: {0}")]
    IdempotencyConflict(String),

    #[error("Cycle detected in task DAG: {}", .cycle.join(" -> "))]
    CycleDetected { cycle: Vec<String> },

    #[error("Swarm is paused: {0}")]
    SwarmPaused(String),

    #[error("Event sequence out of range: {0}")]
    EventSeqOutOfRange(String),

    #[error("Forbidden: {0}")]
    Forbidden(String),

    #[error("Conflict: {0}")]
    Conflict(String),

    #[error("Database schema version {found} is newer than supported {supported}")]
    SchemaVersionTooNew { found: u32, supported: u32 },

    #[error("SQLite error: {0}")]
    Sqlite(#[from] rusqlite::Error),

    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
}

impl CoreError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::InvalidArgument(_) | Self::EventSeqOutOfRange(_) => {
                if matches!(self, Self::EventSeqOutOfRange(_)) {
                    "EVENT_SEQ_OUT_OF_RANGE"
                } else {
                    "INVALID_ARGUMENT"
                }
            }
            Self::SwarmNotFound(_) => "SWARM_NOT_FOUND",
            Self::MemberNotFound(_) => "MEMBER_NOT_FOUND",
            Self::TaskNotFound(_) => "TASK_NOT_FOUND",
            Self::MemberNameConflict(_) => "MEMBER_NAME_CONFLICT",
            Self::TaskIdConflict(_) => "TASK_ID_CONFLICT",
            Self::InvalidStateTransition(_) => "INVALID_STATE_TRANSITION",
            Self::IdempotencyConflict(_) => "IDEMPOTENCY_CONFLICT",
            Self::CycleDetected { .. } => "CYCLE_DETECTED",
            Self::SwarmPaused(_) => "SWARM_PAUSED",
            Self::Forbidden(_) => "FORBIDDEN",
            Self::Conflict(_) => "CONFLICT",
            Self::SchemaVersionTooNew { .. }
            | Self::Sqlite(_)
            | Self::Json(_)
            | Self::Io(_) => "INTERNAL_ERROR",
        }
    }

    pub fn http_status(&self) -> u16 {
        match self {
            Self::InvalidArgument(_) | Self::EventSeqOutOfRange(_) => 400,
            Self::Forbidden(_) => 403,
            Self::SwarmNotFound(_) | Self::MemberNotFound(_) | Self::TaskNotFound(_) => 404,
            Self::MemberNameConflict(_)
            | Self::TaskIdConflict(_)
            | Self::InvalidStateTransition(_)
            | Self::IdempotencyConflict(_)
            | Self::Conflict(_) => 409,
            Self::CycleDetected { .. } => 422,
            Self::SwarmPaused(_) => 423,
            Self::SchemaVersionTooNew { .. }
            | Self::Sqlite(_)
            | Self::Json(_)
            | Self::Io(_) => 500,
        }
    }

    pub fn retryable(&self) -> bool {
        matches!(self, Self::SwarmPaused(_) | Self::Sqlite(_) | Self::Io(_))
    }

    pub fn to_error_envelope(&self) -> Value {
        let details = match self {
            Self::CycleDetected { cycle } => json!({ "cycle": cycle }),
            _ => json!({}),
        };
        json!({
            "error": {
                "code": self.code(),
                "message": self.to_string(),
                "retryable": self.retryable(),
                "details": details,
            }
        })
    }
}
