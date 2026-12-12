//! Opt-in live evaluation of Chronicler's history questions (Epic 010, Task F).
//!
//! Built only with `--features live-eval`; it calls a model only when
//! `DAFTPROMPT_EVAL_LIVE=1` is set. Without that flag, or without provider
//! credentials, it writes a report that records the evaluation as not run. It never
//! fabricates model results. The fixture is a synthetic repository built with gix in a
//! temporary directory; nothing from the user's own repositories is sent to the model.
//!
//! Environment:
//!
//! - `DAFTPROMPT_EVAL_LIVE=1` — required to call the model.
//! - `DAFTPROMPT_CHRONICLER_PROVIDER` / `DAFTPROMPT_CHRONICLER_MODEL`, then the shared
//!   `DAFTPROMPT_PROVIDER` / `DAFTPROMPT_MODEL` (built-in `neuralwatt` / `glm-5.3-flash`).
//! - The provider's `*_API_KEY` (and optional `*_BASE_URL`); a `.env` file in the working
//!   directory (or a parent) is loaded first, real environment variables win.
//! - `DAFTPROMPT_EVAL_MAX_ATTEMPTS`, `DAFTPROMPT_EVAL_TIMEOUT_SECS` — override the
//!   Chronicler defaults.
//!
//! ```text
//! evaluate-chronicler [--output FILE] [--limit N]
//! ```

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use daftprompt_core::ProjectScope;
use daftprompt_core::chronicler::{Chronicler, ChroniclerConfig, QUERY_PROMPT_VERSION};
use daftprompt_core::eval::{
    ChroniclerCaseRun, ChroniclerObserved, ChroniclerReport, ChroniclerRunStatus, build_repository,
    chronicler_metadata, resolve_questions, score_chronicler, subjects_by_hash,
};
use daftprompt_core::llm::{ModelSettings, build_model};
use daftprompt_types::{AgentTaskRequest, ParseError};

#[tokio::main]
async fn main() -> ExitCode {
    match run().await {
        Ok(code) => code,
        Err(error) => {
            eprintln!("evaluate-chronicler: {error}");
            ExitCode::from(2)
        }
    }
}

async fn run() -> Result<ExitCode, String> {
    match dotenvy::dotenv() {
        Ok(_) => {}
        Err(error) if error.not_found() => {}
        Err(error) => return Err(format!("could not load .env: {error}")),
    }
    let Some(options) = parse_args(env::args().skip(1))? else {
        print_usage();
        return Ok(ExitCode::SUCCESS);
    };

    let dir = TempRepoDir::create()?;
    let repo = build_repository(&dir.0)?;
    let mut questions = resolve_questions(&repo)?;
    if let Some(limit) = options.limit {
        questions.truncate(limit);
    }
    if questions.is_empty() {
        return Err("the selected question set is empty".to_owned());
    }
    let known: BTreeSet<String> = repo.commits.iter().map(|(_, h)| h.clone()).collect();
    let subjects = subjects_by_hash(&repo);

    let mut config = ChroniclerConfig::from_env();
    if let Some(raw) = env_string("DAFTPROMPT_EVAL_MAX_ATTEMPTS") {
        config.max_attempts = raw
            .parse()
            .map_err(|_| "DAFTPROMPT_EVAL_MAX_ATTEMPTS expects an integer".to_owned())?;
    }
    if let Some(raw) = env_string("DAFTPROMPT_EVAL_TIMEOUT_SECS") {
        let secs: u64 = raw
            .parse()
            .map_err(|_| "DAFTPROMPT_EVAL_TIMEOUT_SECS expects an integer".to_owned())?;
        config.timeout = Duration::from_secs(secs);
    }
    let provider = config.provider.clone().unwrap_or_default();
    let model = config.model.clone().unwrap_or_default();
    let mut report = ChroniclerReport::new(
        chronicler_metadata(
            Some(provider.clone()),
            Some(model.clone()),
            QUERY_PROMPT_VERSION,
            config.max_attempts,
            config.timeout,
        ),
        &questions,
        repo.commits.len(),
    );

    if !env_string("DAFTPROMPT_EVAL_LIVE")
        .is_some_and(|v| matches!(v.as_str(), "1" | "true" | "yes"))
    {
        report.not_run = Some(
            "DAFTPROMPT_EVAL_LIVE was not set, so no model was called and no model results are recorded."
                .to_owned(),
        );
        return finish(&options.output, &report, ExitCode::SUCCESS);
    }
    let completion = match build_model(&ModelSettings::new(provider.clone(), model.clone())) {
        Ok(completion) => completion,
        Err(error) => {
            report.not_run = Some(format!(
                "the live run could not start for provider {provider:?}: {error}"
            ));
            return finish(&options.output, &report, ExitCode::from(2));
        }
    };
    let chronicler = Chronicler::from_rig_model(config.clone(), completion);
    let scope = ProjectScope {
        project_id: "eval-project".to_owned(),
        project_path_id: "eval-path".to_owned(),
        root: dir.0.clone(),
    };

    println!(
        "running {} question(s) with prompt {QUERY_PROMPT_VERSION}, {provider}/{model}",
        questions.len()
    );
    for question in &questions {
        let request = AgentTaskRequest {
            prompt: Some(question.text.to_owned()),
            author: None,
            project_path_id: None,
            refresh: true,
        };
        let expected_subjects: Vec<String> = question
            .expected
            .iter()
            .filter_map(|h| subjects.get(h).cloned())
            .collect();
        let started = Instant::now();
        let outcome = chronicler.answer(request, &scope).await;
        let latency_ms = started.elapsed().as_secs_f64() * 1_000.0;
        let status = match outcome {
            Ok(result) => {
                let observed = ChroniclerObserved::from_result(&result);
                let score = score_chronicler(question, &observed, &known);
                println!(
                    "ok   {:<22} recall {:?} precision {:?} false_claim {} tools {} attempts {} {:.1} ms",
                    question.id,
                    score.recall,
                    score.precision,
                    score.false_claim,
                    score.tool_calls,
                    score.attempts,
                    latency_ms
                );
                let cited_subjects = observed
                    .cited
                    .iter()
                    .map(|h| {
                        known
                            .iter()
                            .find(|k| k.starts_with(&h.to_lowercase()))
                            .and_then(|k| subjects.get(k))
                            .cloned()
                            .unwrap_or_else(|| format!("(unknown commit {h})"))
                    })
                    .collect();
                ChroniclerRunStatus::Scored {
                    score: Box::new(score),
                    answer: observed.answer,
                    cited_subjects,
                }
            }
            Err(error) => {
                let attempts = match &error {
                    ParseError::InvalidOutput { attempts, .. } => Some(*attempts),
                    _ => None,
                };
                println!("FAIL {:<22} {}: {error}", question.id, error.kind());
                ChroniclerRunStatus::Failed {
                    kind: error.kind().to_owned(),
                    detail: error.to_string(),
                    attempts,
                }
            }
        };
        report.push(ChroniclerCaseRun {
            question_id: question.id.to_owned(),
            question: question.text.to_owned(),
            expected_subjects,
            latency_ms,
            status,
        });
    }
    let failed = report
        .runs
        .iter()
        .any(|r| matches!(r.status, ChroniclerRunStatus::Failed { .. }));
    finish(
        &options.output,
        &report,
        if failed {
            ExitCode::from(1)
        } else {
            ExitCode::SUCCESS
        },
    )
}

/// A fresh directory under the system temp dir, removed on drop.
struct TempRepoDir(PathBuf);

impl TempRepoDir {
    fn create() -> Result<Self, String> {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let path = env::temp_dir().join(format!(
            "daftprompt-chronicler-eval-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&path)
            .map_err(|e| format!("could not create {}: {e}", path.display()))?;
        Ok(Self(path))
    }
}

impl Drop for TempRepoDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn finish(path: &Path, report: &ChroniclerReport, code: ExitCode) -> Result<ExitCode, String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .map_err(|e| format!("could not create {}: {e}", parent.display()))?;
    }
    fs::write(path, report.render())
        .map_err(|e| format!("could not write {}: {e}", path.display()))?;
    if let Some(reason) = &report.not_run {
        println!("not run: {reason}");
    }
    println!("report written to {}", path.display());
    Ok(code)
}

#[derive(Debug)]
struct Options {
    output: PathBuf,
    limit: Option<usize>,
}

fn parse_args(args: impl Iterator<Item = String>) -> Result<Option<Options>, String> {
    let mut options = Options {
        output: Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../docs/evaluations/chronicler-baseline.md"),
        limit: None,
    };
    let mut args = args;
    while let Some(argument) = args.next() {
        let mut value = |flag: &str| args.next().ok_or_else(|| format!("{flag} needs a value"));
        match argument.as_str() {
            "--help" | "-h" => return Ok(None),
            "--output" => options.output = PathBuf::from(value("--output")?),
            "--limit" => {
                let raw = value("--limit")?;
                let parsed: usize = raw
                    .parse()
                    .map_err(|_| format!("--limit expects a positive integer, got {raw:?}"))?;
                if parsed == 0 {
                    return Err("--limit must be at least 1".to_owned());
                }
                options.limit = Some(parsed);
            }
            unknown => return Err(format!("unknown argument {unknown:?}; try --help")),
        }
    }
    Ok(Some(options))
}

fn print_usage() {
    println!(
        "Usage: evaluate-chronicler [--output FILE] [--limit N]\n\
         \n\
         Asks Chronicler the history questions over a synthetic gix-built repository.\n\
         Without DAFTPROMPT_EVAL_LIVE=1 and the provider's API key it writes a not-run\n\
         report and makes no model calls.\n\
         \n\
         Options:\n\
           --output FILE   report path (default: docs/evaluations/chronicler-baseline.md)\n\
           --limit N       ask only the first N questions\n\
           -h, --help      show this help"
    );
}

fn env_string(name: &str) -> Option<String> {
    env::var(name)
        .ok()
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
}
