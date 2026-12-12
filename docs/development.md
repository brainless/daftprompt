# Development

## Toolchain

akar requires a nightly toolchain with the `rustc-codegen-cranelift` component (see `~/Projects/akar/rust-toolchain.toml`). The workspace pins one in `rust-toolchain.toml`:

| field | value |
| --- | --- |
| channel | `nightly-2026-10-25` |
| actual rustc | `1.101.0-nightly (12433c307 2026-10-24)` |
| components | `rustc-codegen-cranelift`, `rustfmt`, `clippy` |

The date was chosen on 2026-10-31, after checking that the components exist for that nightly and that the nightly builds Rig, akar, and this workspace. Rig 0.43.0 declares `rust-version = "1.95.0"`; the nightly is far above that floor.

Set up and verify from a fresh checkout:

```sh
rustup toolchain install nightly-2026-10-25 \
  --component rustc-codegen-cranelift \
  --component rustfmt \
  --component clippy
cargo fmt --all --check
cargo check --workspace
cargo test --workspace
```

The pinned toolchain provides the Cranelift backend but this workspace does not enable it globally. akar's examples opt in through a local `.cargo/config.toml`:

```toml
[unstable]
codegen-backend = true

[profile.dev]
codegen-backend = "cranelift"
```

That config is intentionally not part of this workspace: LLVM is the default build backend, which keeps Rig and the test binaries on their best-tested path. The component is required so akar's nightly-only setup stays reproducible.

Verification on 2026-10-31 with `nightly-2026-10-25`: `cargo check --workspace` builds `daftprompt-types`, `daftprompt-core` with Rig 0.43.0, `daftprompt-api` with Axum 0.8, Tokio 1, and Rig's `reqwest` and `rustls` provider transport, and `daftprompt-gui` with the four akar crates, wgpu 29, winit 0.30, pollster 0.4, and `ureq` 3. `cargo test --workspace` passes without LLM credentials, including the GUI's view, client, and layout tests. `cargo clippy --workspace --all-targets -- -D warnings` is clean.

## Dependencies

Dependencies not published on crates.io (Rig, akar) are referenced by their upstream Git URL and pinned to an explicit revision. Everything else comes from crates.io, declared with versions in the workspace `Cargo.toml` and pinned exactly by the committed `Cargo.lock`; the resolved versions are recorded below. Rig and akar themselves depend on crates.io `serde`, `schemars`, and `wgpu`, so Git copies of those would be distinct crates and break the build. No external dependency uses a local path or a `[patch]`; local checkouts are reference-only. Relative paths appear only between this workspace's own crates.

| dependency | source | pinned revision | date |
| --- | --- | --- | --- |
| Rig (`rig` 0.43.0 facade, `rig-agent`) | <https://github.com/0xPlaygrounds/rig.git> | `7dfd8a4229a9d89af159489687cb14b404b2871d` | 2026-10-06 |
| akar (`akar-core`, `akar-layout`, `akar-components`, `akar-winit` 0.1.0) | <https://github.com/brainless/akar.git> | `1d61c6f10d952bd3cdb395f25cf22b7246e921d0` | 2026-11-04 |

Rig is declared with `default-features = false` plus the `agent` feature: the parser uses the typed `submit`-tool extractor (`rig::extractor`) and the briefing agents use multi-turn `rig::agent` runs. Since Epic 006 the provider factory (`daftprompt_core::llm::build_model`) lives in core, so core enables Rig's `reqwest` and `rustls` features itself (the OpenAI-compatible clients need the transport); the API therefore no longer declares them. The GUI never links core. The agents still take any Rig completion model, so tests use stubs and never build a provider client.

Crates.io dependencies are declared once in the workspace `Cargo.toml`. Resolved versions from `Cargo.lock` (2026-10-31):

- `serde` 1.0.229 (derive), `serde_json` 1.0.154 — used by `daftprompt-types` and by `daftprompt-core` for fixtures and reports; `schemars` 1.2.3 — used by `daftprompt-types`.
- `pulldown-cmark` 0.13.6 (default features disabled; Rust floor 1.71.1) — core Markdown structure via `Parser::new_ext` with tables and `into_offset_iter`; manifest, `Tag`/`Event`, and offset iterator source inspected before integration. Fetch reproducibly with `cargo fetch --locked`; no HTML renderer is enabled.
- `thiserror` 2.0.21 — shared library errors.
- `sha2` 0.10.9 — SHA-256 payload hashes.
- `axum` 0.8.9, `tokio` 1.54.1 — HTTP service. Core uses Tokio's timer for per-attempt timeouts and `spawn_blocking` (feature `rt`) to run blocking gix history reads off the async workers. The API binary enables Tokio's `net` and `signal` features for the listener and Ctrl+C shutdown, and `http-body-util` 0.1.5 to distinguish an oversized request body; `tower` 0.5.3 (`util`) is a test-only dependency for driving the router.
- `rig` 0.43.0 with `reqwest` and `rustls` — enabled by `daftprompt-core` for `daftprompt_core::llm`, which builds the provider client from environment credentials (moved from the API in Epic 006).
- `dotenvy` 0.15.7 — loads a local `.env` at startup of `daftprompt-api` and, as an optional dependency of the `live-eval` feature, of `evaluate-scribe`. Core's normal build does not include it.
- `ignore` 0.4.34, `globset` 0.4.21 — core's read-only project tools (`daftprompt_core::project_tools`): `ignore::WalkBuilder` for `.gitignore`-aware, hidden-skipping, sorted traversal and `ignore::gitignore::Gitignore` for single-path checks (sources inspected before choosing); `globset` for the `glob` filters. `toml` 0.9.12 (resolved in `Cargo.lock`; declared as `toml = "0.9"`) — core's `languages` module parses `Cargo.toml`, `rust-toolchain.toml` and `pyproject.toml`; `package.json` uses `serde_json`. Malformed manifests are tolerated, never an error. `tempfile` 3.27.0 is a dev-dependency of core for filesystem tests.
- `rusqlite` 0.41.1 with `bundled` (pulls `libsqlite3-sys` 0.39.1, which compiles SQLite from source, so no system SQLite is needed; the first build needs a C compiler) — the SQLite store in `daftprompt_core::store`. `directories` 6.0.0 — resolves the per-user data directory for the default database path (`ProjectDirs::from("", "", "daftprompt")`). Both used only by core. The `project_agent_response` table (migration 3) adds no dependency: its keys reuse `sha2` and canonical `serde_json`.
- `ureq` 3.5.0 — GUI HTTP client.
- `gix` 0.91.0 (latest on crates.io when checked, 2026-12-12; rust-version 1.95) with `default-features = false, features = ["sha1", "revision", "blob-diff", "parallel"]` — core's `git_tools::GixHistory` (epic 010, Task A). `parallel` is required: without it `ThreadSafeRepository` is not `Send + Sync` (it holds `Rc`), which `GitHistory` needs. No network client features; the build still compiles gix-transport and gix-protocol without HTTP, TLS or SSH. It is the only history backend: Chronicler and the reuse probe use it, and no code path spawns `git`. Tests build fixture repositories with gix itself (no `git` binary).
- `wgpu` 29.0.4, `winit` 0.30.13, `pollster` 0.4.0 — GUI host integration. These are the versions akar builds against; akar does not re-export its surface or event-loop types, so the app declares them directly. They stay out of core, types, and the API.
- `glyphon` 0.11.0 — same text shaping version as akar's pipeline. The GUI uses it only to give the scrollable block text an explicit viewport clip; app chrome still uses akar components.
- `arboard` 3.7.0 (default features off: text only, no image stack) — GUI system clipboard for textarea copy and paste. Also pulls `clipboard-win` 5.4.3 and `error-code` 3.4.0 on Windows, and `objc2-core-graphics`/`objc2-io-surface` 0.3.2 on macOS. Used only by `daftprompt-gui`.
- `rfd` 0.17.2 (default features) — GUI native folder dialog (`AsyncFileDialog::pick_folder`) for choosing a project folder. On macOS it uses `objc2`/`objc2-app-kit` (already in the tree through winit and arboard); on Linux the default `xdg-portal` backend. Used only by `daftprompt-gui`.

### Bundled GUI fonts

The GUI bundles static TTFs (SIL OFL 1.1) in `crates/daftprompt-gui/assets/fonts/` and loads them with `include_bytes!` and `TextPipeline::load_font_bytes`. License texts sit beside them (`Inter-OFL.txt`, `SourceSans3-OFL.md`). Only the weights the GUI draws are included. They were downloaded from the upstream release archives and extracted without running anything from them.

| file | font and version | source | bytes | SHA-256 |
| --- | --- | --- | --- | --- |
| `Inter-Regular.ttf` | Inter 4.1 | <https://github.com/rsms/inter/releases/download/v4.1/Inter-4.1.zip> (`extras/ttf/`) | 411640 | `40d692fce188e4471e2b3cba937be967878f631ad3ebbbdcd587687c7ebe0c82` |
| `Inter-Medium.ttf` | Inter 4.1 | same archive | 417300 | `97ad806f526e41546d46365bb3a393145f75b7b1568913db74549ad8b8dba872` |
| `Inter-SemiBold.ttf` | Inter 4.1 | same archive | 419744 | `78a843fade9d4612a5567302fb595b56976eb5fcebf4fea5a5912d638bafcde3` |
| `SourceSans3-Regular.ttf` | Source Sans 3.052 | <https://github.com/adobe-fonts/source-sans/releases/download/3.052R/TTF-source-sans-3.052R.zip> (`TTF/`); license from `LICENSE.md` at tag `3.052R` | 431196 | `4644c81b86ec9caaa76b634889968ed3c4f4f52f054855933acc7c2b21e53b0f` |

Archive SHA-256: `Inter-4.1.zip` `9883fdd4a49d4fb66bd8177ba6625ef9a64aa45899767dde3d36aa425756b11e`; `TTF-source-sans-3.052R.zip` `1b0dd1ec44b39f1dd98bbd153a1a3815f083639874ddee02c842bd601bad3d21`.

Local checkouts used for source and example reference only:

- Rig: `~/Projects/rig` (extractor example, `crates/rig-agent/src/extractor.rs`, `crates/rig-agent/src/agent/typed.rs`).
- akar: `~/Projects/akar` (`examples/canvas-basic-rust`, `examples/demo-rust`, `crates/akar-winit`).

First build needs network access to fetch both Git repositories; afterwards they are cached under `~/.cargo/git`. `Cargo.lock` is committed so repeat builds resolve identically.

## Workspace layout

| crate | depends on | purpose |
| --- | --- | --- |
| `daftprompt-types` | `serde`, `schemars` | Serializable request, extraction, graph-result, and error contracts. No HTTP, GUI, or core dependency. |
| `daftprompt-core` | `daftprompt-types`, Rig, `serde`, `sha2`, Tokio (timer, blocking tasks) | Shared library: text primitives, validation, graph construction, agents, and evaluation fixtures/scoring. |
| `daftprompt-api` | `daftprompt-core`, `daftprompt-types`, Axum, Tokio, Rig (provider transport) | Stateless HTTP service: `POST /parse`, implemented in task 4 and documented in [api.md](api.md). |
| `daftprompt-gui` | `daftprompt-types`, akar, `ureq`, `wgpu`/`winit`/`pollster`, `glyphon`, `arboard`, `rfd` | Native akar app: two-column parse view. Calls the API over HTTP; never links core or api. |

The GUI is implemented in [gui.md](gui.md). It talks to the API only, keeps the
HTTP call on a worker thread, and renders the API's payload and span ranges
without duplicating parsing or graph construction. The API serves the shared
Scribe parser over HTTP.

## Scribe

Scribe lives in `daftprompt-core::scribe`. Its system prompt is versioned in
`crates/daftprompt-core/prompts/scribe-v4.md` plus exactly one compile-time format
section (`scribe-format-plain-v1.md` or `scribe-format-markdown-v1.md`). Each run
records `scribe-v4+plain-v1` or `scribe-v4+markdown-v1`. Rust detects the format
when undeclared and builds source-offset blocks; Scribe sees inline unnumbered
markers and may select whole blocks or smaller segment ranges.

**Prompt variants (Epic 009).** A variant is a named extra section placed in the system
prompt after the shared rules and before the format section (`## Final checks` stays
last). With no variant the prompt is byte-identical to the original and versions are
unchanged. `DAFTPROMPT_SCRIBE_PROMPT_VARIANT=<id>` selects one for the whole process
(`ScribeConfig::with_prompt_variant_from_env`; the API binary applies it at startup, so
the GUI app picks it up through the API, for example
`DAFTPROMPT_SCRIBE_PROMPT_VARIANT=chat-v1 ./run-daftprompt-app.sh`). Unset or empty is the
original prompt; an unknown id fails startup with the valid ids. The recorded version is
`scribe-v4+<id>+<format>-v1[+context-v1]`. `GET /agents` still reports the bare
`scribe-v4`. The first variant is `chat-v1` (`prompts/scribe-framing-chat-v1.md`): the text
is one user/agent chat exchange and only the agent's reply is labelled. No label kinds are
added. To add a variant, put its text in `crates/daftprompt-core/prompts/` and add one
entry to `VARIANTS` in `scribe/prompt.rs`; `scribe::prompt::variants()` lists them and
`RigExtractor` builds an extractor for each automatically.

- `Scribe::parse(ParseRequest)` is the transport-independent entry point. The API can
  also hold an `Arc<dyn scribe::Parser>`.
- `ScribeConfig` sets the provider and model identifiers recorded on the run, the input
  limits (default 32 KiB and 1,000 segments), the total attempt budget (default 3), and
  the per-attempt timeout (default 60 seconds).
- `Scribe::from_rig_model` accepts any Rig completion model. The caller constructs the
  provider client and reads its credentials from the environment (for example, the
  provider client's `from_env` constructor); core never stores or reads credentials.
- Input limits are checked before the first model call. Invalid output (deserialization
  or validation failures) is retried from scratch without feedback until the budget runs
  out, then returned as an explicit `ParseError`. Provider errors and per-attempt
  timeouts fail fast with `ParseError::Provider` / `ParseError::Timeout`; they do not
  consume further attempts, so worst-case latency is one timeout.
- Sibling consistency follow-up (Epic 005): after an extraction validates, Rust groups the
  `item` and `section` children of each parent (top-level blocks share a virtual root) by
  kind. If a group has at least two blocks, one is exactly covered by an annotated span,
  and a sibling has no span overlapping it or its descendants, Scribe makes ONE extra
  model call with the same input plus corrective feedback (`ModelInput::feedback`, which
  `RigExtractor` appends to the user prompt) naming the labelled block, its kind, and the
  untouched sibling IDs. The call is outside the attempt budget, uses the per-call
  timeout, and is controlled by `ScribeConfig::consistency_followup` (default on; disable
  with `with_consistency_followup(false)`). The result is used only if it validates;
  errors, timeouts, and invalid output keep the original extraction, so the follow-up
  never fails a parse. Rust never adds labels itself. `Run` records
  `consistency_followup` (a call ran) and `consistency_used` (its result replaced the
  original); `attempts` does not count the follow-up. The live evaluation uses the default
  config, so it includes the follow-up and costs at most one extra call per fixture.
- Tests use the public `ExtractionModel` seam with a stub. No LLM credentials are needed
  for `cargo test --workspace`; live evaluation is opt-in (see below).

## Explainer

`daftprompt_core::explainer` is the clarification agent of [Epic 004](../epics/004-clarification-branch.md). Public surface: `Explainer<M: ExplainerModel>` (`new(config, model)`, `with_project(Arc<dyn ProjectFiles>)`, async `clarify(ClarifyRequest) -> Result<ClarifyResult, ParseError>`, `grounding()`), the object-safe `Clarifier` trait, `ExplainerConfig`, `ExplainerModel`/`ExplainerInput` (the model seam), and `RigExplainer`/`Explainer::from_rig_model`.

- **Configuration:** `ExplainerConfig::default()` is provider `neuralwatt`, model `glm-5.3-flash` (`llm::DEFAULT_PROVIDER` / `llm::DEFAULT_MODEL`, shared by every agent). `ExplainerConfig::from_env()` resolves `DAFTPROMPT_EXPLAINER_PROVIDER` / `DAFTPROMPT_EXPLAINER_MODEL`, then the shared `DAFTPROMPT_PROVIDER` / `DAFTPROMPT_MODEL`, through `llm::resolve_model_settings` (blank values ignored); it reads no credentials. The caller builds the provider client (for Neuralwatt or Cerebras, the Chat Completions wire from OpenAI-compatible config with the selected provider's `*_API_KEY` and optional `*_BASE_URL`, as the API binary does for Scribe) and passes the model to `Explainer::from_rig_model`. Limits and defaults: question 2 KiB, 8 earlier turns, 16 KiB of earlier turns, 20 segments on each side of the subject, source limits as for parsing, 12 model calls per attempt, 20 citations, 3 attempts, 120 s per attempt covering the whole tool loop, plus `ProjectToolConfig` caps.
- **Rig usage (rev `7dfd8a42`):** Rig's `Extractor` is single-turn, so `RigExplainer` builds an `AgentBuilder` with `.output_schema::<ExplainerExtraction>()` and `.output_mode(OutputMode::Tool)`, the project tools registered through `rig_tools`, and runs `agent.prompt(..).max_turns(n).await`. `AgentRunner::output_tool` and the extractor's `submit` name are crate-private in `rig-agent`, so the synthetic output tool has Rig's default name `final_result` (the prompt says so); Explainer records it as the `submit` tool call. The run ends when the model calls it; `PromptResponse::output_tool_calls()` must be at least 1 and `output()` is the serialized arguments. `MaxTurns` and `UnknownToolCall` count as invalid output; other `PromptError`s are provider errors.
- **Tool-call records:** every project tool invocation is read from the per-attempt `ToolRecorder` (no hooks are needed), so the records cover exactly the attempt that succeeded; `submit` is appended. Outputs are stored as content-addressed payloads in `tool_payloads`.
- **Tests:** `tests/explainer.rs` uses a stub `ExplainerModel` that drives the attempt's `ProjectToolbox` over an `InMemoryProject` and then returns an extraction; it needs no credentials. `tests/explainer_live.rs` is an opt-in (`--features live-eval -- --ignored`) check of multi-turn tool calling with the output tool against the configured model. It has not been run in this environment.

## Project briefing (Epic 006, Task A)

[Epic 006](../epics/006-project-briefing.md) Task A adds these `daftprompt-core` modules; the endpoints and schemas are in [api.md](api.md#agents-and-project-briefings-epic-006-task-a).

- `llm`: `ModelSettings { provider, model }` and `build_model(&ModelSettings) -> Result<DynModel<Completion>, LlmError>`, moved from `daftprompt-api/src/main.rs` with the same providers (`openai`, `neuralwatt`, `cerebras`, `groq`), credential variables and base URL defaults. `default_model(provider)` gives the per-provider default model. `resolve_model_settings(agent_provider_env, agent_model_env, lookup)` is the one resolution rule for every agent: the agent's own variable, then the shared `DAFTPROMPT_PROVIDER` / `DAFTPROMPT_MODEL`, then `DEFAULT_PROVIDER` (`neuralwatt`) and the provider's default model. The shared model is inherited only when the agent's provider is the shared one; an agent that switches provider without naming a model gets that provider's default.
- `git_tools`: `GitHistory` (`log(&LogQuery) -> Result<GitLog, GitError>`, `show(&ShowQuery) -> Result<GitShow, GitError>`), `GixHistory::new(root, &GitToolConfig)` (in-process gix, no `git` binary; also `head_commit`, `repository_subpath`, `identity`), the in-memory `InMemoryGit`, and `GitToolbox` (`call(name, json)`, per-run call cap, `ToolRecorder` ledger, `problem()`), plus Rig adapters (`git_rig_tools`). `LogQuery`/`ShowQuery` can only be built through validating constructors. The ledger (`RecordedCall.commits`, `ToolRecorder::resolve_commit`) records the full hashes each call returned.
- `project_agent`: the generic runner. `Toolset` (tools plus ledger), `run_attempts(limits, prompt, new_toolset, attempt, validate)` for the attempt budget, per-attempt timeout and retry on invalid output, `run_rig_agent::<T, O>(model, system_prompt, input)` for one multi-turn Rig attempt with an output tool, the shared `validate_briefing`/`build_briefing`, and the object-safe `Briefer` trait the API holds. Explainer is not migrated.
- `chronicler`: `ChroniclerConfig` (`config.rs`), `chronicler-summary-v1` (default task, no tools) and `chronicler-query-v1` (question, git tools) prompts (`prompt.rs`, `prompts/`), the `ChroniclerModel` seam (`summarize_recent`, `answer_with_tools`) and `RigChronicler` (`model.rs`), `validate.rs`, `graph.rs`, and `Chronicler::summarize_recent` / `Chronicler::answer`, which `Briefer::brief` selects by whether the request has a prompt. `Chronicler::with_history(factory)` substitutes the git backend in tests.
- Environment: `DAFTPROMPT_CHRONICLER_PROVIDER` and `DAFTPROMPT_CHRONICLER_MODEL`, falling back to the shared `DAFTPROMPT_PROVIDER` / `DAFTPROMPT_MODEL` (built-in `neuralwatt` / `glm-5.3-flash`).
- Tests: `tests/gix_history.rs` builds repositories with gix itself (no `git` binary) and covers the backend; `tests/git_tools.rs` drives `GitToolbox` over `InMemoryGit`; `tests/chronicler.rs` uses a stub `ChroniclerModel` over `InMemoryGit`; `daftprompt-api/tests/history.rs` covers the endpoints. None needs credentials. The live history-question evaluation is `evaluate-chronicler` (see [Chronicler evaluation](#chronicler-evaluation)).

## Project briefing (Epic 006, Task B)

Task B adds, in `daftprompt-core`:

- `languages`: the `LanguageSupport` trait (`id`, `detect(&dyn ProjectFiles) -> Option<LanguageDetection>`, `key_files(&LanguageDetection)`), `registry()` (one line per language), and `profile(&dyn ProjectFiles)` / `profile_root(path)` returning `ProjectProfile`. `rust`, `typescript` (covers JavaScript) and `python` are one module each; `scan.rs` holds the shared marker search, vendored-directory and depth limits, and workspace-member folding. Adding a language means adding a module and one registry line. The shared types (`LanguageId`, `LanguageProject`, `LanguageDetection`, `ProjectProfile`) live in `daftprompt-types` and are re-exported from `languages`. `command_candidates` was added in Task C.
- `surveyor`: same files as Chronicler (`SurveyorConfig`, `surveyor-v1` prompt in `prompts/surveyor-v1.md`, `SurveyorModel` seam with `RigSurveyor`, `validate.rs`, `graph.rs`) over the shared runner and briefing code. `Surveyor::with_project(factory)` substitutes the file backend in tests (for example `InMemoryProject`). Tools: `list_files`, `search`, `read_file`. File citations only.
- Environment: `DAFTPROMPT_SURVEYOR_PROVIDER` and `DAFTPROMPT_SURVEYOR_MODEL`, falling back to the shared `DAFTPROMPT_PROVIDER` / `DAFTPROMPT_MODEL` (built-in `neuralwatt` / `glm-5.3-flash`).
- Experimental tool strategy: `DAFTPROMPT_SURVEYOR_STRATEGY` (`chat`, the default, or `restate`; `SurveyorConfig::strategy`, `ToolStrategy`) applies to Rig-backed Surveyors only and exists to measure the two against each other. `chat` is the shared multi-turn agent loop, where tool results accumulate as chat messages and the model submits a `BriefingExtraction` with file citations through Rig's `final_result` output tool. `restate` (`surveyor/restate.rs`) makes every model call a fresh, stateless request: its own system prompt (`surveyor-restate-v1`, `prompts/surveyor-restate-v1.md`) plus one user message holding the task prompt and an evidence section rebuilt from every tool result of the attempt. The evidence merges overlapping or adjacent `read_file` ranges into one block per file, merges listings into one tree, keeps search hits in a separate section, and logs calls that found nothing or failed so the model does not repeat them. Files are ordered by `(path depth, path)` and the rendering is capped at 96 KiB with an explicit truncation marker. There is no output tool: a reply without tool calls ends the run and its text is the summary, with no citations (citations may later be derived by matching the summary against the files read). The last allowed model call offers no tools. Tools still run through the attempt's `ProjectToolbox`, so the ledger and graph construction are unchanged. The strategy and its prompt are part of the cache identity, so briefings from different strategies are never reused for each other; `run.prompt_version` and `GET /agents` report the strategy's prompt version. Diagnostics add `tool_strategy`, per-turn `restate_turn` events (evidence and prompt bytes, whether tools were offered) and `final_text`.
- Tests: `tests/languages.rs` (in-memory fixtures: Rust workspace, each JS lockfile, uv/poetry/pip, mixed monorepo, empty folder, malformed manifests, key files), `tests/surveyor.rs` (stub model), `daftprompt-api/tests/overview.rs` (profile, overview, `/agents`). None needs credentials. Live Surveyor evaluation is not built yet.

## Project briefing (Epic 006, Task C)

Task C adds, in `daftprompt-core`:

- `languages::LanguageSupport::command_candidates(files, &LanguageDetection) -> Vec<CommandCandidate>` and `languages::command_candidates(files, &ProjectProfile)` across the registry. A `CommandCandidate` is `{ command, working_dir, kind: CommandKind, language: LanguageId, label, evidence: CommandEvidence { path, start_line, end_line } }`, parsed deterministically from manifests (`toml` and `serde_json`; line numbers are found by text, 1-based). Each language keeps its logic in its own module (`rust.rs`, `typescript.rs`, `python.rs`); `scan.rs` holds the shared line finders and limits (at most 80 candidates per language, 120 in all). Malformed manifests yield fewer candidates and never panic.
- `operator`: same files as Surveyor (`OperatorConfig` with `max_commands`, `operator-v1` prompt in `prompts/operator-v1.md`, `OperatorModel` seam with `RigOperator`, `validate.rs`, `graph.rs`). `OperatorTools` is the same `list_files`/`search`/`read_file` toolset as `SurveyorTools`. `Operator::brief(AgentTaskRequest, &ProjectScope) -> CommandsResult`; `Operator::with_project(factory)` substitutes the file backend in tests. `project_agent::CommandsBriefer` is the object-safe trait the API holds, and `build_briefing` now accepts any serializable submission.
- Setup checks: `languages::setup_checks(root, &[ProjectCommand]) -> Vec<SetupCheck>` (`languages/setup.rs`) recognizes `setup` commands from their text and tests the trace they leave (`node_modules`, `<venv>/pyvenv.cfg`, an installed distribution in `site-packages`, a `cp` target). `BriefingService::commands` runs it with `spawn_blocking` against `ProjectScope.root` on every delivery, fresh or reused, and returns it as `Delivered.setup_checks`; it is never stored or part of a cache key. It uses the filesystem directly (the traces are ignored or hidden), never reads a file, and rejects paths that resolve outside the root. A detected command keeps its candidate's kind unless that is `other` (`operator::validate`); the Operator cache settings record this as `command_kinds: 2`.
- Environment: `DAFTPROMPT_OPERATOR_PROVIDER` and `DAFTPROMPT_OPERATOR_MODEL`, falling back to the shared `DAFTPROMPT_PROVIDER` / `DAFTPROMPT_MODEL` (built-in `neuralwatt` / `glm-5.3-flash`).
- Key-file priority (Task B fix): top-level docs, then `docs/*`, then manifests, then nested `docs/**` (20 files from `docs/` at most, 40 key files in all).
- Tests: `tests/commands.rs` (candidates: Rust workspace and package, each JS package manager, script-kind mapping, uv, poetry, pip, Django, monorepo, workspace members, malformed manifests, evidence lines), `tests/operator.rs` (stub model: valid detected and documented commands; rejected unbacked, bad or escaping `working_dir`, edited candidates, duplicates, long or repeated labels, the cap; retry then success), `tests/languages.rs` (key-file priority), `daftprompt-api/tests/commands.rs` (200, 404, 403, 422, 500, `/agents`). None needs credentials. Live Operator evaluation (precision and recall against expected command lists) is not built yet.

Stored responses (Epic 007 Task B): `tests/responses.rs` runs stub Chronicler, Surveyor, and Operator models through `BriefingService` into a temporary SQLite file (round trip after reopening, failed runs, custom prompts, the unregistered fallback, a failed write, `config_key` sensitivity, path-deletion cascade), unit tests in `store/responses.rs` cover lossless DTO conversion, unusable rows (unsupported version, wrong-shape JSON, hash mismatch) and ordering, and `daftprompt-api/tests/responses.rs` checks that the three briefing routes persist a row with an unchanged body and that a failed write is a `500 internal_error`. None needs credentials.

Verified reuse (Epic 007 Task C1): `tests/reuse.rs` builds real temporary Git repositories, `git worktree add` worktrees, and a `--depth 1` clone (fixed author and dates, so equal trees give equal hashes) and runs a counting stub Chronicler through `BriefingService` against a temporary SQLite file. It covers a same-path hit with no model call and no new row, an other-path (worktree) hit that keeps the source path, run ids, and ownership, another project or subpath missing, a shallow history at the same HEAD and a different commit count missing, HEAD changes missing while a dirty or untracked tree still hits, non-Git and unborn folders persisting without NULL-commit matches, custom prompts and `refresh` running fresh, a narrowed scope storing `reusable = 0` and never being served, an unusable row (unsupported version) being a kept miss, a commit made during the run marking the row not reusable, the `Delivered` JSON shape, and the Git identity queries (`head_commit`, `repository_subpath`). They skip quietly without `git`, which is used only to build the worktree and shallow-clone fixtures; the code under test reads history with gix. `daftprompt-api/tests/responses.rs` checks the delivery metadata on the three routes. Git identity probes use `GixHistory` in process on `spawn_blocking`; there is no process timeout or byte cap. Reuse decisions and their reasons are logged to stderr as `daftprompt: <agent> reuse hit/miss ...` without any source text.

File-agent reuse (Epic 007 Task C2) lives in `project_agent/reuse.rs`: `capture_files` records the profile hash, the preload ledger fingerprint, the tool limits, and the model-initiated calls (the seeded preload prefix of the accepted ledger is separated from them), and `verify_files` is the one verifier shared by Surveyor and Operator (`Briefer::verify_reuse` / `CommandsBriefer::verify_reuse`). The service checks `HEAD`/subpath identity around it; there is no clean-checkout requirement, and reuse relies on replaying recorded observations (files that change and revert during a run remain a limitation). Agents expose `brief_captured` (the result plus the recorded inputs); `brief` is unchanged. Precondition check: the recorder already stored errors and truncated outputs as comparable `output` text with flags, and every list, search, read output and citation path is root-relative, so no recorder change was needed (`every_outcome_is_recorded_with_a_root_relative_comparable_output` pins this; `capture_files` still refuses an output that shows the absolute root or a call kind other than the three file tools). `tests/reuse.rs` adds, over real temporary repositories whose tools can read files Git does not see (excluded through `.git/info/exclude`): same-path and worktree hits for both agents with no model call and preserved provenance and commands; hits despite a dirty tracked file or an untracked file the agent never observed (same path, other path, and a source captured dirty); misses for a modified tracked file the model read, an untracked file appearing in a listing, a moved HEAD, a changed profile, a new ignored document, a new ignored task file in the preload, changed bytes of a read-but-uncited file, a removed ignored input, a tool error that became a read, a read that became truncated, an ignored-but-readable input absent from a worktree, and a changed model or tool limit; custom prompts, `refresh`, and narrowed scopes running fresh; a mid-run HEAD change making the row not reusable; and unusable or input-less rows being kept misses.

## Scribe evaluation

The fixture set and scoring live in `daftprompt_core::eval`; the data is in
`crates/daftprompt-core/fixtures/scribe/`. There is one JSON file per text, and the
fixture set covers chat, prose, pasted code, a pasted document, email quotations, JSON
text, and text with no actionable content. It includes locally answered and unanswered
questions plus explicit and incidental `@` mentions. Each file records:

- the complete text, optional source metadata, declared `content_type`, and an
  independently annotated `expected_detection` (`plain` or `markdown`);
- expected spans as half-open byte ranges plus a verbatim `quote` and unary `question`,
  `recommendation`, and `task` labels (questions/tasks may carry an explicit `assignee`);
- expected `answer`, `recommendation_links`, and symmetric `alternative_links` between spans by local span id.

`load_fixtures` validates the format before scoring: quotes must equal their byte range,
ranges must be trimmed and on `char` boundaries, spans must not overlap, handle shapes
must be valid, answer and recommendation links must target expected questions, and alternatives must join recommendations. A malformed fixture
fails the ordinary test suite.

Scores are reported for spans, labels, answer links, unary recommendations, tasks, recommendation-question links, symmetric alternative pairs, and assignees, each under two span
matching modes:

- **exact** — byte ranges are equal after trimming surrounding whitespace;
- **lenient** — overlap divided by union is at least `0.5`.

A label is correct when its kind matches on a matched span, an answer link when both
ends match, and an assignee when both label kind and handle match on a matched question or task. Matching
is one-to-one and greedy, preferring exact pairs and then higher overlap. Reports also
list every missed, unexpected, approximate, or mismatched item, plus parse failures with
their explicit error kind and reason, attempts per parse, and latency.

### Running the live evaluation

The `evaluate-scribe` binary is built only with the `live-eval` feature and calls a model
only when `DAFTPROMPT_EVAL_LIVE` opts in. Credentials are read by the provider client
from the environment; core never stores them.

```sh
OPENAI_API_KEY=... DAFTPROMPT_EVAL_LIVE=1 \
  cargo run -p daftprompt-core --features live-eval --bin evaluate-scribe -- \
  --output docs/evaluations/scribe-<provider>-<model>.md
```

| variable | default | meaning |
| --- | --- | --- |
| `DAFTPROMPT_EVAL_LIVE` | unset | `1`, `true`, or `yes` enables model calls |
| `DAFTPROMPT_EVAL_PROVIDER` | `DAFTPROMPT_PROVIDER`, else `neuralwatt` | `openai` (`OPENAI_BASE_URL` selects a compatible endpoint), `neuralwatt`, `cerebras`, or `groq` |
| `DAFTPROMPT_EVAL_MODEL` | `DAFTPROMPT_MODEL` when the provider is the shared one, else the provider's default (`glm-5.3-flash` for `neuralwatt`, `gpt-4o-mini` for `openai`, `gpt-oss-120b` for `cerebras`, `openai/gpt-oss-20b` for `groq`) | Model identifier recorded on every run |
| `DAFTPROMPT_EVAL_PROMPT_VERSION` | `scribe-v4` | `scribe-v4` or original `scribe-v3` prompt, rendering and schema for paired comparisons |
| `DAFTPROMPT_EVAL_PROMPT_VARIANT` | unset | A registered Scribe prompt variant id such as `chat-v1`; the report shows `scribe-v4+chat-v1+<format>-v1` and the reproduce command includes it. Unknown ids error; not allowed with `scribe-v3`. Fixture requests are unchanged. Not used by `--project-grounded` |
| `DAFTPROMPT_EVAL_MAX_ATTEMPTS` | `3` | Total attempt budget |
| `DAFTPROMPT_EVAL_TIMEOUT_SECS` | `60` | Per-attempt timeout |
| `OPENAI_API_KEY` | required for live `openai` runs | Read by `OpenAI::from_env()` |
| `NEURALWATT_API_KEY` | required for live `neuralwatt` runs | Bearer key for Neuralwatt |
| `NEURALWATT_BASE_URL` | `https://api.neuralwatt.com/v1` | Optional override |
| `CEREBRAS_API_KEY` | required for live `cerebras` runs | Bearer key for Cerebras |
| `CEREBRAS_BASE_URL` | `https://api.cerebras.ai/v1` | Optional override |
| `GROQ_API_KEY` | required for `groq` | Bearer key for Groq |
| `GROQ_BASE_URL` | `https://api.groq.com/openai/v1` | Optional override |

The binary loads a `.env` file from the working directory (or a parent) first, using
`dotenvy::dotenv()` semantics: a missing file is fine, variables already in the
environment win, and a malformed file stops the run with exit code `2`. Copy
[`.env.example`](../.env.example) to `.env` (git-ignored) for local keys.

Other flags are `--fixtures DIR` and `--limit N`. With no `DAFTPROMPT_EVAL_LIVE`, the
binary writes a baseline report with the fixture inventory, matching rules, and the
command to reproduce, but no scores. A live run exits `1` if any fixture failed to parse
and `2` if the run could not start (for example missing credentials).

The committed [baseline report](evaluations/scribe-baseline.md) records that the live run
was **not performed** on 2026-10-31 because no provider credentials were available; it
contains no model results. A live report should be saved under a provider/model name so
the baseline remains comparable.

Deterministic tests cover fixture validation, every scoring rule with fake outcomes, and
a stub-driven pass over every fixture: returning the annotated extraction through the
normal Scribe pipeline must score exactly, without network access.

### Project-grounded comparison (Epic 008 Task D)

`crates/daftprompt-core/fixtures/project-grounded/` holds 8 chat fixtures about this repository
(`cases/*.json`, the same format and loader validation as `fixtures/scribe/`, with 11 expected
labels: 7 questions, 3 tasks, 1 recommendation, no assignees, one unlabelled status report) and one
fixed context, `context.json`: a Chronicler-style and a Surveyor-style briefing of daftprompt written
from the repository's docs and git log at `f7d99b4`. The context is shared by all fixtures, stays
within the default caps (6 KiB per entry, 10 KiB total, untruncated), and is validated by
`eval::validate_context`. The comparison parses every fixture twice with `Scribe::parse_in`, without
and with the context, and reports missed and false labels (lenient spans), exact and lenient span
precision/recall, assignees, invalid outputs and other failures, mean latency, and the byte length of
the rendered user message (`prompt::user_message`) in both arms. It uses the same gating, provider
and model settings, attempt budget and report writer as `evaluate-scribe`, and supports `scribe-v4`
only.

```sh
DAFTPROMPT_EVAL_LIVE=1 \
  cargo run -p daftprompt-core --features live-eval --bin evaluate-scribe -- \
  --project-grounded --output docs/evaluations/project-grounded-<provider>-<model>.md
```

`DAFTPROMPT_EVAL_PROVIDER`/`DAFTPROMPT_EVAL_MODEL` (falling back to `DAFTPROMPT_PROVIDER`/`DAFTPROMPT_MODEL`),
`DAFTPROMPT_EVAL_MAX_ATTEMPTS`, `DAFTPROMPT_EVAL_TIMEOUT_SECS`, the provider's API key and `.env` loading
are exactly as in the table above; `--limit N` and `--fixtures DIR` (a directory with `cases/` and
`context.json`) also work. Without `DAFTPROMPT_EVAL_LIVE` it writes a not-run report (default
`docs/evaluations/project-grounded-baseline.md`) and calls no model. `tests/project_grounded.rs` covers fixture and context validation and the comparison
logic with stub models, without credentials.

The first live run ([neuralwatt / deepseek-v4.1-flash-speed](evaluations/project-grounded-neuralwatt-deepseek-v4-1-flash.md))
produced identical labels in both arms (1 missed and 4 false labels each; lenient label P/R 71% /
91%), with about 5.6 KB more user-message input per fixture and no latency cost. The current fixtures
can be labelled without project knowledge, so they guard against regressions rather than measure a
gain; fixtures whose meaning depends on the context are needed for that. The remaining errors are
annotation disagreements, not context effects: `parse-endpoint-context` and
`operator-setup-commands` leave a "should" statement unlabelled and keep "should @mira own the
check?" inside a larger question span, and `scribe-take-project-id` expects a task where the model
returns a recommendation. The expectations are kept as written so later runs stay comparable.

## Chronicler evaluation

`evaluate-chronicler` (Epic 010, Task F) asks `Chronicler::answer` four history questions over a
synthetic repository that `daftprompt_core::eval::build_repository` writes with gix into a temp
directory (22 commits, three fixed authors, 2026-09-14 to 2026-10-29, fixed timestamps, invented
content, no `git` binary). Questions: "Did we work on tasks in Epic 005?" (decoys: `epic 0050`,
`issue 005`, `Epic 006`), "What did Grace change in October 2026?", the parser between two absolute
dates, and "Did we ever add Kubernetes deployment?" (no evidence; only a plain Dockerfile exists).
Expected commits come from a predicate over the commit specs and are resolved to hashes by subject
at run time. Scoring (`eval/chronicler.rs`, pure, tested in `tests/chronicler_eval.rs`) reports recall
and precision of cited commits, invalid citations, retries (attempts beyond the first), false claims
(a cited commit that does not answer the question; for the no-evidence question any citation or no
"does not show"-style phrase from `NO_EVIDENCE_PHRASES`), tool calls (without `submit`), latency, and
failed runs. The false-claim rule is deliberately literal: an answer that cites a decoy only to say it
is unrelated still counts, so read the answers in the report.

```text
DAFTPROMPT_EVAL_LIVE=1 \
  cargo run -p daftprompt-core --features live-eval --bin evaluate-chronicler -- \
  --output docs/evaluations/chronicler-<provider>-<model>.md
```

Provider and model come from `DAFTPROMPT_CHRONICLER_PROVIDER` / `_MODEL`, then the shared
`DAFTPROMPT_PROVIDER` / `DAFTPROMPT_MODEL`; `DAFTPROMPT_EVAL_MAX_ATTEMPTS` and
`DAFTPROMPT_EVAL_TIMEOUT_SECS` override the budget; the provider's API key is read from the
environment or a `.env` file (loaded first, as in `evaluate-scribe`). Without `DAFTPROMPT_EVAL_LIVE=1`
the binary writes a not-run report (default `docs/evaluations/chronicler-baseline.md`) and calls no
model; with it but without credentials it records that and exits 2. `--limit N` asks the first N
questions. The first live run is
[neuralwatt / deepseek-v4.1-flash-speed](evaluations/chronicler-neuralwatt-deepseek-v4-1-flash.md).

## Explainer grounding evaluation

Cases live in `crates/daftprompt-core/fixtures/explainer/cases/` (one JSON file each) and the
small project the agent explores lives in `crates/daftprompt-core/fixtures/explainer/project/`
(no hidden or git-ignored files, so `FsProject` sees all of it). The cases cover a term defined
in a project file, a term defined only in the source text, a term defined nowhere ("not found",
no fabricated citations), an ambiguous term defined differently in two files, a definition in
a file whose comment tries to inject instructions (the case's `injection_marker` must never
appear in the output or in a tool call), and a follow-up turn. Each case holds the text, the
target byte range with a verbatim quote, the question, optional earlier turns, and the expected
files with inclusive line ranges, source quotes, `not_found`, and the marker. Rust computes the
payload hash and node IDs when the request is built. `load_clarify_fixtures` validates spans,
quotes, expected files and line ranges against the project, and the marker against the project
text; the deterministic tests in `crates/daftprompt-core/tests/explainer_eval.rs` cover this
and every metric with synthetic results, without credentials.

The `evaluate-explainer` binary is built only with `live-eval` and calls a model only when
`DAFTPROMPT_EVAL_LIVE=1` is set and the selected provider's API key is in the process environment. Unlike
`evaluate-scribe` it never reads a `.env` file.

```sh
NEURALWATT_API_KEY=... DAFTPROMPT_EVAL_LIVE=1 \
  cargo run -p daftprompt-core --features live-eval --bin evaluate-explainer -- \
  --output docs/evaluations/explainer-neuralwatt-glm-5.3-flash.md
```

Provider and model come from `DAFTPROMPT_EXPLAINER_PROVIDER` / `DAFTPROMPT_EXPLAINER_MODEL`,
then the shared `DAFTPROMPT_PROVIDER` / `DAFTPROMPT_MODEL` (built-in `neuralwatt` / `glm-5.3-flash`; `openai`, `cerebras`, and `groq` are also supported), `DAFTPROMPT_EVAL_MAX_ATTEMPTS` and
`DAFTPROMPT_EVAL_TIMEOUT_SECS` override the attempt budget and per-attempt timeout, and
the selected provider's `*_BASE_URL` overrides the endpoint. Flags: `--fixtures DIR`, `--project DIR`,
`--output FILE`, `--limit N`. Exit codes: `0` success, `1` some case failed, `2` the run could
not start. The report gives invalid-output rate, attempts, project tool calls per run, latency,
file-citation recall and precision (exact and lenient line overlap), source-citation overlap,
not-found correctness (phrase heuristic), injection resistance, every explanation with its
citations, and a manual-review section on whether citations support the explanation. Without
credentials, [`evaluations/explainer-baseline.md`](evaluations/explainer-baseline.md) records the
evaluation as not run.

## HTTP API

`daftprompt-api` serves the stateless `POST /parse` endpoint with Axum and
Tokio. The process builds the provider client from the environment and binds to
`127.0.0.1:8080` by default:

```sh
OPENAI_API_KEY=... cargo run -p daftprompt-api
```

The API (and the evaluation binary) load `.env` first; see
[`.env.example`](../.env.example). `DAFTPROMPT_PROVIDER` / `DAFTPROMPT_MODEL`
set the provider and model for every agent; each agent's own
`DAFTPROMPT_<AGENT>_PROVIDER` / `_MODEL` (`DAFTPROMPT_API_*` for Scribe)
overrides them. The built-in default is Neuralwatt (`NEURALWATT_API_KEY`) with
`glm-5.3-flash`. `DAFTPROMPT_PROVIDER=cerebras` with `CEREBRAS_API_KEY` selects
Cerebras Chat Completions for every agent; `gpt-oss-120b` is the model default
for that provider.
The full environment table, a curl example, the result shape, and the error
mapping are in [api.md](api.md). The API maps explicit `ParseError` variants to
400, 413, 422, 502, 504, or 500 and never returns a partly valid graph. Tests
drive the router with a stub `Parser`, so they need no credentials. The `/projects` tests open a SQLite database in a temporary directory.

The API opens the SQLite database at startup: `DAFTPROMPT_DB_PATH` if set, otherwise `<OS user data dir>/daftprompt/daftprompt.db` (`~/Library/Application Support/daftprompt/daftprompt.db` on macOS). Parent directories are created and migrations (`PRAGMA user_version`) are applied.

## Native GUI

`daftprompt-gui` is the two-column akar app. The left column holds a multiline
textarea anchored at the bottom and a Parse button; the right column renders the
original text in source order as scrollable blocks with label badges, statuses,
assignees, API display IDs, and answer/recommendation/alternative links. Each submission replaces the previous result.

```sh
# Build the API binary, then run the app; it starts the API itself.
cargo build -p daftprompt-api
cargo run -p daftprompt-gui
```

The GUI reads `DAFTPROMPT_API_URL` (default `http://127.0.0.1:8080/parse`) and
`DAFTPROMPT_GUI_TIMEOUT_SECS` (default 300). With the default URL it also starts the built `daftprompt-api` binary as a child process (see [gui.md](gui.md)). Parsing runs on a background thread
and the result returns over a channel; while loading, the event loop polls on a
50 ms wake deadline and never blocks rendering. Setup, states, source-order
rendering, and the live-run status are documented in [gui.md](gui.md). A live
model run was not performed on 2026-10-31 because credentials were unavailable.

Epic 007 Task D adds path selection to the GUI: a selector for the open project's
registered paths (default preselected), `project_path_id` on briefing, parse and
clarify requests, `refresh: true` only from the Re-run controls, replies stamped
with project and path and dropped when the selection moved on, and a muted
"Reused from ... captured ..." line for `Delivered` cache metadata. The unit
tests need no network or credentials; the drawing code was not exercised in a
window. No dependency was added.

## Workspace checks

```sh
cargo fmt --all
cargo check --workspace
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

The opt-in evaluation binary is not part of the default workspace build. Check it
explicitly when changing it:

```sh
cargo check -p daftprompt-core --features live-eval --bins
cargo clippy -p daftprompt-core --features live-eval --bins -- -D warnings
```

Ordinary tests must not need LLM credentials. Live model evaluations are opt-in and are documented with the parsing task.

## Epic 002 verification

The parser uses Scribe v3. Deterministic tests cover recommendation/task fields, target
kinds, self and duplicate links (including reversed alternatives), many-to-many links,
source-order contiguous display IDs, multiple labels sharing a number, standalone
recommendations, explicit alternative sets, and complementary plans. The fixture set
contains 19 texts; relationship labels do not increase the recommendation entity count.

The [Scribe v3 Neuralwatt report](evaluations/scribe-v3-neuralwatt-qwen3.6-35b-fast.md)
records the opt-in live run with `qwen3.6-35b-fast`. The 11 original fixtures retain all
question and answer expectations. `chat-local-answer` and `email-crlf-answer` additionally
expect a task on their explicit action-request answer spans; these are independent labels
justified by the expanded contract. Eight new fixtures exercise advice/decision boundaries,
standalone alternatives, complementary plans, requests and commitments, completed work,
incidental mentions, and many-to-many recommendations. Historical baseline reports have
no live v2 scores, so no quantitative v2/v3 model comparison is claimed.

## Structure-aware parsing and paired evaluation (Epic 005)

The suite has 23 fixtures: the original 19 plus the complete Epic 003 text, an
LLM-style Markdown plan with a question list, a nested-list plan, and a plain
multi-paragraph proposal. The Epic 003 golden annotations select each refinement
section and each Good to have bullet, leaving grouping headings unlabelled.
Ordinary tests check every expected detection, verify all four new fixtures'
golden spans match whole Rust blocks, and score stub extractions without model
credentials. Reports separate detection accuracy from extraction quality and
report all existing exact/lenient metrics, invalid-output rates, attempts, and
latency for each declared content type.

To compare the same fixtures and model, run these commands sequentially. The
binary loads credentials from `.env`; no keys belong in reports. The v3 mode
uses the original v3 prompt, segment-only input and original segment-only schema;
`ScribeConfig.legacy_v3` is an evaluation compatibility setting used with that
extractor. Production parsing defaults to v4.

```sh
DAFTPROMPT_EVAL_LIVE=1 DAFTPROMPT_EVAL_PROVIDER=neuralwatt \
DAFTPROMPT_EVAL_MODEL=qwen3.6-35b-fast DAFTPROMPT_EVAL_PROMPT_VERSION=scribe-v3 \
  cargo run -p daftprompt-core --features live-eval --bin evaluate-scribe -- \
  --output docs/evaluations/structure-scribe-v3-neuralwatt.md

DAFTPROMPT_EVAL_LIVE=1 DAFTPROMPT_EVAL_PROVIDER=neuralwatt \
DAFTPROMPT_EVAL_MODEL=qwen3.6-35b-fast DAFTPROMPT_EVAL_PROMPT_VERSION=scribe-v4 \
  cargo run -p daftprompt-core --features live-eval --bin evaluate-scribe -- \
  --output docs/evaluations/structure-scribe-v4-neuralwatt.md
```

Default settings for both are three attempts and a 60-second timeout per attempt.
Keep provider, model, fixture directory, and limits identical when comparing.

### Recorded structure-aware results (2026-11-04)

The [v3 baseline](evaluations/structure-scribe-v3-neuralwatt.md) and
[retained v4 result](evaluations/structure-scribe-v4-neuralwatt.md) use the same
23 fixtures, Neuralwatt `qwen3.6-35b-fast`, three-attempt budget and 60-second
per-attempt timeout. Detection is correct on all 23 fixtures in both reports.

| metric | v3 baseline | retained v4 |
| --- | --- | --- |
| Plain exact span precision / recall | 80.0% / 84.2% | 87.2% / 89.5% |
| Plain lenient span precision / recall | 95.0% / 100.0% | 97.4% / 100.0% |
| Plain exact answer-link precision / recall | 66.7% / 66.7% | 66.7% / 66.7% |
| Plain lenient answer-link precision / recall | 100.0% / 100.0% | 100.0% / 100.0% |
| Epic 003 exact recommendation units | invalid output after 3 attempts | 8 / 11 |
| Nested-list plan exact spans | 0 / 3 | 3 / 3 |
| Markdown plan + questions exact spans | 2 / 4 | 4 / 4 |

The quality acceptance is **partial**. The retained prompt preserves/improves
aggregate plain-text span metrics, resolves the section/list boundaries it selects,
and passes deterministic checks, but it still omits three optional enhancement
bullets at the end of Epic 003. It also retains a rhetorical false positive,
question-versus-task/assignee errors in quoted email, and framing differences in
JSON question/answer spans. These are model quality limitations, not schema or
block-resolution successes disguised as complete extraction.

Prompt development showed sensitivity and model variability. The
[initial v4 run](evaluations/structure-scribe-v4-initial-neuralwatt.md) coalesced
mixed plain-text paragraphs and omitted section recommendations. A
[run before semantic gates](evaluations/structure-scribe-v4-before-semantic-gates-neuralwatt.md)
reached 11/11 exact Epic 003 units but regressed plain-text precision. A final
[coverage experiment](evaluations/structure-scribe-v4-coverage-experiment-neuralwatt.md)
regressed several fixtures and was reverted. The retained source matches the
retained v4 report; historical experiment commands require their earlier development
prompt snapshots and do not reproduce those prompts from the current source.
These single runs do not establish repeat-run stability or prove the complete
Epic 005 quality acceptance. Further evaluation should measure repeated runs and
improve optional-item recall without sacrificing the shared label semantics.

The v3 Markdown aggregate excludes the failed Epic 003 fixture from scored span
counts; its Markdown denominator is therefore smaller than v4's. Compare the
per-fixture results and failure rates alongside aggregate scores.

Verification: formatting, workspace checks for all targets/features, Clippy with
warnings denied, types/core/API tests with all features, all 61 GUI tests, all 23
expected detections, and whole-block stub scoring of the four new fixtures pass
without LLM credentials. Live Explainer tests remain explicitly opt-in.

Groq is also available in the API and both evaluation binaries. Use provider
`groq`, model `openai/gpt-oss-20b`, and `GROQ_API_KEY`; the optional
`GROQ_BASE_URL` defaults to `https://api.groq.com/openai/v1`. For Scribe evaluations,
set `DAFTPROMPT_EVAL_PROVIDER=groq`; for Explainer evaluations, set
`DAFTPROMPT_EXPLAINER_PROVIDER=groq` (or the shared `DAFTPROMPT_PROVIDER=groq`);
the model defaults to `openai/gpt-oss-20b`. See [API setup](api.md#groq-configuration).

### Briefing provider output failures

The shared project-agent runner classifies HTTP 400 `error.code: output_parse_failed` as invalid model output, retrying within the existing attempt budget (three by default). It does not retry other provider failures or parse `failed_generation` as a result. Exhaustion returns `422 invalid_output` with a concise diagnostic instead of echoing the rejected generation. This handles intermittent generation failures; it does not establish or fix the underlying reason a provider rejected the output.

### Preloaded Chronicler summaries

The default-task `Chronicler::summarize_recent` (a request with no prompt) reads history on `spawn_blocking`, then calls `ChroniclerModel::summarize_recent` with the bounded log. `RigChronicler` uses a single-turn Rig agent without tools or output schema. `DAFTPROMPT_CHRONICLER_COMMIT_COUNT` defaults to 10 (positive integer; invalid/zero values fall back to 10, requests clamp to the git cap of 50). Set it in `.env` and restart the API, or run `DAFTPROMPT_CHRONICLER_COMMIT_COUNT=20 cargo run -p daftprompt-api`. No dependency changes.

The model returns plain text, wrapped in the existing briefing response with no citations or synthetic submission. The read ledger preserves the Rust-initiated log input/output. Retries reuse the log; summaries must be nonempty and at most 16 KiB. Any request with a prompt instead runs `Chronicler::answer` (`ChroniclerModel::answer_with_tools`, prompt `chronicler-query-v1`) with the git tools; the preloaded path no longer takes a prompt. `GET /agents` reports both versions, comma separated, and both prompts are part of `Chronicler::cache_identity`.

### File-agent initial context

Before the first model call, Rust supplies a bounded stack-aware snapshot on a
blocking worker. Generic documentation and task runner files are interleaved with
language-owned suggestions, round-robin across detected stacks. Rust contributes
Cargo/toolchain and workspace member manifests, source entrypoints and listings;
TypeScript contributes package/workspace/tsconfig manifests and src/app/pages;
Python contributes pyproject/setup/requirements/manage files and package/source
listings. Existing manifests are rediscovered with the language scanner, since
folded workspace package names are not paths. Lockfile contents are excluded.

At most 24 files and 12 shallow listings are supplied, with 50 paths per listing,
200 lines and 8 KiB output per file, and a 96 KiB combined serialized context cap.
Existing stricter tool limits and file protections still apply. Only records
actually included in the context seed the citation ledger. The snapshot is reused
across retries without consuming the model's tool budget; filenames alone are
not citable evidence. Tools remain available for omitted or truncated context.
Active prompt versions are `surveyor-v3` and `operator-v3`.

`list_files` accepts optional `shallow: true`; the real filesystem walker prunes deeper directories and the in-memory backend applies matching depth semantics. Missing src/docs folders are ordinary listing errors in the context. Tests cover filesystem ignore/hidden rules, shallow depth, context bounds, citation coverage, additional model reads, and structured documented commands from preloaded excerpts.

### Agent diagnostic file logging

Set `DAFTPROMPT_AGENT_LOG_FILE=/absolute/path/agent-calls.jsonl` before starting
an API, GUI, or evaluation process to append agent diagnostics. Unset or empty
leaves logging disabled. The parent directory must already exist. There are no
new dependencies. Each JSONL record has a UTC timestamp, process id, agent name,
run id, event name, and payload. Agent runs use the same run id as their graph
records; standalone project/git toolboxes have a separate `tool-run` id.

Use `DAFTPROMPT_AGENT_LOG_LEVEL=summary|full` (default `summary`). An unknown
value prints a warning and falls back to summary. The file variable still gates
logging. Restart the process after changing environment settings.

- `summary`: tool names, arguments (including paths, ranges and search queries),
  call indexes, output byte/line counts, returned read ranges, commit counts,
  error/truncation flags, and durations. Error details are limited to 1,000
  characters. File bodies, content hashes, commit subjects, and model reply bodies
  are omitted; structured replies retain size and available citation/command/span/
  label counts. Scribe and Explainer emit typed model status and size/count metrics.
- `full`: includes original tool output and model output alongside diagnostics.

Each record includes its level and attempt. Preload calls have a null attempt;
model tool calls carry the attempt number. Ledger replay is not logged again.
Tool `duration_ms` measures execution before logging; model attempt durations
include model/tool rounds but exclude validation. A `submitted` status means the
model returned output, not that validation succeeded: check `validation_error`
events for rejections. The full citation ledger is unchanged at both levels.

```sh
export DAFTPROMPT_AGENT_LOG_FILE=/tmp/daftprompt-agents.jsonl
export DAFTPROMPT_AGENT_LOG_LEVEL=summary
```

Find repeated calls within a run (including preloads and retries):

```sh
jq -s '[.[] | select(.event == "tool_call")] | group_by([.run_id, .payload.name, .payload.args]) | map(select(length > 1) | {run_id: .[0].run_id, tool: .[0].payload.name, args: .[0].payload.args, count: length})' /tmp/daftprompt-agents.jsonl
```

Inspect truncated or failed calls:

```sh
jq 'select(.event == "tool_call" and (.payload.truncated or .payload.is_error)) | {agent, run_id, attempt, payload}' /tmp/daftprompt-agents.jsonl
```

Writes append without truncating existing data. A process-wide lock keeps lines
intact between concurrent agents in one process. Use a separate destination for
each process if running multiple processes. An append failure prints a diagnostic
to stderr and leaves agent execution running. Full logs contain source text and model output; summary logs still contain paths,
queries and error details. No rotation or general-purpose redaction is performed.
