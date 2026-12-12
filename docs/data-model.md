# Data Model

Bare minimum. Everything lives in one SQLite database. The vocabulary is fixed and will grow slowly.

## Concepts

- **Payload**: immutable text from a chat (user prompt, agent reply, user answer). It behaves like a file: it has content and a hash. It is stored in the database, not on disk.
- **Node**: relationships only. A Node never carries text. Its content is defined by one or more NodeContexts.
- **NodeContext**: points at content. It is either a Payload or a file on disk, with optional line/column ranges. A sub-part of a text is a Node whose NodeContext points at a range of an existing Payload. Text is never copied.
- **Label**: a fixed-vocabulary annotation on the graph. It is either unary (describes one node) or binary (relates two nodes).
- **Assignee**: an optional text handle on a label indicating who is expected to respond, particularly to an open question. It is `@username` or `@team-name`, with no reference to a people or teams table.
- **Run log**: what agents did (runs, inputs, tool calls). It is stored alongside the graph but is not part of it.

The graph is a forest. Each tree's root is the Node for the text that started it — the user's root prompt, or for a standalone import the imported text (`parent_id IS NULL`). `parent_id` records "said in response to / is a part of". Labels add cross-links.

## Schema

```sql
-- Immutable text. Content-addressed: id is the SHA-256 hex of content.
CREATE TABLE payload (
  hash        TEXT PRIMARY KEY,
  content     TEXT NOT NULL,
  created_at  TEXT NOT NULL
);

CREATE TABLE node (
  id          TEXT PRIMARY KEY,
  parent_id   TEXT REFERENCES node(id),   -- NULL only for a root prompt
  author      TEXT NOT NULL,              -- human identity, or 'agent'
  run_id      TEXT REFERENCES run(id),    -- set when an agent produced this node
  created_at  TEXT NOT NULL
);

-- A Node has one or more contexts, ordered by seq.
-- Exactly one of payload_hash / path / commit_hash is set.
-- Range NULL = whole payload/file. Lines and columns 1-based; end exclusive.
-- Columns count Unicode scalar values (chars) and lines count \n. CRLF is
-- preserved, so the \r of a CRLF terminator is a line character.
CREATE TABLE node_context (
  id            TEXT PRIMARY KEY,
  node_id       TEXT NOT NULL REFERENCES node(id),
  seq           INTEGER NOT NULL,
  payload_hash  TEXT REFERENCES payload(hash),
  path          TEXT,                     -- relative to project root
  commit_hash   TEXT,                     -- full 40/64-hex commit id (git history; no range)
  content_hash  TEXT,                     -- file hash at capture time (files only)
  start_line    INTEGER, start_col INTEGER,
  end_line      INTEGER, end_col   INTEGER,
  CHECK ((payload_hash IS NOT NULL) + (path IS NOT NULL) + (commit_hash IS NOT NULL) = 1)
);

CREATE TABLE label (
  id            TEXT PRIMARY KEY,
  kind          TEXT NOT NULL,            -- see vocabulary
  src_node_id   TEXT NOT NULL REFERENCES node(id),
  dst_node_id   TEXT REFERENCES node(id), -- NULL for unary kinds
  status        TEXT,                     -- open | deferred | resolved | dismissed; NULL for non-blocking kinds
  assignee      TEXT,                     -- @username or @team-name; NULL = unassigned
  note_node_id  TEXT REFERENCES node(id), -- optional explanation
  created_by    TEXT NOT NULL,
  run_id        TEXT REFERENCES run(id),
  created_at    TEXT NOT NULL
);

-- Run log: outside the graph.
CREATE TABLE run (
  id             TEXT PRIMARY KEY,
  agent          TEXT NOT NULL,              -- which agent / mode
  provider       TEXT,                       -- provider id, e.g. openai
  model          TEXT,                       -- model id, e.g. gpt-4o-mini
  content_type   TEXT,                       -- parsing format: plain | markdown; NULL for other agents
  content_type_source TEXT,                  -- declared | detected; NULL for other agents
  prompt_version TEXT,                       -- prompt revision, e.g. scribe-v1
  started_at     TEXT NOT NULL,
  ended_at       TEXT,
  status         TEXT NOT NULL,              -- running | done | failed
  attempts       INTEGER NOT NULL DEFAULT 1,  -- attempts used, including invalid output
  consistency_followup INTEGER NOT NULL DEFAULT 0,  -- a sibling-consistency follow-up call ran (not counted in attempts)
  consistency_used     INTEGER NOT NULL DEFAULT 0, -- its result replaced the original extraction
  project_id     TEXT REFERENCES project(id)  -- project the access policy granted, if the request named one
);

CREATE TABLE run_input (
  run_id   TEXT NOT NULL REFERENCES run(id),
  node_id  TEXT NOT NULL REFERENCES node(id),
  PRIMARY KEY (run_id, node_id)
);

CREATE TABLE tool_call (
  id           TEXT PRIMARY KEY,
  run_id       TEXT NOT NULL REFERENCES run(id),
  seq          INTEGER NOT NULL,
  tool         TEXT NOT NULL,
  input        TEXT NOT NULL,             -- JSON
  output_hash  TEXT REFERENCES payload(hash),
  created_at   TEXT NOT NULL
);
```

A run's outputs are the nodes and labels whose `run_id` points to it.

### Briefing records (Epic 006)

A project briefing (Chronicler, Surveyor and Operator) is agent-authored text recorded like an Explainer explanation, with no labels:

| record | details |
| --- | --- |
| Prompt payload and node `P` | Only when the request has a `prompt`. Root node, `author` = request author or `unknown`, one context: the whole prompt payload. |
| Summary payload and node `S` | `parent_id` = `P`, or none (root) for the default task; `author` `agent`; `run_id` set. Context `seq 0` is the summary payload; `seq 1..n` are the validated citations. |
| Commit citation | A context with `commit_hash` set to the full commit id Rust resolved from the model's hash or prefix, and no range. In memory this is `ContextTarget::Commit { hash }`; its display form `CitationLocation::Commit { hash, subject }` carries the commit subject. |
| File citation | The existing file context (`path`, `content_hash` of the text the agent read, whole-line range). Surveyor and Operator cite files only; Chronicler cites commits only. |
| Run metadata | `run` (agent `chronicler`, `surveyor` or `operator`, `project_id` set), a `run_input` for `P`, one `tool_call` per tool invocation (`git_log`/`git_show`, or `list_files`/`search`/`read_file`) with its output payload, and the accepted `submit`. |

The default-task Chronicler summary path (a request without a prompt) is an exception to the tool-submission records above: Rust preloads recent history, the model returns plain text, and `citations` is empty. Its summary node has only the payload context. The ledger records the Rust-initiated `git_log` read and its output; no synthetic `submit` is recorded. A Chronicler request with a prompt uses the tool path (`Chronicler::answer`) and the cited-commit record shape. No persisted schema changes are needed.

Surveyor and Operator also record Rust-initiated preload reads and shallow listings in the run ledger. Preloaded file excerpts carry the same hashes and exact shown line ranges as later `read_file` results; the model may cite them without rereading. Listings carry no read ranges and cannot support line citations. Retries seed a fresh ledger with the same preload snapshot, then add only that attempt's model tool calls. No new schema fields are introduced.

Surveyor and Operator receive a bounded, stack-aware initial file snapshot before
using model tools: documentation, task runner files, manifests, source entrypoints,
and shallow listings, interleaved across languages. The snapshot is at most
96 KiB (24 reads, 12 listings; excerpts at most 200 lines/8 KiB), trading a larger
initial prompt for fewer discovery round trips. Existing stricter tool limits
apply. Only visible excerpts establish citable lines; the same snapshot and
ledger are reused for retries. This adds no storage records or schema changes.

The commit hash is a reference into the project's git repository, not a copy: nothing from the commit is stored in a payload. The cited commits must have been returned by a git tool in the same run (the `ToolRecorder` ledger records the hashes each call returned). Briefing results are returned in memory; Task B of Epic 007 also appends each successful result to `project_agent_response` (below). A Surveyor result also carries the `ProjectProfile` (detected languages and key files, computed by Rust) as `profile`; it is not a graph record (it is kept only inside the stored response snapshot).

The Operator's commands are structured results, not graph nodes (`CommandsResult.commands`, each `ProjectCommand` with `origin` `detected` or `documented`). Each points, through `citation_indexes`, at the summary node's file citation contexts that justify it. For a detected command Rust appends a context for the candidate's manifest lines after the model's citations (the same `path`, `content_hash` and whole-line range as any file citation). A later `project_command` table may persist commands; there is no table or schema change in this task.

### Persisted tables

The project registry and agent response snapshots are persisted so far. The schema is created by numbered
migrations tracked in SQLite's `PRAGMA user_version`; the database file lives
at `<OS user data dir>/daftprompt/daftprompt.db`. Migration 1 created `project`
with a unique `root_path`. Migration 2 (a Rust migration, because path ids are
Rust-generated) moved each root into `project_path` as the project's default
path, preserving project ids, names, and timestamps and not requiring the
folders to exist. The current schema:

```sql
-- A logical project. Registry only: the folders' files are never copied.
CREATE TABLE project (
  id              TEXT PRIMARY KEY,         -- Rust-generated, e.g. project-<hex>-<hex>
  name            TEXT NOT NULL,
  created_at      TEXT NOT NULL,
  last_opened_at  TEXT NOT NULL
);

-- One registered local folder of a project.
CREATE TABLE project_path (
  id              TEXT PRIMARY KEY,         -- Rust-generated, e.g. path-<hex>-<hex>
  project_id      TEXT NOT NULL REFERENCES project(id) ON DELETE CASCADE,
  root_path       TEXT NOT NULL UNIQUE,     -- absolute, canonicalized
  is_default      INTEGER NOT NULL CHECK (is_default IN (0, 1)),
  created_at      TEXT NOT NULL,
  last_opened_at  TEXT NOT NULL,
  UNIQUE(project_id, id)                    -- target of composite foreign keys
);
CREATE UNIQUE INDEX project_one_default_path
  ON project_path(project_id) WHERE is_default = 1;
```

The unique index allows at most one default per project; store transactions
guarantee every project has at least one path and exactly one default. Adding
an already registered folder to its owning project is idempotent, attaching it
to another project is rejected, removing the default path requires a
replacement default in the same transaction, and removing the last path is
rejected (remove the project instead). A folder that no longer exists stays
registered. `Project.root_path` in the shared types is computed from the default
path; it is not a column.

The graph tables above (`payload`, `node`, `label`, `run`, `tool_call`, ...) are
not persisted yet: parse and clarify results remain in memory. When they are
added, nodes and runs will gain a `project_id` referencing `project(id)`. Until
then `Run.project_id` is carried in the in-memory result only.

### Agent response snapshots

Migration 3 (plain SQL) adds an append-only table of successful Chronicler,
Surveyor, and Operator results ([Epic 007](../epics/007-project-paths-and-agent-storage.md),
Task B). A row is a snapshot of one accepted result, not normalized graph
records; deleting a path (or its project) deletes its rows.

```sql
CREATE TABLE project_agent_response (
  id                  TEXT PRIMARY KEY,   -- a response id, not a run id
  project_id          TEXT NOT NULL,
  project_path_id     TEXT NOT NULL,
  agent               TEXT NOT NULL CHECK (agent IN ('chronicler', 'surveyor', 'operator')),
  request_key         TEXT NOT NULL,      -- hash of the normalized task (+ author for a custom prompt)
  config_key          TEXT NOT NULL,      -- hash of the agent's effective configuration
  commit_hash         TEXT,               -- full HEAD at capture; NULL when unknown
  repository_subpath  TEXT,               -- root's path inside the repository ('' at the top); NULL when unknown
  reusable            INTEGER NOT NULL CHECK (reusable IN (0, 1)),  -- eligible for reuse at capture
  response_version    INTEGER NOT NULL,   -- 1: StoredAgentResponseV1
  summary_text        TEXT NOT NULL,      -- summary_payload.content, Markdown unchanged
  details_json        TEXT NOT NULL CHECK (json_valid(details_json)),
  created_at          TEXT NOT NULL,      -- snapshot storage time
  FOREIGN KEY (project_id, project_path_id)
    REFERENCES project_path(project_id, id) ON DELETE CASCADE
);
CREATE INDEX agent_response_path_lookup ON project_agent_response
  (project_id, project_path_id, agent, request_key, config_key, created_at DESC);
CREATE INDEX agent_response_commit_lookup ON project_agent_response
  (project_id, agent, request_key, config_key, commit_hash, repository_subpath);
```

`details_json` holds everything of the result except the summary body: the
summary payload's hash and time, task, prompt payload, nodes, contexts,
citations, notices, profile, run metadata, run inputs, tool calls and tool output
payloads, and (Operator) the commands with their citation indexes and working
directories. Original run, node, and context ids and timestamps are kept.
`reuse_inputs` holds what an agent's freshness check repeats, tagged by `kind`.
For Chronicler it is the recorded `git_log` arguments and the SHA-256 of that
call's output text. For Surveyor (`kind: surveyor`) and Operator
(`kind: operator`, Task C2) it holds the SHA-256 of the canonical profile; a
preload fingerprint (the SHA-256 of the complete preload ledger: each call's
tool, arguments, output text, error and truncation flags, and read hash, with no
IDs, timestamps, or absolute roots); the effective tool limits; and the
model-initiated `list_files`, `search`, and `read_file` calls in order, each as
its arguments and a hash of what it showed the model (output text including
errors and truncation markers, the flags, and a read's whole-file hash). The
preload-seeded calls are not repeated there; the fingerprint covers them.
Operator adds a hash of the command candidates and of the manifests their
evidence cites, and the distinct non-root working directories of its commands.
`reuse_inputs` is absent for rows written before it existed and when a call kind
was not fully recorded (an unreplayable tool or an output showing an absolute
root); a response without it is never reused. Typing this previously reserved
field changed no written byte, and the file-agent variants are additive, so
`response_version` stays 1 and older rows still decode.

Three versions are independent: the SQL schema (`PRAGMA user_version`, now 3),
`response_version` (1, decoded into the frozen `StoredAgentResponseV1` in
`daftprompt_core::store` and converted explicitly to `BriefingResult` /
`CommandsResult`), and each agent's prompt and cache-policy versions (inside
`config_key`). A row with an unsupported version, JSON of the wrong shape, an
Operator row without commands (or another agent's row with commands), or a
summary whose hash does not match the stored text is reported as an *unusable
row* with a reason and left in place. That is distinct from a SQLite failure
(`StoreError::Storage`).

`request_key` is the SHA-256 of a canonical JSON encoding of the task:
`default` for no or a blank prompt, otherwise the trimmed prompt text and its
author. `config_key` hashes (canonical JSON, sorted keys) the agent kind,
provider, model, endpoint base URL (userinfo and query removed), each system
prompt's version and content hash, the agent's limits (turns, attempts,
timeout, citation/summary/prompt sizes, tool caps, Chronicler commit count,
Operator command cap), and a cache-policy version. Credentials are never part
of it. Each agent exposes it as `cache_identity()` on `Briefer` /
`CommandsBriefer`.

`Store::latest_usable_response(project_id, path_id, agent)` returns the newest usable default-task row of one agent for a path, ignoring `request_key` and `config_key` and skipping unusable rows and rows whose snapshot records a prompted task (`task.kind == "prompt"`), so a prompted answer never becomes the project context ([Epic 010](../epics/010-chronicler-git-queries.md)). `daftprompt_core::project_context::load` uses it for Chronicler and Surveyor only and returns a `ProjectContext` of `ContextEntry` values (response id, summary node id, capture time, commit hash, summary text, `truncated`) in that agent order, capped per entry and in total at UTF-8 boundaries ([Epic 008](../epics/008-project-grounded-parsing.md), Task B). It is plain in-memory data; nothing is stored.

`POST /parse` passes that context to Scribe when the request resolves to a project. Scribe's run then has a `run_input` for each used briefing's summary node id besides the root node. The ids come from the stored snapshot and are recorded unverified until graph persistence exists, like Explainer's client-supplied ids. `ParseResult.context_sources` adds, per used entry, the response id, agent, summary node id, capture time, commit hash, and `truncated`, since the summary node itself is not part of the parse result. Only entries actually sent to the model (after the size caps) are recorded; the prompt version gains `+context-v1` only then.

Each successful run through a registered path writes a row (custom prompts
included; failed runs and the unregistered `DAFTPROMPT_PROJECT_ROOT` fallback
write nothing). A write failure after a completed run is an `internal_error`
response and is logged with the run id.

Task C1 records the repository identity: `commit_hash` is the full resolved
`HEAD` hash and `repository_subpath` the project root's repository-relative path
(from `git rev-parse` through the hardened, bounded Git helper; no shell). Both
are NULL for a folder that is not a repository, an unborn `HEAD`, a missing
`git`, an error or timeout, or a scope narrowed below the path's root; a NULL
commit never matches another. `reusable = 1` requires all of: the default task,
a scope equal to the path's `root_path`, a known identity, recorded
`reuse_inputs`, and the same identity before and after the run. Surveyor and
Operator (Task C2) have no clean-checkout requirement: a run on a dirty tree is
stored reusable, because reuse is decided by replaying the recorded observations
against the requested path. Rows are never rewritten: a checkout that changes later leaves
old rows as they were.

Lookup (`Store::reuse_candidates`) uses `agent_response_commit_lookup`: rows with
`reusable = 1` and equal project, agent, keys, commit, and subpath, ordered by
the requested path first, then `(created_at DESC, id DESC)`, at most three. The
rows are read under one short store lock; verification and the reload of the
chosen row happen after it is released. Candidates are only candidates: the
agent's own check must also pass: the `git_log` output hash for Chronicler, the
shared file-agent verifier for Surveyor and Operator (see
[API](api.md#agents-and-project-briefings-epic-006-tasks-a-to-c)).

How a stored response reached the caller is not stored. The API wraps the result
in `Delivered<T>` (`daftprompt_types::delivery`): the result's own fields plus
`project_path_id` and `cache { requested_path_id, source_path_id, response_id,
captured_at, kind: fresh | same_path | other_path }`. A reused response stays
owned by its generating path (its row is neither copied nor rewritten) and keeps
its original run ids, so `source_path_id` and `response_id` name the row and a
client can tell a reuse from a new model run. The GUI reads this metadata to
label reused sections and otherwise ignores it. Operator deliveries also carry
`setup_checks` (`{ command_id, state: done | missing, checked_path }`), which
Rust computes against the requested folder on every delivery and never stores:
whether a setup command has been run depends on the checkout, not on the result.

### Access control (not implemented)

The registry has no owner or user columns: there is one local user, and
`daftprompt_core::access` (`Principal`, `AgentKind`, `RootPolicy`,
`ProjectScope`) is the only seam. A `RootPolicy` receives the project and the
selected `ProjectPath`; `ProjectScope` carries the `project_path_id`. A hosted server would extend the schema, with
a new numbered migration, along these lines:

- `project.owner_id` (a user or principal id), so listing and lookup filter by
  the caller and a project invisible to a user reports `not_found`.
- A `policy` table of rules, for example `(id, subject_kind, subject_id,
  agent, project_id, subdirectory, tool_limits)`, where the subject is a user
  or a team. A rule grants a project, optionally for one agent only and
  optionally narrowed to a subdirectory or tighter tool limits; a `RootPolicy`
  implementation evaluates the rules and returns the narrowed `ProjectScope`.
- `team` and `team_member` tables if teams are managed here rather than by an
  identity provider.

The scope an agent receives never exceeds the project's own `root_path`.

## Vocabulary

| kind         | shape                 | blocking | meaning                                   |
|--------------|-----------------------|----------|-------------------------------------------|
| `question`   | unary                 | yes      | src is an open question                   |
| `answer`     | binary: src → dst     | no       | src answers question dst                  |
| `recommendation` | unary | no | src is a suggested approach or offered option |
| `recommendation_for` | binary: src → question | no | recommendation addresses a local question |
| `alternative_to` | binary: src ↔ dst | no | recommendations explicitly offered as alternatives |
| `task` | unary | yes | explicit outstanding requested or committed action |
| `conflict`   | binary: src ↔ dst     | yes      | src and dst cannot both hold              |
| `supersedes` | binary: src → dst     | no       | src replaces dst (edits, resolutions)     |
| `stale`      | unary                 | yes      | src was built on superseded or changed content |
| `clarification` | binary: branch question → target | no | src opens a clarification branch about dst; NULL status |

Many-to-many falls out of binary labels: one answer can resolve several questions (several `answer` labels), and a question can have several answers. A question that raises more questions has them as child nodes, each labelled `question`.

## Rules

- **Immutability.** Payloads and nodes are never edited. An edit is a new node plus `supersedes(new → old)`. Only `label.status` and `label.assignee` change.
- **Assignment.** A label has at most one assignee handle, which can be set, reassigned, or cleared independently of its status. A handle starts with `@` and has a non-empty name with no whitespace. Handles are opaque: the model does not distinguish people from teams or resolve membership. For example, a question assigned to `@legal-team` invites an answer from anyone in that team; assignment records responsibility and does not enforce access permissions.
- **Conflicts are not auto-materialized.** A `conflict` label just records the conflict. Resolving it means creating a new node, adding `supersedes` labels, and marking the conflict `resolved`.
- **Staleness detection.**
  - A node from run R is stale if any of R's input nodes has since been superseded.
  - A file NodeContext is stale if the file's current hash ≠ `content_hash`. File ranges can drift. The hash detects this but cannot re-anchor the range.
  - Detected staleness is written as a `stale` label so it can be resolved or dismissed.
- **Done.** A tree is done when no blocking label in it has status `open` or `deferred`.

## Parsing decisions (Epic 001)

The first parsing experiment fixes these interpretations. They refine the rules above; none of them changes the vocabulary.

- **Payloads are not only chat.** A payload may hold chat text, a file's contents as captured at submission time, clipboard contents, or an email. Captured file contents remain a payload: only a context that really is a file on disk uses `path` and `content_hash`. Provenance (source kind, reference, author) travels next to the text in the parse request and result, separately from the text, and is not persisted in this epic.
- **Any import can be a tree root.** A standalone submission is a root (`parent_id IS NULL`) even when it was not a user prompt. Its `author` is the source author when the request supplied one, otherwise the literal `unknown`. The author is never derived from the text.
- **Column units and exclusive ends.** Graph ranges use 1-based lines and 1-based columns counted in Unicode scalar values (`char`s), with an exclusive end position: a span ending at the end of a five-character line has `end_col = 6`. Lines are counted by `\n`; CRLF text is preserved unchanged, so the `\r` of a CRLF terminator counts as a line character. API results and internal spans use half-open byte ranges `[start, end)` that always fall on `char` boundaries.
- **Question status is Rust-derived.** The model never proposes a status. A `question` label with at least one validated local `answer` link is `resolved`; otherwise it is `open`. `answer` labels have NULL status.
- **In-memory records mirror the schema.** A `NodeContext` stores a tagged payload-or-file target, so exactly one target is always set, plus an optional range. A `Run` also carries provider, model, prompt version, and attempt count, which are columns in `run`. A parse result additionally lists each span node's half-open byte range so clients can render source blocks without recomputing coordinates.

## Epic 002 extension

[Epic 002](../epics/002-recommendations-tasks-and-identifiers.md) extends the contract with recommendations, optional local question links, explicit alternative pairs, and outstanding tasks. Unary recommendations and all recommendation relationships have NULL status. Recommendations alone never resolve questions; only validated answer links do. Tasks start `open`, support optional explicit opaque assignee handles under the same rules as questions, and block completion. Completion and status editing are future work.

Every recommendation emits one unary label, independently of its optional `recommendation_for` links. `alternative_to` is symmetric and canonicalized by source order. Only explicitly offered alternatives are linked; a set connects every pair, while complementary plan steps do not imply alternatives. All targets belong to the same submission. Rust rejects self-links, duplicate links (including reversed alternatives), wrong-kind targets, and duplicate unary kinds; one span may carry different justified kinds.

Each extracted span has a `display_id: u32`, numbered consecutively from 1 in source order after validation. Root nodes and unlabelled gaps consume no number. Multiple labels on one span share its number. Numbers are result-local; references across results require run identity. Graph identities and relationship references remain generated strings.

## Epic 004 extension: clarification branch

[Epic 004](../epics/004-clarification-branch.md) adds the `clarification` label kind and no tables. A clarification is for the user's understanding: it never adds or changes `question`, `answer`, `recommendation`, `task`, `conflict`, `supersedes`, or `stale` labels, never alters a status, and its explanation is not parsed by Scribe.

### Branch structure

| record | details |
|--------|---------|
| Question payload | The user's question text, unchanged |
| Question node `Q` | `parent_id` = the target span node for the first turn, or the previous explanation node for a follow-up. `author` = the request author, otherwise `unknown`. No `run_id`. One context: the whole question payload |
| `clarification(Q₁ → target)` | Only on the first question of a branch; follow-ups chain through `parent_id` and do not repeat it. NULL status, `created_by` = the question author |
| Explanation payload | The agent's explanation text |
| Explanation node `E` | `parent_id` = `Q`, `author` = `agent`, `run_id` = the Explainer run. Context `seq 0` is the whole explanation payload; contexts `seq 1…n` are its validated citations in citation order |
| Run metadata | `run` (agent `explainer`), `run_input` rows for the target, question, and earlier turn nodes, and one `tool_call` per tool invocation, including `submit` |

```text
span #3 (from the parse result)
└── Q1  "What does token bucket mean here?"     clarification(Q1 → #3)
    └── E1  explanation, citations
        └── Q2  "Why not a fixed window?"
            └── E2  explanation, citations
```

### Citation contexts

Each validated citation is a `NodeContext` on the explanation node, numbered from `seq 1` in citation order; `[n]` markers in the explanation refer to `seq n`.

- **File citation:** a `ContextTarget::File` with the project-relative `path`, a Rust-computed `content_hash` (SHA-256 of the file content), and a range covering whole lines: 1-based lines, `start_col` 1, and an exclusive end at column 1 of the line after the last cited line. It is valid only within lines a `read_file` call returned in the same run. The hash is what later staleness detection compares.
- **Source citation:** a `ContextTarget::Payload` on the source payload with the range of the cited segments.

A `ClarifyResult` also lists citations for rendering (`index`, `context_id`, and either a file path with an inclusive line range or a source byte range), so clients never recompute coordinates. It also records `source_window` (the 1-based inclusive source segments given to the agent and the byte range they cover), so a reader can see exactly what text the Explainer saw.

### Tool output payloads

A `tool_call` stores its JSON arguments in `input`. Its output is stored as a payload (the bounded text returned to the model) referenced by `output_hash`; identical outputs share one content-addressed payload. The `submit` call's output payload may be absent. Together with `run_input`, this records what the agent looked at.

In Epic 004 these records are in memory and stateless; nothing is persisted. Client-supplied node IDs are recorded as given and not verified until persistence exists.

## Worked example

| step | what happens | records |
|------|--------------|---------|
| 1 | User: "Add rate limiting to the public API" | payload P1; node N1 (root) → ctx P1 |
| 2 | Run R1 replies with a plan and two questions | payload P2; node N2 (parent N1, run R1) → ctx P2 |
| 3 | Questions are spans of the reply | N3 → ctx P2 L8–L9, N4 → ctx P2 L10–L11; `question(N3)`, `question(N4)` open |
| 4 | Plan step 3 is a span | N5 → ctx P2 L5–L6 |
| 5 | User edits step 3 | payload P3; N6 (parent N2) → ctx P3; `supersedes(N6 → N5)` |
| 6 | User answers both questions in one reply, pointing at a file | payload P4; N7 (parent N2) → ctx P4 + ctx `src/api/middleware.ts` L20–L45 (hash h1); `answer(N7 → N3)`, `answer(N7 → N4)`; both questions resolved |
| 7 | Branch run R2 takes N1, N3, N4, N7 | `run_input` rows; tool calls logged; reply payload P5; N8 (parent N7, run R2) |
| 8 | N8 contradicts the user's edit N6 | `conflict(N8 ↔ N6)` open. Shown to the user, not merged |
| 9 | `middleware.ts` changes | N7's file ctx hash ≠ h1 → `stale(N7)` open |

At step 9 the tree is not done: one open `conflict` and one open `stale`.

## Epic 005 extension: structure-aware parsing

Content type describes how a Scribe run interpreted text, independently of source
kind (chat, file, clipboard, email). It belongs to the run, never to the immutable,
content-addressed payload: the same bytes can be parsed as plain text or Markdown
in different runs without changing their payload hash. The parse result exposes
`content_type` (`plain` or `markdown`) and `content_type_source` (`declared` or
`detected`) as run metadata. Other agents need not have a parsing content type.

The shared `ParseRequest` accepts optional `content_type`; unknown formats are
rejected during deserialization. An extracted span selects exactly one local
`block` ID or an inclusive `start_segment`/`end_segment` range with an optional
`quote`. Block references cannot include quotes or segment ranges. Rust owns
block ranges and resolves references before graph construction; graph records,
text preservation, and disjoint-span guarantees remain unchanged.

The shared contracts, deterministic detection, structurers and Scribe v4 block
resolution are implemented. Scribe uses the shared core prompt plus exactly one
format section, recording `scribe-v4+plain-v1` or `scribe-v4+markdown-v1`. The GUI
displays the returned format and its source; fixture evaluation reports detection
and extraction quality separately per format.
