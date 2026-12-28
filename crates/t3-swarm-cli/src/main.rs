mod commands;
mod daemon;
mod proxy;

use std::path::PathBuf;

use clap::{Parser, Subcommand};
use t3_swarm_core::RuntimePaths;
use tracing_subscriber::{fmt, EnvFilter};

#[derive(Debug, Parser)]
#[command(name = "t3-swarm", version, about = "Multi-agent Swarm orchestrator plugin for T3 Code")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Run thin stdio <-> Streamable HTTP MCP proxy (auto-starts daemon if needed)
    Mcp,
    /// Run the t3-swarm HTTP/WS/MCP daemon
    Serve {
        /// Run in background daemon mode with idle auto-exit enabled
        #[arg(long)]
        daemon: bool,
        /// Override listening port (default 4731 or T3_SWARM_PORT)
        #[arg(long)]
        port: Option<u16>,
        /// Disable idle auto-exit
        #[arg(long)]
        no_idle_exit: bool,
    },
    /// Show running daemon status
    Status,
    /// Ensure daemon is running and open/print dashboard URL
    Open {
        /// Optional swarm ID to open directly
        swarm_id: Option<String>,
        /// Print URL only without launching browser
        #[arg(long)]
        print_only: bool,
    },
    /// Gracefully stop the running daemon
    Stop,
    /// Install the embedded SKILL.md into Claude, Codex, and Agents skill directories
    InstallSkill {
        /// Install into a single custom skills root directory (<dir>/t3-swarm/SKILL.md)
        #[arg(long)]
        dir: Option<PathBuf>,
        /// Overwrite existing SKILL.md files even if they differ
        #[arg(long)]
        force: bool,
    },
    /// Emit structured JSON diagnostics for daemon, database, wake bridge, and skills
    Doctor,
}

#[tokio::main]
async fn main() {
    // Always log to stderr so `t3-swarm mcp` stdout stays strictly clean JSON-RPC.
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .with_target(false)
        .init();

    let cli = Cli::parse();
    let paths = RuntimePaths::resolve();

    let res = match cli.command {
        Commands::Mcp => proxy::run_mcp_proxy(&paths).await,
        Commands::Serve {
            daemon,
            port,
            no_idle_exit,
        } => commands::cmd_serve(&paths, port, daemon, no_idle_exit).await,
        Commands::Status => commands::cmd_status(&paths).await,
        Commands::Open {
            swarm_id,
            print_only,
        } => commands::cmd_open(&paths, swarm_id, print_only).await,
        Commands::Stop => commands::cmd_stop(&paths).await,
        Commands::InstallSkill { dir, force } => commands::cmd_install_skill(dir, force),
        Commands::Doctor => commands::cmd_doctor(&paths).await,
    };

    if let Err(err) = res {
        eprintln!("error: {err}");
        std::process::exit(1);
    }
}
