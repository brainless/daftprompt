//! Chronicler: the git-history briefing agent of
//! [Epic 006](../../../epics/006-project-briefing.md).
//!
//! Two routes, chosen by [`Briefer::brief`] from the request's prompt:
//!
//! - No prompt: [`Chronicler::summarize_recent`] preloads recent history and
//!   requests a plain-text summary with no tools (`chronicler-summary-v1`).
//! - A prompt: [`Chronicler::answer`] lets the model query history with two
//!   read-only tools (`git_log`, `git_show`) and submit a typed
//!   [`BriefingExtraction`](daftprompt_types::BriefingExtraction) through a
//!   schema-defined output tool: a Markdown answer and the commits it cites
//!   (`chronicler-query-v1`). Rust validates every citation against what the
//!   tools actually returned in that run and builds all records; the model
//!   never proposes IDs, hashes of unseen commits, or labels.
//!
//! A prompt becomes a root prompt node. The multi-turn loop, attempts and
//! timeout come from the shared [`project_agent`](crate::project_agent)
//! runner. Tests use [`ChroniclerModel`] stubs and an in-memory git double and
//! never need model credentials.

mod config;
mod graph;
mod model;
pub mod prompt;
mod validate;

use std::sync::Arc;

use daftprompt_types::{AgentInfo, AgentTaskRequest, BriefingResult, ParseError};

pub use config::{
    COMMIT_COUNT_ENV, ChroniclerConfig, DEFAULT_COMMIT_COUNT, DEFAULT_MAX_AGENT_TURNS,
    DEFAULT_MAX_ATTEMPTS, DEFAULT_MAX_CITATIONS, DEFAULT_MAX_PROMPT_BYTES,
    DEFAULT_MAX_SUMMARY_BYTES, DEFAULT_MODEL, DEFAULT_PROVIDER, DEFAULT_TIMEOUT, MODEL_ENV,
    PROVIDER_ENV,
};
pub use model::{
    BoxFuture, ChroniclerInput, ChroniclerModel, ChroniclerTools, ModelError, RigChronicler,
};
pub use prompt::{
    QUERY_PROMPT_VERSION, QUERY_SYSTEM_PROMPT, SUMMARY_PROMPT_VERSION, SUMMARY_SYSTEM_PROMPT,
};

use crate::access::ProjectScope;
use crate::git_tools::{GitHistory, GitToolbox, GixHistory};
use crate::project_agent::{Briefer, RunLimits, Toolset, run_attempts};
use crate::scribe::support;
use crate::store::ReuseInputsV1;

/// Builds the git backend for a granted project.
type HistoryFactory = dyn Fn(&ProjectScope) -> Arc<dyn GitHistory> + Send + Sync;

/// The Chronicler agent, parameterised by its model.
pub struct Chronicler<M: ChroniclerModel> {
    config: ChroniclerConfig,
    model: M,
    history: Arc<HistoryFactory>,
}

impl<M: ChroniclerModel> Chronicler<M> {
    /// A Chronicler that reads history by running `git` in the project root.
    pub fn new(config: ChroniclerConfig, model: M) -> Self {
        let tools = config.tools.clone();
        Self {
            config,
            model,
            history: Arc::new(move |scope| Arc::new(GixHistory::new(&scope.root, &tools))),
        }
    }

    /// Read history through `factory` instead of the in-process `gix` reader, for
    /// example an in-memory double in tests.
    pub fn with_history(
        mut self,
        factory: impl Fn(&ProjectScope) -> Arc<dyn GitHistory> + Send + Sync + 'static,
    ) -> Self {
        self.history = Arc::new(factory);
        self
    }

    /// The active configuration.
    pub fn config(&self) -> &ChroniclerConfig {
        &self.config
    }

    /// Answer a question from history through the git tools.
    ///
    /// This is the route of every request with a prompt. The request is
    /// validated before any model call: an oversized prompt or author is
    /// rejected, never truncated. A request without a usable prompt (absent or
    /// blank) is not a question and is refused as an invalid request; the
    /// [`Briefer`] impl sends it to [`Chronicler::summarize_recent`] instead.
    /// Each attempt then runs the model with a fresh toolbox. Invalid
    /// output (a bad schema, no submission, a turn-limit overrun, an unseen or
    /// ambiguous commit citation, or a bad marker) consumes the attempt
    /// budget, and each retry gets the rejection reason and fresh tools. A provider
    /// error or an attempt timeout (which covers the whole tool loop) is
    /// returned immediately. A partial result is never returned.
    ///
    /// A folder that is not a repository is not an error: the answer says so
    /// and carries a notice.
    pub async fn answer(
        &self,
        request: AgentTaskRequest,
        scope: &ProjectScope,
    ) -> Result<BriefingResult, ParseError> {
        check_request(&request, &self.config)?;
        let Some(question) = request.prompt_text() else {
            return Err(ParseError::InvalidRequest {
                detail: "a history question needs a prompt".to_owned(),
            });
        };
        let prompt = prompt::render_query_prompt(question);
        let history = (self.history)(scope);

        let started_at = support::now();
        let run_id = support::new_id("run");
        let log = crate::agent_log::AgentLog::new("chronicler", &run_id);
        let limits = RunLimits {
            max_turns: self.config.max_agent_turns,
            max_attempts: self.config.max_attempts,
            timeout: self.config.timeout,
        };
        let completed = run_attempts(
            limits,
            &prompt,
            || {
                let tools = Arc::new(ChroniclerTools::new(
                    history.clone(),
                    self.config.tools.clone(),
                ));
                tools.recorder().set_log(log.clone());
                tools
            },
            |input| self.model.answer_with_tools(input),
            |extraction, tools| validate::validate(extraction, tools.recorder(), &self.config),
        )
        .await?;

        let calls = completed.toolset.git().recorder().calls();
        graph::build(graph::Built {
            tool_based: true,
            request: &request,
            extraction: &completed.extraction,
            citations: &completed.validated,
            git: completed.toolset.git(),
            calls: &calls,
            config: &self.config,
            project_id: scope.project_id.clone(),
            run_id,
            started_at,
            attempts: completed.attempts,
        })
    }

    /// Default task: Rust reads recent history once, then the model returns
    /// plain text. No tools are exposed and the request's prompt, if any, is
    /// ignored (the [`Briefer`] impl only routes prompt-less requests here).
    pub async fn summarize_recent(
        &self,
        request: AgentTaskRequest,
        scope: &ProjectScope,
    ) -> Result<BriefingResult, ParseError> {
        check_request(&request, &self.config)?;
        let started_at = support::now();
        let run_id = support::new_id("run");
        let log = crate::agent_log::AgentLog::new("chronicler", &run_id);
        let tools = Arc::new(ChroniclerTools::new(
            (self.history)(scope),
            self.config.tools.clone(),
        ));
        tools.recorder().set_log(log.clone());
        let reader = tools.clone();
        let count = self
            .config
            .commit_count
            .max(1)
            .min(self.config.tools.max_log_commits.max(1));
        let history = tokio::task::spawn_blocking(move || {
            reader
                .git()
                .call("git_log", serde_json::json!({"count": count}))
                .text
        })
        .await
        .map_err(|error| ParseError::Internal {
            detail: format!("history read failed: {error}"),
        })?;
        let prompt = prompt::render_summary_prompt(&history);
        let completed = run_attempts(
            RunLimits {
                max_turns: 1,
                max_attempts: self.config.max_attempts,
                timeout: self.config.timeout,
            },
            &prompt,
            || {
                tools.recorder().set_log(log.clone());
                tools.clone()
            },
            |input| {
                Box::pin(async move {
                    let summary = self.model.summarize_recent(input.prompt).await?;
                    Ok(daftprompt_types::BriefingExtraction {
                        summary,
                        citations: vec![],
                    })
                })
            },
            |extraction, _| {
                if extraction.summary.trim().is_empty()
                    || extraction.summary.len() > self.config.max_summary_bytes
                {
                    Err("the summary is empty or exceeds the output limit".to_owned())
                } else {
                    Ok(Vec::new())
                }
            },
        )
        .await?;
        let calls = tools.recorder().calls();
        graph::build(graph::Built {
            tool_based: false,
            request: &request,
            extraction: &completed.extraction,
            citations: &completed.validated,
            git: tools.git(),
            calls: &calls,
            config: &self.config,
            project_id: scope.project_id.clone(),
            run_id,
            started_at,
            attempts: completed.attempts,
        })
    }

    /// Repeat the recorded `git_log` call against `scope` and compare its
    /// output hash with the stored one. This catches a different repository
    /// view (a shallow clone, other history limits) at the same `HEAD`. The
    /// working tree is not consulted: dirtiness does not change history.
    pub async fn verify_reuse(
        &self,
        inputs: &ReuseInputsV1,
        scope: &ProjectScope,
    ) -> Result<(), String> {
        let ReuseInputsV1::Chronicler {
            git_log_args,
            git_log_output_hash,
        } = inputs
        else {
            return Err("the stored inputs are not a Chronicler's".to_owned());
        };
        let toolbox = GitToolbox::new((self.history)(scope), self.config.tools.clone());
        let args = git_log_args.clone();
        let response = tokio::task::spawn_blocking(move || toolbox.call("git_log", args))
            .await
            .map_err(|error| format!("the history check failed: {error}"))?;
        if response.is_error {
            return Err("the history could not be read for comparison".to_owned());
        }
        if support::content_hash(&response.text) != *git_log_output_hash {
            return Err("the history differs from the stored response's".to_owned());
        }
        Ok(())
    }

    /// A hash of everything that determines this agent's output for a task:
    /// see [`Briefer::cache_identity`]. Both routes' system prompts (version and
    /// text) are included, so editing either changes the key. Prompted requests
    /// are never reused, but their stored rows carry this key too.
    pub fn cache_identity(&self) -> String {
        let settings = self.config.model_settings();
        crate::project_agent::config_key(
            "chronicler",
            &settings.provider,
            &settings.model,
            &[
                (
                    prompt::SUMMARY_PROMPT_VERSION,
                    prompt::SUMMARY_SYSTEM_PROMPT,
                ),
                (prompt::QUERY_PROMPT_VERSION, prompt::QUERY_SYSTEM_PROMPT),
            ],
            self.config.cache_settings(),
        )
    }

    /// How this agent is configured, for `GET /agents`. `prompt_version` lists
    /// both routes, comma separated: the default summary, then the question
    /// route.
    pub fn info(&self) -> AgentInfo {
        AgentInfo {
            kind: "chronicler".to_owned(),
            provider: self.config.provider.clone(),
            model: self.config.model.clone(),
            prompt_version: format!(
                "{},{}",
                prompt::SUMMARY_PROMPT_VERSION,
                prompt::QUERY_PROMPT_VERSION
            ),
        }
    }
}

fn check_request(request: &AgentTaskRequest, config: &ChroniclerConfig) -> Result<(), ParseError> {
    if let Some(prompt) = request.prompt_text()
        && prompt.len() > config.max_prompt_bytes
    {
        return Err(ParseError::OversizedInput {
            detail: format!(
                "the prompt is {} bytes, over the limit of {}",
                prompt.len(),
                config.max_prompt_bytes
            ),
        });
    }
    if request.prompt_author().len() > config::MAX_AUTHOR_BYTES {
        return Err(ParseError::InvalidRequest {
            detail: format!(
                "the author is longer than {} bytes",
                config::MAX_AUTHOR_BYTES
            ),
        });
    }
    Ok(())
}

impl Chronicler<RigChronicler> {
    /// A Chronicler over any Rig completion model. The caller builds the
    /// provider client, for example with [`crate::llm::build_model`].
    pub fn from_rig_model<M>(config: ChroniclerConfig, model: M) -> Self
    where
        M: Into<rig::DynModel<rig::operation::Completion>>,
    {
        Self::new(config, RigChronicler::from_model(model))
    }
}

impl<M> Briefer for Chronicler<M>
where
    M: ChroniclerModel + 'static,
{
    fn info(&self) -> AgentInfo {
        Chronicler::info(self)
    }

    fn cache_identity(&self) -> String {
        Chronicler::cache_identity(self)
    }

    fn brief<'a>(
        &'a self,
        request: AgentTaskRequest,
        scope: &ProjectScope,
    ) -> BoxFuture<'a, Result<BriefingResult, ParseError>> {
        let scope = scope.clone();
        Box::pin(async move {
            // The one dispatch point: no usable prompt is the default task.
            if request.prompt_text().is_none() {
                Chronicler::summarize_recent(self, request, &scope).await
            } else {
                Chronicler::answer(self, request, &scope).await
            }
        })
    }

    fn verify_reuse<'a>(
        &'a self,
        inputs: &'a ReuseInputsV1,
        scope: &ProjectScope,
    ) -> BoxFuture<'a, Result<(), String>> {
        let scope = scope.clone();
        Box::pin(async move { Chronicler::verify_reuse(self, inputs, &scope).await })
    }
}
