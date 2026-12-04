# Epic 008: Project-grounded parsing

Status: implemented (Tasks A, B, C, D). The live comparison is recorded in
[the evaluation report](../docs/evaluations/project-grounded-neuralwatt-deepseek-v4-1-flash.md).

## Outcome

The user selects a project, submits a prompt or agent reply about it, and Scribe
labels it with a better understanding of what the project is and does. For example,
in "change Scribe to take project ID as argument like the other agents", Scribe
should know that Scribe is this project's parsing agent.

The context comes from the latest stored Chronicler and Surveyor results for the
selected project and path. It is passed to Scribe as plain data. Scribe still labels
only the submitted text and has no tools.

This is the simplest version of combining agents. Later versions will send specific
requests to other agents, and may run several Scribe instances with different system
prompts. This epic only keeps those changes local; it does not build them.

References: [PRD](../docs/PRD.md), [data model](../docs/data-model.md),
[Epic 005](005-structure-aware-parsing.md), [Epic 006](006-project-briefing.md),
[Epic 007](007-project-paths-and-agent-storage.md).

## What exists today

- `ParseRequest` carries `project_id` and `project_path_id`. `POST /parse` resolves
  them through the registry and access policy and calls `Scribe::parse_in` with the
  `ProjectScope` (`crates/daftprompt-api/src/lib.rs`).
- The GUI sends the selected project and path with every parse
  (`build_parse_request`, `crates/daftprompt-gui/src/api.rs`), and renders labelled
  spans as cards (`view.rs` `build_blocks`, `render.rs`).
- `Scribe::parse_in` only records `project_id` on the run
  (`crates/daftprompt-core/src/scribe/mod.rs`). The system prompt is fixed when the
  Rig extractor is built; per-call input is `ModelInput { segments, content_type,
  feedback }`.
- Chronicler and Surveyor results are stored in `project_agent_response` with
  `summary_text`, `commit_hash`, and `created_at`. The only list query,
  `latest_agent_responses`, requires `request_key` and `config_key`, and is used only
  by store tests.

## Decisions and boundaries

1. **No agent runs during a parse.** Only already-stored results are used.
2. **Latest stored result per agent.** For the selected project and path, use the
   most recent successful Chronicler and Surveyor responses, whatever their task or
   configuration. Operator results are not included.
3. **Missing results are omitted.** If an agent has no stored result, nothing about
   it is included or mentioned in the prompt. No staleness check in this epic.
4. **Core helper, plain data.** A core helper loads the context from the store and
   returns plain data. Scribe never gets a store handle. The API calls the helper and
   passes the result to Scribe; a future CLI can do the same.
5. **Context is a list of entries.** Each entry has the source agent, the stored
   response id, the summary node id, the capture time, the commit hash (if any), and
   the summary text. A list rather than fixed fields lets future targeted requests
   add entries without changing the shape.
6. **Context is reference material.** It goes in the per-call message, in a section
   marked as reference only and not to be labelled. Spans must still resolve to the
   submitted text, and validation is unchanged. The context is partly derived from
   repository files, so the prompt treats it as data, never instructions.
7. **Labels are unchanged.** Context helps Scribe understand terms and intent. It
   must not be used to decide answered/open status, or to invent `conflict`,
   `supersedes`, or `stale` labels.
8. **Bounded size.** Cap each entry and the total context in bytes (configurable).
   Truncate at a UTF-8 boundary and say in the entry that it was truncated.
9. **Traceability.** The parse records which stored responses it used, both as run
   inputs (the summary node ids) and as `context_sources` (see Task C). The model
   does not see these records.

## Tasks

### A. Show the parse project in the GUI

- Add the project (and path, when not the default) to the parse result summary,
  using the GUI's loaded project list to show names. Show nothing extra when the
  parse had no project.
- Collect a handful of real prompts about this project as fixtures for Task D.

### B. Project context loader in core

- Add a store query for the latest stored response per agent for a project and path,
  ignoring `request_key` and `config_key`.
- Add a shared type, for example `ProjectContext { entries: Vec<ContextEntry> }`, in
  `daftprompt-types`, and a core helper, for example
  `project_context::load(&Store, &ProjectScope, &ContextLimits) -> ProjectContext`.
  It applies the size limits and returns an empty context when nothing is stored.
- Tests over an in-memory store: none stored, one agent stored, both stored, latest
  wins, other paths and projects ignored, truncation at a UTF-8 boundary.

### C. Scribe accepts project context

- Add an optional context argument to Scribe's entry point (for example
  `parse_in(request, scope, context)`) and carry it in `ModelInput`.
- Render the context as a separate section of the per-call message, before the
  structured text. Add a new prompt section and version it (for example
  `scribe-v4+markdown-v1+context-v1`). The version only gains the context part when
  the context is non-empty.
- Record each context entry used in two places:
  - **Run inputs (graph lineage).** Add a `RunInput` with the stored response's
    `summary_node_id` next to the Scribe root node input. Stored briefings keep their
    original node ids in the response snapshot (`StoredDetailsV1`), so these are real
    node ids even though no graph table exists yet; like Explainer's client-supplied
    ids, they are recorded unverified until graph persistence. Later staleness
    detection ("an input node was superseded") depends on these rows.
  - **`context_sources` on `ParseResult` (provenance).** For each entry: the
    response id, agent, summary node id, capture time, commit hash (if any), and
    whether the summary was truncated. This is needed because the summary node is
    not part of the parse result, and the commit, capture time, and truncation are
    not visible from a node id alone.
  - `ContextEntry` therefore carries the `summary_node_id` from Task B's loader.
- `POST /parse` loads the context when the request resolves to a project and passes
  it to Scribe. Update `docs/api.md`.
- The GUI result summary notes which briefings were used, with their capture dates.
- Stub-model tests: context reaches the model input; an empty context leaves the
  input and prompt version unchanged; spans pointing into the context are rejected;
  `context_sources` matches what was sent. API tests for a project with and without
  stored briefings.

### D. Evaluate the effect of context

- Add fixtures whose text names project-specific concepts (agents, endpoints, crates)
  with expected labels, plus a fixed context per fixture.
- Run the opt-in live evaluation with and without context. Compare missed and false
  labels, span accuracy, invalid outputs, latency, and input size. Record the
  results in `docs/evaluations/` and `docs/development.md`.
- Ordinary tests stay credential-free.

## Acceptance

- Parsing with a selected project that has stored Chronicler and Surveyor results
  sends their summaries to Scribe, and the result lists them in `context_sources`.
- Parsing with a project that has no stored results, or with no project, produces
  the same model input as today.
- No agent other than Scribe is called during a parse.
- Spans only ever refer to the submitted text.
- The evaluation shows the with/without comparison on the project fixtures.
- After implementation, update the PRD and data model to describe project-grounded
  parsing as implemented.

## Non-goals

- Calling Chronicler, Surveyor, or other agents before or after Scribe.
- Staleness or freshness checks on stored results.
- Targeted requests to agents for specific files or folders.
- Additional Scribe system prompts or multiple Scribe instances.
- Scribe proposing requests for other agents.
- Graph persistence.
