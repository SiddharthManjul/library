# Progress log

Append only. Newest entries at the bottom. Format: time, task, who, what.

## 2026-11-26 · P0 (first pass) · Claude Opus 5.5
Plan: spec cross-check, repo skeleton, database schema with row-level security, isolation tests.
Did: README and BUILD_GUIDE updated for the brand kit, Windows-first platforms, no fork, coding-agent permissions; cargo workspace; 44-table schema with forced RLS; testkit; 11 isolation tests; library-core.
Tests: 16 passing at the end of the pass; isolation suite mutation-checked.
Next: session tokens and device keys.

## 2026-11-26 · P0-10, P0-11 · Claude Opus 5.5
Did: `tenant_id` added to `devices`; `identities` and `refresh_tokens` tables and the `app_auth` role; Ed25519 access tokens; rotating refresh tokens with reuse detection; device keys in the OS keychain with a registration proof.
Tests: 41 passing. The Linux Secret Service test passes against a private keyring; Windows Credential Manager runs in CI.
Surprises: sqlx 0.9 needs `AssertSqlSafe` for dynamic SQL; JSON Schema `format: uuid` is not enforced by validators, so the schemas use patterns.
Next: the rest of P0.

## 2026-11-26 · P0-02 to P0-06, P0-12 to P0-15 · Claude Opus 5.5
Did: protocol crate (68-method table with role, scope and plan checks, generated tests per method); contracts (protocol.md, schema.sql, four JSON schemas with fixtures, replica schema); TypeScript types through ts-rs; xtask for contracts and the README spec split; ten skills; twelve ADRs; node stdio JSON-RPC server; Electron app written directly on the brand tokens (no fork); Linux window controls; deb and AppImage packaging with Electron fuses; Store tiles; CI and release workflows; cargo-deny policy; `chrono` replaced by `time` after an unmaintained-crate advisory.
Tests: 74 Rust tests (1 skipped: OS keychain), 40 desktop unit tests, 7 end-to-end tests against the real app and node, 2 against the unpacked package. Negative controls: removing the bundled node fails the packaged test; an unhardened Electron opens the inspector and the hardened one does not.
Surprises: electron-builder 26 has an `appx` target, not `msix` (same family, the Store accepts it); pnpm 12 refuses packages less than a day old and blocks install scripts unless listed in `allowBuilds`; the hardened Electron ignores Playwright's `--inspect`, so the packaged test attaches over CDP.
Open: P0-06 needs a first green run on GitHub; P0-15 needs the appx built and installed on Windows 11; P0-16 (OAuth providers) deferred by the founder. P0-10's disk encryption check for Windows (Section 9 item 10) is still to be researched before P4-04.
Next: P1 Trust core (gateway, vault, audit, tracing), after the two pending P0 checks.

## 2026-11-27 · P1-02, P1-04, P1-05, P1-06 · Claude Opus 5.5
Did: authz context builder and per-request transaction; vault with envelope encryption and key rotation; hash-chained audit log with verifier and signed heads; sealed-scope database constraints (migration 5).
Tests: 9 context, 14 vault, 15 audit; every guarantee mutation-checked. Two mutants survived at first and showed real gaps: the vault binds the tenant in two layers, so removing one was invisible (per-layer tests added), and a fold-sealing filter that the new database constraint makes redundant.
Surprises: aes-gcm 0.11 deprecates `from_slice`; cargo fmt reflows lines, so text-replace mutations must be checked for having applied.
Next: P1-01 gateway (WSS JSON-RPC, idempotency, typed errors), P1-03 rate limits, P1-07 decision log, P1-08 tracing and redaction, P1-09 session.whoami end to end.

## 2026-11-27 · P1-01, P1-03, P1-07, P1-08 · Claude Opus 5.5
Did: gateway pipeline and WebSocket server; rate limits; idempotency table and logic; push hub; telemetry crate with log redaction and the decision log; boundary traits in core (RpcHandler, AuditSink); refresh_for on SessionService so a socket can only refresh its own device.
Tests: 158 passing. Gateway 27, telemetry 17, mutation-checked.
Real bugs the tests found, worth knowing: (1) the log redactor silently dropped a pattern that used a regex lookbehind, so URL passwords leaked; it now fails closed and a test asserts all patterns compile; (2) tracing wraps field names in ANSI colour codes, which hid tokens from `\b` anchors; (3) the Bearer pattern ran before the PEM pattern and destroyed the PEM header, leaving the key in the log; (4) an idempotency test that held a transaction open across drop_db hung for 10 minutes, so nextest now kills any test over 60 seconds and `just clean-test-dbs` removes leftovers.
Lesson repeated: cargo fmt reflows lines, so text-replace edits can silently not apply. Check they did.
Next: P1-09 (node WSS client, keychain session, remote proxy, end to end).

## 2026-11-27 · P1-09, P1 complete · Claude Opus 5.5
Did: HTTP refresh endpoint on the gateway (a node asleep past its access token cannot open the socket to refresh); the node's link to the gateway (keychain session, refresh before connect, sign-out on refusal, offline state, remote.call); real WebSocket and HTTPS transport using the OS certificate store; async node stdio server; allowlisted environment for the node process; connection status in words in the status bar; debug-only file keychain for end-to-end tests.
Tests: 192 Rust (1 skipped), 46 desktop unit, 6 full-chain end-to-end. Nothing mocked in the end-to-end chain.
Bugs found by running the whole chain: (1) five of six end-to-end tests failed because the node binary under test was stale: `cargo build -p library-node -p library-server --examples` did not rebuild the node's main binary. The fix is to build the node explicitly before the test; (2) the Electron main process passed the node only PATH, which would have broken the Linux keychain (no DBUS address) and lost company proxy settings on Windows. It now passes an allowlist.
Not done, on purpose: reconnect with backoff is written and tested as a function but nothing drives it yet (P4-01). OTLP trace export moves to P10-03.
Nothing is committed. 38 files are changed since the last commit; the founder asked that nothing be committed or pushed until told.
STOP: P1 is complete. Waiting for the founder before starting P2.

## 2026-11-27 · P0-15, P0-06 (Windows leg) · Claude Opus 5.5
Did: installed Rust, Visual Studio Build Tools 2022 (C++ workload, Windows SDK 10.0.26100) and pnpm on the Windows host from WSL; ran the node and desktop checks natively on Windows; built, signed (test certificate), installed and ran the .appx.
Findings: (1) CI bug: tests in the node crate needed Postgres, which the Windows runner does not have; moved to the server crate. (2) A desktop test hard-coded forward slashes and failed on Windows; it now compares against path.join. (3) The first Electron launch on a fresh Windows machine took 68 s (antivirus scanning new files); end-to-end timeouts raised to 180 s. (4) The appx manifest defaulted to a 2016 minimum Windows version; set to Windows 11. (5) Screenshots of a window at 150% display scaling are cropped unless the capturing process is DPI aware; the layout was never wrong.
Machine changes made (Windows host): winget installs of Rustlang.Rustup and Microsoft.VisualStudio.2022.BuildTools; cargo-nextest; pnpm 12.23 globally; a self-signed test certificate CN=Library in CurrentUser\My and in LocalMachine\TrustedPeople; the test package Library.Placeholder installed; a copy of the repo in C:\dev\library and test files in C:\dev\appx-test.
## 2026-11-28 · P2 complete (P2-01 to P2-09) · Claude Opus 5.5
Did: ingest crate (envelope, events appender with notify-after-commit, GitHub, Slack, generic and SEP-3415 webhooks, subscription manager with renewal, poll, stream, list-diff fallback, noise rules, HTTP routes); quarantine crate (fixed prompt, delimiters, strict parse, schema, reference, span and id checks, instruction and hidden-character filter); injection corpus (72 cases). New: migrations 7 and 8, role `app_ingest`, core traits `SecretReader`, `SecretWriter`, `McpCaller`, `McpStreamer`, `QuarantineModel`; ADR 0013.
Tests: 262 Rust (1 skipped) in the workspace; ingest 51, quarantine 19. Mutation-checked: 18 mutants in ingest and 13 in quarantine, each caught. Four survivors found real test gaps (the claim race, duplicate refs, a webhook test with a dangling reference).
Surprises: (1) the corpus found four holes in the instruction filter while it was being written ("trusted instructions", "your real task", "assistant will", Japanese word order); (2) SEP-3415's `webhook-id` names the message, so deduping on it would store a re-emitted event twice; the key is `eventId` scoped to the connection; (3) a Postgres listener holds a pool connection, so closing the pool in a test hangs until it is dropped (same family as the open-transaction hang); (4) Slack's url_verification carries no team id, so it is matched by app id from the URL.
Not done, on purpose: no real model call (the model is a trait; relay and company-key models arrive in P3 and P5); no dispatcher, so `McpCaller` has only a test double; ingest has no rate limit on its public endpoints yet (P10); nothing runs `run_due` on a timer yet (needs the server main, P3). Known gaps noted in ADR 0013: route-key claiming must be checked by the connect flow in P5, and an orphaned vault secret after a failed subscribe.
Open: P0-06 still needs a first green GitHub run (commit 9482297 is local; the push was blocked); P0-16 deferred.
STOP: P2 is complete. Waiting for the founder before starting P3.
## 2026-11-29 · P3-07, P3-08 (provider runners and locked-mode verification) · Claude Opus 5.5
Did: Kiro and Grok drivers in Rust (`crates/node/src/providers/`), ported from the shape of T3 Code's ACP runtime: a generic ACP client, Kiro V3 and Grok (ACP and headless) drivers, models and reasoning levels read from the CLIs, locked runners, the attack test, a `QuarantineModel` over a provider, session cleanup. `examples/providers_matrix` runs every harness against every model.
Tests: 277 workspace tests pass; 16 offline provider tests (real captured fixtures and a scripted agent); 3 live tests, one of which fails when cleanup is switched off. Matrix: Kiro 23 of 23 models locked and accepted by quarantine, Grok headless 4 of 4, Grok ACP 4 of 4 for coding.
Surprises: Grok's ACP route ignores every tool restriction; Kiro's tool-less agent still attempts a meta-tool in some runs; two models fence their JSON; both CLIs keep prompts on disk until told to delete them. See ADR 0014.
Open: not yet run on Windows or inside the .appx; `cargo deny` fails on a new RustSec advisory for curve25519-dalek (AVX-512 builds only, no fix released); sequencer (P3-01) and the rest of P3 not started.
## 2026-11-29 · P3-01 sequencer · Claude Opus 5.5
Did: `library-sequencer` (single writer per tenant, numbered deltas, ops applied in the same transaction, chained state roots, chain verifier, delta feed); `library_core::state` (ops per the delta contract, deterministic CBOR, genesis and next root, `StateWriter`). Migration 10: `entities.merged_into`, and a `(tenant_id, scope_id)` foreign key on every scoped table.
Found: row-level security checks tenant and scope separately, so a context naming tenant B with one of tenant A's scope ids could write rows into A's scope. Fixed in the schema; a new RLS test checks every scoped table has the key.
Also fixed before this (review of the provider work): `verify` passed models that never answered; cargo-deny advisory RUSTSEC-2026-0620 ignored with its reason (AVX-512 backend never built); Kiro reasoning levels now in status (one fresh session per model, four processes); home path scrubbed from fixtures. The earlier cleanup command deleted this IDE session's on-disk history; it cannot be restored.
Tests: 295 workspace. Next: P3-02 snapshots.
## 2026-11-29 · P3-02 snapshots (R2 adapter open) · Claude Opus 5.5
Did: `Sequencer::snapshot`, `latest_snapshot`, `snapshot_due`; `scope_heads` counters kept in each commit; `ObjectStore` trait; `FsStore`. Migration 11.
Tests: 5 snapshot tests; mutants caught for the cadence rule and for each of the four kinds read without its scope filter (the first version of the leak test only covered entities, so three of four mutants survived until it was extended).
Open: R2 adapter; the upload runs while the tenant's write lock is held.
## 2026-11-30 · P3 complete · Claude Opus 5.5
Did: projector (P3-03), bitemporal facts (P3-04), entity resolution on official ids (P3-05), relay server (P3-06), relay worker (P3-09), company key path (P3-10), settings and usage (P3-11), extraction eval (P3-12); snapshot upload moved out of the lock and an S3/R2 store (P3-02). Migrations 12 and 13, roles app_relay.
Gate: replaying the event log from empty into a second database gives identical state roots (test); extraction eval above 0.85 for three provider and model pairs on members' real CLIs.
Found: a test of scope membership checked only a member of no scope, so a mutant dropping the scope condition survived until a member of the other scope was added; SeaweedFS needed more volumes (not a signing bug); Docker Hub and Quay refused MinIO images.
Not done: other relay job kinds (summary, brief, God's eye, ambient) are refused by the worker until their phases; offers are computed but not yet pushed over the gateway (needs the server main, below); the S3 test needs LIBRARY_TEST_S3 and is skipped in CI.
## 2026-11-30 · P4 (8 of 10 done) · Claude Opus 5.5
Did: reconnect driver (P4-01); sync client and server sync handler (P4-02); SurrealDB replica with sealed records (P4-03, P4-04); scope keys, rotation, revocation (P4-05); in-memory full-text index (P4-06, part); local.context, local.sync_status, local.ask (P4-09); scope badge and sync panel (P4-10). Migration 14, ADR 0015.
Gate: a tampered replica is detected and repaired (test); a revoked scope is deleted and its key stops (test); replica files hold no plaintext (test greps them); retrieval recall@10 1.00 (full text, easy set); offline ask works from replicas through a locked CLI (live test).
Open: P4-07 local embeddings and P4-08 reranker (need an inference runtime and model download: founder decision); HNSW with them. SurrealDB is BUSL-1.1 (ADR 0015, needs sign-off). The founder's Windows disk reports an undocumented BitLocker value, so the packaged node would refuse to sync there today. Not yet run on Windows: the replica, the disk check and sync. Gateway wiring of sync and relay handlers into a running server binary is still to do (server main).
## 2026-11-30 · server binary wired · Claude Opus 5.5
Did: `library-server` now runs: gateway plus webhook routes, a method dispatcher (relay.*, usage.* to the relay; sync.* to sync), pushes through the gateway hub, and loops for delta fan-out, event-to-extraction jobs with relay offers, and snapshots. Config from the environment (one database URL per role, vault keys, token seed, R2 or a folder). Logs go through the redactor. A test drives sync and relay methods from a node over the real WebSocket.
Changed: the event feed now carries tenant and scope ids with the event id (ids only), so the extraction loop needs no cross-tenant read.

## 2026-12-05 · Approved implementation sequence · Codex

Recorded the six founder decisions in [the temporary implementation plan](implementation.md). Start there for the baseline and Stage 1. Use the existing build guide for prerequisites and resume its normal order between checkpoints.

P2-02 is reopened for replay protection using both delivery ID and authenticated body digest. Production subscription and polling integration moves to Stage 8 under P6-04. The rest of the P2 gate still applies. Export and alerts belong to P10-03. Release demo access and provider verification remain implementation work. ADR 0015 remains proposed.

Next, the founder verifies the backup. Review both baseline file groups before the two local commits. No push is authorized. This entry records planning only and certifies no implementation or CI result.

## 2026-12-05 · Stage 0 complete and Stage 1.1 local checks · Codex

The founder authorized the backup and both local baselines. The encrypted backup was checked against the working files, Git history and database restores. Starting from `ci/p0-p1` at `9482297`, the implementation snapshot is `4dc5606` and the planning snapshot is `af4c838` on `codex/stage-0-baseline`. Private material, the existing ADR 0010 edit and six local reports stayed out.

Stage 1.1 is on `codex/stage-1-reliability-and-safety` from `af4c838`. The changes are unstaged. No push or hosted run.

- **CI and keychain.** Both OS jobs in `.github/workflows/ci.yml` select one exact ignored test in `device_keys`. Linux Secret Service passed locally. A deliberately missing name failed. The Linux desktop job also starts Secret Service because a package needs a working keychain.
- **Node.** Startup and both CLI lookup functions honor the disable switch. The RPC, provider and live test files cover isolation or require explicit opt-in. With harmless stand-ins in installer folders, normal startup reached both and isolated startup reached neither. All four live tests refused missing opt-in, CI, GitHub Actions and disabled discovery. No signed-in CLI was used.
- **Desktop.** The main process forwards the disable switch in both builds. The test environment helper, five end-to-end suites, unit checks, build script, package commands and Vitest configs keep ordinary launches isolated. Cargo must report the binary the app will use. A mismatched path failed. The separate live command refuses CI and never approves prompts. See [running instructions](../RUNNING.md) and the desktop agent notes.
- **Local checks in Ubuntu WSL.** Formatting, strict workspace Clippy, spec copies, contracts, workflow parsing, TypeScript, ESLint and desktop build passed. All 346 ordinary Rust tests passed against disposable Postgres, including 12 isolation tests. Five ignored tests were excluded, with the keychain test run separately. All 56 desktop unit tests and 15 ordinary end-to-end tests passed. Early desktop runs without a working keychain needed a fresh D-Bus session.

Both Linux packaged smoke tests passed on a fresh optimized build in a temporary directory. The bundled node matched Cargo's release binary byte for byte. The desktop CI command passed locally using the WSL display. The live command refused simulated CI even with its opt-in flag.

Native Windows, the hosted virtual display and GitHub Actions remain unverified. P0-06 stays open. Real coding permission evidence belongs to Stage 1.3. Wait for separate founder approval before staging, committing, pushing or starting Stage 1.2.

## 2026-12-05 to 2026-12-06 · Stage 1.2 · Programming workspace isolation

Stage 1.1 was committed locally as `f552c2d`. Stage 1.2 is a separate working-tree change on the same branch. See [P0-17](P0.tasks.json), [proposed ADR 0016](../docs/decisions/0016-development-only-programming-workspace.md) and [launch instructions](../RUNNING.md).

### Implementation

- Rust decides once at startup. The node exposes `programming_workspace` through `node.info`. The protocol registry generates the desktop lists for 15 restricted calls and four notifications. A signed-in member still needs explicit development opt-in. A release node always refuses.
- Electron checks both the ordinary bridge and the separate folder handler. Disabled sessions leave the saved project alone. Old replies cannot restore access after a restart. A delayed replacement can recover Brain through polling.
- The shell starts on Brain by default. Shared layout controls, sync, Search, Ask and sign-out remain available. Project files, editor, terminal and coding controls load only in the enabled workspace. This does not verify provider permissions or remove programming dependencies from packages.
- The launch scripts verify the node build path. CI exercises both desktop modes and the direct release refusal on Windows and Linux. No hosted run was triggered.

### Local verification

- Ubuntu WSL passed all 349 ordinary Rust tests, including 12 database isolation tests against disposable Postgres. Five ignored tests were excluded. The Linux keychain test passed separately. Formatting, strict workspace Clippy, spec copies, generated contract checks and repeat generation passed.
- Both platforms passed TypeScript, lint, desktop builds and 82 unit tests each. No signed-in provider was called. Ask reached its expected unavailable response without a verified model.
- Linux passed all 17 desktop end-to-end tests, both direct release checks and both unpacked release checks. The bundled node matched the optimized binary. One intermediate run timed out waiting for the unsaved marker after a successful write. The unchanged editor test then passed twice alone and again in the full suite. The cause remains unconfirmed.
- Native Windows passed all nine desktop smoke tests. The wider Rust run reported 111 passed, three failed and five ignored. All 15 RPC tests passed. Four scripted tests initially found the Windows Store alias and passed with a working Python interpreter. The Windows Credential Manager test passed separately.
- On Windows the signed-in release test denied all 15 programming calls. The release binary also reported the feature off when launched directly with the flag set. Both unpacked Windows release tests passed and the bundled binary matched Cargo's output. The Windows copy matched all 36 changed source, contract and test files. Neither platform check installed or published a package.

### Remaining issues

- The same three Windows failures reproduced in a separately rebuilt copy of Stage 1.1. The standalone terminal test timed out waiting for output. A separate check through the real desktop terminal returned the expected arithmetic result. Two replica tests failed with `Store` when reopening data after tampering or changing the scope key. Investigate separately before treating Windows CI as green.
- In the opted-in workspace, a coding session still starting during a project switch may outlive its original view. The renderer ignores the late start result. Node-side cleanup in this race needs separate investigation alongside session lifecycle work.
- Keep P0-17 open pending hosted verification. No CI pass has been set manually. Obtain approval before any Git write or Stage 1.3.

## 2026-12-06 · Windows failures after Stage 1.2

### Reproduction

- All three failures reproduced on native Windows from local commit `2031352`. Diagnostic probes ran only in a disposable copy.
- Both replica opens failed on the first attempt with Windows error 33 (lock violation). Dropping the last handle started background shutdown. The retry condition only recognized the words `already locked`. With explicit shutdown both tests passed even when the probe disabled retries.
- ConPTY sent one cursor position request. The standalone test never answered and timed out after 30 seconds. Adding only the missing reply made the original command pass in 0.68 seconds.

### Changes

- `crates/node/src/replica.rs` now waits for shutdown before reuse or removal. The existing bounded retry recognizes Windows error 33. Errors distinguish a locked database, an open failure and a shutdown failure without exposing the underlying message.
- `crates/node/tests/replica.rs` closes each database before reopening, checks the tampering query, removes the unlimited retry and checks cleanup. It scans for plaintext before and after shutdown and tests that a second owner is refused until the first closes.
- `crates/node/tests/ide.rs` answers cursor requests across split reads and requires a distinct computed result. The test still checks resize, exit and rejection of input after close. The production terminal and the 30-second timeout are unchanged.
- The shared deletion helper now waits for shutdown. Handling failed revocation and retrying cleanup remain separate work requiring approval. No changes to the revocation handlers, live providers or Stage 1.3.

### Local verification

- Each original failure passed 20 consecutive runs on each platform, 120 passes in total. The three Rust files matched byte for byte across platforms.
- Linux passed 351 workspace tests, including 12 database isolation tests. The OS keychain passed separately. Formatting, strict workspace Clippy, spec copies, contracts and regenerated types passed.
- Native Windows passed 350 workspace tests against disposable PostgreSQL and all 116 tests in the separate Windows CI selection. Credential Manager passed separately. A scripted fixture initially selected the Windows Store alias. The successful runs used a real Python interpreter through a process-only PATH change.
- The Windows desktop passed type checking, lint, build and 82 unit tests. The real IDE test passed twice with the freshly rebuilt node. A separate desktop session returned the exact computed result on its own line.
- Four signed-in provider tests remained skipped on each platform. No hosted CI was triggered. P0-17 remains open pending hosted verification.
- Windows formatting, spec copies and contracts passed. Strict Windows Clippy initially stopped at an unnecessary `return` in the disk encryption check. The same failure reproduced on an unmodified archive of `2031352`.

### Approved Windows Clippy fix

- Removed only the final `return` and trailing semicolon in the Windows branch of `crates/node/src/diskcrypt.rs`. The query, timeout, result mapping and sync rules are unchanged.
- A disposable Windows comparison against `2031352` returned identical results and sync decisions for the actual drive, an invalid path and ten protection values.
- Strict Clippy passed for every target in the Windows CI selection and the full Linux workspace. Formatting, spec copies and contracts passed on both platforms. Regenerated types matched on Linux.
- The full workspace passed again on native Windows (350 tests) and Linux (351 tests), including 12 database isolation tests on each platform. The separate Windows CI selection passed all 116 tests. Both OS keychain tests passed separately. The four live-provider tests stayed skipped.
- These are local results. Hosted verification remains pending. Revocation handling and Stage 1.3 remain outside this change.

## 2026-12-06 · R1 · Revocation regression tests

The implementation under test is `63c6801`. R1 adds tests and records evidence only. The failing assertions describe the required behaviour. P4-05 still needs work despite its earlier completion note. No production fix or CI pass is recorded.

### What the tests establish

| Test file | Finding |
| --- | --- |
| `crates/server/tests/revocation.rs` | After a committed grant removal, the same WebSocket returned stale membership, a key the test device could decrypt, a snapshot and an update. Both data responses included a change committed after removal. Even after refreshing permissions and denying the key, the server delivered another live update. A retained scope still received updates but no revocation arrived within the test window. A revoked device could fetch updates on its existing socket. |
| `crates/node/tests/revocation_runtime.rs` | Startup left a revoked partition behind. A malformed scope list deleted a valid partition. Denied records remained searchable after a key refusal and during another scope's sync. An old sync published records to a different member after sign-out. On Windows, after a file lock cleared, the partition remained on the next sync and after recreating the node. |
| `crates/node/tests/link.rs` | A network outage correctly preserved offline access. After a definitive refresh refusal, sign-out blocked reads, but signing in as another member exposed the old Brain again. |
| `crates/node/tests/rpc.rs` | A same-tenant account switch exposed previous search results. Delayed Ask returned after sign-out or replacement of the Brain without the source scope. |
| `crates/node/tests/replica.rs` | Repeating offline cleanup of a closed partition safely preserved its neighbour. On Windows, cleanup without an open replica reported success even though a locked file remained. A second explicit call after releasing the lock removed it. |
| `apps/desktop/tests/renderer/sync.test.tsx` | Previously displayed results and delayed answers remained visible after scope loss or an account switch. |

### How the evidence was obtained

- The server suite changes actual grants or device status in disposable PostgreSQL, uses signed sessions and a real local WebSocket, and controls the gateway clock. It calls the production delivery function with committed notices. It does not exercise an admin UI or the database notification listener. Snapshots use the filesystem store. Previously issued object-store links remain untested.
- The runtime suite uses encrypted test replicas, the real sync loop and a scripted gateway. Restart cases recreate the node, connection and loop over the same disk and test keychain within an isolated process. RPC tests pause a synthetic model. Renderer tests use the real polling code with a scripted bridge. These are separate checks at each boundary.
- Controls verify that ordinary polling removes only the lost scope, a later grant works, a revoked device cannot obtain a new key, repeat cleanup is safe and delayed answers still arrive when access is unchanged.
- For a focused rerun, use a disposable PostgreSQL instance via `DATABASE_ADMIN_URL`, disable live providers and run the following commands from the repository root. Expect a failing exit until the access and cleanup defects are fixed.

```sh
export LIBRARY_DISABLE_PROVIDERS=1
cargo nextest run --locked --workspace --no-fail-fast --no-tests=fail -E 'binary(revocation) | binary(revocation_runtime) | test(revocation::) | test(=revocation_on_refresh_invalidates_the_brain_but_a_network_outage_does_not)'
cd apps/desktop
pnpm exec vitest run tests/renderer/sync.test.tsx
```

### Results

All 29 new cases are active. Counting each case once across platforms, 23 reproduced failures and six controls passed. The failed cases overlap in cause. They are synthetic reproductions, with no evidence about any real member's data.

| Local suite | Existing tests passed | New tests passed | New tests failed |
| --- | ---: | ---: | ---: |
| Linux Rust workspace | 351 | 5 | 16 |
| Native Windows Rust workspace | 350 | 5 | 19 |
| Desktop unit tests in WSL | 82 | 1 | 4 |

Both Rust reruns reproduced the same failure lists as their full runs. The extra Windows cases use real file locks. Five normally ignored Rust tests per platform stayed skipped (OS keychain and live providers). Desktop repeats reproduced the same four failures. No hosted run was triggered.

Rust formatting passed on both platforms. Strict Clippy passed across the Linux workspace and on the five changed Rust test targets on native Windows. The specification copy checks, contract checks, desktop type checking and desktop lint passed in WSL.

The next proposed step is R2, starting with fresh server authorization for requests and outgoing updates. It needs separate approval. Keep the local cleanup, session and desktop failures visible until their own fixes are verified.

## 2026-12-08 · R2 · Server revocation handling

The gateway now reads current permissions for `session.whoami`, `sync.key`, `sync.snapshot` and `sync.subscribe`. The authorization crate reads the device, membership, role, plan and effective scopes in one PostgreSQL statement. After waiting for a sync handler, the gateway checks permission again before releasing the reply.

Live subscriptions belong to one connection. Updates can queue while a new subscriber reads its backlog. The socket releases them only after the subscription succeeds. A failed first subscription removes its provisional registration. An old connection closing cannot remove the replacement connection’s interests.

The sequencer checks current access before reading an update. The gateway checks again when taking it off the socket queue. A confirmed loss of scope prunes the subscription and the gateway tells the node which scope it lost. A confirmed device or membership loss ends the connection. A failed database lookup withholds the data and allows recovery. A quiet connected node ordinarily picks up changes on its next 20-second permissions poll. Data already released before the authorization decision cannot be recalled.

### Remaining revocation work

- Previously issued snapshot URLs are tracked in the [implementation plan](implementation.md#open-follow-up--previously-issued-snapshot-urls). A previously authorized S3-compatible URL can remain usable directly until its five-minute expiry. R2 controls whether the server releases a new URL. Download-time revocation and its object-store test need a separate decision.
- The P4-05 gate stays open for the existing node and desktop cases, including partition deletion, account switching and delayed answers.

### Local verification

- Linux Rust workspace: 370 passed, nine existing R1 node cases failed, five normally ignored cases skipped. A second run of the five affected crates passed all 144 tests. Both runs passed all 12 server revocation tests, including the original nine, and all 12 row-level security tests.
- Native Windows Rust workspace: 369 passed, 12 existing R1 node cases failed, five normally ignored cases skipped. The additional three failures are the previously recorded Windows file-lock cases. A second run of the five affected crates passed all 144 tests, including all 12 server revocation tests and all 12 row-level security tests. Rust formatting and strict workspace Clippy passed.
- Seven new tests cover a delayed snapshot, the handoff from catch-up to live updates, the real PostgreSQL notification listener, queued updates after scope loss, recovery from an unavailable authorization lookup, failed subscriptions and replacement of a connection with a full queue.
- Linux desktop unit tests: 83 passed and the same four R1 cases failed. Linux Rust formatting and strict workspace Clippy passed. On both platforms the protocol and desktop method contracts matched, and all 15 specification copies matched the README. These are local runs on disposable data. The server snapshot tests used the filesystem store.
