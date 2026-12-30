use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

pub const DEFAULT_PORT: u16 = 4731;
pub const HUMAN_PASSPHRASE_META_KEY: &str = "human_passphrase_sha256";
const PASSPHRASE_ROUNDS: u32 = 100_000;

#[derive(Debug, Clone)]
pub struct RuntimePaths {
    pub home: PathBuf,
    pub db_path: PathBuf,
    pub lock_path: PathBuf,
    pub discovery_path: PathBuf,
}

impl RuntimePaths {
    pub fn resolve() -> Self {
        let home = if let Some(raw) = std::env::var("T3_SWARM_HOME")
            .ok()
            .filter(|s| !s.trim().is_empty())
        {
            PathBuf::from(raw)
        } else if let Some(dir) = dirs::data_local_dir() {
            dir.join("t3-swarm")
        } else {
            dirs::home_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join(".local")
                .join("share")
                .join("t3-swarm")
        };
        Self::from_home(home)
    }

    pub fn from_home(home: PathBuf) -> Self {
        let db_path = home.join("swarm.db");
        let lock_path = home.join("daemon.lock");
        let discovery_path = home.join("daemon.json");
        Self {
            home,
            db_path,
            lock_path,
            discovery_path,
        }
    }

    pub fn ensure_dir(&self) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.home)
    }
}

pub fn configured_port() -> u16 {
    std::env::var("T3_SWARM_PORT")
        .ok()
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(DEFAULT_PORT)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DaemonDiscovery {
    pub pid: u32,
    pub port: u16,
    pub token: String,
    pub started_at: String,
    pub version: String,
}

/// Generate a 32-byte (64 hex chars) CSPRNG bearer token using two UUIDv4 values.
pub fn generate_auth_token() -> String {
    let mut bytes = [0u8; 32];
    bytes[..16].copy_from_slice(Uuid::new_v4().as_bytes());
    bytes[16..].copy_from_slice(Uuid::new_v4().as_bytes());
    hex::encode(bytes)
}

fn stretch_sha256(salt_hex: &str, passphrase: &str) -> String {
    let mut digest = {
        let mut h = Sha256::new();
        h.update(salt_hex.as_bytes());
        h.update(b":");
        h.update(passphrase.as_bytes());
        h.finalize()
    };
    for _ in 1..PASSPHRASE_ROUNDS {
        let mut h = Sha256::new();
        h.update(digest);
        h.update(salt_hex.as_bytes());
        digest = h.finalize();
    }
    hex::encode(digest)
}

/// Hash a human approval passphrase with a random 16-byte salt and iterated SHA-256.
pub fn hash_human_passphrase(passphrase: &str) -> String {
    let salt_hex = hex::encode(Uuid::new_v4().as_bytes());
    let hash_hex = stretch_sha256(&salt_hex, passphrase);
    format!("sha256v1:{salt_hex}:{hash_hex}")
}

/// Constant-time verification of a candidate passphrase against `sha256v1:<salt>:<hash>`.
pub fn verify_human_passphrase(stored: &str, candidate: &str) -> bool {
    let mut parts = stored.splitn(3, ':');
    let (Some("sha256v1"), Some(salt_hex), Some(expected_hex)) =
        (parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    if candidate.is_empty()
        || salt_hex.len() != 32
        || !salt_hex.bytes().all(|b| b.is_ascii_hexdigit())
        || expected_hex.len() != 64
        || !expected_hex.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return false;
    }
    let actual_hex = stretch_sha256(salt_hex, candidate);
    if actual_hex.len() != expected_hex.len() {
        return false;
    }
    let mut diff = 0u8;
    for (a, b) in actual_hex.as_bytes().iter().zip(expected_hex.as_bytes()) {
        diff |= a ^ b;
    }
    diff == 0
}
