use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use fd_lock::RwLock;
use t3_swarm_core::{DaemonDiscovery, RuntimePaths};

pub async fn is_daemon_healthy(port: u16) -> bool {
    let Ok(client) = reqwest::Client::builder()
        .timeout(Duration::from_millis(800))
        .build()
    else {
        return false;
    };
    let url = format!("http://127.0.0.1:{port}/healthz");
    match client.get(&url).send().await {
        Ok(resp) if resp.status().is_success() => resp
            .json::<serde_json::Value>()
            .await
            .is_ok_and(|v| v.get("service").and_then(|s| s.as_str()) == Some("t3-swarm")),
        _ => false,
    }
}

pub fn read_discovery(paths: &RuntimePaths) -> Option<DaemonDiscovery> {
    let raw = fs::read_to_string(&paths.discovery_path).ok()?;
    serde_json::from_str(&raw).ok()
}

/// Write `daemon.json` atomically (write temp file + replace, safe on Windows).
pub fn write_discovery_atomic(paths: &RuntimePaths, disc: &DaemonDiscovery) -> std::io::Result<()> {
    paths.ensure_dir()?;
    let tmp = paths.home.join(format!("daemon.{}.tmp", std::process::id()));
    let json = serde_json::to_vec_pretty(disc)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(&json)?;
        f.sync_all()?;
    }
    if paths.discovery_path.exists() {
        let _ = fs::remove_file(&paths.discovery_path);
    }
    fs::rename(&tmp, &paths.discovery_path)
}

pub fn remove_discovery_if_owner(paths: &RuntimePaths, owner_pid: u32) {
    if let Some(disc) = read_discovery(paths) {
        if disc.pid == owner_pid {
            let _ = fs::remove_file(&paths.discovery_path);
        }
    }
}

pub fn open_lock_file(path: &Path) -> std::io::Result<fs::File> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(path)
}

/// Try to acquire the singleton daemon lock without blocking.
/// Returns `Ok(Some(file_guard))` if this process owns the lock, or `Ok(None)` if another daemon runs.
pub fn try_acquire_daemon_lock(paths: &RuntimePaths) -> std::io::Result<Option<LockedDaemon>> {
    let file = open_lock_file(&paths.lock_path)?;
    // Use fd-lock via leaked box held inside struct wrapper? Better: box the File and use std::fs locking.
    // On Windows/Unix, fd-lock holds a mutable borrow to RwLock<File>. Keep RwLock<File> in a Box?
    // Even simpler: use a helper that holds RwLock<File> in a dedicated static/thread or check lock via raw `fd_lock::RwLock::try_write`.
    // Keep it clean and safe: run lock on a small OS thread that blocks until shutdown signal drops receiver.
    let mut lock = RwLock::new(file);
    match lock.try_write() {
        Ok(_guard) => {
            drop(_guard);
            let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
            let (ready_tx, ready_rx) = std::sync::mpsc::channel::<std::io::Result<bool>>();
            let lock_path = paths.lock_path.clone();
            let join = std::thread::Builder::new()
                .name("t3-swarm-lock".into())
                .spawn(move || {
                    let f = match open_lock_file(&lock_path) {
                        Ok(f) => f,
                        Err(e) => {
                            let _ = ready_tx.send(Err(e));
                            return;
                        }
                    };
                    let mut rw = RwLock::new(f);
                    match rw.try_write() {
                        Ok(_guard) => {
                            let _ = ready_tx.send(Ok(true));
                            let _ = release_rx.recv();
                            drop(_guard);
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            let _ = ready_tx.send(Ok(false));
                        }
                        Err(e) => {
                            let _ = ready_tx.send(Err(e));
                        }
                    }
                })?;
            match ready_rx.recv().unwrap_or(Ok(false))? {
                true => Ok(Some(LockedDaemon {
                    release_tx: Some(release_tx),
                    join: Some(join),
                })),
                false => Ok(None),
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => Ok(None),
        Err(e) => Err(e),
    }
}

pub struct LockedDaemon {
    release_tx: Option<std::sync::mpsc::Sender<()>>,
    join: Option<std::thread::JoinHandle<()>>,
}

impl Drop for LockedDaemon {
    fn drop(&mut self) {
        if let Some(tx) = self.release_tx.take() {
            let _ = tx.send(());
        }
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

/// Windows children inherit every inheritable handle, even with `Stdio::null()`.
/// Without this the daemon keeps our stdio pipes open and the MCP client never sees EOF.
#[cfg(windows)]
fn keep_std_handles_private() {
    use std::os::windows::io::{AsRawHandle, RawHandle};

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetHandleInformation(handle: RawHandle, mask: u32, flags: u32) -> i32;
    }
    const HANDLE_FLAG_INHERIT: u32 = 1;

    for handle in [
        std::io::stdin().as_raw_handle(),
        std::io::stdout().as_raw_handle(),
        std::io::stderr().as_raw_handle(),
    ] {
        // SAFETY: the handle belongs to this process; an invalid one only makes the call fail.
        unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0) };
    }
}

fn spawn_detached_daemon(paths: &RuntimePaths) -> std::io::Result<()> {
    let exe = std::env::current_exe()?;
    let mut cmd = Command::new(exe);
    cmd.args(["serve", "--daemon"])
        .env("T3_SWARM_HOME", &paths.home)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        keep_std_handles_private();
        cmd.creation_flags(CREATE_NO_WINDOW | DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }

    let _child = cmd.spawn()?;
    Ok(())
}

/// Ensure a healthy single `t3-swarm` daemon is running; auto-spawn if absent or stale.
pub async fn ensure_daemon(paths: &RuntimePaths) -> Result<DaemonDiscovery, String> {
    if let Some(disc) = read_discovery(paths) {
        if is_daemon_healthy(disc.port).await {
            return Ok(disc);
        }
        tracing::warn!(port = disc.port, pid = disc.pid, "stale daemon.json detected; restarting daemon");
    }

    spawn_detached_daemon(paths).map_err(|e| format!("failed to spawn t3-swarm daemon: {e}"))?;

    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if let Some(disc) = read_discovery(paths) {
            if is_daemon_healthy(disc.port).await {
                return Ok(disc);
            }
        }
        tokio::time::sleep(Duration::from_millis(80)).await;
    }

    Err(format!(
        "timed out waiting for t3-swarm daemon to start (home: {})",
        paths.home.display()
    ))
}
