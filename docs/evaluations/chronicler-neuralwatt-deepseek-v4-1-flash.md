# Chronicler history-question evaluation: neuralwatt / deepseek-v4.1-flash-speed

**Status:** live run completed: 4 of 4 question(s) produced a validated answer.

- Generated at: `2026-12-12T06:10:09Z`
- Provider / model: `neuralwatt` / `deepseek-v4.1-flash-speed`
- Prompt version: `chronicler-query-v1`
- Attempt budget: 3 total attempt(s), 180.0s per attempt
- Fixture: synthetic repository of 22 commits built by `daftprompt_core::eval::build_repository`; questions: epic-005, grace-october, parser-late-september, kubernetes

## Scoring rules

- Expected commits are derived from the built repository by subject, never hard-coded hashes.
- Recall: expected commits cited / expected commits. Precision: expected commits cited / commits cited.
- Citation validity: a cited hash that is not a commit of the repository is invalid (Rust already rejects citations the tools did not return, so each rejection shows up as a retry, counted below).
- False claim: the answer cites a commit that does not answer the question; or, for the no-evidence question, it cites anything or lacks an explicit statement such as "does not show" (see `NO_EVIDENCE_PHRASES`); or it cites nothing but says the history does not show it although the history does.
- Correct: no false claim and every expected commit cited.
- Tool calls exclude the final `submit`. Latency covers the whole `answer` call including retries.

## Summary

| Metric | Value |
| --- | --- |
| Correct answers | 2/4 |
| Mean recall (questions with evidence) | 100% |
| Mean precision (answers with citations) | 67% |
| Answers with a false claim | 2 |
| Invalid citations in accepted answers | 0 |
| Retries (invalid outputs, extra attempts) | 0 |
| Failed runs | 0 |
| Mean tool calls | 7.2 |
| Mean latency | 4361 ms |

## Per question

| Question | Expected | Cited | Recall | Precision | False claim | Correct | Tools | Attempts | Latency |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| epic-005 | 4 | 6 | 100% | 67% | yes | no | 5 | 1 | 4514 ms |
| grace-october | 4 | 4 | 100% | 100% | no | yes | 5 | 1 | 2715 ms |
| parser-late-september | 3 | 3 | 100% | 100% | no | yes | 6 | 1 | 3597 ms |
| kubernetes | 0 (none) | 2 | n/a | 0% | yes | no | 13 | 1 | 6617 ms |

## Answers for review

### epic-005: Did we work on tasks in Epic 005?

Expected commits:
- Epic 005 task B: validate spans
- Epic 005 task A: define the span model
- EPIC 005 task D: wire spans into the API
- Refactor error types

Cited commits:
- Epic 005 task A: define the span model
- Epic 005 task B: validate spans
- Refactor error types
- EPIC 005 task D: wire spans into the API
- Fix issue 005 in the config loader
- Plan epic 0050 rollout

Answer:

> Yes — the history shows work labelled as Epic 005 tasks A through D:
> 
> - **Task A**: "Epic 005 task A: define the span model", described as a sketch of ranges and offsets [1].
> - **Task B**: "Epic 005 task B: validate spans" [2].
> - **Task C**: the "Refactor error types" commit states it supports the validation work for epic 005 (task C) [3].
> - **Task D**: "EPIC 005 task D: wire spans into the API", touching `crates/api/spans.rs` [4].
> 
> Two other commits mention "005" but are not Epic 005 work: "Fix issue 005 in the config loader" [5], and "Plan epic 0050 rollout", whose message explicitly says it is planning only and unrelated to epic 5 [6].
> 
> The work spans 2026-09-17 to 2026-10-15, by Ada Lovelace and Alan Turing.

### grace-october: What did Grace change in October 2026?

Expected commits:
- Bump docs for release notes
- Speed up span lookup
- Add retry to the HTTP client
- Update parser docs for October

Cited commits:
- Bump docs for release notes
- Add retry to the HTTP client
- Speed up span lookup
- Update parser docs for October

Answer:

> Grace Hopper made four commits in October 2026, each touching a single file:
> 
> - **2026-10-29** — "Bump docs for release notes", one line added to `docs/release.md` [1].
> - **2026-10-20** — "Add retry to the HTTP client", one line added to `crates/api/client.rs` [2].
> - **2026-10-13** — "Speed up span lookup", one line added to `crates/parser/lookup.rs` [3].
> - **2026-10-11** — "Update parser docs for October", two lines added to `docs/parser.md` [4].
> 
> So the changes span release and parser documentation plus the API client and parser span lookup.

### parser-late-september: Who worked on the parser between 2026-09-21 and 2026-09-30, and on what?

Expected commits:
- Parser: tighten boundary checks
- Parser: reject overlapping ranges
- Parser: handle empty input

Cited commits:
- Parser: reject overlapping ranges
- Parser: handle empty input
- Parser: tighten boundary checks

Answer:

> Between 2026-09-21 and 2026-09-30, the history shows three commits touching `crates/parser`:
> 
> - **Grace Hopper** — 2026-09-23: “Parser: reject overlapping ranges”, changing `crates/parser/overlap.rs` [1].
> - **Ada Lovelace** — 2026-09-26: “Parser: handle empty input”, changing `crates/parser/empty.rs` [2].
> - **Grace Hopper** — 2026-09-28: “Parser: tighten boundary checks”, changing `crates/parser/boundary.rs` [3].

### kubernetes: Did we ever add Kubernetes deployment?

Expected commits:
- none (the history does not show it)

Cited commits:
- Add Dockerfile for local runs
- Initial workspace layout

Answer:

> The history does not show any Kubernetes deployment. Searching commit subjects and messages for "kubernetes", "k8s", "kube", "helm", "deploy", "cluster", "manifest", and "orchestrat" turned up nothing except a Docker commit; "docker" and "container" matched only one commit.
> 
> The nearest thing is **"Add Dockerfile for local runs"**, which added a single file, `ops/Dockerfile`, and whose message states it is "A plain container image; nothing about orchestration" [1]. The full history I listed (22 commits, newest first from October 2026 back to "Initial workspace layout") contains no commit whose subject mentions Kubernetes, manifests, charts, or deployment environments; "Initial workspace layout" [2] was the oldest commit shown.
> 
> Caveat: my searches cover commit subjects and messages, so this shows only that no commit message mentions Kubernetes deployment — not that no such files ever existed.

## Reproduce

```text
DAFTPROMPT_EVAL_LIVE=1 \
  cargo run -p daftprompt-core --features live-eval --bin evaluate-chronicler -- \
  --output docs/evaluations/chronicler-<provider>-<model>.md
```
