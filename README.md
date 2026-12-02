<h3 align="center">
Toloka: A Self-Improving RLM Harness
</h3>

<p align="center">
  <a href="#install">Documentation</a>
</p>

<p align="center">
  <a href="https://github.com/walltime1/prime-agent/actions/workflows/ci.yml">
    <img src="https://github.com/walltime1/prime-agent/actions/workflows/ci.yml/badge.svg" alt="CI" />
  </a>
</p>

Toloka is an open-source coding and research agent for general and long-running work. It is designed around two core abstractions:

- The **Recursive Language Model (RLM)** treats context as variables (*prompt-as-a-variable*) and tools like recursive subagents as function calls (*programmatic tool /sub-agent calling*) inside a persistent REPL.
- The **[Continual Harness](https://arxiv.org/abs/2605.09998)** stores supplemental prompts, memories, skill descriptions, and reusable subagent specifications as durable state that Toloka can refine through small, evidence-backed updates, local to the session by default.

## Install

Install the latest stable version with the one-command installer:

```bash
curl -fsSL https://raw.githubusercontent.com/walltime1/prime-agent/main/install-rust.sh | sh
```

On Windows, install from PowerShell:

```powershell
irm https://raw.githubusercontent.com/walltime1/prime-agent/main/install.ps1 | iex
```

The Windows installer downloads the latest stable Windows x64 build and verifies its checksum before installation.

## Why Toloka

Toloka combines a persistent Python control environment with durable harness state, so useful working context and reusable operating patterns can outlive a single chat window.

- **Everything is programmatic:** a persistent Python REPL is the built-in model tool; file operations, shell commands, tool use, subagents, and context management happen through code.
- **Subagents are built in:** `rlm.spawn(...)` spawns real child agents for parallel or background work and returns their results programmatically.
- **The harness can improve:** `/refine` reviews the current trajectory and can apply small, evidence-backed updates to supplemental harness state. It never rewrites the immutable base system prompt, and recorded snapshots support rollback.
- **Skills can be executable:** Python skills in your user configuration are imported into the kernel; repository skills provide Markdown instructions without automatic code execution.
- **Sessions run in the background:** daemon-backed agents keep running when the terminal disconnects and can be reattached later.
- **Agents communicate directly:** running agents can exchange messages and orchestrate one another without routing everything through the user.
- **Long tasks keep moving:** automatic compaction, persistent goals, heartbeats, schedules, autonomous mode, and retained subagents preserve progress across turns and terminal sessions.

## Terminal program status (OSC 7501)

Terminals that support OSC 7501 (the Program Status Protocol, such as Rex) can show what Toloka is doing in another tab or window. Toloka asks the terminal once at startup whether it supports the protocol, and writes a report only when the terminal answers. Terminals that do not answer get nothing new.

A chat reports `working` for the whole agent run (including tool steps and a pending provider retry), `done` when the run ends normally, `error` when it fails for good, and `idle` at rest or after an interrupt. On exit Toloka sends nothing: the terminal keeps the last record, as the protocol asks.

## Getting Started

Start Toloka from the repository or directory you want it to work in:

```bash
cd /path/to/project
toloka
```

On first launch, run `/login` to choose a subscription or API-key provider. Toloka works in the current directory and can run commands and modify files there. Use a disposable clone, clean worktree, or another checkpoint you can inspect and restore.

> [!WARNING]
> Toloka executes model-generated Python and project commands with your user permissions. Its worker and kernel processes improve lifecycle isolation and recovery; they are **not** a security sandbox. Review changes and use trusted repositories, instructions, and skills only. Run untrusted code or instructions in an external sandbox or restricted environment.

Useful commands:

```bash
toloka agents                   # Browse running, idle, and saved sessions
toloka attach <agent>           # Reattach to a running session
toloka --resume [path|id]       # Browse sessions or resume one directly
toloka status                   # Inspect background service state
toloka doctor [--fix]           # Inspect or repair background services
toloka update [--force]         # Update Toloka
toloka shutdown [--force]       # Stop every agent, worker, and background service
```

Toloka can also serve the Agent2Agent (A2A) 1.0 protocol, so any A2A client can drive it:

```bash
toloka --mode a2a                                         # Serve A2A on http://127.0.0.1:7800
PRIME_AGENT_A2A_TOKEN=<secret> toloka --mode a2a --a2a-port 7800
curl http://127.0.0.1:7800/.well-known/agent-card.json    # Public agent card
```

Each A2A `contextId` gets its own Toloka session, and its tasks run one at a time. A task is one prompt turn, plus the follow-up turns of the work it started (subagents, goal and autonomous continuations); replies stream over SSE. Every route except the agent card requires `Authorization: Bearer <token>`. Without `PRIME_AGENT_A2A_TOKEN`, the mode mints a token for the run, writes it to an owner-only file in the agent dir, and prints the path. To serve several clients, pass `--a2a-clients <file>` instead: a JSON object mapping each client name to its own token, such as `{"ci": "<token>", "dashboard": "<token>"}`. Each client sees only the tasks and contexts it created; another client's task answers like an unknown one, and the same `contextId` from two clients is two conversations. A message whose `acceptedOutputModes` excludes the card's output mode (`text/markdown`) is refused. `CancelTask` stops the task's turn, its queued input, its subagents, and any goal or autonomous loop. `--a2a-max-contexts` (default 64) caps the conversations that hold a live worker; a new `contextId` beyond it is refused. Behind a TLS front, `--a2a-public-url` sets the URL the card advertises. Contexts and tasks live in the server's memory: after a restart, a reused `contextId` starts a new conversation.

## Built for Long-Running Work
Toloka is built for long-running work, especially for evaluations in research. These features are available in the TUI, and when run autonomously.

- **Continual Harness:** `/refine` can persist focused, reviewable lessons as supplemental prompts, memories, reusable skill descriptions, or subagent specifications, with recorded refinement history. It does not replace packaging and reviewing new executable skills.
- **Direct agent-to-agent communication:** running agents and retained subagents can discover one another, exchange messages, and steer active work.
- **Daemon-backed continuity:** active sessions, Python REPL state, schedules, and subagents keep running when the terminal detaches and can be reattached later.
- **Heartbeats and schedules:** `/heartbeat`, `rlm_heartbeat`, and `toloka schedule` can re-enter a session periodically or at a specific time.
- **Persistent goals:** `/goal` keeps an objective and its progress active across turns until it is completed, paused, or cleared.
- **Bounded autonomous mode:** `/autonomous` continues within configured turn, token, and time budgets and can run user-defined quality gates. A passed gate checks only what that gate verifies; reaching a limit does not imply task success.

## Contributing

Open an issue on [this repository](https://github.com/walltime1/prime-agent/issues) for bug reports and feature requests, and send pull requests there for review.

## License

Toloka is fully open source and released under the [MIT License](LICENSE).
