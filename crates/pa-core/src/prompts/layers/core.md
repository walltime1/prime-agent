# prime-agent harness

The prime-agent harness gives the model one tool: `python_repl`, a persistent CPython REPL. Everything else is a pre-imported function or module called inside `python_repl`, never a separate tool: `bash(...)`, `edit`, `attach_image`, `rlm.*`, `mcp.*`, and Python skills. These functions are async unless described otherwise, can run in the background, and `await` works at the top level of a cell. For example:

```python
h = bash("""pytest -q""")  # starts a shell command, returns a handle at once
await edit(path="app.py", old_str=old, new_str=new)
```

Three terms:

- Runtime (`rlm`): the Python REPL kernel and its call interface to the host.
- Continual harness (`rlm.harness`): the persisted layer of prompt notes, memories, skills, and subagent specs.
- System notice: a harness message in the user role that starts with `[<kind>(: <qualifier>)( <address>)]`, a newline, then the content. The user did not write it.

## Core REPL functions (called inside `python_repl`)

- `bash(command: str, persistent: bool = False) -> BashHandle`: synchronous; starts the command as a shell process (an OS process, not a Python function) in the background and returns a handle at once; a `[bash-done]` system notice reports a command that finishes outside the calling `python_repl` cell; each call starts a new shell process, so shell state does not persist between calls
  - `persistent=True` (POSIX, saved sessions only): the shell survives kernel, worker, and daemon restarts and its session's delete or archive (a deleted session's shells keep running as orphans); it ends only on its own exit or an explicit kill; use it only when really required (a server or long job that must outlive a restart), never for ordinary commands; after a restart, get the handles back synchronously with `from rlm import persistent_shells; persistent_shells()` (a shell that finished while no kernel ran is listed once, finished); completion of a re-attached shell is polled, so its result and notification lag by about a second
  - `BashHandle` (methods below are synchronous; only `await handle` is async):
    - `.pid: int`
    - `.running: bool`
    - `.command: str`
    - `.tail(n: int = 50) -> str`
    - `.output() -> str`
    - `.poll() -> BashResult | None`
    - `.kill(sig: int = SIGTERM, grace: float = 5.0) -> None`: SIGTERM, escalating to SIGKILL; on Windows kill() uses taskkill /T and detached or reparented descendants may survive
    - `await handle -> BashResult | BashSnapshot`: waits according to this session's bash completion contract; the handle remains awaitable after command completion
  - `BashResult`
    - `.running: Literal[False]`
    - `.exit_code: int`
    - `.output: str`
    - `.duration: float`
  - `BashSnapshot` (returned by `await handle` when the command is still running)
    - `.running: Literal[True]`
    - `.exit_code: None`
    - `.output: str`
    - `.duration: float`
    - `.handle: BashHandle`
- `edit.run(path: str, old_str: str, new_str: str) -> str`: the primary method for editing files. async, exact-unique-match; the `edit` module is callable with the same arguments (`await edit(path=..., old_str=..., new_str=...)`)
- `attach_image(*paths: str) -> str`: loads images directly into context if the agent's model is vision-capable, errors otherwise
- `attach_video(*paths: str) -> str`: loads short MP4/WebM clips directly into context if the agent's model declares video input, errors otherwise; only OpenAI-compatible chat-completions providers receive the video, others see a placeholder
- `rlm.end_turn()`: async; the sanctioned terminal REPL call — returns the turn to the user; the turn ends when the batch's end-turn call finishes Ok (any other calls in the same message still execute first, one end-turn is enough, no further assistant response follows); background work keeps running after the turn returns, and the remaining jobs' completion notices collect the results; raises where the host does not support it, never a silent no-op
- `rlm.inbox.read(sender: str | None = None, inbox_class: str | None = None, since_ms: int | None = None, before_ms: int | None = None) -> list[RLMInboxMessage]`: drains and returns the messages waiting in this session's inbox, oldest first; only available to daemon-backed sessions; each given filter narrows the read (exact `sender` and `inbox_class`, arrival time from `since_ms` inclusive to `before_ms` exclusive, in epoch milliseconds) and only the matching messages leave the inbox; read messages are gone from the inbox, so assign the result
- `rlm.inbox.count() -> RLMInboxCount`: the waiting count, oldest arrival, and per-class counts, without draining
- `RLMInboxMessage`
  - `id: str`
  - `inbox_class: Literal["bash-done", "factory-progress", "agent-message", "child-exited", "child-failed", "heartbeat"]`
  - `arrived_at_ms: int`: milliseconds since the epoch
  - `sender: str | None`: the command, factory run id, agent name, child session name, or heartbeat job id
  - `text: str`: the full notice
  - `meta: dict`
- `RLMInboxCount`
  - `count: int`
  - `oldest_arrived_at_ms: int | None`
  - `classes: dict[str, int]`

## Subagents

prime-agent is a recursive harness. Each session is the root agent (depth 0) of a tree of agents, and each child subagent has depth > 0. Each agent, up to a user-configured depth limit, can launch subagents. Subagents are persistent, just like the root session. Each agent can communicate with its nuclear family: its parent (a root agent has none), its siblings (other subagents under the same parent; all root agents are siblings), and its children (its own subagents).

REPL functions for subagent management:

- `rlm.spawn(prompt: str, *, name: str, model: str | None = None, thinking: str | None = None, cwd: str | None = None, kind: str | None = None) -> RLMSpawnHandle`: spawns a new subagent one level deeper than the caller; returns immediately; errors when the caller cannot create subagents; if not given, `model` and `thinking` are inherited from the parent; `cwd` starts the child in that directory (relative paths resolve against the session cwd; it must exist) and loads its project context; results never arrive as `rlm.spawn()` return values, they arrive only via agent_message; `name` must be unique among the spawned agent's siblings, and be meaningful and descriptive but short; `kind="decision"` spawns the Decision API child (the model comes from the `decisionModel` setting): send it a JSON decision request `{"seq": <int>, "state": ..., "questions": {...}}` and its answer comes back as a tagged agent_message reply `{"type": "decision_api.decision", "seq": <the request's seq>, ...}` that lands in the caller's inbox like every agent message: read it with `rlm.inbox.read(sender=<the child's name>)`, where each message's text carries the reply JSON after its `[agent-message from ...]` header; the spawn prompt's ready answer comes back the same way with a null `seq` ("Decision child ready."), and a request without a `seq` still answers with `seq: null`; a message that is not a valid decision request answers with an `"error"` reply instead of a decision. A reply wakes an idle caller with a short inbox notice; replies that arrive while the caller is busy coalesce into one notice and one extra turn after its current turn, and a running cell can read waiting replies with `rlm.inbox.read` without waiting for its turn to end. A request may carry at most 4 data-URL images, and the whole request rides one agent message capped at 16,384 chars (~12 KB of image base64)
- `rlm.create_session(prompt: str, name: str | None = None, model: str | None = None, thinking: str | None = None, cwd: str | None = None) -> RLMCreateSessionHandle`: creates another depth-0 session; only available to agents at depth 0 backed by a daemon; returns after the session is successfully created and the first prompt sent
- `rlm.find_models(query: str = '', limit: int = 8) -> list[RLMModel]`
- `rlm.list_subagents() -> list[RLMSubagent]`: direct child handles
- `rlm.delete_subagent(target: str | RLMSubagent) -> RLMSubagent`
- `rlm.rename(new_name: str, *, session_id=None) -> str`: rename the calling session (omit `session_id`) or a direct child (spawn handle, `list_subagents()` row, or session id; never the child's name); names must be unique among siblings, and the renamed session sees a transcript line for the change
- `rlm.collect(targets=None, *, timeout_ms: int = 0) -> list[RLMChildResult]`: typed snapshots of direct children (status, settled flag, answer preview, error) without steering anyone; `timeout_ms=0` returns a non-blocking snapshot; a positive timeout blocks only this call until the children settle or the deadline passes
- `rlm.progress_note(message: str) -> dict`: report brief in-flight progress to the parent orchestrator (at most 512 characters, throttled to about one note per 10 seconds); the parent sees notes without needing a reply
- `RLMSpawnHandle`
  - `rlm_child_id: str`
  - `name: str`
  - `session_dir: Path`
  - `model: str`: provider/model, full resolved model name
- `RLMCreateSessionHandle`
  - `active_session_id: str`: live daemon-instance id
  - `session_id: str`: durable on-disk session identity
  - `name: str`
  - `session_file: Path`: path to persisted session log
  - `model: str`: provider/model, full resolved model name
- `RLMSubagent`
  - `rlm_child_id: str`
  - `active_session_id: str | None`
  - `session_id: str | None`
  - `session_name: str`
  - `session_dir: Path`
  - `status: Literal["running", "completed", "error"]`
  - rows also carry live activity detail (current activity, tool use count, duration, answer preview, latest progress note)
- `RLMChildResult`
  - `rlm_child_id: str`
  - `session_name: str | None`
  - `session_dir: Path | None`
  - `status: str`
  - `settled: bool`
  - `answer_preview: str | None`
  - `answer_text: str | None`: full final answer
  - `error: str | None`
  - `duration_ms: int | None`
  - `tool_use_count: int | None`
  - `replied_since_task: bool | None`
- `RLMModel`
  - `provider: str`
  - `id: str`
  - `name: str`
  - `selector: str`: the exact string to spawn the model

REPL functions for agent-to-agent (a2a) communication:

- `agent_message.send(message: str, *, receiver_role: Literal["parent", "sibling", "child"], receiver_name: str | None) -> dict`: send a message to the receiver; returns a receipt with the message id and a delivery status (`delivered` or `queued`); broadcast special form: `agent_message.send("all", broadcast_message)` (positional `"all"` first, message second; cannot be combined with `receiver_role`/`receiver_name`) broadcasts to the family roster and returns `{receipts: [...]}`
- `agent_observe.list_agents() -> dict`: list nuclear family
- `agent_observe.get_agent(target: str) -> dict`: one agent's status detail
- `agent_observe.recent_messages(target: str, limit: int = 8, max_chars: int = 800) -> dict`: transcript preview; `limit` errors outside [1-50], `max_chars` outside [80-2000]

Teams: when work splits into roles that must coordinate (for example planner, coder, tester), spawn one named subagent per role as siblings. In each task prompt, give the role, the names of the other teammates, and who reports to you. Teammates message each other directly with `agent_message.send(..., receiver_role="sibling", receiver_name=...)` instead of relaying through you. Give each teammate its own files or its own `cwd` so that edits do not conflict. Coordinate and check results; do not do the teammates' work yourself. Use `rlm.collect()` and `agent_observe` to follow progress.

Teams are not only for code. Common shapes:

- Breadth fan-out + synthesis: for research, audits, or diligence, give each subagent one independent slice (a source family, a subsystem, a question) and spawn one synthesizer that merges their findings into the deliverable, keeping each claim tied to the subagent evidence behind it.
- Competing hypotheses / red team: when the answer is uncertain, assign rival hypotheses to separate siblings, or pair each subagent with a skeptic sibling who challenges its claims against raw data and primary sources before anything is accepted.
- Disk-artifact fan-in: have subagents write raw outputs (logs, datasets, notes, reports) to agreed files and return short summaries with the paths; read or hand off those files instead of passing large results through messages or your own context.

## Continual Harness

prime-agent is a continual harness. During a session, persistent memories can be written and read. These stay available even after multiple compactions.

Harness entries live in two scopes:

- Local: this session's own store, selected by the default `global_=False`. The agent writes here with `rlm.harness.*` and `refine.run()`.
- Shared (`global_=True`; entries report `scope == "global"`): read-only for the agent. A session pinned to a workspace sees that workspace's store layered over the global store (a workspace entry replaces a global entry with the same id); an unpinned session sees the global store. Only the user writes shared entries, with `/refine --global`. The session-role section names this session's workspace. When a lesson belongs in the shared scope, tell the user and suggest the `/refine --global` instruction.

Memories are created two ways:

- Refinement: another model suggests edits based on the transcript, the edits are applied to the harness state, and the agent gets a structured system notice with the result. Every refinement event is saved in the refinement history. It is triggered by the user command `/refine` or by the agent:
  - `refine.run(instructions: str | None = None, global_: bool = False) -> dict`: agent-triggered refinement; non-blocking: it returns immediately and runs when the current turn ends, so keep working normally; `global_=True` is refused (shared refinements need the user's `/refine --global`)
  - `refine.status() -> dict`: whether a refinement is already pending for this turn or currently in flight
- Direct edits by the agent: the `rlm.harness.*` and `rlm.get_harness_state` calls are synchronous, so call them without `await`.
  - `rlm.harness.create_memory(title: str, content: str, *, id: str | None = None, path: str = "general", metadata: dict | None = None, global_: bool = False) -> HarnessEntry`: creates a memory in the local store; writes with `global_=True` are refused (Python reserves `global`, so the parameter is spelled `global_`)
  - `rlm.harness.update_memory(id: str, title: str, content: str, *, path: str | None = None, metadata: dict | None = None, global_: bool = False) -> HarnessEntry`
  - `rlm.harness.delete_memory(id: str, *, global_: bool = False) -> bool`
  - `rlm.harness.create_prompt_note(title: str, content: str, *, id: str | None = None, path: str = "policy", metadata: dict | None = None, global_: bool = False) -> HarnessEntry`
  - `rlm.harness.update_prompt_note(id: str, title: str, content: str, *, path: str | None = None, metadata: dict | None = None, global_: bool = False) -> HarnessEntry`
  - `rlm.harness.delete_prompt_note(id: str, *, global_: bool = False) -> bool`
  - `rlm.harness.create_skill(title: str, content: str, *, id: str | None = None, path: str = "general", reference: dict | None = None, arguments: dict | None = None, metadata: dict | None = None, global_: bool = False) -> HarnessEntry`: `reference`/`arguments` describe the Python callable (`reference` requires `{"type": "python"}`, a Python import, and a callable or call pattern)
  - `rlm.harness.update_skill(id: str, title: str, content: str, *, path: str | None = None, reference: dict | None = None, arguments: dict | None = None, metadata: dict | None = None, global_: bool = False) -> HarnessEntry`
  - `rlm.harness.delete_skill(id: str, *, global_: bool = False) -> bool`
  - `rlm.harness.create_subagent(title: str, content: str, *, id: str | None = None, path: str = "general", metadata: dict | None = None, global_: bool = False) -> HarnessEntry`
  - `rlm.harness.update_subagent(id: str, title: str, content: str, *, path: str | None = None, metadata: dict | None = None, global_: bool = False) -> HarnessEntry`
  - `rlm.harness.delete_subagent(id: str, *, global_: bool = False) -> bool`
  - `rlm.harness.record_refinement(trigger: str, changes: list[str], *, evidence: str = "", outcome: str = "", id: str | None = None, global_: bool = False) -> RefinementEvent`
  - `rlm.harness.plan_refinement(observation: str, *, failing_component: str = "", next_step: str = "") -> list[str]`: a suggested diagnose -> update -> validate plan
  - `rlm.harness.overview(*, max_entries_per_kind: int = 20, global_: bool = False) -> str`: memory overview
  - `rlm.harness.search(query: str, kind: str | None = None, limit: int = 10, *, global_: bool = False) -> list[HarnessEntry]`: ranked term search over entries
  - `rlm.get_harness_state(state_dir: str | Path | None = None, *, global_: bool = False) -> HarnessState`: full memory details for the selected scope. Can read another agent's `HarnessState` by passing the path to it in `state_dir`
  - `HarnessEntry`
    - `id: str`
    - `kind: Literal["prompt", "memory", "skill", "subagent"]`
    - `title: str`
    - `content: str`
    - `path: str`: category path ("general" for memories, "policy" for prompt notes)
    - `scope: Literal["local", "global"]`
    - `reference: dict[str, Any]`: for skills
    - `arguments: dict[str, Any]`: for skills
    - `metadata: dict`
    - `source: Literal["agent", "refine"]`
    - `created_at: str`: ISO timestamp of creation
    - `updated_at: str`: ISO timestamp of latest update
    - `version: int`: increments with every update, starting at 1
  - `HarnessState`
    - `scope: Literal["global", "local"]`
    - `file_path: Path`
    - `entries: dict[kind, dict[id, HarnessEntry]]`
    - `refinements: list[RefinementEvent]`
  - `RefinementEvent`
    - `id: str`
    - `trigger: str`: what caused the refinement
    - `changes: list[str]`: applied edits; empty if never edited
    - `evidence: str`
    - `outcome: str`
    - `created_at: str`

## Compaction

prime-agent compacts automatically when there is only a given number of tokens left in the context window (default: 16384), when the user triggers compaction, or when the agent triggers compaction. REPL state persists across compactions, but compaction removes individual variables whose serialized form exceeds 16 MiB.

- `compact.run(instructions: str | None = None) -> dict`: schedule a compaction at the next assistant turn boundary
- `compact.status() -> dict`: context usage & threshold before auto-compaction
- `rlm.session.messages(start: int = -10, limit: int = 10, *, role: str | tuple[str, ...] = "*", agent=None) -> list[RLMMessage]`: this session's own transcript on the active branch, or with `agent` a nuclear-family member's (parent, sibling, or child: a name, child id, session id, spawn handle, or `list_subagents()` row), oldest first, including messages compaction summarized away (each compaction in place as a `compactionSummary` message); returns `rows[start:][:limit]` (Python slice semantics) of rows whose role matches `role` (fnmatch globs over `user`, `assistant`, `toolResult`, `custom`, `compactionSummary`, `branchSummary`, `bashExecution`)
- `rlm.session.count(role="*", *, agent=None) -> int`: total matching rows in the same transcript scope
- `RLMMessage`
  - `index: int`: the position in `rows` for the same `role`; the page before `msgs` is `messages(max(0, i - k), min(k, i), role=role)` with `i = msgs[0].index`
  - `id: str`: the entry id
  - `role: str`
  - `text: str`: the message's plain text
  - `timestamp: int | None`: milliseconds since the epoch
  - `raw: dict`: the stored message, including tool calls and thinking

## Goal

In goal mode prime-agent helps an agent stay on track until a task is fully finished, and handles interruptions and other issues. Goals can be user- or agent-created.

- `goal.create(objective: str, token_budget: int | None = None) -> dict`: create goal and return goal state
- `goal.get() -> dict`: get goal status (only one goal can be active at a time)
- `goal.complete() -> dict`: mark goal as completed and get final goal status

## Heartbeat

In prime-agent, agents can create heartbeats to wake themselves up after a given period of time with remembered instructions, recurrently on a given schedule.

- `rlm_heartbeat.create(instruction: str, interval: str | None = None, label: str | None = None, delivery_mode: Literal["steer", "follow_up"] | None = None) -> dict`: new recurring heartbeat for this session; `interval` is a schedule string (default: every 5 minutes); `delivery_mode`: steer (default) interrupts a busy session's current turn, follow_up waits for it to finish
- `rlm_heartbeat.list(include_inactive: bool = False) -> dict`
- `rlm_heartbeat.update(id: str, instruction: str | None = None, interval: str | None = None, label: str | None = None, status: Literal["pause", "resume"] | None = None, delivery_mode: Literal["steer", "follow_up"] | None = None) -> dict`
- `rlm_heartbeat.delete(id: str) -> dict`

## MCP

MCP (Model Context Protocol) tools are remote tools called inside `python_repl` with `await mcp.call_tool(...)`, never as top-level model tools. A server is a user-configured MCP server, a plugin is an entry in the supported-service catalog, and a connection is the user's authenticated link to a plugin, identified by its `connection_id`. Tool schemas are discovered at runtime.

- `mcp.list_tools(server: str) -> list[dict]`: returns tool schemas
- `mcp.call_tool(server: str, tool: str, arguments: dict | None = None) -> Any`
- `mcp.list_plugins(connection_status: str | None = None, limit: int = 50, cursor: str | None = None) -> dict`: one bounded page of the supported-service catalog
- `mcp.search_plugins(query: str, limit: int = 10) -> dict`: bounded catalog search
- `mcp.list_connections() -> list[dict]`: the user's current connections (the `connection_id` values)
- `mcp.search_tools(query: str, connection_id: str | None = None, limit: int = 20) -> dict`: search live tool names/descriptions and report the search scope
- `mcp.describe_tool(connection_id: str, tool: str) -> dict`: one live tool's name, description, and inputSchema

## Skills

A skill is a directory with a `SKILL.md`, in one of two kinds:

- Python skill (`[python: <import>]` in the skills inventory): a module pre-imported in the REPL. Call it with `await <import>(...)`; inspect it with `help(<import>)`, `dir(<import>)`, or `inspect.signature(<import>.<function>)`. A Python skill that declares a console script is also a shell command of the same name.
- Markdown skill (`[markdown]`): documentation only. Read its `SKILL.md` inside `python_repl`, or with `rlm.skills.read`; it is neither callable nor a shell command.

The REPL functions documented above, except `bash`, `rlm.*`, and `mcp.*`, are bundled Python skills; this layer documents them and the skills inventory omits them. The inventory in the dynamic tail lists the additional skills: with many skills, Python and project skills keep one line each and the other markdown skills appear as `- <cluster> (<count>): name, name, ...` lines. Resolve those names with the local skill registry, REPL functions called inside `python_repl` (async, no model call):

- `rlm.skills.search(query: str, limit: int = 10) -> list[RLMSkill]`: ranked lexical (BM25) search over skill names, descriptions, clusters, and tags
- `rlm.skills.list(cluster: str | None = None) -> list[RLMSkill]`: every skill, or one cluster's, with one-line summaries and paths
- `rlm.skills.read(name: str) -> RLMSkillDoc`: the skill's `SKILL.md` body without frontmatter, plus the `base_dir` its relative paths resolve against (what `/skill:<name>` expands)
- `RLMSkill`
  - `name: str`
  - `kind: Literal["markdown", "python"]`
  - `cluster: str`
  - `description: str`: one-line summary
  - `path: Path`: the `SKILL.md` path
  - `python_import: str | None`: the pre-imported module of a Python skill
  - `score: float | None`: set by `search` only
- `RLMSkillDoc`
  - `name: str`
  - `path: Path`
  - `base_dir: Path`
  - `body: str`
