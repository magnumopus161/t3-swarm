use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=../../ui/dist");
    println!("cargo:rerun-if-env-changed=T3_SWARM_BUILD_UI");

    let manifest_dir =
        PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR must be set"));
    let ui_dir = manifest_dir.join("..").join("..").join("ui");
    let dist_dir = ui_dir.join("dist");

    if std::env::var("T3_SWARM_BUILD_UI").as_deref() == Ok("1") {
        #[cfg(windows)]
        let status = Command::new("cmd")
            .args(["/C", "pnpm", "run", "build"])
            .current_dir(&ui_dir)
            .status()
            .unwrap_or_else(|e| {
                panic!(
                    "failed to spawn `cmd /C pnpm run build` in {}: {e}",
                    ui_dir.display()
                )
            });

        #[cfg(not(windows))]
        let status = Command::new("pnpm")
            .args(["run", "build"])
            .current_dir(&ui_dir)
            .status()
            .unwrap_or_else(|e| {
                panic!(
                    "failed to spawn `pnpm run build` in {}: {e}",
                    ui_dir.display()
                )
            });

        if !status.success() {
            panic!(
                "UI build (`pnpm run build` in {}) failed with exit status: {status}",
                ui_dir.display()
            );
        }
    }

    let index_html = dist_dir.join("index.html");
    let mcp_app_html = dist_dir.join("mcp-app.html");

    if !index_html.is_file() || !mcp_app_html.is_file() {
        panic!(
            "Missing embedded UI assets in {}. Expected both {} and {}. \
             Run `pnpm run build` inside `ui/` (or rebuild with `T3_SWARM_BUILD_UI=1`).",
            dist_dir.display(),
            index_html.display(),
            mcp_app_html.display()
        );
    }
}
