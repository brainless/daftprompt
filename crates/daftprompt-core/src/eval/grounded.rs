//! Evaluation of project-grounded parsing (Epic 008 Task D).
//!
//! The fixtures in `fixtures/project-grounded/` are ordinary Scribe fixtures
//! (`cases/*.json`, the same format and validation as `fixtures/scribe/`) plus
//! one fixed [`ProjectContext`] (`context.json`) shared by all of them: a
//! Chronicler-style and a Surveyor-style briefing of this repository. A
//! comparison runs every fixture twice, without and with the context, and
//! reports missed and false labels, span accuracy, invalid outputs, latency and
//! the size of the rendered user message.
//!
//! The driver is generic over the extraction model so ordinary tests exercise
//! it with a stub; only the `evaluate-scribe --project-grounded` binary calls a
//! provider, and only when it is opted in.

use std::collections::HashSet;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use daftprompt_types::{ParseError, ParseRequest, ProjectContext};
use thiserror::Error;

use super::fixtures::{Fixture, FixtureError, load_fixtures};
use super::prediction::Prediction;
use super::report::{FixtureRun, FixtureStatus, Report, RunMetadata};
use super::scoring::{MatchCounts, evaluate};
use crate::project_context::ContextLimits;
use crate::scribe::{ExtractionModel, Scribe, prompt};
use crate::text::structure::structure;

/// Where the project-grounded fixture set lives.
pub fn default_grounded_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/project-grounded")
}

/// The fixtures and the fixed context they are evaluated with.
#[derive(Debug, Clone)]
pub struct GroundedSet {
    pub fixtures: Vec<Fixture>,
    pub context: ProjectContext,
}

/// Why the project-grounded set could not be loaded.
#[derive(Debug, Error)]
pub enum GroundedError {
    #[error(transparent)]
    Fixtures(#[from] FixtureError),
    #[error("could not read the context {path}: {source}")]
    ReadContext {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("could not parse the context {path}: {source}")]
    ParseContext {
        path: PathBuf,
        #[source]
        source: serde_json::Error,
    },
    #[error("invalid context {path}: {detail}")]
    InvalidContext { path: PathBuf, detail: String },
}

/// Load `dir/cases/*.json` and `dir/context.json`, validating both. The
/// context must fit the default [`ContextLimits`], so the evaluation measures
/// what the API would send without truncation.
pub fn load_grounded(dir: impl AsRef<Path>) -> Result<GroundedSet, GroundedError> {
    let dir = dir.as_ref();
    let fixtures = load_fixtures(dir.join("cases"))?;
    let path = dir.join("context.json");
    let content = fs::read_to_string(&path).map_err(|source| GroundedError::ReadContext {
        path: path.clone(),
        source,
    })?;
    let context: ProjectContext =
        serde_json::from_str(&content).map_err(|source| GroundedError::ParseContext {
            path: path.clone(),
            source,
        })?;
    validate_context(&context, &ContextLimits::default())
        .map_err(|detail| GroundedError::InvalidContext { path, detail })?;
    Ok(GroundedSet { fixtures, context })
}

/// Check a fixed evaluation context: non-empty, one entry per agent, summaries
/// non-empty and untruncated, and within `limits`.
pub fn validate_context(context: &ProjectContext, limits: &ContextLimits) -> Result<(), String> {
    if context.is_empty() {
        return Err("the context has no entries".to_owned());
    }
    let mut agents = HashSet::new();
    let mut total = 0usize;
    for entry in &context.entries {
        if !agents.insert(entry.agent) {
            return Err(format!("agent {:?} appears more than once", entry.agent));
        }
        if entry.summary.trim().is_empty() {
            return Err(format!("{:?} summary is empty", entry.agent));
        }
        if entry.truncated {
            return Err(format!("{:?} entry is marked truncated", entry.agent));
        }
        if entry.summary.len() > limits.max_entry_bytes {
            return Err(format!(
                "{:?} summary is {} bytes; the entry cap is {}",
                entry.agent,
                entry.summary.len(),
                limits.max_entry_bytes
            ));
        }
        total += entry.summary.len();
    }
    if total > limits.max_total_bytes {
        return Err(format!(
            "summaries total {total} bytes; the cap is {}",
            limits.max_total_bytes
        ));
    }
    Ok(())
}

/// The byte length of the user message Scribe sends for `fixture`, with
/// `context` (pass an empty context for the without-context message).
pub fn input_bytes(fixture: &Fixture, context: &ProjectContext) -> usize {
    let tree = structure(&fixture.text, fixture.content_type);
    let segments = prompt::render_structure(&fixture.text, &tree);
    prompt::user_message(&segments, context).len()
}

/// Both arms of one fixture.
#[derive(Debug, Clone)]
pub struct GroundedRun {
    pub fixture_id: String,
    pub input_bytes_without: usize,
    pub input_bytes_with: usize,
    pub without: FixtureRun,
    pub with: FixtureRun,
}

/// Parse and score one fixture, optionally with context.
pub async fn run_fixture<M: ExtractionModel + 'static>(
    scribe: &Scribe<M>,
    fixture: &Fixture,
    context: Option<&ProjectContext>,
) -> FixtureRun {
    let mut request = match &fixture.source {
        Some(source) => ParseRequest::with_source(fixture.text.clone(), source.clone()),
        None => ParseRequest::new(fixture.text.clone()),
    };
    request.content_type = Some(fixture.content_type);
    let started = Instant::now();
    let outcome = scribe.parse_in(request, None, context).await;
    let latency_ms = started.elapsed().as_secs_f64() * 1_000.0;
    match outcome {
        Ok(result) => FixtureRun {
            fixture_id: fixture.id.clone(),
            category: fixture.category,
            attempts: Some(result.run.attempts),
            latency_ms,
            status: FixtureStatus::Parsed(Box::new(evaluate(
                fixture,
                &Prediction::from_parse_result(&result),
            ))),
        },
        Err(error) => {
            let attempts = match &error {
                ParseError::InvalidOutput { attempts, .. } => Some(*attempts),
                _ => None,
            };
            FixtureRun {
                fixture_id: fixture.id.clone(),
                category: fixture.category,
                attempts,
                latency_ms,
                status: FixtureStatus::Failed {
                    kind: error.kind().to_owned(),
                    detail: error.to_string(),
                    attempts,
                },
            }
        }
    }
}

/// Run every fixture without, then with, `context`. `progress` is called after
/// each fixture so a binary can print as it goes.
pub async fn run_comparison<M: ExtractionModel + 'static>(
    scribe: &Scribe<M>,
    set: &GroundedSet,
    mut progress: impl FnMut(&GroundedRun),
) -> Vec<GroundedRun> {
    let empty = ProjectContext::default();
    let mut runs = Vec::with_capacity(set.fixtures.len());
    for fixture in &set.fixtures {
        let without = run_fixture(scribe, fixture, None).await;
        let with = run_fixture(scribe, fixture, Some(&set.context)).await;
        let run = GroundedRun {
            fixture_id: fixture.id.clone(),
            input_bytes_without: input_bytes(fixture, &empty),
            input_bytes_with: input_bytes(fixture, &set.context),
            without,
            with,
        };
        progress(&run);
        runs.push(run);
    }
    runs
}

/// Totals for one arm over all fixtures. Label, span and assignee counts cover
/// parsed fixtures only; a failed parse is counted under `failed`/`invalid`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ArmTotals {
    pub fixtures: usize,
    pub parsed: usize,
    pub failed: usize,
    /// Failures with the `invalid_output` kind.
    pub invalid: usize,
    pub span_exact: MatchCounts,
    pub span_lenient: MatchCounts,
    pub label_exact: MatchCounts,
    pub label_lenient: MatchCounts,
    pub answer_lenient: MatchCounts,
    pub assignee_lenient: MatchCounts,
    pub issues: usize,
    pub latency_ms: f64,
    pub input_bytes: usize,
}

impl ArmTotals {
    /// Expected labels the model did not produce (lenient spans).
    pub fn missed_labels(&self) -> usize {
        self.label_lenient.expected - self.label_lenient.matched
    }

    /// Predicted labels that match no expected label (lenient spans).
    pub fn false_labels(&self) -> usize {
        self.label_lenient.predicted - self.label_lenient.matched
    }

    /// Mean latency per fixture in milliseconds.
    pub fn mean_latency_ms(&self) -> f64 {
        if self.fixtures == 0 {
            0.0
        } else {
            self.latency_ms / self.fixtures as f64
        }
    }

    fn add_run(&mut self, run: &FixtureRun, input_bytes: usize) {
        self.fixtures += 1;
        self.latency_ms += run.latency_ms;
        self.input_bytes += input_bytes;
        match &run.status {
            FixtureStatus::Parsed(evaluation) => {
                self.parsed += 1;
                self.span_exact.add(evaluation.span_exact);
                self.span_lenient.add(evaluation.span_lenient);
                self.label_exact.add(evaluation.label_exact);
                self.label_lenient.add(evaluation.label_lenient);
                self.answer_lenient.add(evaluation.answer_lenient);
                self.assignee_lenient.add(evaluation.assignee_lenient);
                self.issues += evaluation.issues.len();
            }
            FixtureStatus::Failed { kind, .. } => {
                self.failed += 1;
                if kind == "invalid_output" {
                    self.invalid += 1;
                }
            }
        }
    }
}

/// Totals for the without-context and with-context arms.
pub fn totals(runs: &[GroundedRun]) -> (ArmTotals, ArmTotals) {
    let (mut without, mut with) = (ArmTotals::default(), ArmTotals::default());
    for run in runs {
        without.add_run(&run.without, run.input_bytes_without);
        with.add_run(&run.with, run.input_bytes_with);
    }
    (without, with)
}

/// The with/without comparison report.
#[derive(Debug, Clone)]
pub struct GroundedReport {
    pub metadata: RunMetadata,
    pub set: GroundedSet,
    pub runs: Vec<GroundedRun>,
    /// `Some(reason)` when no live run happened.
    pub not_run: Option<String>,
}

impl GroundedReport {
    pub fn new(metadata: RunMetadata, set: GroundedSet) -> Self {
        Self {
            metadata,
            set,
            runs: Vec::new(),
            not_run: None,
        }
    }

    /// Render the report as Markdown.
    pub fn render(&self) -> String {
        let mut out = String::new();
        let provider = self.metadata.provider.as_deref().unwrap_or("unspecified");
        let model = self.metadata.model.as_deref().unwrap_or("unspecified");
        let _ = writeln!(
            out,
            "# Project-grounded Scribe evaluation: {provider} / {model}\n"
        );
        match &self.not_run {
            Some(reason) => {
                let _ = writeln!(out, "**Status:** live evaluation not run\n\n> {reason}\n");
            }
            None => {
                let _ = writeln!(
                    out,
                    "**Status:** live run completed: {} fixture(s), each parsed without and with context.\n",
                    self.runs.len()
                );
            }
        }
        let _ = writeln!(out, "- Generated at: `{}`", self.metadata.generated_at);
        let _ = writeln!(out, "- Provider / model: `{provider}` / `{model}`");
        let _ = writeln!(
            out,
            "- Prompt version: `{0}+plain-v1` (without context) / `{0}+plain-v1+context-v1` (with context)",
            self.metadata.prompt_version
        );
        let _ = writeln!(
            out,
            "- Attempt budget: {} total attempt(s), {:.1}s per attempt",
            self.metadata.max_attempts.max(1),
            self.metadata.timeout.as_secs_f64()
        );
        let _ = writeln!(
            out,
            "- Fixtures: `{}`\n",
            display(&self.metadata.fixtures_path)
        );

        let expected = Report::new(self.metadata.clone(), &self.set.fixtures);
        let s = &expected.summary;
        let _ = writeln!(out, "## Fixture inventory\n");
        let _ = writeln!(
            out,
            "- {} fixture(s), {} expected span(s): {} question, {} recommendation, {} task label(s), {} answer link(s), {} explicit assignee(s)",
            s.count,
            s.expected_spans,
            s.expected_questions,
            s.expected_recommendations,
            s.expected_tasks,
            s.expected_answer_links,
            s.expected_assignees
        );
        for entry in &self.set.context.entries {
            let _ = writeln!(
                out,
                "- Fixed context entry: {:?}, {} summary byte(s), commit `{}`",
                entry.agent,
                entry.summary.len(),
                entry.commit_hash.as_deref().unwrap_or("none")
            );
        }
        let _ = writeln!(
            out,
            "\nExpected labels follow the fixture annotation rules of the Scribe evaluation (exact and lenient span matching, one-to-one greedy matching); see the Scribe evaluation section of `docs/development.md`. A *missed* label is an expected label with no matching prediction and a *false* label is a predicted label matching no expected label, both under lenient span matching. Label, span and assignee counts cover parsed fixtures only; failed parses are counted separately.\n"
        );

        if self.not_run.is_some() {
            self.render_command(&mut out);
            let _ = writeln!(
                out,
                "No model results are recorded in this file. Scores appear only after a live run."
            );
            return out;
        }

        let (without, with) = totals(&self.runs);
        let _ = writeln!(out, "## Comparison\n");
        let _ = writeln!(out, "| metric | without context | with context |");
        let _ = writeln!(out, "| --- | ---: | ---: |");
        let rows: [(&str, String, String); 14] = [
            (
                "fixtures parsed",
                format!("{} of {}", without.parsed, without.fixtures),
                format!("{} of {}", with.parsed, with.fixtures),
            ),
            (
                "invalid outputs",
                without.invalid.to_string(),
                with.invalid.to_string(),
            ),
            (
                "other parse failures",
                (without.failed - without.invalid).to_string(),
                (with.failed - with.invalid).to_string(),
            ),
            (
                "expected labels",
                without.label_lenient.expected.to_string(),
                with.label_lenient.expected.to_string(),
            ),
            (
                "missed labels (lenient)",
                without.missed_labels().to_string(),
                with.missed_labels().to_string(),
            ),
            (
                "false labels (lenient)",
                without.false_labels().to_string(),
                with.false_labels().to_string(),
            ),
            (
                "labels exact P/R",
                pr(without.label_exact),
                pr(with.label_exact),
            ),
            (
                "labels lenient P/R",
                pr(without.label_lenient),
                pr(with.label_lenient),
            ),
            (
                "spans exact P/R",
                pr(without.span_exact),
                pr(with.span_exact),
            ),
            (
                "spans lenient P/R",
                pr(without.span_lenient),
                pr(with.span_lenient),
            ),
            (
                "assignees matched / expected / predicted",
                counts(without.assignee_lenient),
                counts(with.assignee_lenient),
            ),
            (
                "quality issues listed",
                without.issues.to_string(),
                with.issues.to_string(),
            ),
            (
                "mean latency per fixture (ms)",
                format!("{:.1}", without.mean_latency_ms()),
                format!("{:.1}", with.mean_latency_ms()),
            ),
            (
                "user message bytes, total",
                without.input_bytes.to_string(),
                with.input_bytes.to_string(),
            ),
        ];
        for (name, a, b) in rows {
            let _ = writeln!(out, "| {name} | {a} | {b} |");
        }
        let _ = writeln!(out);

        let _ = writeln!(out, "## Per fixture\n");
        let _ = writeln!(
            out,
            "| fixture | parse w/o → with | missed w/o → with | false w/o → with | spans lenient P/R w/o → with | latency ms w/o → with | message bytes w/o → with |"
        );
        let _ = writeln!(out, "| --- | --- | ---: | ---: | --- | --- | --- |");
        for run in &self.runs {
            let (a, b) = (&run.without, &run.with);
            let _ = writeln!(
                out,
                "| `{}` | {} → {} | {} → {} | {} → {} | {} → {} | {:.1} → {:.1} | {} → {} |",
                run.fixture_id,
                state(a),
                state(b),
                missed(a),
                missed(b),
                false_count(a),
                false_count(b),
                span_pr(a),
                span_pr(b),
                a.latency_ms,
                b.latency_ms,
                run.input_bytes_without,
                run.input_bytes_with
            );
        }
        let _ = writeln!(out);

        let _ = writeln!(out, "## Differences and failures\n");
        let mut wrote = false;
        for run in &self.runs {
            for (arm, fixture_run) in [("without", &run.without), ("with", &run.with)] {
                match &fixture_run.status {
                    FixtureStatus::Failed { kind, detail, .. } => {
                        wrote = true;
                        let _ = writeln!(
                            out,
                            "- `{}` ({arm} context): **{kind}**: {detail}",
                            run.fixture_id
                        );
                    }
                    FixtureStatus::Parsed(evaluation) => {
                        for issue in &evaluation.issues {
                            wrote = true;
                            let _ = writeln!(
                                out,
                                "- `{}` ({arm} context): {:?}: {}",
                                run.fixture_id, issue.kind, issue.detail
                            );
                        }
                    }
                }
            }
        }
        if !wrote {
            let _ = writeln!(out, "No failures or quality issues recorded.");
        }
        let _ = writeln!(out);
        self.render_command(&mut out);
        out
    }

    fn render_command(&self, out: &mut String) {
        let _ = writeln!(out, "## Reproduce\n\n```sh");
        let _ = writeln!(
            out,
            "DAFTPROMPT_EVAL_LIVE=1 DAFTPROMPT_EVAL_PROVIDER={} DAFTPROMPT_EVAL_MODEL={} \\",
            self.metadata.provider.as_deref().unwrap_or("neuralwatt"),
            self.metadata.model.as_deref().unwrap_or("glm-5.3-flash")
        );
        let _ = writeln!(
            out,
            "  cargo run -p daftprompt-core --features live-eval --bin evaluate-scribe -- \\"
        );
        let _ = writeln!(
            out,
            "  --project-grounded --output docs/evaluations/project-grounded-<provider>-<model>.md"
        );
        let _ = writeln!(out, "```\n");
    }
}

fn display(path: &Path) -> String {
    let text = path.display().to_string();
    match text.find("crates/") {
        Some(index) => text[index..].to_owned(),
        None => text,
    }
}

fn percent(value: Option<f64>) -> String {
    value.map_or_else(|| "n/a".to_owned(), |v| format!("{:.0}%", v * 100.0))
}

fn pr(counts: MatchCounts) -> String {
    format!(
        "{} / {}",
        percent(counts.precision()),
        percent(counts.recall())
    )
}

fn counts(counts: MatchCounts) -> String {
    format!(
        "{} / {} / {}",
        counts.matched, counts.expected, counts.predicted
    )
}

fn state(run: &FixtureRun) -> String {
    match &run.status {
        FixtureStatus::Parsed(_) => "ok".to_owned(),
        FixtureStatus::Failed { kind, .. } => format!("`{kind}`"),
    }
}

fn missed(run: &FixtureRun) -> String {
    match &run.status {
        FixtureStatus::Parsed(e) => {
            (e.label_lenient.expected - e.label_lenient.matched).to_string()
        }
        FixtureStatus::Failed { .. } => "—".to_owned(),
    }
}

fn false_count(run: &FixtureRun) -> String {
    match &run.status {
        FixtureStatus::Parsed(e) => {
            (e.label_lenient.predicted - e.label_lenient.matched).to_string()
        }
        FixtureStatus::Failed { .. } => "—".to_owned(),
    }
}

fn span_pr(run: &FixtureRun) -> String {
    match &run.status {
        FixtureStatus::Parsed(e) => pr(e.span_lenient),
        FixtureStatus::Failed { .. } => "—".to_owned(),
    }
}
