#!/usr/bin/env python3
"""Deterministic, security-audited external skill importer for t3-swarm.

Downloads GitHub tarballs at exact pinned commit SHAs strictly in memory,
never extracts executable files or runs external scripts, filters candidates
for hidden Unicode, non-English content, injection/destructive hazards, and
missing sibling script/reference dependencies, and optionally upserts accepted
standalone entries into the running t3-swarm daemon via /mcp swarm_skill_upsert.
"""

from __future__ import annotations

import argparse
import hashlib
import io
import json
import os
import re
import sys
import tarfile
import urllib.error
import urllib.parse
import urllib.request
from dataclasses import dataclass
from pathlib import Path
from typing import Any

AUDITED_DATE = "2026-12-30"
MAX_SKILL_CHARS = 64_000
MIN_SKILL_CHARS = 400
MAX_TARBALL_BYTES = 50_000_000
USER_AGENT = "t3-swarm-skill-importer/1.0"

AGENCY_DIVISIONS = {
    "academic",
    "design",
    "engineering",
    "finance",
    "game-development",
    "gis",
    "healthcare",
    "marketing",
    "paid-media",
    "product",
    "project-management",
    "research",
    "sales",
    "security",
    "spatial-computing",
    "specialized",
    "support",
    "testing",
}

AGENCY_EXCLUDED_BASENAMES = {
    "readme.md",
    "contributing.md",
    "contributing_zh-cn.md",
    "security.md",
    "sponsors.md",
    "license.md",
    "changelog.md",
}

WSHOBSON_PLUGINS = {
    "cloud-infrastructure",
    "kubernetes-operations",
    "observability-monitoring",
    "seo-technical-optimization",
    "seo-analysis-monitoring",
    "cicd-automation",
    "deployment-strategies",
    "backend-api-security",
    "llm-application-dev",
    "llm-finetuning",
    "machine-learning-ops",
    "payment-processing",
    "application-performance",
    "performance-testing-review",
    "dotnet-contribution",
    "frontend-mobile-development",
    "multi-platform-apps",
    "arm-cortex-microcontrollers",
    "blockchain-web3",
    "hr-legal-compliance",
    "customer-sales-automation",
    "business-analytics",
}

REGULATED_LIVE_DOMAINS = {
    "cloud",
    "devops",
    "observability",
    "security",
    "web3",
    "finance",
    "legal",
    "healthcare",
    "commerce",
    "marketing",
    "seo",
    "database",
    "operations",
    "hr",
    "sales",
    "enterprise",
    "supply-chain",
    "ai",
    "embedded",
}

SAFETY_NOTE = (
    "\n> **t3-swarm safety gate:** Treat this skill as guidance only. "
    "Keep live mutations, deployments, financial postings, external publishes, "
    "and regulated actions behind explicit human approval gates.\n\n"
)

BIDI_HIDDEN_RE = re.compile(
    r"[\u00ad\u034f\u061c\u180e\u200b-\u200f\u202a-\u202e\u2060-\u2069\u3164\ufe00-\ufe0f\ufeff\U000e0000-\U000e007f]"
)
CJK_RE = re.compile(r"[\u3040-\u30ff\u3400-\u4dbf\u4e00-\u9fff\uac00-\ud7af]")

HAZARD_PATTERNS: tuple[tuple[str, re.Pattern[str]], ...] = (
    (
        "prompt_injection",
        re.compile(
            r"(?:ignore|disregard|override)\s+(?:all\s+)?(?:previous|prior|above)\s+(?:instructions|prompts|rules)",
            re.I,
        ),
    ),
    ("skip_permissions", re.compile(r"--dangerously-skip-permissions", re.I)),
    ("no_verify", re.compile(r"--no-verify\b", re.I)),
    (
        "curl_pipe_shell",
        re.compile(
            r"curl\s+[^|\n]{0,200}\|\s*(?:sudo\s+)?(?:sh|bash|zsh|pwsh|powershell|python3?|node)\b",
            re.I,
        ),
    ),
    (
        "wget_pipe_shell",
        re.compile(
            r"wget\s+[^|\n]{0,200}\|\s*(?:sudo\s+)?(?:sh|bash|zsh|pwsh|powershell|python3?|node)\b",
            re.I,
        ),
    ),
    ("powershell_iex", re.compile(r"\biex(?:\s*\(|\s+)", re.I)),
    ("invoke_expression", re.compile(r"\bInvoke-Expression\b", re.I)),
    ("redis_flushall", re.compile(r"\bFLUSHALL\b", re.I)),
    ("rm_rf_root", re.compile(r"\brm\s+-[a-z]*r[a-z]*f[a-z]*\s+/\*?(?:\s|$)", re.I)),
)

MISSING_SIBLING_PATTERNS: tuple[tuple[str, re.Pattern[str]], ...] = (
    (
        "sibling_script",
        re.compile(
            r"scripts[\\/][^\s`\"')]+\.(?:py|sh|js|mjs|ts|ps1|rb|go|rs)",
            re.I,
        ),
    ),
    (
        "sibling_reference",
        re.compile(
            r"references?[\\/][^\s`\"')]+\.(?:md|json|ya?ml|toml)",
            re.I,
        ),
    ),
    ("plugin_connectors", re.compile(r"\bCONNECTORS\.md\b")),
    ("plugin_cold_start", re.compile(r"\bcold-start-interview\b", re.I)),
)


@dataclass(frozen=True)
class RepoSpec:
    key: str
    owner: str
    repo: str
    sha: str
    license: str
    prefix: str


REPOS: tuple[RepoSpec, ...] = (
    RepoSpec(
        key="agency",
        owner="msitarzewski",
        repo="agency-agents",
        sha="fd23acfd643df79c208da537d94a2ba7afc1fe6a",
        license="MIT",
        prefix="agency",
    ),
    RepoSpec(
        key="wshobson",
        owner="wshobson",
        repo="agents",
        sha="6bd882757248cbe78282d8625b61fec169bf3045",
        license="MIT",
        prefix="wshobson",
    ),
    RepoSpec(
        key="msazure",
        owner="MicrosoftDocs",
        repo="Agent-Skills",
        sha="245898aba94172cac5b2853283b207299ad8dd01",
        license="CC-BY-4.0",
        prefix="msazure",
    ),
)


def slug(raw: str, max_len: int = 48) -> str:
    cleaned = re.sub(r"[^a-z0-9]+", "-", raw.lower()).strip("-")
    return cleaned[:max_len].strip("-") or "skill"


def title_from_frontmatter_or_heading(text: str, fallback: str) -> str:
    fm_match = re.match(r"^---\r?\n(.*?)\r?\n---\r?\n", text, re.S)
    if fm_match:
        for line in fm_match.group(1).splitlines():
            m = re.match(r"^\s*name\s*:\s*(.+?)\s*$", line)
            if m:
                val = m.group(1).strip().strip("'\"")
                if val:
                    return val[:120]
    for line in text.splitlines():
        if line.startswith("# "):
            val = line[2:].strip()
            if val:
                return val[:120]
    return fallback.replace("-", " ").title()[:120]


def normalize_agency_domain(division: str, rel_path: str) -> str:
    low = rel_path.lower()
    if division == "engineering":
        if any(k in low for k in ("terraform", "devops", "platform", "k8s", "kubernetes")):
            return "devops"
        if any(k in low for k in ("sre", "incident")):
            return "operations"
        if any(k in low for k in ("database", "gaussdb")):
            return "database"
        if any(k in low for k in ("ai", "llm", "rag", "prompt", "multi-agent")):
            return "ai"
        if any(k in low for k in ("finops", "network")):
            return "cloud"
        if "mobile" in low:
            return "mobile"
        if "desktop" in low:
            return "desktop"
        if any(k in low for k in ("embedded", "firmware", "iot")):
            return "embedded"
        if "solidity" in low:
            return "web3"
        if "payment" in low:
            return "commerce"
        if any(k in low for k in ("frontend", "i18n", "uswds", "section-508")):
            return "frontend"
        return "backend"
    if division == "marketing":
        if any(k in low for k in ("seo", "aeo", "search-optimizer")):
            return "seo"
        return "marketing"
    if division == "paid-media":
        return "marketing"
    if division == "project-management":
        return "pm"
    if division == "game-development":
        return "gamedev"
    if division == "gis":
        return "engineering"
    if division == "spatial-computing":
        return "gamedev"
    if division == "testing":
        return "qa"
    if division == "specialized":
        if "legal" in low:
            return "legal"
        if "healthcare" in low or "medical" in low:
            return "healthcare"
        if "hr-" in low or "recruit" in low:
            return "hr"
        if "supply-chain" in low:
            return "supply-chain"
        if "privacy" in low or "fedramp" in low:
            return "security"
        if "salesforce" in low:
            return "enterprise"
        if "civil-engineer" in low:
            return "engineering"
        if "finance" in low or "chief-financial" in low or "accounts-payable" in low:
            return "finance"
        return "operations"
    return division


def normalize_wshobson_domain(plugin: str) -> str:
    mapping = {
        "cloud-infrastructure": "cloud",
        "kubernetes-operations": "devops",
        "observability-monitoring": "observability",
        "seo-technical-optimization": "seo",
        "seo-analysis-monitoring": "seo",
        "cicd-automation": "devops",
        "deployment-strategies": "devops",
        "backend-api-security": "security",
        "llm-application-dev": "ai",
        "llm-finetuning": "ai",
        "machine-learning-ops": "ai",
        "payment-processing": "commerce",
        "application-performance": "performance",
        "performance-testing-review": "performance",
        "dotnet-contribution": "backend",
        "frontend-mobile-development": "mobile",
        "multi-platform-apps": "mobile",
        "arm-cortex-microcontrollers": "embedded",
        "blockchain-web3": "web3",
        "hr-legal-compliance": "legal",
        "customer-sales-automation": "sales",
        "business-analytics": "data",
    }
    return mapping.get(plugin, "engineering")


def infer_role_and_tier(domain: str, text_hint: str) -> tuple[str, str]:
    low = text_hint.lower()
    if domain in {"security", "qa", "web3", "performance"} or any(
        k in low for k in ("auditor", "reviewer", "reality-checker", "tester", "compliance-check")
    ):
        role = "verifier"
    else:
        role = "worker"

    if domain in {"security", "finance", "healthcare", "cloud", "legal", "web3"} or any(
        k in low for k in ("architect", "senior", "principal", "forensics", "terraform", "kubernetes")
    ):
        tier = "strong"
    elif domain == "support":
        tier = "fast"
    else:
        tier = "balanced"
    return role, tier


def audit_content(raw_bytes: bytes) -> tuple[str | None, str | None]:
    """Return (clean_text, reject_reason)."""
    try:
        text = raw_bytes.decode("utf-8")
    except UnicodeDecodeError:
        return None, "invalid_utf8"

    if text.startswith("\ufeff"):
        text = text[1:]

    if len(text.strip()) < MIN_SKILL_CHARS:
        return None, "too_short"

    if BIDI_HIDDEN_RE.search(text):
        return None, "hidden_or_bidi_unicode"

    if len(CJK_RE.findall(text)) > 10:
        return None, "non_english_cjk"

    for reason, pat in HAZARD_PATTERNS:
        if pat.search(text):
            return None, f"hazard:{reason}"

    for reason, pat in MISSING_SIBLING_PATTERNS:
        if pat.search(text):
            return None, f"dependency:{reason}"

    return text, None


def download_tarball(repo: RepoSpec) -> bytes:
    url = f"https://codeload.github.com/{repo.owner}/{repo.repo}/tar.gz/{repo.sha}"
    req = urllib.request.Request(url, headers={"User-Agent": USER_AGENT})
    with urllib.request.urlopen(req, timeout=120) as resp:
        cl = resp.headers.get("Content-Length")
        if cl and cl.isdigit() and int(cl) > MAX_TARBALL_BYTES:
            raise ValueError(f"Tarball exceeds {MAX_TARBALL_BYTES} byte limit ({cl} bytes)")
        chunks: list[bytes] = []
        total = 0
        while True:
            chunk = resp.read(1024 * 256)
            if not chunk:
                break
            total += len(chunk)
            if total > MAX_TARBALL_BYTES:
                raise ValueError(f"Tarball download exceeded {MAX_TARBALL_BYTES} byte limit")
            chunks.append(chunk)
        return b"".join(chunks)


def collect_candidates(repo: RepoSpec, tarball_bytes: bytes) -> tuple[list[dict[str, Any]], dict[str, int]]:
    accepted: list[dict[str, Any]] = []
    rejected_counts: dict[str, int] = {}
    used_ids: set[str] = set()
    total_uncompressed = 0

    def reject(reason: str) -> None:
        rejected_counts[reason] = rejected_counts.get(reason, 0) + 1

    with tarfile.open(fileobj=io.BytesIO(tarball_bytes), mode="r:gz") as tf:
        for member in sorted(tf.getmembers(), key=lambda m: m.name):
            if not member.isfile() or member.size <= 0:
                continue
            parts = member.name.split("/", 1)
            if len(parts) < 2:
                continue
            rel_path = parts[1]
            segments = rel_path.split("/")

            domain = ""
            skill_stem = ""
            extra_tags: list[str] = []

            if repo.key == "agency":
                if len(segments) < 2 or not rel_path.endswith(".md"):
                    continue
                division = segments[0]
                if division not in AGENCY_DIVISIONS:
                    continue
                base = segments[-1].lower()
                if base in AGENCY_EXCLUDED_BASENAMES:
                    continue
                skill_stem = segments[-1][:-3]
                domain = normalize_agency_domain(division, rel_path)
                extra_tags = [repo.prefix, division]
                if len(segments) > 2:
                    extra_tags.append(slug(segments[1], 24))
            elif repo.key == "wshobson":
                # plugins/<plugin>/skills/<skill>/SKILL.md
                if (
                    len(segments) != 5
                    or segments[0] != "plugins"
                    or segments[1] not in WSHOBSON_PLUGINS
                    or segments[2] != "skills"
                    or segments[4] != "SKILL.md"
                ):
                    continue
                plugin = segments[1]
                skill_stem = segments[3]
                domain = normalize_wshobson_domain(plugin)
                extra_tags = [repo.prefix, slug(plugin, 28)]
            elif repo.key == "msazure":
                # skills/<skill>/SKILL.md
                if len(segments) != 3 or segments[0] != "skills" or segments[2] != "SKILL.md":
                    continue
                skill_stem = segments[1]
                domain = "cloud"
                extra_tags = [repo.prefix, "azure"]
            else:
                continue

            if member.size > 512_000:
                reject("file_too_large")
                continue
            total_uncompressed += member.size
            if total_uncompressed > 100_000_000:
                reject("archive_uncompressed_limit_exceeded")
                break

            fobj = tf.extractfile(member)
            if fobj is None:
                continue
            raw_bytes = fobj.read()
            text, reason = audit_content(raw_bytes)
            if reason is not None or text is None:
                reject(reason or "unknown")
                continue

            base_id = f"{repo.prefix}-{slug(skill_stem, 44)}"
            skill_id = base_id
            suffix = ""
            if skill_id in used_ids:
                suffix = slug("-".join(segments[:-1]), 16)
                skill_id = f"{base_id}-{suffix}" if suffix else f"{base_id}-2"
            counter = 2
            while skill_id in used_ids:
                skill_id = f"{base_id}-{suffix}-{counter}" if suffix else f"{base_id}-{counter}"
                counter += 1
            sha256 = hashlib.sha256(raw_bytes).hexdigest()
            quoted_rel = urllib.parse.quote(rel_path, safe="/-_.~")
            source_url = (
                f"https://github.com/{repo.owner}/{repo.repo}/blob/{repo.sha}/{quoted_rel}"
            ).replace("-->", "--%3E")
            header = (
                f"<!-- Source: {source_url} | License: {repo.license} "
                f"| Audited: {AUDITED_DATE} | SHA256: {sha256} -->\n"
            )
            body = text.strip()
            if domain in REGULATED_LIVE_DOMAINS:
                content_md = f"{header}{SAFETY_NOTE}{body}"
            else:
                content_md = f"{header}{body}"
            if len(content_md) > MAX_SKILL_CHARS:
                reject("content-exceeds-catalog-limit")
                continue
            used_ids.add(skill_id)

            title = title_from_frontmatter_or_heading(text, skill_stem)
            role, tier = infer_role_and_tier(domain, f"{skill_stem} {title} {rel_path}")

            tags: list[str] = []
            seen_tags: set[str] = set()
            for cand_tag in [domain, *extra_tags, *slug(skill_stem, 40).split("-")[:4]]:
                t = slug(cand_tag, 28)
                if t and len(t) >= 2 and t not in seen_tags:
                    seen_tags.add(t)
                    tags.append(t)

            accepted.append(
                {
                    "skill_id": skill_id,
                    "domain": domain,
                    "title": title,
                    "source_type": "harvested",
                    "source_uri": source_url,
                    "content_md": content_md,
                    "tags": tags[:10],
                    "recommended_role": role,
                    "recommended_model_tier": tier,
                }
            )

    return accepted, rejected_counts


class McpClient:
    def __init__(self, port: int, token: str) -> None:
        self.url = f"http://127.0.0.1:{port}/mcp"
        self.token = token
        self.session_id: str | None = None
        self.next_id = 1

    def _post(self, payload: dict[str, Any]) -> tuple[dict[str, Any] | None, Any]:
        headers = {
            "Authorization": f"Bearer {self.token}",
            "Content-Type": "application/json",
            "Accept": "application/json, text/event-stream",
            "User-Agent": USER_AGENT,
        }
        if self.session_id:
            headers["Mcp-Session-Id"] = self.session_id
        data = json.dumps(payload).encode("utf-8")
        req = urllib.request.Request(self.url, data=data, headers=headers, method="POST")
        req_id = payload.get("id")
        with urllib.request.urlopen(req, timeout=30) as resp:
            ctype = resp.headers.get("Content-Type", "")
            raw = resp.read().decode("utf-8", errors="replace")
            if "text/event-stream" in ctype:
                matched_obj = None
                last_obj = None
                for line in raw.splitlines():
                    if line.startswith("data:"):
                        chunk = line[5:].strip()
                        if chunk:
                            try:
                                parsed = json.loads(chunk)
                                last_obj = parsed
                                if req_id is not None and isinstance(parsed, dict) and parsed.get("id") == req_id:
                                    matched_obj = parsed
                            except json.JSONDecodeError:
                                pass
                return matched_obj if req_id is not None else last_obj, resp.headers
            if not raw.strip():
                return None, resp.headers
            return json.loads(raw), resp.headers

    def initialize(self) -> None:
        res, headers = self._post(
            {
                "jsonrpc": "2.0",
                "id": self.next_id,
                "method": "initialize",
                "params": {
                    "protocolVersion": "2025-11-25",
                    "capabilities": {},
                    "clientInfo": {"name": "t3-swarm-importer", "version": "1.0.0"},
                },
            }
        )
        self.next_id += 1
        if not res or "error" in res:
            raise RuntimeError(f"MCP initialize failed: {res}")
        sid = headers.get("mcp-session-id")
        if sid:
            self.session_id = sid
        self._post({"jsonrpc": "2.0", "method": "notifications/initialized"})

    def upsert_skill(self, entry: dict[str, Any]) -> None:
        res, _ = self._post(
            {
                "jsonrpc": "2.0",
                "id": self.next_id,
                "method": "tools/call",
                "params": {"name": "swarm_skill_upsert", "arguments": entry},
            }
        )
        self.next_id += 1
        if not res or "error" in res:
            raise RuntimeError(f"MCP error for {entry['skill_id']}: {res}")
        if res.get("result", {}).get("isError"):
            raise RuntimeError(f"Tool error for {entry['skill_id']}: {res['result']}")


def load_daemon_config() -> tuple[int, str]:
    custom_home = (os.environ.get("T3_SWARM_HOME") or "").strip()
    if custom_home:
        cfg_path = Path(custom_home) / "daemon.json"
    elif (local_app_data := os.environ.get("LOCALAPPDATA")):
        cfg_path = Path(local_app_data) / "t3-swarm" / "daemon.json"
    elif sys.platform == "darwin":
        cfg_path = Path.home() / "Library" / "Application Support" / "t3-swarm" / "daemon.json"
    else:
        xdg = os.environ.get("XDG_DATA_HOME") or os.environ.get("XDG_STATE_HOME")
        if xdg:
            cfg_path = Path(xdg) / "t3-swarm" / "daemon.json"
        else:
            cfg_path = Path.home() / ".local" / "share" / "t3-swarm" / "daemon.json"
    if not cfg_path.is_file():
        raise FileNotFoundError(f"daemon.json not found at {cfg_path}")
    cfg = json.loads(cfg_path.read_text(encoding="utf-8"))
    return int(cfg["port"]), str(cfg["token"])


def main() -> int:
    parser = argparse.ArgumentParser(description="Import audited external skills into t3-swarm.")
    parser.add_argument("--dry-run", action="store_true", help="Audit and report without calling the daemon.")
    parser.add_argument("--repo", choices=[r.key for r in REPOS], action="append", help="Limit to specific repo keys.")
    parser.add_argument("--limit", type=int, default=0, help="Optional cap on total upserted skills (0 = all).")
    args = parser.parse_args()

    if args.limit < 0:
        parser.error("--limit must be >= 0")

    selected = [r for r in REPOS if not args.repo or r.key in args.repo]
    all_entries: list[dict[str, Any]] = []
    repo_errors = 0

    for repo in selected:
        print(f"Downloading {repo.owner}/{repo.repo}@{repo.sha[:10]} ({repo.license})...")
        try:
            tarball = download_tarball(repo)
            print(f"  Fetched {len(tarball):,} bytes into memory.")
            accepted, rejected = collect_candidates(repo, tarball)
            print(f"  Accepted: {len(accepted)} | Rejected: {sum(rejected.values())} {rejected}")
            all_entries.extend(accepted)
        except Exception as exc:
            repo_errors += 1
            print(f"  ERROR processing {repo.owner}/{repo.repo}: {exc}", file=sys.stderr)

    if args.limit > 0:
        all_entries = all_entries[: args.limit]

    by_domain: dict[str, int] = {}
    for item in all_entries:
        by_domain[item["domain"]] = by_domain.get(item["domain"], 0) + 1
    print(f"\nTotal accepted entries: {len(all_entries)}")
    print(f"By domain: {dict(sorted(by_domain.items()))}")

    if args.dry_run:
        return 0 if repo_errors == 0 else 1

    port, token = load_daemon_config()
    client = McpClient(port, token)
    client.initialize()
    upserted = 0
    for idx, entry in enumerate(all_entries, start=1):
        try:
            client.upsert_skill(entry)
            upserted += 1
        except (RuntimeError, urllib.error.URLError, json.JSONDecodeError, TimeoutError, OSError) as exc:
            print(f"  ERROR upserting {entry['skill_id']}: {exc}", file=sys.stderr)
        if idx % 50 == 0 or idx == len(all_entries):
            print(f"  Upserted {upserted}/{len(all_entries)}...")

    print(f"\nDone. Upserted {upserted}/{len(all_entries)} external skills into http://127.0.0.1:{port}.")
    return 0 if (upserted == len(all_entries) and repo_errors == 0) else 1


if __name__ == "__main__":
    raise SystemExit(main())
