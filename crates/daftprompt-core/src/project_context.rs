//! Project context for grounded parsing (Epic 008).
//!
//! [`load`] reads the latest stored Chronicler and Surveyor summaries of one
//! project path and returns them as plain data ([`ProjectContext`]). It runs
//! no agent, no LLM, and no HTTP; Scribe never sees the store.
//!
//! - Which rows: per agent, the newest *usable default-task* row for the scope's
//!   project and path, whatever its configuration. A prompted answer (Epic 010)
//!   is never project context. An unusable newest row is
//!   skipped in favour of the next older usable one (see
//!   [`Store::latest_usable_response`]). Operator results are never included.
//! - Order: Chronicler, then Surveyor. A missing agent has no entry.
//! - Size: each summary is cut to [`ContextLimits::max_entry_bytes`] and the
//!   summaries together to [`ContextLimits::max_total_bytes`], at a UTF-8
//!   boundary. A cut entry has `truncated` set. An entry that no longer fits
//!   in the total budget at all is omitted. A summary is never edited
//!   otherwise (no marker text is appended).

use daftprompt_types::{ContextAgent, ContextEntry, ProjectContext};

use crate::access::ProjectScope;
use crate::store::{Store, StoreError, StoredAgent};

/// Default per-entry cap on summary text, in bytes.
pub const DEFAULT_MAX_ENTRY_BYTES: usize = 6 * 1024;
/// Default cap on all summary text together, in bytes.
pub const DEFAULT_MAX_TOTAL_BYTES: usize = 10 * 1024;

/// Size limits for [`load`], in bytes of summary text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContextLimits {
    pub max_entry_bytes: usize,
    pub max_total_bytes: usize,
}

impl Default for ContextLimits {
    fn default() -> Self {
        Self {
            max_entry_bytes: DEFAULT_MAX_ENTRY_BYTES,
            max_total_bytes: DEFAULT_MAX_TOTAL_BYTES,
        }
    }
}

/// The agents that contribute context, in entry order.
const AGENTS: [(StoredAgent, ContextAgent); 2] = [
    (StoredAgent::Chronicler, ContextAgent::Chronicler),
    (StoredAgent::Surveyor, ContextAgent::Surveyor),
];

/// Load the bounded project context for `scope`. Empty when nothing is stored.
pub fn load(
    store: &Store,
    scope: &ProjectScope,
    limits: &ContextLimits,
) -> Result<ProjectContext, StoreError> {
    let mut remaining = limits.max_total_bytes;
    let mut entries = Vec::new();
    for (stored_agent, agent) in AGENTS {
        let Some(stored) = store.latest_usable_response(
            &scope.project_id,
            &scope.project_path_id,
            stored_agent,
        )?
        else {
            continue;
        };
        let text = &stored.response.summary_text;
        let cap = limits.max_entry_bytes.min(remaining);
        let end = floor_char_boundary(text, cap);
        if end == 0 && !text.is_empty() {
            continue;
        }
        remaining -= end;
        entries.push(ContextEntry {
            agent,
            response_id: stored.meta.id,
            summary_node_id: stored.response.details.summary_node_id,
            captured_at: stored.meta.created_at,
            commit_hash: stored.meta.commit_hash,
            summary: text[..end].to_owned(),
            truncated: end < text.len(),
        });
    }
    Ok(ProjectContext { entries })
}

/// The largest index `<= max` that is a char boundary of `text`.
fn floor_char_boundary(text: &str, max: usize) -> usize {
    if max >= text.len() {
        return text.len();
    }
    (0..=max)
        .rev()
        .find(|&i| text.is_char_boundary(i))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use daftprompt_types::{AgentTask, BriefingResult, Payload, Run, RunStatus};

    use super::*;
    use crate::scribe::support::content_hash;
    use crate::store::{NewResponse, StoredAgentResponseV1};

    fn result(summary: &str, node: &str) -> BriefingResult {
        BriefingResult {
            project_id: "p".to_owned(),
            task: AgentTask::Default,
            prompt_payload: None,
            summary_payload: Payload {
                hash: content_hash(summary),
                content: summary.to_owned(),
                created_at: "2024-01-01T00:00:00Z".to_owned(),
            },
            summary_node_id: node.to_owned(),
            nodes: vec![],
            node_contexts: vec![],
            citations: vec![],
            notices: vec![],
            profile: None,
            run: Run {
                id: "run".to_owned(),
                agent: "a".to_owned(),
                provider: None,
                model: None,
                prompt_version: None,
                started_at: "2024-01-01T00:00:00Z".to_owned(),
                ended_at: None,
                status: RunStatus::Done,
                attempts: 1,
                consistency_followup: false,
                consistency_used: false,
                project_id: None,
            },
            run_inputs: vec![],
            tool_calls: vec![],
            tool_payloads: vec![],
        }
    }

    struct Fixture {
        store: Store,
        scope: ProjectScope,
        _dir: tempfile::TempDir,
    }

    fn fixture() -> Fixture {
        let store = Store::open_in_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let (project, _) = store.add_project(dir.path(), None).unwrap();
        let scope = ProjectScope {
            project_id: project.id,
            project_path_id: project.default_path_id,
            root: dir.path().to_owned(),
        };
        Fixture {
            store,
            scope,
            _dir: dir,
        }
    }

    /// Store a response for the fixture's scope and stamp its time.
    fn put(
        f: &Fixture,
        agent: StoredAgent,
        summary: &str,
        node: &str,
        at: &str,
        keys: (&str, &str),
    ) -> String {
        put_in(
            &f.store,
            &f.scope.project_id,
            &f.scope.project_path_id,
            agent,
            (summary, node, at),
            keys,
        )
    }

    fn put_in(
        store: &Store,
        project: &str,
        path: &str,
        agent: StoredAgent,
        (summary, node, at): (&str, &str, &str),
        (request_key, config_key): (&str, &str),
    ) -> String {
        let briefing = result(summary, node);
        let dto = match agent {
            StoredAgent::Chronicler => StoredAgentResponseV1::chronicler(&briefing),
            StoredAgent::Surveyor => StoredAgentResponseV1::surveyor(&briefing),
            StoredAgent::Operator => {
                StoredAgentResponseV1::operator(&daftprompt_types::CommandsResult {
                    briefing,
                    commands: vec![],
                })
            }
        };
        let meta = store
            .insert_agent_response(NewResponse {
                project_id: project,
                project_path_id: path,
                request_key,
                config_key,
                commit_hash: None,
                repository_subpath: None,
                reusable: false,
                response: &dto,
            })
            .unwrap();
        store
            .lock()
            .execute(
                "UPDATE project_agent_response SET created_at = ?2 WHERE id = ?1",
                [&meta.id, at],
            )
            .unwrap();
        meta.id
    }

    const K: (&str, &str) = ("r", "c");

    fn load_default(f: &Fixture) -> ProjectContext {
        load(&f.store, &f.scope, &ContextLimits::default()).unwrap()
    }

    #[test]
    fn prompted_rows_never_become_context() {
        let f = fixture();
        let default_id = put(
            &f,
            StoredAgent::Chronicler,
            "Default briefing",
            "node-d",
            "2024-02-01T00:00:00Z",
            K,
        );
        // A newer prompted answer, stored through the same path.
        let mut prompted = result("Answer to a question", "node-p");
        prompted.task = AgentTask::Prompt;
        let dto = StoredAgentResponseV1::chronicler(&prompted);
        let meta = f
            .store
            .insert_agent_response(NewResponse {
                project_id: &f.scope.project_id,
                project_path_id: &f.scope.project_path_id,
                request_key: "prompted-key",
                config_key: "c",
                commit_hash: None,
                repository_subpath: None,
                reusable: false,
                response: &dto,
            })
            .unwrap();
        f.store
            .lock()
            .execute(
                "UPDATE project_agent_response SET created_at = ?2 WHERE id = ?1",
                [&meta.id, "2024-03-01T00:00:00Z"],
            )
            .unwrap();

        let context = load_default(&f);
        assert_eq!(context.entries.len(), 1);
        assert_eq!(context.entries[0].response_id, default_id);
        assert_eq!(context.entries[0].summary, "Default briefing");
        let latest = f
            .store
            .latest_usable_response(
                &f.scope.project_id,
                &f.scope.project_path_id,
                StoredAgent::Chronicler,
            )
            .unwrap()
            .unwrap();
        assert_eq!(latest.meta.id, default_id);
    }

    #[test]
    fn nothing_stored_is_empty() {
        let f = fixture();
        let context = load_default(&f);
        assert!(context.is_empty());
    }

    #[test]
    fn one_agent_stored_gives_one_entry_with_provenance() {
        let f = fixture();
        let id = put(
            &f,
            StoredAgent::Surveyor,
            "A survey",
            "node-s",
            "2024-02-01T00:00:00Z",
            K,
        );
        let context = load_default(&f);
        assert_eq!(
            context.entries,
            [ContextEntry {
                agent: ContextAgent::Surveyor,
                response_id: id,
                summary_node_id: "node-s".to_owned(),
                captured_at: "2024-02-01T00:00:00Z".to_owned(),
                commit_hash: None,
                summary: "A survey".to_owned(),
                truncated: false,
            }]
        );
    }

    #[test]
    fn both_agents_are_ordered_chronicler_then_surveyor() {
        let f = fixture();
        // Insert Surveyor first so ordering is not insertion order.
        put(
            &f,
            StoredAgent::Surveyor,
            "S",
            "ns",
            "2024-01-01T00:00:00Z",
            K,
        );
        put(
            &f,
            StoredAgent::Chronicler,
            "C",
            "nc",
            "2024-01-02T00:00:00Z",
            K,
        );
        let agents: Vec<_> = load_default(&f).entries.iter().map(|e| e.agent).collect();
        assert_eq!(agents, [ContextAgent::Chronicler, ContextAgent::Surveyor]);
    }

    #[test]
    fn latest_wins_regardless_of_keys() {
        let f = fixture();
        put(
            &f,
            StoredAgent::Chronicler,
            "old",
            "n1",
            "2024-01-01T00:00:00Z",
            ("a", "b"),
        );
        let newest = put(
            &f,
            StoredAgent::Chronicler,
            "new",
            "n2",
            "2024-01-03T00:00:00Z",
            ("x", "y"),
        );
        put(
            &f,
            StoredAgent::Chronicler,
            "mid",
            "n3",
            "2024-01-02T00:00:00Z",
            ("a", "b"),
        );
        let context = load_default(&f);
        assert_eq!(context.entries.len(), 1);
        assert_eq!(context.entries[0].response_id, newest);
        assert_eq!(context.entries[0].summary, "new");
    }

    #[test]
    fn other_paths_projects_and_operator_are_ignored() {
        let f = fixture();
        let other_dir = tempfile::tempdir().unwrap();
        let (other, _) = f.store.add_project(other_dir.path(), None).unwrap();
        put_in(
            &f.store,
            &other.id,
            &other.default_path_id,
            StoredAgent::Chronicler,
            ("other project", "n", "2024-05-01T00:00:00Z"),
            K,
        );
        // A second path of the same project.
        let extra_dir = tempfile::tempdir().unwrap();
        let (path, _) = f
            .store
            .add_path(&f.scope.project_id, extra_dir.path())
            .unwrap();
        put_in(
            &f.store,
            &f.scope.project_id,
            &path.id,
            StoredAgent::Surveyor,
            ("other path", "n", "2024-05-01T00:00:00Z"),
            K,
        );
        put(
            &f,
            StoredAgent::Operator,
            "operator",
            "no",
            "2024-05-01T00:00:00Z",
            K,
        );
        assert!(load_default(&f).is_empty());
    }

    #[test]
    fn an_unusable_latest_row_falls_back_to_the_newest_usable_one() {
        let f = fixture();
        let good = put(
            &f,
            StoredAgent::Chronicler,
            "good",
            "n1",
            "2024-01-01T00:00:00Z",
            K,
        );
        let bad = put(
            &f,
            StoredAgent::Chronicler,
            "bad",
            "n2",
            "2024-01-02T00:00:00Z",
            K,
        );
        f.store
            .lock()
            .execute(
                "UPDATE project_agent_response SET response_version = 99 WHERE id = ?1",
                [&bad],
            )
            .unwrap();
        let context = load_default(&f);
        assert_eq!(context.entries[0].response_id, good);

        // Only unusable rows: nothing, not an error.
        f.store
            .lock()
            .execute(
                "UPDATE project_agent_response SET details_json = '{}' WHERE id = ?1",
                [&good],
            )
            .unwrap();
        assert!(load_default(&f).is_empty());
    }

    #[test]
    fn truncation_stops_at_a_utf8_boundary() {
        let f = fixture();
        // "é" is 2 bytes, "日" is 3.
        put(
            &f,
            StoredAgent::Chronicler,
            "aé日日日",
            "n",
            "2024-01-01T00:00:00Z",
            K,
        );
        let limits = |n| ContextLimits {
            max_entry_bytes: n,
            max_total_bytes: 1000,
        };
        let summary = |n| {
            let context = load(&f.store, &f.scope, &limits(n)).unwrap();
            context
                .entries
                .first()
                .map(|e| (e.summary.clone(), e.truncated))
        };
        assert_eq!(summary(2), Some(("a".to_owned(), true))); // mid-"é"
        assert_eq!(summary(3), Some(("aé".to_owned(), true)));
        assert_eq!(summary(5), Some(("aé".to_owned(), true))); // mid-"日"
        assert_eq!(summary(6), Some(("aé日".to_owned(), true)));
        assert_eq!(summary(12), Some(("aé日日日".to_owned(), false)));
        // Too small for even the first character: omitted.
        put(
            &f,
            StoredAgent::Surveyor,
            "日",
            "n",
            "2024-01-01T00:00:00Z",
            K,
        );
        let context = load(&f.store, &f.scope, &limits(2)).unwrap();
        assert_eq!(context.entries.len(), 1);
    }

    #[test]
    fn total_cap_limits_later_entries() {
        let f = fixture();
        put(
            &f,
            StoredAgent::Chronicler,
            "abcdefgh",
            "n1",
            "2024-01-01T00:00:00Z",
            K,
        );
        put(
            &f,
            StoredAgent::Surveyor,
            "ijklmnop",
            "n2",
            "2024-01-01T00:00:00Z",
            K,
        );
        let limits = ContextLimits {
            max_entry_bytes: 8,
            max_total_bytes: 11,
        };
        let context = load(&f.store, &f.scope, &limits).unwrap();
        assert_eq!(context.entries[0].summary, "abcdefgh");
        assert!(!context.entries[0].truncated);
        assert_eq!(context.entries[1].summary, "ijk");
        assert!(context.entries[1].truncated);

        let limits = ContextLimits {
            max_entry_bytes: 8,
            max_total_bytes: 8,
        };
        let context = load(&f.store, &f.scope, &limits).unwrap();
        assert_eq!(context.entries.len(), 1);
    }
}
