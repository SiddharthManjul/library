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
