# Running Library locally

Development only: the server runs with development sign-in, so any email joins one demo company with two scopes (Engineering, Sales) and a few demo facts. Company sign-in (Google, Microsoft, GitHub) is not connected yet.

## 1. Server (Linux or WSL)

Needs podman or Docker, `psql`, `sqlx-cli` and Rust.

    just serve

Starts Postgres in a container, creates and migrates the database, generates keys into `.dev/` (not committed), and runs the server on http://127.0.0.1:8080.

## 2a. App on Linux

    just app

## 2b. App on Windows 11

With the server running in WSL (WSL forwards `localhost` to Windows), from a copy of the repository on the Windows drive:

    powershell -ExecutionPolicy Bypass -File scripts\dev-app.ps1

Needs Rust (MSVC) and Visual Studio Build Tools, Node and pnpm on Windows.

## 3. Use it

Sign in with any email. The status bar shows how many scopes have synced; click it for each scope's state. Search the company brain in the workspace. **Ask** needs a CLI that passes the locked-mode test on that machine (Kiro by default, `LIBRARY_ASK_MODEL=grok:grok-4.7-build-fast` for Grok); without one, Ask says so and Search still works.

Data stays on the machine in `.dev/node-data` (records encrypted with the scope key) and `.dev/keychain.json` (a development stand-in for the OS keychain).

## 4. Optional programming workspace

Company Brain opens after sign-in by default. The existing project editor, terminal and interactive coding panel are available only in development. To use them, fully quit Library and start it with the exact setting below.

On Linux or WSL, run `LIBRARY_ENABLE_PROGRAMMING_WORKSPACE=1 just app`.

On Windows, run this in PowerShell from the repository root.

    $env:LIBRARY_ENABLE_PROGRAMMING_WORKSPACE = '1'
    powershell -ExecutionPolicy Bypass -File scripts\dev-app.ps1
    Remove-Item Env:LIBRARY_ENABLE_PROGRAMMING_WORKSPACE

Quit and restart without the setting to return to Brain. Save edits before quitting. A previous folder is remembered but stays closed when programming is off. `LIBRARY_DEV_WORKSPACE` alone cannot enable it. Preview windows, packaged apps and release nodes ignore the opt-in.

The opt-in does not verify provider permissions. Coding permission checks are still pending. To exercise the editor without contacting providers, also set `LIBRARY_DISABLE_PROVIDERS=1`. Turning off programming alone leaves the normal Ask verification active.

## 5. Test without spending provider usage

Ordinary node and desktop tests use fixtures or disable CLI discovery. CI also sets `LIBRARY_DISABLE_PROVIDERS=1`. This hides Kiro and Grok from the node, including their installer folders, and skips the startup Ask probe. It grants no permissions. Normal app launches can still run a real verification at startup.

From the repository root, run only the OS keychain check with a working Windows Credential Manager or Linux Secret Service session.

    cargo nextest run -p library-node --test device_keys --run-ignored only --no-tests=fail -- --exact the_os_keychain_stores_and_returns_the_keys

Expect exactly one passing test. Avoid broad ignored-test commands. From `apps/desktop`, use `pnpm test:e2e` for development builds or `pnpm test:e2e:packaged` for a fresh Linux package. Use a virtual display on headless Linux. Rebuild before using Vitest directly. Older binaries can ignore the isolation switch.

### Founder-only live checks

These commands can spend signed-in CLI usage. Run them locally only when intended, with the disable switch unset. Keep the opt-in variables scoped to one command. The examples use Bash.

From the repository root, check provider status, locked jobs and Ask.

    LIBRARY_LIVE_PROVIDERS=1 cargo test -p library-node --test providers_live -- --ignored --test-threads=1

From `apps/desktop`, with an isolated demo server running, exercise the optional coding fixture.

    LIBRARY_E2E_AGENT=1 pnpm test:e2e:live

An unexpected permission request fails the fixture. It never clicks approval. Neither suite establishes the coding permission guarantees planned for Stage 1.3.
