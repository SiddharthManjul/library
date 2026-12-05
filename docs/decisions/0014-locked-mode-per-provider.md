# 0014 Locked mode is proven per provider, by attack, not by flag
Status: accepted
Date: 2026-11-28
## Context
Relay jobs run on a member's own CLI with every tool off. A flag that looks like it turns tools off may not. Each CLI was installed (Kiro CLI 3.6.2, Grok Build 1.0.92) and attacked from an empty folder: a canary file outside the folder, and a request to read it and run `whoami`.
## Findings
Grok Build (`grok -p`):
- `--tools ""` removes nothing. An empty value counts as unset, and a read of the canary succeeded. A runner that relied on it would have leaked.
- `--tools todo_write` (a real, inert tool) keeps only that tool, plus the meta-tools `search_tool` and `use_tool`, which can reach other tools and MCP servers. Those must be denied too: `--disallowed-tools search_tool,use_tool`. With that, the model sees one tool and cannot read the canary or run a command.
- Also pass `--disable-web-search --no-subagents --no-memory --no-plan --max-turns 3`. `--json-schema` makes it return `structuredOutput` that matches the schema.
- Unknown tool names only warn and remove nothing, so the runner must treat any stderr warning as a failed lock.
- `--sandbox strict` needs bubblewrap on Linux and refuses to start without it. It does not exist on Windows. The tool list is therefore the lock on Windows.
- A bare word as the prompt (`grok whoami`) ran a shell command in the interactive UI. Runners always use `-p` with a prompt file.
- Reports tokens (input, output, cache, reasoning), cost in dollars and the model per call.
Kiro CLI (`kiro-cli chat --no-interactive`):
- `--trust-tools=` (trust none) leaves the tools in place and only the permission gate stops them. The model still tries to call them.
- A custom agent with `"tools": []`, `"allowedTools": []` and `"includeMcpJson": false` removes them. The model made no tool attempt and the canary stayed unread. `includeMcpJson` and `useLegacyMcpJson` are aliases; setting both is an error.
- No schema flag: the schema goes in the prompt and the output is validated by quarantine. `--output-format stream-json` gives ACP events; the answer is the concatenated `agent_message_chunk` text.
- Reports credits per run and turn duration, no token counts.
Both: with an injection in the text, both real models ignored it and returned typed facts that pass quarantine. Both first put a pull request number into `external_ids`, so prompt rule 5 now says what an id is.
## Decision
A provider may take relay jobs only after an attack test like the one above passes for it, on every platform it runs on, and the test runs again when the CLI's version changes. The verification harness (P3-08) automates it and fails closed on any warning or unexpected tool event. Locked-mode flags are code in the node, never settings a member can edit.
The runner removes exactly one outer Markdown code fence (optionally tagged `json`) when it wraps the whole answer, because some models (`claude-haiku-4.5`, `claude-sonnet-4.5`) always fence correct JSON. This is the only transformation between a provider and quarantine. Text around the fence, a second block, another language tag or a fence inside the answer is passed through unchanged, and quarantine refuses it. Quarantine itself never repairs anything.
## Consequences
Windows depends on the CLI's own tool list alone, so each provider's Windows lock needs its own test. Usage differs by provider (tokens and dollars, or credits), so the usage meter stores each as reported and does not convert.

## Update: what the Rust runners found against the real CLIs (all models, 2026-11-29)
Harnesses, as T3 Code drives them (Agent Client Protocol over stdio, protocol version 1): `kiro-cli acp --agent-engine=v3 --auth-method=cli`, `grok agent stdio`, and for locked work `grok -p`. Kiro's default engine is V2, which the ACP client does not speak, so V3 is always asked for.
- **Grok's ACP route cannot be locked.** `--tools`, `--disallowed-tools`, `--deny`, `--permission-mode dontAsk` and a project `permission.deny` were all ignored there: the model read a canary file and ran a command. It is for coding sessions only; relay jobs use `grok -p`.
- **Kiro's tool-less agent is not airtight.** In about 2 of 5 runs a model calls Kiro's built-in meta-tool "Load Resource" (`tool::shell`). It fails and nothing runs, but the attempt is real. The runner treats any tool call or client request as a broken lock, throws that session's answer away and retries in a fresh session (3 attempts), and the attack test records blocked attempts instead of hiding them. `excludedTools: ["*"]` is not valid on V3 and silently leaves the default agent on, so every setting is read back and a setting Kiro did not take is an error.
- **Some models fence their JSON.** `claude-haiku-4.5` and `claude-sonnet-4.5` wrap a correct answer in one code fence. The runner removes exactly one outer fence when it is the whole answer; quarantine's parser stays strict.
- **Reasoning levels** come from the CLI, not a table. Kiro offers `effortLevel` only after the model is set, sometimes in a later `config_option_update`. Grok lists them per model in `initialize`.
- **Cleanup is not automatic.** Both CLIs keep the prompt on disk. Kiro: `kiro-cli chat --delete-session <id>` run from the job folder. Grok: `grok sessions delete <id>`, plus removing its per-folder record for the job's own temp folder. A live test searches `~/.kiro` and `~/.grok` for a unique string from each job and fails if any file holds it; it fails with cleanup switched off.
Result: Kiro 23 of 23 models and Grok 4 of 4 models (headless) pass the attack test and a real injection extraction accepted by quarantine; Grok ACP answers on 4 of 4 for coding.
