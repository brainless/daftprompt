# Project-grounded Scribe evaluation: neuralwatt / deepseek-v4.1-flash-speed

**Status:** live run completed: 8 fixture(s), each parsed without and with context.

- Generated at: `2026-12-04T12:15:34Z`
- Provider / model: `neuralwatt` / `deepseek-v4.1-flash-speed`
- Prompt version: `scribe-v4+plain-v1` (without context) / `scribe-v4+plain-v1+context-v1` (with context)
- Attempt budget: 3 total attempt(s), 180.0s per attempt
- Fixtures: `crates/daftprompt-core/fixtures/project-grounded`

## Fixture inventory

- 8 fixture(s), 11 expected span(s): 7 question, 1 recommendation, 3 task label(s), 0 answer link(s), 0 explicit assignee(s)
- Fixed context entry: Chronicler, 2019 summary byte(s), commit `f7d99b4ac4746e9f20f7995ad138ae890982388b`
- Fixed context entry: Surveyor, 2335 summary byte(s), commit `f7d99b4ac4746e9f20f7995ad138ae890982388b`

Expected labels follow the fixture annotation rules of the Scribe evaluation (exact and lenient span matching, one-to-one greedy matching); see the Scribe evaluation section of `docs/development.md`. A *missed* label is an expected label with no matching prediction and a *false* label is a predicted label matching no expected label, both under lenient span matching. Label, span and assignee counts cover parsed fixtures only; failed parses are counted separately.

## Comparison

| metric | without context | with context |
| --- | ---: | ---: |
| fixtures parsed | 8 of 8 | 8 of 8 |
| invalid outputs | 0 | 0 |
| other parse failures | 0 | 0 |
| expected labels | 11 | 11 |
| missed labels (lenient) | 1 | 1 |
| false labels (lenient) | 4 | 4 |
| labels exact P/R | 64% / 82% | 64% / 82% |
| labels lenient P/R | 71% / 91% | 71% / 91% |
| spans exact P/R | 71% / 91% | 71% / 91% |
| spans lenient P/R | 79% / 100% | 79% / 100% |
| assignees matched / expected / predicted | 0 / 0 / 0 | 0 / 0 / 0 |
| quality issues listed | 9 | 9 |
| mean latency per fixture (ms) | 3038.3 | 2747.4 |
| user message bytes, total | 1626 | 46378 |

## Findings

- The model produced the same labels with and without context on every fixture. Context added about 5.6 KB of user-message input per fixture (mostly the ~4.3 KB of briefing text plus the reference instructions) and did not slow parsing.
- The fixtures name project concepts but can be labelled correctly without knowing them, so this run shows no regression rather than a gain. Measuring a benefit needs text whose labels depend on project knowledge.
- All errors appear in both arms and are annotation disagreements: an unlabelled "should" statement read as a recommendation (`parse-endpoint-context`, `operator-setup-commands`), "should @mira own the check?" split out of a longer question, and a task expected where the model chose a recommendation (`scribe-take-project-id`). Expectations are unchanged so later runs stay comparable.

## Per fixture

| fixture | parse w/o → with | missed w/o → with | false w/o → with | spans lenient P/R w/o → with | latency ms w/o → with | message bytes w/o → with |
| --- | --- | ---: | ---: | --- | --- | --- |
| `crate-boundaries` | ok → ok | 0 → 0 | 0 → 0 | 100% / 100% → 100% / 100% | 7461.6 → 2953.9 | 227 → 5821 |
| `explainer-clarification-reply` | ok → ok | 0 → 0 | 0 → 0 | 100% / 100% → 100% / 100% | 1222.6 → 1666.1 | 227 → 5821 |
| `operator-setup-commands` | ok → ok | 0 → 0 | 2 → 2 | 33% / 100% → 33% / 100% | 4190.5 → 7882.9 | 178 → 5772 |
| `parse-endpoint-context` | ok → ok | 0 → 0 | 1 → 1 | 50% / 100% → 50% / 100% | 2606.3 → 2680.0 | 170 → 5764 |
| `provider-config` | ok → ok | 0 → 0 | 0 → 0 | 100% / 100% → 100% / 100% | 2527.6 → 1569.7 | 199 → 5793 |
| `scribe-take-project-id` | ok → ok | 1 → 1 | 1 → 1 | 100% / 100% → 100% / 100% | 2084.3 → 2206.4 | 154 → 5748 |
| `status-no-labels` | ok → ok | 0 → 0 | 0 → 0 | n/a / n/a → n/a / n/a | 2689.7 → 859.8 | 245 → 5839 |
| `storage-future` | ok → ok | 0 → 0 | 0 → 0 | 100% / 100% → 100% / 100% | 1523.5 → 2160.3 | 226 → 5820 |

## Differences and failures

- `operator-setup-commands` (without context): ApproximateSpan: expected span "e1" [65..155] "Can the GUI footer show whether a command has already run, a…" matched leniently to predicted span [65..122] "Can the GUI footer show whether a command has already run" (IoU 0.63) but not exactly
- `operator-setup-commands` (without context): UnexpectedSpan: predicted span [0..64] "The Operator should only suggest setup commands, never run t…" matched no expected span
- `operator-setup-commands` (without context): UnexpectedSpan: predicted span [128..155] "should @mira own the check?" matched no expected span
- `operator-setup-commands` (without context): UnexpectedLabel: predicted recommendation label on predicted span [0..64] "The Operator should only suggest setup commands, never run t…", but the span was not matched
- `operator-setup-commands` (without context): UnexpectedLabel: predicted question label on predicted span [128..155] "should @mira own the check?", but the span was not matched
- `operator-setup-commands` (with context): ApproximateSpan: expected span "e1" [65..155] "Can the GUI footer show whether a command has already run, a…" matched leniently to predicted span [65..122] "Can the GUI footer show whether a command has already run" (IoU 0.63) but not exactly
- `operator-setup-commands` (with context): UnexpectedSpan: predicted span [0..64] "The Operator should only suggest setup commands, never run t…" matched no expected span
- `operator-setup-commands` (with context): UnexpectedSpan: predicted span [128..155] "should @mira own the check?" matched no expected span
- `operator-setup-commands` (with context): UnexpectedLabel: predicted recommendation label on predicted span [0..64] "The Operator should only suggest setup commands, never run t…", but the span was not matched
- `operator-setup-commands` (with context): UnexpectedLabel: predicted question label on predicted span [128..155] "should @mira own the check?", but the span was not matched
- `parse-endpoint-context` (without context): UnexpectedSpan: predicted span [0..94] "POST /parse should load the latest Chronicler and Surveyor b…" matched no expected span
- `parse-endpoint-context` (without context): UnexpectedLabel: predicted recommendation label on predicted span [0..94] "POST /parse should load the latest Chronicler and Surveyor b…", but the span was not matched
- `parse-endpoint-context` (with context): UnexpectedSpan: predicted span [0..94] "POST /parse should load the latest Chronicler and Surveyor b…" matched no expected span
- `parse-endpoint-context` (with context): UnexpectedLabel: predicted recommendation label on predicted span [0..94] "POST /parse should load the latest Chronicler and Surveyor b…", but the span was not matched
- `scribe-take-project-id` (without context): MissedLabel: expected task label on expected span "e1" [0..67] "Change Scribe to take project ID as argument like the other …" but it was not predicted
- `scribe-take-project-id` (without context): UnexpectedLabel: predicted recommendation label on predicted span [0..67] "Change Scribe to take project ID as argument like the other …" but none was expected
- `scribe-take-project-id` (with context): MissedLabel: expected task label on expected span "e1" [0..67] "Change Scribe to take project ID as argument like the other …" but it was not predicted
- `scribe-take-project-id` (with context): UnexpectedLabel: predicted recommendation label on predicted span [0..67] "Change Scribe to take project ID as argument like the other …" but none was expected

## Reproduce

```sh
DAFTPROMPT_EVAL_LIVE=1 DAFTPROMPT_EVAL_PROVIDER=neuralwatt DAFTPROMPT_EVAL_MODEL=deepseek-v4.1-flash-speed \
  cargo run -p daftprompt-core --features live-eval --bin evaluate-scribe -- \
  --project-grounded --output docs/evaluations/project-grounded-<provider>-<model>.md
```

