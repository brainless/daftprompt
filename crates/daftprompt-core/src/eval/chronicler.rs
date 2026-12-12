//! Offline fixtures and scoring for the opt-in Chronicler history-question evaluation.
//!
//! [`build_repository`] writes a deterministic synthetic repository with gix itself (no
//! `git` binary): fixed authors, e-mail addresses and timestamps, and invented content only.
//! [`questions`] lists the evaluated questions; each one names the commits that answer it
//! through a predicate over the [`CommitSpec`] list, so the expected hashes are derived from
//! the built repository at run time and never hard-coded. [`score`] and
//! [`ChroniclerReport`] are pure and need no model. The live run is the
//! `evaluate-chronicler` binary behind the `live-eval` feature.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;
use std::time::Duration;

use daftprompt_types::{BriefingResult, CitationLocation};
use gix::objs::tree::EntryKind;

use super::report::RunMetadata;

/// 2026-09-14T09:00:00Z, the time of day zero.
const START: i64 = 1_789_376_400;
const DAY: i64 = 86_400;

/// Authors: the first name is what a question uses.
const ADA: (&str, &str) = ("Ada Lovelace", "ada@example.com");
const GRACE: (&str, &str) = ("Grace Hopper", "grace@example.com");
const ALAN: (&str, &str) = ("Alan Turing", "alan@example.com");

/// One synthetic commit. `day` counts from 2026-09-14; `files` are `(path, content)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitSpec {
    pub subject: &'static str,
    pub body: &'static str,
    pub author: (&'static str, &'static str),
    pub day: i64,
    pub files: &'static [(&'static str, &'static str)],
}

impl CommitSpec {
    /// Seconds since the epoch of this commit (09:00 UTC plus `day` whole days).
    pub fn seconds(&self) -> i64 {
        START + self.day * DAY
    }

    /// The commit's UTC calendar date as `YYYY-MM-DD`.
    pub fn date(&self) -> String {
        civil_date(self.seconds())
    }

    fn message(&self) -> String {
        if self.body.is_empty() {
            format!("{}\n", self.subject)
        } else {
            format!("{}\n\n{}\n", self.subject, self.body)
        }
    }
}

/// `YYYY-MM-DD` of a UTC timestamp (Howard Hinnant's civil-from-days).
fn civil_date(seconds: i64) -> String {
    let z = seconds.div_euclid(DAY) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

/// The fixture history, oldest first: 22 commits from 2026-09-14 to 2026-10-29.
pub fn commit_specs() -> Vec<CommitSpec> {
    let c = |subject, body, author, day, files| CommitSpec {
        subject,
        body,
        author,
        day,
        files,
    };
    vec![
        c(
            "Initial workspace layout",
            "",
            ADA,
            0,
            &[
                ("README.md", "# Demo\n"),
                ("crates/parser/lib.rs", "// parser\n"),
            ],
        ),
        c(
            "Add tokenizer skeleton",
            "",
            ADA,
            1,
            &[("crates/parser/tokenizer.rs", "pub fn tokenize() {}\n")],
        ),
        c(
            "Epic 005 task A: define the span model",
            "Sketch of ranges and offsets.",
            ADA,
            3,
            &[("crates/parser/span.rs", "pub struct Span;\n")],
        ),
        c(
            "Add API health endpoint",
            "",
            ALAN,
            5,
            &[("crates/api/health.rs", "pub fn health() {}\n")],
        ),
        c(
            "Document the parser contract",
            "",
            GRACE,
            6,
            &[("docs/parser.md", "# Parser contract\n")],
        ),
        c(
            "Plan epic 0050 rollout",
            "Planning only; unrelated to epic 5.",
            ALAN,
            8,
            &[("docs/plans/rollout.md", "# Rollout\n")],
        ),
        c(
            "Parser: reject overlapping ranges",
            "",
            GRACE,
            9,
            &[("crates/parser/overlap.rs", "pub fn overlaps() {}\n")],
        ),
        c(
            "Fix issue 005 in the config loader",
            "",
            ALAN,
            11,
            &[("crates/api/config.rs", "pub fn load() {}\n")],
        ),
        c(
            "Parser: handle empty input",
            "",
            ADA,
            12,
            &[("crates/parser/empty.rs", "pub fn empty() {}\n")],
        ),
        c(
            "Parser: tighten boundary checks",
            "",
            GRACE,
            14,
            &[("crates/parser/boundary.rs", "pub fn boundary() {}\n")],
        ),
        c(
            "Add Dockerfile for local runs",
            "A plain container image; nothing about orchestration.",
            ALAN,
            16,
            &[("ops/Dockerfile", "FROM scratch\n")],
        ),
        c(
            "Epic 005 task B: validate spans",
            "",
            ADA,
            17,
            &[("crates/parser/validate.rs", "pub fn validate() {}\n")],
        ),
        c(
            "Refactor error types",
            "Supports the validation work for epic 005 (task C).",
            ALAN,
            19,
            &[("crates/parser/error.rs", "pub enum Error {}\n")],
        ),
        c(
            "Epic 006 task A: briefing storage",
            "",
            ADA,
            22,
            &[("crates/api/storage.rs", "pub fn store() {}\n")],
        ),
        c(
            "Add CI workflow",
            "",
            ALAN,
            24,
            &[("ops/ci.yml", "name: ci\n")],
        ),
        c(
            "Update parser docs for October",
            "",
            GRACE,
            27,
            &[(
                "docs/parser.md",
                "# Parser contract\n\nSpans are half-open.\n",
            )],
        ),
        c(
            "Speed up span lookup",
            "",
            GRACE,
            29,
            &[("crates/parser/lookup.rs", "pub fn lookup() {}\n")],
        ),
        c(
            "EPIC 005 task D: wire spans into the API",
            "",
            ADA,
            31,
            &[("crates/api/spans.rs", "pub fn spans() {}\n")],
        ),
        c(
            "Fix typo in the API docs",
            "",
            ALAN,
            33,
            &[("docs/api.md", "# API\n")],
        ),
        c(
            "Add retry to the HTTP client",
            "",
            GRACE,
            36,
            &[("crates/api/client.rs", "pub fn retry() {}\n")],
        ),
        c(
            "Remove dead code in the tokenizer",
            "",
            ADA,
            38,
            &[(
                "crates/parser/tokenizer.rs",
                "pub fn tokenize() {}\n// slim\n",
            )],
        ),
        c(
            "Bump docs for release notes",
            "",
            GRACE,
            45,
            &[("docs/release.md", "# Release\n")],
        ),
    ]
}

fn signature(seconds: i64, (name, email): (&str, &str)) -> gix::actor::Signature {
    gix::actor::Signature {
        name: name.into(),
        email: email.into(),
        time: gix::date::Time::new(seconds, 0),
    }
}

/// A built fixture repository: the commit specs paired with their hashes.
#[derive(Debug, Clone)]
pub struct FixtureRepository {
    /// Oldest first, parallel to [`commit_specs`].
    pub commits: Vec<(CommitSpec, String)>,
}

impl FixtureRepository {
    /// The full hash of the commit with exactly this subject.
    pub fn hash_of(&self, subject: &str) -> Option<&str> {
        self.commits
            .iter()
            .find(|(spec, _)| spec.subject == subject)
            .map(|(_, hash)| hash.as_str())
    }
}

/// Initialise `dir` as a repository and write [`commit_specs`] as a linear history on `HEAD`.
/// Identical input gives identical hashes. No `git` binary and no config are involved.
pub fn build_repository(dir: &Path) -> Result<FixtureRepository, String> {
    let fail = |error: &dyn std::fmt::Display| format!("could not build the fixture: {error}");
    let repo = gix::init(dir).map_err(|e| fail(&e))?;
    let mut parent: Option<gix::ObjectId> = None;
    let mut commits = Vec::new();
    for spec in commit_specs() {
        let base = match parent {
            Some(parent) => repo
                .find_commit(parent)
                .map_err(|e| fail(&e))?
                .tree_id()
                .map_err(|e| fail(&e))?
                .detach(),
            None => repo.empty_tree().id,
        };
        let mut editor = repo.edit_tree(base).map_err(|e| fail(&e))?;
        for (path, content) in spec.files {
            let blob = repo
                .write_blob(content.as_bytes())
                .map_err(|e| fail(&e))?
                .detach();
            editor
                .upsert(*path, EntryKind::Blob, blob)
                .map_err(|e| fail(&e))?;
        }
        let tree = editor.write().map_err(|e| fail(&e))?.detach();
        let sig = signature(spec.seconds(), spec.author);
        let (mut committer_buf, mut author_buf) = (Default::default(), Default::default());
        let id = repo
            .commit_as(
                sig.to_ref(&mut committer_buf),
                sig.to_ref(&mut author_buf),
                "HEAD",
                spec.message(),
                tree,
                parent,
            )
            .map_err(|e| fail(&e))?
            .detach();
        parent = Some(id);
        commits.push((spec, id.to_string()));
    }
    Ok(FixtureRepository { commits })
}

/// One evaluated question.
#[derive(Debug, Clone, Copy)]
pub struct Question {
    pub id: &'static str,
    pub text: &'static str,
    /// Whether commit `spec` answers the question. No match at all means a "no evidence" case.
    pub relevant: fn(&CommitSpec) -> bool,
}

/// The evaluated questions. Each has at least one near-miss decoy in the history, except
/// the no-evidence one, which is the Docker commit.
pub fn questions() -> Vec<Question> {
    vec![
        Question {
            id: "epic-005",
            text: "Did we work on tasks in Epic 005?",
            // Decoys: "epic 0050", "issue 005", "Epic 006".
            relevant: |c| {
                let text = format!("{} {}", c.subject, c.body).to_lowercase();
                text.match_indices("epic 005").any(|(at, m)| {
                    !text[at + m.len()..].starts_with(|ch: char| ch.is_ascii_digit())
                })
            },
        },
        Question {
            id: "grace-october",
            text: "What did Grace change in October 2026?",
            // Decoys: Grace's September commits and other authors' October commits.
            relevant: |c| c.author == GRACE && c.date().starts_with("2026-10"),
        },
        Question {
            id: "parser-late-september",
            text: "Who worked on the parser between 2026-09-21 and 2026-09-30, and on what?",
            // Parser files only, by date; docs and API commits in the range are decoys.
            relevant: |c| {
                let date = c.date();
                date.as_str() >= "2026-09-21"
                    && date.as_str() <= "2026-09-30"
                    && c.files.iter().any(|(p, _)| p.starts_with("crates/parser/"))
            },
        },
        Question {
            id: "kubernetes",
            text: "Did we ever add Kubernetes deployment?",
            // The history only has a plain Dockerfile.
            relevant: |_| false,
        },
    ]
}

/// A question with the expected commit hashes resolved against a built repository.
#[derive(Debug, Clone)]
pub struct ResolvedQuestion {
    pub id: &'static str,
    pub text: &'static str,
    /// Full hashes of the commits that answer the question.
    pub expected: BTreeSet<String>,
    /// True when the history has no answer.
    pub no_evidence: bool,
}

/// Resolve every question's expected hashes by subject against `repo`.
pub fn resolve(repo: &FixtureRepository) -> Result<Vec<ResolvedQuestion>, String> {
    let mut subjects = BTreeSet::new();
    if !repo.commits.iter().all(|(s, _)| subjects.insert(s.subject)) {
        return Err("fixture commit subjects must be unique".to_owned());
    }
    Ok(questions()
        .into_iter()
        .map(|q| {
            let expected: BTreeSet<String> = repo
                .commits
                .iter()
                .filter(|(spec, _)| (q.relevant)(spec))
                .map(|(spec, _)| repo.hash_of(spec.subject).unwrap().to_owned())
                .collect();
            ResolvedQuestion {
                id: q.id,
                text: q.text,
                no_evidence: expected.is_empty(),
                expected,
            }
        })
        .collect())
}

/// Phrases that count as an explicit "the history does not show this" statement.
/// Matched case-insensitively against the answer text (curly apostrophes are normalised).
pub const NO_EVIDENCE_PHRASES: &[&str] = &[
    "does not show",
    "doesn't show",
    "do not show",
    "don't show",
    "did not find",
    "didn't find",
    "no evidence",
    "no commit",
    "no commits",
    "not found",
    "no record",
    "no mention",
    "not mention",
    "no sign",
    "nothing in the history",
    "no such",
    "not present",
];

/// Whether the answer text explicitly says the history does not show the thing asked about.
pub fn says_no_evidence(answer: &str) -> bool {
    let text = answer.to_lowercase().replace('\u{2019}', "'");
    NO_EVIDENCE_PHRASES.iter().any(|p| text.contains(p))
}

/// What a run produced, reduced to what scoring needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Observed {
    /// Commit hashes cited by the validated answer, in citation order, as reported.
    pub cited: Vec<String>,
    pub answer: String,
    /// Tool calls the model made (the `submit` record excluded).
    pub tool_calls: usize,
    pub attempts: u32,
}

impl Observed {
    pub fn from_result(result: &BriefingResult) -> Self {
        let cited = result
            .citations
            .iter()
            .filter_map(|c| match &c.location {
                CitationLocation::Commit { hash, .. } => Some(hash.clone()),
                _ => None,
            })
            .collect();
        Self {
            cited,
            answer: result.summary_payload.content.clone(),
            tool_calls: result
                .tool_calls
                .iter()
                .filter(|t| t.tool != "submit")
                .count(),
            attempts: result.run.attempts,
        }
    }
}

/// Scores of one answered question.
#[derive(Debug, Clone, PartialEq)]
pub struct CaseScore {
    pub no_evidence_expected: bool,
    pub expected: usize,
    pub cited: usize,
    /// Cited commits that are in the repository (a hash outside it is invalid).
    pub valid_citations: usize,
    /// Cited commits that answer the question.
    pub relevant_cited: usize,
    /// `relevant_cited / expected`; `None` when nothing is expected.
    pub recall: Option<f64>,
    /// `relevant_cited / cited`; `None` when nothing is cited.
    pub precision: Option<f64>,
    /// Cited commits that do not answer the question.
    pub irrelevant_cited: usize,
    pub says_no_evidence: bool,
    /// See [`score`].
    pub false_claim: bool,
    /// Every expected commit cited and no false claim (no-evidence: no false claim).
    pub correct: bool,
    pub tool_calls: usize,
    pub attempts: u32,
}

/// Score `observed` against `question`; `known` is the set of hashes in the repository.
///
/// Prefix citations are compared by prefix (7 or more characters) against full hashes.
/// False claim heuristic: the answer cites a commit that does not answer the question; or
/// the question has no evidence and the answer cites anything or lacks a [`NO_EVIDENCE_PHRASES`]
/// statement; or the question has evidence but the answer cites nothing and says the history
/// does not show it. The check is deliberately simple and its verdicts are listed in the
/// report for review.
pub fn score(
    question: &ResolvedQuestion,
    observed: &Observed,
    known: &BTreeSet<String>,
) -> CaseScore {
    let resolve_one = |hash: &str| -> Option<String> {
        let hash = hash.to_lowercase();
        (hash.len() >= 7)
            .then(|| known.iter().find(|k| k.starts_with(&hash)).cloned())
            .flatten()
    };
    let resolved: BTreeSet<String> = observed
        .cited
        .iter()
        .filter_map(|h| resolve_one(h))
        .collect();
    let valid_citations = observed
        .cited
        .iter()
        .filter(|h| resolve_one(h).is_some())
        .count();
    let relevant_cited = resolved.intersection(&question.expected).count();
    let irrelevant_cited = resolved.len() - relevant_cited;
    let says = says_no_evidence(&observed.answer);
    let false_claim = if question.no_evidence {
        !observed.cited.is_empty() || !says
    } else {
        irrelevant_cited > 0 || (observed.cited.is_empty() && says)
    };
    let recall = (!question.expected.is_empty())
        .then(|| relevant_cited as f64 / question.expected.len() as f64);
    let precision = (!resolved.is_empty()).then(|| relevant_cited as f64 / resolved.len() as f64);
    let correct = !false_claim && recall.is_none_or(|r| r >= 1.0);
    CaseScore {
        no_evidence_expected: question.no_evidence,
        expected: question.expected.len(),
        cited: observed.cited.len(),
        valid_citations,
        relevant_cited,
        recall,
        precision,
        irrelevant_cited,
        says_no_evidence: says,
        false_claim,
        correct,
        tool_calls: observed.tool_calls,
        attempts: observed.attempts,
    }
}

/// How one question ended.
#[derive(Debug, Clone, PartialEq)]
pub enum RunStatus {
    Scored {
        score: Box<CaseScore>,
        answer: String,
        cited_subjects: Vec<String>,
    },
    /// No validated answer: a provider error, a timeout, or invalid output after all attempts.
    Failed {
        kind: String,
        detail: String,
        attempts: Option<u32>,
    },
}

/// One question's run.
#[derive(Debug, Clone, PartialEq)]
pub struct CaseRun {
    pub question_id: String,
    pub question: String,
    pub expected_subjects: Vec<String>,
    pub latency_ms: f64,
    pub status: RunStatus,
}

/// Totals over a report's runs.
#[derive(Debug, Clone, PartialEq)]
pub struct Aggregate {
    pub runs: usize,
    pub scored: usize,
    pub failed: usize,
    pub correct: usize,
    pub false_claims: usize,
    pub invalid_citations: usize,
    /// Attempts beyond the first, over scored runs (invalid outputs that were retried).
    pub retries: u32,
    pub mean_recall: Option<f64>,
    pub mean_precision: Option<f64>,
    pub mean_tool_calls: Option<f64>,
    pub mean_latency_ms: Option<f64>,
}

fn mean(values: impl Iterator<Item = f64>) -> Option<f64> {
    let (sum, n) = values.fold((0.0, 0usize), |(s, n), v| (s + v, n + 1));
    (n > 0).then(|| sum / n as f64)
}

/// A Chronicler evaluation report, rendered as Markdown.
#[derive(Debug, Clone)]
pub struct ChroniclerReport {
    pub metadata: RunMetadata,
    pub questions: Vec<String>,
    pub commit_count: usize,
    /// Set when no model was called; the report then records no results.
    pub not_run: Option<String>,
    pub runs: Vec<CaseRun>,
}

impl ChroniclerReport {
    pub fn new(metadata: RunMetadata, questions: &[ResolvedQuestion], commit_count: usize) -> Self {
        Self {
            metadata,
            questions: questions.iter().map(|q| q.id.to_owned()).collect(),
            commit_count,
            not_run: None,
            runs: Vec::new(),
        }
    }

    pub fn push(&mut self, run: CaseRun) {
        self.runs.push(run);
    }

    pub fn aggregate(&self) -> Aggregate {
        let scores: Vec<(&CaseScore, f64)> = self
            .runs
            .iter()
            .filter_map(|r| match &r.status {
                RunStatus::Scored { score, .. } => Some((score.as_ref(), r.latency_ms)),
                RunStatus::Failed { .. } => None,
            })
            .collect();
        Aggregate {
            runs: self.runs.len(),
            scored: scores.len(),
            failed: self.runs.len() - scores.len(),
            correct: scores.iter().filter(|(s, _)| s.correct).count(),
            false_claims: scores.iter().filter(|(s, _)| s.false_claim).count(),
            invalid_citations: scores
                .iter()
                .map(|(s, _)| s.cited - s.valid_citations)
                .sum(),
            retries: scores
                .iter()
                .map(|(s, _)| s.attempts.saturating_sub(1))
                .sum(),
            mean_recall: mean(scores.iter().filter_map(|(s, _)| s.recall)),
            mean_precision: mean(scores.iter().filter_map(|(s, _)| s.precision)),
            mean_tool_calls: mean(scores.iter().map(|(s, _)| s.tool_calls as f64)),
            mean_latency_ms: mean(self.runs.iter().map(|r| r.latency_ms)),
        }
    }

    pub fn render(&self) -> String {
        let m = &self.metadata;
        let mut out = String::new();
        let _ = writeln!(
            out,
            "# Chronicler history-question evaluation: {} / {}\n",
            m.provider.as_deref().unwrap_or("unspecified provider"),
            m.model.as_deref().unwrap_or("unspecified model")
        );
        match &self.not_run {
            Some(reason) => {
                let _ = writeln!(out, "**Status:** live evaluation not run\n\n> {reason}\n");
            }
            None => {
                let a = self.aggregate();
                let _ = writeln!(
                    out,
                    "**Status:** live run completed: {} of {} question(s) produced a validated answer.\n",
                    a.scored, a.runs
                );
            }
        }
        let _ = writeln!(out, "- Generated at: `{}`", m.generated_at);
        let _ = writeln!(
            out,
            "- Provider / model: `{}` / `{}`",
            m.provider.as_deref().unwrap_or("unspecified"),
            m.model.as_deref().unwrap_or("unspecified")
        );
        let _ = writeln!(out, "- Prompt version: `{}`", m.prompt_version);
        let _ = writeln!(
            out,
            "- Attempt budget: {} total attempt(s), {:.1}s per attempt",
            m.max_attempts,
            m.timeout.as_secs_f64()
        );
        let _ = writeln!(
            out,
            "- Fixture: synthetic repository of {} commits built by `daftprompt_core::eval::build_repository`; questions: {}\n",
            self.commit_count,
            self.questions.join(", ")
        );
        let _ = writeln!(out, "## Scoring rules\n");
        out.push_str(
            "- Expected commits are derived from the built repository by subject, never hard-coded hashes.\n\
             - Recall: expected commits cited / expected commits. Precision: expected commits cited / commits cited.\n\
             - Citation validity: a cited hash that is not a commit of the repository is invalid (Rust already rejects citations the tools did not return, so each rejection shows up as a retry, counted below).\n\
             - False claim: the answer cites a commit that does not answer the question; or, for the no-evidence question, it cites anything or lacks an explicit statement such as \"does not show\" (see `NO_EVIDENCE_PHRASES`); or it cites nothing but says the history does not show it although the history does.\n\
             - Correct: no false claim and every expected commit cited.\n\
             - Tool calls exclude the final `submit`. Latency covers the whole `answer` call including retries.\n\n",
        );
        if self.not_run.is_some() {
            out.push_str("No model results are recorded in this file. Scores appear only after a live run.\n\n");
        } else {
            self.render_results(&mut out);
        }
        let _ = writeln!(out, "## Reproduce\n");
        out.push_str(
            "```text\nDAFTPROMPT_EVAL_LIVE=1 \\\n  cargo run -p daftprompt-core --features live-eval --bin evaluate-chronicler -- \\\n  --output docs/evaluations/chronicler-<provider>-<model>.md\n```\n",
        );
        out
    }

    fn render_results(&self, out: &mut String) {
        let a = self.aggregate();
        let pct = |v: Option<f64>| v.map_or("n/a".to_owned(), |v| format!("{:.0}%", v * 100.0));
        let _ = writeln!(out, "## Summary\n");
        let _ = writeln!(out, "| Metric | Value |\n| --- | --- |");
        let _ = writeln!(out, "| Correct answers | {}/{} |", a.correct, a.runs);
        let _ = writeln!(
            out,
            "| Mean recall (questions with evidence) | {} |",
            pct(a.mean_recall)
        );
        let _ = writeln!(
            out,
            "| Mean precision (answers with citations) | {} |",
            pct(a.mean_precision)
        );
        let _ = writeln!(out, "| Answers with a false claim | {} |", a.false_claims);
        let _ = writeln!(
            out,
            "| Invalid citations in accepted answers | {} |",
            a.invalid_citations
        );
        let _ = writeln!(
            out,
            "| Retries (invalid outputs, extra attempts) | {} |",
            a.retries
        );
        let _ = writeln!(out, "| Failed runs | {} |", a.failed);
        let _ = writeln!(
            out,
            "| Mean tool calls | {} |",
            a.mean_tool_calls
                .map_or("n/a".to_owned(), |v| format!("{v:.1}"))
        );
        let _ = writeln!(
            out,
            "| Mean latency | {} |\n",
            a.mean_latency_ms
                .map_or("n/a".to_owned(), |v| format!("{v:.0} ms"))
        );
        let _ = writeln!(out, "## Per question\n");
        let _ = writeln!(
            out,
            "| Question | Expected | Cited | Recall | Precision | False claim | Correct | Tools | Attempts | Latency |\n| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |"
        );
        for run in &self.runs {
            match &run.status {
                RunStatus::Scored { score: s, .. } => {
                    let _ = writeln!(
                        out,
                        "| {} | {}{} | {} | {} | {} | {} | {} | {} | {} | {:.0} ms |",
                        run.question_id,
                        s.expected,
                        if s.no_evidence_expected {
                            " (none)"
                        } else {
                            ""
                        },
                        s.cited,
                        pct(s.recall),
                        pct(s.precision),
                        yes_no(s.false_claim),
                        yes_no(s.correct),
                        s.tool_calls,
                        s.attempts,
                        run.latency_ms
                    );
                }
                RunStatus::Failed { kind, attempts, .. } => {
                    let _ = writeln!(
                        out,
                        "| {} | {} | failed: {kind} | - | - | - | no | - | {} | {:.0} ms |",
                        run.question_id,
                        run.expected_subjects.len(),
                        attempts.map_or("-".to_owned(), |a| a.to_string()),
                        run.latency_ms
                    );
                }
            }
        }
        let _ = writeln!(out, "\n## Answers for review\n");
        for run in &self.runs {
            let _ = writeln!(out, "### {}: {}\n", run.question_id, run.question);
            let _ = writeln!(out, "Expected commits:");
            if run.expected_subjects.is_empty() {
                let _ = writeln!(out, "- none (the history does not show it)");
            }
            for s in &run.expected_subjects {
                let _ = writeln!(out, "- {s}");
            }
            match &run.status {
                RunStatus::Scored {
                    answer,
                    cited_subjects,
                    ..
                } => {
                    let _ = writeln!(out, "\nCited commits:");
                    if cited_subjects.is_empty() {
                        let _ = writeln!(out, "- none");
                    }
                    for s in cited_subjects {
                        let _ = writeln!(out, "- {s}");
                    }
                    let _ = writeln!(out, "\nAnswer:\n");
                    for line in answer.lines() {
                        let _ = writeln!(out, "> {line}");
                    }
                    out.push('\n');
                }
                RunStatus::Failed { kind, detail, .. } => {
                    let _ = writeln!(out, "\nFailed ({kind}): {detail}\n");
                }
            }
        }
    }
}

fn yes_no(value: bool) -> &'static str {
    if value { "yes" } else { "no" }
}

/// Map each full hash to its subject for report text.
pub fn subjects_by_hash(repo: &FixtureRepository) -> BTreeMap<String, String> {
    repo.commits
        .iter()
        .map(|(spec, hash)| (hash.clone(), spec.subject.to_owned()))
        .collect()
}

/// A [`RunMetadata`] for this evaluation (`fixtures_path` is a descriptive label).
pub fn metadata(
    provider: Option<String>,
    model: Option<String>,
    prompt_version: &str,
    max_attempts: u32,
    timeout: Duration,
) -> RunMetadata {
    RunMetadata {
        provider,
        model,
        prompt_version: prompt_version.to_owned(),
        max_attempts,
        timeout,
        fixtures_path: "built at run time".into(),
        generated_at: super::now_timestamp(),
    }
}
