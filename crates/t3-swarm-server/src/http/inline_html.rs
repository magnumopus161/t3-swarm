use std::fmt::Write;

use t3_swarm_core::{MemberRole, MemberState, SwarmSnapshot, TaskStatus};

fn esc(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Generate a self-contained static HTML snapshot conforming to T3 Code `html_render` rules:
/// no outer background color, no outer card/border/banner title, fluid width, CSS theme vars.
pub fn render_inline_html(snap: &SwarmSnapshot) -> String {
    let mut member_positions: Vec<(&str, &str, MemberRole, MemberState, f64, f64)> = Vec::new();
    let count = snap.members.len().max(1);
    let cx = 300.0;
    let cy = 110.0;
    for (idx, m) in snap.members.iter().enumerate() {
        let (x, y) = if m.role == MemberRole::Coordinator {
            (cx, cy)
        } else {
            let angle = (idx as f64 / count as f64) * std::f64::consts::TAU - std::f64::consts::FRAC_PI_2;
            (cx + 185.0 * angle.cos(), cy + 78.0 * angle.sin())
        };
        member_positions.push((&m.member_id, &m.name, m.role, m.state, x, y));
    }

    // Aggregate directed edges from posts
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
        let stroke_w = (1.2 + (*w as f64).min(6.0) * 0.5).min(4.2);
        let mx = (a.4 + b.4) / 2.0;
        let my = (a.5 + b.5) / 2.0 - 12.0;
        let _ = write!(
            svg_edges,
            r#"<path d="M {:.1} {:.1} Q {:.1} {:.1} {:.1} {:.1}" fill="none" stroke="var(--chart-1, #6366f1)" stroke-opacity="0.65" stroke-width="{stroke_w:.1}" marker-end="url(#arr)"/>"#,
            a.4, a.5, mx, my, b.4, b.5
        );
    }

    let mut svg_nodes = String::new();
    for (_, name, role, state, x, y) in &member_positions {
        let fill = match role {
            MemberRole::Coordinator => "var(--chart-1, #6366f1)",
            MemberRole::Worker => "var(--chart-2, #0ea5e9)",
            MemberRole::Verifier => "var(--chart-3, #10b981)",
            MemberRole::Monitor => "var(--chart-4, #f59e0b)",
        };
        let stroke = match state {
            MemberState::Active => "var(--success, #22c55e)",
            MemberState::Waiting => "var(--border, #64748b)",
            MemberState::PausedQuota => "var(--warning, #f59e0b)",
            MemberState::Killed => "var(--destructive, #ef4444)",
        };
        let dash = if *state == MemberState::Killed { r#" stroke-dasharray="3 2""# } else { "" };
        let _ = write!(
            svg_nodes,
            r#"<g transform="translate({x:.1},{y:.1})"><circle r="16" fill="var(--card, #1e293b)" stroke="{stroke}" stroke-width="2.5"{dash}/><circle r="6" fill="{fill}"/><text y="28" text-anchor="middle" font-size="11" fill="var(--foreground, currentColor)">{}</text></g>"#,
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
            TaskStatus::Done => "var(--success, #22c55e)",
            TaskStatus::InProgress => "var(--info, #0ea5e9)",
            TaskStatus::InReview => "var(--chart-4, #f59e0b)",
            TaskStatus::Blocked => "var(--destructive, #ef4444)",
            TaskStatus::Pending => "var(--muted-foreground, #94a3b8)",
            TaskStatus::Cancelled => "var(--muted-foreground, #64748b)",
        };
        let _ = write!(
            task_rows,
            r#"<tr><td style="font-family:var(--font-mono,monospace);white-space:nowrap">{}</td><td>{}</td><td><span style="color:{badge_color};font-weight:600">{}</span></td><td>{}/{}</td></tr>"#,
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
            r#"<div style="padding:8px 0;border-bottom:1px solid var(--border,#334155)"><span style="font-family:var(--font-mono,monospace);opacity:0.75">#{}</span> <strong>@{}</strong> <span style="opacity:0.7;font-size:12px">[{}]</span><div style="margin-top:2px;font-size:13px">{}</div></div>"#,
            p.post_seq,
            esc(&p.author_label),
            p.kind.as_str(),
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
  body {{ margin:0; font-family:var(--font-sans,system-ui,sans-serif); color:var(--foreground,#e2e8f0); font-size:13px; }}
  .grid {{ display:grid; gap:12px; }}
  .box {{ background:var(--card,rgba(128,128,128,0.08)); border:1px solid var(--border,rgba(128,128,128,0.22)); border-radius:var(--radius,10px); padding:16px; }}
  .row {{ display:flex; flex-wrap:wrap; gap:10px; align-items:center; justify-content:space-between; }}
  .pill {{ font-size:11px; padding:2px 8px; border-radius:999px; border:1px solid var(--border,rgba(128,128,128,0.3)); }}
  .bar {{ height:8px; background:var(--muted,rgba(128,128,128,0.2)); border-radius:999px; overflow:hidden; margin-top:8px; }}
  .bar > i {{ display:block; height:100%; background:var(--primary,#6366f1); width:{pct}%; }}
  table {{ width:100%; border-collapse:collapse; font-size:12px; }}
  th, td {{ text-align:left; padding:6px 8px; border-bottom:1px solid var(--border,rgba(128,128,128,0.18)); }}
</style>
</head>
<body>
<div class="grid">
  <div class="box">
    <div class="row">
      <div><strong>{}</strong> <span style="font-family:var(--font-mono,monospace);opacity:0.65">{}</span></div>
      <div style="display:flex;gap:6px;flex-wrap:wrap">
        <span class="pill">{}</span>
        <span class="pill">seq #{}</span>
        <span class="pill">{}/{} active</span>
        <span class="pill">{} done / {} tasks ({pct}%)</span>
      </div>
    </div>
    <div class="bar"><i></i></div>
  </div>
  <div class="box">
    <svg viewBox="0 0 600 220" style="width:100%;height:220px;display:block">
      <defs>
        <marker id="arr" viewBox="0 0 10 10" refX="20" refY="5" markerWidth="6" markerHeight="6" orient="auto-start-reverse">
          <path d="M 0 0 L 10 5 L 0 10 z" fill="var(--chart-1, #6366f1)"/>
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
