//! Delivery metadata for agent results ([Epic 007](../../../epics/007-project-paths-and-agent-storage.md)).
//!
//! `BriefingResult` and `CommandsResult` stay the exact agent results, stored
//! and reloaded unchanged. [`Delivered`] wraps one with where it came from, so
//! a reused response is never mistaken for a new model run.

use serde::{Deserialize, Serialize};

/// An agent result and how it reached the caller.
///
/// The result's fields stay at the top level of the JSON (including those
/// flattened inside `CommandsResult`), so clients that predate this wrapper
/// ignore the two extra fields.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Delivered<T> {
    #[serde(flatten)]
    pub result: T,
    /// The registered path the request ran against. `None` only for the
    /// legacy unregistered fallback root, which has no path record.
    #[serde(default)]
    pub project_path_id: Option<String>,
    /// Where the result is stored. `None` when nothing was stored (the
    /// fallback root, or a service without a database).
    #[serde(default)]
    pub cache: Option<CacheDelivery>,
    /// For Operator results: whether each `setup` command's effect is present
    /// in the requested path's folder, checked by Rust when the result is
    /// delivered (fresh or reused) and never stored. A setup command missing
    /// from this list could not be checked. Empty for other agents.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub setup_checks: Vec<SetupCheck>,
}

/// Whether a setup command appears to have been run in the requested folder.
///
/// This is a filesystem observation, not proof: `done` means what the command
/// leaves behind exists (for example `node_modules`), not that it is current.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetupCheck {
    /// The `ProjectCommand.id` this check is about.
    pub command_id: String,
    pub state: SetupState,
    /// The root-relative path that was checked, such as `web/node_modules`.
    pub checked_path: String,
}

/// The outcome of a [`SetupCheck`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SetupState {
    /// What the command leaves behind exists.
    Done,
    /// It does not exist, so the command has not been run in this folder.
    Missing,
}

/// Which stored response was delivered and how.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CacheDelivery {
    /// The path the request ran against.
    pub requested_path_id: String,
    /// The path that generated (and owns) the response.
    pub source_path_id: String,
    /// The stored response's id: not a run id.
    pub response_id: String,
    /// When the response was stored (RFC 3339 UTC).
    pub captured_at: String,
    pub kind: CacheKind,
}

/// How a delivered result relates to the request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CacheKind {
    /// A new run, stored just now. No model was skipped.
    Fresh,
    /// A verified earlier response of the requested path. No model ran.
    SamePath,
    /// A verified earlier response of another path of the same project. No
    /// model ran; `source_path_id` owns it.
    OtherPath,
}
