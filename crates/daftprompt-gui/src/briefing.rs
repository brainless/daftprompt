//! Project briefing state: the three agent requests a project triggers.
//!
//! Pure logic, like `projects.rs`: no akar, no threads. When a project becomes
//! current, [`BriefingState::open`] puts the Chronicler, Surveyor and Operator
//! slots into `Loading` and returns one [`Request`] per slot; `main.rs` sends
//! them concurrently on worker threads and feeds each reply back through
//! [`BriefingState::apply`]. A reply whose project, generation or per-slot
//! sequence no longer matches is dropped, so a late answer for a previous
//! project or path (or for a section that was re-run since) never shows. The
//! GUI caches nothing itself: every `open` starts from scratch, and a reply may
//! be a stored response the API verified (its [`CacheDelivery`] is kept for
//! display).

use daftprompt_types::{BriefingResult, CacheDelivery, CommandsResult, Delivered};

use crate::api::ApiError;
use crate::projects::Stamp;

/// One section of the briefing, each backed by one agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    /// Chronicler: recent work from git history.
    History,
    /// Surveyor: what the project is and how it is laid out.
    Overview,
    /// Operator: the commands the project supports.
    Commands,
}

impl Section {
    pub const ALL: [Section; 3] = [Section::History, Section::Overview, Section::Commands];

    fn index(self) -> usize {
        match self {
            Section::History => 0,
            Section::Overview => 1,
            Section::Commands => 2,
        }
    }
}

/// The state of one request.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Slot<T> {
    #[default]
    Idle,
    Loading,
    Ready(T),
    Failed(ApiError),
}

impl<T> Slot<T> {
    pub fn is_loading(&self) -> bool {
        matches!(self, Slot::Loading)
    }
}

/// The largest question the API accepts (Chronicler's `max_prompt_bytes`).
pub const QUESTION_MAX_BYTES: usize = 2048;

/// A question asked of Chronicler and its answer. Kept apart from
/// [`Briefing::history`]: an answer never replaces the default briefing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuestionState {
    /// The question as typed, untrimmed.
    pub text: String,
    pub slot: Slot<BriefingResult>,
}

/// One question to send, stamped so its reply can be matched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuestionRequest {
    pub project_id: String,
    pub path_id: Option<String>,
    pub generation: u64,
    pub seq: u64,
    pub prompt: String,
}

/// What a worker thread reports back for a question.
pub struct QuestionMessage {
    pub request: QuestionRequest,
    pub outcome: Result<Delivered<BriefingResult>, ApiError>,
}

/// Local validation of a question before it is sent.
pub fn validate_question(text: &str) -> Result<(), ApiError> {
    if text.trim().is_empty() {
        return Err(ApiError::local("Type a question first."));
    }
    if text.len() > QUESTION_MAX_BYTES {
        return Err(ApiError::local(format!(
            "The question is {} bytes; the limit is {QUESTION_MAX_BYTES}.",
            text.len()
        )));
    }
    Ok(())
}

/// The briefing of the current project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Briefing {
    pub project_id: String,
    /// The path the briefing was requested for.
    pub path_id: Option<String>,
    /// Increases every time a project becomes current.
    pub generation: u64,
    pub history: Slot<BriefingResult>,
    pub overview: Slot<BriefingResult>,
    pub commands: Slot<CommandsResult>,
    /// The latest question and its answer; cleared with the briefing.
    pub question: Option<QuestionState>,
    /// The latest question number; older replies are ignored.
    question_seq: u64,
    /// The latest request number per section; older replies are ignored.
    seqs: [u64; 3],
    /// How each ready section reached the GUI; `None` while loading or when
    /// the API sent no metadata.
    caches: [Option<CacheDelivery>; 3],
}

impl Briefing {
    /// The delivery metadata of a section's current result.
    pub fn cache(&self, section: Section) -> Option<&CacheDelivery> {
        self.caches[section.index()].as_ref()
    }
}

/// One request to send, stamped so its reply can be matched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub section: Section,
    pub project_id: String,
    pub path_id: Option<String>,
    pub generation: u64,
    pub seq: u64,
    /// Set only by the explicit re-run controls; an ordinary open may reuse a
    /// stored response.
    pub refresh: bool,
}

/// A successful reply, by agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    Summary(Delivered<BriefingResult>),
    Commands(Delivered<CommandsResult>),
}

/// What a worker thread reports back.
pub struct BriefingMessage {
    pub request: Request,
    pub outcome: Result<Reply, ApiError>,
}

/// The main column's tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Project,
    Parse,
    History,
}

/// What the details area shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Details {
    /// One command, by `ProjectCommand::id`.
    Command(String),
    /// Every command as a list (the footer's "+N more").
    List,
}

/// The briefing, the active tab and the open details area.
#[derive(Debug)]
pub struct BriefingState {
    briefing: Option<Briefing>,
    generation: u64,
    tab: Tab,
    details: Option<Details>,
    /// Bumped on every change a view might need to rebuild for.
    revision: u64,
}

impl Default for BriefingState {
    fn default() -> Self {
        Self {
            briefing: None,
            generation: 0,
            tab: Tab::Project,
            details: None,
            revision: 0,
        }
    }
}

impl BriefingState {
    pub fn briefing(&self) -> Option<&Briefing> {
        self.briefing.as_ref()
    }

    pub fn tab(&self) -> Tab {
        self.tab
    }

    /// The user clicked a tab. Closes the details area.
    pub fn set_tab(&mut self, tab: Tab) {
        self.tab = tab;
        self.details = None;
        self.revision += 1;
    }

    /// A parse was submitted: show its result.
    pub fn parse_submitted(&mut self) {
        self.set_tab(Tab::Parse);
    }

    pub fn details(&self) -> Option<&Details> {
        self.details.as_ref()
    }

    pub fn open_details(&mut self, details: Details) {
        self.details = Some(details);
        self.revision += 1;
    }

    pub fn close_details(&mut self) {
        if self.details.take().is_some() {
            self.revision += 1;
        }
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Whether any request is still in flight (the loop then polls).
    pub fn is_loading(&self) -> bool {
        self.briefing.as_ref().is_some_and(|b| {
            b.history.is_loading()
                || b.overview.is_loading()
                || b.commands.is_loading()
                || b.question.as_ref().is_some_and(|q| q.slot.is_loading())
        })
    }

    /// A project or path became current: switch to the Project tab, discard
    /// the old briefing, and return the three requests to send concurrently.
    pub fn open(&mut self, stamp: &Stamp) -> Vec<Request> {
        self.generation += 1;
        self.briefing = Some(Briefing {
            project_id: stamp.project_id.clone(),
            path_id: stamp.path_id.clone(),
            generation: self.generation,
            history: Slot::Loading,
            overview: Slot::Loading,
            commands: Slot::Loading,
            question: None,
            question_seq: 0,
            seqs: [1; 3],
            caches: [None, None, None],
        });
        self.tab = Tab::Project;
        self.details = None;
        self.revision += 1;
        Section::ALL
            .into_iter()
            .map(|section| Request {
                section,
                project_id: stamp.project_id.clone(),
                path_id: stamp.path_id.clone(),
                generation: self.generation,
                seq: 1,
                refresh: false,
            })
            .collect()
    }

    /// "No project": drop the briefing; replies still in flight become stale.
    pub fn clear(&mut self) {
        self.generation += 1;
        self.briefing = None;
        self.details = None;
        self.revision += 1;
    }

    /// Follow the selection: open a briefing when a different project or
    /// path is current, clear it when none is. Nothing happens when the
    /// briefing already belongs to `current`.
    pub fn sync(&mut self, current: Option<&Stamp>) -> Vec<Request> {
        let have = self.briefing.as_ref().map(|b| (&b.project_id, &b.path_id));
        match (current, have) {
            (Some(stamp), have) if have != Some((&stamp.project_id, &stamp.path_id)) => {
                self.open(stamp)
            }
            (None, Some(_)) => {
                self.clear();
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    /// Re-send one section's request, leaving the others alone. `None` when
    /// there is no briefing or that section is already loading.
    pub fn rerun(&mut self, section: Section) -> Option<Request> {
        let briefing = self.briefing.as_mut()?;
        let loading = match section {
            Section::History => briefing.history.is_loading(),
            Section::Overview => briefing.overview.is_loading(),
            Section::Commands => briefing.commands.is_loading(),
        };
        if loading {
            return None;
        }
        match section {
            Section::History => briefing.history = Slot::Loading,
            Section::Overview => briefing.overview = Slot::Loading,
            Section::Commands => {
                briefing.commands = Slot::Loading;
                self.details = None;
            }
        }
        briefing.seqs[section.index()] += 1;
        briefing.caches[section.index()] = None;
        self.revision += 1;
        Some(Request {
            section,
            project_id: briefing.project_id.clone(),
            path_id: briefing.path_id.clone(),
            generation: briefing.generation,
            seq: briefing.seqs[section.index()],
            refresh: true,
        })
    }

    /// Whether a question is in flight (Ask is then disabled).
    pub fn question_loading(&self) -> bool {
        self.briefing
            .as_ref()
            .and_then(|b| b.question.as_ref())
            .is_some_and(|q| q.slot.is_loading())
    }

    /// The user asked `text`. Validates locally: a blank question does
    /// nothing, an oversized one shows its message in place. Otherwise the
    /// question slot goes to `Loading` (the default briefing is untouched)
    /// and the request to send is returned. `None` without a briefing or
    /// while another question is in flight.
    pub fn ask(&mut self, text: &str) -> Option<QuestionRequest> {
        let briefing = self.briefing.as_mut()?;
        if briefing
            .question
            .as_ref()
            .is_some_and(|q| q.slot.is_loading())
        {
            return None;
        }
        if text.trim().is_empty() {
            return None;
        }
        if let Err(error) = validate_question(text) {
            briefing.question = Some(QuestionState {
                text: text.to_owned(),
                slot: Slot::Failed(error),
            });
            self.revision += 1;
            return None;
        }
        briefing.question_seq += 1;
        briefing.question = Some(QuestionState {
            text: text.to_owned(),
            slot: Slot::Loading,
        });
        self.revision += 1;
        Some(QuestionRequest {
            project_id: briefing.project_id.clone(),
            path_id: briefing.path_id.clone(),
            generation: briefing.generation,
            seq: briefing.question_seq,
            prompt: text.to_owned(),
        })
    }

    /// Apply a question reply. Returns whether it was current; a reply for
    /// another project, path or generation, or for an older question, is
    /// dropped. Only the question slot changes.
    pub fn apply_question(&mut self, message: QuestionMessage) -> bool {
        let QuestionMessage { request, outcome } = message;
        let Some(briefing) = self.briefing.as_mut() else {
            return false;
        };
        if briefing.project_id != request.project_id
            || briefing.path_id != request.path_id
            || briefing.generation != request.generation
            || briefing.question_seq != request.seq
        {
            return false;
        }
        let Some(question) = briefing.question.as_mut() else {
            return false;
        };
        question.slot = match outcome {
            Ok(delivered) => Slot::Ready(delivered.result),
            Err(error) => Slot::Failed(error),
        };
        self.revision += 1;
        true
    }

    /// Apply a reply. Returns whether it was current; a reply for another
    /// project or path, an older generation, or a section re-run since is
    /// dropped.
    pub fn apply(&mut self, message: BriefingMessage) -> bool {
        let BriefingMessage { request, outcome } = message;
        let Some(briefing) = self.briefing.as_mut() else {
            return false;
        };
        if briefing.project_id != request.project_id
            || briefing.path_id != request.path_id
            || briefing.generation != request.generation
            || briefing.seqs[request.section.index()] != request.seq
        {
            return false;
        }
        let mismatch = || ApiError::decode("the API answered with a different kind of result");
        match (request.section, outcome) {
            (Section::History, Ok(Reply::Summary(delivered))) => {
                briefing.caches[request.section.index()] = delivered.cache;
                briefing.history = Slot::Ready(delivered.result);
            }
            (Section::Overview, Ok(Reply::Summary(delivered))) => {
                briefing.caches[request.section.index()] = delivered.cache;
                briefing.overview = Slot::Ready(delivered.result);
            }
            (Section::Commands, Ok(Reply::Commands(delivered))) => {
                briefing.caches[request.section.index()] = delivered.cache;
                briefing.commands = Slot::Ready(delivered.result);
            }
            (Section::History, Err(error)) => briefing.history = Slot::Failed(error),
            (Section::Overview, Err(error)) => briefing.overview = Slot::Failed(error),
            (Section::Commands, Err(error)) => briefing.commands = Slot::Failed(error),
            (Section::History, Ok(_)) => briefing.history = Slot::Failed(mismatch()),
            (Section::Overview, Ok(_)) => briefing.overview = Slot::Failed(mismatch()),
            (Section::Commands, Ok(_)) => briefing.commands = Slot::Failed(mismatch()),
        }
        self.revision += 1;
        true
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use daftprompt_types::{AgentTask, Payload, Run, RunStatus};

    pub(crate) fn run() -> Run {
        Run {
            id: "run".into(),
            agent: "chronicler".into(),
            provider: Some("p".into()),
            model: Some("m".into()),
            prompt_version: Some("v".into()),
            started_at: "t".into(),
            ended_at: Some("t".into()),
            status: RunStatus::Done,
            attempts: 1,
            consistency_followup: false,
            consistency_used: false,
            project_id: None,
        }
    }

    pub(crate) fn briefing_result(project: &str, summary: &str) -> BriefingResult {
        BriefingResult {
            project_id: project.into(),
            task: AgentTask::Default,
            prompt_payload: None,
            summary_payload: Payload {
                hash: "h".into(),
                content: summary.into(),
                created_at: "t".into(),
            },
            summary_node_id: "s".into(),
            nodes: Vec::new(),
            node_contexts: Vec::new(),
            citations: Vec::new(),
            notices: Vec::new(),
            profile: None,
            run: run(),
            run_inputs: Vec::new(),
            tool_calls: Vec::new(),
            tool_payloads: Vec::new(),
        }
    }

    pub(crate) fn stamp(project: &str) -> Stamp {
        Stamp {
            project_id: project.into(),
            path_id: None,
        }
    }

    fn path_stamp(project: &str, path: &str) -> Stamp {
        Stamp {
            project_id: project.into(),
            path_id: Some(path.into()),
        }
    }

    pub(crate) fn delivered<T>(result: T) -> Delivered<T> {
        Delivered {
            result,
            project_path_id: None,
            cache: None,
            setup_checks: Vec::new(),
        }
    }

    fn reply(request: &Request, outcome: Result<Reply, ApiError>) -> BriefingMessage {
        BriefingMessage {
            request: request.clone(),
            outcome,
        }
    }

    fn summary(project: &str) -> Result<Reply, ApiError> {
        Ok(Reply::Summary(delivered(briefing_result(project, "text"))))
    }

    fn commands_reply(project: &str) -> Result<Reply, ApiError> {
        Ok(Reply::Commands(delivered(CommandsResult {
            briefing: briefing_result(project, "text"),
            commands: Vec::new(),
        })))
    }

    #[test]
    fn opening_a_project_starts_all_three_slots_loading() {
        let mut state = BriefingState::default();
        assert!(state.briefing().is_none());
        let requests = state.open(&stamp("p1"));
        assert_eq!(requests.len(), 3);
        let sections: Vec<_> = requests.iter().map(|r| r.section).collect();
        assert_eq!(sections, Section::ALL);
        let b = state.briefing().expect("a briefing");
        assert_eq!(b.project_id, "p1");
        assert!(b.history.is_loading() && b.overview.is_loading() && b.commands.is_loading());
        assert!(state.is_loading());
    }

    #[test]
    fn replies_fill_their_own_slots() {
        let mut state = BriefingState::default();
        let requests = state.open(&stamp("p1"));
        assert!(state.apply(reply(&requests[0], summary("p1"))));
        assert!(state.apply(reply(&requests[2], commands_reply("p1"))));
        assert!(state.apply(reply(&requests[1], Err(ApiError::new("timeout", "slow")))));
        let b = state.briefing().unwrap();
        assert!(matches!(b.history, Slot::Ready(_)));
        assert!(matches!(b.overview, Slot::Failed(_)));
        assert!(matches!(b.commands, Slot::Ready(_)));
        assert!(!state.is_loading());
    }

    #[test]
    fn stale_replies_are_dropped() {
        let mut state = BriefingState::default();
        let old = state.open(&stamp("p1"));
        let new = state.open(&stamp("p2"));
        // Another project and an older generation.
        assert!(!state.apply(reply(&old[0], summary("p1"))));
        assert!(state.briefing().unwrap().history.is_loading());
        // The same project opened again is a new generation too.
        let again = state.open(&stamp("p2"));
        assert!(!state.apply(reply(&new[0], summary("p2"))));
        assert!(state.apply(reply(&again[0], summary("p2"))));
    }

    #[test]
    fn a_reply_after_clearing_is_dropped() {
        let mut state = BriefingState::default();
        let requests = state.open(&stamp("p1"));
        state.clear();
        assert!(!state.apply(reply(&requests[0], summary("p1"))));
        assert!(state.briefing().is_none());
        assert!(!state.is_loading());
    }

    #[test]
    fn rerun_affects_only_its_own_slot() {
        let mut state = BriefingState::default();
        let requests = state.open(&stamp("p1"));
        for request in &requests {
            let outcome = match request.section {
                Section::Commands => commands_reply("p1"),
                _ => summary("p1"),
            };
            state.apply(reply(request, outcome));
        }
        let again = state.rerun(Section::Overview).expect("a request");
        assert_eq!(again.section, Section::Overview);
        assert_eq!(again.generation, requests[0].generation);
        let b = state.briefing().unwrap();
        assert!(b.overview.is_loading());
        assert!(matches!(b.history, Slot::Ready(_)));
        assert!(matches!(b.commands, Slot::Ready(_)));
        // Already loading: refused.
        assert!(state.rerun(Section::Overview).is_none());
        // The earlier overview reply (same generation, older seq) is stale.
        assert!(!state.apply(reply(&requests[1], summary("p1"))));
        assert!(state.apply(reply(&again, summary("p1"))));
    }

    #[test]
    fn rerun_without_a_briefing_does_nothing() {
        let mut state = BriefingState::default();
        assert!(state.rerun(Section::History).is_none());
    }

    #[test]
    fn clearing_resets_everything() {
        let mut state = BriefingState::default();
        state.open(&stamp("p1"));
        state.open_details(Details::List);
        state.clear();
        assert!(state.briefing().is_none());
        assert!(state.details().is_none());
        assert!(!state.is_loading());
    }

    #[test]
    fn the_tab_follows_project_open_and_parse_submit() {
        let mut state = BriefingState::default();
        state.set_tab(Tab::Parse);
        state.open(&stamp("p1"));
        assert_eq!(state.tab(), Tab::Project);
        state.parse_submitted();
        assert_eq!(state.tab(), Tab::Parse);
        state.set_tab(Tab::Project);
        assert_eq!(state.tab(), Tab::Project);
        state.set_tab(Tab::History);
        assert_eq!(state.tab(), Tab::History);
        // A new project lands on Project again.
        state.open(&stamp("p2"));
        assert_eq!(state.tab(), Tab::Project);
    }

    #[test]
    fn opening_or_switching_closes_the_details() {
        let mut state = BriefingState::default();
        state.open(&stamp("p1"));
        state.open_details(Details::Command("c1".into()));
        state.set_tab(Tab::Parse);
        assert!(state.details().is_none());
        state.open_details(Details::List);
        state.open(&stamp("p2"));
        assert!(state.details().is_none());
    }

    #[test]
    fn sync_follows_the_current_project() {
        let mut state = BriefingState::default();
        assert!(state.sync(None).is_empty());
        assert_eq!(state.sync(Some(&stamp("p1"))).len(), 3);
        // Unchanged: nothing is re-sent.
        assert!(state.sync(Some(&stamp("p1"))).is_empty());
        assert_eq!(state.sync(Some(&stamp("p2"))).len(), 3);
        assert!(state.sync(None).is_empty());
        assert!(state.briefing().is_none());
    }

    #[test]
    fn a_wrong_kind_of_reply_fails_the_slot() {
        let mut state = BriefingState::default();
        let requests = state.open(&stamp("p1"));
        assert!(state.apply(reply(&requests[2], summary("p1"))));
        assert!(matches!(
            state.briefing().unwrap().commands,
            Slot::Failed(_)
        ));
    }

    #[test]
    fn requests_carry_the_path_and_only_reruns_refresh() {
        let mut state = BriefingState::default();
        let requests = state.open(&path_stamp("p1", "w1"));
        assert!(
            requests
                .iter()
                .all(|r| r.path_id.as_deref() == Some("w1") && !r.refresh)
        );
        state.apply(reply(&requests[0], summary("p1")));
        let again = state.rerun(Section::History).expect("a request");
        assert_eq!(again.path_id.as_deref(), Some("w1"));
        assert!(again.refresh);
    }

    #[test]
    fn a_path_change_reopens_and_drops_late_replies_from_the_old_path() {
        let mut state = BriefingState::default();
        let old = state.open(&path_stamp("p1", "d"));
        // Same project, other path: a new briefing.
        assert!(state.sync(Some(&path_stamp("p1", "d"))).is_empty());
        let new = state.sync(Some(&path_stamp("p1", "w")));
        assert_eq!(new.len(), 3);
        assert!(state.briefing().unwrap().history.is_loading());
        assert!(!state.apply(reply(&old[0], summary("p1"))));
        assert!(state.briefing().unwrap().history.is_loading());
        assert!(state.apply(reply(&new[0], summary("p1"))));
    }

    #[test]
    fn a_reply_with_the_same_generation_but_another_path_is_dropped() {
        let mut state = BriefingState::default();
        let requests = state.open(&path_stamp("p1", "d"));
        let mut forged = requests[0].clone();
        forged.path_id = Some("w".into());
        assert!(!state.apply(reply(&forged, summary("p1"))));
        assert!(state.apply(reply(&requests[0], summary("p1"))));
    }

    #[test]
    fn cache_metadata_is_kept_per_section_and_cleared_on_rerun() {
        use daftprompt_types::CacheKind;
        let mut state = BriefingState::default();
        let requests = state.open(&path_stamp("p1", "w"));
        let mut reused = delivered(briefing_result("p1", "text"));
        reused.cache = Some(CacheDelivery {
            requested_path_id: "w".into(),
            source_path_id: "d".into(),
            response_id: "r1".into(),
            captured_at: "2026-11-08T10:30:00Z".into(),
            kind: CacheKind::OtherPath,
        });
        state.apply(reply(&requests[0], Ok(Reply::Summary(reused))));
        state.apply(reply(&requests[1], summary("p1")));
        let b = state.briefing().unwrap();
        assert_eq!(
            b.cache(Section::History).map(|c| c.kind),
            Some(CacheKind::OtherPath)
        );
        assert!(b.cache(Section::Overview).is_none());
        state.rerun(Section::History);
        assert!(state.briefing().unwrap().cache(Section::History).is_none());
    }
    fn answer(project: &str, text: &str) -> Delivered<BriefingResult> {
        let mut result = briefing_result(project, text);
        result.task = AgentTask::Prompt;
        delivered(result)
    }

    fn question_reply(request: &QuestionRequest, text: &str) -> QuestionMessage {
        QuestionMessage {
            request: request.clone(),
            outcome: Ok(answer(&request.project_id, text)),
        }
    }

    fn opened_with_history() -> (BriefingState, Vec<Request>) {
        let mut state = BriefingState::default();
        let requests = state.open(&stamp("p1"));
        state.apply(reply(&requests[0], summary("p1")));
        (state, requests)
    }

    #[test]
    fn asking_sends_the_question_untrimmed_and_leaves_history_alone() {
        let (mut state, _) = opened_with_history();
        let before = state.briefing().unwrap().history.clone();
        let request = state
            .ask("  Did we work on Epic 005?\n")
            .expect("a request");
        assert_eq!(request.prompt, "  Did we work on Epic 005?\n");
        assert_eq!(request.project_id, "p1");
        assert!(state.question_loading() && state.is_loading());
        assert_eq!(state.briefing().unwrap().history, before);
        assert!(state.apply_question(question_reply(&request, "Yes [1]")));
        let b = state.briefing().unwrap();
        let Some(QuestionState {
            slot: Slot::Ready(result),
            ..
        }) = &b.question
        else {
            panic!("an answer");
        };
        assert_eq!(result.summary_payload.content, "Yes [1]");
        assert_eq!(b.history, before, "the default briefing is untouched");
        assert!(b.cache(Section::History).is_none());
    }

    #[test]
    fn question_errors_stay_in_the_question_slot() {
        let (mut state, _) = opened_with_history();
        let before = state.briefing().unwrap().history.clone();
        let request = state.ask("q").unwrap();
        state.apply_question(QuestionMessage {
            request,
            outcome: Err(ApiError::new("timeout", "slow")),
        });
        let b = state.briefing().unwrap();
        assert!(matches!(b.question.as_ref().unwrap().slot, Slot::Failed(_)));
        assert_eq!(b.history, before);
    }

    #[test]
    fn blank_questions_do_nothing_and_oversized_ones_fail_locally() {
        let (mut state, _) = opened_with_history();
        assert!(state.ask("").is_none());
        assert!(state.ask(" \n\t ").is_none());
        assert!(state.briefing().unwrap().question.is_none());
        assert!(validate_question("ok").is_ok());
        assert!(validate_question(&"x".repeat(QUESTION_MAX_BYTES)).is_ok());
        assert!(validate_question(&"é".repeat(QUESTION_MAX_BYTES / 2 + 1)).is_err());
        let revision = state.revision();
        assert!(state.ask(&"x".repeat(QUESTION_MAX_BYTES + 1)).is_none());
        assert!(state.revision() > revision);
        let question = state.briefing().unwrap().question.as_ref().unwrap();
        assert!(matches!(&question.slot, Slot::Failed(e) if e.kind == "invalid_request"));
        assert!(!state.question_loading());
    }

    #[test]
    fn a_second_question_waits_and_an_older_reply_is_dropped() {
        let (mut state, _) = opened_with_history();
        let first = state.ask("one").unwrap();
        assert!(state.ask("two").is_none(), "one in flight at a time");
        state.apply_question(question_reply(&first, "first"));
        let second = state.ask("two").unwrap();
        assert_eq!(second.seq, first.seq + 1);
        assert!(!state.apply_question(question_reply(&first, "stale")));
        assert!(state.question_loading());
        assert!(state.apply_question(question_reply(&second, "second")));
    }

    #[test]
    fn replies_for_another_selection_are_dropped_and_selection_clears_the_question() {
        let (mut state, _) = opened_with_history();
        let request = state.ask("q").unwrap();
        // Another path of the same project, then another project.
        state.open(&path_stamp("p1", "w2"));
        assert!(state.briefing().unwrap().question.is_none());
        assert!(!state.apply_question(question_reply(&request, "late")));
        assert!(state.briefing().unwrap().question.is_none());
        state.open(&stamp("p2"));
        assert!(!state.apply_question(question_reply(&request, "late")));
        // Reopening the same selection is a new generation too.
        let again = state.ask("q").unwrap();
        state.open(&stamp("p2"));
        assert!(!state.apply_question(question_reply(&again, "late")));
        state.clear();
        assert!(!state.apply_question(question_reply(&again, "late")));
    }
}
