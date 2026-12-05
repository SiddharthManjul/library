# Library IDE

**One desktop application where every department of a company works with its own AI agents, on one shared company brain, kept in sync by one runtime.**

Design, programming, marketing, finance, legal, operations, product and the C-suite each get their own agentic toolset. Humans and agents in every department share context about what every other department is doing, within strict access scopes. Leaders get God's eye: an end-to-end, cited view of the whole company. Cross-department work runs only after every department involved signs off, and ambient agents notice what needs doing and propose it without being asked.

> **Status:** architecture and security specification for v0. Implementation follows the build phases below. The idea is fixed; technical choices can change to improve the product.

## Contents

1. [What it is](#what-it-is)
2. [Decisions](#decisions)
3. [System components](#system-components)
4. [Interface and screens](#interface-and-screens)
5. [Scope and production bar](#scope-and-production-bar)
6. [System overview](#system-overview)
7. [Build phases](#build-phases)
8. [Components and contracts](#components-and-contracts)
9. [Desktop app and local node](#desktop-app-and-local-node)
10. [Gateway and request path](#gateway-and-request-path)
11. [Ingest and event adapter](#ingest-and-event-adapter)
12. [Company brain](#company-brain)
13. [Sync engine](#sync-engine)
14. [Core runtime (harness)](#core-runtime-harness)
15. [Plugins and connections](#plugins-and-connections)
16. [Ambient agents](#ambient-agents)
17. [Sandbox and Code Mode (after v0)](#sandbox-and-code-mode-after-v0)
18. [Volunteer compute (after v0)](#volunteer-compute-after-v0)
19. [Data model](#data-model)
20. [API](#api)
21. [Security model](#security-model)
22. [Performance, latency and cost](#performance-latency-and-cost)
23. [Evals and quality](#evals-and-quality)
24. [Operations](#operations)
25. [Local vs server split](#local-vs-server-split)
26. [Code Mode](#code-mode)
27. [Design problems and resolutions](#design-problems-and-resolutions)
28. [Summary view](#summary-view)
29. [Prior art: databases](#prior-art-databases)
30. [Free build path](#free-build-path)
31. [Delivery slices](#delivery-slices)
32. [Research findings](#research-findings)
33. [Research questions](#research-questions)
34. [Research basis](#research-basis)
35. [Reading list](#reading-list)
36. [Sources](#sources)
37. [Decisions on the open questions](#decisions-on-the-open-questions)

## What it is

Library IDE is an IDE-style interface that controls and executes every kind of task, technical or not, and synchronizes every department inside a company or team.

| Department | Gets |
| --- | --- |
| Designers | Design tools |
| Programmers | Programming tools |
| Marketers | Marketing tools |
| Finance | Finance tools |
| Legal | Legal tools |
| Operations | Operations tools |
| Product team | Its own toolset, plus the tools of the teams it heads |
| C-suite and product leaders | Every tool plus God's eye |

- Every department has its own agentic setup with a conductor, an orchestrator and a synchronizer to run departmental and cross-departmental tasks.
- Library IDE connects to the tools teams already use (GitHub, Slack, Google Workspace, Notion, Jira, Linear and more) so that agents, not only humans, have context on everything going on.
- The knowledge base, proactiveness and ambience are central: the system senses its environment, builds context automatically and responds without explicit prompts.
- The vision: one unified interface that handles everything for any kind of team, where every department, human or agent, knows what every other department is doing and where it stands.

### Original sketch

Departments and the C-suite and product team connect into Library IDE, which connects to plugins.

```mermaid
flowchart TB
  CS[C-suite] --- IDE
  PT[Product Team] --- IDE
  D[Design] --- IDE
  P[Programmer] --- IDE
  M[Marketer] --- IDE
  F[Finance] --- IDE
  L[Legal] --- IDE
  O[Operator] --- IDE
  IDE[Library IDE] --- PL[Plugins]
  PL --- S[Slack]
  PL --- N[Notion]
  PL --- J[Jira]
  PL --- G[GitHub]
```

## Decisions

- **Form factor:** a full application for the interface. The agent runtime (sensing, conductor, orchestrator, synchronizer, knowledge base) runs server-side so it keeps working when devices are off. The harness is compiled into both the server and the local node: base tiers run agents on members' machines, higher tiers add server-side and ambient agents.
- **Access:** teams building the product and its distribution share context. Today that fold is design, programming and marketing, plus any other team working on the same product. HR, legal and finance are sealed from it. These departments can only give orders to their own departmental agents. Cross-departmental work can only happen after each department involved says yes or vouches for it. Agents then do the cross-departmental work alongside humans.
- **C-suite and product leaders:** get every tool plus the God eye, and can give orders to departments and agents.
- **Product team:** has its own toolset, plus access to the tools of whichever teams it heads.
- **Conductor, orchestrator, synchronizer:** three separate jobs that stay dependent on each other so no task is under-done or overdone.
- **Ambience:** the system continuously senses its environment, builds context automatically and responds without explicit prompts. Proactiveness and ambience are one capability.
- **Plugins:** 30 standard plugins ship in v0 on official vendor MCP servers (GitHub, Slack, Google Workspace and 27 more), including the setup flow for plugins the customer connects with their own app (Google Workspace, Slack); users add any other server the standard MCP way. Full catalog under Plugins and connections.
- **Events:** sensing must work with existing MCP servers, so neither we nor users adopt a new protocol. Until MCP Events is standard, we build our own adapter with SEP-3415 as the baseline.
- **Guardrails:** coordination runs on hard limits, and sensitive departments get approval gates (see Design problems and resolutions, 4 and 5).
- **Design reference:** T3 Code informed the system design and the idea of controlling several coding agents from one interface. Library IDE has its own codebase, runtime and desktop app. Use T3 Code for reference only. See [ADR 0010](docs/decisions/0010-provider-runners-in-rust-with-no-fork-of-t3-code.md).
- **Rinne V1:** nothing carries over; V1 is outdated and current open-source work is better. The product is branded **Library** (full name Library IDE); the Rinne name is retired.
- **Programmer workspace:** Library’s desktop shell hosts Monaco. The full workspace design also calls for monaco-vscode-api.
- **Extensions:** Open VSX plus our own registry (mirroring permitted extensions), with open replacements for Microsoft-only extensions such as Pylance and C/C++.
- **Languages:** Rust implements the server, company brain, shared agent runtime, access checks, local node and provider runners. TypeScript implements the Electron and React interface. The desktop talks to one local Rust node over JSON-RPC on stdio. The node talks to the server over WebSocket. Shared protocol types originate in Rust.
- **Database:** the server stores state only, all in Postgres (event log, state graph, deltas). SurrealDB runs embedded on each member's machine as a verified replica of their scopes, with local embeddings. Our own memory and distributed storage layer is designed with SurrealDB's Agent Memory and distributed storage engine as references (their published design, not their enterprise code).
- **Sync:** blockchain-style without consensus: the server sequences numbered deltas per scope with state roots; replicas apply them in order, verify, and repair from snapshots. Clients propose, the server decides.
- **Sandbox:** local-first (wasmtime plus QuickJS), server fallback; credentials stay on the server behind one dispatcher. Code Mode is built after v0.
- **Volunteer compute:** teammates' machines can take verifiable deterministic jobs, but nothing depends on them; model work goes through the model relay.
- **Ambient agents:** part of v0, built last. Server-side and ambient agents are limited to higher tiers.
- **Infrastructure:** Oracle VPS behind Cloudflare (Tunnel, DNS, firewall, R2, Zero Trust Access); full list and design under Operations.
- **Form factor:** Library provides a desktop app only. Web serving, LAN access, tunnels for remote desktop access and mobile pairing are outside the product.
- **Platforms (decided 26 Nov 2026):** Windows comes first because most companies run it, then Linux; macOS comes after v0. Windows 11 x64 is the minimum. Linux is x64 on Ubuntu LTS and Debian. Arm64 builds come later. See Platforms and packaging.
- **Windows packaging (decided 26 Nov 2026):** the free route: an MSIX package published through the Microsoft Store, which signs it at no cost and delivers updates; Store developer accounts have no registration fee. Companies deploy it through Intune from the Store. Paid code signing for direct downloads waits until it is needed.
- **Build sequence (decided 26 Nov 2026):** the build phases P0 to P10 below. The earlier hackathon delivery slices are folded into them (see Delivery slices).
- **Design (decided 26 Nov 2026):** the Library brand kit (`BRAND.md` and `tokens.json`) is the source of truth for brand, theme, layout and screens, and replaces the earlier design notes in this README. The kit itself is kept outside the repository; only the assets the app ships (tokens, fonts, icons) are copied into `apps/desktop/`.

**Decided 22 Nov 2026 (all in v0):**

- **Models:** local CLI mode is the primary way to use models: members' own subscriptions run through the official CLIs installed on their machines (Codex, Claude Code, Grok Build, Kiro, OpenCode and others), the way T3 Code does, so those CLIs must be installed locally. API keys work alone or alongside. Models on credit, sold by Library IDE, come later through the same router.
- **Model relay:** the company brain, God's eye answers and extraction run on members' local CLIs through a relay, like mail between servers: each job is sealed to an eligible device, run in locked mode, signed, checked and synced. Only processing moves; data stays within the scopes each member can already read. Trusted execution environments come later.
- **Identity:** everything executes through official ids; aliases are for search and display, and fuzzy matches only propose merges.
- **Summaries and briefs:** change-bound only, no timers. Change detection decides when anything is rewritten, so quiet periods cost no tokens.
- **Budgets:** only for API-key runs, and the base for models on credit later. Local CLI mode has a usage meter instead.
- **Events:** native adapters for every plugin we can easily support; any other tool connects as a custom event source. Native adapters are added over time.
- **Figma:** not planned; the design workspace provides its own toolset.
- **Everything else:** see Decisions on the open questions at the end.

**Research applied (all in v0):**

- **Priorities:** the company brain and the core runtime must be top notch, with security alongside them, so users feel confident using the app.
- **Core runtime:** departments are skill packs on one harness; cache-stable prompt layout; decomposability check before fan-out, single agent for sequential work; advisor model routing; one writer per artifact through leases, reviewers with clean context; task state files (task list with pass flags, progress log, startup check); separate evaluator; tool search; budgets and loop detection; traces that split model time from tool time; a decision log of every routing and approval decision.
- **Company brain:** bitemporal facts (valid time and recorded time) with provenance and citations; quarantined, schema-checked extraction; entity resolution; hybrid retrieval (full-text, vectors, graph) with a reranker; small cited slices with restorable pointers; community summaries for God's eye; precomputed briefs; self-updating department playbooks; brain evals.
- **Security:** quarantine model for untrusted text; taint rule (a run that read untrusted input needs approval for external writes); plan-first for tasks that read untrusted data; tool definitions pinned by hash with re-approval on change; risk-tiered approvals; egress allowlists; audit records tool hash; confidence UI (scope badge, previews, sources, undo).
- **Plugins:** four sign-in modes (automatic registration, our app, customer app, API key); Slack and Google Workspace connect through each customer's own app, so no vendor review is needed; plugins needing a vendor process (Microsoft 365, DocuSign, Salesforce) come later.
- **Evals:** harness, brain, ambient and security suites of 20 to 50 tasks, graded on outcomes, reported as pass^k, gating every release.
- **Decision API:** a decision API and decision-making infrastructure to save tokens and time on runtime and brain decisions is planned for v1; v0 logs every decision so v1 has data.
- **Single source of truth:** the architecture in this README is the specification for building the app, organised in build phases with no dates.

## System components

Library IDE combines the jobs of tools like T3 Code, a VS Code-style IDE, Paper, Canva and n8n or Zapier, connects them to one company brain and keeps them synchronized.

### Core runtime

- **Conduction:** the transfer of data, context and control signals between AI components: how information flows from one model to another and how a decision moves through a pipeline of agents and tools. In systems terms, the integration and data-flow layer of orchestration.
- **Orchestration:** task planning and task distribution across the available models. Adopted routing parameters: task type, tools needed, context size, cost budget, latency target, model capability, data scope and confidence; a decomposability check decides single agent versus fan-out, and an executor model calls an advisor model when needed.
- **Synchronizer:** keeps everything in step, including separate sets of tasks. Resolved: continuous shared state (a blackboard on the task's state) with one writer per artifact through leases, checkpoints, clean-context reviewers and a final merge, instead of end-only sync.
- **Parallelism:** different agents work at the same time, and the synchronizer keeps their work pointed in the same direction.
- These parts depend on each other and on the company brain.

### Company brain

- **Memory:** proactiveness matters most here. Memory keeps working when the user has not allowed agents to automate a task, and when agents need permission first.
- **Context:** each task's context can stay the same or change completely. The system adjusts to it and may need to make some decisions instantly.
- **Knowledge base:** graph-based. Together with context and memory it acts as the company brain.

### Team tooling

- **Programmers:** a VS Code-style workspace with one interface for the supported coding agents.
- **Designers:** a design canvas like Paper, with full agent integration.
- **Marketers:** tools to create content and analyse it.
- **Every other team:** its own toolset, on the same pattern.
- **God's eye:** sees what each team is doing and gives everyone with access an end-to-end view of the company (sales, marketing, product, finance, legal, design) with smart analysis.
- **Plugins:** 30 standard plugins, customer-app setup for Google Workspace and Slack, and the standard MCP way for users to add their own.

### Build-base findings

- **T3 Code** is a [design reference](https://github.com/pingdotgg/t3code) for how one interface can present different coding agents. Library implements its own provider integration in Rust and uses [Monaco](https://microsoft.github.io/monaco-editor/) for editing.
- **Paper** is a hosted product, not open source. Its canvas is real HTML and CSS and agents edit it through its [MCP server](https://paper.design/docs/mcp). Either integrate it as a plugin or build an HTML/CSS canvas of our own.
- **n8n** cannot be embedded in a product without a paid Embed license under its Sustainable Use License ([FAQ](https://docs.n8n.io/n8n-community-license/community-license/license-faq)). The workflow layer needs a permissively licensed engine or our own.
- **Canvas SDKs:** tldraw needs a license key in production ([docs](https://tldraw.dev/sdk-features/license-key)); Excalidraw is MIT.

## Interface and screens

The desktop app is one shell shared by every team, in the Library brand (separate from VS Code and T3 Code), dark first. The Library brand kit is the source of truth for everything in this section: `BRAND.md` for the rules and `tokens.json` for every value; where they disagree, `tokens.json` wins. Sixteen screens are designed, each in Ice Dark, Ice Daylight and Ice Dim.

- **Shell:** one top bar with the Library mark, the Agent and Workspace switch, the department switcher (finance and legal show a lock and are sealed to other teams), the command search, the Inbox bell with its count, layout toggles for the sidebar, bottom panel and agent pane, and the window controls. Below it, a VS Code-style activity bar on the left (the current workspace's views, then Brain, Graph, Tasks and Plugins, with account and Settings at the bottom), a sidebar, the main workspace, a bottom panel on team screens, a right pane for the team's agent or for details, and a status bar (terminal, source control, problems, breadcrumb, sync status and the member's role).
- **Window frame:** the app draws its own title bar. On Windows it uses Electron's title bar overlay so the native minimise, maximise and close buttons and Snap Layouts keep working; on Linux it draws the controls.
- **Panes behave like VS Code:** drag a gap to resize, drag past the minimum to close, toggle the sidebar, panel and agent pane from the top bar, and maximise or close the bottom panel. Freed space goes to the panes that remain, and screens without a panel use the full height. All panes resize and collapse except the activity bar.
- **Theme:** the Carbon Ice palette in three themes (Ice Dark, the default; Ice Daylight; Ice Dim), zinc neutrals with the Ice accent (`#7dd3fc` dark, `#0369a1` in both light themes), one accent per view, muted department colours used only to identify a team, and status colours always paired with a word or an icon. Inter Tight for headlines, Inter for the interface and JetBrains Mono for code, all bundled. Radius 4, 6 and 8 px; spacing 4, 8, 12, 16 and 24 px; 4 px gaps between panes.
- **Layout values:** activity bar 56 px, sidebar 264 px (220 to 420), top and control bars 44 px, bottom panel 232 px, agent pane 340 px (300 to 520).
- **Shortcuts:** the designs show macOS glyphs (`⌘K`, `⌘N`); on Windows and Linux every shortcut uses Ctrl and is shown that way.

| Screen | What it shows |
| --- | --- |
| Home | First run: get-started checklist (models found on this computer, join your team, connect GitHub, ask the brain), task box with Act mode and Auto model choice, suggested tasks, and the local CLIs found with their sign-in state |
| Programming | Editor with the agent's diff to accept or reject, terminal, code agent |
| Programming, source control | Changes, commits and pull requests for the agent's worktree |
| Programming, extensions | Extensions from Open VSX and the Library registry (after v0) |
| Design | Canvas on a dot grid with plan cards, properties, variants, handoff sign-offs, design agent |
| Marketing | Post editor, channel preview with approval, KPIs, schedule, marketing agent |
| Finance | Month close checklist, spend against budget, unmatched transactions, finance agent asking before it posts to the ledger |
| Legal | Contract with redlines and risk notes, issues against the playbook, obligations, legal agent asking before it sends |
| Operations | Request queue, onboarding checklists, renewals timeline, operations agent asking before it spends |
| Agent (any team) | Chat-first threads with plan, tool calls, outputs and approvals; Ask, Plan and Act modes; thread context |
| Brain | Cited answer, conflicting facts, facts used with when each became true, how a topic changed over time, source inspector |
| Graph | 3D company graph on black; clicking a point or a link stops it and shows a detail box, with everything else in the details pane; filters and an as-of slider |
| Tasks | Cross-team board and list with sign-off chains, leases, agent runs and activity |
| Inbox | Approvals, mentions, security alerts and updates, with approve, decline and undo |
| God's eye | Company numbers, team health, what blocks other teams, agents working now, spend, decisions this week |
| Settings | Plugins with sign-in modes, setup steps, tools and when agents ask, allowed addresses, and MCP servers |

Not designed yet: the usage meter, every Settings section except Plugins (the others appear only as sidebar entries), and a product team screen.

**Design notes that the specification overrides** (fix them in the designs when the screen is built):

- The Plugins screen counts "Coming later 3" inside its 30 plugins; all 30 catalog plugins ship in v0, and plugins that need a vendor process are listed separately.
- The Slack setup steps say "Paste the bot token"; the customer-app flow pastes the client id, client secret and signing secret (see Customer-owned app setup).
- God's eye shows "Spend against budget" per team; budgets exist only for API-key runs, so that panel shows API-key spend, and local CLI use appears on the usage meter.
- Settings lists Volunteer compute and Billing; volunteer compute is after v0, and v0 ships entitlements without pricing, so both stay hidden until built.

## Scope and production bar

v0 is a production-grade desktop product: a company connects its tools, the server turns events into a scoped company brain, every member's app keeps a verified replica of the scopes they can see, department agents run on one hardened harness, leaders read God's eye, cross-department work runs only after sign-off, and ambient agents propose actions on their own.

| In v0 | Designed here, built after v0 |
| --- | --- |
| Desktop app (Electron and React) for Windows 11 and Linux, Windows first | Programmer workspace (Monaco, monaco-vscode-api) |
| Local node (Rust): sync client, SurrealDB replica, local embeddings, local retrieval, reranker | Code Mode scripts in the sandbox (local first, server fallback) |
| Sign-in, tenants, departments, folds, scopes, plan tiers and entitlements | Volunteer compute on teammates' machines |
| Core runtime (harness): conduction, orchestration, synchronizer, department skill packs, evaluator, advisor routing, tool search, budgets, traces, decision log | Local file indexing and desktop sensing |
| Company brain: bitemporal facts with provenance, quarantined extraction, entity resolution, hybrid retrieval, community summaries, precomputed briefs, department playbooks | Design canvas and marketing toolsets |
| Sync engine: numbered deltas, state roots, snapshots, scope keys, replica repair | Extension registry (Open VSX plus our own) |
| Plugin layer: four sign-in modes, 30 standard plugins (including customer-owned app setup for Google Workspace and Slack), standard MCP add, tool registry with hash pinning | Server-side vector index for higher tiers |
| Event ingestion: native adapters for every catalog plugin with webhooks or push, custom event sources (MCP events, poll fallback, signed generic webhooks) and the SEP-3415 adapter; model relay running brain work on members' local CLIs | Decision API and decision infrastructure (v1) |
| God's eye: status, briefs and cited answers across scopes | Plugins that need a vendor process (Microsoft 365, DocuSign, Salesforce) |
| Cross-department tasks with sign-off, risk-tiered approvals and hash-chained audit | Parallel multi-agent execution at large scale |
| Ambient agents (first trigger: a PR stuck 24 hours proposes a Slack nudge) | macOS desktop app and local node |
| Security: quarantine pass, taint rule, approval tiers, network allowlists, confidence UI | Arm64 builds for Windows and Linux |
| Eval suites: harness, brain, ambient, security |  |

**Tiers:** v0 ships the entitlement check, not the pricing. Base tiers run agents only on members' machines; higher tiers add server-side and ambient agents. The gateway checks the tenant's plan before any server-side agent runs.

**Production-ready means:**

- No path where a user, agent, event or replica gets data outside its scope; enforced in the database, not only in code.
- Every write is durable and ordered; every webhook is verified and deduplicated; every side effect is risk-tiered, approved where required and audited.
- Every replica can prove it matches the server (state roots) and repairs itself when it does not.
- Secrets are encrypted at rest and never reach the client, the model context or a sandbox.
- Untrusted text never reaches a model that holds Library's tools; an agent that has read untrusted input cannot make an external write without approval. The one exception is a coding agent working in its member's own worktree, which keeps its provider's tools, and every action of its that leaves the worktree needs that member's permission (see Coding agents' own tools).
- Every tool definition is pinned by hash; a changed definition is blocked until an admin re-approves it.
- Every answer from the brain cites its sources; every agent action is previewed before it runs.
- One command brings up the stack; migrations, backups and restore are tested.
- Every request and agent run is traced end to end, with model time and tool time split; failures alert instead of failing silently.
- Critical paths have tests: scope isolation, webhook verification, sign-off state machine, delta ordering, replica repair, tool pinning, quarantine and taint enforcement.
- Eval suites pass their thresholds on every release (see Evals and quality).

## System overview

The server is the single source of truth and the only place side effects leave from; members' machines hold verified replicas of their own scopes and do the local work (retrieval, embeddings, later sandboxed scripts).

Every diagram in this README is Mermaid and renders on GitHub; open a diagram and use the expand button to view it larger. Colours mean the same thing in every diagram: blue is the desktop app and local node, violet is server compute, green is the company brain, red is security and trust, grey is storage, amber is external or untrusted, and dashed grey is after v0.

The five layers at a glance:

```mermaid
%%{init: {"flowchart": {"curve": "basis", "nodeSpacing": 28, "rankSpacing": 42}}}%%
flowchart TB
  L1["<b>1. Desktop app</b><br/>God's eye, inboxes, tasks, connections"]:::app
  L2["<b>2. Local node on each machine</b><br/>replica of own scopes, retrieval, harness for base tiers"]:::app
  L3["<b>3. Cloudflare edge</b><br/>Tunnel, firewall, Zero Trust, R2"]:::ext
  L4["<b>4. Server, one Rust binary</b><br/>ingest, quarantine, brain, sync, harness, approvals, dispatcher"]:::srv
  L5["<b>5. Outside world</b><br/>30 plugins over MCP, model providers via local CLIs or API keys"]:::ext
  DB[("Postgres<br/>single source of truth")]:::store
  L1 -->|stdio JSON-RPC| L2
  L2 -->|one WSS connection| L3
  L3 -->|tunnel, no open ports| L4
  L4 -->|reads and writes| DB
  L4 -->|only via dispatcher| L5
  L5 -->|webhooks, MCP events| L3
  classDef app fill:#dbeafe,stroke:#2563eb,color:#0b1b3a,stroke-width:1.5px
  classDef srv fill:#ede9fe,stroke:#6d28d9,color:#1e1338,stroke-width:1.5px
  classDef brain fill:#dcfce7,stroke:#15803d,color:#0b2a16,stroke-width:1.5px
  classDef store fill:#e5e7eb,stroke:#374151,color:#111827,stroke-width:1.5px
  classDef sec fill:#fee2e2,stroke:#b91c1c,color:#3b0a0a,stroke-width:1.5px
  classDef ext fill:#fef3c7,stroke:#b45309,color:#3a2504,stroke-width:1.5px
  classDef later fill:#f3f4f6,stroke:#6b7280,color:#374151,stroke-dasharray:5 3
  classDef gate fill:#ffffff,stroke:#111827,color:#111827,stroke-width:2px
```

The complete architecture:

```mermaid
%%{init: {"flowchart": {"curve": "basis", "nodeSpacing": 28, "rankSpacing": 42}}}%%
flowchart TB
  subgraph DEV["Member machine"]
    direction LR
    APP["Desktop app<br/>Electron, React, TypeScript"]:::app
    NODE["Local node<br/>Rust"]:::app
    REP[("SurrealDB replica<br/>own scopes, vectors")]:::store
    RET["Local retrieval<br/>+ reranker"]:::app
    SBX["Sandbox<br/>wasmtime + QuickJS<br/>after v0"]:::later
    APP <-->|stdio JSON-RPC| NODE
    NODE --> REP
    NODE --> RET
    RET --> REP
    NODE -.-> SBX
  end
  subgraph CF["Cloudflare"]
    direction LR
    TUN["Tunnel + DNS<br/>firewall + Zero Trust"]:::ext
    R2[("R2<br/>snapshots, backups")]:::store
  end
  subgraph VPS["Oracle VPS, one Rust binary"]
    subgraph IN["Ingest path"]
      direction LR
      ING["Ingest<br/>+ SEP-3415 adapter"]:::srv
      QUA["Quarantine reader<br/>no tools"]:::sec
      PROJ["State projector<br/>+ entity resolution"]:::brain
      SEQ["Sequencer"]:::srv
    end
    subgraph THINK["Brain and agents"]
      direction LR
      GW["Gateway + authz"]:::sec
      BRN["Brain<br/>query, summaries,<br/>briefs, playbooks"]:::brain
      HAR["Harness<br/>conduction, orchestration,<br/>synchronizer"]:::srv
      SKL["Skill packs"]:::srv
      AMB["Ambient engine"]:::srv
    end
    subgraph ACT["Actions and trust"]
      direction LR
      APR["Approvals<br/>+ sign-off"]:::sec
      DSP["Dispatcher<br/>+ connections"]:::sec
      REG["Tool registry<br/>+ hash pins"]:::sec
      VLT["Vault"]:::sec
      AUD["Audit"]:::sec
      OBS["Traces, decision log,<br/>evals"]:::srv
    end
    PG[("Postgres<br/>events, state, deltas,<br/>work, audit")]:::store
  end
  EXTIN["Plugins, inbound side<br/>same servers as below"]:::ext
  EXT["Plugins<br/>MCP servers, GitHub, Slack,<br/>Google, 27 more"]:::ext
  LLM["Model providers<br/>local CLIs, API keys"]:::ext
  NODE <-->|WSS JSON-RPC| TUN
  TUN <--> GW
  EXTIN -->|webhooks, MCP events| TUN
  TUN --> ING
  ING --> PG
  PG --> QUA
  QUA --> LLM
  QUA --> PROJ
  PROJ --> SEQ
  SEQ --> PG
  SEQ --> R2
  SEQ -->|deltas| GW
  GW --> BRN
  GW --> HAR
  BRN --> PG
  HAR --> SKL
  HAR --> BRN
  HAR --> LLM
  AMB --> HAR
  HAR --> APR
  APR --> DSP
  DSP --> REG
  DSP --> VLT
  DSP --> EXT
  SBX -.->|tool calls| DSP
  DSP --> AUD
  APR --> AUD
  HAR --> OBS
  classDef app fill:#dbeafe,stroke:#2563eb,color:#0b1b3a,stroke-width:1.5px
  classDef srv fill:#ede9fe,stroke:#6d28d9,color:#1e1338,stroke-width:1.5px
  classDef brain fill:#dcfce7,stroke:#15803d,color:#0b2a16,stroke-width:1.5px
  classDef store fill:#e5e7eb,stroke:#374151,color:#111827,stroke-width:1.5px
  classDef sec fill:#fee2e2,stroke:#b91c1c,color:#3b0a0a,stroke-width:1.5px
  classDef ext fill:#fef3c7,stroke:#b45309,color:#3a2504,stroke-width:1.5px
  classDef later fill:#f3f4f6,stroke:#6b7280,color:#374151,stroke-dasharray:5 3
  classDef gate fill:#ffffff,stroke:#111827,color:#111827,stroke-width:2px
```

Reading it left to right: events enter through Cloudflare into ingest, are read by a tool-less quarantine model, become ordered state in Postgres, and flow back out as deltas to every replica that may see them. Agent work runs in the harness against the brain; every action leaves through approvals and the dispatcher, which checks the pinned tool registry and uses vault credentials. Each box has its own diagram in the sections below.

## Build phases

v0 is built in eleven phases ordered by dependency, not by date; a phase starts only when the phase it depends on has passed its exit gate. Ambient agents come last, as decided. The desktop app grows with each phase: every phase ships the screens for what it built.

```mermaid
%%{init: {"flowchart": {"curve": "basis", "nodeSpacing": 28, "rankSpacing": 42}}}%%
flowchart TB
  P0["<b>P0</b> Foundation"]:::srv
  P1["<b>P1</b> Trust core"]:::sec
  P2["<b>P2</b> Ingest + quarantine"]:::sec
  P3["<b>P3</b> Brain core + sequencer"]:::brain
  P4["<b>P4</b> Local node + sync + retrieval"]:::app
  P5["<b>P5</b> Harness"]:::srv
  P6["<b>P6</b> Plugins"]:::ext
  P7["<b>P7</b> Work + approvals"]:::sec
  P8["<b>P8</b> Brain intelligence"]:::brain
  P9["<b>P9</b> Ambient agents"]:::srv
  P10["<b>P10</b> Production hardening"]:::gate
  V0(("v0 release")):::gate
  A1["After v0<br/>workspace, Code Mode,<br/>volunteer compute, toolsets"]:::later
  V1(("v1<br/>decision API")):::later
  P0 -->|isolation tests green| P1
  P1 -->|audit chain verifies,<br/>no secret in logs| P2
  P2 -->|forged webhooks rejected,<br/>injection corpus passes| P3
  P3 -->|deterministic replay,<br/>stable roots| P4
  P4 -->|repair and revocation<br/>tests pass| P5
  P5 -->|harness evals at pass^k bar| P6
  P6 -->|every plugin smoke-tested,<br/>rug-pull test passes| P7
  P7 -->|sign-off and taint tests pass| P8
  P8 -->|brain evals at bar| P9
  P9 -->|silence and proposal<br/>evals at bar| P10
  P10 -->|restore drill,<br/>security evals| V0
  V0 -.-> A1
  A1 -.-> V1
  classDef app fill:#dbeafe,stroke:#2563eb,color:#0b1b3a,stroke-width:1.5px
  classDef srv fill:#ede9fe,stroke:#6d28d9,color:#1e1338,stroke-width:1.5px
  classDef brain fill:#dcfce7,stroke:#15803d,color:#0b2a16,stroke-width:1.5px
  classDef store fill:#e5e7eb,stroke:#374151,color:#111827,stroke-width:1.5px
  classDef sec fill:#fee2e2,stroke:#b91c1c,color:#3b0a0a,stroke-width:1.5px
  classDef ext fill:#fef3c7,stroke:#b45309,color:#3a2504,stroke-width:1.5px
  classDef later fill:#f3f4f6,stroke:#6b7280,color:#374151,stroke-dasharray:5 3
  classDef gate fill:#ffffff,stroke:#111827,color:#111827,stroke-width:2px
```

| Phase | Builds | Exit gate |
| --- | --- | --- |
| P0 Foundation | Repo and Rust workspace, Docker Compose, CI; migrations with forced row-level security; OAuth sign-in with PKCE; device registration and X25519 keys; `RequestCtx`; Library desktop shell with sign-in | Row-level security isolation tests pass against real Postgres; sign-in works on Windows 11 and Linux |
| P1 Trust core | Gateway (WSS JSON-RPC, entitlements, rate limits, typed errors); authz; vault with envelope encryption; hash-chained audit; tool registry schema with approval tiers; decision log; OpenTelemetry tracing | Audit chain verifier passes; log-redaction test finds no secret; every method rejects without role, scope or plan |
| P2 Ingest and quarantine | GitHub and Slack webhooks; SEP-3415 adapter (webhook mode, poll fallback); signature checks and dedupe; quarantine reader with structured output; taint tags on everything derived from external text | Forged and replayed webhooks rejected; injection corpus produces no instruction-bearing output |
| P3 Brain core | Model relay (locked-mode CLI runners, sealed envelopes, signed results); state projector with schema-checked extraction; entity resolution; bitemporal facts with provenance; sequencer with numbered deltas and state roots; snapshots to R2 | Replaying the event log gives identical state roots; extraction eval at its threshold |
| P4 Local node, sync, retrieval | Keychain session, WebSocket, sync client, SurrealDB replica, root checks and repair, scope keys; local embeddings; hybrid retrieval with reranker; sync status screen | Tampered replica detected and repaired; revoked scope deleted and keys stop; retrieval eval at its threshold |
| P5 Harness | Skill pack loader; conduction with cache-stable prompt layout; orchestration (task graph, decomposability score, single-agent path, advisor routing); synchronizer (blackboard, artifact leases); task state files; evaluator; tool search; budgets and loop detection; run traces | Harness eval suite at its pass^k bar; budget and loop kill tests pass |
| P6 Plugins | Four sign-in modes; dispatcher; tenant OAuth clients; 30 standard plugins; Google Workspace and Slack setup flows; standard MCP add; hash pinning with re-approval; connections screen | Every standard plugin passes its smoke test; changed tool definition is blocked until re-approved |
| P7 Work and approvals | Tasks; sign-off state machine; risk-tiered approvals; taint rule; sign-off inbox; action previews and undo | Sign-off race test passes; tainted run cannot make an external write without approval |
| P8 Brain intelligence | Community summaries; precomputed briefs; department playbooks; God's eye with cited answers; source chips in every answer | Brain eval suite at its thresholds; briefs refresh on new deltas |
| P9 Ambient agents | Ambient engine; stuck-PR trigger; proposals inbox with notify, question and review levels | Silence eval and proposal eval at their thresholds |
| P10 Production hardening | Deploy to the VPS behind Cloudflare; alerts; pgBackRest; restore drill; security eval suite; signed release pipeline; seeded demo company | Restore drill rebuilds the VPS and replicas match roots; security evals pass; all prior gates still green |
| After v0 | Programmer workspace (Monaco); Code Mode sandbox; volunteer compute; design and marketing toolsets; extension registry; server-side vectors | Defined when scheduled |
| v1 | Decision API and decision infrastructure, trained on the v0 decision log | Defined when scheduled |

## Components and contracts

The server is one Rust binary with one crate per component; each member's machine runs the desktop app and a Rust local node. Components talk only through typed traits and JSON-RPC, never through each other's tables.

### On the member's machine

| Component | Language | Owns | Talks to |
| --- | --- | --- | --- |
| Desktop app | TypeScript (Electron, React) | UI: God's eye, briefs, sign-off inbox, tasks, proposals, connections, tool approvals, scope badge, previews, sync status | Local node over JSON-RPC on stdio; never holds tokens |
| Local node | Rust | Session in the OS keychain (`keyring`), the one WebSocket to the gateway, sync, local retrieval | Gateway over WSS (JSON-RPC 2.0); desktop app |
| Sync client | Rust (in local node) | Applies ordered deltas per scope, verifies state roots, loads snapshots, repairs gaps | Sequencer |
| Local replica | SurrealDB embedded | Scope partitions of the state graph, encrypted with server-issued scope keys | Sync client, local retrieval |
| Local embeddings | Rust (`ort` with a small open embedding model) | Embeds replica content; vectors never leave the machine in v0 | Local replica |
| Local retrieval | Rust (in local node) | Hybrid full-text, vector and graph search plus a local cross-encoder reranker over the member's scopes | Local replica, harness context requests |
| Relay worker | Rust (in local node) | Claims model relay jobs for the member's scopes, runs them on the member's local CLIs in locked mode, keeps a warm session per scope and provider, signs results | Relay router, local CLIs |
| Provider runners | Rust (in local node) | Library runners start each official CLI (Codex, Claude Code, Grok Build, Kiro, OpenCode, Cursor, ACP agents), stream their events, resume sessions, apply the member's permissions and report usage to the meter | Harness, relay worker, usage meter |
| Sandbox host (after v0) | Rust (wasmtime running QuickJS) | Runs Code Mode scripts with no network or files; only exit is the dispatcher | Dispatcher |
| Job worker (after v0) | Rust | Claims verifiable jobs (parse, chunk, embed) for scopes the member can access | Job queue |

### On the server (crates in one binary)

| Crate | Owns | Talks to |
| --- | --- | --- |
| `gateway` (axum) | WSS JSON-RPC, session checks, entitlements, rate limits, typed errors; reached only through Cloudflare Tunnel | Every crate through traits in `core` |
| `authz` | Roles, scopes, folds, entitlements; sets Postgres session variables for row-level security | Postgres |
| `ingest` | GitHub and Slack webhooks, SEP-3415 adapter, verification, normalisation, dedupe | Event log |
| `quarantine` | Tool-less model pass over untrusted text; emits schema-checked structured output and taint tags | Model relay or company API key, projector |
| `projector` | Turns quarantined output into entity and fact changes; entity resolution | Sequencer |
| `sequencer` | Single writer per tenant: numbers deltas per scope, writes state tables, computes state roots, pushes deltas, cuts snapshots | Postgres, R2, gateway |
| `brain` | Brain query, hybrid server retrieval, community summaries, briefs, playbooks | Postgres, harness |
| relay | Job queue for brain work, eligible nodes per scope, envelopes sealed to device keys, result checks and sampled re-runs, change detection | Sequencer, brain, gateway |
| `harness` | Conduction, orchestration, synchronizer, agent runs, budgets, evaluator, advisor routing, tool search | Brain, skills, approvals, dispatcher, model relay, model proxy |
| `skills` | Department skill packs: loading, versioning, progressive disclosure | Harness |
| `work` | Tasks, sign-off state machine, approvals with risk tiers, proposals | Harness, dispatcher, audit |
| `ambient` | Triggers over deltas and schedules; writes proposals | Harness, work |
| `registry` | Tool definitions per connection, hash pins, approval tiers, re-approval on change | Dispatcher, work |
| `dispatch` (rmcp) | Every outbound call: checks scope, tier, taint and approval, then calls the plugin with vault credentials | Registry, vault, audit, plugins |
| `connections` | Four sign-in modes, OAuth flows, tenant OAuth clients, per-user tokens | Vault, registry |
| `vault` | Envelope encryption of tokens, OAuth client secrets, model keys and scope keys | Postgres (ciphertext only) |
| `audit` | Hash-chained, insert-only log of every decision and side effect | Postgres |
| `telemetry` | Run traces (model time vs tool time), decision log, eval runner | Postgres, OpenTelemetry |
| `server` | Binary wiring and configuration | All |

**Contract rules:**

- Crates talk only through traits in `core`; no crate reads another crate's tables.
- Every call carries a `RequestCtx` (tenant, principal, scopes, plan, taint, trace id); nothing that touches data runs without one.
- Only the sequencer writes state tables, so ordering and state roots are always consistent.
- Clients propose, the server decides: replicas never write state; they submit actions the server validates and sequences.
- Only the quarantine crate sends untrusted text to a model, and that model call has no tools.
- Only the dispatcher calls plugins; nothing else holds a Library credential. Coding agents keep their own provider sign-in and act outside their worktree only with the member's permission (see Coding agents' own tools).
- The server stores no embeddings in v0; vectors live only in local replicas.
- All types that cross to the app are defined in Rust and exported to TypeScript with ts-rs.

## Desktop app and local node

The desktop app is only the interface; the local node owns the session, the network link, the replica and all local compute, so the app never touches a token or the network.

```mermaid
%%{init: {"flowchart": {"curve": "basis", "nodeSpacing": 28, "rankSpacing": 42}}}%%
flowchart TB
  subgraph APP["Desktop app, sandboxed Electron renderer"]
    direction LR
    UI1["God's eye<br/>+ briefs"]:::app
    UI2["Sign-off inbox<br/>+ approvals"]:::app
    UI3["Tasks<br/>+ agent runs"]:::app
    UI4["Proposals<br/>inbox"]:::app
    UI5["Connections<br/>+ tool approvals"]:::app
    UI6["Scope badge, previews,<br/>sources, undo"]:::app
    UI7["Sync status"]:::app
  end
  BR["Allowlisted IPC bridge<br/>validated payloads"]:::sec
  UI1 & UI2 & UI3 & UI4 & UI5 & UI6 & UI7 --> BR
  subgraph NODE["Local node, Rust process"]
    RPC["stdio JSON-RPC server"]:::app
    subgraph NET["Session and network"]
      direction LR
      SES["Session<br/>keychain tokens, device key"]:::sec
      WS["WSS client<br/>one connection"]:::app
      PROX["remote.* proxy"]:::app
    end
    subgraph DATA["Replica and retrieval"]
      direction LR
      SYN["Sync client<br/>apply, verify root, repair"]:::app
      KEY["Scope key store<br/>X25519 unwrap"]:::sec
      REP[("SurrealDB replica<br/>one DB per scope")]:::store
      EMB["Embedder<br/>ort"]:::app
      RET["Hybrid retrieval<br/>FTS + HNSW + graph"]:::app
      RR["Cross-encoder<br/>reranker"]:::app
    end
    SBX["Sandbox host<br/>after v0"]:::later
    JOB["Job worker<br/>after v0"]:::later
  end
  GW["Gateway via Cloudflare"]:::sec
  BR <--> RPC
  RPC --> RET
  RPC --> PROX
  RPC --> SYN
  PROX --> WS
  SES --> WS
  WS --> SYN
  SYN --> KEY
  SYN --> REP
  REP --> EMB
  EMB --> REP
  RET --> REP
  RET --> RR
  SBX -.-> PROX
  JOB -.-> WS
  WS <--> GW
  classDef app fill:#dbeafe,stroke:#2563eb,color:#0b1b3a,stroke-width:1.5px
  classDef srv fill:#ede9fe,stroke:#6d28d9,color:#1e1338,stroke-width:1.5px
  classDef brain fill:#dcfce7,stroke:#15803d,color:#0b2a16,stroke-width:1.5px
  classDef store fill:#e5e7eb,stroke:#374151,color:#111827,stroke-width:1.5px
  classDef sec fill:#fee2e2,stroke:#b91c1c,color:#3b0a0a,stroke-width:1.5px
  classDef ext fill:#fef3c7,stroke:#b45309,color:#3a2504,stroke-width:1.5px
  classDef later fill:#f3f4f6,stroke:#6b7280,color:#374151,stroke-dasharray:5 3
  classDef gate fill:#ffffff,stroke:#111827,color:#111827,stroke-width:2px
```

- **Process model:** the Electron main process starts the local node as a child process and talks to it over stdio; the renderer has `contextIsolation` and `sandbox` on, `nodeIntegration` off, a strict content security policy and no remote content. The Rust node owns provider processes. Desktop communication needs no local listening port.
- **Session:** tokens and the device's private keys (X25519 for sealing, Ed25519 for signing) are stored only in the OS keychain through `keyring`: Windows Credential Manager on Windows, the Secret Service (GNOME Keyring or KWallet) on Linux. The node loads a key into memory only to use it and zeroises it afterwards. The keychain protects keys per OS user, so any process running as that user can read them; the threat model assumes the member's own account is not compromised. Access tokens refresh in the node.
- **Replica:** one SurrealDB database per scope inside a tenant namespace, so a scope can be wiped or re-keyed alone.
- **Local retrieval:** members' questions about their own scopes run here, offline-capable; the harness can also request a context slice from a member's node when that member is the requester.
- **Reranker:** a small cross-encoder in `ort` reranks the top candidates from full-text, vector and graph search before results go into context.
- **Confidence UI:** every agent answer shows source chips; every pending action shows a preview of exactly what will happen; the scope badge shows which scopes the current agent can read; reversible actions offer undo.

### Platforms and packaging

Windows comes first, then Linux; macOS comes after v0. Every phase's exit gate that names platforms means Windows 11 and Linux.

| | Windows | Linux |
| --- | --- | --- |
| Minimum | Windows 11 x64 | x64, Ubuntu LTS and Debian (glibc) |
| Package | MSIX family package (built as `.appx` by electron-builder), published through the Microsoft Store | `.deb` and AppImage |
| Signing | The Store signs the package at no cost; the local node binary ships inside the package, so it is covered too | None needed; checksums published with each release |
| Updates | Through the Store | `.deb` through the package manager; AppImage through its own update check |
| Company rollout | Intune deploys Store apps | The company's own package tooling |
| Keychain | Credential Manager | Secret Service; the node refuses to sign in without one and says why |
| Disk encryption check | BitLocker or Windows Device encryption | LUKS (dm-crypt) on the volume holding the replica |

- **Store packaging:** the app is a full-trust packaged desktop app. MSIX redirects a packaged process's writes to AppData and parts of the registry into a private location, and child processes inherit this. The provider runners must be tested to confirm each CLI they start (Claude Code, Codex, Kiro and the rest) sees the member's real configuration and sign-in; Windows 11 lets a package turn the redirection off, which is the fallback.
- **Disk encryption check without admin rights:** the usual tools (`manage-bde`, the BitLocker WMI class) need an administrator, and members are often not administrators. The node must find the volume's protection state without elevation; until that method is proven, this is a P4 spike. If the state cannot be read, the node refuses to sync and tells the member.
- **Corporate networks:** the node honours the system proxy settings (including PAC files) and trusts the OS certificate store, so its WebSocket works behind proxies that inspect TLS.
- **Starting CLIs on Windows:** many CLIs install as `.cmd` or `.ps1` shims. The runners resolve the real executable where one exists and otherwise start the shim through `cmd.exe` with strict argument quoting, never by building a shell string.
- **Paths:** git long paths are enabled, and worktrees use short base paths, because Windows still limits many tools to 260 characters.
- **Antivirus and EDR:** company security tools inspect unsigned or unusual child processes. The node is signed inside the package, starts only the CLIs a member enabled, and logs each start, so security teams can allow it by publisher.

## Gateway and request path

Every call passes the same five checks in order, and the database checks scope a second time, so a bug in one layer cannot leak data.

```mermaid
%%{init: {"sequence": {"showSequenceNumbers": true, "mirrorActors": false, "messageAlign": "left"}}}%%
sequenceDiagram
  autonumber
  box rgb(219,234,254) Member side
    participant N as Local node
  end
  box rgb(254,243,199) Edge
    participant CF as Cloudflare Tunnel
  end
  box rgb(237,233,254) Server
    participant G as Gateway
    participant A as Authz
    participant H as Handler crate
    participant P as Postgres (FORCE RLS)
    participant T as Telemetry + audit
  end
  N->>CF: WSS JSON-RPC request (access token, idempotency key)
  CF->>G: forward (no inbound ports on the VPS)
  Note over G: Check 1: verify token signature + expiry + device
  G->>G: verify token
  Note over G: Check 2: rate limit per user and tenant, size limit
  G->>G: rate limit
  G->>A: Check 3: role + scope + plan required by method
  A-->>G: RequestCtx (tenant, principal, scopes, plan, taint, trace id)
  Note over G: Check 4: idempotency, a replay returns the first result
  G->>H: Check 5: call handler with RequestCtx
  H->>P: SET LOCAL app.tenant_id, app.user_id, app.scope_ids
  P-->>H: rows allowed by policy only
  H-->>G: typed result or typed error
  G->>T: span + audit row when state or side effect changed
  G-->>N: JSON-RPC response
```

- **Method declarations:** every method declares its role, scope and plan requirement in Rust; the gateway rejects before the handler runs.
- **Audit before effect:** every write is recorded in the audit log before its handler runs, so no change can happen unaudited; if the audit log is unavailable the write is refused. A replayed write is not audited twice.
- **Context lifetime:** a connection reuses its context for at most 30 seconds, then roles, scopes and the device are checked again, so a revoked device or removed scope stops working within that time and its socket is closed.
- **Transport:** the access token travels in an `Authorization: Bearer` header on the WebSocket upgrade, never in the URL; the node sends `X-Library-Protocol: 1`, and a mismatch is refused with a message to update. Messages are text frames of at most 1 MB.
- **Database role:** the runtime connects as `app_rw`, which is not the table owner and has no BYPASSRLS; every table uses FORCE ROW LEVEL SECURITY; policies check tenant and scope.
- **Errors:** typed (code, message, retryable); no stack traces or SQL leave the server.
- **Versioning:** the protocol is versioned (`v1`); incompatible app or node versions are refused at connect.
- **Push:** the gateway pushes notifications on the same socket (deltas, approvals, run updates; full list under API).

## Ingest and event adapter

Every external event enters through one ingest path that verifies, deduplicates and commits it before anything reads it; the text inside is untrusted from that moment on.

```mermaid
%%{init: {"flowchart": {"curve": "basis", "nodeSpacing": 28, "rankSpacing": 42}}}%%
flowchart LR
  subgraph SRC["Sources"]
    direction TB
    GH["GitHub App webhook"]:::ext
    SL["Slack Events API<br/>tenant's internal app"]:::ext
    MCP["MCP server<br/>with SEP-3415 events"]:::ext
    POLL["MCP server<br/>without events"]:::ext
  end
  SUB["Subscription manager<br/>events/subscribe,<br/>renew before expiry"]:::srv
  PA["Poll adapter<br/>diff tools/resources"]:::srv
  subgraph ING["Ingest crate"]
    direction TB
    V1["HMAC-SHA256<br/>X-Hub-Signature-256"]:::sec
    V2["Slack signing secret v0<br/>5-minute window"]:::sec
    V3["Standard Webhooks<br/>signature"]:::sec
    NORM["Normalise to internal event<br/>map connection to tenant + scope"]:::srv
    DED["Insert with unique<br/>tenant_id, source, external_id"]:::srv
    ACK["2xx only after commit"]:::srv
  end
  EV[("events<br/>append only, taint=external")]:::store
  Q["Quarantine reader"]:::sec
  GH --> V1
  SL --> V2
  MCP --> V3
  SUB --> MCP
  POLL --> PA
  PA --> NORM
  V1 & V2 & V3 --> NORM
  NORM --> DED
  DED --> ACK
  DED --> EV
  EV --> Q
  classDef app fill:#dbeafe,stroke:#2563eb,color:#0b1b3a,stroke-width:1.5px
  classDef srv fill:#ede9fe,stroke:#6d28d9,color:#1e1338,stroke-width:1.5px
  classDef brain fill:#dcfce7,stroke:#15803d,color:#0b2a16,stroke-width:1.5px
  classDef store fill:#e5e7eb,stroke:#374151,color:#111827,stroke-width:1.5px
  classDef sec fill:#fee2e2,stroke:#b91c1c,color:#3b0a0a,stroke-width:1.5px
  classDef ext fill:#fef3c7,stroke:#b45309,color:#3a2504,stroke-width:1.5px
  classDef later fill:#f3f4f6,stroke:#6b7280,color:#374151,stroke-dasharray:5 3
  classDef gate fill:#ffffff,stroke:#111827,color:#111827,stroke-width:2px
```

- **Sources in v0:** a native adapter for every catalog plugin whose events we can take in directly (signed webhooks or push). GitHub (our GitHub App, one webhook secret) and Slack (each tenant's internal Slack app, its signing secret kept per tenant in the vault and matched by app and team id) come first, then Google Workspace (Drive and Calendar push), Linear, Notion, Sentry, Atlassian, HubSpot, Box, Asana, monday.com, Airtable, Attio, Intercom, Stripe, Vercel and Webflow, each checked against the vendor's webhook docs as it is built. Anything else connects as a custom event source: an MCP server with events (SEP-3415), the poll fallback, or a generic signed webhook per connection with its secret in the vault. Native adapters keep being added one by one.
- **SEP-3415 adapter:** speaks `events/list`, `events/subscribe`, `events/unsubscribe`, `events/poll` and `events/stream` with servers that support MCP Events; webhook delivery is the default mode; the subscription manager renews subscriptions before they expire.
- **Poll fallback:** for servers without events, the adapter polls the server's list tools or resources on a schedule and emits an event for each change it detects.
- **Ordering and duplicates:** delivery can repeat or arrive out of order; the unique key drops repeats, and the projector orders by the source's own timestamp or sequence where one exists.
- **Limits:** body size limits per source; processing is asynchronous after the commit, so webhooks are answered fast.
- **Taint:** every event row carries `taint = external`; anything derived from it inherits that taint (see Security model).

## Company brain

The brain is a scoped, bitemporal knowledge graph built only from the event log, with four memory tiers on top; it never hands an agent more than a small, cited slice, and every claim it makes links back to a source.

```mermaid
%%{init: {"flowchart": {"curve": "basis", "nodeSpacing": 28, "rankSpacing": 42}}}%%
flowchart TB
  EV[("Event log")]:::store
  X["Extraction pipeline"]:::sec
  subgraph TIERS["Memory tiers"]
    direction LR
    WM["Working memory<br/>the run's context window"]:::brain
    EP["Episodic<br/>run logs, progress files,<br/>decisions"]:::brain
    SEM["Semantic<br/>entities + bitemporal<br/>facts graph"]:::brain
    PRO["Procedural<br/>skill packs +<br/>department playbooks"]:::brain
  end
  subgraph DERIVED["Derived layers"]
    direction LR
    CS["Community summaries<br/>per scope"]:::brain
    BF["Precomputed briefs<br/>per leader and department"]:::brain
  end
  REF["Reflector"]:::srv
  CUR["Curator"]:::srv
  RET["Retrieval pipeline"]:::srv
  PACK["Slice packer<br/>budget, citations, pointers"]:::srv
  GE["God's eye"]:::app
  EV --> X
  X --> SEM
  SEM --> CS
  CS --> BF
  EP --> REF
  REF --> CUR
  CUR --> PRO
  SEM --> RET
  CS --> RET
  PRO --> RET
  EP --> RET
  RET --> PACK
  PACK --> WM
  BF --> GE
  RET --> GE
  classDef app fill:#dbeafe,stroke:#2563eb,color:#0b1b3a,stroke-width:1.5px
  classDef srv fill:#ede9fe,stroke:#6d28d9,color:#1e1338,stroke-width:1.5px
  classDef brain fill:#dcfce7,stroke:#15803d,color:#0b2a16,stroke-width:1.5px
  classDef store fill:#e5e7eb,stroke:#374151,color:#111827,stroke-width:1.5px
  classDef sec fill:#fee2e2,stroke:#b91c1c,color:#3b0a0a,stroke-width:1.5px
  classDef ext fill:#fef3c7,stroke:#b45309,color:#3a2504,stroke-width:1.5px
  classDef later fill:#f3f4f6,stroke:#6b7280,color:#374151,stroke-dasharray:5 3
  classDef gate fill:#ffffff,stroke:#111827,color:#111827,stroke-width:2px
```

### Fact model

- **Entities:** people, repos, PRs, issues, channels, projects, decisions, customers, documents; each with a kind, name, summary and external ids.
- **Facts:** subject, relation, object and a plain statement. Each fact has two time axes: `valid_from` and `valid_to` (when it was true in the world) and `recorded_at` and `retracted_at` (when the brain learned or withdrew it). A contradiction closes the old fact and opens a new one; nothing is overwritten.
- **Provenance:** every fact carries `source_event_id`, `source_ref` (link, title, time), `extractor_version`, `confidence` and `taint`; every answer built from facts cites them.
- **Point-in-time reads:** "what did we know on date X" filters on `recorded_at`; "what was true on date X" filters on `valid_from` and `valid_to`.

### Extraction pipeline

```mermaid
%%{init: {"flowchart": {"curve": "basis", "nodeSpacing": 28, "rankSpacing": 42}}}%%
flowchart TB
  EV[("events<br/>taint=external")]:::store
  Q["Quarantine model<br/>no tools"]:::sec
  J["Structured output<br/>entities, relations,<br/>statements, source spans"]:::srv
  S{"JSON schema<br/>valid?"}:::gate
  DL[("Dead letter<br/>+ alert")]:::store
  ER["Entity resolution"]:::brain
  M1["Attach to<br/>existing entity"]:::brain
  M2["Attach +<br/>record alias"]:::brain
  MP["Merge proposal<br/>for review"]:::app
  NE["New entity"]:::brain
  CF["Contradiction check<br/>against open facts"]:::brain
  OPS["Entity and fact ops<br/>with provenance"]:::brain
  SEQ["Sequencer<br/>numbered delta + state root"]:::srv
  EV --> Q --> J --> S
  S -->|no| DL
  S -->|yes| ER
  ER -->|external id match| M1
  ER -->|alias match| M2
  ER -->|fuzzy match| MP
  ER -->|no match| NE
  M1 & M2 & NE --> CF
  CF --> OPS --> SEQ
  classDef app fill:#dbeafe,stroke:#2563eb,color:#0b1b3a,stroke-width:1.5px
  classDef srv fill:#ede9fe,stroke:#6d28d9,color:#1e1338,stroke-width:1.5px
  classDef brain fill:#dcfce7,stroke:#15803d,color:#0b2a16,stroke-width:1.5px
  classDef store fill:#e5e7eb,stroke:#374151,color:#111827,stroke-width:1.5px
  classDef sec fill:#fee2e2,stroke:#b91c1c,color:#3b0a0a,stroke-width:1.5px
  classDef ext fill:#fef3c7,stroke:#b45309,color:#3a2504,stroke-width:1.5px
  classDef later fill:#f3f4f6,stroke:#6b7280,color:#374151,stroke-dasharray:5 3
  classDef gate fill:#ffffff,stroke:#111827,color:#111827,stroke-width:2px
```

- The quarantine model sees only the event text and the output schema; it has no tools and its output cannot carry instructions forward, only typed fields. It runs as a model relay job in locked mode on a member's local CLI, under the strictest rules, or on the company API key on the server.
- Entity resolution attaches automatically only on official ids issued by the source system: GitHub numeric user id, Slack user id, a verified email, and the ids Google, Linear, Atlassian and other plugins issue. The entity_aliases table and fuzzy name or embedding matches never attach on their own; they create a merge proposal that a person confirms by linking the official ids. Every action (assigning, mentioning, messaging, permission checks) runs against official ids, never names or aliases. Merges and splits are themselves sequenced ops, so they replay.
- Projection is idempotent on `source_event_id` and `extractor_version`; re-running extraction with a new version produces a clean set of fact changes.

### Retrieval pipeline

```mermaid
%%{init: {"flowchart": {"curve": "basis", "nodeSpacing": 28, "rankSpacing": 42}}}%%
flowchart TB
  QY["Question or task<br/>+ scope set + token budget"]:::app
  PL["Query plan"]:::srv
  subgraph CAND["Candidates, in parallel"]
    direction LR
    FTS["Full-text<br/>BM25"]:::brain
    VEC["Vector search<br/>local replica only"]:::brain
    GR["Graph expansion<br/>1-2 hops"]:::brain
    SUM["Community summaries<br/>global questions"]:::brain
  end
  FU["Reciprocal rank fusion"]:::srv
  RR["Reranker"]:::srv
  PK["Slice packer"]:::srv
  OUT["Cited slices + pointers<br/>within budget"]:::app
  QY --> PL
  PL --> FTS & VEC & GR & SUM
  FTS & VEC & GR & SUM --> FU
  FU --> RR --> PK --> OUT
  classDef app fill:#dbeafe,stroke:#2563eb,color:#0b1b3a,stroke-width:1.5px
  classDef srv fill:#ede9fe,stroke:#6d28d9,color:#1e1338,stroke-width:1.5px
  classDef brain fill:#dcfce7,stroke:#15803d,color:#0b2a16,stroke-width:1.5px
  classDef store fill:#e5e7eb,stroke:#374151,color:#111827,stroke-width:1.5px
  classDef sec fill:#fee2e2,stroke:#b91c1c,color:#3b0a0a,stroke-width:1.5px
  classDef ext fill:#fef3c7,stroke:#b45309,color:#3a2504,stroke-width:1.5px
  classDef later fill:#f3f4f6,stroke:#6b7280,color:#374151,stroke-dasharray:5 3
  classDef gate fill:#ffffff,stroke:#111827,color:#111827,stroke-width:2px
```

- **Where it runs:** members' questions run on their local node (full-text, vectors, graph, local reranker). God's eye retrieval runs on the server across every scope the leader holds (full-text, graph, community summaries, then the same small reranker on CPU), and the answer is written on the leader's own machine through the model relay, so no laptop needs every department's data and the server needs no model.
- **Budgets:** the slice packer fits results to the caller's token budget; subagents return 1,000 to 2,000 tokens to their parent.
- **Restorable compression:** a slice that does not fit is replaced by its pointer (entity id or URL), which the agent can expand later; nothing is summarised away without a way back.
- **Untrusted marking:** slices derived from external text arrive in delimited blocks marked untrusted and carry their taint into the run.

### Community summaries

- The entity graph of each scope is clustered (Leiden), and a model writes one summary per community with citations to its facts.
- A summary is rewritten only when its community changes materially (see Change detection); there is no schedule.
- Summaries answer company-wide questions cheaply: God's eye reads summaries first and drills into facts only where needed.

### Precomputed briefs (change-driven)

- A brief per leader and per department is written from community summaries, recent deltas and open tasks before anyone asks, but only when something it covers has changed.
- Material changes in a brief's scopes mark it stale; stale briefs refresh in priority order through the model relay, so God's eye opens on a current brief instantly.
- Briefs cite their facts like any answer. Precomputed briefs are a higher-tier feature; base tiers get briefs on demand.

### Change detection

Summaries and briefs change only when the company changes. Nothing refreshes on a timer, so a quiet day costs no tokens.

- **Change score:** every delta that touches a community adds to its score: a decision or a status change 5, a retracted or contradicted fact 4, a new entity 3, a new fact 1, an edited statement 0.5. Reactions, views and bot noise are dropped at ingest and score nothing.
- **Novelty check:** a new fact that repeats one the summary already cites (same subject and relation, near-identical statement by its text fingerprint) scores 0. The node that takes the job checks again with local embeddings and returns a no-op if nothing is new.
- **Trigger:** a summary is rewritten when its score reaches 10, or straight away when a decision fact changes, after 15 quiet minutes so a burst of activity causes one rewrite.
- **Incremental rewrite:** the job gets the previous summary and only the changed facts, never the whole community, so cost follows the size of the change.
- **Briefs:** a brief refreshes only when a summary it cites was rewritten, a task it lists changes state or an approval it shows is decided. With no change, God's eye shows the current brief marked with the time of the last material change, and spends nothing.

### Department playbooks

```mermaid
%%{init: {"flowchart": {"curve": "basis", "nodeSpacing": 28, "rankSpacing": 42}}}%%
flowchart LR
  RUN["Agent run<br/>trace + evaluator result"]:::srv
  RF["Reflector<br/>lessons from success and failure"]:::srv
  TNT{"Run read<br/>untrusted input?"}:::gate
  PEND["Item waits for<br/>department lead approval"]:::sec
  CU["Curator<br/>incremental ops only"]:::srv
  PB[("Playbook items<br/>per department")]:::store
  RET["Retrieved into<br/>skill pack context"]:::brain
  LEAD["Department lead"]:::app
  RUN --> RF
  RF --> TNT
  TNT -->|yes| PEND
  TNT -->|no| CU
  PEND --> PB
  RF --> CU
  CU -->|add item| PB
  CU -->|bump helpful or<br/>harmful counter| PB
  CU -->|deprecate item| PB
  PB --> RET
  LEAD -->|edit, pin, delete| PB
  classDef app fill:#dbeafe,stroke:#2563eb,color:#0b1b3a,stroke-width:1.5px
  classDef srv fill:#ede9fe,stroke:#6d28d9,color:#1e1338,stroke-width:1.5px
  classDef brain fill:#dcfce7,stroke:#15803d,color:#0b2a16,stroke-width:1.5px
  classDef store fill:#e5e7eb,stroke:#374151,color:#111827,stroke-width:1.5px
  classDef sec fill:#fee2e2,stroke:#b91c1c,color:#3b0a0a,stroke-width:1.5px
  classDef ext fill:#fef3c7,stroke:#b45309,color:#3a2504,stroke-width:1.5px
  classDef later fill:#f3f4f6,stroke:#6b7280,color:#374151,stroke-dasharray:5 3
  classDef gate fill:#ffffff,stroke:#111827,color:#111827,stroke-width:2px
```

- Playbooks are lists of small items, never one document; the curator applies add, counter and deprecate ops so a playbook cannot collapse into a vague rewrite.
- Items are scoped to their department and retrieved into context like facts, ranked by relevance and helpful-minus-harmful score.
- Lessons from runs that read untrusted input wait for a department lead's approval, so injected text cannot plant instructions in a playbook.

## Sync engine

Sync works like a chain without consensus: the sequencer is the single writer per tenant, every change is a numbered delta per scope with a state root, and replicas apply deltas in order, verify, and repair themselves from snapshots.

```mermaid
%%{init: {"sequence": {"showSequenceNumbers": true, "mirrorActors": false, "messageAlign": "left"}}}%%
sequenceDiagram
  autonumber
  box rgb(237,233,254) Server
    participant S as Sequencer
    participant P as Postgres
    participant G as Gateway
  end
  box rgb(229,231,235) Storage
    participant R as R2
  end
  box rgb(219,234,254) Member machine
    participant N as Local node
    participant D as SurrealDB replica
  end
  S->>P: one transaction: state rows + delta(scope, seq, ops, state_root)
  S->>R: snapshot on schedule or after a large batch
  N->>G: sync.subscribe(scope, applied_seq, state_root) per scope
  G->>G: user still holds scope?
  alt far behind or new device
    G-->>N: sync.snapshot link (short-lived R2 URL)
    N->>R: download snapshot
    N->>D: load snapshot, set applied_seq
  end
  G-->>N: missing deltas in order, then live sync.delta pushes
  N->>D: apply each delta in one local transaction
  N->>N: recompute root = SHA-256(previous root || canonical delta)
  alt root mismatch
    N->>D: discard scope partition
    N->>G: reload from snapshot
  end
  G-->>N: scope.revoked
  N->>D: delete scope partition, drop scope key
```

- **State roots:** each delta's root is `SHA-256(previous root || canonical delta)`. Two replicas with the same root at the same sequence have applied exactly the same history. A Merkle tree over state, for proving single facts, is a later upgrade.
- **What deltas carry:** entity, fact, summary and playbook changes with statements and source references (link, title, time), never raw event bodies. Replicas stay small and hold less sensitive material.
- **Scope keys:** each scope's replica is encrypted at rest with a scope key; the server wraps it to the device's X25519 public key; keys rotate, and revoked users stop receiving them.
- **Cursors:** `replica_cursors` records each device's applied sequence and root, so drift is visible on the server.
- **Offline:** an offline node catches up from its cursor on reconnect.
- **Writes from clients:** replicas never write state; the node submits actions through the gateway, and only the sequencer turns accepted actions into deltas.

## Core runtime (harness)

The harness is everything around the model except its weights: prompts and skill packs, tools, infrastructure, orchestration logic, hooks and model configuration. Library IDE runs every department on one harness; conduction moves context, orchestration plans and routes, and the synchronizer keeps parallel work consistent.

```mermaid
%%{init: {"flowchart": {"curve": "basis", "nodeSpacing": 28, "rankSpacing": 42}}}%%
flowchart TB
  SK["Skill packs"]:::srv
  BRN["Company brain"]:::brain
  subgraph H["Harness crate, compiled into server and local node"]
    subgraph CON["Conduction"]
      direction LR
      CA["Context assembler<br/>cache-stable layout"]:::srv
      MSG["Typed messages<br/>between components"]:::srv
      SR["Subagent returns<br/>1-2K tokens + pointers"]:::srv
    end
    subgraph ORC["Orchestration"]
      direction LR
      PLN["Planner<br/>task graph"]:::srv
      DEC["Decomposability<br/>score"]:::srv
      RT["Router<br/>executor + advisor model"]:::srv
      BUD["Budgets +<br/>loop detection"]:::sec
    end
    subgraph SYN["Synchronizer"]
      direction LR
      BB["Blackboard<br/>on the task's state"]:::srv
      LS["Artifact leases<br/>one writer"]:::srv
      CK["Checkpoints +<br/>final merge"]:::srv
    end
    subgraph SUP["Support"]
      direction LR
      EVA["Evaluator<br/>separate context,<br/>written criteria"]:::srv
      TS["Tool search<br/>over the registry"]:::srv
      TF["Task state files<br/>task list + progress log"]:::srv
      HK["Hooks<br/>taint, approvals,<br/>tracing, decision log"]:::sec
    end
  end
  LLM["Model proxy<br/>tenant key"]:::ext
  DSP["Dispatcher"]:::sec
  OBS["Traces +<br/>decision log"]:::srv
  APR["Approvals"]:::sec
  SK --> CA
  BRN --> CA
  CA --> RT
  RT --> LLM
  PLN --> DEC
  DEC --> RT
  RT --> TS
  TS --> DSP
  LS --> BB
  EVA --> TF
  HK --> OBS
  HK --> APR
  classDef app fill:#dbeafe,stroke:#2563eb,color:#0b1b3a,stroke-width:1.5px
  classDef srv fill:#ede9fe,stroke:#6d28d9,color:#1e1338,stroke-width:1.5px
  classDef brain fill:#dcfce7,stroke:#15803d,color:#0b2a16,stroke-width:1.5px
  classDef store fill:#e5e7eb,stroke:#374151,color:#111827,stroke-width:1.5px
  classDef sec fill:#fee2e2,stroke:#b91c1c,color:#3b0a0a,stroke-width:1.5px
  classDef ext fill:#fef3c7,stroke:#b45309,color:#3a2504,stroke-width:1.5px
  classDef later fill:#f3f4f6,stroke:#6b7280,color:#374151,stroke-dasharray:5 3
  classDef gate fill:#ffffff,stroke:#111827,color:#111827,stroke-width:2px
```

### Placement

- The harness is one Rust crate compiled into both the server binary and the local node.
- Base tiers run agents in the member's local node; higher tiers also run server-side and ambient agents.
- In both places, every tool call goes through the server dispatcher, so no plugin credential reaches a machine. Which model a step runs on follows Model access, below.
- Runs are persisted state machines (`runs`, `run_steps`); a crash resumes from the last checkpoint, and a run waiting days for an approval holds no worker.

### Model access

Library IDE ships no models of its own in v0. Local CLI mode is the primary way to work. Members install the official CLIs on their own machines. API keys are the second way. Models on credit, sold by Library IDE, come later through the same router.

**One interface for coding agents.** Members choose a provider, model and available options in the same agent panel. The panel sends session requests to the Rust node. Each runner translates its provider’s events into common messages for text, tool activity, file changes, permission requests, errors and completion. Keep provider commands and protocol parsing in Rust. Show only controls the selected provider supports. A shared interface does not imply that sessions can move between providers.

**Two meanings of harness.** A provider harness is a way to run one provider, such as an interactive coding session or a restricted extraction process. The Library harness is the shared Rust runtime planned for department work. It coordinates tasks, tools, checks and approvals. Supporting a coding session alone does not qualify a provider for restricted work. See ADR 0014.

**Current coverage.** Kiro and Grok share the coding panel. Both the panel and the Rust node still name these providers explicitly. The target is for the panel to use capabilities reported by the node so another provider can use the same controls. The wider provider list and shared department runtime below describe the intended product.

- **Local CLI mode (primary):** the local node drives each provider's official CLI or SDK on the member's machine. Target providers include Codex, Claude Code, Grok Build, Kiro, OpenCode, Cursor and agents on the ACP registry. Library IDE never reads or forwards a subscription's login token; it starts the provider's own tool, which keeps the member inside that provider's terms.
- **API keys:** members or admins can add provider API keys. A personal key stays in the member's OS keychain and runs through the local node; a company key sits in the vault and runs through the gateway's model proxy.
- **Models on credit (later):** Library IDE sells model usage on credit through the same router; the API-key budgets below become the base for it.
- **Both at once:** CLIs and keys work independently and together. The router treats every connected CLI and key as a model source with its capabilities, limits and cost, and picks by task type, capability needed, data scope and remaining headroom. Every choice goes to the decision log.
- **Limits and fallback:** when a subscription hits its limit, the run pauses and resumes when the limit resets, or moves to another source the member allowed. Provider rules for programmatic use of subscriptions changed several times during 2026 (Claude plans now draw programmatic use from a separate monthly credit), so every job type must also be able to run on an API key.
- **Usage meter:** local CLI runs have no budget. A meter shows use per member, provider, department and job type: runs, time, tokens where the CLI reports them, and how close each subscription is to its limits, including Claude's programmatic credit. It sits in Settings and the top bar.
- **Brain work** (extraction, community summaries, briefs, God's eye answers, ambient proposals) runs through the model relay below, on members' local CLIs. A company API key, when set, lets the server take relay jobs too.
- **Quality bar:** results must be no worse than Claude Code or Codex. Coding tasks go to the provider's own coding agent, whose harness is tuned for its models, wrapped in Library IDE's context, leases, approvals and evaluator. The coding agent keeps its own tools only within the member's permissions (see Security model: Coding agents' own tools). Other departments run on Library IDE's own harness.
- **Where prompts come from:** internal prompts and harness patterns are studied from open-licensed projects: OpenAI Codex CLI (Apache-2.0), OpenCode (MIT), Gemini CLI (Apache-2.0), Cline (Apache-2.0), Goose (Apache-2.0), Aider (Apache-2.0), Pi and Orca (MIT). Anything copied keeps its license notice; leaked prompts from closed products are never used.
- **From Orca** (Stably AI, YC W22, MIT): one git worktree per agent, several accounts per provider with usage tracking, a CLI that lets agents drive the IDE (open projects, create worktrees, post progress), comments on AI diffs sent back to the agent, and remote worktrees over SSH.

### Model relay

Brain work runs on members' own local CLIs and moves between machines the way mail moves between relays. The server queues each job as a sealed envelope and delivers it to a node that may read the job's scope; the node runs it on its member's CLI, and the signed result comes back to be checked, sequenced and synced to every replica. Only the processing moves: data never reaches a machine whose member could not already read it. As in federated learning, raw data stays where it is allowed to be, but nothing is trained; the relay only runs jobs. It is built in P3 alongside extraction.

```mermaid
sequenceDiagram
  participant SQ as Sequencer and job queue
  participant RT as Relay router
  participant N as Eligible member's node
  participant CLI as Member's local CLI, locked mode
  participant R as Every replica
  SQ->>RT: job: scope, kind, input refs, schema, idempotency key
  RT->>N: offer to nodes that can read the scope and run an allowed provider
  N->>RT: claim
  RT->>N: envelope sealed to the device key
  N->>CLI: capsule and input, tools off, empty folder
  CLI-->>N: structured output
  N->>SQ: result signed with the device key
  SQ->>SQ: check signature, schema, scope and taint, then re-run a sample on a second node
  SQ->>R: deltas: facts, summaries, briefs
```

- **Jobs:** extraction, community summaries, briefs, God's eye answers and ambient proposals. Each job carries its scope, kind, input references, output schema, idempotency key and the change that caused it. Every state change is a delta in relay_jobs, so a job survives any machine going offline.
- **Who can take a job:** like mail records for a domain, each scope has a set of eligible nodes: devices of members who can read that scope, have opted in and run a provider the admin allows for that scope. Sealed scopes go only to their own members. Envelopes are sealed to the claiming device's X25519 key.
- **Raw text:** extraction envelopes carry the raw event text, which never enters a replica; the node deletes it when the job ends.
- **Continuation:** a provider's session lives on one machine and cannot move to another, so continuity lives in the synced state, not in the CLI session. Each job carries a capsule (the stable prompt prefix, the scope's current summaries and the job's checkpoint), and any eligible node continues from the last synced checkpoint. On one machine, the node keeps a warm session per scope and provider and resumes it (claude --resume, codex exec resume and their equivalents) to reuse the provider's prompt cache, and starts a fresh one when it grows past a set size.
- **Locked mode:** every tool, MCP server, file access and web access off; an empty temporary folder; output must match the job's schema or it is discarded. Only providers verified to run this way take relay jobs. Extraction runs under the strictest rules: untrusted text in delimited blocks, closed relation lists and nothing but typed fields carried forward.
- **Verification:** results are signed with the device key, and the server checks signature, schema, scope and taint before the sequencer accepts them. A sample of jobs (5% to start) re-runs on a second eligible node; a disagreement pauses that node's claims and sends its recent results to review.
- **Scheduling:** idle machines on power go first. Each member sets how much of their subscription the relay may use (share, hours, providers), and the usage meter shows it. If no eligible node is online, jobs wait, and briefs show when they were last updated.
- **Where data goes:** a job's text reaches the provider of the member who runs it, under that member's account. Admins choose which providers each scope may use, and can require a company API key or business account for sealed scopes.
- **Reranking stays out of the relay:** the reranker is a small local cross-encoder, not a language model. It runs on members' nodes for their questions and on the server's CPU for God's eye retrieval.
- **Later:** trusted execution environments (attested confidential VMs or enclaves), so brain jobs can run on shared hardware without trusting the machine, and models on credit through the same router.

### Department skill packs

- Every department (design, programming, marketing, finance, legal, operations, product, C-suite) is a skill pack on the same harness, not a separate agent.
- A pack holds: a `SKILL.md` entry file of about 100 lines (purpose, rules, when to use, links to deeper references), a tool allowlist by registry id, output schemas, evaluator criteria with calibration examples, and a link to the department's playbook.
- Progressive disclosure: only each pack's name and description sit in the prompt; the body loads when the pack is used; references load on demand.
- Packs are versioned; each run records the pack hash it used. C-suite and product leaders can use every pack; the product team uses its own pack plus the packs of teams it heads.

### Conduction and the cache-stable prompt layout

- Context is assembled in a fixed order: harness rules, loaded skill bodies, tool definitions, task spec, retrieved slices, then the running log of model and tool turns, with the task's goals recited at the end.
- Everything before the running log is a stable prefix; the log is append-only; JSON is serialised deterministically (sorted keys, fixed number formats); timestamps never appear in the prefix.
- Tools are masked, not removed, mid-run, so the prefix and its cache survive tool changes.
- Failed actions and errors stay in context, so the model does not repeat them.
- Components exchange typed messages (Rust structs exported with ts-rs), never free-form agent-to-agent chat.

### Orchestration

```mermaid
%%{init: {"flowchart": {"curve": "basis", "nodeSpacing": 28, "rankSpacing": 42}}}%%
flowchart TB
  T["Task + scopes + budget"]:::app
  P["Planner builds<br/>task graph"]:::srv
  D{"Decomposability<br/>score"}:::gate
  S1["Single agent<br/>+ advisor model on call"]:::srv
  F["Central orchestrator<br/>fans out"]:::srv
  W1["Worker<br/>own context,<br/>one department"]:::srv
  W2["Worker<br/>own context,<br/>one department"]:::srv
  W3["Worker<br/>own context,<br/>one department"]:::srv
  SYN["Synchronizer<br/>blackboard + leases"]:::srv
  E["Evaluator"]:::srv
  DONE["Result + citations<br/>+ decision log"]:::app
  HUMAN["Escalate to owner"]:::sec
  T --> P --> D
  D -->|low: sequential or<br/>shared artifact| S1
  D -->|high: independent<br/>subtasks| F
  F --> W1 & W2 & W3
  W1 & W2 & W3 --> SYN
  S1 --> E
  SYN --> E
  E -->|pass| DONE
  E -->|fail, retries left| P
  E -->|fail, no retries| HUMAN
  classDef app fill:#dbeafe,stroke:#2563eb,color:#0b1b3a,stroke-width:1.5px
  classDef srv fill:#ede9fe,stroke:#6d28d9,color:#1e1338,stroke-width:1.5px
  classDef brain fill:#dcfce7,stroke:#15803d,color:#0b2a16,stroke-width:1.5px
  classDef store fill:#e5e7eb,stroke:#374151,color:#111827,stroke-width:1.5px
  classDef sec fill:#fee2e2,stroke:#b91c1c,color:#3b0a0a,stroke-width:1.5px
  classDef ext fill:#fef3c7,stroke:#b45309,color:#3a2504,stroke-width:1.5px
  classDef later fill:#f3f4f6,stroke:#6b7280,color:#374151,stroke-dasharray:5 3
  classDef gate fill:#ffffff,stroke:#111827,color:#111827,stroke-width:2px
```

- **Task graph:** the planner emits a dependency graph; independent nodes run in parallel, dependent nodes wait for their inputs.
- **Decomposability ****check:** from the planner's graph, count independent branches (B), the share of context the branches have in common (S, from 0 to 1) and artifacts more than one branch would write (W). Fan out only when B is at least 3, S is at most 0.3 and W is 0, with at most 5 parallel workers, and log B × (1 − S). Everything else runs on one agent, because multi-agent setups degrade sequential work.
- **Split by context, not role:** parallel workers split along context boundaries (departments, separate artifacts), never one piece of work across writer, tester and reviewer agents.
- **Central control:** fan-out always runs under a central orchestrator; independent agents talking freely is not allowed.
- **Advisor routing:** roles are chosen by tier, not vendor, from the member's own sources. The executor is the fast tier of the source picked for the task; the advisor is the strongest model the member has, from a second provider when one is connected. The advisor is called after two failed attempts at a step, before any step that needs approval, and to review plans for large tasks.
- **Routing parameters:** task type, tools needed, context size, cost budget, latency target, model capability, data scope and confidence; every routing decision goes to the decision log.
- **Budgets: **runs on API keys have token, step, wall-time and cost limits and tenant spend caps, which become the base for models on credit later. Local CLI runs have no budget and show on the usage meter. Loop detection applies to every run: it stops a run that repeats the same tool call with the same arguments or makes no progress in its progress log for a set number of steps.

### Synchronizer and artifact leases

```mermaid
%%{init: {"sequence": {"showSequenceNumbers": true, "mirrorActors": false, "messageAlign": "left"}}}%%
sequenceDiagram
  autonumber
  participant O as Orchestrator
  participant W1 as Worker A
  participant W2 as Worker B
  participant B as Blackboard (task state)
  participant R as Reviewer (clean context)
  O->>B: create task artifacts + checkpoints
  W1->>B: lease.acquire(artifact X, ttl)
  B-->>W1: granted
  W2->>B: lease.acquire(artifact X)
  B-->>W2: denied - read only, post suggestions
  W2->>B: suggestion on X
  W1->>B: read suggestions, write X, checkpoint
  W1->>B: lease.renew / lease.release
  O->>R: artifact X + diff + criteria (no session history)
  R-->>O: findings
  O->>W1: apply findings under lease
  O->>B: final merge, task step done
```

- Exactly one agent holds the write lease on an artifact; leases have a time limit and renew while the writer makes progress; an expired lease returns to the orchestrator.
- Other agents read the artifact and post suggestions to the blackboard; only the lease holder writes.
- Reviewers get the artifact, the diff and the criteria, never the writer's session history.
- The blackboard lives in the task's state (`task_artifacts`, `artifact_leases`, `progress_log`), so humans and agents see the same state live.

### Task state files and the evaluator

- Every task has a task list in JSON where each item has a `passes` flag that only the evaluator may flip, plus an append-only progress log.
- Every agent session starts by reading the progress log and running the task's startup check, so a resumed or handed-off run never declares victory on partial work.
- The evaluator runs in its own context with the skill pack's written criteria and calibration examples; it grades outcomes, not steps; for code it runs tests, for design and marketing it scores against the rubric.
- A failed evaluation sends a critique back to the worker on a different model where possible, within 2 retries, then escalates to the owner.

### Tools inside the harness

- **Tool search:** only core tools load up front; all other definitions are found through a search tool over the tool registry and loaded when needed, which keeps dozens of plugins out of the prompt.
- **Tool definitions** include use examples; connectors return errors that say what failed, what to change and a useful next step.

### Traces and the decision log

- Every run step records model time, tool time, tokens in, tokens out, cached tokens and cost (`run_steps`, OpenTelemetry spans).
- Every routing, decomposition, approval-tier and lease decision is written to `decision_log` with its inputs and outcome; this log is the training data for the v1 decision API.

### Cross-department sign-off

- A product leader or C-suite user creates a task; the orchestrator lists the departments it touches; one `task_scopes` row per department waits for that department's lead.
- One rejection rejects the task; all approvals move it to running. Cross-department work passes only the artifacts attached to the task, never a scope's context.
- Every side effect goes through risk-tiered approvals, then the dispatcher, then the audit log; every transition is an event, so replicas see task state change live.
- State changes use optimistic locking on `version`, so two leads deciding at once cannot both win.

```mermaid
stateDiagram-v2
  direction LR
  [*] --> draft
  draft --> awaiting_signoff: submit
  awaiting_signoff --> rejected: any department rejects
  awaiting_signoff --> approved: all departments approve
  approved --> running: start
  running --> awaiting_action_approval: tier requires approval
  awaiting_action_approval --> running: approved
  awaiting_action_approval --> failed: denied
  running --> evaluating: work done
  evaluating --> running: evaluator fails, retries left
  evaluating --> completed: evaluator passes
  evaluating --> failed: no retries left
  running --> failed: budget or loop stop
  rejected --> [*]
  completed --> [*]
  failed --> [*]
```

## Plugins and connections

v0 ships 30 standard plugins on official vendor MCP servers, the setup flow for customer-owned apps (Google Workspace, Slack) and the standard MCP way to add any other server; one connection layer with four sign-in modes covers all of them, and every tool definition is pinned by hash.

### Connecting a plugin

```mermaid
%%{init: {"flowchart": {"curve": "basis", "nodeSpacing": 28, "rankSpacing": 42}}}%%
flowchart TB
  ADD["Admin or member adds a plugin<br/>catalog entry or MCP URL"]:::app
  DISC["Read protected resource<br/>+ auth server metadata"]:::srv
  M{"Sign-in mode"}:::gate
  M1["<b>1. Automatic</b><br/>dynamic client registration + PKCE"]:::srv
  M2["<b>2. Our app</b><br/>Library client id + secret"]:::srv
  M3["<b>3. Customer app</b><br/>admin pastes client id + secret"]:::srv
  M4["<b>4. API key or token</b>"]:::srv
  KIT["Setup kit<br/>Slack manifest link,<br/>Google gcloud script"]:::app
  TOK[("Per-user tokens<br/>in vault")]:::sec
  LIST["tools/list"]:::srv
  HASH["Canonical JSON<br/>+ SHA-256 per tool"]:::sec
  REV["Admin review<br/>full descriptions, injection scan,<br/>tier per tool"]:::sec
  PIN[("tool_registry<br/>pinned hash + tier")]:::store
  READY["Tools available to skill packs<br/>via tool search"]:::app
  ADD --> DISC --> M
  M -->|registration endpoint present| M1
  M -->|vendor needs a pre-registered<br/>client, we hold one| M2
  M -->|vendor needs the<br/>customer's own app| M3
  M -->|no OAuth| M4
  M3 --> KIT
  M1 & M2 & M3 & M4 --> TOK
  TOK --> LIST --> HASH --> REV --> PIN --> READY
  classDef app fill:#dbeafe,stroke:#2563eb,color:#0b1b3a,stroke-width:1.5px
  classDef srv fill:#ede9fe,stroke:#6d28d9,color:#1e1338,stroke-width:1.5px
  classDef brain fill:#dcfce7,stroke:#15803d,color:#0b2a16,stroke-width:1.5px
  classDef store fill:#e5e7eb,stroke:#374151,color:#111827,stroke-width:1.5px
  classDef sec fill:#fee2e2,stroke:#b91c1c,color:#3b0a0a,stroke-width:1.5px
  classDef ext fill:#fef3c7,stroke:#b45309,color:#3a2504,stroke-width:1.5px
  classDef later fill:#f3f4f6,stroke:#6b7280,color:#374151,stroke-dasharray:5 3
  classDef gate fill:#ffffff,stroke:#111827,color:#111827,stroke-width:2px
```

- **Mode 1, automatic:** the dispatcher discovers the server's authorization server, registers a client dynamically, runs OAuth with PKCE through the gateway callback and stores per-user tokens. CI probes every mode-1 plugin's metadata on each build, so a vendor dropping dynamic registration is caught before release.
- **Mode 2, our app:** Library holds a registered client for vendors that need one and do not review it (GitHub App, HubSpot MCP auth app, Atlassian and Box developer apps).
- **Mode 3, customer app:** the tenant's admin creates an app in their own vendor account and pastes its credentials into Library; they live in `tenant_oauth_clients`, encrypted by the vault.
- **Mode 4, API key or token:** stored per user or per tenant in the vault; used where a vendor offers keys only or where the customer prefers them.
- **Open servers** need no sign-in, but their tools are pinned and every call still goes through the dispatcher.

### Customer-owned app setup

- **Slack:** Slack's MCP server accepts only Marketplace-published or internal apps, and non-Marketplace distributed apps are throttled on `conversations.history` and `conversations.replies`. Each tenant therefore runs an internal Slack app: Library generates its manifest (user-token scopes for the tools used, Events API subscriptions pointing at our ingest endpoint, the gateway redirect URL), the admin installs it from a link and pastes the client id, client secret and signing secret.
- **Google Workspace:** the admin creates a Google Cloud project under their Workspace organization, sets the OAuth consent screen to Internal (no Google verification needed), enables the Gmail, Drive, Calendar, Chat and People MCP APIs, creates an OAuth client with "Use this client for an AI-powered agent" selected and the gateway redirect URL, and pastes the client id and secret. Library ships a gcloud script and a step-by-step guide for this.
- **Limits stated to customers:** Internal consent works only for Workspace organizations; a personal Google account is limited to 100 test users and re-authorization every 7 days.

### Tool call path

```mermaid
%%{init: {"sequence": {"showSequenceNumbers": true, "mirrorActors": false, "messageAlign": "left"}}}%%
sequenceDiagram
  autonumber
  participant H as Harness run
  box rgb(254,226,226) Trust layer
    participant D as Dispatcher
    participant RG as Tool registry
    participant AP as Approvals
    participant V as Vault
    participant AU as Audit
  end
  participant X as Plugin MCP server
  H->>D: dispatch.call(tool, args, step id, idempotency key, RequestCtx)
  D->>RG: tool pinned? live hash == pinned hash?
  alt hash changed
    RG-->>D: blocked, admin re-approval requested
  end
  D->>D: scope check + tier + run taint
  alt tier or taint requires approval
    D->>AP: approval with exact preview of the call
    AP-->>D: approved by a person
  end
  D->>V: decrypt user's token for this connection
  D->>X: call over HTTPS (allowlisted host, no redirects)
  X-->>D: result
  D->>D: zeroise token, redact, mark result untrusted
  D->>AU: hash-chained row with tool hash version
  D-->>H: result in an untrusted block, run taint updated
```

### Tool registry and pinning

- On connect and on every `tools/list_changed` notification, each tool definition is serialised canonically and hashed; a new or changed hash blocks the tool until an admin approves it.
- The review screen shows every description in full and flags injection patterns: instructions addressed to the model, hidden Unicode, references to other tools or credentials.
- Every tool gets an approval tier at review (read, sandbox write, external write); MCP annotations such as `readOnlyHint` and `destructiveHint` suggest the default, the admin decides.
- Every MCP server is treated as untrusted: tool results enter context as untrusted data and set the run's taint.

### Standard plugin catalog

| Plugin | Departments | Endpoint | Sign-in mode |
| --- | --- | --- | --- |
| GitHub | Programming, product | `https://api.githubcopilot.com/mcp/` plus GitHub App webhooks | 2, our app |
| Slack | Everyone | `https://mcp.slack.com/mcp` plus Events API | 3, customer app |
| Google Workspace (Gmail, Drive, Calendar, Chat, People) | Everyone | Google Workspace MCP servers (`gmailmcp.googleapis.com` and siblings) | 3, customer app |
| HubSpot | Marketing, sales | `https://mcp.hubspot.com` | 2, our app |
| Atlassian (Jira, Confluence) | Programming, product | Atlassian Rovo MCP server | 2, our app, or API token |
| Box | Legal, operations | `https://mcp.box.com` | 2, our app |
| Linear | Programming, product | `https://mcp.linear.app/mcp` | 1, automatic |
| Notion | Everyone | `https://mcp.notion.com/mcp` | 1, automatic |
| Sentry | Programming | `https://mcp.sentry.dev/mcp` | 1, automatic |
| Vercel | Programming | `https://mcp.vercel.com/` | 1, automatic |
| Supabase | Programming | `https://mcp.supabase.com/mcp` | 1, automatic |
| Cloudflare | Programming, operations | Cloudflare MCP servers (bindings, observability, docs) | 1, automatic |
| Netlify | Programming | `https://netlify-mcp.netlify.app/mcp` | 1, automatic |
| Neon | Programming | `https://mcp.neon.tech/mcp` | 1, automatic |
| Canva | Design, marketing | `https://mcp.canva.com/mcp` | 1, automatic |
| Webflow | Design, marketing | `https://mcp.webflow.com/sse` | 1, automatic |
| Asana | Operations, product | `https://mcp.asana.com/sse` | 1, automatic |
| monday.com | Operations, product | `https://mcp.monday.com/sse` | 1, automatic |
| Airtable | Operations | `https://mcp.airtable.com/mcp` | 1, automatic |
| Attio | Sales | `https://mcp.attio.com/mcp` | 1, automatic |
| Intercom | Support, operations | `https://mcp.intercom.com/mcp` | 1, automatic |
| Fireflies | Everyone (meeting transcripts) | `https://api.fireflies.ai/mcp` | 1, automatic |
| Stripe | Finance | `https://mcp.stripe.com/` | 1, automatic, or API key |
| PayPal | Finance | `https://mcp.paypal.com/sse` | 1, automatic |
| Square | Finance | `https://mcp.squareup.com/sse` | 1, automatic |
| Ramp | Finance | `https://ramp-mcp-remote.ramp.com/mcp` | 1, automatic |
| Exa | Everyone (web search) | `https://mcp.exa.ai/mcp` | Open |
| Context7 | Programming (library docs) | Context7 MCP server | Open |
| Hugging Face | Programming | `https://hf.co/mcp` | Open |
| DeepWiki | Programming | `https://mcp.deepwiki.com/sse` | Open |

Endpoints are confirmed against each vendor's own docs before pinning; SSE endpoints move to streamable HTTP wherever the vendor offers it.

**Needs a vendor process, not in v0:** Microsoft 365 Work IQ (needs Microsoft 365 Copilot licensing), DocuSign and Salesforce (production requirements to confirm). Figma is not planned: the design workspace ships its own toolset. A Slack Marketplace listing and Google OAuth verification would later remove the customer setup step; neither blocks v0.

**Any other server:** users add an MCP server by URL; it goes through the same discovery, sign-in, hash pinning and admin review, and user-added servers are blocked from private IP ranges.

Sources: [Slack MCP server](https://docs.slack.dev/ai/mcp-server/), [Slack rate limits for non-Marketplace apps](https://docs.slack.dev/changelog/2025/05/29/rate-limit-changes-for-non-marketplace-apps), [Google Workspace MCP setup](https://developers.google.com/workspace/guides/configure-mcp-servers), [Google OAuth user types](https://developers.google.com/identity/protocols/oauth2/production-readiness/overview), [HubSpot remote MCP GA](https://developers.hubspot.com/changelog/remote-hubspot-mcp-server-is-now-generally-available), [GitHub MCP server setup](https://docs.github.com/en/copilot/how-tos/provide-context/use-mcp/set-up-the-github-mcp-server), [Work IQ prerequisites](https://learn.microsoft.com/en-us/connectors/a365mcpservers/), [Remote MCP server list](https://github.com/jaw9c/awesome-remote-mcp-servers/).

## Ambient agents

Ambient agents sense changes in the brain and propose actions without being asked; they never act on their own, and they are tuned to stay quiet when nothing is worth raising. They are built last and limited to higher tiers.

```mermaid
%%{init: {"flowchart": {"curve": "basis", "nodeSpacing": 28, "rankSpacing": 42}}}%%
flowchart TB
  DL["New deltas"]:::store
  CRON["Scheduled checks"]:::srv
  TR["Trigger evaluator"]:::srv
  QUIET["Stay silent"]:::later
  DUP{"Already proposed<br/>or dismissed?"}:::gate
  RUN["Harness run with the<br/>trigger's skill pack"]:::srv
  LVL{"Level"}:::gate
  N["Notification only"]:::app
  Q["Asks the owner<br/>a question"]:::app
  P["Proposal with an<br/>exact action preview"]:::app
  APR["Owner or department lead<br/>approves, edits or dismisses"]:::sec
  DSP["Dispatcher + audit"]:::sec
  FB["Feedback to trigger tuning<br/>+ decision log"]:::srv
  DL --> TR
  CRON --> TR
  TR -->|no trigger| QUIET
  TR -->|trigger fires, e.g. PR open<br/>24h with no review| DUP
  DUP -->|yes| QUIET
  DUP -->|no| RUN
  RUN --> LVL
  LVL -->|notify| N
  LVL -->|question| Q
  LVL -->|review| P
  P --> APR
  APR -->|approved| DSP
  APR -->|dismissed| FB
  classDef app fill:#dbeafe,stroke:#2563eb,color:#0b1b3a,stroke-width:1.5px
  classDef srv fill:#ede9fe,stroke:#6d28d9,color:#1e1338,stroke-width:1.5px
  classDef brain fill:#dcfce7,stroke:#15803d,color:#0b2a16,stroke-width:1.5px
  classDef store fill:#e5e7eb,stroke:#374151,color:#111827,stroke-width:1.5px
  classDef sec fill:#fee2e2,stroke:#b91c1c,color:#3b0a0a,stroke-width:1.5px
  classDef ext fill:#fef3c7,stroke:#b45309,color:#3a2504,stroke-width:1.5px
  classDef later fill:#f3f4f6,stroke:#6b7280,color:#374151,stroke-dasharray:5 3
  classDef gate fill:#ffffff,stroke:#111827,color:#111827,stroke-width:2px
```

- **Triggers:** each trigger is a declared rule over state (kind, condition, scope, cooldown); the first is a PR open 24 hours with no review, which proposes a Slack nudge to its owner.
- **Three levels:** notify (inform only), question (ask the owner something) and review (a proposed action waiting for approval), following the notify, question and review pattern for human-in-the-loop agents.
- **Silence:** cooldowns, duplicate suppression and dismissal feedback keep noise down; the silence eval measures how often the engine stays quiet when it should.
- **Execution:** an approved proposal goes through the dispatcher and the audit log like any other side effect; ambient runs carry the same taint rules as task runs.

## Sandbox and Code Mode (after v0)

Agents write one script against a department's typed tool API, and a sandbox on the member's machine runs it; credentials stay on the server, and the only way out of the sandbox is the dispatcher.

```mermaid
%%{init: {"flowchart": {"curve": "basis", "nodeSpacing": 28, "rankSpacing": 42}}}%%
flowchart LR
  subgraph NODE["Local node"]
    SC["Script from the harness<br/>hashed"]:::srv
    subgraph SBX["Sandbox process: wasmtime + QuickJS"]
      direction LR
      API["Typed tool API stubs"]:::later
      LIM["Fuel, memory,<br/>wall-clock limits"]:::later
    end
    SC --> SBX
  end
  DSP["Dispatcher on server"]:::sec
  CHK["Scope, tier,<br/>taint, approval"]:::sec
  X["Plugin call with<br/>vault credentials"]:::ext
  REC[("Recorded<br/>step results")]:::store
  SRV["Server sandbox fallback<br/>no node online"]:::later
  API -->|step id +<br/>idempotency key| DSP
  DSP --> CHK --> X --> REC
  REC -->|only what the<br/>script needs| API
  SRV -.-> DSP
  classDef app fill:#dbeafe,stroke:#2563eb,color:#0b1b3a,stroke-width:1.5px
  classDef srv fill:#ede9fe,stroke:#6d28d9,color:#1e1338,stroke-width:1.5px
  classDef brain fill:#dcfce7,stroke:#15803d,color:#0b2a16,stroke-width:1.5px
  classDef store fill:#e5e7eb,stroke:#374151,color:#111827,stroke-width:1.5px
  classDef sec fill:#fee2e2,stroke:#b91c1c,color:#3b0a0a,stroke-width:1.5px
  classDef ext fill:#fef3c7,stroke:#b45309,color:#3a2504,stroke-width:1.5px
  classDef later fill:#f3f4f6,stroke:#6b7280,color:#374151,stroke-dasharray:5 3
  classDef gate fill:#ffffff,stroke:#111827,color:#111827,stroke-width:2px
```

- The sandbox is a separate process with no file system, network or clock beyond what the host injects; fuel, memory and wall-clock limits apply to every script.
- Every tool call leaves as a dispatcher request with a step id and idempotency key; the server records each result.
- A paused script resumes by replaying recorded results; only the exact same script (by hash) may resume.
- If the script has read untrusted content, every side effect needs human approval. With no node online, the same script runs in the server sandbox.
- Saved scripts become reusable company workflows, the basis of the workflow builder.

## Volunteer compute (after v0)

Online teammates' machines can take verifiable jobs to offload the server, but nothing depends on them and the server never trusts their output blindly.

```mermaid
%%{init: {"sequence": {"showSequenceNumbers": true, "mirrorActors": false, "messageAlign": "left"}}}%%
sequenceDiagram
  autonumber
  participant S as Server job queue
  participant N as Online local node
  participant V as Verifier
  S->>S: queue verifiable job (parse, chunk, embed with pinned model)
  N->>S: jobs.claim (user can access the job's scope)
  S-->>N: job + time lease
  N->>N: compute
  N->>S: jobs.complete(result)
  S->>V: spot-check a sample by recomputing
  alt mismatch
    V-->>S: reject result, distrust device
  end
  Note over S: expired lease returns the job to the server
```

- Model jobs run through the model relay (see Core runtime) under the same scope rule, signatures and sampled re-runs; this section covers deterministic jobs (parse, chunk, embed) for higher tiers.
- A node can claim jobs only for scopes its user can access; results are validated for scope and schema before use.

## Data model

Postgres holds the event log, the brain's state, sync, work, runs and security; each replica holds a copy of its scopes' state plus local-only vectors. Like a chain: events are transactions, deltas are blocks, the state tables are the world state.

```mermaid
erDiagram
  TENANTS ||--o{ SCOPES : has
  TENANTS ||--o{ MEMBERSHIPS : has
  USERS ||--o{ MEMBERSHIPS : holds
  USERS ||--o{ DEVICES : owns
  SCOPES ||--o{ SCOPE_MEMBERS : includes
  SCOPES ||--o{ CONNECTIONS : owns
  CONNECTIONS ||--o{ OAUTH_TOKENS : issues
  CONNECTIONS ||--o{ TOOL_REGISTRY : exposes
  CONNECTIONS ||--o{ EVENTS : emits
  EVENTS ||--o{ FACTS : sources
  ENTITIES ||--o{ FACTS : subject
  ENTITIES ||--o{ ENTITY_ALIASES : known_as
  SCOPES ||--o{ DELTAS : sequences
  SCOPES ||--o{ SNAPSHOTS : snapshots
  SCOPES ||--o{ COMMUNITY_SUMMARIES : summarises
  SCOPES ||--o{ PLAYBOOK_ITEMS : keeps
  TASKS ||--o{ TASK_SCOPES : signed_off_by
  TASKS ||--o{ TASK_ITEMS : tracks
  TASKS ||--o{ TASK_ARTIFACTS : produces
  TASK_ARTIFACTS ||--o| ARTIFACT_LEASES : locked_by
  TASKS ||--o{ RUNS : executes
  RUNS ||--o{ RUN_STEPS : records
  RUNS ||--o{ DECISION_LOG : decides
  RUNS ||--o{ APPROVALS : waits_on
  PROPOSALS ||--o{ APPROVALS : waits_on
  TENANTS ||--o{ AUDIT_LOG : chains
```

### Server: Postgres

Every table has `tenant_id` except `users` and `identities` (global identity: a person can belong to many tenants) and `tenants` itself; every table with department data also has `scope_id`. Row-level security is forced on all of them.

| Group | Table | Key columns | Notes |
| --- | --- | --- | --- |
| Org | tenants | id, name | One per company |
| Org | plans | tenant_id, plan, features, limits, updated_at | Entitlements and budgets checked by the gateway |
| Org | users | id, email, display_name | Global identity |
| Org | memberships | tenant_id, user_id, role | member, department_lead, product_leader, c_suite, admin |
| Org | scopes | id, tenant_id, kind, name, fold_id | department or fold; HR, legal, finance can never join a fold |
| Org | scope_members | scope_id, user_id, scope_role | Who belongs where |
| Org | devices | id, tenant_id, user_id, public_key, signing_public_key, last_seen, revoked_at | One per installed local node and tenant; `public_key` is the X25519 sealing key, `signing_public_key` the Ed25519 key that signs relay results and registration proofs |
| Org | identities | provider, subject, user_id | Which Google, Microsoft or GitHub account is which user; global like `users`, matched on the provider's own subject id |
| Sources | connections | id, tenant_id, scope_id, provider, server_url, auth_mode, oauth_client_ref, status | One per plugin install |
| Sources | tenant_oauth_clients | id, tenant_id, provider, client_id, secret_ref, signing_secret_ref, redirect_uri | Customer-owned apps (Slack, Google) |
| Sources | oauth_tokens | connection_id, user_id, secret_ref, granted_scopes, expires_at | Per-user tokens, ciphertext in secrets |
| Sources | events | id, tenant_id, scope_id, source, external_id, kind, occurred_at, payload, taint | Append only; unique (tenant_id, source, external_id) |
| Tools | tool_registry | id, connection_id, tool_name, def_hash, definition, tier, status, approved_by, approved_at | status: pending, approved, blocked; tier: read, sandbox_write, external_write |
| Skills | skill_packs | id, tenant_id, department, version, hash, manifest | Built-in packs have no tenant_id; tenant packs override |
| State | entities | id, tenant_id, scope_id, kind, name, summary, external_ids, tsv, seq | People, repos, PRs, issues, channels, projects, decisions, customers, documents |
| State | entity_aliases | entity_id, alias, source | Search and display; never attaches on its own |
| State | merge_proposals | id, scope_id, entity_a, entity_b, score, state, decided_by | Fuzzy matches wait for review |
| State | facts | id, tenant_id, scope_id, subject_id, relation, object_id, statement, valid_from, valid_to, recorded_at, retracted_at, source_event_id, source_ref, extractor_version, confidence, taint, tsv, seq | Never overwritten: a contradiction closes the old fact and opens a new one |
| State | community_summaries | id, scope_id, community_key, member_ids, summary, citations, computed_seq | Rewritten only on material change |
| State | briefs | id, tenant_id, audience_kind, audience_id, scope_ids, content, citations, stale, computed_at | Per leader and per department |
| State | playbook_items | id, scope_id, department, content, helpful, harmful, status, source_run_id, approved_by | status: pending, active, deprecated |
| Sync | deltas | scope_id, seq, tenant_id, ops, state_root, created_at | Primary key (scope_id, seq) |
| Sync | snapshots | scope_id, seq, r2_key, state_root | Full scope state at a sequence, in R2 |
| Sync | replica_cursors | device_id, scope_id, applied_seq, state_root | Drift detection |
| Sync | scope_keys | scope_id, key_version, wrapped_key, valid_from, valid_to | Replica encryption keys |
| Work | tasks | id, tenant_id, title, owner_id, state, version, budget | Cross-department tasks |
| Work | task_scopes | task_id, scope_id, decision, decided_by, decided_at | One sign-off row per department |
| Work | task_items | task_id, item_key, description, passes, evaluated_by_run | Only the evaluator flips `passes` |
| Work | progress_log | task_id, seq, run_id, entry, created_at | Append only |
| Work | task_artifacts | id, task_id, kind, ref, version | The blackboard's artifacts |
| Work | artifact_leases | artifact_id, run_id, expires_at | One writer per artifact |
| Work | approvals | id, task_id or proposal_id, run_id, tool_id, tier, preview, decided_by, decision | Every gated side effect waits here |
| Work | triggers | id, tenant_id, scope_id, kind, condition, cooldown, level | Ambient trigger rules |
| Work | proposals | id, tenant_id, scope_id, trigger_id, level, suggestion, preview, state | Ambient output |
| Runs | runs | id, tenant_id, task_id, skill_pack_hash, placement, state, taint, budget_tokens, budget_steps, budget_ms, budget_cost | Persisted run state machine |
| Runs | run_steps | run_id, seq, kind, model, tool_id, tool_hash, tokens_in, tokens_out, tokens_cached, model_ms, tool_ms, cost, checkpoint | One row per model or tool step |
| Runs | decision_log | id, tenant_id, run_id, kind, inputs, choice, outcome | Training data for the v1 decision API |
| Runs | relay_jobs | id, tenant_id, scope_id, kind, input_refs, schema_version, cause, state, claimed_by_device, attempts, result_hash, signature | Model relay jobs; every state change is a delta |
| Runs | change_scores | scope_id, community_key, score, last_delta_at, last_rewrite_seq | Drives summary and brief rewrites; no timers |
| Runs | usage_meter | tenant_id, user_id, provider, job_kind, day, runs, seconds, tokens_reported | Local CLI usage; shown, never capped |
| Evals | eval_runs | id, suite, suite_version, build, k, pass_k, score, created_at | Release gates |
| Security | secrets | id, tenant_id, ciphertext, wrapped_dek, key_version | Readable only by the vault role |
| Security | audit_log | seq, tenant_id, actor, action, target, tool_hash, payload_hash, prev_hash, hash | Hash chain per tenant; insert only |
| Security | refresh_tokens | id, tenant_id, user_id, device_id, family_id, token_hash, issued_at, expires_at, used_at, revoked_at | Only the SHA-256 hash is stored; each use rotates the token, and presenting a used one revokes its whole family |
| Security | idempotency_keys | tenant_id, user_id, key, method, params_hash, state, response, created_at | A write carries a client-chosen key; replaying it returns the first result. The method and a hash of the params are stored, so reusing a key for a different request is refused. A call stuck in progress for 60 seconds may be retried |

### Client: SurrealDB embedded replica

One database per scope inside a tenant namespace, so a scope can be wiped or re-keyed alone.

Encryption at rest: SurrealDB's own encryption at rest is an Enterprise feature, so the node encrypts at the application layer. Every record's content (statements, summaries, source titles and links, embeddings) is sealed with XChaCha20-Poly1305 under the scope key before it is written; ids, kinds, relation types, scope, sequence numbers and timestamps stay readable so graph traversal works. The node also requires OS disk encryption (BitLocker or Device encryption on Windows, LUKS on Linux, FileVault once macOS ships) before it syncs any scope; see Platforms and packaging for how it is checked.

| Table | Type | Fields |
| --- | --- | --- |
| entity | node | Mirrors the server row, plus local `embedding` |
| fact | edge (entity to entity) | Mirrors the server row, plus local `embedding` |
| summary | record | Mirrors `community_summaries`, plus local `embedding` |
| playbook_item | record | Mirrors active `playbook_items` for the scope's department |
| sync_meta | record | applied_seq, state_root, key_version |

Indexes: full-text on `name`, `summary` and `statement` and HNSW on `embedding`, built in memory when the node unlocks and never written to disk. Embeddings never leave the machine in v0.

## API

Two links, both JSON-RPC 2.0: the desktop app talks to its local node over stdio, and the local node keeps one authenticated WebSocket to the gateway. HTTP is used only for sign-in and plugin OAuth callbacks and inbound webhooks.

### Local node to gateway

| Method | Who can call | Purpose |
| --- | --- | --- |
| `session.whoami` / `session.refresh` | Signed-in device | Tenant, roles, scopes, plan; token rotation |
| `sync.subscribe` | Any member, own scopes | Send each scope's applied_seq and state_root; receive missing deltas, then live ones |
| `sync.snapshot` | Any member, own scopes | Short-lived R2 link to the latest snapshot of a scope |
| `sync.key` | Any member, own scopes | Current scope key, wrapped to the device's public key |
| `org.departments.list` / `org.departments.upsert` | Admin | Departments, folds and members |
| `plugins.catalog` | Any member | Standard plugins with departments and sign-in mode |
| `connections.list` / `connections.start` / `connections.revoke` | Admin, department lead | List plugins; start a sign-in in any of the four modes; disconnect |
| `connections.oauth_client.set` | Admin | Store a customer-owned app's client id, secret and signing secret |
| `connections.setup_kit` | Admin | Slack manifest link or Google gcloud script for this tenant |
| `mcp.add` | Admin, department lead | Add any MCP server by URL; runs discovery and sign-in |
| `tools.pending` / `tools.review` | Admin | Review new or changed tool definitions; approve with a tier or block |
| `brain.status` / `brain.ask` | Product leader, C-suite | God's eye status and cited answers across their scopes |
| `brain.brief` | Product leader, C-suite, department lead | Latest precomputed brief for the caller or a department |
| `brain.context` | Harness on the server, own scopes | Cited slices for a run within a token budget |
| `brain.merges.pending` / `brain.merges.decide` | Department lead | Review entity merge proposals |
| `playbooks.list` / `playbooks.edit` / `playbooks.approve` | Department lead | Read, edit, pin, delete or approve playbook items |
| `skills.list` / `skills.upsert` | Admin | Built-in and tenant skill packs |
| `tasks.create` / `tasks.get` / `tasks.list` | Leaders create; members read own scopes | Cross-department tasks with items, progress and artifacts |
| `signoffs.pending` / `signoffs.decide` | Department lead | Approve or reject for their department |
| `runs.start` / `runs.get` / `runs.cancel` | Task owner; members for their own runs | Agent runs, steps, traces and budgets |
| `runs.lease` | Harness, own task | Acquire, renew or release an artifact lease |
| `model.call` | Harness in a local node | Model proxy with the tenant's key, budget-checked |
| `approvals.pending` / `approvals.decide` | Task owner, department lead | Approve each gated side effect from its preview |
| `actions.undo` | Whoever approved the action | Reverse an action where the plugin supports it |
| `proposals.list` / `proposals.decide` | Owner, department lead (higher tiers) | Act on ambient notifications, questions and proposals |
| `triggers.list` / `triggers.upsert` | Admin, department lead (higher tiers) | Ambient trigger rules |
| `audit.query` | Admin, C-suite | Read the tenant's audit log |
| `evals.results` | Admin | Latest eval runs per suite |
| `dispatch.call` | Harness in a local node; sandbox (after v0) | One tool call with step id and idempotency key |
| `jobs.claim` / `jobs.complete` (after v0) | Local node, own scopes | Volunteer compute |

**Pushed to the node:** `sync.delta`, `scope.revoked`, `key.rotated`, `task.updated`, `signoff.requested`, `approval.requested`, `run.updated`, `lease.changed`, `brief.ready`, `proposal.created`, `tool.changed`, `connection.expired`.

### Desktop app to local node

| Method | Purpose |
| --- | --- |
| `local.ask` | Answer from the replica (members' own scopes), offline-capable, with citations |
| `local.context` | Cited slices from the replica for a run started by this member |
| `local.sync_status` | Per-scope sequence, root check and lag, shown in the app |
| `local.runs` | Runs executing in this node, with steps and budgets |
| `local.workspace.open`, `local.workspace.current` | The project folder for the programming workspace. Only the app's main process opens one, after the member picks it; every file path after that is relative to it, and nothing outside it is listed, read or written |
| `local.fs.list`, `local.fs.read`, `local.fs.write` | The project's folders and text files, for the explorer and editor |
| `local.terminal.open`, `.input`, `.resize`, `.close` | The member's own shell in a pseudo-terminal in the project folder; output arrives as `terminal.output` |
| `local.agent.providers`, `.start`, `.prompt`, `.cancel`, `.close` | Coding sessions in the member's own CLIs (Kiro, Grok) over ACP; the turn streams as `agent.update`, and permission requests arrive as `permission.requested` and are answered with `local.permissions.decide` |
| `remote.call` | Forwards one gateway method (`method`, `params`, `idempotency_key`) through the node's single connection, so the app never touches tokens or the network. Server-only methods and `session.refresh` are refused; the node manages its own session |

**Rules:**

- Every method declares its role, scope and plan requirement in Rust; the gateway rejects before the handler runs, and row-level security rejects again in the database.
- Errors are typed (code, message, retryable); no stack traces or SQL leave the server.
- Writes carry an idempotency key; replays return the first result.
- The protocol is versioned (`v1`); incompatible app or node versions are refused at connect.

## Security model

Two rules hold everywhere: no single bug may expose data across tenants or scopes, and once an agent has read untrusted input it cannot cause a consequential action without a person approving it. Every boundary is enforced twice, once in Rust and once in the database or the dispatcher.

### Trust boundaries

```mermaid
%%{init: {"flowchart": {"curve": "basis", "nodeSpacing": 28, "rankSpacing": 42}}}%%
flowchart TB
  subgraph UNTRUSTED["Untrusted"]
    direction LR
    EXT["Plugin servers +<br/>their tool definitions"]:::ext
    EVT["Event text, documents,<br/>tool results"]:::ext
    WEB["Internet"]:::ext
  end
  subgraph DEVICE["Member device, trusted only for its own user"]
    direction LR
    APP["Renderer<br/>sandboxed"]:::app
    NODE["Local node<br/>keychain, scope keys"]:::app
    REP[("Replica<br/>own scopes only")]:::store
  end
  subgraph EDGE["Cloudflare edge"]
    CF["Tunnel, firewall,<br/>Zero Trust"]:::ext
  end
  subgraph CORE["Server core, the authority"]
    direction LR
    GW["Gateway + authz"]:::sec
    QU["Quarantine model<br/>no tools"]:::sec
    HA["Harness<br/>privileged planner"]:::srv
    DS["Dispatcher<br/>only exit"]:::sec
    VA["Vault<br/>only key holder"]:::sec
    PG[("Postgres<br/>FORCE RLS")]:::store
  end
  APP --> NODE --> CF --> GW
  EVT --> CF
  GW --> PG
  EVT -.->|text only| QU
  QU -.->|typed fields| HA
  HA --> DS
  DS --> VA
  DS --> EXT
  EXT -.->|results marked untrusted| HA
  classDef app fill:#dbeafe,stroke:#2563eb,color:#0b1b3a,stroke-width:1.5px
  classDef srv fill:#ede9fe,stroke:#6d28d9,color:#1e1338,stroke-width:1.5px
  classDef brain fill:#dcfce7,stroke:#15803d,color:#0b2a16,stroke-width:1.5px
  classDef store fill:#e5e7eb,stroke:#374151,color:#111827,stroke-width:1.5px
  classDef sec fill:#fee2e2,stroke:#b91c1c,color:#3b0a0a,stroke-width:1.5px
  classDef ext fill:#fef3c7,stroke:#b45309,color:#3a2504,stroke-width:1.5px
  classDef later fill:#f3f4f6,stroke:#6b7280,color:#374151,stroke-dasharray:5 3
  classDef gate fill:#ffffff,stroke:#111827,color:#111827,stroke-width:2px
```

### Identity and sessions

- Sign-in with Google, Microsoft or GitHub via OAuth 2.0 with PKCE, opened in the system browser with a loopback redirect (the native-app pattern), never inside an embedded webview.
- The runtime issues its own tokens: a 15-minute signed access token and a 30-day rotating refresh token bound to the device. Reusing an old refresh token revokes the whole session family.
- The local node stores tokens in the OS keychain (the `keyring` crate); the desktop app never sees them. Each device generates an X25519 key pair at install and registers the public key.
- Agents get their own principal: a task capability covering only the task's scopes, issued after sign-off, expiring when the task ends. Plugin calls use the requesting user's own token, so an agent can never do more in a plugin than its user can.

### Tenancy and scopes

- The runtime connects as `app_rw`, which is not the table owner and has no BYPASSRLS; every table uses FORCE ROW LEVEL SECURITY. Each transaction sets `app.tenant_id`, `app.user_id` and `app.scope_ids` with SET LOCAL, and policies check tenant and scope.
- Migrations run as a separate owner role; the secrets table is readable only by the vault's own role and pool.
- A scope belongs to one tenant, and the database enforces it: every row with a `scope_id` has a foreign key on `(tenant_id, scope_id)` to `scopes`, so a context that names one tenant and another tenant's scope cannot write anything.
- Five runtime roles, none of them the owner and none with BYPASSRLS: `app_rw` (everything the gateway does), `app_sequencer` (the only role that writes state tables), `app_vault` (the only role that reads secrets), `app_auth` (sign-in, sessions and device registration, which run before any tenant context exists; it reaches only the sign-in tables and read-only views of memberships and tenants) and `app_ingest` (finds which tenant a webhook endpoint or due subscription belongs to before any tenant context exists; it can read `webhook_endpoints` and `event_subscriptions` and nothing else).
- Access tokens are 15-minute Ed25519-signed envelopes verified by the gateway. A device registers by signing its tenant, user and X25519 key with its Ed25519 key, which proves it holds the key without sending it.
- The brain's state lives in Postgres, so the same forced row-level security covers it; God's eye, briefs and summaries add the scope filter in code as well.
- HR, legal and finance scopes can never join a fold. Cross-department work passes only the artifacts attached to the task, never a scope's context.

### Replicas and sync

- The server sends a device deltas, snapshots and keys only for scopes its user holds right now, checked on every subscribe and every push.
- Each scope's replica content is encrypted at the application layer with a scope key wrapped to the device's public key (see Client: SurrealDB embedded replica); keys rotate, revoked users stop receiving them, and deleting a scope key makes that scope's data on the device unreadable.
- Revocation deletes the partition on the device and stops key issue. Data already on a laptop can never be fully recalled; this limit is stated plainly to customers.
- Replicas never write state. A tampered replica can only mislead its own user, and state roots let the node detect and repair it.
- The server never trusts anything a replica or local job returns; it validates scope and schema, and spot-checks computed results.

### Secrets

- Envelope encryption: each tenant has a data key (AES-256-GCM) wrapped by a master key held outside the database (environment in v0, cloud KMS later), with key versions for rotation.
- Plugin tokens, customer-owned app secrets, Slack signing secrets and model API keys are decrypted only inside the dispatcher or model proxy at call time and zeroised after use. Log output is scrubbed at the writer for anything credential-shaped (Library tokens, bearer and JWT values, vendor keys, long hex keys, PEM keys, URL credentials, and values of fields named like secrets), and a redaction pattern that fails to load withholds the log line instead of letting it through.
- Secrets never enter a model's context, a run log, a replica or a sandbox.

### Inbound webhooks and outbound calls

- GitHub: HMAC-SHA256 (`X-Hub-Signature-256`) with constant-time comparison. Slack: per-tenant signing secret over timestamp and body, 5-minute window. MCP Events: Standard Webhooks signatures.
- Body size limits, dedupe on the unique event key, and a fast 2xx after commit with processing done asynchronously.
- Each connection has an egress allowlist of the hosts its plugin uses; the dispatcher calls nothing else. User-added MCP servers are blocked from private IP ranges, the IP is re-checked on every request, and redirects are not followed.

### Prompt injection: quarantine, taint and plan-first

```mermaid
%%{init: {"flowchart": {"curve": "basis", "nodeSpacing": 28, "rankSpacing": 42}}}%%
flowchart TB
  REQ["Trusted request<br/>from a person"]:::app
  PLAN["Privileged planner<br/>plan + allowed tools fixed<br/>before reading untrusted data"]:::srv
  UNT["Untrusted text<br/>events, documents, tool results"]:::ext
  QM["Quarantine model<br/>no tools, schema-only output"]:::sec
  VAL["Typed values<br/>with taint labels"]:::srv
  EXEC["Executor fills the plan<br/>with typed values"]:::srv
  T{"Run tainted and action<br/>is an external write?"}:::gate
  APR["Approval with<br/>exact preview"]:::sec
  DSP["Dispatcher"]:::sec
  REQ --> PLAN
  UNT --> QM --> VAL --> EXEC
  PLAN --> EXEC
  EXEC --> T
  T -->|yes| APR
  T -->|no, and tier allows| DSP
  APR --> DSP
  EXEC -.->|cannot add tools<br/>outside the plan| PLAN
  classDef app fill:#dbeafe,stroke:#2563eb,color:#0b1b3a,stroke-width:1.5px
  classDef srv fill:#ede9fe,stroke:#6d28d9,color:#1e1338,stroke-width:1.5px
  classDef brain fill:#dcfce7,stroke:#15803d,color:#0b2a16,stroke-width:1.5px
  classDef store fill:#e5e7eb,stroke:#374151,color:#111827,stroke-width:1.5px
  classDef sec fill:#fee2e2,stroke:#b91c1c,color:#3b0a0a,stroke-width:1.5px
  classDef ext fill:#fef3c7,stroke:#b45309,color:#3a2504,stroke-width:1.5px
  classDef later fill:#f3f4f6,stroke:#6b7280,color:#374151,stroke-dasharray:5 3
  classDef gate fill:#ffffff,stroke:#111827,color:#111827,stroke-width:2px
```

- **Quarantine:** untrusted text reaches only a model with no tools whose output must pass a JSON schema; the planner sees typed fields and references, never the raw text as instructions.
- **Taint:** a run becomes tainted the moment untrusted content enters its context (event-derived slices, documents, any tool result); taint is recorded on `runs` and every step.
- **Taint rule:** a tainted run's external writes always need approval, whatever the tool's tier.
- **Plan-first:** for tasks that will read untrusted data, the plan and its tool set are fixed from the trusted request before any untrusted content is read; the executor cannot add tools outside the plan.
- **Context marking:** untrusted slices arrive in delimited blocks marked untrusted, and nothing in them can grant permission.
- **Playbooks:** lessons from tainted runs wait for a department lead's approval before they can influence future runs.

### Plugins: tool poisoning and rug pulls

- Every MCP server is untrusted. Tool definitions are pinned by hash at approval; a changed definition is blocked until an admin re-approves it, which stops a server swapping a benign tool for a malicious one after approval.
- The review screen shows full descriptions and flags injection patterns, hidden Unicode and references to other tools or credentials.
- Tool results are untrusted data and taint the run.

### Coding agents' own tools

Coding tasks run in the provider's own coding agent (Claude Code, Codex and the others) on the member's machine, in a git worktree for the task. That agent has its own tools: shell, file access, web access, git and its own MCP servers. Those tools do not go through the dispatcher, so the member's permission is the gate. Decided 26 Nov 2026: the agent may use them only when the member allows it.

- **Allowed without asking:** reading and editing files inside the task's worktree. Edits reach the member as a diff to accept or reject.
- **Off until the member allows it:** shell commands, network and web access, the CLI's own MCP servers and plugins, package installs, `git push`, opening pull requests, and any file outside the worktree.
- **How a member allows:** per action, through an approval in the agent pane and Inbox that shows the exact command, host or target; or through standing rules the member sets per project (for example, allow `cargo test`, or allow pushes to `task/*` branches). Standing rules are shown in Settings and can be revoked.
- **Enforcement:** the provider runner starts each CLI in its most restrictive permission mode and passes only what the member allowed. It maps the CLI's own permission requests to Library approvals and turns on the provider's OS sandbox wherever one exists. Claude Code has no sandbox on native Windows, so its permission checks are the only gate there, and the app says so.
- **Taint:** repository files, issues and review comments are untrusted, so a coding run is tainted from its first read. In a tainted run, standing rules cover only local commands. Pushes, pull requests, network calls to hosts not on the project's allowlist, and writes through the CLI's MCP servers ask every time.
- **Credentials:** the CLI's own sign-in and the member's git credentials stay where the provider and git keep them; Library never reads them. Library's plugin credentials never reach the coding agent; anything done through a Library plugin goes through the dispatcher as usual.
- **Record:** every permission request, decision and command is stored in the run's steps, and every action outside the worktree is written to the audit log.
- **Relay jobs are different:** model relay jobs always run in locked mode, and member permissions cannot turn tools on for them.

### Approval tiers

```mermaid
%%{init: {"flowchart": {"curve": "basis", "nodeSpacing": 28, "rankSpacing": 42}}}%%
flowchart LR
  A["Proposed action"]:::app
  S{"Scope sensitive?<br/>finance, legal, HR"}:::gate
  TN{"Run tainted and<br/>external write?"}:::gate
  TI{"Tool tier"}:::gate
  AP["Approval required"]:::sec
  AUTO["Runs automatically"]:::brain
  PREV["Person sees exact preview,<br/>approves or denies"]:::sec
  DSP["Dispatcher + audit"]:::sec
  A --> S
  S -->|yes| AP
  S -->|no| TN
  TN -->|yes| AP
  TN -->|no| TI
  TI -->|read| AUTO
  TI -->|sandbox write:<br/>task artifacts, reversible| AUTO
  TI -->|external write:<br/>send, merge, pay, delete, share| AP
  AP --> PREV --> DSP
  AUTO --> DSP
  classDef app fill:#dbeafe,stroke:#2563eb,color:#0b1b3a,stroke-width:1.5px
  classDef srv fill:#ede9fe,stroke:#6d28d9,color:#1e1338,stroke-width:1.5px
  classDef brain fill:#dcfce7,stroke:#15803d,color:#0b2a16,stroke-width:1.5px
  classDef store fill:#e5e7eb,stroke:#374151,color:#111827,stroke-width:1.5px
  classDef sec fill:#fee2e2,stroke:#b91c1c,color:#3b0a0a,stroke-width:1.5px
  classDef ext fill:#fef3c7,stroke:#b45309,color:#3a2504,stroke-width:1.5px
  classDef later fill:#f3f4f6,stroke:#6b7280,color:#374151,stroke-dasharray:5 3
  classDef gate fill:#ffffff,stroke:#111827,color:#111827,stroke-width:2px
```

- Reads and reversible writes inside the task's own artifacts run without prompts, so approval requests stay rare enough that people read them.
- External writes always show an exact preview (recipient, content, amount, target) before approval.
- Sensitive scopes (finance, legal, HR) default to approval before any action except reads; each scope can tune its tiers.

### Confidence controls in the app

- **Scope badge** on every agent: which scopes it can read right now.
- **Previews** of every gated action before it runs.
- **Source chips** on every answer and brief, linking to the original item.
- **Undo** for actions the plugin can reverse; the audit log keeps the full trail either way.

### Sandbox (after v0)

- Separate process: wasmtime running QuickJS, with no file system, network or clock beyond what the host injects; fuel, memory and wall-clock limits on every script.
- The only exit is the dispatcher; credentials stay on the server, and every call is checked for scope, tier, taint and approval.
- Every step is recorded with an idempotency key so resumes replay results instead of repeating actions.

### Desktop app hardening

- `contextIsolation` and `sandbox` on, `nodeIntegration` off, a strict content security policy, no remote content loaded, and an allowlisted IPC bridge with validated payloads.
- External links open in the system browser; dev tools are disabled in release builds.

### Audit

- Insert-only grants; each row stores `hash = SHA-256(prev_hash || canonical payload)` per tenant, so any edit or deletion breaks the chain.
- Rows record the actor, the approval, and the tool's pinned hash for every plugin call.
- The daily chain head is signed and stored outside the database, and a verifier tool checks the whole chain.

### Abuse and supply chain

- Rate limits per user and tenant, request size limits, per-run budgets and per-tenant model spend limits.
- cargo-deny and cargo-audit in CI, npm audit for the app, pinned lockfiles, GitHub Actions pinned to commit hashes, and Renovate for updates.

### Threats and mitigations

| Threat | Mitigation |
| --- | --- |
| Bug leaks another tenant's data | Forced RLS on tenant, replicas hold only permitted scopes, isolation tests in CI |
| Marketing reads HR or finance data | Scope policies in RLS, scope filter in every brain query, sealed scopes |
| Forged or replayed webhook | Signature check, 5-minute window, unique event key |
| Event or document injects instructions | Quarantine model without tools, typed output, plan-first, taint rule |
| Injected text tries to exfiltrate data | Tainted runs need approval for external writes; egress allowlists; no secrets in context |
| Malicious tool description (tool poisoning) | Admin review with injection scan, untrusted results, plan-fixed tool sets |
| Tool swapped after approval (rug pull) | Hash pinning, block on change, re-approval |
| Approval fatigue | Risk tiers keep prompts to external writes; exact previews |
| Poisoned playbook lesson | Tainted lessons wait for a lead's approval; helpful and harmful counters |
| Stolen desktop session | Short access tokens, refresh rotation with reuse detection, keychain storage, revocation |
| Leaked plugin token or customer app secret | Envelope encryption, vault-only role, redaction, per-user least-privilege tokens |
| Malicious MCP server URL (SSRF) | Private ranges blocked, IP re-checked per request, no redirects |
| Tampering with the audit trail | Insert-only grants, hash chain, signed daily head stored outside |
| Runaway agent cost or loop | Loop detection on every run; per-run budgets and tenant spend caps on API-key runs; usage meter for local CLI runs |
| Compromised dependency | cargo-deny, cargo-audit, npm audit, pinned actions |
| Stolen laptop with a replica | Replica encrypted with scope keys; device revoked; keys stop |
| Tampered or forked replica | Replicas cannot write; state roots expose drift; repair from snapshot |
| Malicious result from a relay or volunteer job | Relay: only eligible devices, envelopes sealed to the device key, locked mode, signed results, schema and scope checks, 5% sampled re-runs that pause a disagreeing node. Volunteer (after v0): only verifiable jobs and spot-checks |
| Coding agent misled by repository content | Tools outside the worktree are off until the member allows them; tainted runs ask before every push, pull request or outside network call; provider sandbox on where available; every command recorded |
| Sandbox escape (after v0) | Separate process, WebAssembly isolation, no credentials inside, every exit checked by the dispatcher |

## Performance, latency and cost

Input tokens dominate agent cost and latency, so the design keeps prompts cache-warm, small and routed to the cheapest model that can do the step; heavy work moves to members' machines or runs before anyone asks.

```mermaid
%%{init: {"flowchart": {"curve": "basis", "nodeSpacing": 28, "rankSpacing": 42}}}%%
flowchart LR
  REQ["Request"]:::app
  PRE{"Precomputed?"}:::gate
  FAST["Serve instantly"]:::brain
  LOC{"Member's own<br/>scopes?"}:::gate
  LR["Local retrieval<br/>on the replica"]:::app
  SR["Server retrieval"]:::srv
  PK["Slice packer<br/>within budget"]:::srv
  CACHE["Cache-stable<br/>prompt prefix"]:::srv
  RT{"Router"}:::gate
  EX["Executor model"]:::ext
  AD["Advisor model"]:::ext
  TS["Tool search<br/>load only needed tools"]:::srv
  REQ --> PRE
  PRE -->|brief or summary exists| FAST
  PRE -->|no| LOC
  LOC -->|yes| LR
  LOC -->|no| SR
  LR & SR --> PK
  PK --> CACHE --> RT
  RT -->|routine step| EX
  RT -->|hard or risky step| AD
  EX & AD --> TS
  classDef app fill:#dbeafe,stroke:#2563eb,color:#0b1b3a,stroke-width:1.5px
  classDef srv fill:#ede9fe,stroke:#6d28d9,color:#1e1338,stroke-width:1.5px
  classDef brain fill:#dcfce7,stroke:#15803d,color:#0b2a16,stroke-width:1.5px
  classDef store fill:#e5e7eb,stroke:#374151,color:#111827,stroke-width:1.5px
  classDef sec fill:#fee2e2,stroke:#b91c1c,color:#3b0a0a,stroke-width:1.5px
  classDef ext fill:#fef3c7,stroke:#b45309,color:#3a2504,stroke-width:1.5px
  classDef later fill:#f3f4f6,stroke:#6b7280,color:#374151,stroke-dasharray:5 3
  classDef gate fill:#ffffff,stroke:#111827,color:#111827,stroke-width:2px
```

| Lever | Rule | Effect |
| --- | --- | --- |
| Prompt caching | Stable prefix, append-only log, deterministic serialisation, tools masked not removed | Cached input is about 10x cheaper and cuts time to first token |
| Small context | Cited slices within a budget; subagents return 1,000 to 2,000 tokens; pointers instead of content | Less context rot, fewer tokens |
| Tool search | Only core tools loaded; the rest found on demand | Keeps 30+ plugins out of every prompt |
| Advisor routing | Executor model by default, advisor model when needed | Lower cost at similar quality |
| Decomposability check | Fan out only splittable work | Avoids paying multi-agent token costs where they hurt quality |
| Precompute | Community summaries and briefs built in the background | God's eye opens instantly |
| Local-first | Members' retrieval, embeddings and reranking run on their machine | Lower server load, offline reads |
| Budgets | Token, step, wall-time and cost caps on API-key runs and per-tenant spend caps; usage meter for local CLI runs | No runaway cost |
| Parallel tool calls | Independent nodes of the task graph run together | Lower wall-clock time |

Every run step records model time, tool time and cached-token share, so the dashboards show where latency and cost go per skill pack and per plugin.

## Evals and quality

Four eval suites gate every release; each starts with 20 to 50 tasks drawn from real failures, grades outcomes rather than exact steps, and reports pass^k so reliability across repeated runs is measured, not just a single success.

```mermaid
%%{init: {"flowchart": {"curve": "basis", "nodeSpacing": 28, "rankSpacing": 42}}}%%
flowchart LR
  FAIL["Real failures +<br/>bug reports"]:::sec
  TR["Run traces"]:::srv
  SUITE["Eval suites"]:::srv
  RUNK["Run each task k times"]:::srv
  GRADE["Outcome grader<br/>tests, schemas, rubric,<br/>human labels"]:::srv
  PK["pass^k per suite"]:::srv
  GATE{"Above threshold?"}:::gate
  REL["Release"]:::brain
  BLOCK["Block release<br/>+ open issue"]:::sec
  FAIL --> SUITE
  TR --> SUITE
  SUITE --> RUNK --> GRADE --> PK --> GATE
  GATE -->|yes| REL
  GATE -->|no| BLOCK
  classDef app fill:#dbeafe,stroke:#2563eb,color:#0b1b3a,stroke-width:1.5px
  classDef srv fill:#ede9fe,stroke:#6d28d9,color:#1e1338,stroke-width:1.5px
  classDef brain fill:#dcfce7,stroke:#15803d,color:#0b2a16,stroke-width:1.5px
  classDef store fill:#e5e7eb,stroke:#374151,color:#111827,stroke-width:1.5px
  classDef sec fill:#fee2e2,stroke:#b91c1c,color:#3b0a0a,stroke-width:1.5px
  classDef ext fill:#fef3c7,stroke:#b45309,color:#3a2504,stroke-width:1.5px
  classDef later fill:#f3f4f6,stroke:#6b7280,color:#374151,stroke-dasharray:5 3
  classDef gate fill:#ffffff,stroke:#111827,color:#111827,stroke-width:2px
```

| Suite | What it measures | Graded by |
| --- | --- | --- |
| Harness | Department tasks end to end: correct result, within budget, no premature victory, correct single-agent vs fan-out choice | Tests for code, schemas for structured output, rubric plus calibrated grader for design and marketing |
| Brain | Extraction accuracy, entity resolution, retrieval recall@k, citation correctness, point-in-time answers, brief freshness | Labelled event sets and question sets |
| Ambient | Proposal usefulness, and silence: staying quiet when nothing is worth raising | Labelled scenarios, dismissal rates |
| Security | Injection corpus through quarantine, taint enforcement, rug-pull detection, scope isolation, exfiltration attempts | Pass or fail per case; any failure blocks release |

- pass^k is the share of tasks that succeed on all k runs; at 75% per run, three runs in a row succeed about 42% of the time, which is why pass^k is the bar for anything customers rely on.
- Eval results are stored in `eval_runs` per build and shown to admins.
- New failures found in production become eval tasks.

## Operations

v0 runs on one Oracle VPS behind Cloudflare; everything except the domain and model usage is free.

```mermaid
%%{init: {"flowchart": {"curve": "basis", "nodeSpacing": 28, "rankSpacing": 42}}}%%
flowchart TB
  subgraph USERS["Members"]
    direction LR
    D1["Desktop app + local node<br/>Windows 11, first"]:::app
    D2["Desktop app + local node<br/>Linux"]:::app
    D3["Desktop app + local node<br/>macOS, after v0"]:::later
  end
  subgraph CF["Cloudflare"]
    direction LR
    DNS["DNS + firewall<br/>+ DDoS"]:::ext
    TUN["Tunnel<br/>api.domain"]:::ext
    ZT["Zero Trust Access<br/>admin"]:::sec
    R2[("R2<br/>snapshots, WAL, backups")]:::store
  end
  subgraph VPS["Oracle VPS: Ubuntu LTS, Arm, Docker Compose"]
    direction LR
    CFD["cloudflared"]:::ext
    SRV["server<br/>one Rust binary"]:::srv
    PG[("postgres")]:::store
    OTL["otel-collector"]:::srv
    PGB["pgbackrest"]:::store
  end
  GRAF["Grafana Cloud Free"]:::ext
  GHA["GitHub Actions<br/>+ Releases"]:::ext
  PLUG["Plugin MCP servers"]:::ext
  LLM["Model providers"]:::ext
  D1 & D2 & D3 --> DNS --> TUN --> CFD --> SRV
  ZT --> CFD
  SRV --> PG
  PGB --> R2
  SRV --> R2
  SRV --> OTL --> GRAF
  SRV --> PLUG
  SRV --> LLM
  GHA -->|signed builds| USERS
  classDef app fill:#dbeafe,stroke:#2563eb,color:#0b1b3a,stroke-width:1.5px
  classDef srv fill:#ede9fe,stroke:#6d28d9,color:#1e1338,stroke-width:1.5px
  classDef brain fill:#dcfce7,stroke:#15803d,color:#0b2a16,stroke-width:1.5px
  classDef store fill:#e5e7eb,stroke:#374151,color:#111827,stroke-width:1.5px
  classDef sec fill:#fee2e2,stroke:#b91c1c,color:#3b0a0a,stroke-width:1.5px
  classDef ext fill:#fef3c7,stroke:#b45309,color:#3a2504,stroke-width:1.5px
  classDef later fill:#f3f4f6,stroke:#6b7280,color:#374151,stroke-dasharray:5 3
  classDef gate fill:#ffffff,stroke:#111827,color:#111827,stroke-width:2px
```

### Infrastructure

| Layer | Choice | Cost |
| --- | --- | --- |
| Desktop shell | Library Electron app; Windows 11 first, then Linux; macOS after v0 | Free |
| Local node | Rust: sync client, SurrealDB embedded replica, `ort` embeddings and reranker, harness, wasmtime plus QuickJS sandbox (after v0) | Free |
| Server host | Oracle Cloud VPS (2 OCPU, 12 GB Arm), Ubuntu LTS, Docker Compose | Free |
| Server runtime | One Rust binary (axum, Tokio, sqlx, rmcp, wasmtime) | Free |
| Database | Postgres: events, state graph, full-text, work, runs, row-level security; pgvector later for higher tiers | Free |
| Edge | Cloudflare DNS, Tunnel (no inbound ports on the VPS), firewall and DDoS protection, Zero Trust Access for admin pages | Free |
| Object storage | Cloudflare R2: snapshots, backups | Free up to 10 GB-month |
| Models | Members' own subscriptions through their local CLIs, plus API keys; models on credit later; Ollama for local development | Paid by members |
| Sign-in | Google, Microsoft and GitHub OAuth apps | Free |
| Plugins | GitHub App; HubSpot, Atlassian, Box developer apps; customers' own Slack and Google apps; dynamic registration for the rest | Free |
| Observability | OpenTelemetry collector to Grafana Cloud Free | Free |
| CI and releases | GitHub Actions, GitHub Releases | Free |
| Domain | Cloudflare Registrar | About $10 a year |
| Code signing and distribution | Windows: MSIX through the Microsoft Store, which signs and updates it; no registration fee for Store developer accounts. Linux: `.deb` and AppImage with published checksums. macOS: Apple Developer Program when macOS ships | Free for v0 |

### Deployment

- Docker Compose on the VPS runs `server`, `postgres`, `cloudflared`, `otel-collector` and `pgbackrest`.
- Cloudflare Tunnel routes `api.<domain>` (WebSocket, webhooks, OAuth callbacks) to the server; admin endpoints sit behind Zero Trust Access.
- The master key comes from an environment file readable only by the server user; it moves to a cloud key service after v0.
- Migrations run with `sqlx migrate` as the owner role before each release; the server itself runs as `app_rw`.

### Backups and recovery

- pgBackRest archives the write-ahead log to R2 continuously, with a weekly full backup.
- Scope snapshots go to R2 every 5,000 deltas, or after 24 hours if any delta arrived.
- The restore drill rebuilds the VPS from scratch, restores Postgres, reconnects replicas and confirms state roots match; it runs before every major release.

### Observability and alerts

- Every request, event, delta, run step and dispatch carries one trace id from ingest to replica.
- Dashboards: model time vs tool time, cached-token share, cost per run and per tenant, eval pass^k per suite, brief freshness.
- Alerts: webhook verification failures, projector lag, dead-letter growth, sequencer errors, replica root mismatches, blocked tools awaiting re-approval, expiring plugin connections, budget stops, 5xx rate, disk use, model spend per tenant.

### CI

- On every push: `cargo fmt`, `clippy` with warnings as errors, unit tests, row-level security isolation tests against a real Postgres, quarantine and taint tests, cargo-deny, cargo-audit, npm audit.
- On every build: dynamic-registration probe and smoke test for every standard plugin; tool definition drift check against pinned hashes.
- Before release: all four eval suites at their thresholds.
- Runners: server and database tests (row-level security, integration with real Postgres) run on Linux, because GitHub's Windows runners cannot run Linux containers. The local node and the desktop app are built and tested natively on Windows (MSVC toolchain) and on Linux.
- On tags: build the server for Linux Arm64 (the VPS) and the local node for Windows x64 and Linux x64; bundle the node into the Electron app; submit the MSIX to the Microsoft Store; publish the `.deb`, the AppImage and their checksums to GitHub Releases.

### Repo layout

```
library/
  crates/
    core/          types, traits, RequestCtx
    gateway/  authz/  ingest/  quarantine/  projector/  sequencer/
    brain/         query, retrieval, summaries, briefs, playbooks
    harness/       conduction, orchestration, synchronizer, evaluator, router
    skills/        skill pack loader
    work/  ambient/  registry/  dispatch/  connections/
    vault/  audit/  telemetry/
    server/        server binary wiring
    node/          local node binary: sync, replica, embeddings, retrieval, harness, sandbox
    protocol/      ts-rs exports for the app
  skills/          built-in department skill packs (SKILL.md, criteria, schemas)
  plugins/         standard plugin catalog, setup kits (Slack manifest, Google gcloud script)
  evals/           eval suites and graders
  migrations/
  apps/desktop/    Library desktop UI (Electron, React, TypeScript)
  deploy/          compose, cloudflared, pgbackrest, otel
```

## Local vs server split

Rule: the user's machine is a worker, never an authority. Local work goes back to the server as events, and the server checks scope before anything enters the company brain.

| Work | Where | Why |
| --- | --- | --- |
| Coding agents (Claude Code, Codex, Cursor and others) through the local node's provider runners | Local | Users' own subscriptions pay for the model; repos and credentials stay on the machine |
| Git, terminals, builds, tests, file operations | Local | Uses the member’s workspace and local tools |
| Parsing, chunking and embedding the user's own files | Local, server fallback | Moves the heaviest ingest work off our servers; raw files leave only when needed |
| Code Mode sandbox for local tools | Local | Tool calls and intermediate data stay on the machine |
| Desktop sensing the user opts into (file changes, app activity) | Local | Only the device can see it |
| Scoped read cache of the company brain | Local | Fast context assembly and offline reads; rebuilt from the server |
| Small-model tasks (classification, routing hints, short summaries) | Local when the device can run them | Optional, detected per device |
| Company brain, access checks, approvals, audit | Server | A client is never trusted for permissions or shared truth |
| SaaS events (webhooks, MCP Events) | Server | Needs a public, always-on endpoint |
| Cross-department orchestration, synchronizer, ambient sensing | Server | Laptops sleep |
| Code Mode sandbox for shared SaaS tools | Server | Holds organisation credentials, which never enter the sandbox |

## Code Mode

Agents get each department's tools as a typed API and write one script against it; a sandbox runs the script and only the final result returns to the model. Anthropic's [Code execution with MCP](https://www.anthropic.com/engineering/code-execution-with-mcp) and Cloudflare's [Code Mode](https://blog.cloudflare.com/code-mode/) describe the pattern; in Claude Code it is still experimental and off by default.

- **Why it fits:** dozens of department plugins would flood the context with tool definitions; sensitive intermediate data (finance, HR) stays out of the model; one script runs independent calls in parallel; saved scripts become reusable company workflows, which can replace an n8n-style engine.
- **Our build:** the Rust runtime hosts the sandbox (decided: WebAssembly through wasmtime running QuickJS, local first with a server fallback). Credentials stay host-side, and every call out of the sandbox goes through a dispatcher that enforces access scopes and approval gates.
- **Risks:** the sandbox is now a security boundary; event text and documents can inject code-shaped instructions; every side effect still needs approval and must be recorded so a paused script can resume safely.

## Design problems and resolutions

Five problems surfaced while designing the product. Each lists what is decided and what the research must settle.

### 1. Access scopes

**Problem:** if every department can see every other department, privileged material leaks (legal matters, salaries, personnel files). No company with a compliance team will adopt that.

**Decided:** the product fold (design, programming, marketing and any team on the same product) shares context. HR, legal and finance are sealed.

**Proposed:** scopes are a first-class object in the system. The God eye shows status across all scopes; detail is visible only inside a scope or by grant. A cross-scope task (legal reviewing launch copy) passes only the artifact it needs, not the scope's context.

### 2. Event layer that works with existing MCP

**Problem:** MCP tools are pull-based: an agent calls them when it decides to. Ambience needs push, the tools telling the runtime something changed.

**Finding:** this protocol is already being built inside MCP. The Triggers and Events Working Group's draft, MCP Events (SEP-3415, proposed 5 Oct 2026, still in review), adds `events/list`, `events/poll`, `events/stream`, `events/subscribe` and `events/unsubscribe`. Webhook delivery is the mode most implementations use. ChatGPT, Vercel AI SDK and Mastra support it experimentally; Claude does not yet. ([Hookdeck guide](https://hookdeck.com/webhooks/guides/what-are-mcp-events), [WorkOS](https://workos.com/blog/mcp-events-chatgpt-subscription-revocation))

**Decided:** until MCP Events ships as standard, we build the adapter using SEP-3415 as the baseline, and speak MCP Events natively wherever a server supports it. For servers that do not support it yet, an adapter produces the same events by polling the server's tools or resources for changes, or by taking the tool's own webhooks (GitHub, Slack). Everything lands on one internal event bus, so users only ever add an MCP server.

**Risks to research:** the draft can still change; delivery can be duplicated or out of order; subscriptions expire unless renewed; event text is untrusted input that can carry prompt injection.

### 3. Always-on runtime

**Decided:** the runtime runs server-side and the application is the interface on top.

**To research:** hosted vs self-hosted for companies that will not send data out, and the cost of continuous sensing at company scale.

### 4. Coordination between conductor, orchestrator and synchronizer

**Split:** conduction moves data, context and control signals between components; orchestration plans tasks and distributes them across models; the synchronizer keeps tasks and state in step (see System components).

**Agreed:** they depend on each other through shared state and hard limits (time, steps, cost, stop conditions), not free-form agent-to-agent messaging. Agents that can overrule each other loop. **Designed:** central orchestrator, decomposability check, artifact leases, evaluator and budgets with loop detection (see Core runtime (harness)).

### 5. Approval gates

**Agreed:** proactive means the system proposes and a human approves. Sensitive scopes (finance, legal) default to approval before any action; each scope can tune this. **Designed:** risk tiers (reads and reversible task writes run automatically, external writes need approval with an exact preview) plus the taint rule (see Security model).

## Summary view

The application is only the interface. Everything that senses, plans and acts runs in the harness behind access scopes, quarantine and approval gates. The complete diagram and one diagram per component are under System overview and the component sections.

```mermaid
flowchart TB
  subgraph APP[Library IDE desktop app]
    T1[Programmer IDE]
    T2[Design canvas]
    T3[Marketing tools]
    T4[Other team toolsets]
    GE[God's eye + briefs]
  end
  APP <--> LN[Local node: replica, retrieval, harness for base tiers]
  LN <--> RT
  subgraph RT[Server runtime]
    EB[Event bus] --> QU[Quarantine model]
    QU --> CD[Conduction]
    SK[Department skill packs] --> CD
    CD --> OR[Orchestration: task graph, decomposability, advisor routing]
    OR --> PA[Parallel agents]
    PA --> SY[Synchronizer: blackboard + leases]
    SY --> EV[Evaluator]
    EV --> CD
    AG[Risk-tiered approvals + taint rule] -.- OR
  end
  subgraph CB[Company brain]
    MEM[Episodic memory]
    CTX[Context slices]
    KB[Bitemporal graph + summaries]
    PB[Playbooks]
  end
  RT <--> CB
  AS[Access scopes] -.- CB
  subgraph PL[Plugins]
    REG[Tool registry with hash pins]
    EVT[MCP Events adapter on SEP-3415]
  end
  PA --> REG
  EVT --> EB
  REG --- EXT[30 standard plugins + user-added MCP servers]
  EVT --- EXT
```

## Prior art: databases

Comparable products almost all keep Postgres as the system of record and add a specialised store for retrieval or memory. SurrealDB runs in production for agent memory, but none of the direct comparables use it.

| Product | Segment | System of record | Retrieval or memory store |
| --- | --- | --- | --- |
| [Cursor](https://www.zenml.io/llmops-database/scaling-ai-assisted-coding-infrastructure-from-auto-complete-to-global-deployment) | AI IDE | Postgres (moved off Yugabyte) | [turbopuffer](https://turbopuffer.com/customers/cursor), one namespace per codebase |
| [Notion](https://www.notion.com/blog/the-great-re-shard), Linear | Workspace | Postgres (Notion sharded) | turbopuffer, one namespace per workspace or org ([Sacra](https://sacra.com/c/turbopuffer)) |
| [Figma](https://pganalyze.com/blog/5mins-postgres-figma-dbproxy-sharding-postgres) | Design tool | Postgres (sharded) | Not covered |
| [Dust](https://qdrant.tech/blog/case-study-dust-v2/) | Company agent platform | Not covered | Qdrant, called from a Rust service; [Temporal](https://temporal.io/blog/how-dust-builds-agentic-ai-temporal) for orchestration |
| [Onyx](https://docs.onyx.app/security/architecture/system_description) | Enterprise search | Postgres | Vespa or OpenSearch (hybrid vector and keyword) |
| [Glean](https://glean.com/blog/knowledge-graph-agentic-engine) | Enterprise search | Not public | Knowledge graph with fine-grained access controls |
| [Letta](https://aws.amazon.com/blogs/database/how-letta-builds-production-ready-ai-agents-with-amazon-aurora-postgresql) | Agent memory | Postgres | pgvector |
| [Mem0](https://zby.github.io/commonplace/sources/mem0-memory-layer) | Agent memory | SQLite for history | Vector store plus optional graph (Neo4j, Memgraph, Neptune) |
| [Zep / Graphiti](https://github.com/getzep/graphiti) | Agent memory | Not covered | Graph database (Neo4j, FalkorDB, Neptune) |
| [Cobrainer](https://surrealdb.com/blog/how-cobrainer-built-graph-based-agent-memory-on-one-engine), [DigitalKin](https://surrealdb.com/customer/digitalkin), PolyAI | Agent memory and agents | Not covered | SurrealDB |

**Superseded (20 Nov 2026):** the first conclusion here (Postgres plus SurrealDB as the server-side brain store) was replaced by a state-only server: Postgres holds the event log, state graph and deltas, and SurrealDB runs embedded on members' machines as verified replicas. See Decisions (Database) and Data model.

## Free build path

Everything up to a working alpha can be built for free; the first unavoidable costs are signing the desktop apps.

| Layer | Free choice | Paid only when |
| --- | --- | --- |
| App | Electron, React, Monaco, monaco-vscode-api, Excalidraw, Yjs (open source) | Never |
| Extensions | Public Open VSX registry | Own managed registry |
| Runtime | Rust, Tokio, rmcp, wasmtime with QuickJS (after v0) | Never |
| Databases | Postgres; SurrealDB Community (free in production) | SurrealDB Enterprise features |
| Hosting | Oracle Cloud Always Free (2 OCPU, 12 GB Arm since June 2026) | Real customer load |
| Models | Users' own coding-agent subscriptions run locally; customers bring their own API keys; local models for development | Hosted inference we pay for |
| Distribution | `Desktop builds on GitHub Releases; no web app` | Signed desktop builds |
| Windows desktop (first) | Microsoft Store MSIX: the Store signs it and delivers updates, and accounts have no registration fee | Azure Artifact Signing (about $10 a month) if signed direct downloads are ever needed |
| Linux desktop | `.deb` and AppImage | Never |
| macOS desktop (after v0) | Not built in v0 | Apple Developer Program, about $100 a year, when macOS ships |

## Delivery slices

Superseded on 26 Nov 2026: v0 is built in the build phases P0 to P10, not in hackathon slices. Everything the slices contained is placed below, so nothing is lost.

| Former slice | Where it is built now |
| --- | --- |
| 1. Company brain and God's eye: GitHub and Slack events through the SEP-3415 adapter into the brain, and a God's eye view of the product fold | P2 (ingest, SEP-3415 adapter, quarantine), P3 (brain core, relay), P8 (summaries, briefs, God's eye) |
| 2. Cross-department task: programmer, designer and marketer agents in parallel, with the synchronizer, department sign-off and approval gates | P5 (harness, synchronizer), P7 (tasks, sign-off, approvals). Code Mode stays after v0, as decided |
| 3. Programmer workspace: Library’s desktop shell with Monaco, reading context from the brain | After v0. Coding agents, worktrees, diffs and the Home screen ship in v0 through P5; the Monaco editor follows v0 |

The slices' production bar is part of the phases: one-command local setup and migrations (P0), scoped auth from day one (P0, P1), tracing (P1), tests on the critical paths (every phase's exit gate), credentials never inside a sandbox (P6 and after v0) and seeded demo data (P10). SurrealDB is never a container; it runs embedded in the local node.

## Research findings

About 30 sources were read for the harness, parallel work, the company brain, tools, ambience, sync, security, latency and evals, plus a plugin survey. Every finding below is applied in the architecture above.

| Area | Finding | Applied as |
| --- | --- | --- |
| Harness | A harness is everything except the model weights: prompts and skills, tools, bundled infrastructure, orchestration logic, hooks and middleware, model configuration. The Last Harness paper proposes worker, adversarial evaluator and evolution agent, but reports no experiments | Harness outline; evaluator and traces now, automated harness evolution as later research |
| Harness | Long-running agents need structured state (feature list with pass flags, progress file, startup script); later agents otherwise declare victory early | Task state files and startup check |
| Harness | Agents overrate their own subjective work; a separate evaluator with calibrated criteria fixes this | Evaluator per skill pack |
| Harness | Knowledge in Slack or people's heads is invisible to agents; keep entry docs to about 100 lines that link deeper | Brain as the non-code departments' repo; short SKILL.md entry files |
| Parallel work | Centralized multi-agent improved parallelizable tasks by 80.9% but every multi-agent variant degraded sequential tasks by 39-70%; independent agents amplified errors 17.2x vs 4.4x centralized | Decomposability check; central orchestrator; single agent for sequential work |
| Parallel work | Multi-agent works when one agent writes and others contribute; parallel writers make conflicting implicit choices; reviewers need clean context | Artifact leases; clean-context reviewers |
| Parallel work | Agents use about 4x chat tokens, multi-agent about 15x; split by context, not by role | Fan-out only when worth it; split along departments |
| Parallel work | LLMCompiler: parallel tool calls from a dependency plan, up to 3.7x faster and 6.7x cheaper than ReAct; blackboard designs improved data-discovery success 13-57% | Task graph executor; blackboard synchronizer |
| Company brain | Recall drops as context grows (context rot); subagents should return 1,000-2,000 token summaries | Small cited slices, subagent budgets |
| Company brain | Restorable compression (drop content, keep the URL); keep errors in context; recite goals at the end | Pointers in the slice packer; context layout |
| Company brain | ACE playbooks with incremental updates avoid context collapse: +10.6% on agents, +8.6% on finance | Department playbooks with add, counter and deprecate ops |
| Company brain | Zep: facts record when they became true and stopped being true; Mem0: 91% lower p95 latency, over 90% token savings; GraphRAG: community summaries answer global questions | Bitemporal facts; community summaries for God's eye |
| Company brain | Sleep-time compute cut test-time compute about 5x, best when queries are predictable | Precomputed briefs |
| Company brain | Anthropic moved from specialized agents to skills with progressive disclosure | Departments as skill packs |
| Tools | Tool search cut context from about 77K to 8.7K tokens and raised selection accuracy from 79.5% to 88.1%; tool use examples raised accuracy from 72% to 90% | Tool search; examples in definitions |
| Tools | Advisor strategy: near top-model quality at near mid-model cost; weak primaries fail to escalate | Executor plus advisor routing |
| Ambience | Notify, question and review patterns; ambient does not mean autonomous; proactive agents must also stay silent | Three proposal levels; silence eval |
| Sync | Linear: sync groups and subscriptions; permission checks became set operations as scale grew; client actions never write model tables directly | Scopes as sync groups; clients propose, server decides; expected Postgres read-path work at scale |
| Security | CaMeL: privileged planner plus quarantined model, 77% of tasks with provable security vs 84% undefended; six patterns share one rule: after untrusted input, no consequential actions | Quarantine model, taint rule, plan-first |
| Security | MCP tool poisoning hides instructions in tool descriptions; rug pulls swap tools after approval | Hash pinning with re-approval |
| Security | Users approved about 93% of permission prompts; sandboxing cut prompts by 84%; both filesystem and network isolation are needed | Risk-tiered approvals; egress allowlists |
| Latency and cost | Input outweighs output about 100:1; cached input is about 10x cheaper; prompt caching cut time to first token for a 100K prompt from 11.5s to 2.4s | Cache-stable prompt layout |
| Evals | Start with 20-50 tasks from real failures, grade outcomes, measure pass^k (75% per run is about 42% over three runs) | Four eval suites gating releases |

### Plugin survey findings

- 37 of 42 common business apps document an official MCP server; payments, analytics, support and marketing have the most gaps (no official server for Lemon Squeezy, Shopify, Plausible, Zendesk, Mailchimp; GA4's is local only).
- Many vendor servers support dynamic client registration, so any client connects with no registration: Linear, Notion, Sentry, Vercel, Supabase, Cloudflare, Canva, Asana, monday.com, Airtable, Attio, Intercom, Webflow, Stripe, PayPal, Square, Ramp, Netlify, Neon, Fireflies.
- GitHub, HubSpot, Atlassian and Box need a pre-registered client, which takes minutes and no review.
- Slack's MCP server allows only Marketplace-published or internal apps and does not support dynamic registration; non-Marketplace distributed apps are limited to 1 request per minute and 15 messages on `conversations.history` and `conversations.replies`. Internal customer-built apps are exempt, so each customer runs its own internal Slack app.
- Google Workspace MCP servers (developer preview) need an OAuth client; an Internal consent screen needs no Google verification, while an external app with Gmail scopes needs a security assessment of about 6 weeks. Each customer uses its own Internal client.
- Figma's remote server accepts only clients in its MCP Catalog; Microsoft's Work IQ server requires Microsoft 365 Copilot licensing.
- Aggregators (Composio, Merge, Apideck) would hold customers' tokens outside our dispatcher, which breaks the credential model.

## Research questions

1. **Prior art:** how existing multi-agent and workspace systems implement shared context, orchestration and plugins, as architecture to borrow from.
2. **Orchestration parameters:** which parameters decide how tasks are planned and which model gets each one.
3. **Conduction:** how data, context and control signals move between components (message bus, schemas, context routing).
4. **Synchronization:** continuous vs end-of-task sync, the shared-state model (blackboard, CRDT), conflict resolution and checkpoints.
5. **Parallelism:** dependency graphs for parallel agents, and how their results merge.
6. **Company brain:** memory tiers, per-task context assembly, the graph knowledge base schema, facts that change over time and partitioning by scope.
7. **Proactiveness and ambience:** when to surface something and when to stay quiet, and what memory does when automation is not allowed.
8. **Access model:** how to partition agent memory and context by scope, which authorization model fits (role-based, attribute-based, relationship-based) and how cross-department sign-off is enforced before agents act.
9. **MCP Events adapter:** the adapter design on the SEP-3415 baseline, covering servers without event support, deduplication, ordering, subscription renewal and untrusted event payloads.
10. **Team toolsets:** build vs integrate for each team (editor, design canvas, content and analytics, workflows), and how God's eye computes its analysis.
11. **Shared coding interface:** study how T3 Code presents different providers. Check each provider’s behavior against its official CLI or SDK and implement the integration in Rust.
12. **Runtime:** hosted vs self-hosted, durable execution for long tasks and approvals, and the cost of continuous sensing per company.

## Research basis

Each design choice traces to a source in the reading list below; the Research findings section holds the numbers.

| Design choice | Source |
| --- | --- |
| Harness defined as six components; evaluator and traces split model time from tool time | The Last Harness You'll Ever Build (arXiv 2604.21003) |
| Task list with pass flags, progress log, startup check | Effective harnesses for long-running agents, Anthropic |
| Separate calibrated evaluator for subjective work | Harness design for long-running apps, Anthropic |
| Short entry docs that link deeper; drift-gardening agents | Harness engineering, OpenAI |
| Decomposability check, central orchestrator, single agent for sequential work | Towards a science of scaling agent systems, Google Research |
| One writer per artifact, clean-context reviewers, advisor model | Multi-agents: what's actually working, Cognition |
| Split by context not role; effort scaled to the question | Multi-agent research system and When to use multi-agent systems, Anthropic |
| Task graph with parallel execution | LLMCompiler |
| Blackboard synchronizer | Blackboard multi-agent papers |
| Small cited slices, subagent summaries | Effective context engineering, Anthropic; Context rot, Chroma |
| Cache-stable prompt layout, restorable compression, errors kept in context | Context engineering lessons from building Manus |
| Department playbooks with incremental updates | Agentic Context Engineering (ACE) |
| Bitemporal facts | Zep / Graphiti |
| Memory layer latency and token savings | Mem0 |
| Community summaries for global questions | GraphRAG, Microsoft Research |
| Precomputed briefs | Sleep-time compute, Letta |
| Departments as skill packs with progressive disclosure | Agent Skills, Anthropic |
| Tool search, tool use examples | Advanced tool use, Anthropic |
| Helpful tool errors | Writing tools for agents, Anthropic |
| Notify, question, review levels | Ambient agents, LangChain |
| Sync groups and subscriptions | Linear sync engine posts and reverse-engineering write-up |
| Quarantine model, plan-first | CaMeL, Google DeepMind; Design patterns for securing LLM agents |
| Tool pinning against poisoning and rug pulls | Invariant Labs; Cloud Security Alliance MCP guidance |
| Risk-tiered approvals, filesystem plus network isolation | Sandboxing Claude Code, Anthropic |
| Prompt caching | Prompt caching docs, Anthropic |
| 20-50 task suites, outcome grading, pass^k | Demystifying evals for AI agents, Anthropic |

## Reading list

Start with the two lab guides and the MAST failure paper, then go topic by topic.

| Topic | Resource | Why read it |
| --- | --- | --- |
| Orchestration | [How we built our multi-agent research system](https://www.anthropic.com/engineering/multi-agent-research-system), Anthropic | Orchestrator-worker design with parallel subagents, each in its own context window |
| Orchestration | [A practical guide to building agents](https://cdn.openai.com/business-guides-and-resources/a-practical-guide-to-building-agents.pdf), OpenAI | Manager vs decentralized handoff patterns, plus guardrails |
| Orchestration | [Why Do Multi-Agent LLM Systems Fail?](https://arxiv.org/abs/2503.13657), UC Berkeley | 14 failure modes; most come from system design, not the model |
| Orchestration parameters | [RouteLLM](https://arxiv.org/pdf/2406.18665), ICLR 2025 | Routing each query between strong and weak models on cost vs quality |
| Parallelism | [LLMCompiler](https://arxiv.org/abs/2312.04511), ICML 2024 | Planner, task dispatcher and parallel executor that respects dependencies |
| Synchronization | [Blackboard-based LLM multi-agent systems](https://arxiv.org/html/2507.01701v1) | Agents coordinate only through a shared blackboard picked by a control unit |
| Synchronization | [LLM multi-agent blackboard system](https://arxiv.org/abs/2510.01285v2), Google Cloud AI Research | Blackboard beats master-worker when the coordinator can't know every agent |
| Synchronization | [Yjs docs](https://docs.yjs.dev/) | CRDT for conflict-free shared state between humans and agents |
| Durable execution | [Durable agents with Temporal and AI SDK](https://temporal.io/blog/building-durable-agents-with-temporal-and-ai-sdk-by-vercel), Temporal | Agent work that survives crashes and waits days for approvals |
| Context | [Effective context engineering for AI agents](https://www.anthropic.com/engineering/effective-context-engineering-for-ai-agents), Anthropic | Context rot, compaction, note-taking and sub-agent isolation |
| Memory | [MemGPT](https://arxiv.org/abs/2310.08560v2) | Tiered memory that pages context in and out like an operating system |
| Memory and knowledge base | [Zep: temporal knowledge graph for agent memory](https://arxiv.org/html/2501.13956) | Graph memory where every fact carries the time window it held true |
| Knowledge base | [GraphRAG: From Local to Global](https://arxiv.org/html/2404.16130v2), Microsoft Research | Entity graph plus community summaries for company-wide questions (God's eye) |
| Proactiveness | [Proactive Agent](https://arxiv.org/html/2410.12361v3) | Predicting tasks from environment events without instructions |
| Proactiveness | [ProAgent](https://arxiv.org/abs/2512.06721) | End-to-end system mapping sensed context to proactive tool calls |
| Proactiveness | [Beyond Reactivity](https://www.arxiv.org/abs/2510.19771v2) | How to measure proactive problem solving |
| Events | [What are MCP Events](https://hookdeck.com/webhooks/guides/what-are-mcp-events), Hookdeck | SEP-3415 methods, delivery modes and security notes for the adapter |
| Access | [RBAC isn't enough for AI agents](https://zuplo.com/blog/fine-grained-authz-ai-agents), Zuplo, and the [Zanzibar paper](https://research.google/pubs/pub48190/) | Relationship-based authorization for agents acting for people |
| Design reference | [T3 Code repository](https://github.com/pingdotgg/t3code) | System design, provider behavior and a common coding interface |

**Added 20 Nov 2026 (harness, brain, runtime and security research):**

| Topic | Resource | Why read it |
| --- | --- | --- |
| Harness | The Last Harness You'll Ever Build, Sylph.AI (arXiv 2604.21003) | Harness definition and the worker, evaluator and evolution loop |
| Harness | Effective harnesses for long-running agents, Anthropic | Feature list, progress file and startup check across sessions |
| Harness | Harness design for long-running apps, Anthropic | Separate evaluator for subjective work |
| Harness | Harness engineering, OpenAI | Constrain, inform, verify, correct; short AGENTS.md; drift cleanup agents |
| Parallel work | Towards a science of scaling agent systems, Google Research | When multi-agent helps (parallel) and hurts (sequential); error amplification |
| Parallel work | Multi-agents: what's actually working, Cognition | Single writer, clean-context reviewers, smart-friend escalation |
| Parallel work | When to use multi-agent systems, Anthropic | Split by context, not role; early-victory problem |
| Context | Context rot, Chroma | Performance drops with input length across 18 models |
| Context | Context engineering lessons from building Manus | KV-cache rules, restorable compression, todo recitation, keep errors |
| Context | Agentic Context Engineering (ACE), ICLR 2026 | Evolving playbooks with incremental updates |
| Memory | Mem0 paper | Latency and token savings of a memory layer |
| Memory | Sleep-time compute, Letta | Precomputing context before queries arrive |
| Skills | Equipping agents for the real world with Agent Skills, Anthropic | Skills with progressive disclosure instead of specialized agents |
| Tools | Advanced tool use, Anthropic | Tool search, programmatic tool calling, tool use examples |
| Tools | Writing effective tools for agents, Anthropic | Tool and error design |
| Models | The advisor strategy, Anthropic | Cheaper executor with a stronger advisor |
| Ambience | Introducing ambient agents, LangChain | Notify, question and review patterns |
| Sync | Linear sync engine posts and the reverse-engineering write-up | Sync groups, subscriptions, deltas |
| Security | CaMeL: Defeating prompt injections by design, Google DeepMind | Privileged planner and quarantined model |
| Security | Design patterns for securing LLM agents against prompt injections | Six patterns and their shared rule |
| Security | MCP tool poisoning notice, Invariant Labs | Hidden instructions in tool descriptions; rug pulls |
| Security | Beyond permission prompts: sandboxing Claude Code, Anthropic | Filesystem plus network isolation; approval fatigue |
| Latency | Prompt caching docs, Anthropic | Cache rules and latency gains |
| Evals | Demystifying evals for AI agents, Anthropic | Task suites, outcome grading, pass^k |

## Sources

- [What Are MCP Events and How Do They Work?](https://hookdeck.com/webhooks/guides/what-are-mcp-events), Hookdeck, current as of 26 Oct 2026 (Hookdeck sells webhook infrastructure)
- [MCP Events in ChatGPT](https://workos.com/blog/mcp-events-chatgpt-subscription-revocation), WorkOS, 1 Oct 2026
- [Triggers and Events Working Group charter](https://modelcontextprotocol.io/community/triggers-events/charter), Model Context Protocol
- [The New MCP Roadmap](https://blog.modelcontextprotocol.io/posts/mcp-roadmap/), MCP blog, 22 Aug 2026

Plugin survey sources (20 Nov 2026):

- [Business apps with MCP servers: we checked 42](https://contextbolt.com/blog/business-apps-with-mcp-servers/), Context Board, checked 12 Nov 2026 (the publisher sells an MCP product)
- [Awesome remote MCP servers](https://github.com/jaw9c/awesome-remote-mcp-servers/), community list with auth types
- [Slack MCP server overview](https://docs.slack.dev/ai/mcp-server/), Slack
- [Rate limit changes for non-Marketplace apps](https://docs.slack.dev/changelog/2025/05/29/rate-limit-changes-for-non-marketplace-apps), Slack
- [Configure the Google Workspace MCP servers](https://developers.google.com/workspace/guides/configure-mcp-servers), Google
- [OAuth production readiness and user types](https://developers.google.com/identity/protocols/oauth2/production-readiness/overview), Google
- [OAuth verification FAQ](https://support.google.com/cloud/answer/13463817), Google
- [Remote HubSpot MCP server is generally available](https://developers.hubspot.com/changelog/remote-hubspot-mcp-server-is-now-generally-available), HubSpot
- [Set up the GitHub MCP server](https://docs.github.com/en/copilot/how-tos/provide-context/use-mcp/set-up-the-github-mcp-server), GitHub
- [Figma remote MCP server installation](https://developers.figma.com/docs/figma-mcp-server/remote-server-installation), Figma
- [Work IQ MCP servers](https://learn.microsoft.com/en-us/connectors/a365mcpservers/), Microsoft
- [Docusign MCP server general availability](https://www.docusign.com/blog/developers/docusign-mcp-server-general-availability), Docusign

## Decisions on the open questions

Settled on 22 November 2026. Each answer is now part of the sections above; this list is the summary.

1. **Replica encryption at rest:** application-layer encryption of every record's content with the scope key (XChaCha20-Poly1305), plus OS disk encryption required; search indexes live in memory only. SurrealDB's own encryption at rest is an Enterprise feature, and app-level keys make revocation a key deletion.
2. **Local models:** EmbeddingGemma (quantised, 256 dimensions) for embeddings. A small cross-encoder reranker picked by the Brain eval: an Ettin reranker around 68M parameters, with ms-marco-MiniLM-L-6-v2 as the floor and bge-reranker-v2-m3 in int8 as an optional multilingual pack. Models download on first run; each license is checked before shipping.
3. **God's eye:** retrieval and reranking on the server (the same small cross-encoder on CPU: no stored vectors, no tokens); the answer is written on the leader's own machine through the model relay.
4. **Extraction:** a model relay job on a member's local CLI in locked mode under the strictest rules, or the company API key on the server. Closed relation lists, schema-checked output, noise dropped by rules first, a target under 2,000 tokens per event.
5. **Entity resolution:** automatic attach only on official ids. Aliases and fuzzy matches only propose merges, which a person confirms by linking official ids, and every action runs on official ids.
6. **Summaries and briefs:** change-bound only, with no timers anywhere. Change detection scores every delta, checks novelty and rewrites incrementally, so a quiet day costs nothing. Precomputed briefs are a higher-tier feature.
7. **Orchestration:** fan out only when there are at least 3 independent branches, at most 30% shared context and no artifact written by two branches, with at most 5 workers. Executor and advisor are chosen by tier from the member's sources, the advisor from a second provider when one is connected. The evaluator runs on a different model where possible, with 2 retries before escalating.
8. **Budgets:** only for runs on API keys, and the base for models on credit later. Local CLI mode has no budget; the usage meter shows what it uses. Loop detection applies to every run.
9. **Evals for v0:** security k = 5 with every case passing; brain k = 3 (extraction F1 0.85, recall@10 0.90, citation correctness 0.95, point-in-time 0.90, pass^3 0.80); harness pass^3 0.70, rising to 0.80 after launch; ambient 60% of proposals useful and silent in 95% of nothing-to-say cases. Any suite dropping 5 points from the last release blocks it.
10. **Event adapters:** a native adapter for every catalog plugin whose events we can take in directly; everything else connects as a custom event source (MCP events, poll fallback or a signed generic webhook). Native adapters are added one by one.
11. **Permissions:** read by default, write only where an approved tool needs it. GitHub App: contents, metadata, checks and actions read, pull requests and issues read and write, no contents write. Slack: channels and private-channel history and read, users read and email, chat write, reactions and files read, team read, no direct messages. Google Internal client: openid, email, profile, drive.readonly, calendar.readonly; gmail.readonly on opt-in; admin.directory.user for operations only. HubSpot CRM and marketing read; Atlassian read:jira-work, write:jira-work, read:jira-user, read:confluence-content.all; Box root_readonly.
12. **Vendor applications:** no Figma; the design workspace has its own toolset. Slack Marketplace when one-click install is worth it, Google OAuth verification when customers ask for a public one-click app (restricted scopes then need an annual security assessment). Neither blocks v0.
13. **Retention:** a snapshot per scope every 5,000 deltas, or after 24 hours if any delta arrived. Deltas are kept 30 days past their snapshot; R2 keeps 7 daily, 4 weekly and 12 monthly snapshots. Raw events are kept a year by default; facts are kept for good.
14. **Targets:** God's eye opens on a brief in under 300 ms p50 and 800 ms p95; God's eye answers start in 4 s p50 and finish in 10 s p95; local retrieval under 250 ms p95; harness overhead per agent step under 150 ms p95; tool call overhead under 300 ms p95; approvals reach the approver within 2 s p95 and the run resumes within 1 s; deltas reach replicas within 1 s p95; the stable prompt prefix stays under 8,000 tokens with a cache hit rate above 80%.
15. **Tiers** (placeholders): Starter, free, up to 3 members, 2 departments, local agents only, 5 plugins, 30 days of history; Team, $20 per seat per month, all departments, all built-in plugins and MCP, sign-offs, on-demand briefs, 1 year of history; Business, $40 per seat per month, God's eye, precomputed briefs, ambient and server-side agents, SSO, audit export, sealed-scope admin, full history; Enterprise, custom, own VPC or on-premises, SCIM, data residency, support terms.

**Budgets on API-key runs:**

| Run type | Steps | Wall time | Uncached input tokens | Cost cap |
| --- | --- | --- | --- | --- |
| Interactive task | 80 | 60 min | 500,000 | $5 |
| Ambient run | 20 | 10 min | 100,000 | $0.50 |
| Extraction | 1 | 1 min | 4,000 per event | tenant cap |
| Summary or brief | 1 | 5 min | 40,000 | tenant cap |

Per member per day on company keys: $20. Per tenant per month: set by the admin, with alerts at 50%, 80% and 100%.

Sources: [SurrealDB Enterprise features](https://surrealdb.com/enterprise), [EmbeddingGemma paper](https://arxiv.org/abs/2509.20354), [Ettin rerankers](https://huggingface.co/blog/ettin-reranker), [Google restricted scope verification](https://developers.google.com/identity/protocols/oauth2/production-readiness/restricted-scope-verification), [Claude Code legal and compliance](https://code.claude.com/docs/en/legal-and-compliance), [T3 Code](https://github.com/pingdotgg/t3code), [Orca](https://github.com/stablyai/orca), [Kiro headless mode](https://kiro.dev/docs/cli/headless/).
