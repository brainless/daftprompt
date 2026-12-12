//! Git toolbox tests over an in-memory double: argument validation, the
//! ledger, and the call cap. The `GixHistory` backend (repositories, missing
//! and non-repository paths) is covered by `gix_history.rs`. No git binary and
//! no credentials.

use std::sync::Arc;

use daftprompt_core::git_tools::{
    GIT_LOG, GIT_SHOW, GitToolConfig, GitToolbox, InMemoryGit, MemoryCommit,
};
use serde_json::json;

fn config() -> GitToolConfig {
    GitToolConfig::default()
}

#[test]
fn the_toolbox_rejects_bad_arguments_and_runs_no_history_call() {
    // A double that fails every call proves validation happens first.
    let toolbox = GitToolbox::new(Arc::new(InMemoryGit::not_a_repository()), config());
    for (tool, args) in [
        (GIT_LOG, json!({"since": "--output=/tmp/x"})),
        (GIT_LOG, json!({"path": "../outside"})),
        (GIT_LOG, json!({"path": "/etc/passwd"})),
        (GIT_LOG, json!({"count": 0})),
        (GIT_LOG, json!({"since": "2 weeks ago"})),
        (GIT_LOG, json!({"since": "1700000000"})),
        (GIT_LOG, json!({"until": "@1700000000"})),
        (
            GIT_LOG,
            json!({"since": "2026-10-02", "until": "2026-10-01"}),
        ),
        (GIT_LOG, json!({"grep": ""})),
        (GIT_LOG, json!({"grep": "a\nb"})),
        (GIT_LOG, json!({"grep": "x".repeat(101)})),
        (GIT_LOG, json!({"author": "  "})),
        (GIT_LOG, json!({"skip": 501})),
        (GIT_LOG, json!({"skip": -1})),
        (GIT_LOG, json!({"path": ".env"})),
        (GIT_LOG, json!({"path": ".hidden/x"})),
        (GIT_LOG, json!({"regex": "a.*"})),
        (GIT_SHOW, json!({"hash": "a".repeat(41)})),
        (GIT_SHOW, json!({"hash": "HEAD"})),
        (GIT_SHOW, json!({"hash": "--stat"})),
        (GIT_SHOW, json!({})),
        ("git_push", json!({})),
    ] {
        let response = toolbox.call(tool, args.clone());
        assert!(response.is_error, "{tool} {args}");
        assert!(response.text.starts_with("error: "), "{}", response.text);
    }
    assert_eq!(
        toolbox.problem(),
        None,
        "rejected arguments are not a git problem"
    );
}

#[test]
fn the_ledger_records_returned_commits_and_the_call_cap_applies() {
    let hash_a = "a".repeat(40);
    let hash_b = format!("{}{}", "ab", "c".repeat(38));
    let history = InMemoryGit::new(vec![
        MemoryCommit::new(&hash_a, "Newest"),
        MemoryCommit::new(&hash_b, "Older"),
    ]);
    let config = GitToolConfig {
        max_tool_calls: 3,
        ..GitToolConfig::default()
    };
    let toolbox = GitToolbox::new(Arc::new(history), config);

    let response = toolbox.call(GIT_LOG, json!({"count": 1}));
    assert!(!response.is_error);
    assert!(response.text.contains(&hash_a));
    assert!(response.text.contains("[truncated"), "{}", response.text);
    // Only the commit that was shown is citable.
    assert_eq!(toolbox.recorder().commits().len(), 1);
    assert!(toolbox.recorder().resolve_commit(&hash_a[..7]).is_ok());
    assert!(toolbox.recorder().resolve_commit(&hash_b[..7]).is_err());

    toolbox.call(GIT_SHOW, json!({"hash": &hash_b[..8], "patch": true}));
    assert_eq!(toolbox.recorder().commits().len(), 2);

    toolbox.call(GIT_LOG, json!({}));
    let over = toolbox.call(GIT_LOG, json!({}));
    assert!(over.is_error);
    assert!(over.text.contains("limit"), "{}", over.text);
    assert_eq!(toolbox.recorder().call_count(), 4);
}

#[test]
fn the_double_applies_every_log_filter_and_records_the_arguments() {
    let day = 86_400;
    let t0 = 1_790_848_800; // 2026-10-01T10:00:00Z
    let hash = |c: &str| c.repeat(40);
    let history = InMemoryGit::new(vec![
        MemoryCommit::new(&hash("d"), "Update docs")
            .at(t0 + 3 * day)
            .files(&["docs/t.md"]),
        MemoryCommit::new(&hash("c"), "Fix parser bug")
            .at(t0 + 2 * day)
            .author("Grace Hopper", "grace@navy.example")
            .files(&["src/p.rs"]),
        MemoryCommit::new(&hash("b"), "Tidy")
            .body("The PARSER got simpler.")
            .at(t0 + day)
            .author("Grace Hopper", "grace@navy.example")
            .files(&["docs/t.md"]),
        MemoryCommit::new(&hash("a"), "Add Parser")
            .at(t0)
            .files(&["src/p.rs"]),
    ]);
    let toolbox = GitToolbox::new(Arc::new(history), config());
    let subjects = |args: serde_json::Value| -> Vec<String> {
        let response = toolbox.call(GIT_LOG, args);
        assert!(!response.is_error, "{}", response.text);
        response
            .text
            .lines()
            .filter(|l| l.contains(" | "))
            .map(|l| l.rsplit(" | ").next().unwrap().to_owned())
            .collect()
    };
    assert_eq!(
        subjects(json!({"grep": "parser"})),
        ["Fix parser bug", "Tidy", "Add Parser"]
    );
    assert_eq!(
        subjects(json!({"author": "NAVY"})),
        ["Fix parser bug", "Tidy"]
    );
    assert_eq!(
        subjects(json!({"since": "2026-10-02", "until": "2026-10-03"})),
        ["Fix parser bug", "Tidy"]
    );
    assert_eq!(
        subjects(json!({"grep": "parser", "path": "src", "skip": 1})),
        ["Add Parser"]
    );
    let page = toolbox.call(GIT_LOG, json!({"count": 1, "skip": 1, "grep": "parser"}));
    assert!(page.text.contains("[truncated"), "{}", page.text);
    let last = toolbox.call(GIT_LOG, json!({"count": 1, "skip": 2, "grep": "parser"}));
    assert!(!last.text.contains("[truncated"), "{}", last.text);

    // The recorder keeps the arguments as sent, so a replay repeats them.
    let calls = toolbox.recorder().calls();
    let recorded = calls
        .iter()
        .find(|c| c.args.get("skip") == Some(&json!(1)) && c.args.get("count").is_some())
        .unwrap();
    assert_eq!(
        recorded.args,
        json!({"count": 1, "skip": 1, "grep": "parser"})
    );
    let replay = GitToolbox::new(
        Arc::new(InMemoryGit::new(vec![
            MemoryCommit::new(&hash("c"), "Fix parser bug").at(t0 + 2 * day),
            MemoryCommit::new(&hash("b"), "Tidy")
                .body("parser")
                .at(t0 + day),
        ])),
        config(),
    )
    .call(GIT_LOG, recorded.args.clone());
    assert!(replay.text.contains("Tidy"), "{}", replay.text);
}

#[test]
fn show_reports_hidden_files_as_a_count_only() {
    let hash = "e".repeat(40);
    let history = InMemoryGit::new(vec![
        MemoryCommit::new(&hash, "Mixed")
            .files(&[".env", ".hidden/y.txt", "sub/.env.local", "src/a.rs"])
            .stat(" src/a.rs | +1 -0"),
        MemoryCommit::new(&"f".repeat(40), "Secrets only").files(&[".env"]),
    ]);
    let toolbox = GitToolbox::new(Arc::new(history), config());
    let response = toolbox.call(GIT_SHOW, json!({"hash": hash}));
    assert!(!response.is_error, "{}", response.text);
    assert!(response.text.contains("src/a.rs"));
    assert!(
        response
            .text
            .contains("3 changed file(s) hidden by the path policy")
    );
    assert!(!response.text.contains(".env") && !response.text.contains(".hidden"));
    let only = toolbox.call(GIT_SHOW, json!({"hash": "f".repeat(40)}));
    assert!(only.text.contains("(no visible changes)"), "{}", only.text);
    assert!(
        only.text.contains("1 changed file(s) hidden"),
        "{}",
        only.text
    );
}
