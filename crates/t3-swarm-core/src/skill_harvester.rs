use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::v2_domain::{MemoryTier, SkillSourceType};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HarvestedSkill {
    pub skill_id: String,
    pub domain: String,
    pub title: String,
    pub source_type: SkillSourceType,
    pub source_uri: Option<String>,
    pub content_md: String,
    pub tags: Vec<String>,
    pub recommended_role: Option<String>,
    pub recommended_model_tier: Option<String>,
    pub installed_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HarvestedMemory {
    pub repo_scope: String,
    pub tier: MemoryTier,
    pub title: String,
    pub content: String,
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HarvestReport {
    pub repo_root: String,
    pub skills: Vec<HarvestedSkill>,
    pub memories: Vec<HarvestedMemory>,
}

/// Upper bound per imported `SKILL.md`, so one oversized file cannot bloat the catalog.
const MAX_SKILL_CHARS: usize = 64_000;

fn slug(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    out.trim_matches('-').chars().take(48).collect()
}

pub fn harvest_repo(repo_root: &Path, local_skill_roots: &[PathBuf]) -> HarvestReport {
    let repo_name = repo_root
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("repo");
    let repo_scope = slug(repo_name);
    let mut skills = Vec::new();
    let mut memories = Vec::new();

    // 1. Detect project manifests and synthesize repo stack skill
    let mut detected = Vec::new();
    for (file, label, domain) in [
        ("Cargo.toml", "Rust Cargo workspace", "backend"),
        ("package.json", "Node/TypeScript package", "frontend"),
        ("ui/package.json", "Embedded UI package (ui/)", "frontend"),
        ("pyproject.toml", "Python project", "backend"),
        ("go.mod", "Go module", "backend"),
        (".github/workflows/ci.yml", "GitHub Actions CI", "devops"),
        ("main.tf", "Terraform IaC configuration", "devops"),
        ("Dockerfile", "Container image build", "devops"),
        ("docker-compose.yml", "Docker Compose stack", "devops"),
        ("Chart.yaml", "Helm Kubernetes chart", "devops"),
        ("main.bicep", "Azure Bicep IaC", "cloud"),
        ("azure-pipelines.yml", "Azure Pipelines CI/CD", "devops"),
    ] {
        let path = repo_root.join(file);
        if path.exists() {
            detected.push((file.to_string(), label, domain));
            skills.push(HarvestedSkill {
                skill_id: format!("harvest-{}-{}", repo_scope, slug(file)),
                domain: domain.to_string(),
                title: format!("{repo_name}: {label}"),
                source_type: SkillSourceType::Harvested,
                source_uri: Some(file.to_string()),
                content_md: format!(
                    "# {repo_name} — {label}\nDetected manifest/config `{file}`.\nVerify builds and tests cleanly before proposing changes."
                ),
                tags: vec![repo_scope.clone(), domain.to_string(), slug(label)],
                recommended_role: Some("worker".to_string()),
                recommended_model_tier: Some("balanced".to_string()),
                installed_path: None,
            });
        }
    }

    if let Ok(entries) = std::fs::read_dir(repo_root) {
        let mut dotnet_file: Option<String> = None;
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            let lower = name.to_ascii_lowercase();
            if lower.ends_with(".sln") {
                dotnet_file = Some(name);
                break;
            } else if lower.ends_with(".csproj") && dotnet_file.is_none() {
                dotnet_file = Some(name);
            }
        }
        if let Some(file) = dotnet_file {
            let label = "C# / .NET project";
            let domain = "backend";
            detected.push((file.clone(), label, domain));
            skills.push(HarvestedSkill {
                skill_id: format!("harvest-{}-{}", repo_scope, slug(&file)),
                domain: domain.to_string(),
                title: format!("{repo_name}: {label}"),
                source_type: SkillSourceType::Harvested,
                source_uri: Some(file.clone()),
                content_md: format!(
                    "# {repo_name} — {label}\nDetected manifest/config `{file}`.\nVerify builds and tests cleanly before proposing changes."
                ),
                tags: vec![repo_scope.clone(), domain.to_string(), "dotnet".to_string(), slug(label)],
                recommended_role: Some("worker".to_string()),
                recommended_model_tier: Some("balanced".to_string()),
                installed_path: None,
            });
        }
    }

    if !detected.is_empty() {
        let list = detected
            .iter()
            .map(|(f, l, _)| format!("- `{f}` ({l})"))
            .collect::<Vec<_>>()
            .join("\n");
        memories.push(HarvestedMemory {
            repo_scope: repo_scope.clone(),
            tier: MemoryTier::Semantic,
            title: format!("{repo_name} stack map"),
            content: format!("Detected project structure:\n{list}"),
            tags: vec!["stack".into(), "harvested".into(), repo_scope.clone()],
        });
    }

    // 2. Harvest recurring fix commits from git log
    if repo_root.join(".git").exists()
        && let Ok(output) = Command::new("git")
            .args(["-C", &repo_root.to_string_lossy(), "log", "--grep=fix", "-n", "12", "--oneline"])
            .output()
        && output.status.success()
    {
        let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if !text.is_empty() {
            memories.push(HarvestedMemory {
                repo_scope: repo_scope.clone(),
                tier: MemoryTier::Lesson,
                title: format!("{repo_name} recent bug-fix lessons"),
                content: format!(
                    "Recent fix commits (avoid repeating these regressions):\n{text}"
                ),
                tags: vec!["fixes".into(), "lessons".into(), repo_scope.clone()],
            });
        }
    }

    // 3. Discover locally installed SKILL.md files
    for root in local_skill_roots {
        let Ok(entries) = std::fs::read_dir(root) else {
            continue;
        };
        for entry in entries.flatten() {
            let skill_md = entry.path().join("SKILL.md");
            if !skill_md.is_file() {
                continue;
            }
            let Ok(content) = std::fs::read_to_string(&skill_md) else {
                continue;
            };
            let name = entry.file_name().to_string_lossy().to_string();
            let snippet: String = content.chars().take(MAX_SKILL_CHARS).collect();
            skills.push(HarvestedSkill {
                skill_id: format!("local-{}", slug(&name)),
                domain: "local".to_string(),
                title: format!("Local Skill: {name}"),
                source_type: SkillSourceType::LocalSkill,
                source_uri: Some(skill_md.to_string_lossy().to_string()),
                content_md: snippet,
                tags: vec!["local".into(), slug(&name)],
                recommended_role: None,
                recommended_model_tier: None,
                installed_path: Some(skill_md.to_string_lossy().to_string()),
            });
        }
    }

    HarvestReport {
        repo_root: repo_root.to_string_lossy().to_string(),
        skills,
        memories,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn harvests_manifests_and_local_skills_from_temp_repo() {
        let root = std::env::temp_dir().join(format!("t3-swarm-harvest-{}", std::process::id()));
        let repo = root.join("demo-app");
        let skills_root = root.join("skills");
        std::fs::create_dir_all(repo.join("ui")).unwrap();
        std::fs::create_dir_all(skills_root.join("my-skill")).unwrap();
        std::fs::write(repo.join("Cargo.toml"), "[package]\nname = \"demo\"\n").unwrap();
        std::fs::write(repo.join("ui/package.json"), "{}\n").unwrap();
        std::fs::write(skills_root.join("my-skill/SKILL.md"), format!("# My Skill\n{}\nLAST RULE\n", "x".repeat(10_000))).unwrap();

        let report = harvest_repo(&repo, &[skills_root]);
        assert!(report.skills.iter().any(|s| s.skill_id == "harvest-demo-app-cargo-toml"));
        assert!(report.skills.iter().any(|s| s.skill_id == "harvest-demo-app-ui-package-json"));
        let local = report.skills.iter().find(|s| s.skill_id == "local-my-skill").unwrap();
        assert!(local.content_md.ends_with("LAST RULE\n"), "skill text was truncated");
        assert!(report.memories.iter().any(|m| m.tier == MemoryTier::Semantic));

        let _ = std::fs::remove_dir_all(&root);
    }
}
