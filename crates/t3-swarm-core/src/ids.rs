use std::fmt;
use std::sync::OnceLock;

use regex::Regex;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::domain::MemberRole;
use crate::error::CoreError;

const BASE36: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";
const EPOCH_2025_MS: u64 = 1_735_689_600_000;

fn encode_base36_padded(mut value: u64, width: usize) -> String {
    let mut buf = vec![b'0'; width];
    for i in (0..width).rev() {
        buf[i] = BASE36[(value % 36) as usize];
        value /= 36;
    }
    String::from_utf8(buf).expect("base36 is valid ASCII")
}

fn uuidv7_alnum12() -> String {
    let id = Uuid::now_v7();
    let bytes = id.as_bytes();
    let ts_ms = u64::from_be_bytes([0, 0, bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5]]);
    let delta_ms = ts_ms.saturating_sub(EPOCH_2025_MS);
    let rand_tail = u32::from_be_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as u64;
    let tail = rand_tail % (36u64.pow(4));
    format!(
        "{}{}",
        encode_base36_padded(delta_ms, 8),
        encode_base36_padded(tail, 4)
    )
}

pub fn generate_prefixed_id(prefix: &str) -> String {
    format!("{prefix}_{}", uuidv7_alnum12())
}

fn swarm_id_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^swm_[a-z0-9]{12}$").unwrap())
}

fn member_id_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^mem_[a-z0-9]{12}$").unwrap())
}

fn member_name_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[a-z0-9][a-z0-9_-]{0,23}$").unwrap())
}

fn task_id_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^tsk_[a-z0-9][a-z0-9_-]{0,27}$").unwrap())
}

fn client_request_id_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[A-Za-z0-9._:-]{8,128}$").unwrap())
}

pub fn validate_swarm_id(raw: &str) -> Result<(), CoreError> {
    if swarm_id_re().is_match(raw) {
        Ok(())
    } else {
        Err(CoreError::InvalidArgument(format!(
            "swarm_id '{raw}' must match ^swm_[a-z0-9]{{12}}$"
        )))
    }
}

pub fn validate_member_id(raw: &str) -> Result<(), CoreError> {
    if member_id_re().is_match(raw) {
        Ok(())
    } else {
        Err(CoreError::InvalidArgument(format!(
            "member_id '{raw}' must match ^mem_[a-z0-9]{{12}}$"
        )))
    }
}

pub fn validate_member_name(raw: &str, role: MemberRole) -> Result<(), CoreError> {
    if !member_name_re().is_match(raw) {
        return Err(CoreError::InvalidArgument(format!(
            "member name '{raw}' must match ^[a-z0-9][a-z0-9_-]{{0,23}}$"
        )));
    }
    if matches!(raw, "all" | "system") {
        return Err(CoreError::InvalidArgument(format!(
            "member name '{raw}' is reserved"
        )));
    }
    if raw == "coordinator" && role != MemberRole::Coordinator {
        return Err(CoreError::InvalidArgument(
            "member name 'coordinator' is reserved for role 'coordinator'".to_string(),
        ));
    }
    Ok(())
}

pub fn validate_group_name(raw: &str) -> Result<(), CoreError> {
    if !member_name_re().is_match(raw) {
        return Err(CoreError::InvalidArgument(format!(
            "group name '{raw}' must match ^[a-z0-9][a-z0-9_-]{{0,23}}$"
        )));
    }
    if matches!(raw, "all" | "system" | "coordinator") {
        return Err(CoreError::InvalidArgument(format!(
            "group name '{raw}' is reserved"
        )));
    }
    Ok(())
}

pub fn validate_task_id(raw: &str) -> Result<(), CoreError> {
    if task_id_re().is_match(raw) {
        Ok(())
    } else {
        Err(CoreError::InvalidArgument(format!(
            "task_id '{raw}' must match ^tsk_[a-z0-9][a-z0-9_-]{{0,27}}$"
        )))
    }
}

pub fn validate_client_request_id(raw: &str) -> Result<(), CoreError> {
    if client_request_id_re().is_match(raw) {
        Ok(())
    } else {
        Err(CoreError::InvalidArgument(format!(
            "client_request_id '{raw}' must match ^[A-Za-z0-9._:-]{{8,128}}$"
        )))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct SwarmId(pub String);

impl SwarmId {
    pub fn generate() -> Self {
        Self(format!("swm_{}", uuidv7_alnum12()))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SwarmId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct MemberId(pub String);

impl MemberId {
    pub fn generate() -> Self {
        Self(format!("mem_{}", uuidv7_alnum12()))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for MemberId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct MemberName(pub String);

impl MemberName {
    pub fn parse(raw: impl Into<String>, role: MemberRole) -> Result<Self, CoreError> {
        let s = raw.into();
        validate_member_name(&s, role)?;
        Ok(Self(s))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct TaskId(pub String);

impl TaskId {
    pub fn from_seq(num: i64) -> Self {
        Self(format!("tsk_{num:02}"))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct PostSeq(pub i64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct EventSeq(pub i64);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_valid_ids() {
        let sid = SwarmId::generate();
        let mid = MemberId::generate();
        assert!(validate_swarm_id(sid.as_str()).is_ok(), "{sid}");
        assert!(validate_member_id(mid.as_str()).is_ok(), "{mid}");
        assert_eq!(TaskId::from_seq(1).as_str(), "tsk_01");
        assert_eq!(TaskId::from_seq(12).as_str(), "tsk_12");
    }

    #[test]
    fn enforces_member_name_rules() {
        assert!(validate_member_name("worker-1", MemberRole::Worker).is_ok());
        assert!(validate_member_name("coordinator", MemberRole::Coordinator).is_ok());
        assert!(validate_member_name("coordinator", MemberRole::Worker).is_err());
        assert!(validate_member_name("all", MemberRole::Worker).is_err());
        assert!(validate_member_name("system", MemberRole::Worker).is_err());
        assert!(validate_member_name("BadCase", MemberRole::Worker).is_err());
        assert!(validate_member_name("-lead", MemberRole::Worker).is_err());
        assert!(validate_member_name("a".repeat(25).as_str(), MemberRole::Worker).is_err());
    }
}
