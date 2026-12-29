# Live dashboard screenshot tour

Captured on December 29, 2026 from the installed local daemon through T3 Code Preview. Desktop viewport: 1280×1000 CSS pixels. PNG resolution may be higher due to display scaling. These are persisted local swarm records; `Live` indicates the connection, not that historical tasks are currently executing. Numeric proof/test claims visible inside historical records are those records' text, not new verification by this screenshot session.

The [User Guide](./USER_GUIDE.md#4-visual-tour-of-the-t3-code-dashboard) covers the primary tabs. The gallery below covers their additional views and controls. The [technical audit](./TECHNICAL_AUDIT_2026-12-29.md) records the original defects, subsequent repairs and verification limits.

## Readiness passed

Use Refresh gate status after external decisions. Passed readiness permits new starts subject to task dependencies.

![Readiness passed captured from the live local daemon](./images/09-readiness-passed.png)

## Pending readiness, human approval and timeline

Documentation demonstration gates were added after audit tasks finished. They do not imply that the audit tasks passed a readiness review. The human gate was displayed without approving it.

![Pending readiness, human approval and timeline captured from the live local daemon](./images/19-readiness-pending-human-gate.png)

## Task checklist

Inspect task statuses, ownership, attempts and result summaries. Open a task to see its status control.

![Task checklist captured from the live local daemon](./images/15-task-checklist.png)

## Kanban

Use the status columns to compare pending, running, review and finished work.

![Kanban captured from the live local daemon](./images/10-task-kanban.png)

## Dependency DAG

Read task ordering and prerequisite edges. This historical swarm has completed tasks.

![Dependency DAG captured from the live local daemon](./images/11-task-dag.png)

## Graph replay

Step back from Live to inspect historical member and message topology. Overview hides gate and artifact data during replay. Factory labels its data as current.

![Graph replay captured from the live local daemon](./images/16-graph-replay.png)

![Overview in replay showing the message that explains why gate data is hidden](./images/24-overview-replay.png)

![Factory in replay labeling telemetry and gate data as current](./images/25-factory-replay.png)

## Software Factory

The delivery pipeline shows stage order, gate status, evidence and the tasks assigned to each stage. **Open Stage Gates** moves focus to the gate list in Overview. Select a task to open it in the checklist. Operations metrics follow the pipeline.

![Software Factory on the live daemon showing eight gates and six staged tasks](./images/26-factory-delivery-pipeline.png)

![Factory pipeline at a narrow 390 CSS pixel viewport showing pending human approval](./images/27-factory-narrow.png)

## Host resource planning

Read measured RAM pressure, recommended slots and environment caps. Resource recommendations guide Coordinator dispatch; they do not launch agents.

![Host resource planning captured from the live local daemon](./images/12-host-resources.png)

## Memory and skills

Search durable lessons and specialist profiles. Apply the tier filter to memory results.

![Memory and skills captured from the live local daemon](./images/13-memory-skills.png)

## Skills query

Search the catalog with an architecture query. Results depend on the installed catalog.

![Skills query captured from the live local daemon](./images/21-skills-search.png)

## Quota and failover

Inspect recorded provider availability and fallback state. Empty results mean no records were present.

![Quota and failover captured from the live local daemon](./images/14-quota-routing.png)

## Screenshot zoom

Open a screenshot artifact and use Prev/Next when available. Tab and Shift+Tab cycle through the dialog controls. Escape closes the dialog and returns keyboard focus to the thumbnail. The image inside the dialog is an earlier live capture.

![Screenshot zoom captured from the live local daemon](./images/20-screenshot-zoom.png)

## Light theme

The same Party Mode review data in the dashboard's light palette.

![Light theme captured from the live local daemon](./images/17-board-light.png)

## Swarm switcher

Choose the correct swarm by full title, lifecycle status and progress. Long titles wrap; lifecycle actions were not invoked for screenshots.

![Swarm switcher captured from the live local daemon](./images/22-swarm-switcher.png)

At a 390 × 844 CSS-pixel viewport, long titles wrap and all 14 options fit within the menu horizontally. Scroll vertically to reach additional swarms.

![Swarm switcher at 390 CSS pixels with full titles and status badges](./images/23-switcher-narrow.png)

## Coverage limits

The latest live check covered the swarm switcher at 390 CSS pixels, pending and passed readiness, automatic refresh in visible Overview, replay in Graph, Overview and Factory, and keyboard navigation in the screenshot dialog. The narrow capture uses T3 Preview with a reduced viewport. UI tests cover loading and unavailable states. The screenshot of the human gate shows the approval control before any approval was submitted. See the User Guide for CLI and MCP workflows.
