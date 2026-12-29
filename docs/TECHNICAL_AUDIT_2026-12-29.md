# Technical audit — December 29, 2026

Three independent Codex reviewers inspected core Rust, server/CLI and UI. Original findings were recorded in local swarm `swm_0svkbe5fgb6r`. All ten findings below were subsequently repaired through swarm `swm_0svl0njh5tb5`; the table preserves the original findings and source references for traceability.

## Remediation

| Original finding | Implemented correction and regression evidence |
| --- | --- |
| Stale swarm selection | Selection generations and captured transports guard snapshot responses, subscriptions and asynchronous control/approval reconciliation. `ui/tests/store-concurrency.test.ts` covers late selection and obsolete bootstrap callbacks. |
| Missing WebSocket Origin validation | Browser Origin must match the request authority, bound port and loopback host. Native clients without Origin retain the existing loopback trust policy. Origin boundary unit tests and integration rejection/acceptance checks added. |
| Truncated WebSocket history | Catch-up/lag recovery page through a captured high-water mark, deduplicate queued broadcasts and repair sequence gaps. Integration regression checks 5,001 posts and subsequent live delivery. |
| Dependency bypass | Every new transition into in-progress checks unfinished dependencies inside the write transaction, including ordinary updates and control actions. Lifecycle regression expanded. |
| Duplicate factory gates | Atomic initialization and nonempty unique keys; schema v4 enforces uniqueness. Legacy duplicate/blank rows are archived, approvals revoked on reconciled gates, and strongest human requirement retained. Collision-safe generated keys and concurrent initialization have regressions. |
| Reversed gate refresh responses | Only the latest bundle request for the current selection can commit data, errors or loading state. Deferred-request regression added. |
| Current gates mixed with replay | Overview hides current gate/artifact/proof data in replay. Factory explicitly labels its data as current. Replay regression added. |
| Failed MCP query becomes absent gate | Required gate-list errors and invalid/null payloads reject as unavailable. MCP fixtures and malformed-response regressions added. |
| Modal keyboard focus | Layout effect moves focus inside, contains Tab/Shift+Tab and escaped focus, and restores the connected opener after close. UI regression verifies these behaviors. |
| External gate changes stay stale | Web Overview/Factory refresh every 15 seconds while visible and live, skip overlapping requests and clean up on transport replacement/disposal. MCP tools are never polled. Fake-timer lifecycle regressions added. |

Combined source validation passed: `cargo test --workspace` (101 tests: 68 core, 19 server unit, 4 server integration, 10 CLI), UI `pnpm test` (54 tests), TypeScript checking and both UI builds. Cross-review additionally caught and fixed an unnamed-stage migration key collision and an obsolete-bootstrap error callback.

Gate state remains a snapshot between bounded refreshes. The WebSocket integration test covers paginated reconnect and subsequent live delivery; it does not force broadcast-buffer lag under load. A consistent live SQLite backup was created before schema v4 deployment. Reconciled legacy gates require review again; originals are retained in `stage_gate_reconciliation_archive`.

Live deployment verified on port 4731: health HTTP 200, schema version 4, zero foreign-key violations, external Origin WebSocket rejected with 403 and matching daemon Origin accepted with 101. A disposable live swarm (`swm_0svlg7i2oaon`) confirmed that a pending readiness gate rejects a start, ordinary updates without `expected_status` reject unfinished dependencies, the dependent task starts after prerequisite completion, and duplicate custom stage keys are rejected. The fixture was completed afterward. Release build and installation succeeded.

## Original findings

| Severity | Finding | Source | Recommended correction |
| --- | --- | --- | --- |
| 🔴 High | A late swarm-selection response can replace the newly selected swarm and attach the old subscription. | `ui/src/state/store.ts:252` | Capture transport and selection generation; reject stale responses and callbacks. |
| 🔴 High | WebSocket upgrade does not validate the initiating browser Origin. | `crates/t3-swarm-server/src/http/ws.rs:24` | Validate allowed Origin before upgrade and define native-client policy. |
| 🟡 Medium | WebSocket catch-up and lag recovery read only one page of 5,000 events. | `crates/t3-swarm-server/src/http/ws.rs:43` | Page until the captured latest sequence, then deduplicate broadcasts. |
| 🟡 Medium | Task dependency enforcement only runs when `expected_status` is explicitly pending. | `crates/t3-swarm-core/src/db/repo.rs:2267` | Check dependencies on every transition into in-progress. |
| 🟡 Medium | Duplicate custom stage keys and concurrent factory initialization can create ambiguous gates. | `crates/t3-swarm-core/src/db/v2_repo.rs:1512` | Validate unique stage keys, check within the write transaction, enforce storage uniqueness. |
| 🟡 Medium | Older parallel v2 refreshes can overwrite newer gate data. | `ui/src/state/store.ts:391` | Commit only the latest request generation. |
| 🟡 Medium | Historical task state can be shown beside current gate data during replay. | `ui/src/app.tsx:288` | Label current bundle separately or hide it during replay. |
| 🟡 Medium | MCP gate-list failures become an empty gate list. | `ui/src/transport/mcp-app-transport.ts:341` | Propagate required gate-query failure as unavailable. |
| 🟡 Medium | Screenshot modal lacks focus placement, containment and restoration. | `ui/src/components/Overview/OverviewTab.tsx:1000` | Use native modal dialog behavior or complete focus management. |
| 🟡 Medium | External gate decisions do not automatically refresh the v2 bundle. | `ui/src/state/store.ts:269` | Add explicit change notifications or bounded refresh; document snapshot behavior meanwhile. |

## Original audit validation and limits (before remediation)

- UI suite: 43/43 tests passed across seven files.
- Server integration suite: 3/3 passed from a fresh test invocation.
- CLI suite: 10/10 passed from a fresh test invocation.
- Core: 66/66 passed using the existing compiled test executable. The fresh Cargo invocation waited on the shared build lock and was cancelled. This result does not establish a fresh core rebuild.
- Findings are source-confirmed. Existing tests do not cover several reported races, external WebSocket origins or catch-up beyond 5,000 events. No exploit was exercised.

The font stacks were compared directly with the installed T3 Code desktop client CSS. Dashboard sans and monospace stacks now match that installed version; shared sans text uses normal letter spacing. OS font availability can affect the final fallback.
