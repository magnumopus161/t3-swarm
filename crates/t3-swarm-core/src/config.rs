use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub const DEFAULT_PORT: u16 = 4731;

#[derive(Debug, Clone)]
pub struct RuntimePaths {
    pub home: PathBuf,
    pub db_path: PathBuf,
    pub lock_path: PathBuf,
    pub discovery_path: PathBuf,
}

impl RuntimePaths {
    pub fn resolve() -> Self {
        let home = if let Ok(raw) = std::env::var("T3_SWARM_HOME") {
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
