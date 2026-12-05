# 0016 Keep the programming workspace opt-in during development

Status: proposed

Date: 2026-12-05

## Context

The programmer editor is planned for after v0. The current implementation already opens local projects, edits files, starts terminals and runs interactive coding agents. A saved folder or a direct request could activate those tools even if the desktop hid their buttons. The shared department agent interface still belongs in v0.

## Decision

The Rust node decides once at startup. It creates the programming workspace only for a development build with debug assertions and the exact setting `LIBRARY_ENABLE_PROGRAMMING_WORKSPACE=1`. Release builds refuse it even with that setting. The member must still sign in.

The local `node.info` reply gains a boolean `programming_workspace`. Older clients can ignore the field. New clients require an explicit true from the current node. A missing field, invalid value or lost connection leaves access off. The gateway protocol is unchanged.

Rust identifies the affected methods and notifications and generates the desktop lists. The restriction covers project folders, file operations, terminals, interactive coding and the permission decisions currently used by coding sessions. Revisit that last mapping when shared approvals arrive. It grants no provider permissions.

Electron also requires local development opt-in. Packaged and preview windows stay off. Check the ordinary bridge and the separate folder picker and restore path before accessing a project. Keep saved folder preferences intact. Discard stale permissions to use the workspace when the node restarts.

Signed-in members start on Company Brain by default. Preserve shared panes and show empty states for unfinished views. The enabled development workspace retains its editor, terminal and coding panel.

## Consequences

- Search, sync, verified Ask and relay remain independent. Ask may still probe a real CLI at startup. The separate provider isolation switch continues to take precedence over live CLI discovery.
- Restart to change modes. Existing installations need the updated app and node. This change does not retrofit older binaries.
- Programming code and dependencies can still be present in packages. Removing them from distribution is separate work.
- See P0-17 and the Stage 1.2 checks in the implementation plan. Provider permission evidence and editor safety remain separate tasks.
