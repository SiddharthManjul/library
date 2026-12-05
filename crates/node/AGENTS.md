# library-node

Purpose: Local node: session, sync, replica, retrieval, provider runners, relay worker, harness.

## Rules
- Wiring only; logic lives in the component crates.
- Never log secrets, tokens or raw untrusted text.
- Keep project files, terminals and interactive coding behind the startup-only development opt-in (ADR 0016). Check membership independently. Brain, sync and verified Ask must work without a programming workspace.

## Commands
- `just check-fast`
- `cargo nextest run -p library-node`
