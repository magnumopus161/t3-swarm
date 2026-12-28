use std::fmt::Write;

use t3_swarm_core::{MemberRole, MemberState, SwarmSnapshot, TaskStatus};

fn esc(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn bee_palette(name: &str, role: MemberRole) -> (&'static str, &'static str, &'static str, bool) {
    match role {
        MemberRole::Coordinator => ("#292011", "rgba(245,184,46,0.48)", "#FEF3C7", true),
        MemberRole::Verifier => ("#162347", "rgba(96,165,250,0.44)", "#DBEAFE", false),
        MemberRole::Monitor => ("#102A2E", "rgba(45,212,191,0.44)", "#CCFBF1", false),
        MemberRole::Worker => {
            let hash: usize = name.bytes().fold(0usize, |acc, b| acc.wrapping_mul(31).wrapping_add(b as usize));
            match hash % 4 {
                0 => ("#341B4F", "rgba(192,132,252,0.44)", "#E9D5FF", false),
                1 => ("#133522", "rgba(52,211,153,0.44)", "#D1FAE5", false),
                2 => ("#3F192B", "rgba(251,113,133,0.44)", "#FFE4E6", false),
                _ => ("#132C44", "rgba(56,189,248,0.44)", "#E0F2FE", false),
            }
        }
    }
}

fn bee_svg_sprite(x: f64, y: f64, name: &str, role: MemberRole) -> String {
    let (bg, border, wing, crown) = bee_palette(name, role);
    let crown_px = if crown {
        r##"<rect x="6" y="1" width="1" height="2" fill="#FDE047"/><rect x="7" y="2" width="2" height="1" fill="#F5B82E"/><rect x="9" y="1" width="1" height="2" fill="#FDE047"/>"##
    } else {
        ""
    };
    format!(
        r##"<g transform="translate({x:.1},{y:.1}) scale(1.05)" shape-rendering="crispEdges"><rect x="-1" y="-1" width="18" height="18" rx="4.5" fill="{bg}" stroke="{border}" stroke-width="0.9"/>{crown_px}<rect x="1" y="5" width="3" height="2" fill="{wing}" opacity="0.9"/><rect x="12" y="5" width="3" height="2" fill="{wing}" opacity="0.9"/><rect x="5" y="4" width="6" height="1" fill="#18181B"/><rect x="4" y="5" width="8" height="7" fill="#18181B"/><rect x="5" y="12" width="6" height="1" fill="#18181B"/><rect x="5" y="5" width="6" height="2" fill="#FCD34D"/><rect x="4" y="6" width="8" height="2" fill="#FBBF24"/><rect x="4" y="8" width="8" height="1" fill="#272017"/><rect x="4" y="9" width="8" height="1" fill="#F59E0B"/><rect x="4" y="10" width="8" height="1" fill="#272017"/><rect x="5" y="11" width="6" height="1" fill="#F59E0B"/><rect x="5" y="6" width="1" height="2" fill="#111114"/><rect x="10" y="6" width="1" height="2" fill="#111114"/></g>"##
    )
}

/// Generate a self-contained static HTML snapshot styled after Antigravity's obsidian & bee Swarm UI,
/// conforming to T3 Code `html_render` rules (no outer background/card/banner, fluid width, CSS vars).
pub fn render_inline_html(snap: &SwarmSnapshot) -> String {
    let mut member_positions: Vec<(&str, &str, MemberRole, MemberState, f64, f64, f64)> = Vec::new();
    let non_coord_count = snap
        .members
        .iter()
        .filter(|m| m.role != MemberRole::Coordinator)
        .count()
        .max(1);
    let mut non_coord_idx = 0usize;
    for m in &snap.members {
        let w = (54.0 + m.name.len() as f64 * 7.2).clamp(104.0, 176.0);
        let (x, y) = if m.role == MemberRole::Coordinator {
            (300.0, 48.0)
        } else {
            let t = if non_coord_count == 1 {
                0.5
            } else {
                non_coord_idx as f64 / (non_coord_count - 1) as f64
            };
            let px = 110.0 + t * 380.0;
            let py = if non_coord_count >= 3 && non_coord_idx == non_coord_count / 2 {
                182.0
            } else {
                138.0
            };
            non_coord_idx += 1;
            (px, py)
        };
        member_positions.push((&m.member_id, &m.name, m.role, m.state, x, y, w));
    }

    let mut edges: std::collections::BTreeMap<(&str, &str), usize> = std::collections::BTreeMap::new();
    for p in &snap.posts {
        let Some(from) = p.author_member_id.as_deref() else {
            continue;
        };
        for to in &p.resolved_member_ids {
            *edges.entry((from, to.as_str())).or_insert(0) += 1;
        }
    }

    let mut svg_edges = String::new();
    for ((from, to), w) in &edges {
        let Some(a) = member_positions.iter().find(|p| p.0 == *from) else { continue };
        let Some(b) = member_positions.iter().find(|p| p.0 == *to) else { continue };
        let stroke_w = (1.2 + (*w as f64).min(6.0) * 0.48).min(3.8);
        let mx = (a.4 + b.4) / 2.0;
        let my = (a.5 + b.5) / 2.0 - 16.0;
        let _ = write!(
            svg_edges,
            r#"<path d="M {:.1} {:.1} Q {:.1} {:.1} {:.1} {:.1}" fill="none" stroke="rgba(228,228,231,0.42)" stroke-width="{stroke_w:.1}" marker-end="url(#arr)"/>"#,
            a.4, a.5, mx, my, b.4, b.5
        );
    }

    let mut svg_nodes = String::new();
    for (_, name, role, state, x, y, w) in &member_positions {
        let hw = w / 2.0;
        let dot_color = match state {
            MemberState::Active => "#34D399",
            MemberState::Waiting => "#8E8E93",
            MemberState::PausedQuota => "#FBBF24",
            MemberState::Killed => "#F87171",
        };
        let dot_fill = if *state == MemberState::Waiting { "none" } else { dot_color };
        let halo = if *role == MemberRole::Coordinator {
            format!(
                r#"<rect x="{:.1}" y="-21" width="{:.1}" height="42" rx="21" fill="none" stroke="rgba(245,184,46,0.55)" stroke-width="1" stroke-dasharray="3 3"/>"#,
                -hw - 4.0,
                w + 8.0
            )
        } else {
            String::new()
        };
        let bee = bee_svg_sprite(-hw + 8.0, -8.5, name, *role);
        let dash = if *state == MemberState::Killed { r#" stroke-dasharray="4 3""# } else { "" };
        let _ = write!(
            svg_nodes,
            r##"<g transform="translate({x:.1},{y:.1})">{halo}<rect x="{:.1}" y="-17" width="{w:.1}" height="34" rx="17" fill="#17171B" stroke="rgba(255,255,255,0.16)" stroke-width="1.1"{dash}/>{bee}<circle cx="{:.1}" cy="0" r="3" fill="{dot_fill}" stroke="{dot_color}" stroke-width="1.3"/><text x="{:.1}" y="0.5" dominant-baseline="central" font-size="11.5" font-weight="600" fill="#EDEDEF">{}</text></g>"##,
            -hw,
            -hw + 34.0,
            -hw + 43.0,
            esc(name)
        );
    }

    let pct = if snap.stats.tasks_total == 0 {
        0
    } else {
        (snap.stats.tasks_done * 100) / snap.stats.tasks_total
    };

    let mut task_rows = String::new();
    for t in &snap.tasks {
        let badge_color = match t.status {
            TaskStatus::Done => "var(--success, #34d399)",
            TaskStatus::InProgress => "var(--info, #60a5fa)",
            TaskStatus::InReview => "var(--warning, #fbbf24)",
            TaskStatus::Blocked => "var(--destructive, #f87171)",
            TaskStatus::Pending => "var(--muted-foreground, #8e8e93)",
            TaskStatus::Cancelled => "var(--muted-foreground, #636366)",
        };
        let _ = write!(
            task_rows,
            r#"<tr><td style="font-family:var(--font-mono,monospace);opacity:0.7;white-space:nowrap">{}</td><td>{}</td><td><span style="color:{badge_color};font-weight:600">{}</span></td><td style="font-family:var(--font-mono,monospace)">{}/{}</td></tr>"#,
            esc(&t.task_id),
            esc(&t.title),
            t.status.as_str(),
            t.attempt_count,
            t.max_attempts
        );
    }

    let mut post_items = String::new();
    for p in snap.posts.iter().rev().take(6).rev() {
        let snippet: String = p.body.chars().take(180).collect();
        let _ = write!(
            post_items,
            r#"<div style="padding:8px 0;border-bottom:1px solid var(--border,rgba(255,255,255,0.085))"><strong style="font-weight:650">@{}</strong> <span style="opacity:0.65;font-size:11px">[{}]</span> <span style="font-family:var(--font-mono,monospace);opacity:0.55;font-size:11px;float:right">#{}</span><div style="margin-top:3px;font-size:12.5px;opacity:0.9">{}</div></div>"#,
            esc(&p.author_label),
            p.kind.as_str(),
            p.post_seq,
            esc(&snippet)
        );
    }

    format!(
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8"/>
<meta name="viewport" content="width=device-width,initial-scale=1"/>
<style>
  body {{ margin:0; font-family:var(--font-sans,system-ui,sans-serif); color:var(--foreground,#ededef); font-size:13px; }}
  .grid {{ display:grid; gap:10px; }}
  .box {{ background:var(--card,#121215); border:1px solid var(--border,rgba(255,255,255,0.085)); border-radius:var(--radius,10px); padding:14px; }}
  .row {{ display:flex; flex-wrap:wrap; gap:10px; align-items:center; justify-content:space-between; }}
  .pill {{ font-size:11px; padding:2px 8px; border-radius:999px; border:1px solid var(--border,rgba(255,255,255,0.14)); color:var(--muted-foreground,#8e8e93); }}
  .bar {{ height:6px; background:var(--secondary,#222228); border-radius:999px; overflow:hidden; margin-top:8px; }}
  .bar > i {{ display:block; height:100%; background:var(--primary,#f5b82e); width:{pct}%; }}
  table {{ width:100%; border-collapse:collapse; font-size:12px; }}
  th, td {{ text-align:left; padding:6px 8px; border-bottom:1px solid var(--border,rgba(255,255,255,0.08)); }}
</style>
</head>
<body>
<div class="grid">
  <div class="box">
    <div class="row">
      <div><strong>{}</strong> <span style="font-family:var(--font-mono,monospace);opacity:0.55;font-size:11px">{}</span></div>
      <div style="display:flex;gap:6px;flex-wrap:wrap">
        <span class="pill" style="color:#34d399;border-color:rgba(52,211,153,0.35)">● {}</span>
        <span class="pill">seq #{}</span>
        <span class="pill">{}/{} active</span>
        <span class="pill">{}/{} done ({pct}%)</span>
      </div>
    </div>
    <div class="bar"><i></i></div>
  </div>
  <div class="box" style="background:#0B0B0D">
    <svg viewBox="0 0 600 225" style="width:100%;height:225px;display:block">
      <defs>
        <marker id="arr" viewBox="0 0 10 10" refX="16" refY="5" markerWidth="5.5" markerHeight="5.5" orient="auto-start-reverse">
          <path d="M 0 1 L 10 5 L 0 9 z" fill="rgba(228,228,231,0.5)"/>
        </marker>
      </defs>
      {svg_edges}
      {svg_nodes}
    </svg>
  </div>
  <div class="box" style="overflow-x:auto">
    <div style="font-weight:600;margin-bottom:6px">Tasks ({}/{})</div>
    <table><thead><tr><th>ID</th><th>Title</th><th>Status</th><th>Attempts</th></tr></thead><tbody>{}</tbody></table>
  </div>
  <div class="box">
    <div style="font-weight:600;margin-bottom:4px">Recent Board Posts (total {})</div>
    {}
  </div>
</div>
</body>
</html>"#,
        esc(&snap.swarm.title),
        esc(&snap.swarm.swarm_id),
        snap.swarm.status.as_str(),
        snap.latest_event_seq,
        snap.stats.members_active,
        snap.stats.members_total,
        snap.stats.tasks_done,
        snap.stats.tasks_total,
        snap.stats.tasks_done,
        snap.stats.tasks_total,
        if task_rows.is_empty() { "<tr><td colspan=\"4\" style=\"opacity:0.65\">No tasks yet</td></tr>" } else { &task_rows },
        snap.stats.posts_total,
        if post_items.is_empty() { "<div style=\"opacity:0.65\">No posts yet</div>" } else { &post_items },
    )
}
