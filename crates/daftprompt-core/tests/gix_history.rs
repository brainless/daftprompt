//! `GixHistory` against repositories built with gix itself: no `git` binary
//! and no credentials. Mirrors the behavioural cases of `git_tools.rs`.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use daftprompt_core::git_tools::{
    GIT_LOG, GIT_SHOW, GitError, GitHistory, GitLog, GitToolConfig, GitToolbox, GixHistory,
    LogQuery, LogRequest, ShowQuery,
};
use gix::objs::WriteTo;
use gix::objs::tree::EntryKind;
use serde_json::json;

/// 2026-10-01T10:00:00Z; later commits add whole days.
const DAY1: i64 = 1_790_848_800;
const DAY: i64 = 86_400;

fn config() -> GitToolConfig {
    GitToolConfig::default()
}

fn signature(seconds: i64, name: &str, email: &str) -> gix::actor::Signature {
    gix::actor::Signature {
        name: name.into(),
        email: email.into(),
        time: gix::date::Time::new(seconds, 0),
    }
}

/// Write a commit whose tree is `parent_tree` edited with `files`, and move
/// `reference` to it.
fn commit(
    repo: &gix::Repository,
    reference: &str,
    message: &str,
    seconds: i64,
    parents: &[gix::ObjectId],
    files: &[(&str, &[u8])],
) -> gix::ObjectId {
    commit_by(
        repo,
        reference,
        message,
        seconds,
        parents,
        files,
        ("Ada Lovelace", "ada@example.com"),
    )
}

fn commit_by(
    repo: &gix::Repository,
    reference: &str,
    message: &str,
    seconds: i64,
    parents: &[gix::ObjectId],
    files: &[(&str, &[u8])],
    (name, email): (&str, &str),
) -> gix::ObjectId {
    let base = match parents.first() {
        Some(parent) => repo
            .find_commit(*parent)
            .unwrap()
            .tree_id()
            .unwrap()
            .detach(),
        None => repo.empty_tree().id,
    };
    let mut editor = repo.edit_tree(base).unwrap();
    for (path, content) in files {
        let blob = repo.write_blob(content).unwrap().detach();
        editor.upsert(*path, EntryKind::Blob, blob).unwrap();
    }
    let tree = editor.write().unwrap().detach();
    let sig = signature(seconds, name, email);
    let (mut committer_buf, mut author_buf) = (Default::default(), Default::default());
    repo.commit_as(
        sig.to_ref(&mut committer_buf),
        sig.to_ref(&mut author_buf),
        reference,
        message,
        tree,
        parents.iter().copied(),
    )
    .unwrap()
    .detach()
}

struct Fixture {
    dir: tempfile::TempDir,
    repo: gix::Repository,
    /// Newest first: merge, side, files, extend, b, a.
    ids: Vec<gix::ObjectId>,
}

/// Six commits: `a`, `b`, `Extend a` (with a body), `Add files` (nested
/// directory, `.env`, hidden file, binary file), a side branch commit, and a
/// merge of the side branch.
fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let repo = gix::init(dir.path()).unwrap();
    let c1 = commit(
        &repo,
        "HEAD",
        "Add a\n",
        DAY1,
        &[],
        &[("a/one.txt", b"one\n"), ("docs/readme.md", b"# hi\n")],
    );
    let c2 = commit(
        &repo,
        "HEAD",
        "Add b\n",
        DAY1 + DAY,
        &[c1],
        &[("b/two.txt", b"two\n")],
    );
    let c3 = commit(
        &repo,
        "HEAD",
        "Extend a\n\nBecause it needed more.\n",
        DAY1 + 2 * DAY,
        &[c2],
        &[("a/one.txt", b"one\nmore\n")],
    );
    let c4 = commit(
        &repo,
        "HEAD",
        "Add files\n",
        DAY1 + 3 * DAY,
        &[c3],
        &[
            ("a/deep/nested/x.rs", b"fn main() {}\n"),
            (".env", b"SECRET=1\n"),
            (".hidden/y.txt", b"hidden\n"),
            ("bin.dat", b"\x00\x01\x02binary"),
        ],
    );
    let side = commit(
        &repo,
        "refs/heads/side",
        "Add side\n",
        DAY1 + 4 * DAY,
        &[c2],
        &[("side.txt", b"side\n")],
    );
    // The merge tree is the main tip plus the side file.
    let merge = commit(
        &repo,
        "HEAD",
        "Merge side\n",
        DAY1 + 5 * DAY,
        &[c4, side],
        &[("side.txt", b"side\n")],
    );
    Fixture {
        dir,
        repo,
        ids: vec![merge, side, c4, c3, c2, c1],
    }
}

fn log(history: &dyn GitHistory, path: Option<&str>) -> Result<GitLog, GitError> {
    log_with(
        history,
        LogRequest {
            path,
            ..Default::default()
        },
    )
}

fn log_with(history: &dyn GitHistory, request: LogRequest<'_>) -> Result<GitLog, GitError> {
    history.log(&LogQuery::new(&request, &config()).unwrap())
}

fn count(n: usize) -> LogRequest<'static> {
    LogRequest {
        count: Some(n),
        ..Default::default()
    }
}

fn subjects(log: &GitLog) -> Vec<&str> {
    log.commits.iter().map(|c| c.subject.as_str()).collect()
}

fn show_query(hash: &str, patch: bool) -> ShowQuery {
    ShowQuery::new(hash, patch).unwrap()
}

#[test]
fn log_walks_all_parents_newest_first_with_commit_fields() {
    let fx = fixture();
    let history = GixHistory::new(fx.dir.path(), &config());
    let all = log(&history, None).unwrap();
    assert_eq!(
        subjects(&all),
        [
            "Merge side",
            "Add side",
            "Add files",
            "Extend a",
            "Add b",
            "Add a"
        ]
    );
    assert!(!all.more);
    let hashes: Vec<String> = all.commits.iter().map(|c| c.hash.clone()).collect();
    let expected: Vec<String> = fx.ids.iter().map(|id| id.to_string()).collect();
    assert_eq!(hashes, expected);
    let extend = &all.commits[3];
    assert_eq!(extend.hash.len(), 40);
    assert_eq!(extend.author, "Ada Lovelace");
    assert_eq!(extend.date, "2026-10-03T10:00:00+00:00");
    assert_eq!(extend.body, "Because it needed more.");
    assert_eq!(all.commits[5].body, "");
}

#[test]
fn count_reports_more_history() {
    let fx = fixture();
    let history = GixHistory::new(fx.dir.path(), &config());
    let two = history
        .log(&LogQuery::new(&count(2), &config()).unwrap())
        .unwrap();
    assert_eq!(subjects(&two), ["Merge side", "Add side"]);
    assert!(two.more);
    let exact = history
        .log(&LogQuery::new(&count(6), &config()).unwrap())
        .unwrap();
    assert_eq!(exact.commits.len(), 6);
    assert!(!exact.more);
}

#[test]
fn since_and_path_narrow_the_history() {
    let fx = fixture();
    let history = GixHistory::new(fx.dir.path(), &config());
    let since = log_with(
        &history,
        LogRequest {
            since: Some("2026-10-03T12:00:00+00:00"),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(subjects(&since), ["Merge side", "Add side", "Add files"]);
    // Relative dates are rejected by the validator.
    let relative = LogQuery::new(
        &LogRequest {
            since: Some("2 weeks ago"),
            ..Default::default()
        },
        &config(),
    );
    assert!(matches!(relative, Err(GitError::InvalidArgument(_))));

    // First-parent diff: the merge and the side commit do not touch `a`.
    let only_a = log(&history, Some("a")).unwrap();
    assert_eq!(subjects(&only_a), ["Add files", "Extend a", "Add a"]);
    // Component boundary: `a` does not match `a/..` siblings such as `docs`.
    let deep = log(&history, Some("a/deep")).unwrap();
    assert_eq!(subjects(&deep), ["Add files"]);
    let file = log(&history, Some("b/two.txt")).unwrap();
    assert_eq!(subjects(&file), ["Add b"]);
    assert!(log(&history, Some("nothing")).unwrap().commits.is_empty());
}

#[test]
fn the_scan_limit_stops_a_long_walk_and_reports_more() {
    let fx = fixture();
    let limited = GitToolConfig {
        max_scan_commits: 3,
        ..config()
    };
    let history = GixHistory::new(fx.dir.path(), &limited);
    let log = log(&history, None).unwrap();
    assert_eq!(subjects(&log), ["Merge side", "Add side", "Add files"]);
    assert!(log.more);
    // A filter that matches nothing in the scanned window still ends.
    let none = history
        .log(
            &LogQuery::new(
                &LogRequest {
                    path: Some("docs"),
                    ..Default::default()
                },
                &limited,
            )
            .unwrap(),
        )
        .unwrap();
    assert!(none.commits.is_empty());
    assert!(none.more);
}

#[test]
fn show_gives_stat_and_patch() {
    let fx = fixture();
    let history = GixHistory::new(fx.dir.path(), &config());
    let extend = fx.ids[3].to_string();

    let show = history.show(&show_query(&extend[..8], false)).unwrap();
    assert_eq!(show.commit.hash, extend);
    assert_eq!(show.commit.subject, "Extend a");
    assert!(show.stat.contains("a/one.txt | +1 -0"), "{}", show.stat);
    assert!(show.stat.contains("1 file changed, +1 -0"), "{}", show.stat);
    assert_eq!(show.patch, None);
    assert!(!show.truncated);

    let show = history.show(&show_query(&extend, true)).unwrap();
    let patch = show.patch.expect("a patch");
    assert!(
        patch.starts_with("diff --git a/a/one.txt b/a/one.txt\n"),
        "{patch}"
    );
    assert!(
        patch.contains("--- a/a/one.txt\n+++ b/a/one.txt\n"),
        "{patch}"
    );
    assert!(patch.contains("\n+more\n"), "{patch}");
    assert!(patch.contains("\n one\n"), "{patch}");
}

#[test]
fn nested_hidden_env_and_binary_changes_are_listed() {
    let fx = fixture();
    let history = GixHistory::new(fx.dir.path(), &config());
    let files = fx.ids[2].to_string();
    let show = history.show(&show_query(&files, true)).unwrap();
    // `.env` and hidden paths are dropped before diffing and only counted.
    for path in ["a/deep/nested/x.rs | +1 -0", "bin.dat | binary"] {
        assert!(show.stat.contains(path), "{path} in {}", show.stat);
    }
    assert_eq!(show.omitted_files, 2);
    assert!(
        show.stat.contains("2 files changed, +1 -0"),
        "{}",
        show.stat
    );
    let patch = show.patch.unwrap();
    assert!(
        patch.contains("--- /dev/null\n+++ b/a/deep/nested/x.rs\n"),
        "{patch}"
    );
    assert!(
        patch.contains("@@ -1,0 +1,1 @@\n+fn main() {}\n"),
        "{patch}"
    );
    assert!(
        patch.contains("Binary files /dev/null and b/bin.dat differ"),
        "{patch}"
    );
    assert!(!patch.contains("\0"));
}

fn all_text(show: &daftprompt_core::git_tools::GitShow) -> String {
    format!(
        "{}\n{}\n{}",
        show.stat,
        show.patch.clone().unwrap_or_default(),
        show.commit.subject
    )
}

#[test]
fn excluded_paths_appear_nowhere_in_show() {
    let fx = fixture();
    let history = GixHistory::new(fx.dir.path(), &config());
    let files = fx.ids[2].to_string();
    for patch in [false, true] {
        let show = history.show(&show_query(&files, patch)).unwrap();
        let text = all_text(&show);
        for secret in [".env", "SECRET", ".hidden", "y.txt", "hidden"] {
            assert!(!text.contains(secret), "{secret} leaked: {text}");
        }
        assert_eq!(show.omitted_files, 2);
    }

    // End to end through the toolbox.
    let toolbox = GitToolbox::new(
        Arc::new(GixHistory::new(fx.dir.path(), &config())),
        config(),
    );
    for patch in [false, true] {
        let response = toolbox.call(GIT_SHOW, json!({"hash": files, "patch": patch}));
        assert!(!response.is_error, "{}", response.text);
        for secret in [".env", "SECRET", ".hidden", "y.txt"] {
            assert!(
                !response.text.contains(secret),
                "{secret}: {}",
                response.text
            );
        }
        assert!(
            response
                .text
                .contains("2 changed file(s) hidden by the path policy"),
            "{}",
            response.text
        );
        assert!(response.text.contains("a/deep/nested/x.rs"));
    }
    // The log path filter cannot probe excluded paths.
    for path in [".env", ".hidden", ".hidden/y.txt", "a/.hidden"] {
        let response = toolbox.call(GIT_LOG, json!({"path": path}));
        assert!(response.is_error, "{path}: {}", response.text);
    }
}

#[test]
fn a_commit_with_only_excluded_changes_is_reachable_but_shows_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let repo = gix::init(dir.path()).unwrap();
    let c1 = commit(&repo, "HEAD", "Add a\n", DAY1, &[], &[("a.txt", b"a\n")]);
    let c2 = commit(
        &repo,
        "HEAD",
        "Rotate secrets\n",
        DAY1 + DAY,
        &[c1],
        &[
            (".env", b"TOKEN=abc\n"),
            (".env.local", b"X=1\n"),
            ("sub/.git-x/k", b"k\n"),
        ],
    );
    let toolbox = GitToolbox::new(Arc::new(GixHistory::new(dir.path(), &config())), config());
    let response = toolbox.call(GIT_SHOW, json!({"hash": c2.to_string(), "patch": true}));
    assert!(!response.is_error, "{}", response.text);
    assert!(
        response.text.contains("(no visible changes)"),
        "{}",
        response.text
    );
    assert!(
        response
            .text
            .contains("3 changed file(s) hidden by the path policy"),
        "{}",
        response.text
    );
    for secret in [".env", "TOKEN", ".git-x", "diff --git"] {
        assert!(
            !response.text.contains(secret),
            "{secret}: {}",
            response.text
        );
    }

    // Under a subdirectory root, such a commit is still part of the history.
    let sub = tempfile::tempdir().unwrap();
    let repo = gix::init(sub.path()).unwrap();
    let c1 = commit(
        &repo,
        "HEAD",
        "Add app\n",
        DAY1,
        &[],
        &[("app/a.txt", b"a\n")],
    );
    let c2 = commit(
        &repo,
        "HEAD",
        "Env\n",
        DAY1 + DAY,
        &[c1],
        &[("app/.env", b"T=1\n")],
    );
    std::fs::create_dir_all(sub.path().join("app")).unwrap();
    let history = GixHistory::new(sub.path().join("app"), &config());
    let show = history.show(&show_query(&c2.to_string(), true)).unwrap();
    assert_eq!((show.omitted_files, show.stat.as_str()), (1, ""));
    // A commit with no change under the root is still not part of it.
    let c3 = commit(
        &repo,
        "HEAD",
        "Other\n",
        DAY1 + 2 * DAY,
        &[c2],
        &[("top.txt", b"t\n")],
    );
    assert!(matches!(
        history.show(&show_query(&c3.to_string(), false)),
        Err(GitError::NotFound(_))
    ));
}

/// Commits by two authors with distinct subjects, bodies, and days.
fn filter_fixture() -> (tempfile::TempDir, Vec<gix::ObjectId>) {
    let dir = tempfile::tempdir().unwrap();
    let repo = gix::init(dir.path()).unwrap();
    let ada = ("Ada Lovelace", "ada@example.com");
    let grace = ("Grace Hopper", "grace@navy.example");
    let c1 = commit_by(
        &repo,
        "HEAD",
        "Add Parser\n",
        DAY1,
        &[],
        &[("src/p.rs", b"1\n")],
        ada,
    );
    let c2 = commit_by(
        &repo,
        "HEAD",
        "Tidy\n\nThe PARSER got simpler.\n",
        DAY1 + DAY,
        &[c1],
        &[("docs/t.md", b"t\n")],
        grace,
    );
    let c3 = commit_by(
        &repo,
        "HEAD",
        "Fix parser bug\n",
        DAY1 + 2 * DAY,
        &[c2],
        &[("src/p.rs", b"2\n")],
        grace,
    );
    let c4 = commit_by(
        &repo,
        "HEAD",
        "Update docs\n",
        DAY1 + 3 * DAY,
        &[c3],
        &[("docs/t.md", b"u\n")],
        ada,
    );
    (dir, vec![c4, c3, c2, c1])
}

#[test]
fn text_filters_are_case_insensitive_and_literal() {
    let (dir, _) = filter_fixture();
    let history = GixHistory::new(dir.path(), &config());
    let grep = |text| {
        log_with(
            &history,
            LogRequest {
                grep: Some(text),
                ..Default::default()
            },
        )
        .unwrap()
    };
    // Subject and body, any case, newest first.
    assert_eq!(
        subjects(&grep("parser")),
        ["Fix parser bug", "Tidy", "Add Parser"]
    );
    assert_eq!(subjects(&grep("SIMPLER")), ["Tidy"]);
    assert!(grep("nothing like this").commits.is_empty());
    // Never a pattern.
    assert!(grep("pars.*").commits.is_empty());
    assert!(grep(".*").commits.is_empty());

    let author = |text| {
        log_with(
            &history,
            LogRequest {
                author: Some(text),
                ..Default::default()
            },
        )
        .unwrap()
    };
    assert_eq!(subjects(&author("grace")), ["Fix parser bug", "Tidy"]);
    assert_eq!(
        subjects(&author("NAVY.example")),
        ["Fix parser bug", "Tidy"]
    );
    assert_eq!(subjects(&author("ada@")), ["Update docs", "Add Parser"]);
    // The email is matched but never printed.
    let out = author("navy.example");
    assert!(out.commits.iter().all(|c| c.author == "Grace Hopper"));
}

#[test]
fn dates_compare_commit_time_with_inclusive_bounds() {
    let (dir, _) = filter_fixture();
    let history = GixHistory::new(dir.path(), &config());
    let range = |since, until| {
        log_with(
            &history,
            LogRequest {
                since,
                until,
                ..Default::default()
            },
        )
        .unwrap()
    };
    // DAY1 is 2026-10-01T10:00Z, so the commits fall on Oct 1, 2, 3, 4.
    assert_eq!(
        subjects(&range(Some("2026-10-02"), Some("2026-10-03"))),
        ["Fix parser bug", "Tidy"]
    );
    // A date-only until includes the whole day (the commit is at 10:00).
    assert_eq!(subjects(&range(None, Some("2026-10-01"))), ["Add Parser"]);
    assert_eq!(subjects(&range(Some("2026-10-04"), None)), ["Update docs"]);
    // Exact RFC 3339 bounds are inclusive.
    assert_eq!(
        subjects(&range(
            Some("2026-10-02T10:00:00Z"),
            Some("2026-10-02T10:00:00Z")
        )),
        ["Tidy"]
    );
    assert_eq!(
        subjects(&range(
            Some("2026-10-02T12:00:00+02:00"),
            Some("2026-10-02T10:00:00Z")
        )),
        ["Tidy"]
    );
    assert!(range(Some("2026-10-05"), None).commits.is_empty());
}

#[test]
fn filters_combine_and_page_with_skip() {
    let (dir, _) = filter_fixture();
    let history = GixHistory::new(dir.path(), &config());
    let combined = log_with(
        &history,
        LogRequest {
            path: Some("src"),
            grep: Some("PARSER"),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(subjects(&combined), ["Fix parser bug", "Add Parser"]);
    let all = log_with(
        &history,
        LogRequest {
            author: Some("ada"),
            path: Some("docs"),
            since: Some("2026-10-01"),
            until: Some("2026-10-31"),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(subjects(&all), ["Update docs"]);

    // Paging over the three "parser" matches, two at a time.
    let page = |skip| {
        log_with(
            &history,
            LogRequest {
                count: Some(2),
                skip: Some(skip),
                grep: Some("parser"),
                ..Default::default()
            },
        )
        .unwrap()
    };
    let first = page(0);
    assert_eq!(subjects(&first), ["Fix parser bug", "Tidy"]);
    assert!(first.more);
    let second = page(2);
    assert_eq!(subjects(&second), ["Add Parser"]);
    assert!(!second.more);
    // Exactly at the end, and past it.
    let exact = log_with(
        &history,
        LogRequest {
            count: Some(1),
            skip: Some(2),
            grep: Some("parser"),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!((subjects(&exact), exact.more), (vec!["Add Parser"], false));
    assert!(page(3).commits.is_empty() && !page(3).more);
    // Unfiltered paging, and `more` when a skipped page leaves a remainder.
    let skip1 = log_with(
        &history,
        LogRequest {
            count: Some(2),
            skip: Some(1),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(subjects(&skip1), ["Fix parser bug", "Tidy"]);
    assert!(skip1.more);

    // Through the toolbox, the hint names the paging arguments.
    let toolbox = GitToolbox::new(Arc::new(GixHistory::new(dir.path(), &config())), config());
    let response = toolbox.call(GIT_LOG, json!({"count": 1, "skip": 1, "grep": "parser"}));
    assert!(response.text.contains("Tidy"), "{}", response.text);
    assert!(
        !response.text.contains("Fix parser bug"),
        "{}",
        response.text
    );
    assert!(response.text.contains("`skip`") && response.text.contains("`grep`"));
    let bad = toolbox.call(GIT_LOG, json!({"grep": "x", "regex": true}));
    assert!(bad.is_error, "unknown arguments are rejected: {}", bad.text);
}

#[test]
fn a_root_commit_and_a_merge_are_diffed_against_the_first_parent() {
    let fx = fixture();
    let history = GixHistory::new(fx.dir.path(), &config());
    let root = history
        .show(&show_query(&fx.ids[5].to_string(), false))
        .unwrap();
    assert!(root.stat.contains("a/one.txt | +1 -0"), "{}", root.stat);
    assert!(root.stat.contains("docs/readme.md"), "{}", root.stat);
    let merge = history
        .show(&show_query(&fx.ids[0].to_string(), false))
        .unwrap();
    assert!(merge.stat.contains("side.txt | +1 -0"), "{}", merge.stat);
    assert!(!merge.stat.contains("a/one.txt"), "{}", merge.stat);
}

#[test]
fn hash_resolution_is_exact_not_a_revision_lookup() {
    let fx = fixture();
    let history = GixHistory::new(fx.dir.path(), &config());
    let full = fx.ids[3].to_string();
    // Full and short ids resolve; uppercase is normalised by ShowQuery.
    assert_eq!(
        history.show(&show_query(&full, false)).unwrap().commit.hash,
        full
    );
    assert_eq!(
        history
            .show(&show_query(&full[..7], false))
            .unwrap()
            .commit
            .hash,
        full
    );
    assert_eq!(
        history
            .show(&show_query(&full[..12].to_ascii_uppercase(), false))
            .unwrap()
            .commit
            .hash,
        full
    );
    // Unknown and non-commit objects are not found; longer than SHA-1 never
    // passes validation.
    assert!(ShowQuery::new(&"a".repeat(64), false).is_err());
    for missing in [
        "0123456789abcdef".to_owned(),
        "0123456789abcdef0123456789abcdef01234567".to_owned(),
    ] {
        let result = history.show(&show_query(&missing, false));
        assert!(
            matches!(result, Err(GitError::NotFound(_))),
            "{missing}: {result:?}"
        );
    }
    let tree = fx
        .repo
        .find_commit(fx.ids[3])
        .unwrap()
        .tree_id()
        .unwrap()
        .to_string();
    let result = history.show(&show_query(&tree, false));
    assert!(matches!(result, Err(GitError::NotFound(_))), "{result:?}");
    let blob = fx.repo.write_blob("one\n").unwrap().to_string();
    let result = history.show(&show_query(&blob[..10], false));
    assert!(matches!(result, Err(GitError::NotFound(_))), "{result:?}");
}

#[test]
fn an_ambiguous_prefix_is_reported_without_candidates() {
    let fx = fixture();
    // Find two commit objects whose ids share their first seven hex digits.
    let tree = fx.repo.empty_tree().id;
    let sig = signature(DAY1, "Ada Lovelace", "ada@example.com");
    let make = |n: u64| gix::objs::Commit {
        tree,
        parents: Default::default(),
        author: sig.clone(),
        committer: sig.clone(),
        encoding: None,
        message: format!("collide {n}\n").into(),
        extra_headers: Default::default(),
    };
    let mut seen: HashMap<String, u64> = HashMap::new();
    let (first, second) = (0u64..)
        .find_map(|n| {
            let mut bytes = Vec::new();
            make(n).write_to(&mut bytes).unwrap();
            let id =
                gix::objs::compute_hash(gix::hash::Kind::Sha1, gix::objs::Kind::Commit, &bytes)
                    .unwrap();
            let prefix = id.to_string()[..7].to_owned();
            seen.insert(prefix, n).map(|previous| (previous, n))
        })
        .unwrap();
    let a = fx.repo.write_object(make(first)).unwrap().to_string();
    let b = fx.repo.write_object(make(second)).unwrap().to_string();
    assert_eq!(a[..7], b[..7]);
    let history = GixHistory::new(fx.dir.path(), &config());
    let result = history.show(&show_query(&a[..7], false));
    assert_eq!(result, Err(GitError::Ambiguous));
    let text = GitError::Ambiguous.to_string();
    assert!(!text.contains(&a) && !text.contains(&b));
    // A longer prefix disambiguates, though the commit is outside HEAD's
    // history it is still a commit; its tree is empty so it has no changes.
    let result = history.show(&show_query(&a, false)).unwrap();
    assert_eq!(result.commit.hash, a);
}

#[test]
fn a_subdirectory_root_sees_only_its_own_history() {
    let fx = fixture();
    std::fs::create_dir_all(fx.dir.path().join("a")).unwrap();
    let history = GixHistory::new(fx.dir.path().join("a"), &config());
    assert_eq!(history.repository_subpath().unwrap(), "a");

    let scoped = log(&history, None).unwrap();
    assert_eq!(subjects(&scoped), ["Add files", "Extend a", "Add a"]);

    // Paths are root-relative and changes outside the root are left out.
    let show = history
        .show(&show_query(&scoped.commits[0].hash, true))
        .unwrap();
    assert!(show.stat.contains("deep/nested/x.rs"), "{}", show.stat);
    assert!(!show.stat.contains("a/deep"), "{}", show.stat);
    assert!(!show.stat.contains(".env"), "{}", show.stat);
    assert!(!show.stat.contains("bin.dat"), "{}", show.stat);
    assert!(show.stat.contains("1 file changed"), "{}", show.stat);
    assert!(
        show.patch
            .unwrap()
            .starts_with("diff --git a/deep/nested/x.rs")
    );

    // A commit touching nothing under the root is outside its history.
    let outside = history.show(&show_query(&fx.ids[4].to_string(), true));
    assert!(matches!(outside, Err(GitError::NotFound(_))), "{outside:?}");

    // `path` is relative to the root.
    assert!(log(&history, Some("b")).unwrap().commits.is_empty());
    assert_eq!(
        subjects(&log(&history, Some("deep")).unwrap()),
        ["Add files"]
    );
}

#[test]
fn identity_is_head_and_subpath() {
    let fx = fixture();
    let top = GixHistory::new(fx.dir.path(), &config());
    let identity = top.identity().unwrap();
    assert_eq!(identity.commit_hash, fx.ids[0].to_string());
    assert_eq!(identity.subpath, "");
    assert_eq!(top.head_commit().unwrap(), fx.ids[0].to_string());

    std::fs::create_dir_all(fx.dir.path().join("a/deep")).unwrap();
    let nested = GixHistory::new(fx.dir.path().join("a/deep"), &config());
    let identity = nested.identity().unwrap();
    assert_eq!(identity.subpath, "a/deep");
    assert_eq!(identity.commit_hash, fx.ids[0].to_string());
}

#[test]
fn a_repository_without_commits_has_an_empty_log_and_no_identity() {
    let dir = tempfile::tempdir().unwrap();
    gix::init(dir.path()).unwrap();
    let history = GixHistory::new(dir.path(), &config());
    let empty = log(&history, None).unwrap();
    assert!(empty.commits.is_empty() && !empty.more);
    assert!(history.head_commit().is_err());
    assert_eq!(history.identity(), None);
    let missing = history.show(&show_query("abcdef1", false));
    assert!(matches!(missing, Err(GitError::NotFound(_))), "{missing:?}");
}

#[test]
fn a_folder_outside_any_repository_is_reported_not_failed() {
    let dir = tempfile::tempdir().unwrap();
    let history = GixHistory::new(dir.path(), &config());
    assert_eq!(log(&history, None), Err(GitError::NotARepository));
    assert_eq!(
        history.show(&show_query("abcdef1", false)),
        Err(GitError::NotARepository)
    );
    assert_eq!(history.identity(), None);

    let toolbox = GitToolbox::new(Arc::new(history), config());
    let response = toolbox.call(GIT_LOG, json!({}));
    assert!(response.is_error);
    assert!(
        response.text.contains("not in a git repository"),
        "{}",
        response.text
    );
    assert!(!response.text.contains(dir.path().to_str().unwrap()));
}

#[test]
fn a_missing_root_is_not_a_repository() {
    let dir = tempfile::tempdir().unwrap();
    let history = GixHistory::new(dir.path().join("does-not-exist"), &config());
    assert_eq!(log(&history, None), Err(GitError::NotARepository));
}

#[test]
fn bodies_and_patches_are_capped() {
    let dir = tempfile::tempdir().unwrap();
    let repo = gix::init(dir.path()).unwrap();
    let big: String = (0..400).map(|n| format!("line {n}\n")).collect();
    let body = "word ".repeat(200);
    commit(
        &repo,
        "HEAD",
        &format!("Big change\n\n{body}\n"),
        DAY1,
        &[],
        &[("big.txt", big.as_bytes())],
    );
    let small = GitToolConfig {
        max_log_body_bytes: 100,
        max_patch_bytes: 300,
        ..config()
    };
    let history = GixHistory::new(dir.path(), &small);
    let commits = log(&history, None).unwrap().commits;
    assert!(commits[0].body.len() <= 101, "{}", commits[0].body.len());
    assert!(!commits[0].body.is_empty());
    // The toolbox still sees that the body was cut.
    let toolbox = GitToolbox::new(Arc::new(GixHistory::new(dir.path(), &small)), small.clone());
    let response = toolbox.call(GIT_LOG, json!({}));
    assert!(
        response.text.contains("[message truncated]"),
        "{}",
        response.text
    );

    let show = history.show(&show_query(&commits[0].hash, true)).unwrap();
    let patch = show.patch.unwrap();
    assert!(patch.len() <= 300, "{}", patch.len());
    assert!(show.truncated);
    assert!(patch.starts_with("diff --git a/big.txt b/big.txt"));
    // Without a patch the cap is not hit.
    let show = history.show(&show_query(&commits[0].hash, false)).unwrap();
    assert!(!show.truncated);
    assert!(show.stat.contains("big.txt | +400 -0"), "{}", show.stat);
}

#[cfg(unix)]
#[test]
fn repository_diff_drivers_never_run() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("DRIVER-RAN");
    let script = dir.path().join("driver.sh");
    std::fs::write(
        &script,
        format!("#!/bin/sh\ntouch '{}'\ncat \"$1\"\n", marker.display()),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

    let repo = gix::init(dir.path()).unwrap();
    let config_path = repo.git_dir().join("config");
    let mut text = std::fs::read_to_string(&config_path).unwrap();
    text.push_str(&format!(
        "[diff \"evil\"]\n\ttextconv = {0}\n\tcommand = {0}\n[core]\n\tfsmonitor = {0}\n",
        script.display()
    ));
    std::fs::write(&config_path, text).unwrap();
    // Reopen so the configuration is the one on disk.
    drop(repo);
    let repo = gix::open(dir.path()).unwrap();
    let first = commit(
        &repo,
        "HEAD",
        "Add file\n",
        DAY1,
        &[],
        &[(".gitattributes", b"* diff=evil\n"), ("file.txt", b"one\n")],
    );
    let second = commit(
        &repo,
        "HEAD",
        "Change file\n",
        DAY1 + DAY,
        &[first],
        &[("file.txt", b"one\ntwo\n")],
    );

    let history = GixHistory::new(dir.path(), &config());
    let show = history
        .show(&show_query(&second.to_string(), true))
        .unwrap();
    let patch = show.patch.unwrap();
    assert!(patch.contains("+two"), "{patch}");
    assert!(show.stat.contains("file.txt | +1 -0"), "{}", show.stat);
    let root = history.show(&show_query(&first.to_string(), true)).unwrap();
    assert!(root.patch.unwrap().contains("+one"));
    assert!(log(&history, None).unwrap().commits.len() == 2);
    assert!(history.identity().is_some());
    assert!(!Path::new(&marker).exists(), "a repository driver ran");
}
