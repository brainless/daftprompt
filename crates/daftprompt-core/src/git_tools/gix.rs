//! The `gix` (gitoxide) history backend: no `git` process, no shell.
//!
//! Repositories are opened with `Options::isolated()`: the git binary, system,
//! global and user configuration, and environment variables are ignored.
//! Repository-local configuration and `.gitattributes` are still read, but
//! diffs use the resource cache in `Mode::ToGit`, so textconv and external
//! diff drivers never run. gix error text can contain absolute paths, so no
//! gix error is forwarded: every failure maps to a fixed-message [`GitError`].

use std::collections::HashSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use gix::bstr::ByteSlice;
use gix::diff::blob::UnifiedDiff;
use gix::diff::blob::platform::prepare_diff::Operation;
use gix::diff::blob::unified_diff::{ConsumeBinaryHunk, ContextSize};
use gix::prelude::TreeDiffChangeExt;
use gix::revision::walk::Sorting;
use gix::traverse::commit::simple::CommitTimeOrder;

use crate::project_tools::check_relative_path;

use super::{
    GitCommit, GitError, GitHistory, GitLog, GitShow, GitToolConfig, LogQuery, RepoIdentity,
    ShowQuery,
};

/// Files listed in a `git_show` stat or patch.
const MAX_LISTED_FILES: usize = 40;
/// Files whose line counts are computed for the totals line.
const MAX_COUNTED_FILES: usize = 400;

const NOT_IN_HISTORY: &str = "that commit is not part of this project's history (it changes no \
                              file under the project root)";

/// Reads a project's history with gitoxide.
///
/// The repository is discovered upward from the project root on first use and
/// kept as a `ThreadSafeRepository`; every call takes a thread-local handle.
/// A folder outside any repository gives [`GitError::NotARepository`] from
/// `log`/`show` and no identity.
pub struct GixHistory {
    root: PathBuf,
    max_scan_commits: usize,
    max_log_body_bytes: usize,
    max_body_bytes: usize,
    max_patch_bytes: usize,
    repo: OnceLock<Option<gix::ThreadSafeRepository>>,
}

impl GixHistory {
    /// A backend over `root` with the limits of `config`. Nothing is opened
    /// until the first call.
    pub fn new(root: impl AsRef<Path>, config: &GitToolConfig) -> Self {
        Self {
            root: root.as_ref().to_path_buf(),
            max_scan_commits: config.max_scan_commits.max(1),
            max_log_body_bytes: config.max_log_body_bytes,
            max_body_bytes: config.max_output_bytes,
            max_patch_bytes: config.max_patch_bytes,
            repo: OnceLock::new(),
        }
    }

    fn repository(&self) -> Result<&gix::ThreadSafeRepository, GitError> {
        self.repo
            .get_or_init(|| {
                gix::ThreadSafeRepository::discover_opts(&self.root, Default::default(), |_, _| {
                    gix::open::Options::isolated()
                })
                .ok()
            })
            .as_ref()
            .ok_or(GitError::NotARepository)
    }

    /// The full hash `HEAD` resolves to. An unborn `HEAD` is an error.
    pub fn head_commit(&self) -> Result<String, GitError> {
        let repo = self.repository()?.to_thread_local();
        let id = repo
            .head_id()
            .map_err(|_| failed("HEAD is not a commit id"))?;
        Ok(id.to_string())
    }

    /// The project root's path relative to the repository top, with `/`
    /// separators and no trailing slash; empty at the top (and for a bare
    /// repository).
    pub fn repository_subpath(&self) -> Result<String, GitError> {
        let repo = self.repository()?;
        let Some(work_dir) = repo.work_dir() else {
            return Ok(String::new());
        };
        let root = std::fs::canonicalize(&self.root)
            .map_err(|_| failed("the project root cannot be resolved"))?;
        let top = std::fs::canonicalize(work_dir)
            .map_err(|_| failed("the repository top cannot be resolved"))?;
        let relative = root
            .strip_prefix(&top)
            .map_err(|_| failed("the project root is outside the repository"))?;
        let mut parts = Vec::new();
        for component in relative.components() {
            let part = component
                .as_os_str()
                .to_str()
                .ok_or_else(|| failed("the repository prefix is not valid UTF-8"))?;
            parts.push(part);
        }
        Ok(parts.join("/"))
    }

    /// `HEAD` and subpath together, or `None` when either cannot be learned
    /// (not a repository, an unborn `HEAD`, an error).
    pub fn identity(&self) -> Option<RepoIdentity> {
        Some(RepoIdentity {
            commit_hash: self.head_commit().ok()?,
            subpath: self.repository_subpath().ok()?,
        })
    }

    fn commit_from(
        &self,
        commit: &gix::Commit<'_>,
        body_cap: usize,
    ) -> Result<GitCommit, GitError> {
        let unreadable = || failed("a commit could not be read");
        let author = commit.author().map_err(|_| unreadable())?;
        let date = author
            .time()
            .map_err(|_| unreadable())?
            .format(gix::date::time::format::ISO8601_STRICT)
            .map_err(|_| unreadable())?;
        let raw = commit.message_raw().map_err(|_| unreadable())?;
        let message = gix::objs::commit::MessageRef::from_bytes(raw);
        let subject = message.summary().to_str_lossy().trim().to_owned();
        let body = message
            .body
            .map(|body| body.to_str_lossy().trim().to_owned())
            .unwrap_or_default();
        Ok(GitCommit {
            hash: commit.id.to_string(),
            author: author.name.to_str_lossy().into_owned(),
            date,
            subject,
            body: cut_chars(body, body_cap),
        })
    }
}

impl GitHistory for GixHistory {
    fn log(&self, query: &LogQuery) -> Result<GitLog, GitError> {
        let repo = self.repository()?.to_thread_local();
        let empty = GitLog {
            commits: Vec::new(),
            more: false,
        };
        let head = match repo.head_id() {
            Ok(id) => id.detach(),
            Err(_) => {
                // A repository without commits has an empty history.
                return match repo.head() {
                    Ok(head) if head.is_unborn() => Ok(empty),
                    _ => Err(failed("HEAD could not be read")),
                };
            }
        };
        // The project's own subpath always applies, plus the model's path.
        let prefix = join_path(&self.repository_subpath()?, query.pathspec().unwrap_or(""));
        let walk = repo
            .rev_walk([head])
            .sorting(Sorting::ByCommitTime(CommitTimeOrder::NewestFirst))
            .all()
            .map_err(|_| failed("history could not be walked"))?;

        // Returned commits are matches number `skip + 1 ..= skip + count`; one
        // match beyond them proves there is more.
        let wanted = query.skip() + query.count();
        let mut matched = 0usize;
        let mut commits = Vec::new();
        let mut more = false;
        for (scanned, info) in walk.enumerate() {
            if matched > wanted {
                break;
            }
            if scanned >= self.max_scan_commits {
                // More history exists beyond the scan limit.
                more = true;
                break;
            }
            let info = info.map_err(|_| failed("history could not be walked"))?;
            let commit = repo
                .find_commit(info.id)
                .map_err(|_| failed("a commit could not be read"))?;
            // Dates compare committer time, as `git log --since/--until` do
            // (the printed date is the author date). Commit times are not
            // monotonic along history, so this is a filter, not a cutoff.
            let unreadable = || failed("a commit could not be read");
            if query.since().is_some() || query.until().is_some() {
                let seconds = commit.time().map_err(|_| unreadable())?.seconds;
                if !query.time_matches(seconds) {
                    continue;
                }
            }
            if query.grep().is_some() || query.author().is_some() {
                let author = commit.author().map_err(|_| unreadable())?;
                let raw = commit.message_raw().map_err(|_| unreadable())?;
                if !query.text_matches(
                    &raw.to_str_lossy(),
                    &author.name.to_str_lossy(),
                    &author.email.to_str_lossy(),
                ) {
                    continue;
                }
            }
            if !prefix.is_empty() && !touches_prefix(&commit, &prefix)? {
                continue;
            }
            matched += 1;
            if matched > query.skip() && commits.len() <= query.count() {
                commits.push(self.commit_from(&commit, self.max_log_body_bytes.max(1) + 1)?);
            }
        }
        if matched > wanted {
            more = true;
        }
        commits.truncate(query.count());
        Ok(GitLog { commits, more })
    }

    fn show(&self, query: &ShowQuery) -> Result<GitShow, GitError> {
        let repo = self.repository()?.to_thread_local();
        let commit = resolve_commit(&repo, query.hash())?;
        let prefix = self.repository_subpath()?;
        let info = self.commit_from(&commit, self.max_body_bytes)?;

        let new_tree = commit
            .tree()
            .map_err(|_| failed("a commit could not be read"))?;
        let parent_tree = match commit.parent_ids().next() {
            Some(parent) => Some(
                repo.find_commit(parent.detach())
                    .and_then(|parent| parent.tree())
                    .map_err(|_| failed("a commit could not be read"))?,
            ),
            None => None,
        };
        let mut options = gix::diff::Options::default();
        options.track_rewrites(None);
        let changes = repo
            .diff_tree_to_tree(parent_tree.as_ref(), Some(&new_tree), options)
            .map_err(|_| failed("a commit's changes could not be computed"))?;

        // Blobs and links under the project root, with root-relative paths.
        let mut files: Vec<(String, gix::diff::tree_with_rewrites::Change)> = Vec::new();
        let mut omitted_files = 0usize;
        for change in changes {
            let mode = change.entry_mode();
            if !(mode.is_blob() || mode.is_link()) {
                continue;
            }
            let location = change.location().to_str_lossy();
            let relative = if prefix.is_empty() {
                Some(location.as_ref())
            } else {
                location
                    .strip_prefix(prefix.as_str())
                    .and_then(|rest| rest.strip_prefix('/'))
            };
            if let Some(relative) = relative {
                // The same rules as the `path` argument: hidden components,
                // `.env*`. Decided on the change list, before any diffing, so
                // nothing about these files reaches stat or patch.
                if check_relative_path(relative).is_err() {
                    omitted_files += 1;
                } else {
                    files.push((relative.to_owned(), change));
                }
            }
        }
        if !prefix.is_empty() && files.is_empty() && omitted_files == 0 {
            return Err(GitError::NotFound(NOT_IN_HISTORY.to_owned()));
        }
        files.sort_by(|a, b| a.0.cmp(&b.0));

        let mut cache = repo
            .diff_resource_cache_for_tree_diff()
            .map_err(|_| failed("the diff could not be prepared"))?;
        let mut stat = String::new();
        let mut patch = String::new();
        let mut patch_open = query.patch();
        let (mut insertions, mut deletions, mut counted) = (0usize, 0usize, 0usize);
        for (index, (path, change)) in files.iter().enumerate() {
            if index >= MAX_COUNTED_FILES {
                break;
            }
            let listed = index < MAX_LISTED_FILES;
            let attached = change.attach(&repo, &repo);
            let mut platform = attached
                .diff(&mut cache)
                .map_err(|_| failed("the diff could not be prepared"))?;
            let counts = platform
                .line_counts()
                .map_err(|_| failed("the diff could not be computed"))?;
            counted += 1;
            if let Some(counts) = counts {
                insertions += counts.insertions as usize;
                deletions += counts.removals as usize;
            }
            if listed {
                match counts {
                    Some(c) => {
                        let _ = writeln!(stat, " {path} | +{} -{}", c.insertions, c.removals);
                    }
                    None => {
                        let _ = writeln!(stat, " {path} | binary");
                    }
                }
            }
            if patch_open && listed {
                patch.push_str(&file_patch(path, change, &mut platform)?);
                if patch.len() > self.max_patch_bytes {
                    patch_open = false;
                }
            }
            // The resource cache only grows.
            cache.clear_resource_cache_keep_allocation();
        }
        if !files.is_empty() {
            if files.len() > MAX_LISTED_FILES {
                let _ = writeln!(
                    stat,
                    " ... and {} more files",
                    files.len() - MAX_LISTED_FILES
                );
            }
            let _ = writeln!(
                stat,
                " {} file{} changed, +{insertions} -{deletions}{}",
                files.len(),
                if files.len() == 1 { "" } else { "s" },
                if counted < files.len() {
                    " (line counts cover the first files only)"
                } else {
                    ""
                }
            );
        }

        let mut truncated = false;
        if patch.len() > self.max_patch_bytes {
            patch = cut_chars(patch, self.max_patch_bytes);
            truncated = true;
        }
        if query.patch() && files.len() > MAX_LISTED_FILES {
            truncated = true;
        }
        Ok(GitShow {
            commit: info,
            stat: stat.trim_end().to_owned(),
            omitted_files,
            patch: query.patch().then_some(patch),
            truncated,
        })
    }
}

/// `diff --git` header plus hunks of one file; binary files get the header and
/// a one-line note, no hunks.
fn file_patch(
    path: &str,
    change: &gix::diff::tree_with_rewrites::Change,
    platform: &mut gix::object::blob::diff::Platform<'_>,
) -> Result<String, GitError> {
    use gix::diff::tree_with_rewrites::Change;
    let (old, new) = match change {
        Change::Addition { .. } => ("/dev/null".to_owned(), format!("b/{path}")),
        Change::Deletion { .. } => (format!("a/{path}"), "/dev/null".to_owned()),
        _ => (format!("a/{path}"), format!("b/{path}")),
    };
    let mut out = format!("diff --git a/{path} b/{path}\n");
    let prepared = platform
        .resource_cache
        .prepare_diff()
        .map_err(|_| failed("the diff could not be computed"))?;
    match prepared.operation {
        Operation::InternalDiff { algorithm, change } => {
            let input = change.patch_input();
            let diff = gix::diff::blob::diff_with_slider_heuristics(algorithm, &input);
            let hunks = UnifiedDiff::new(
                &diff,
                &input,
                ConsumeBinaryHunk::new(Vec::<u8>::new(), "\n"),
                ContextSize::symmetrical(3),
            )
            .consume()
            .map_err(|_| failed("the diff could not be rendered"))?;
            let hunks = hunks.to_str_lossy();
            if !hunks.is_empty() {
                let _ = writeln!(out, "--- {old}\n+++ {new}");
                out.push_str(&hunks);
            }
        }
        Operation::SourceOrDestinationIsBinary => {
            let _ = writeln!(out, "Binary files {old} and {new} differ");
        }
        _ => {}
    }
    Ok(out)
}

/// Resolve a validated lowercase hex string to a commit without consulting
/// references: refs and names such as `HEAD` must not resolve.
fn resolve_commit<'r>(repo: &'r gix::Repository, hex: &str) -> Result<gix::Commit<'r>, GitError> {
    let not_found = || GitError::NotFound("no such commit in this repository".to_owned());
    let id = if hex.len() == gix::hash::Kind::Sha1.len_in_hex() {
        gix::ObjectId::from_hex(hex.as_bytes()).map_err(|_| not_found())?
    } else if hex.len() < gix::hash::Kind::Sha1.len_in_hex() {
        let prefix = gix::hash::Prefix::from_hex(hex).map_err(|_| not_found())?;
        match repo.objects.lookup_prefix(prefix, None::<&mut HashSet<_>>) {
            Ok(None) => return Err(not_found()),
            // Ambiguity counts objects of every type, which is stricter than
            // git's `^{commit}`.
            Ok(Some(Err(()))) => return Err(GitError::Ambiguous),
            Ok(Some(Ok(id))) => id,
            Err(_) => return Err(failed("the object database could not be searched")),
        }
    } else {
        // Longer than a SHA-1 id: SHA-256 repositories are out of scope.
        return Err(not_found());
    };
    match repo.try_find_object(id) {
        Ok(Some(object)) => object.try_into_commit().map_err(|_| not_found()),
        Ok(None) => Err(not_found()),
        Err(_) => Err(failed("a commit could not be read")),
    }
}

/// Whether the first-parent change of `commit` touches `prefix` (a file, or
/// anything under a directory). The entry at `prefix` differs between the
/// parent's tree and the commit's tree exactly when something at or under it
/// changed, because trees are content addressed.
fn touches_prefix(commit: &gix::Commit<'_>, prefix: &str) -> Result<bool, GitError> {
    let read = || failed("a commit could not be read");
    let entry_of = |tree: gix::Tree<'_>| -> Result<Option<(gix::objs::tree::EntryMode, gix::ObjectId)>, GitError> {
        Ok(tree
            .lookup_entry_by_path(prefix)
            .map_err(|_| read())?
            .map(|entry| (entry.mode(), entry.object_id())))
    };
    let new = entry_of(commit.tree().map_err(|_| read())?)?;
    let old = match commit.parent_ids().next() {
        Some(parent) => {
            let parent = commit
                .repo()
                .find_commit(parent.detach())
                .map_err(|_| read())?;
            entry_of(parent.tree().map_err(|_| read())?)?
        }
        None => None,
    };
    Ok(new != old)
}

fn join_path(base: &str, extra: &str) -> String {
    match (base.is_empty(), extra.is_empty()) {
        (true, _) => extra.to_owned(),
        (_, true) => base.to_owned(),
        _ => format!("{base}/{extra}"),
    }
}

fn cut_chars(mut text: String, max: usize) -> String {
    if text.len() > max {
        let mut end = max;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
    }
    text
}

fn failed(message: &str) -> GitError {
    GitError::Failed(message.to_owned())
}
