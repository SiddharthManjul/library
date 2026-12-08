# Library IDE implementation plan

Approved direction · 5 December 2026 · Active until the handoff below

**Start here.** Stage 0 is complete. Stage 1.1, Stage 1.2 and Windows stabilization were committed locally as `f552c2d`, `2031352` and `63c6801`. R1 was committed locally as `a342dcb`. R2 covers server revocation handling. See [progress](progress.md) for local test results. Further implementation and Git writes require separate approval.

## How to use this file

This file coordinates the six approved decisions below. Keep the founder's local `BUILD_GUIDE.md` unchanged. Use its requirements, tests and phase order for everything else. The explicit exceptions below apply only to their named work. A stage number here is an execution step from the audit. A P-number identifies an existing product phase. In particular, **Stage 8 uses P6, not P8**.

1. Read this file, [phase gates](phases.md), the latest [progress entry](progress.md) and the relevant task records. In the founder's checkout, consult the private build guide for dependencies. Never add the guide, private design sources, credentials or backups to Git.
2. Read-only inspection is allowed. Before changing anything, give the founder the exact scope, files, risks and checks. Wait for explicit approval for that batch. The decisions below settle direction. They do not authorize unrelated changes or later stages. Stop if scope changes.
3. Work on the first ready item. If it needs a guide task, identify that task, explain the dependency and include only the necessary prerequisite in the approval request. Use its existing task ID and acceptance tests. Independent checks can proceed while a decision is pending.
4. After approved work, record evidence in [progress.md](progress.md), including files, tests, skips, remaining risks and the next action. Update the corresponding task and checkbox only when its criteria are met. Only CI sets `passes`. Keep local results, hosted results and founder decisions separate.
5. No push, publication, merge or remote CI trigger is authorized. Ask separately before any further Git write.

If the private guide is unavailable, use the linked task records for the work they cover. Ask the founder for any missing dependency or decision. Do not reconstruct the private guide in the repository.

## Work queue

### R1 · Reproduce revocation failures (P4-05)

- The new tests assert the required behaviour. Keep failing cases active until the corresponding fixes pass. The revocation exit gate remains open.

### R2 · Server revocation handling (P4-05)

The gateway checks current access for identity, keys, snapshots, subscriptions and outgoing sync updates. See the [R2 progress entry](progress.md#2026-12-08--r2--server-revocation-handling) for verification. Local access, cleanup and desktop fixes remain pending under P4-05.

### Open follow-up · Previously issued snapshot URLs

An S3-compatible snapshot URL issued while access was valid can still be used directly until its five-minute expiry. R2 checks permission before releasing a new URL. Immediate revocation of a previously issued URL would require a separate download design with authorization at retrieval time. Keep this item open for a product decision and an object-store integration test.

### Stage 1.2 · Programming workspace isolation

The founder approved default-off development access, Company Brain as the temporary landing view and a Rust capability enforced by the desktop. Track this contract change in P0-17 and [proposed ADR 0016](../docs/decisions/0016-development-only-programming-workspace.md).

- [x] Report availability through `node.info`. Generate the desktop method and event lists from Rust. Require the exact opt-in at development startup and keep release nodes disabled.
- [x] Reject all 15 programming calls when off. Keep membership checks, ordinary Brain calls and Stage 1.1 provider isolation independent.
- [x] Protect both Electron request paths, including folder selection and restoration. Keep saved preferences untouched when off. Discard stale access after restart.
- [x] Start on Brain by default. Preserve the shared shell, sync and Agent area. Only mount project tools and coding sessions in enabled, signed-in development windows.
- [x] Verify both modes, direct release restrictions and unpacked release behaviour on Linux and native Windows.
- [x] Resolve the three pre-existing Windows failures separately. See the progress log for the reproduction and local checks.
- [ ] Confirm hosted checks when a remote run is authorized.

Keep the existing editor and provider code. Stage 1.3 covers measured coding permissions, Stage 1.4 covers editor safety and Stage 1.5 covers demo sign-in. None of those is completed by hiding programming tools.

### Approved decisions across stages

| Order | Work | When it can start | Where it belongs |
| --- | --- | --- | --- |
| A | Protect the starting point | Founder verifies backup | Before Stage 1 |
| B | Remove demo access from releases | A complete | Stage 1, item 1.5 · P0-15 and P0-16 |
| C | Verify coding permissions | A complete, parallel with B if approved | Stage 1 · P3-07, P3-08 and P5-02 |
| D | Prevent duplicate GitHub events | Baseline protected, P2 ingestion available | Stage 3 · P2-02 |
| E | Connect subscriptions and polling | P6 connections and dispatcher available | Stage 8 · P2-04, P2-05 and P6-04 |
| F | Finish distribution notices and review | Review can start after A. Verify packages before release | P4-03 and P10-05 |

### A. Preserve the current work before Stage 1

- [x] Create and restore-check the founder-authorized backup, including uncommitted and untracked work.
- [x] Compare the backup inventory with the working tree and review exclusions.
- [x] Review both file groups separately, including the planning changes.
- [x] Make and verify the two approved local baseline commits. Keep private files and unrelated local changes out. No push.

The goal is a reviewable starting point. A local commit does not run hosted CI. Keep hosted checks pending until the founder separately approves a remote action.

### B. Exclude development sign-in from release builds

The packaged desktop exposes the demo form and the node accepts `session.dev_sign_in`. A server environment switch alone cannot establish the release boundary.

- [ ] Trace the renderer, preload bridge, generated method list, Rust node dispatch and server route. Check packaging on Windows and Linux. Start with `apps/desktop/src/renderer/components/SignIn.tsx`, `crates/node/src/{main,rpc,devsign}.rs` and `crates/server/src/main.rs`.
- [ ] Exclude the demo form, development handlers and demo setup from release artifacts. Keep local development explicitly opt-in. Enforce this in the binaries even if a caller bypasses the UI or sets development environment variables. Regenerate affected contracts through project tooling.
- [ ] Prove the packaged app has no demo entry, a direct release-node call cannot create a demo session and the release server cannot enable the demo route. Verify the development flow still works when explicitly enabled. Until OAuth is ready, show a truthful unavailable state.

Real company sign-in remains P0-16 with its own tests. Removing the demo path does not complete OAuth.

### C. Replace assumed provider permissions with measured evidence

The coding panel currently receives a fixed permission claim for Kiro and Grok. Inspect `crates/node/src/ide/agent.rs`, the provider drivers, the desktop session types and the CI keychain steps.

- [ ] Represent unverified, passed and failed results per provider, execution mode, CLI version and platform. Do not advertise permission support without evidence. Keep unverified or failing coding modes unavailable for work that needs those guarantees. Enforce eligibility in the node as well as the panel.
- [ ] Supply a repeatable live test for **each** signed-in coding provider. Use a disposable workspace, harmless fixtures and a controlled local target. Check that a protected action waits for the member, denial leaves the target unchanged and an approved action stays within its grant. Cover shell, outside-project access and network requests. Record unsupported cases explicitly. Never count a missing prompt as success.
- [ ] Give the founder exact commands and expected results. **The founder runs these live checks** using their own signed-in CLIs. They may consume provider usage. Record sanitized outcomes only. Recheck after changes that invalidate the result. An untested platform stays unverified.
- [x] Keep automated fake-provider tests. Both OS jobs select the exact keychain test and fail on an empty selection. Stage 1.1 is implemented locally. Native Windows and hosted checks remain pending.

Interactive permission checks and tool-free relay verification are separate. Passing either says nothing about the other. Preserve the drivers, existing restricted-mode checks and all applicable approval rules. Full standing rules, audit and task orchestration remain P5 work.

### D. Record and implement the GitHub replay rule

**Approved decision for the GitHub ADR.** GitHub signs the request body. The delivery ID is useful for retries but is outside that signature. Keep delivery-ID deduplication and also deduplicate the original authenticated body. GitHub supplies no signed delivery timestamp for the guide's five-minute check. Preserve timestamp checks on sources that provide them.

- [ ] Before the implementation, write the next available numbered decision in `docs/decisions/`. Reference P2-02 and the existing ingest decision. Preserve accepted records. Explain why arrival time cannot prove freshness, how long dedupe records last, how identical legitimate payloads are handled, and what protection is possible for historical events without original bytes. Obtain agreement on unresolved trade-offs.
- [ ] Verify the signature first. Compute a SHA-256 digest of the exact signed bytes before parsing or normalization changes them. Resolve the trusted tenant and installation. Scope the additional identity to the appropriate tenant and source installation. Exclude mutable delivery headers from it. Keep the official delivery ID for provenance.
- [ ] Enforce both identities atomically in PostgreSQL. A conflict on either must prevent a second event and downstream work, including concurrent deliveries and restarts. Review `crates/ingest/src/{verify,service,store}.rs`, migration constraints, row isolation, grants and upgrade behavior. Preserve existing rows and unrelated providers. Never log raw bodies or credentials.
- [ ] Test forged signatures, exact retries, the same signed body with a changed delivery ID, concurrent retries, distinct valid bodies and independent tenants or installations. Confirm one stored event and one processing effect for a replay. Check legitimate timestamp rejection on other sources.

A body digest detects repeats while the record is retained. It cannot establish when a previously unseen signed request was created. Record this limitation explicitly.

### E. Defer only the live P2 integration until Stage 8

**Approved P2 gate exception.** In Stage 3 keep the adapter, subscription, renewal, polling, cursor, dedupe and quarantine checks. Defer only running real subscription and polling calls through production connections and the dispatcher. Record the open exception in gate evidence. Do not report full integration or manually set a CI pass.

- [ ] At Stage 3 review, verify the remaining P2 checks, including D. Record their actual results and name the outstanding integration. This exception cannot excuse any other failing check.
- [ ] At Stage 8, complete P6-01 connections and P6-04 dispatcher capabilities needed by ingest. Respect registry and review dependencies. Keep plugin calls inside the dispatcher. Use the existing caller and stream interfaces. Wire the production subscription, renewal and polling loops into server startup.
- [ ] Demonstrate subscribe, delivery, fallback polling, renewal, restart from cursor, recovery and unsubscribe through actual dispatch. Verify scope isolation, duplicate handling and safe error reporting. Re-run relevant P2 and P6 tests, record evidence and close the exception explicitly.

Do not create a circular dependency that blocks all of P2 on P6. Event catch-up after listener downtime, ordinary webhook handling and relay processing retain their existing places.

**Stage 10 allocation.** Preserve tracing, redaction and request IDs in P1-08. OTLP export, collector integration, dashboards and operational alerts belong to P10-03. Verify end-to-end trace delivery and an alert in Stage 10. Moving export does not remove the earlier logging and tracing obligations.

### F. Keep the replica decision pending and complete notices

Keep the existing embedded SurrealDB implementation during review. [ADR 0015](../docs/decisions/0015-replica-on-surrealdb-with-sealed-records.md) remains proposed. The founder has not approved the licence. The preliminary assessment of embedded use is not legal clearance.

- [ ] Identify the exact locked packages and versions. Check their distributed licence files, additional use grant, change terms and redistribution obligations against the intended desktop distribution. Flag uncertainty for the founder.
- [ ] Include applicable copyright and complete licence text in `THIRD_PARTY_NOTICES.md` or accompanying packaged notices referenced there. Preserve other notices. Verify the notices are accessible in installed Windows and Linux artifacts.
- [ ] Present the evidence to the founder. Record their explicit decision separately. Do not mark ADR 0015 accepted or distribute on the strength of this plan. If approval is withheld, bring alternatives back for a decision.

## Returning to the build guide

Do not wait for Stage 8 or Stage 10 before doing prerequisite work. After each approved batch, continue at the earliest unfinished applicable guide task. Use this file when a dependency or one of the six decisions applies. All other guide work keeps its existing order and approval requirements.

### Where the two plans meet

- **Stages 0–2.** Protect the baseline, then review release sign-in, provider permissions, CI selection and editor risks. Keep documentation repair, development tooling and hosted verification visible. Never rewrite accepted decisions. Propose corrections separately.
- **Stage 3.** Resume P0–P2, including the distinct OAuth task, audit publication, webhook replay protection and recovery of events missed during downtime. Only the named integration and export work moves later.
- **Stages 4–6.** Use provider evidence from C when defining common runner capabilities. Follow P3 and P4 for relay, company-model execution, sync, revocation, retrieval and evaluation. Prove a fresh event reaches a second device through normal startup. An unavailable plugin dispatcher need not block an already supported inbound webhook.
- **Stages 7–9.** Continue P5 shared agent work, P6 connections and dispatch, P7 approvals, then P8 and P9 intelligence. Return to E as soon as its P6 prerequisites exist. Keep the approval and audit rules in effect throughout.
- **Stage 10.** Finish P10 release checks, including the moved monitoring work and F. A pending licence decision or open integration exception remains visible in release readiness.

| Checkpoint | Evidence to record in the progress log |
| --- | --- |
| Before Stage 1 | Backup confirmation, reviewed exclusions and both local commit IDs |
| After Stage 1 | Release isolation checks, per-provider evidence or explicit blocks, CI selection |
| After Stage 3 | GitHub ADR, replay tests and the narrow P2 exception |
| At Stage 8 | Live integration results and closure of the P2 exception |
| Before distribution | Founder licence decision, packaged notices, Stage 10 export and alert evidence |

Once the immediately actionable items are complete, return to `BUILD_GUIDE.md` for the remaining implementation. Revisit this file only for outstanding decisions or dependencies at the checkpoints above. When all six items and deferred obligations are resolved, record the last completed task, remaining blockers and next guide task. Mark this file complete and retire the temporary entry links in the same approved handoff. Preserve it as history.
