use crate::project_tools::check_relative_path;

use super::{GitCommit, GitError, GitHistory, GitLog, GitShow, LogQuery, ShowQuery};

/// A commit of the in-memory double, with what `git_show` reports for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryCommit {
    pub commit: GitCommit,
    /// Root-relative files the commit touched; a log `path` keeps commits
    /// with a file under it.
    pub files: Vec<String>,
    pub stat: String,
    pub patch: String,
    /// Author email, matched by the log `author` filter and never shown.
    pub email: String,
    /// Committer time in Unix seconds, matched by `since` and `until`.
    pub seconds: i64,
}

impl MemoryCommit {
    /// A commit with no body, files, stat, or patch.
    pub fn new(hash: &str, subject: &str) -> Self {
        Self {
            commit: GitCommit {
                hash: hash.to_owned(),
                author: "Ada".to_owned(),
                date: "2026-10-01T12:00:00+00:00".to_owned(),
                subject: subject.to_owned(),
                body: String::new(),
            },
            files: Vec::new(),
            stat: String::new(),
            patch: String::new(),
            email: "ada@example.com".to_owned(),
            // 2026-10-01T12:00:00Z, the default `date`.
            seconds: 1_790_856_000,
        }
    }

    pub fn author(mut self, name: &str, email: &str) -> Self {
        self.commit.author = name.to_owned();
        self.email = email.to_owned();
        self
    }

    pub fn body(mut self, body: &str) -> Self {
        self.commit.body = body.to_owned();
        self
    }

    /// Sets the commit time (used for both `date` and the date filters).
    pub fn at(mut self, seconds: i64) -> Self {
        self.seconds = seconds;
        self.commit.date = gix::date::Time::new(seconds, 0)
            .format(gix::date::time::format::ISO8601_STRICT)
            .unwrap_or_default();
        self
    }

    /// Root-relative files this commit changed. Show applies the path
    /// policy to them: hidden and `.env*` files are counted, not listed.
    pub fn files(mut self, files: &[&str]) -> Self {
        self.files = files.iter().map(|f| (*f).to_owned()).collect();
        self
    }

    pub fn stat(mut self, stat: &str) -> Self {
        self.stat = stat.to_owned();
        self
    }

    pub fn patch(mut self, patch: &str) -> Self {
        self.patch = patch.to_owned();
        self
    }
}

/// A test double for [`GitHistory`]: a fixed list of commits, newest first,
/// or a fixed failure.
/// `log` applies every filter; `show` treats `stat` and `patch` as text that
/// the test supplies (it hides nothing itself) and counts `files` that the
/// path policy excludes.
#[derive(Debug, Clone, Default)]
pub struct InMemoryGit {
    commits: Vec<MemoryCommit>,
    failure: Option<GitError>,
}

impl InMemoryGit {
    /// A repository with `commits`, newest first.
    pub fn new(commits: Vec<MemoryCommit>) -> Self {
        Self {
            commits,
            failure: None,
        }
    }

    /// A folder that is not a repository.
    pub fn not_a_repository() -> Self {
        Self {
            commits: Vec::new(),
            failure: Some(GitError::NotARepository),
        }
    }
}

impl GitHistory for InMemoryGit {
    fn log(&self, query: &LogQuery) -> Result<GitLog, GitError> {
        if let Some(failure) = &self.failure {
            return Err(failure.clone());
        }
        let mut matching = self.commits.iter().filter(|entry| {
            let message = format!("{}\n{}", entry.commit.subject, entry.commit.body);
            query.time_matches(entry.seconds)
                && query.text_matches(&message, &entry.commit.author, &entry.email)
                && query.pathspec().is_none_or(|prefix| {
                    entry
                        .files
                        .iter()
                        .any(|file| file == prefix || file.starts_with(&format!("{prefix}/")))
                })
        });
        let commits: Vec<GitCommit> = matching
            .by_ref()
            .skip(query.skip())
            .take(query.count())
            .map(|entry| entry.commit.clone())
            .collect();
        Ok(GitLog {
            commits,
            more: matching.next().is_some(),
        })
    }

    fn show(&self, query: &ShowQuery) -> Result<GitShow, GitError> {
        if let Some(failure) = &self.failure {
            return Err(failure.clone());
        }
        let mut found = self
            .commits
            .iter()
            .filter(|entry| entry.commit.hash.starts_with(query.hash()));
        let Some(entry) = found.next() else {
            return Err(GitError::NotFound(format!(
                "no commit matches {}",
                query.hash()
            )));
        };
        if found.next().is_some() {
            return Err(GitError::Failed(format!(
                "{} is ambiguous; use more characters",
                query.hash()
            )));
        }
        Ok(GitShow {
            commit: entry.commit.clone(),
            stat: entry.stat.clone(),
            omitted_files: entry
                .files
                .iter()
                .filter(|file| check_relative_path(file).is_err())
                .count(),
            patch: query.patch().then(|| entry.patch.clone()),
            truncated: false,
        })
    }
}
