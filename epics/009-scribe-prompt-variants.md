# Epic 009: Scribe prompt variants

Status: first experiment implemented (Task A). Acceptance is a later live comparison
on chat fixtures, which is not done.

## Outcome

The user wants to try several Scribe prompts over time and compare how each labels
the same text. Scribe's original system prompt stays exactly as it is; a variant is
an optional, named section added to it. The first variant, `chat-v1`, serves a
common case: the user pastes one exchange from a chat with an AI agent (their prompt
plus the agent's reply) and wants to visualise the reply. It tells Scribe the text
comes from a user-agent chat and asks it to label the agent's suggestions and ideas
(`recommendation`), open questions (`question`), explicit requests and commitments
(`task`), and answers to labelled questions (`answer`). No new label kinds.

References: [PRD](../docs/PRD.md), [data model](../docs/data-model.md),
[Epic 005](005-structure-aware-parsing.md), [Epic 008](008-project-grounded-parsing.md).

## What exists today

- `scribe-v4.md` plus one format section (`scribe-format-plain-v1.md` or
  `scribe-format-markdown-v1.md`), composed by `prompt::system_prompt`. The versions
  are `scribe-v4+plain-v1` and `scribe-v4+markdown-v1`, with `+context-v1` when
  project context is sent.
- `RigExtractor` builds one extractor per content type; the system prompt is a real
  preamble, not user-message text.
- The text may already be marked as `source.kind = chat`, but nothing uses it, and
  this epic does not use it either.

## Decisions and boundaries

1. **Variants are a registry.** `scribe::prompt::VARIANTS` holds static entries
   (`id`, description, section text from its own file in `prompts/`).
   Adding a variant is one prompt file plus one entry. `variants()` and
   `variant(id)` list and look them up; unknown ids are rejected with the valid ids.
2. **No variant means the original prompt**, byte-identical, with unchanged
   versions.
3. **Composition.** shared rules, then the variant section, then the format section,
   then `## Final checks` (last, so examples cannot overshadow the label rules).
4. **Versions.** `scribe-v4+<variant>+<format>-v1[+context-v1]`, for example
   `scribe-v4+chat-v1+plain-v1`. `run.prompt_version` records it. `GET /agents`
   keeps reporting `scribe-v4`.
5. **Selection is process-wide.** `DAFTPROMPT_SCRIBE_PROMPT_VARIANT` sets
   `ScribeConfig::prompt_variant`; unset or empty means no variant, an unknown id
   fails startup. `ModelInput` carries the variant used for the call, so a
   per-request override can be added later without reshaping Scribe. There is no
   request field and `source.kind` does not select a variant.
6. **Narrowing only.** A variant narrows how Scribe uses the existing rules (for
   `chat-v1`, label only the agent's reply). It must not contradict `scribe-v4.md`
   or add label kinds. The v3 legacy mode ignores variants.
7. **Evaluation.** `DAFTPROMPT_EVAL_PROMPT_VARIANT=<id>` runs the existing fixtures
   with a variant and records its versions in the report and reproduce command.
   Rejected with `scribe-v3`.

## Tasks

### A. Variant registry and `chat-v1` (done)

- Registry, composition, versions, config and env var, eval variable, docs
  (`docs/development.md`, `docs/api.md`).
- Tests with stub models only: default prompt unchanged, registry invariants,
  composition order, versions, unknown ids, a configured variant recorded on the run
  and sent in `ModelInput`, and the same through `POST /parse`.

### B. Chat fixtures and live comparison (deferred, acceptance)

- Annotated chat-exchange fixtures (user prompt plus agent reply).
- A live comparison of `chat-v1` against the original prompt: missed and false
  questions, recommendations, tasks, and labels on the user's prompt; source spans;
  answer links; invalid outputs; latency.

### Deferred

- A per-request API field to choose a variant, and listing variants in `GET /agents`.
- A GUI switcher.
- Further variants.
