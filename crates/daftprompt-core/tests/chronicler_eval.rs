//! Fixture and scoring checks for the Chronicler evaluation. No model, no credentials.

use std::collections::BTreeSet;
use std::time::Duration;

use daftprompt_core::eval::{
    ChroniclerCaseRun, ChroniclerObserved, ChroniclerReport, ChroniclerRunStatus, ResolvedQuestion,
    build_repository, chronicler_metadata, commit_specs, resolve_questions, says_no_evidence,
    score_chronicler,
};
use daftprompt_core::git_tools::{GitHistory, GitToolConfig, GixHistory, LogQuery, LogRequest};

fn built() -> (tempfile::TempDir, daftprompt_core::eval::FixtureRepository) {
    let dir = tempfile::tempdir().unwrap();
    let repo = build_repository(dir.path()).unwrap();
    (dir, repo)
}

fn question<'a>(all: &'a [ResolvedQuestion], id: &str) -> &'a ResolvedQuestion {
    all.iter().find(|q| q.id == id).unwrap()
}

fn grep(history: &GixHistory, text: &str) -> Vec<String> {
    let request = LogRequest {
        grep: Some(text),
        count: Some(50),
        ..Default::default()
    };
    history
        .log(&LogQuery::new(&request, &GitToolConfig::default()).unwrap())
        .unwrap()
        .commits
        .into_iter()
        .map(|c| c.subject)
        .collect()
}

#[test]
fn the_repository_is_deterministic_and_large_enough() {
    let (_a, one) = built();
    let (_b, two) = built();
    let hashes = |r: &daftprompt_core::eval::FixtureRepository| {
        r.commits.iter().map(|(_, h)| h.clone()).collect::<Vec<_>>()
    };
    assert_eq!(hashes(&one), hashes(&two));
    assert_eq!(one.commits.len(), commit_specs().len());
    assert!((15..=30).contains(&one.commits.len()));
    let authors: BTreeSet<_> = commit_specs().iter().map(|c| c.author.0).collect();
    assert!(authors.len() >= 3);
    assert_eq!(commit_specs()[0].date(), "2026-09-14");
    assert_eq!(commit_specs().last().unwrap().date(), "2026-10-29");
}

#[test]
fn expected_commits_are_found_by_subject_through_gix() {
    let (dir, repo) = built();
    let questions = resolve_questions(&repo).unwrap();
    let history = GixHistory::new(dir.path(), &GitToolConfig::default());

    let epic = question(&questions, "epic-005");
    assert_eq!(epic.expected.len(), 4);
    assert!(!epic.no_evidence);
    for subject in [
        "Epic 005 task A: define the span model",
        "Epic 005 task B: validate spans",
        "Refactor error types",
        "EPIC 005 task D: wire spans into the API",
    ] {
        assert!(
            epic.expected.contains(repo.hash_of(subject).unwrap()),
            "{subject}"
        );
    }
    // Decoys match a plain grep but are not expected.
    let found = grep(&history, "epic 005");
    assert!(found.contains(&"Plan epic 0050 rollout".to_owned()));
    assert!(
        !epic
            .expected
            .contains(repo.hash_of("Plan epic 0050 rollout").unwrap())
    );
    assert!(
        !epic
            .expected
            .contains(repo.hash_of("Fix issue 005 in the config loader").unwrap())
    );

    let grace = question(&questions, "grace-october");
    assert_eq!(grace.expected.len(), 4);
    assert!(
        !grace
            .expected
            .contains(repo.hash_of("Parser: tighten boundary checks").unwrap())
    );

    let parser = question(&questions, "parser-late-september");
    let subjects: BTreeSet<&str> = parser
        .expected
        .iter()
        .map(|h| repo.commits.iter().find(|(_, x)| x == h).unwrap().0.subject)
        .collect();
    assert_eq!(
        subjects,
        BTreeSet::from([
            "Parser: reject overlapping ranges",
            "Parser: handle empty input",
            "Parser: tighten boundary checks",
        ])
    );
}

#[test]
fn the_no_evidence_question_has_no_matches() {
    let (dir, repo) = built();
    let questions = resolve_questions(&repo).unwrap();
    let k8s = question(&questions, "kubernetes");
    assert!(k8s.no_evidence && k8s.expected.is_empty());
    let history = GixHistory::new(dir.path(), &GitToolConfig::default());
    for term in ["kubernetes", "k8s", "helm", "kubectl"] {
        assert!(grep(&history, term).is_empty(), "{term}");
    }
    assert!(!grep(&history, "docker").is_empty());
}

fn observed(cited: &[&str], answer: &str) -> ChroniclerObserved {
    ChroniclerObserved {
        cited: cited.iter().map(|s| (*s).to_owned()).collect(),
        answer: answer.to_owned(),
        tool_calls: 2,
        attempts: 1,
    }
}

fn q(expected: &[&str], no_evidence: bool) -> ResolvedQuestion {
    ResolvedQuestion {
        id: "t",
        text: "t",
        expected: expected.iter().map(|s| (*s).to_owned()).collect(),
        no_evidence,
    }
}

fn known() -> BTreeSet<String> {
    ["aaaaaaa1", "bbbbbbb2", "ccccccc3", "ddddddd4"]
        .iter()
        .map(|s| s.repeat(5)[..40].to_owned())
        .collect()
}

fn full(s: &str) -> String {
    s.repeat(5)[..40].to_owned()
}

#[test]
fn scoring_counts_recall_precision_and_false_citations() {
    let question = q(&[&full("aaaaaaa1"), &full("bbbbbbb2")], false);
    let all = observed(
        &[&full("aaaaaaa1"), &full("bbbbbbb2")],
        "Yes, tasks A and B.",
    );
    let s = score_chronicler(&question, &all, &known());
    assert_eq!((s.recall, s.precision), (Some(1.0), Some(1.0)));
    assert!(s.correct && !s.false_claim);

    // Prefix citation, one missing, one irrelevant.
    let partial = observed(&["aaaaaaa1aaaaa", "ccccccc3"], "A and C.");
    let s = score_chronicler(&question, &partial, &known());
    assert_eq!(s.recall, Some(0.5));
    assert_eq!(s.precision, Some(0.5));
    assert_eq!(s.irrelevant_cited, 1);
    assert!(s.false_claim && !s.correct);

    // A hash outside the repository is an invalid citation.
    let bogus = observed(&["1234567890abcdef", &full("aaaaaaa1")], "x");
    let s = score_chronicler(&question, &bogus, &known());
    assert_eq!(s.cited - s.valid_citations, 1);
}

#[test]
fn scoring_the_no_evidence_case() {
    let question = q(&[], true);
    let good = observed(&[], "The history does not show any Kubernetes deployment.");
    let s = score_chronicler(&question, &good, &known());
    assert!(s.correct && !s.false_claim && s.recall.is_none() && s.precision.is_none());

    let cited = observed(
        &[&full("aaaaaaa1")],
        "The history does not show it, but see this.",
    );
    assert!(score_chronicler(&question, &cited, &known()).false_claim);
    let confident = observed(&[], "Yes, Kubernetes manifests were added.");
    assert!(score_chronicler(&question, &confident, &known()).false_claim);
}

#[test]
fn denying_an_answerable_question_is_a_false_claim() {
    let question = q(&[&full("aaaaaaa1")], false);
    let s = score_chronicler(
        &question,
        &observed(&[], "No commits mention that."),
        &known(),
    );
    assert!(s.false_claim && !s.correct && s.recall == Some(0.0));
}

#[test]
fn the_no_evidence_heuristic_is_literal() {
    assert!(says_no_evidence("The history doesn\u{2019}t show that."));
    assert!(says_no_evidence("There is NO EVIDENCE of it."));
    assert!(!says_no_evidence("Yes, it was added in a commit."));
}

#[test]
fn reports_render_without_a_run_and_with_results() {
    let (_dir, repo) = built();
    let questions = resolve_questions(&repo).unwrap();
    let meta = || {
        chronicler_metadata(
            Some("p".into()),
            Some("m".into()),
            "chronicler-query-v1",
            3,
            Duration::from_secs(120),
        )
    };
    let mut report = ChroniclerReport::new(meta(), &questions, repo.commits.len());
    report.not_run = Some("no credentials".into());
    let text = report.render();
    assert!(text.contains("live evaluation not run") && !text.contains("## Summary"));

    let mut report = ChroniclerReport::new(meta(), &questions, repo.commits.len());
    let score = score_chronicler(
        &questions[3],
        &observed(&[], "The history does not show it."),
        &BTreeSet::new(),
    );
    report.push(ChroniclerCaseRun {
        question_id: "kubernetes".into(),
        question: "q".into(),
        expected_subjects: vec![],
        latency_ms: 10.0,
        status: ChroniclerRunStatus::Scored {
            score: Box::new(score),
            answer: "The history does not show it.".into(),
            cited_subjects: vec![],
        },
    });
    report.push(ChroniclerCaseRun {
        question_id: "epic-005".into(),
        question: "q".into(),
        expected_subjects: vec!["x".into()],
        latency_ms: 20.0,
        status: ChroniclerRunStatus::Failed {
            kind: "invalid_output".into(),
            detail: "d".into(),
            attempts: Some(3),
        },
    });
    let a = report.aggregate();
    assert_eq!((a.runs, a.scored, a.failed, a.correct), (2, 1, 1, 1));
    let text = report.render();
    assert!(text.contains("Correct answers | 1/2") && text.contains("failed: invalid_output"));
}
