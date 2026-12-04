//! Project context for grounded parsing (Epic 008): the latest stored
//! briefings of a project path, as plain data.

use serde::{Deserialize, Serialize};

/// Which briefing agent produced a context entry. Operator results are never
/// part of the context.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContextAgent {
    Chronicler,
    Surveyor,
}

/// One stored briefing used as reference material.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextEntry {
    pub agent: ContextAgent,
    /// The stored response id (not a run id).
    pub response_id: String,
    /// The briefing's summary node id, as recorded in the stored snapshot.
    pub summary_node_id: String,
    /// RFC 3339 UTC time the snapshot was stored.
    pub captured_at: String,
    /// Full `HEAD` hash at capture, when known.
    pub commit_hash: Option<String>,
    /// The summary text, possibly cut at a UTF-8 boundary.
    pub summary: String,
    /// Whether `summary` is shorter than the stored summary.
    pub truncated: bool,
}

/// The context of one project path. Entries are ordered by agent: Chronicler,
/// then Surveyor; an agent without a stored result has no entry.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectContext {
    pub entries: Vec<ContextEntry>,
}

impl ProjectContext {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Provenance of one briefing that was actually sent to the model, recorded on
/// a [`ParseResult`](crate::ParseResult). The summary text is not repeated.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextSource {
    /// The stored response id.
    pub response_id: String,
    pub agent: ContextAgent,
    /// The briefing's summary node id (also a run input).
    pub summary_node_id: String,
    /// RFC 3339 UTC time the snapshot was stored.
    pub captured_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit_hash: Option<String>,
    /// Whether the summary sent to the model was cut short.
    pub truncated: bool,
}

impl From<&ContextEntry> for ContextSource {
    fn from(entry: &ContextEntry) -> Self {
        Self {
            response_id: entry.response_id.clone(),
            agent: entry.agent,
            summary_node_id: entry.summary_node_id.clone(),
            captured_at: entry.captured_at.clone(),
            commit_hash: entry.commit_hash.clone(),
            truncated: entry.truncated,
        }
    }
}
