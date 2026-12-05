# Build phases P0 to P10

Read [the active implementation plan](implementation.md) first. Its stage numbers describe the audit work order. The P-numbers here remain the product phases. Keep the normal gates except for the specific timing decisions below.

Ordered by dependency, not by date. A phase starts only when the one before it has passed its exit gate. Each phase has a task file `plan/Pn.tasks.json`.

Task status is one of `todo`, `claimed`, `blocked`, `done`. Only CI sets `passes`.

| Phase | Name | Tasks | Exit gate |
| --- | --- | --- | --- |
| P0 | Foundation | 17 | Apply the adjusted gate below. Provider login has its own P0-16 gate. P0-17 tracks the local workspace contract. |
| P1 | Trust core | 9 | audit chain verifier passes; log-redaction test finds no secret; every method rejects without role, scope or plan. |
| P2 | Ingest and quarantine | 9 | forged and replayed webhooks rejected; injection corpus produces no instruction-bearing output. |
| P3 | Brain core | 12 | replaying the event log gives identical state roots; extraction eval at its threshold (F1 0.85). |
| P4 | Local node, sync and retrieval | 10 | tampered replica detected and repaired; revoked scope deleted and keys stop; retrieval eval at its threshold (recall@10 0.90). |
| P5 | Harness | 14 | harness eval suite at its pass^k bar; budget and loop kill tests pass. |
| P6 | Plugins | 8 | every standard plugin passes its smoke test; a changed tool definition is blocked until re-approved. |
| P7 | Work and approvals | 5 | sign-off race test passes; tainted run cannot make an external write without approval. |
| P8 | Brain intelligence | 7 | brain eval suite at its thresholds; briefs refresh on new deltas. |
| P9 | Ambient agents | 4 | silence eval and proposal eval at their thresholds (60% useful, silent in 95%). |
| P10 | Production hardening | 7 | the restore drill rebuilds the VPS and replicas match roots; security evals pass; all prior gates still green.

## Approved timing changes · 5 December 2026

- P2 retains webhook replay, adapter and quarantine checks. Record an explicit exception only for production subscriptions and polling in P2-04 and P2-05. Close it at Stage 8 through P6-04 once P6 connections and dispatch are available. Keep this outstanding in release checks.
- P1-08 retains request tracing and redaction. P10-03 owns OTLP export, collector integration, dashboards and alerts.
- See [the implementation checklist](implementation.md) for the GitHub replay decision, release sign-in checks, provider tests and pending replica licence review. No gate is certified by these changes.

## Platform gates

Everywhere a gate names platforms it means Windows 11 x64 and Linux x64 (README: Platforms and packaging). macOS comes after v0.

## P0 exit gate, as adjusted on 26 Nov 2026

The original gate asks that sign-in works on both platforms. OAuth providers were deferred (P0-16), so P0 closes on: row-level security isolation tests green against real Postgres; the installed app starts its bundled node and shows the sign-in screen on Windows 11 and Linux; `just check` green on the Linux and Windows CI runners. Sign-in itself becomes the exit gate of P0-16.
