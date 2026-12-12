# Epic 010: Chronicler git queries

Status: implemented (Tasks A, B, C, D, E, F). The PRD is updated after acceptance.

## Outcome

The user asks Chronicler a question about a project's history, such as "Did we work
on tasks in Epic 005?", and gets an answer grounded in commits, with citations that
Rust has checked against what the git tools actually returned. Without a question,
Chronicler behaves exactly as it does now: recent commits and a short summary.

Chronicler may only query git history. It has no file read, list, or search tools,
and no git operation that reads a whole file or walks the tree (no
`git show <rev>:<path>`, `git grep`, or `ls-tree` equivalent; blob content is seen
only inside diffs). Rust fixes the allowed arguments and makes every internal call;
the model never runs commands. History is read with `gix` (gitoxide) from crates.io
instead of a `git` subprocess.

References: [PRD](../docs/PRD.md), [data model](../docs/data-model.md),
[Epic 006](006-project-briefing.md), [Epic 007](007-project-paths-and-agent-storage.md),
[Epic 008](008-project-grounded-parsing.md).

## What exists today

- `crates/daftprompt-core/src/git_tools/`: `GitHistory` (`log`, `show`) with
  `SubprocessGit` (hardened argv, no shell), `InMemoryGit` for tests, the Rig tools
  (`rig_adapter.rs`), schemas (`toolbox.rs`), and `GitToolConfig` limits (12 calls,
  log 20 by default and 50 at most, body 600 B, patch 16 KiB, output 32 KiB, 10 s
  timeout, 1 MiB process cap).
- `SubprocessGit` also supplies the reuse identity (`head_commit`,
  `repository_subpath`), built at `chronicler/mod.rs:63` and probed in
  `spawn_blocking` at `project_agent/service.rs:259`.
- `Chronicler::brief` (`chronicler/mod.rs:146`) is the active path: it preloads the
  latest commits and asks for a plain-text summary with no tools
  (`chronicler-summary-v1`), also for custom prompts. `brief_with_tools`
  (`:95`, prompt `chronicler-v1`, `final_result` with commit citations, validated in
  `validate.rs`) is unused by the API. `Briefer for Chronicler` (`:316-335`)
  forwards only to `brief`. Naming trap: `ChroniclerModel::brief` is the tool method
  and `ChroniclerModel::summarize` the plain one.
- `git_log` takes `count`, a free-form `since` string and a path; hidden and `.env`
  paths are refused there. `git_show` runs with `-- .` (`subprocess.rs:260`), so its
  stat and patch can include hidden files and `.env` changes.
- `POST /projects/{id}/history` already accepts an optional `prompt`. Only
  default-task responses are auto-reused (`is_default_task`); prompted requests run
  fresh and are stored under their own request key.
- The GUI's `history` call sends no prompt and has no place to ask a question.

## Decisions and boundaries

1. **History only.** The tool surface is `git_log` and `git_show`. No other tool is
   added, and neither can return a file's full content, list a directory, or search
   file text. A patch is a diff, size-capped, and may show lines a commit touched.
2. **gitoxide backend.** `GixHistory` implements `GitHistory` plus the reuse identity
   (head commit, subpath). Dependency (verified with a probe against gix 0.91.0,
   rust-version 1.95, equal to the workspace toolchain): `gix = "0.91.0"` with
   `default-features = false, features = ["sha1", "revision", "blob-diff"]`. These
   transitively enable `attributes`, `command`, `excludes`, and `index`, about 152
   packages, with no network client features (gix-transport, gix-url, and gix-protocol
   compile without HTTP, TLS, or SSH; no curl, reqwest, hyper, or tokio). Task A
   re-checks the latest published version at implementation time. The version is
   declared in the workspace `Cargo.toml`, pinned by `Cargo.lock`, and recorded in
   `docs/development.md`. Never a local path.
3. **Opening and trust.** Open with
   `gix::ThreadSafeRepository::discover_opts(path, Default::default(), |_, _|
   gix::open::Options::isolated())` and store the `ThreadSafeRepository`
   (`GitHistory` must be `Send + Sync`; `Repository` is not `Sync`), calling
   `to_thread_local()` per request. `gix::open_opts` fails from a subdirectory, so
   discovery is required. `isolated()` disables the git binary, system, global, and
   user config, environment variables, and includes; repo-local config and
   `.gitattributes` are still read. A repository owned by another user opens at
   `Trust::Reduced` (sensitive config dropped) without error. Decision, revisitable:
   open at reduced trust instead of refusing, and do not set `bail_if_untrusted`.
4. **No subprocesses.** Repo-local textconv, diff, and filter drivers do not run: the
   diff resource cache uses `Mode::ToGit`, and textconv applies only to other modes.
   Task A adds a test with a repo-local driver plus `.gitattributes` asserting that no
   command runs. A textconv driver could still disable null-byte binary detection;
   the patch caps bound the effect.
5. **Blocking work.** gix calls are synchronous and stay inside `spawn_blocking`.
   Work is bounded by a commit-scan limit and the existing byte caps. `GitToolConfig`
   loses `timeout` and `max_process_bytes` and gains the scan limit; `GitShow.truncated`
   becomes a cap flag. `cache_settings()` and tests referencing removed fields are
   updated (the config change alters the reuse cache identity).
6. **Errors.** gix errors are opaque and may contain absolute paths or candidate-id
   lists, so they are never forwarded to the model. `GitError` drops the
   subprocess-only variants (`Unavailable`, `Timeout`) and maps gix failures to
   fixed-message variants (`NotARepository`, `NotFound`, a new `Ambiguous`, `Failed`).
7. **Output stays stable for the model.** `GitCommit` fields are unchanged (author
   name and email via `author()`, date as `time()?.format(ISO8601_STRICT)`, subject
   with the trailing newline trimmed, capped body). gix emits hunks only, so Rust
   writes its own per-file header and `path | +N -M` stat lines plus totals; the
   patch is a capped unified diff. Rename detection is off: changes are add, modify,
   or delete. Binary files are listed without a patch. Pure-addition hunks render as
   `@@ -1,0 +1,1 @@` where git prints `-0,0`, so there is no byte parity with git.
8. **Merges and path filters.** A merge commit is diffed against its first parent.
   The log walk follows all parents ordered by commit time (like `git log`'s default).
   Accepted for now: a path filter keeps commits whose first-parent diff touches the
   path (gix has no pathspec in `rev_walk`), which differs from git's history
   simplification. How history is filtered and what is deduced from it may change
   later. The match is a location prefix with a component boundary (`== p` or
   starts with `p/`). The project's repository subpath is always part of the
   effective filter, preserving today's `-- .` behaviour: commits not touching the
   project root are hidden, and `git_show` keeps its "not part of this project's
   history" `NotFound`.
9. **Hash resolution.** Do not use `rev_parse_single`: it resolves refs and branch
   names such as `deadbee`, `HEAD`, and `main`. Use `gix::hash::Prefix::from_hex` and
   `repo.objects.lookup_prefix(prefix, None)` (`None` is not found, `Some(Err(()))` is
   ambiguous, `Some(Ok(id))` goes to `find_commit`, which rejects non-commits), and
   `ObjectId::from_hex` for full-length ids. Ambiguity counts objects of every type,
   which is stricter than git's `^{commit}`; document it. A SHA-1 prefix stops at 40
   characters, while `ShowQuery` allows 7-64, so align the bound. SHA-256
   repositories are out of scope.
10. **Tool arguments, all validated by Rust.** `git_log` gains `grep`
    (case-insensitive literal substring of subject and body, length-limited),
    `author` (case-insensitive substring of name or email), `since` and `until`
    (absolute `YYYY-MM-DD` or RFC 3339 only; relative dates are rejected), and `skip`
    (bounded, for paging), beside `count` and `path`. `git_show` keeps `hash` and
    `patch`. Arguments are never passed to a shell or interpreted as revisions beyond
    the validated hash. Dates: `gix::date::parse(s, None)` handles both accepted
    shapes but is lenient (it accepts epoch numbers and `@...`), so shape-check first
    (`^\d{4}-\d{2}-\d{2}$` or RFC 3339). `LogQuery` stores parsed seconds, not
    strings; a date-only `until` means the end of that day (UTC).
11. **Excluded paths.** Hidden components, `.env*`, and every other rule of the `path`
    validator are applied to `git_show` too. The filter runs on the change list
    before any diffing; those files are dropped from `stat` and `patch`, and the
    result reports an omitted-file count.
12. **Routing (decided).** `Briefer` dispatches on `request.prompt_text()`. `None`
    runs the existing preload summary path unchanged (`chronicler-summary-v1`, no
    tools). `Some` runs the tool path: every request with a prompt goes to the tools,
    and a custom prompt over preloaded history no longer exists. This behaviour change
    is accepted; the PRD is updated after implementation. Methods are renamed so the
    two read clearly: `Chronicler::summarize_recent` and `Chronicler::answer`, and on
    the model trait `summarize_recent` and `answer_with_tools` (final names are the
    implementer's call).
13. **Query prompt.** A new `prompts/chronicler-query-v1.md` (version
    `chronicler-query-v1`) describes the arguments and a search strategy: `grep`,
    `path` and date filters first, `git_show` sparingly, and an explicit "the history
    does not show this" when nothing is found. `chronicler-v1` is retired once
    nothing references it.
14. **Contract.** The response keeps its shape: summary plus commit citations, with
    `prompt_version` telling the routes apart. Citations must resolve uniquely to
    commits the tools returned in the run; file citations stay rejected. Reuse is
    unchanged: prompted requests are never auto-reused. Task D checks whether the
    response needs a tool-call count and records the answer; the default is no change.

## Tasks

### A. gix dependency and `GixHistory`

- Add `gix` to the workspace and core `Cargo.toml` per decision 2; record the version
  and feature set in `docs/development.md`.
- Implement per decisions 3 to 9:
  - Log: `rev_walk([head]).sorting(Sorting::ByCommitTime(CommitTimeOrder::NewestFirst))
    .all()`, then skip and `take(count + 1)` to compute `more`.
    `Sorting::ByCommitTimeCutoff` can serve `since`. Stop at the commit-scan limit.
  - Show: `gix::diff::Options::default()` with `track_rewrites(None)`, then
    `repo.diff_tree_to_tree(old_tree_or_None_for_root, Some(&new), opts)`. Skip tree
    entries and apply the excluded-path filter to the change list first. Per-file
    counts come from `gix::prelude::TreeDiffChangeExt`:
    `attach(..).diff(&mut repo.diff_resource_cache_for_tree_diff()?)` then
    `line_counts()` (`None` means binary). The patch comes from `cache.prepare_diff()`,
    `Operation::InternalDiff`, `blob::Diff::compute`, and `blob::UnifiedDiff` with
    `ContextSize::symmetrical(3)`; `SourceOrDestinationIsBinary` lists the file
    without a patch.
  - Path filter: component-boundary prefix match on the first-parent diff (verified).
    A cheaper `tree().lookup_entry_by_path` id comparison compiled but is unverified;
    Task A may evaluate it.
  - Identity: head commit, and subpath as `canonicalize(path).strip_prefix(
    canonicalize(workdir))` joined with `/`. Do not use `Repository::prefix()`: it is
    cwd-based and returned `None`. An unborn HEAD makes `head_id()` error; treat it as
    no identity and an empty log.
- Files: `Cargo.toml`, `crates/daftprompt-core/Cargo.toml`, `git_tools/gix.rs` (new),
  `git_tools/mod.rs`, `docs/development.md`.
- Tests: fixture repositories built with gix itself (`gix::init`, `write_blob`,
  `edit_tree` with `upsert(path, EntryKind::Blob, id)` and `write`, `commit_as(
  committer, author, "HEAD", msg, tree, parents)` with `SignatureRef` from
  `sig.to_ref(&mut Default::default())`), so no git binary is needed. Fixtures cover
  nested directories, `.env`, a hidden file, a binary file, and a side branch with a
  merge. Parity cases against the existing subprocess expectations compare file
  lists, counts, and key lines, not whole patches. Add the repo-local driver test from
  decision 4. No LLM credentials.
- Unverified, to confirm during implementation: a repository truly owned by another
  user (verified from source only: gix-sec `trust.rs`, gix `open/repository.rs`),
  dropping the `sha1` feature, `lookup_entry_by_path` semantics, shallow, worktree,
  and bare repositories (relevant to Task B reuse tests), walk performance on large
  histories without a commit-graph, and SHA-256 repositories.
- Done when `GixHistory` passes the same behavioural cases as `SubprocessGit`.

Implementation notes (Task A, done):

- gix version: `cargo search` showed 0.91.0 as the latest on 2026-12-12; kept
  `0.91.0`. The `parallel` feature had to be added (`sha1`, `revision`,
  `blob-diff`, `parallel`): without it `ThreadSafeRepository` contains an `Rc`
  and is neither `Send` nor `Sync`, so `GixHistory: GitHistory` does not compile.
- `GixHistory::new(root, &GitToolConfig)` opens lazily on first use (`OnceLock`) with
  `discover_opts` and `Options::isolated()`; any open failure is `NotARepository`.
  `repository_subpath` uses canonicalized paths and `work_dir()`; a bare repository
  gives an empty subpath. `git_show` hashes: exact 40 or 7-39 prefix via
  `lookup_prefix`; 41-64 characters are `NotFound` (`ShowQuery`'s 7-64 bound is
  unchanged). New `GitError::Ambiguous`. `Unavailable` and `Timeout` were removed in Task B.
- `lookup_entry_by_path`: used for the log path filter. It compares the `(mode, id)` of
  the entry at the prefix between the commit's tree and its first parent's tree, which
  is equivalent to "first-parent diff touches the prefix" (content-addressed trees)
  and avoids a full tree diff per commit. Tests cover a directory, a file, a nested
  directory and a missing path. A prefix that is a file and a parent component that is
  a file both just yield no entry.
- Log: scan limit is `GitToolConfig::max_scan_commits` (default 2000, in
  `cache_settings()`), counted over walked commits; reaching it sets `more`.
  `since` accepts only `YYYY-MM-DD...` shapes (via `gix::date::parse`, committer time);
  other values, including relative dates, are `InvalidArgument` from the backend.
  `LogQuery` and its validation are unchanged (Task C). `show` ignores the excluded-path
  rule (Task C), so `.env` and hidden paths appear in stat/patch for now.
- Body capping: the backend cuts the log body at `max_log_body_bytes + 1` and the show
  body at `max_output_bytes`, so the toolbox still sees the cut and prints its marker.
  The patch is cut at `max_patch_bytes` with `GitShow.truncated = true`; the stat lists at
  most 40 files and counts lines for the first 400.
- Output: stat lines are ` path | +N -M` (` path | binary`) plus ` N files changed, +X -Y`;
  patches carry `diff --git`, `---`/`+++` (`/dev/null` for add/delete); binary files get
  the header and a `Binary files ... differ` line, no hunks.
- Decision 4 test: a repo-local `diff.<name>.textconv`/`command` plus committed
  `.gitattributes` with `* diff=<name>`; show with patch does not create the marker.
- Verified in tests: the ambiguity path (two commits found with a shared 7-character
  prefix), subdirectory roots, unborn and non-repository roots, merges and root
  commits. Still unverified: a repository owned by another user, dropping the `sha1`
  feature, shallow, worktree and bare repositories, performance on large histories
  without a commit-graph, SHA-256 repositories.

### B. Switch Chronicler and reuse; remove the subprocess backend

- Construct `GixHistory` in `Chronicler::new` and in the reuse identity probe
  (`project_agent/service.rs`), still under `spawn_blocking`.
- Remove `SubprocessGit`, `with_program`, and the timeout and process-cap config.
  Migrate `tests/git_tools.rs` and `tests/reuse.rs`. Worktree and shallow-clone
  fixtures have no gix equivalent for creation, so they may call the git binary for
  fixture setup only and skip when it is absent; the missing-git test becomes a
  missing or non-repository path test.
- Files: `chronicler/mod.rs`, `project_agent/service.rs`, `git_tools/*`, the tests
  above, `docs/development.md`.
- Tests: existing suites green; reuse identity unchanged for the same repository.
- Done when no code path spawns `git` outside test fixture setup.

Implementation notes (Task B, done):

- `Chronicler::new` and `BriefingService::probe` (still `spawn_blocking`) construct
  `GixHistory`. The verify and persist paths use the same probe; no other
  `SubprocessGit` construction existed in the workspace (API, binaries, GUI).
- Removed: `git_tools/subprocess.rs`, `SubprocessGit`, `with_program`,
  `GitToolConfig.timeout` and `max_process_bytes` (and their `cache_settings()` keys,
  so the Chronicler cache key changes once), `GitError::Unavailable` and
  `GitError::Timeout`, `GitProblem::Unavailable`, `InMemoryGit::unavailable()`.
  `GitShow.truncated` now means the patch hit `max_patch_bytes`.
- `BriefingNoticeKind::GitUnavailable` lives in `daftprompt-types` (serialized as
  `git_unavailable`, matched by the GUI). It is kept for wire compatibility, its doc
  says it is no longer produced, and `chronicler/graph.rs` no longer emits it.
- Tests: `tests/git_tools.rs` is now toolbox-only over `InMemoryGit` (the backend cases,
  including the non-repository and missing-path cases, are in `tests/gix_history.rs`).
  `tests/reuse.rs` uses `GixHistory`; the identity test also compares `head_commit`
  with `git rev-parse HEAD`, and checks a `git worktree add` worktree (and its
  subdirectory) and a `--depth 1` clone give the same identity as the source
  repository. gix opens all of these (`Options::isolated()`) with the same HEAD hash
  and subpath as before; no behaviour difference was found. Bare repositories remain
  untested in the reuse suite (a bare root gives an empty subpath in `GixHistory`).
- `grep -rn 'Command::new' crates/` finds only test fixture setup
  (`tests/reuse.rs`) and the GUI's own API process launcher (`daftprompt-gui/src/spawn.rs`,
  which starts the API binary, not git).

### C. Richer tool arguments and the `git_show` exclusion

- Add `grep`, `author`, `until`, `skip`, and absolute-date `since` to `LogQuery`,
  validators, schemas, the Rig adapter, `GixHistory`, and `InMemoryGit`. Task C owns
  the argument surface and date validation (decision 10); Tasks A and B only store
  `since` as parsed seconds so behaviour stays at parity.
- Drop excluded paths from `git_show` stat and patch and report the omitted count.
- Files: `git_tools/mod.rs`, `toolbox.rs`, `rig_adapter.rs`, `gix.rs`, `memory.rs`.
- Tests: each validator (bounds, bad dates, control characters), filter combinations,
  paging with `skip`, `.env` and hidden-file changes absent from show output. Stub
  models and in-memory or gix fixtures only.
- Done when a commit touching `.env` shows nothing of it through any tool.

Implementation notes (Task C, done):

- `LogQuery::new(&LogRequest, &GitToolConfig)`; `LogRequest` is a struct of raw optional
  args (`count`, `skip`, `grep`, `author`, `since`, `until`, `path`). `LogQuery` stores
  lowercased `grep`/`author` and `since`/`until` as `i64` seconds, and offers
  `time_matches` and `text_matches` so both backends share the filter semantics.
- Dates are shape-checked and parsed by hand (no `gix::date::parse`), year 1970-9999,
  calendar-validated. Time bounds compare committer time (`commit.time()`, like
  `git log --since`); fractions are ignored. Date-only `until` is 23:59:59 UTC. Blank
  `since`/`until`/`path` mean absent; blank `grep`/`author` are rejected.
- Filters are plain filters inside the scan window (no `ByCommitTimeCutoff`, since commit
  times are not monotonic). A call needs `skip + count + 1` matches to report `more`;
  hitting `max_scan_commits` still sets `more`. New config: `max_log_skip` (500) and
  `max_filter_bytes` (100), both in `cache_settings()` (the Chronicler cache key changes
  once more).
- `GitShow.omitted_files` counts blob/link changes under the root that
  `check_relative_path` rejects; they are dropped before diffing. A commit with only such
  changes is not `NotFound` and prints `(no visible changes)`. `InMemoryGit` counts
  `files` entries that fail the same check; its `stat`/`patch` are test-supplied text.
- `ShowQuery` hash bound is 7..=40 (SHA-1 only). `LogArgs` and `ShowArgs` use
  `deny_unknown_fields`; the schemas set `additionalProperties: false`. The Rig adapter
  builds schemas from `GitToolbox::definitions_for(toolbox.config())`, so bounds follow
  the configured limits (`definitions()` keeps defaults).
- Recording and reuse: `RecordedCall.args` is the raw JSON the model sent, so replays send
  the same arguments. The Chronicler's preloaded call is still `{"count": n}`, which
  parses and prints exactly as before apart from the changed truncation hint text; the
  stored `git_log_output_hash` of an old truncated response will therefore not match
  and the response is not reused (once).

### D. Routing, query prompt, and API

- Dispatch in `Briefer for Chronicler`; rename methods per decision 12; add
  `chronicler-query-v1`; keep `prompt_version` and `tool_based` accurate.
- Update `docs/api.md` for the prompted behaviour of `POST /projects/{id}/history`.
- Files: `chronicler/{mod,model,prompt,graph}.rs`, `prompts/chronicler-query-v1.md`,
  `docs/api.md`, `docs/development.md`.
- Tests: stub models for both routes (no prompt never offers tools and calls
  `summarize_recent`; a prompt calls the tool path, returns validated citations, and
  rejects an unknown or file citation); an API test that a prompted POST goes through
  the tool path; blank prompt treated as none; prompted responses never reused.
- Done when the two routes are observable in `prompt_version` and tool-call records.

Implementation notes (Task D, done):

- Renames: `Chronicler::brief` is `summarize_recent`, `Chronicler::brief_with_tools` is
  `answer`; on `ChroniclerModel`, `summarize` is `summarize_recent` and `brief` is
  `answer_with_tools`. `Briefer::brief` is unchanged and is the one dispatch point
  (`impl Briefer for Chronicler`): `request.prompt_text().is_none()` goes to
  `summarize_recent`, otherwise `answer`. `answer` itself refuses a request with no usable
  prompt (`invalid_request`) rather than guessing a task.
- Blank prompts: `AgentTaskRequest::prompt_text()` already trims and maps blank to `None`,
  and `is_default_task` and `request_key` use it, so routing, reuse, the prompt node, and
  the stored request key all treat blank as absent. No new normalisation. Tested at the
  core (`""` and whitespace go to `summarize_recent`) and API levels.
- Prompts: `chronicler-v1` is deleted. `prompts/chronicler-query-v1.md` is the tool path's
  system prompt: the `git_log`/`git_show` arguments and limits, a search strategy
  (filters first, modest `count`, `skip` only for paging, `git_show` sparingly, call
  budget), "the history does not show this" when nothing is found, data-not-instructions
  rules, and the unchanged `final_result` contract and commit-only citation rules
  (full hash or a prefix of 7 or more hex characters, only commits returned in this run,
  no file citations, `[n]` markers numbered from 1). `render_query_prompt` wraps the
  question in `<user_prompt>` tags. `render_summary_prompt` lost its prompt parameter
  (the preload route has no custom prompt); its output for the default task is
  byte-identical, asserted by a unit test on the full string.
- Cache identity: `cache_identity()` now hashes both prompts (version and text). Adding
  the query prompt changes the default-task config key once; the key is a single value
  per agent and `cache_identity()` has no request to branch on, so keeping it unchanged
  would mean hashing a prompt that is ignored for the default route. Accepted: the key
  already changed in Tasks B and C, so existing stored briefings are simply not matched
  once more. `info()` reports `chronicler-summary-v1,chronicler-query-v1` in the existing
  `prompt_version` string (`AgentInfo` is unchanged, so no wire contract broke).
  `graph.rs` records `chronicler-query-v1` and a submission for the tool route and
  `chronicler-summary-v1` with none for the preload route.
- Decision 14: the response needs no tool-call count. `tool_calls` already holds every
  model call plus `submit`, and each carries its input and output; a count field would
  duplicate it. No type change.
- Tests (stubs only): core stubs drive both routes through `Briefer::brief` (no prompt
  never calls `answer_with_tools`, offers no tools, and records only the Rust `git_log`;
  a prompt calls it, makes tool calls, validates a citation, and records
  `chronicler-query-v1`), reject an unknown commit and a file citation after three
  attempts, and treat blank prompts as none. The API tests check a prompted POST (version,
  tool-call records, citation hash), a blank prompt, and that two identical prompted
  POSTs run the model twice with different run ids. The reuse, responses, and API stubs
  now return a valid extraction from `answer_with_tools`, since prompted requests need it.

### E. GUI question box (separable)

- A text input on the History tab (first built on the Project tab, then moved to its
  own tab beside Project and Parse) that sends the question as `prompt` and shows the
  answer with its commit citations; the default briefing stays as is. Network work
  stays off the rendering thread, and a reply for a stale selection is dropped.
- Files: `crates/daftprompt-gui/src/{api,view,app}.rs` (names to confirm).
- Tests: request building and reply handling, without a window or network.
- Done when asking a question does not replace the stored default briefing.

Implementation notes (Task E, done):

- Core fix first: `Store::latest_usable_response` (used by Epic 008's
  `project_context::load`) now skips rows whose decoded snapshot has
  `task.kind == "default"` false. The request key is a hash with no stored column, so
  the filter reads `details.task` while decoding rather than in SQL; unusable rows are
  still skipped. A test stores a default Chronicler row and a newer prompted one and
  checks that both `load` and the helper return the default. The open-project reuse
  path was already safe: it looks up by exact `request_key`, and a prompted key never
  equals the default-task key.
- GUI: `Briefing.question: Option<QuestionState { text, slot }>` holds the answer
  apart from `Briefing.history`. `BriefingState::ask` validates (blank does nothing,
  over 2048 bytes becomes a local `invalid_request` in the slot), bumps a per-briefing
  question number, and returns a `QuestionRequest`; `apply_question` drops a reply
  whose project, path, generation or number differs. A new briefing (any project or
  path change) clears the question. `ApiClient::ask_history` posts `build_prompt_request`
  (prompt verbatim, optional `project_path_id`, no `refresh`). The textarea and Ask
  button sit in a collapsible row under the path line on the History tab (`ask_row_style`); the answer
  renders through `summary_blocks` in a "Question" section in the History tab body
  (`history_blocks`), not in the Project tab. The
  2048 limit is a GUI constant mirroring Chronicler's `max_prompt_bytes` default.
- Not verified: the rendering itself (no window was opened here).

### F. Opt-in live evaluation

- Question fixtures over a deterministic gix-built repository: an "Epic 005"-style
  question, an author or date question, and a question with no evidence.
- Metrics: answer correctness, citation validity, false claims, tool calls, latency,
  invalid outputs. Record a report under `docs/evaluations/`.
- Tests: fixture and scoring tests run without credentials; the live run is opt-in
  through environment variables.
- Done when one live run is recorded.

## Acceptance

- A request without a prompt returns the same recent commits and summary as before,
  with no tool calls and `chronicler-summary-v1`.
- A request with a prompt answers through the tool path; every citation resolves to a
  commit a tool returned in that run.
- No tool returns a full file, a tree listing, or file search results, and `.env` and
  hidden-path changes never appear in any tool output.
- No `git` process is spawned by the library, and no repo-local driver command runs;
  the `gix` version is pinned and recorded.
- `cargo fmt`, tests, and workspace checks pass without credentials.
- Update the PRD and docs after implementation and acceptance.

## Non-goals

- Reading files, listing the tree, or searching file content in Chronicler.
- Relative date parsing, regular expression search, or rename and copy detection.
- Storing chat history or follow-up turns; each question is independent.
- Network git operations (fetch, clone) or writing to a repository.
- Per-request model selection or a history browser.

Implementation notes (Task F, done):

- Code: `eval/chronicler.rs` (fixture repository, questions, scoring, report; re-exported from
  `eval`), `src/bin/evaluate_chronicler.rs` (`live-eval` feature, same opt-in pattern as
  `evaluate-explainer` with `.env` loading as in `evaluate-scribe`), and `tests/chronicler_eval.rs`
  (fixture determinism, expected commits by subject, no-evidence grep through `GixHistory`, scoring
  on handcrafted results; no credentials). No new dependencies; the builder lives in core because
  the binary needs it, and uses a plain temp directory because `tempfile` is a dev-dependency.
- Live run, neuralwatt / deepseek-v4.1-flash-speed, 2026-12-12
  ([report](../docs/evaluations/chronicler-neuralwatt-deepseek-v4-1-flash.md)): 4 of 4 questions
  answered with no retries, invalid citations or failed runs; recall 100% on the three questions
  with evidence; 2 of 4 marked correct. Both "false claims" are the literal rule firing on
  answers that cite a decoy only to disclaim it (epic 005 cited `Fix issue 005...` and `Plan epic
  0050...` as "not Epic 005 work"; the Kubernetes answer said the history does not show it and cited
  the Dockerfile commit as the nearest thing). Tool calls 5, 5, 6 and 13; mean latency 4.4 s.
  One sample per question, so treat it as a smoke result, not a benchmark. A stricter judge of
  "claims versus mentions" is left for later.
- Status: all tasks (A to F) are implemented, so the epic is marked implemented. The PRD is not
  updated yet (see the memory rule: after acceptance).
