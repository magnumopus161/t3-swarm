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
    /// Scan repository manifests, git fix history, and local SKILL.md files into SwarmDb
    HarvestSkills {
        /// Repository path to scan (defaults to current working directory)
        path: Option<PathBuf>,
        /// Preview harvested skills and memories without writing to SwarmDb
        #[arg(long)]
        dry_run: bool,
    },
    /// Scan local Claude, Codex, and Antigravity transcripts and record token/cache usage idempotently
    SyncUsage {
        /// Target swarm ID (defaults to latest active/existing swarm when omitted)
        #[arg(long)]
        swarm: Option<String>,
        /// Optional member name or ID within the target swarm
        #[arg(long)]
        member: Option<String>,
        /// Specific transcript .jsonl file or directory to scan
        #[arg(long)]
        path: Option<PathBuf>,
        /// Parse transcripts and print summary without writing to SwarmDb
        #[arg(long)]
        dry_run: bool,
    },
    /// Import a SKILL.md file or directory of skills into skills_catalog
    SkillImport {
        /// Path to a SKILL.md/markdown file or a directory containing skills
        path: PathBuf,
        /// Optional domain label override (defaults to frontmatter domain or "local")
        #[arg(long)]
        domain: Option<String>,
        /// Optional tags (comma-separated or repeated)
        #[arg(long, value_delimiter = ',')]
        tags: Vec<String>,
    },
    /// Configure or clear the optional passphrase required to approve human stage gates
    SetHumanPassphrase {
        /// Remove the stored passphrase hash and revert to zero-config dashboard token mode
        #[arg(long)]
        clear: bool,
    },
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
        Commands::HarvestSkills { path, dry_run } => {
            commands::cmd_harvest_skills(&paths, path, dry_run)
        }
        Commands::SyncUsage {
            swarm,
            member,
            path,
            dry_run,
        } => commands::cmd_sync_usage(&paths, swarm, member, path, dry_run),
        Commands::SkillImport { path, domain, tags } => {
            commands::cmd_skill_import(&paths, path, domain, tags)
        }
        Commands::SetHumanPassphrase { clear } => {
            commands::cmd_set_human_passphrase(&paths, clear)
        }
    };

    if let Err(err) = res {
        eprintln!("error: {err}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_v2_cli_subcommands_and_flags() {
        let cli = Cli::try_parse_from(["t3-swarm", "harvest-skills"]).unwrap();
        assert!(matches!(
            cli.command,
            Commands::HarvestSkills {
                path: None,
                dry_run: false
            }
        ));

        let cli = Cli::try_parse_from([
            "t3-swarm",
            "harvest-skills",
            "./demo-repo",
            "--dry-run",
        ])
        .unwrap();
        match cli.command {
            Commands::HarvestSkills { path, dry_run } => {
                assert_eq!(path, Some(PathBuf::from("./demo-repo")));
                assert!(dry_run);
            }
            _ => panic!("expected HarvestSkills"),
        }

        let cli = Cli::try_parse_from([
            "t3-swarm",
            "sync-usage",
            "--swarm",
            "swm_123",
            "--member",
            "worker-1",
            "--path",
            "./rollout.jsonl",
            "--dry-run",
        ])
        .unwrap();
        match cli.command {
            Commands::SyncUsage {
                swarm,
                member,
                path,
                dry_run,
            } => {
                assert_eq!(swarm.as_deref(), Some("swm_123"));
                assert_eq!(member.as_deref(), Some("worker-1"));
                assert_eq!(path, Some(PathBuf::from("./rollout.jsonl")));
                assert!(dry_run);
            }
            _ => panic!("expected SyncUsage"),
        }

        let cli = Cli::try_parse_from([
            "t3-swarm",
            "skill-import",
            "./skills/custom",
            "--domain",
            "security",
            "--tags",
            "audit,fuzzing",
            "--tags",
            "rust",
        ])
        .unwrap();
        match cli.command {
            Commands::SkillImport { path, domain, tags } => {
                assert_eq!(path, PathBuf::from("./skills/custom"));
                assert_eq!(domain.as_deref(), Some("security"));
                assert_eq!(tags, vec!["audit", "fuzzing", "rust"]);
            }
            _ => panic!("expected SkillImport"),
        }

        let cli = Cli::try_parse_from(["t3-swarm", "doctor"]).unwrap();
        assert!(matches!(cli.command, Commands::Doctor));
    }
}
