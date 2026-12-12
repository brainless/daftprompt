//! Read-only git history tools: `git_log` and `git_show`.
//!
//! The tools are independent of any agent, like [`crate::project_tools`].
//! Layers:
//!
//! - [`GitHistory`]: a small backend trait taking only validated, typed
//!   queries ([`LogQuery`], [`ShowQuery`]). [`GixHistory`] reads the repository in
//!   process with `gix` (no `git` binary); [`InMemoryGit`] is a test double.
//! - [`GitToolbox`]: one per agent run. It owns the per-run call cap, the
//!   result caps and truncation markers, the text the model sees, and the
//!   shared [`ToolRecorder`] ledger, which also records every commit hash a
//!   call returned so Rust can validate commit citations. Errors become
//!   tool-result text; they never fail the run.
//! - [`git_rig_tools`]: thin Rig `PortableTool` adapters over a toolbox.
//!
//! Not being in a repository is reported to the model
//! and exposed through [`GitToolbox::problem`]; it is not an error.

mod gix;
mod memory;
mod rig_adapter;
mod toolbox;

pub use gix::GixHistory;
pub use memory::{InMemoryGit, MemoryCommit};
pub use rig_adapter::{GitLogTool, GitShowTool, RigGitTools, git_rig_tools};
pub use toolbox::{GitProblem, GitToolbox};

use crate::project_tools::check_relative_path;

/// Tool names, as seen by the model and recorded in `RecordedCall::name`.
pub const GIT_LOG: &str = "git_log";
pub const GIT_SHOW: &str = "git_show";

/// Caps for the git tools. All limits are enforced in Rust.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitToolConfig {
    /// Total tool calls per run (including rejected and failed ones).
    pub max_tool_calls: usize,
    /// Commits `git_log` returns when `count` is absent.
    pub default_log_commits: usize,
    /// Upper bound of `count`; larger values are lowered to it.
    pub max_log_commits: usize,
    /// Bytes of one commit body shown by `git_log`.
    pub max_log_body_bytes: usize,
    /// Bytes of the patch `git_show` returns when a patch is requested.
    pub max_patch_bytes: usize,
    /// Output bytes of any one call.
    pub max_output_bytes: usize,
    /// Commits `GixHistory::log` examines before it stops and reports
    /// `more`; bounds the work of one call on a long history.
    pub max_scan_commits: usize,
    /// Upper bound of `git_log`'s `skip` (paging depth); larger values are
    /// rejected, not lowered.
    pub max_log_skip: usize,
    /// Longest `grep` or `author` filter, in bytes.
    pub max_filter_bytes: usize,
}

impl GitToolConfig {
    /// Every limit, for the agent's cache key.
    pub(crate) fn cache_settings(&self) -> serde_json::Value {
        serde_json::json!({
            "max_tool_calls": self.max_tool_calls,
            "default_log_commits": self.default_log_commits,
            "max_log_commits": self.max_log_commits,
            "max_log_body_bytes": self.max_log_body_bytes,
            "max_patch_bytes": self.max_patch_bytes,
            "max_output_bytes": self.max_output_bytes,
            "max_scan_commits": self.max_scan_commits,
            "max_log_skip": self.max_log_skip,
            "max_filter_bytes": self.max_filter_bytes,
        })
    }
}

impl Default for GitToolConfig {
    fn default() -> Self {
        Self {
            max_tool_calls: 12,
            default_log_commits: 20,
            max_log_commits: 50,
            max_log_body_bytes: 600,
            max_patch_bytes: 16 * 1024,
            max_output_bytes: 32 * 1024,
            max_scan_commits: 2000,
            max_log_skip: 500,
            max_filter_bytes: 100,
        }
    }
}

/// Why a git call produced no result. Rendered to the model as
/// `error: <message>`; messages never contain absolute paths.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GitError {
    #[error("invalid arguments: {0}")]
    InvalidArgument(String),
    #[error("this project is not in a git repository, so there is no history to read")]
    NotARepository,
    #[error("that hash prefix matches more than one object; use more characters")]
    Ambiguous,
    #[error("not found: {0}")]
    NotFound(String),
    #[error("git failed: {0}")]
    Failed(String),
}

/// Where a project root sits in a Git history: the full `HEAD` commit hash
/// and the root's repository-relative path. Never a branch name or an
/// abbreviated hash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoIdentity {
    pub commit_hash: String,
    /// `/`-separated, no trailing slash; empty when the root is the top.
    pub subpath: String,
}

/// The raw, unvalidated arguments of a `git_log` call.
#[derive(Debug, Clone, Copy, Default)]
pub struct LogRequest<'a> {
    pub count: Option<usize>,
    pub skip: Option<usize>,
    pub grep: Option<&'a str>,
    pub author: Option<&'a str>,
    pub since: Option<&'a str>,
    pub until: Option<&'a str>,
    pub path: Option<&'a str>,
}

/// A validated `git_log` query.
///
/// The fields are private: the only way to build one is [`LogQuery::new`],
/// which is where every argument rule lives. Backends therefore never see an
/// unvalidated value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogQuery {
    count: usize,
    skip: usize,
    /// Lowercased literal substring of subject and body.
    grep: Option<String>,
    /// Lowercased substring of author name or email.
    author: Option<String>,
    /// Inclusive lower bound, Unix seconds (committer time).
    since: Option<i64>,
    /// Inclusive upper bound, Unix seconds (committer time).
    until: Option<i64>,
    pathspec: Option<String>,
}

impl LogQuery {
    /// Validate the model's arguments.
    ///
    /// - `count`: positive; absent means the default; above the maximum it is
    ///   lowered to it.
    /// - `skip`: at most `max_log_skip` (rejected above it); for paging.
    /// - `grep`, `author`: non-empty after trimming, at most `max_filter_bytes`,
    ///   no control characters; literal, case-insensitive substrings, never
    ///   patterns.
    /// - `since`, `until`: absolute `YYYY-MM-DD` or RFC 3339 only. A date-only
    ///   `since` is the start of that day (UTC), a date-only `until` its last
    ///   second. `since` after `until` is rejected.
    /// - `path`: a root-relative path with no `..`, no absolute form, no
    ///   hidden or `.env` component, and no leading `-` or `:` (pathspec magic).
    pub fn new(request: &LogRequest<'_>, config: &GitToolConfig) -> Result<Self, GitError> {
        let count = match request.count {
            None => config.default_log_commits,
            Some(0) => {
                return Err(GitError::InvalidArgument("count must be at least 1".into()));
            }
            Some(n) => n,
        }
        .min(config.max_log_commits.max(1));
        let skip = request.skip.unwrap_or(0);
        if skip > config.max_log_skip {
            return Err(GitError::InvalidArgument(format!(
                "skip must be at most {}",
                config.max_log_skip
            )));
        }
        let grep = filter_text("grep", request.grep, config)?;
        let author = filter_text("author", request.author, config)?;
        let since = match request.since.map(str::trim).filter(|s| !s.is_empty()) {
            None => None,
            Some(value) => Some(parse_date("since", value, false)?),
        };
        let until = match request.until.map(str::trim).filter(|s| !s.is_empty()) {
            None => None,
            Some(value) => Some(parse_date("until", value, true)?),
        };
        if let (Some(since), Some(until)) = (since, until)
            && since > until
        {
            return Err(GitError::InvalidArgument(
                "since must not be later than until".into(),
            ));
        }
        let pathspec = match request.path.map(str::trim).filter(|p| !p.is_empty()) {
            None => None,
            Some(value) => validate_pathspec(value)?,
        };
        Ok(Self {
            count,
            skip,
            grep,
            author,
            since,
            until,
            pathspec,
        })
    }

    /// Maximum commits to return (at least 1).
    pub fn count(&self) -> usize {
        self.count
    }

    /// Matching commits to leave out before the first returned one.
    pub fn skip(&self) -> usize {
        self.skip
    }

    /// Lowercased `grep` text.
    pub fn grep(&self) -> Option<&str> {
        self.grep.as_deref()
    }

    /// Lowercased `author` text.
    pub fn author(&self) -> Option<&str> {
        self.author.as_deref()
    }

    /// Inclusive lower bound in Unix seconds.
    pub fn since(&self) -> Option<i64> {
        self.since
    }

    /// Inclusive upper bound in Unix seconds.
    pub fn until(&self) -> Option<i64> {
        self.until
    }

    /// Normalized root-relative path; `None` means the whole root.
    pub fn pathspec(&self) -> Option<&str> {
        self.pathspec.as_deref()
    }

    /// Whether a commit made at `seconds` (committer time) is in range.
    pub fn time_matches(&self, seconds: i64) -> bool {
        self.since.is_none_or(|since| seconds >= since)
            && self.until.is_none_or(|until| seconds <= until)
    }

    /// Whether the `grep` and `author` filters accept a commit. `message` is
    /// the subject and body.
    pub fn text_matches(&self, message: &str, author_name: &str, author_email: &str) -> bool {
        self.grep
            .as_deref()
            .is_none_or(|grep| message.to_lowercase().contains(grep))
            && self.author.as_deref().is_none_or(|needle| {
                author_name.to_lowercase().contains(needle)
                    || author_email.to_lowercase().contains(needle)
            })
    }
}

/// A validated `git_show` query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShowQuery {
    hash: String,
    patch: bool,
}

impl ShowQuery {
    /// `hash` must be 7 to 40 hex characters (a full SHA-1 id or an
    /// abbreviation); it is lowercased. SHA-256 repositories are out of scope.
    pub fn new(hash: &str, patch: bool) -> Result<Self, GitError> {
        let hash = hash.trim().to_ascii_lowercase();
        if hash.len() < 7 || hash.len() > 40 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(GitError::InvalidArgument(
                "hash must be 7 to 40 hexadecimal characters".into(),
            ));
        }
        Ok(Self { hash, patch })
    }

    pub fn hash(&self) -> &str {
        &self.hash
    }

    /// Whether the diff itself is wanted, not only the stat.
    pub fn patch(&self) -> bool {
        self.patch
    }
}

fn filter_text(
    name: &str,
    value: Option<&str>,
    config: &GitToolConfig,
) -> Result<Option<String>, GitError> {
    let Some(value) = value else {
        return Ok(None);
    };
    if value.chars().any(char::is_control) {
        return Err(GitError::InvalidArgument(format!(
            "{name} must not contain control characters"
        )));
    }
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(GitError::InvalidArgument(format!(
            "{name} must not be empty; leave it out instead"
        )));
    }
    if trimmed.len() > config.max_filter_bytes {
        return Err(GitError::InvalidArgument(format!(
            "{name} must be at most {} bytes",
            config.max_filter_bytes
        )));
    }
    Ok(Some(trimmed.to_lowercase()))
}

/// Parse `YYYY-MM-DD` or RFC 3339 (`YYYY-MM-DDTHH:MM:SS[.frac](Z|+HH:MM)`)
/// into Unix seconds. The shape is checked by hand before anything is
/// parsed, so epoch numbers, `@123`, and relative dates never get through. A
/// date-only value is midnight UTC, or the last second of the day when
/// `end_of_day`. Fractions are ignored (commits have whole seconds).
fn parse_date(name: &str, value: &str, end_of_day: bool) -> Result<i64, GitError> {
    let bad = || {
        GitError::InvalidArgument(format!(
            "{name} must be an absolute date: `2026-10-01` or `2026-10-01T12:00:00Z`              (RFC 3339); relative dates are not supported"
        ))
    };
    let b = value.as_bytes();
    let digits = |from: usize, len: usize| -> Option<i64> {
        let part = b.get(from..from + len)?;
        part.iter()
            .all(u8::is_ascii_digit)
            .then(|| part.iter().fold(0i64, |n, d| n * 10 + i64::from(d - b'0')))
    };
    if b.len() < 10 || b[4] != b'-' || b[7] != b'-' {
        return Err(bad());
    }
    let (year, month, day) = (
        digits(0, 4).ok_or_else(bad)?,
        digits(5, 2).ok_or_else(bad)?,
        digits(8, 2).ok_or_else(bad)?,
    );
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let month_days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return Err(bad()),
    };
    if !(1970..=9999).contains(&year) || day < 1 || day > month_days {
        return Err(bad());
    }
    // Days since 1970-01-01 (Howard Hinnant's civil-days algorithm).
    let y = if month <= 2 { year - 1 } else { year };
    let era = y / 400;
    let yoe = y - era * 400;
    let doy = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let midnight = days * 86_400;
    if b.len() == 10 {
        return Ok(if end_of_day {
            midnight + 86_399
        } else {
            midnight
        });
    }
    // Time of day.
    if b[10] != b'T' || b.get(13) != Some(&b':') || b.get(16) != Some(&b':') {
        return Err(bad());
    }
    let (hour, minute, second) = (
        digits(11, 2).ok_or_else(bad)?,
        digits(14, 2).ok_or_else(bad)?,
        digits(17, 2).ok_or_else(bad)?,
    );
    if hour > 23 || minute > 59 || second > 59 {
        return Err(bad());
    }
    let mut at = 19;
    if b.get(at) == Some(&b'.') {
        let start = at + 1;
        at = start;
        while b.get(at).is_some_and(u8::is_ascii_digit) {
            at += 1;
        }
        if at == start {
            return Err(bad());
        }
    }
    let offset = match &b[at..] {
        b"Z" => 0,
        [sign @ (b'+' | b'-'), ..] if b.len() == at + 6 && b[at + 3] == b':' => {
            let (h, m) = (
                digits(at + 1, 2).ok_or_else(bad)?,
                digits(at + 4, 2).ok_or_else(bad)?,
            );
            if h > 23 || m > 59 {
                return Err(bad());
            }
            let seconds = h * 3600 + m * 60;
            if *sign == b'-' { -seconds } else { seconds }
        }
        _ => return Err(bad()),
    };
    Ok(midnight + hour * 3600 + minute * 60 + second - offset)
}

fn validate_pathspec(value: &str) -> Result<Option<String>, GitError> {
    if value.len() > 256 || value.chars().any(char::is_control) {
        return Err(GitError::InvalidArgument("path is not a plain path".into()));
    }
    // Same rules as the file tools: no absolute paths, `..`, hidden
    // components, or `.env` files.
    let normalized = check_relative_path(value).map_err(|error| {
        GitError::InvalidArgument(error.to_string().replace("access denied: ", ""))
    })?;
    // Option-like or magic pathspecs (`:(top)`) could widen the scope.
    if normalized.starts_with('-') || normalized.starts_with(':') {
        return Err(GitError::InvalidArgument(
            "path must not start with `-` or `:`".into(),
        ));
    }
    Ok((!normalized.is_empty()).then_some(normalized))
}

/// One commit as `git` reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitCommit {
    /// Full lowercase hex commit id (40 or 64 characters).
    pub hash: String,
    pub author: String,
    /// Author date, strict ISO 8601.
    pub date: String,
    pub subject: String,
    /// The message after the subject; empty when there is none.
    pub body: String,
}

/// The result of a log query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitLog {
    /// Newest first, at most `query.count()`.
    pub commits: Vec<GitCommit>,
    /// More matching history exists than was returned.
    pub more: bool,
}

/// The result of a show query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitShow {
    pub commit: GitCommit,
    /// `--stat` of the commit, limited to the project root and to the files
    /// the path policy allows.
    pub stat: String,
    /// Changed files under the project root that the path policy hides
    /// (hidden components, `.env*`); they appear in neither stat nor patch,
    /// and their names are never reported.
    pub omitted_files: usize,
    /// The diff, when requested.
    pub patch: Option<String>,
    /// The patch was cut at the configured patch byte cap.
    pub truncated: bool,
}

/// A read-only view of a project's git history. Implementations bound their
/// own work; the toolbox enforces output caps. Methods are synchronous.
pub trait GitHistory: Send + Sync {
    /// Commits for the query, newest first. A repository without commits is
    /// an empty log, not an error.
    fn log(&self, query: &LogQuery) -> Result<GitLog, GitError>;
    /// One commit's message and stat (and patch when asked).
    fn show(&self, query: &ShowQuery) -> Result<GitShow, GitError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> GitToolConfig {
        GitToolConfig::default()
    }

    fn query(request: LogRequest<'_>) -> Result<LogQuery, GitError> {
        LogQuery::new(&request, &config())
    }

    #[test]
    fn log_query_defaults_and_clamps_the_count() {
        let q = query(LogRequest::default()).unwrap();
        assert_eq!(q.count(), 20);
        assert_eq!(q.skip(), 0);
        assert_eq!((q.since(), q.until(), q.pathspec()), (None, None, None));
        assert_eq!((q.grep(), q.author()), (None, None));
        let q = query(LogRequest {
            count: Some(5000),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(q.count(), 50);
        assert!(
            query(LogRequest {
                count: Some(0),
                ..Default::default()
            })
            .is_err()
        );
    }

    #[test]
    fn skip_is_bounded() {
        let with = |skip| {
            query(LogRequest {
                skip: Some(skip),
                ..Default::default()
            })
        };
        assert_eq!(with(0).unwrap().skip(), 0);
        assert_eq!(with(500).unwrap().skip(), 500);
        assert!(with(501).is_err());
    }

    #[test]
    fn grep_and_author_are_bounded_literal_text() {
        for field in ["grep", "author"] {
            let with = |text: &str| {
                query(match field {
                    "grep" => LogRequest {
                        grep: Some(text),
                        ..Default::default()
                    },
                    _ => LogRequest {
                        author: Some(text),
                        ..Default::default()
                    },
                })
            };
            let q = with("  Fix: (a|b)* [x]  ").unwrap();
            let got = q.grep().or(q.author()).unwrap();
            assert_eq!(got, "fix: (a|b)* [x]", "literal, trimmed, lowercased");
            assert!(with(&"a".repeat(100)).is_ok());
            for bad in [
                "",
                "   ",
                &"a".repeat(101),
                "a\nb",
                "a\nb",
                "tab\there",
                "nul\0",
                "esc\u{1b}[0m",
            ] {
                assert!(with(bad).is_err(), "{field} {bad:?}");
            }
            let bad = format!("{}\n", "x");
            assert!(
                with(&bad).is_err(),
                "trailing newline is a control character"
            );
        }
    }

    #[test]
    fn dates_are_absolute_only() {
        let since = |v: &str| {
            query(LogRequest {
                since: Some(v),
                ..Default::default()
            })
            .map(|q| q.since().unwrap())
        };
        assert_eq!(since("1970-01-02").unwrap(), 86_400);
        assert_eq!(since("2026-10-01").unwrap(), 1_790_812_800);
        assert_eq!(since("2026-10-01T10:00:00Z").unwrap(), 1_790_848_800);
        assert_eq!(since("2026-10-01T10:00:00.123Z").unwrap(), 1_790_848_800);
        assert_eq!(since("2026-10-01T12:00:00+02:00").unwrap(), 1_790_848_800);
        assert_eq!(since("2026-10-01T05:30:00-04:30").unwrap(), 1_790_848_800);
        assert_eq!(since("2024-02-29").unwrap(), 1_709_164_800, "leap day");
        for bad in [
            "2 weeks ago",
            "yesterday",
            "1700000000",
            "@1700000000",
            "2026-13-01",
            "2026-00-10",
            "2026-02-30",
            "2025-02-29",
            "2026-10-32",
            "1969-12-31",
            "2026-10-01T10:00:00",
            "2026-10-01 10:00:00Z",
            "2026-10-01T24:00:00Z",
            "2026-10-01T10:60:00Z",
            "2026-10-01T10:00:60Z",
            "2026-10-01T10:00:00.Z",
            "2026-10-01T10:00:00+0200",
            "2026-10-01T10:00:00+24:00",
            "2026-10-01Tx",
            "2026-10-01extra",
            "２０２６-10-01",
            "--output=/x",
            "-1",
        ] {
            assert!(since(bad).is_err(), "{bad:?}");
        }
        // Blank means absent.
        assert_eq!(
            query(LogRequest {
                since: Some("  "),
                ..Default::default()
            })
            .unwrap()
            .since(),
            None
        );
    }

    #[test]
    fn date_only_until_is_the_end_of_that_day() {
        let q = query(LogRequest {
            since: Some("2026-10-01"),
            until: Some("2026-10-01"),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(q.since(), Some(1_790_812_800));
        assert_eq!(q.until(), Some(1_790_812_800 + 86_399));
        assert!(q.time_matches(1_790_812_800 + 86_399));
        assert!(!q.time_matches(1_790_812_800 + 86_400));
        assert!(!q.time_matches(1_790_812_799));
        // An exact timestamp is not widened.
        let q = query(LogRequest {
            until: Some("2026-10-01T10:00:00Z"),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(q.until(), Some(1_790_848_800));
    }

    #[test]
    fn since_after_until_is_rejected() {
        let bad = query(LogRequest {
            since: Some("2026-10-02"),
            until: Some("2026-10-01"),
            ..Default::default()
        });
        assert!(bad.is_err());
        assert!(
            query(LogRequest {
                since: Some("2026-10-01T10:00:01Z"),
                until: Some("2026-10-01T10:00:00Z"),
                ..Default::default()
            })
            .is_err()
        );
        assert!(
            query(LogRequest {
                until: Some("not a date"),
                ..Default::default()
            })
            .is_err()
        );
    }

    #[test]
    fn text_filters_match_case_insensitively_in_name_or_email() {
        let q = query(LogRequest {
            grep: Some("Importer"),
            author: Some("EXAMPLE.com"),
            ..Default::default()
        })
        .unwrap();
        assert!(q.text_matches("Add the IMPORTER", "Ada", "ada@example.com"));
        assert!(!q.text_matches("Add the exporter", "Ada", "ada@example.com"));
        assert!(!q.text_matches("Add the importer", "Ada", "ada@other.org"));
    }

    #[test]
    fn pathspec_stays_inside_the_root() {
        let path = |p: &str| {
            query(LogRequest {
                path: Some(p),
                ..Default::default()
            })
        };
        assert_eq!(path("./src//auth").unwrap().pathspec(), Some("src/auth"));
        for bad in [
            "../etc",
            "/etc/passwd",
            "-p",
            ":(top)secret",
            ":!src",
            ".git/config",
            ".env",
            ".env.local",
            "a/.hidden/b",
            "a\0b",
            "a\nb",
        ] {
            assert!(path(bad).is_err(), "{bad:?}");
        }
        // The root itself is no restriction.
        assert_eq!(path(".").unwrap().pathspec(), None);
    }

    #[test]
    fn show_hashes_must_be_hex_and_sha1_sized() {
        assert_eq!(ShowQuery::new("ABCDEF1", false).unwrap().hash(), "abcdef1");
        assert!(ShowQuery::new(&"a".repeat(40), false).is_ok());
        for bad in [
            "abc",
            "HEAD",
            "main",
            "abcdef1; rm",
            "--stat",
            "abcdefg",
            "",
        ] {
            assert!(ShowQuery::new(bad, false).is_err(), "{bad:?}");
        }
        assert!(ShowQuery::new(&"a".repeat(41), false).is_err());
        assert!(ShowQuery::new(&"a".repeat(64), false).is_err());
    }
}
