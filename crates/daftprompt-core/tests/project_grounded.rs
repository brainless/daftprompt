//! Credential-free tests for the Epic 008 project-grounded evaluation: the
//! fixtures and fixed context load and validate, and the with/without
//! comparison and its scoring work with stub models. The live comparison is
//! `evaluate-scribe --project-grounded` (see docs/development.md).

use std::sync::Mutex;

use daftprompt_core::eval::{
    Fixture, GroundedReport, RunMetadata, default_grounded_dir, input_bytes, load_grounded,
    now_timestamp, run_comparison, totals, validate_context,
};
use daftprompt_core::scribe::prompt::user_message;
use daftprompt_core::{
    BoxFuture, ContextLimits, ExtractionModel, ModelError, ModelInput, PROMPT_VERSION, Scribe,
    ScribeConfig, segments,
};
use daftprompt_types::{
    AnnotationKind, ContextAgent, ExtractedAnnotation, ExtractedSpan, Extraction, ProjectContext,
};

fn expected_extraction(fixture: &Fixture) -> Extraction {
    let lines = segments(&fixture.text);
    let segment_at = |byte: usize| {
        lines
            .iter()
            .find(|segment| segment.start_byte <= byte && byte <= segment.end_byte)
            .map(|segment| segment.number)
            .expect("byte offset belongs to a segment")
    };
    let mut spans = Vec::new();
    let mut annotations = Vec::new();
    for (index, span) in fixture.spans.iter().enumerate() {
        let id = format!("s{}", index + 1);
        spans.push(ExtractedSpan::Segments {
            id: id.clone(),
            start_segment: segment_at(span.start),
            end_segment: segment_at(span.end - 1),
            quote: Some(span.quote.clone()),
        });
        for label in &span.labels {
            annotations.push(ExtractedAnnotation {
                kind: label.kind,
                span: id.clone(),
                questions: Vec::new(),
                alternatives: Vec::new(),
                answers: Vec::new(),
                assignee: label.assignee.clone(),
            });
        }
    }
    Extraction { spans, annotations }
}

/// Answers perfectly from the annotations when the input carries context,
/// otherwise as `without` says; records the message it was sent.
struct ContextAwareStub {
    fixtures: Vec<Fixture>,
    without: Without,
    messages: Mutex<Vec<usize>>,
}

enum Without {
    Nothing,
    Perfect,
}

impl ExtractionModel for ContextAwareStub {
    fn extract(&self, input: ModelInput) -> BoxFuture<'_, Result<Extraction, ModelError>> {
        self.messages
            .lock()
            .unwrap()
            .push(user_message(&input.segments, &input.context).len());
        let answer = if input.context.is_empty() && matches!(self.without, Without::Nothing) {
            Ok(Extraction::default())
        } else {
            // The segments always contain the fixture text; find its fixture.
            let fixture = self
                .fixtures
                .iter()
                .find(|fixture| {
                    fixture
                        .text
                        .lines()
                        .next()
                        .is_some_and(|line| input.segments.contains(line))
                })
                .expect("a fixture matches the input");
            Ok(expected_extraction(fixture))
        };
        Box::pin(std::future::ready(answer))
    }
}

/// Fails with invalid output only when context is present.
struct ContextBreaksStub;

impl ExtractionModel for ContextBreaksStub {
    fn extract(&self, input: ModelInput) -> BoxFuture<'_, Result<Extraction, ModelError>> {
        let answer = if input.context.is_empty() {
            Ok(Extraction::default())
        } else {
            Err(ModelError::Invalid("not an extraction".to_owned()))
        };
        Box::pin(std::future::ready(answer))
    }
}

fn metadata() -> RunMetadata {
    RunMetadata {
        provider: Some("stub".to_owned()),
        model: Some("stub".to_owned()),
        prompt_version: PROMPT_VERSION.to_owned(),
        max_attempts: 1,
        timeout: std::time::Duration::from_secs(5),
        fixtures_path: default_grounded_dir(),
        generated_at: now_timestamp(),
    }
}

#[test]
fn fixtures_and_context_load_and_validate() {
    let set = load_grounded(default_grounded_dir()).expect("project-grounded set loads");
    assert!(set.fixtures.len() >= 7);
    // The loader already checked that every quote equals its byte range, that
    // ranges are on char boundaries, and that labels are in the vocabulary.
    let kinds: Vec<AnnotationKind> = set
        .fixtures
        .iter()
        .flat_map(|fixture| &fixture.spans)
        .flat_map(|span| span.labels.iter().map(|label| label.kind))
        .collect();
    assert!(!kinds.is_empty());
    assert!(kinds.iter().all(|kind| matches!(
        kind,
        AnnotationKind::Question | AnnotationKind::Recommendation | AnnotationKind::Task
    )));
    // At least one fixture is unlabelled, to catch false positives.
    assert!(set.fixtures.iter().any(|fixture| fixture.spans.is_empty()));
    // No fixture invents an assignee; the @mira mention is deliberately not one.
    assert!(
        set.fixtures
            .iter()
            .flat_map(|fixture| &fixture.spans)
            .flat_map(|span| &span.labels)
            .all(|label| label.assignee.is_none())
    );
    let operator = set
        .fixtures
        .iter()
        .find(|fixture| fixture.id == "operator-setup-commands")
        .unwrap();
    assert!(operator.text.contains("@mira"));
    for fixture in &set.fixtures {
        assert_eq!(
            daftprompt_core::text::structure::detect_content_type(&fixture.text),
            fixture.expected_detection,
            "{}",
            fixture.id
        );
    }
    let agents: Vec<ContextAgent> = set
        .context
        .entries
        .iter()
        .map(|entry| entry.agent)
        .collect();
    assert_eq!(agents, [ContextAgent::Chronicler, ContextAgent::Surveyor]);
    validate_context(&set.context, &ContextLimits::default()).unwrap();
}

#[test]
fn context_validation_rejects_cap_breaks_and_bad_entries() {
    let set = load_grounded(default_grounded_dir()).unwrap();
    let limits = ContextLimits::default();
    assert!(validate_context(&ProjectContext::default(), &limits).is_err());

    let tight = ContextLimits {
        max_entry_bytes: 100,
        max_total_bytes: limits.max_total_bytes,
    };
    assert!(
        validate_context(&set.context, &tight)
            .unwrap_err()
            .contains("entry cap")
    );
    let tight_total = ContextLimits {
        max_entry_bytes: limits.max_entry_bytes,
        max_total_bytes: 100,
    };
    assert!(
        validate_context(&set.context, &tight_total)
            .unwrap_err()
            .contains("total")
    );

    let mut duplicate = set.context.clone();
    duplicate.entries[1].agent = duplicate.entries[0].agent;
    assert!(
        validate_context(&duplicate, &limits)
            .unwrap_err()
            .contains("more than once")
    );
    let mut truncated = set.context.clone();
    truncated.entries[0].truncated = true;
    assert!(
        validate_context(&truncated, &limits)
            .unwrap_err()
            .contains("truncated")
    );
    let mut empty = set.context.clone();
    empty.entries[0].summary = " \n".to_owned();
    assert!(
        validate_context(&empty, &limits)
            .unwrap_err()
            .contains("empty")
    );
}

#[tokio::test]
async fn comparison_scores_both_arms_and_measures_input_size() {
    let set = load_grounded(default_grounded_dir()).unwrap();
    let stub = ContextAwareStub {
        fixtures: set.fixtures.clone(),
        without: Without::Nothing,
        messages: Mutex::new(Vec::new()),
    };
    let scribe = Scribe::new(ScribeConfig::new().with_max_attempts(1), stub);
    let runs = run_comparison(&scribe, &set, |_| {}).await;
    assert_eq!(runs.len(), set.fixtures.len());

    let (without, with) = totals(&runs);
    let expected_labels: usize = set
        .fixtures
        .iter()
        .flat_map(|fixture| &fixture.spans)
        .map(|span| span.labels.len())
        .sum();
    assert_eq!(without.parsed, runs.len());
    assert_eq!(without.missed_labels(), expected_labels);
    assert_eq!(without.false_labels(), 0);
    assert_eq!(with.missed_labels(), 0);
    assert_eq!(with.false_labels(), 0);
    assert_eq!(with.span_exact.matched, with.span_exact.expected);
    assert_eq!((without.invalid, with.invalid), (0, 0));
    assert!(with.input_bytes > without.input_bytes);

    // The recorded sizes are the sizes of the messages the model received:
    // the stub saw "without" then "with" for each fixture, in order.
    let seen = scribe.model().messages.lock().unwrap().clone();
    for (index, run) in runs.iter().enumerate() {
        assert_eq!(
            seen[index * 2],
            run.input_bytes_without,
            "{}",
            run.fixture_id
        );
        assert_eq!(
            seen[index * 2 + 1],
            run.input_bytes_with,
            "{}",
            run.fixture_id
        );
        let fixture = &set.fixtures[index];
        assert_eq!(
            run.input_bytes_without,
            input_bytes(fixture, &ProjectContext::default())
        );
        assert_eq!(run.input_bytes_with, input_bytes(fixture, &set.context));
    }

    let mut report = GroundedReport::new(metadata(), set.clone());
    report.runs = runs;
    let text = report.render();
    assert!(text.contains("**Status:** live run completed"));
    assert!(text.contains("| missed labels (lenient) |"));
    assert!(text.contains("| user message bytes, total |"));
    assert!(text.contains("--project-grounded"));
    assert!(text.contains("`scribe-v4+plain-v1+context-v1`"));
}

#[tokio::test]
async fn false_labels_and_invalid_outputs_are_counted_per_arm() {
    let set = load_grounded(default_grounded_dir()).unwrap();

    // Invalid output when (and only when) context is present.
    let scribe = Scribe::new(ScribeConfig::new().with_max_attempts(1), ContextBreaksStub);
    let runs = run_comparison(&scribe, &set, |_| {}).await;
    let (without, with) = totals(&runs);
    assert_eq!((without.invalid, with.invalid), (0, runs.len()));
    assert_eq!(with.parsed, 0);
    assert_eq!(
        with.label_lenient.expected, 0,
        "failed parses add no label counts"
    );
    let mut report = GroundedReport::new(metadata(), set.clone());
    report.runs = runs;
    let text = report.render();
    assert!(text.contains("| invalid outputs | 0 | 8 |"));
    assert!(text.contains("**invalid_output**"));

    // Perfect everywhere: no differences.
    let stub = ContextAwareStub {
        fixtures: set.fixtures.clone(),
        without: Without::Perfect,
        messages: Mutex::new(Vec::new()),
    };
    let scribe = Scribe::new(ScribeConfig::new().with_max_attempts(1), stub);
    let runs = run_comparison(&scribe, &set, |_| {}).await;
    let (without, with) = totals(&runs);
    assert_eq!(without.missed_labels() + with.missed_labels(), 0);
    assert_eq!(without.false_labels() + with.false_labels(), 0);
}

#[test]
fn not_run_report_has_no_scores() {
    let set = load_grounded(default_grounded_dir()).unwrap();
    let mut report = GroundedReport::new(metadata(), set);
    report.not_run = Some("no live run".to_owned());
    let text = report.render();
    assert!(text.contains("live evaluation not run"));
    assert!(!text.contains("## Comparison"));
    assert!(text.contains("evaluate-scribe"));
}

/// Labels the whole first segment as a task only when context is present.
struct ContextAddsTaskStub;

impl ExtractionModel for ContextAddsTaskStub {
    fn extract(&self, input: ModelInput) -> BoxFuture<'_, Result<Extraction, ModelError>> {
        let answer = if input.context.is_empty() {
            Extraction::default()
        } else {
            Extraction {
                spans: vec![ExtractedSpan::Segments {
                    id: "s1".to_owned(),
                    start_segment: 1,
                    end_segment: 1,
                    quote: None,
                }],
                annotations: vec![ExtractedAnnotation {
                    kind: AnnotationKind::Task,
                    span: "s1".to_owned(),
                    questions: Vec::new(),
                    alternatives: Vec::new(),
                    answers: Vec::new(),
                    assignee: None,
                }],
            }
        };
        Box::pin(std::future::ready(Ok(answer)))
    }
}

#[tokio::test]
async fn labels_that_match_nothing_are_false_labels() {
    let set = load_grounded(default_grounded_dir()).unwrap();
    let scribe = Scribe::new(
        ScribeConfig::new().with_max_attempts(1),
        ContextAddsTaskStub,
    );
    let runs = run_comparison(&scribe, &set, |_| {}).await;
    let (without, with) = totals(&runs);
    assert_eq!(without.false_labels(), 0);
    assert!(
        with.false_labels() >= 1,
        "the unlabelled fixture's task is false"
    );
    let unlabelled = runs
        .iter()
        .find(|run| run.fixture_id == "status-no-labels")
        .unwrap();
    assert!(matches!(
        &unlabelled.with.status,
        daftprompt_core::eval::FixtureStatus::Parsed(e) if e.label_lenient.predicted == 1 && e.label_lenient.matched == 0
    ));
}
