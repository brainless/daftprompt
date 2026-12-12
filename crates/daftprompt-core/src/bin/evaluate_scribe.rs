//! Opt-in live evaluation of Scribe against the annotated fixture set.
//!
//! This binary is built only with `--features live-eval`, and it calls a model
//! only when `DAFTPROMPT_EVAL_LIVE=1` is set. Without that flag (or without
//! credentials) it writes a baseline report that explicitly records that no
//! live run happened. It never fabricates model results.
//!
//! Environment:
//!
//! - `DAFTPROMPT_EVAL_LIVE=1` — required to call the model.
//! - `DAFTPROMPT_EVAL_PROVIDER` — `openai` (default; OpenAI-compatible
//!   endpoints work through `OPENAI_BASE_URL`), `neuralwatt`, `cerebras`, or `groq`.
//! - `DAFTPROMPT_EVAL_MODEL` — model id, default `gpt-4o-mini` for `openai`,
//!   `qwen3.6-35b-fast` for `neuralwatt`, `gpt-oss-120b` for `cerebras`, and `openai/gpt-oss-20b` for `groq`.
//! - `DAFTPROMPT_EVAL_PROMPT_VERSION` — `scribe-v4` (default) or `scribe-v3`
//!   for the original prompt, segment rendering and segment-only output schema.
//! - `DAFTPROMPT_EVAL_PROMPT_VARIANT` — a registered Scribe prompt variant id,
//!   for example `chat-v1` (version `scribe-v4+chat-v1+<format>-v1`); unset keeps
//!   the original prompt. Unknown ids error; not allowed with `scribe-v3`.
//! - `DAFTPROMPT_EVAL_MAX_ATTEMPTS` — total attempts, default 3.
//! - `DAFTPROMPT_EVAL_TIMEOUT_SECS` — per-attempt timeout, default 60.
//! - `OPENAI_API_KEY` — read by the provider client, never by this crate.
//! - `NEURALWATT_API_KEY`, optional `NEURALWATT_BASE_URL` — for `neuralwatt`.
//! - `CEREBRAS_API_KEY`, optional `CEREBRAS_BASE_URL` — for `cerebras`.
//! - `GROQ_API_KEY`, optional `GROQ_BASE_URL` — for `groq`.
//!
//! A `.env` file in the working directory (or a parent) is loaded first; real
//! environment variables take precedence over it.
//!
//! Usage:
//!
//! ```text
//! evaluate-scribe [--project-grounded] [--fixtures DIR] [--output FILE] [--limit N]
//! ```

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use daftprompt_core::eval::{
    FixtureRun, FixtureStatus, GroundedReport, Prediction, Report, RunMetadata,
    default_fixture_dir, default_grounded_dir, evaluate, load_fixtures, load_grounded,
    now_timestamp, run_comparison, totals,
};
use daftprompt_core::llm::{ModelSettings, resolve_model_settings};
use daftprompt_core::scribe::prompt::{prompt_version, variant};
use daftprompt_core::{
    DEFAULT_MAX_ATTEMPTS, DEFAULT_TIMEOUT, PROMPT_VERSION, Scribe, ScribeConfig,
};
use daftprompt_types::{ContentType, ParseError, ParseRequest};
use rig::DynModel;
use rig::operation::Completion;
use rig::providers::openai::{OpenAI, OpenAIConfig};

const PROVIDER_OPENAI: &str = "openai";
const PROVIDER_NEURALWATT: &str = "neuralwatt";
const PROVIDER_CEREBRAS: &str = "cerebras";
const PROVIDER_GROQ: &str = "groq";
/// Neuralwatt's OpenAI-compatible base URL (<https://docs.neuralwatt.com/api/overview.md>).
const DEFAULT_NEURALWATT_BASE_URL: &str = "https://api.neuralwatt.com/v1";
const DEFAULT_CEREBRAS_BASE_URL: &str = "https://api.cerebras.ai/v1";
const DEFAULT_GROQ_BASE_URL: &str = "https://api.groq.com/openai/v1";

#[tokio::main]
async fn main() -> ExitCode {
    match run().await {
        Ok(code) => code,
        Err(error) => {
            eprintln!("evaluate-scribe: {error}");
            ExitCode::from(2)
        }
    }
}

async fn run() -> Result<ExitCode, String> {
    load_dotenv()?;
    let options = match parse_args(env::args().skip(1))? {
        Some(options) => options,
        None => {
            print_usage();
            return Ok(ExitCode::SUCCESS);
        }
    };

    if options.project_grounded {
        return run_grounded(&options).await;
    }

    let mut fixtures = load_fixtures(&options.fixtures)
        .map_err(|error| format!("could not load fixtures: {error}"))?;
    if let Some(limit) = options.limit {
        fixtures.truncate(limit);
    }
    if fixtures.is_empty() {
        return Err("the selected fixture set is empty".to_owned());
    }

    // The evaluation's own pair, then the shared DAFTPROMPT_PROVIDER / DAFTPROMPT_MODEL.
    let ModelSettings { provider, model } = resolve_model_settings(
        "DAFTPROMPT_EVAL_PROVIDER",
        "DAFTPROMPT_EVAL_MODEL",
        |name| env::var(name).ok(),
    );
    let max_attempts = env_u32("DAFTPROMPT_EVAL_MAX_ATTEMPTS", DEFAULT_MAX_ATTEMPTS)?;
    let timeout_secs = env_u64("DAFTPROMPT_EVAL_TIMEOUT_SECS", DEFAULT_TIMEOUT.as_secs())?;
    let timeout = Duration::from_secs(timeout_secs);
    let requested_prompt =
        env_string("DAFTPROMPT_EVAL_PROMPT_VERSION").unwrap_or_else(|| PROMPT_VERSION.to_owned());
    if !matches!(requested_prompt.as_str(), "scribe-v3" | "scribe-v4") {
        return Err("DAFTPROMPT_EVAL_PROMPT_VERSION must be scribe-v3 or scribe-v4".into());
    }
    let legacy_v3 = requested_prompt == "scribe-v3";
    let variant = match env_string("DAFTPROMPT_EVAL_PROMPT_VARIANT") {
        None => None,
        Some(_) if legacy_v3 => {
            return Err("DAFTPROMPT_EVAL_PROMPT_VARIANT cannot be combined with scribe-v3".into());
        }
        Some(id) => Some(variant(&id).map_err(|error| error.to_string())?),
    };
    let live = env_flag("DAFTPROMPT_EVAL_LIVE");

    let metadata = RunMetadata {
        provider: Some(provider.clone()),
        model: Some(model.clone()),
        prompt_version: if legacy_v3 {
            "scribe-v3".to_owned()
        } else {
            format!(
                "{} / {}",
                prompt_version(ContentType::Plain, variant, false),
                prompt_version(ContentType::Markdown, variant, false)
            )
        },
        max_attempts,
        timeout,
        fixtures_path: options.fixtures.clone(),
        generated_at: now_timestamp(),
    };
    let mut report = Report::new(metadata, &fixtures);

    if !live {
        report.not_run = Some(
            "DAFTPROMPT_EVAL_LIVE was not set, so no model was called and no model results are recorded."
                .to_owned(),
        );
        return finish(&options.output, &report, ExitCode::SUCCESS);
    }

    if !matches!(
        provider.as_str(),
        PROVIDER_OPENAI | PROVIDER_NEURALWATT | PROVIDER_CEREBRAS | PROVIDER_GROQ
    ) {
        report.not_run = Some(format!(
            "provider {provider:?} is not wired into this evaluation; supported providers are {PROVIDER_OPENAI:?}, {PROVIDER_NEURALWATT:?}, {PROVIDER_CEREBRAS:?}, and {PROVIDER_GROQ:?}."
        ));
        return finish(&options.output, &report, ExitCode::from(2));
    }

    let completion_model = match build_model(&provider, &model) {
        Ok(model) => model,
        Err(error) => {
            report.not_run = Some(format!(
                "the live run could not start because provider credentials were unavailable: {error}"
            ));
            return finish(&options.output, &report, ExitCode::from(2));
        }
    };
    let mut config = ScribeConfig::new()
        .with_provider(provider)
        .with_model(model)
        .with_max_attempts(max_attempts)
        .with_timeout(timeout);
    config.legacy_v3 = legacy_v3;
    config.prompt_variant = variant;
    let scribe: Box<dyn daftprompt_core::Parser> = if legacy_v3 {
        Box::new(Scribe::new(config, BaselineModel::new(completion_model)))
    } else {
        Box::new(Scribe::from_rig_model(config, completion_model))
    };

    println!(
        "running {} fixture(s) with prompt {} and {} total attempt(s)",
        fixtures.len(),
        requested_prompt,
        max_attempts.max(1)
    );

    for fixture in &fixtures {
        let mut request = match &fixture.source {
            Some(source) => ParseRequest::with_source(fixture.text.clone(), source.clone()),
            None => ParseRequest::new(fixture.text.clone()),
        };

        request.content_type = Some(fixture.content_type);
        let started = Instant::now();
        let outcome = scribe.parse(request).await;
        let latency_ms = started.elapsed().as_secs_f64() * 1_000.0;

        match outcome {
            Ok(result) => {
                let attempts = Some(result.run.attempts);
                let prediction = Prediction::from_parse_result(&result);
                let evaluation = evaluate(fixture, &prediction);
                println!(
                    "ok   {:<30} spans {}/{} lenient {}/{} labels {}/{} links {}/{} issues {} attempts {} {:.1} ms",
                    fixture.id,
                    evaluation.span_exact.matched,
                    evaluation.span_exact.expected,
                    evaluation.span_lenient.matched,
                    evaluation.span_lenient.expected,
                    evaluation.label_lenient.matched,
                    evaluation.label_lenient.expected,
                    evaluation.answer_lenient.matched,
                    evaluation.answer_lenient.expected,
                    evaluation.issues.len(),
                    result.run.attempts,
                    latency_ms
                );
                report.push(FixtureRun {
                    fixture_id: fixture.id.clone(),
                    category: fixture.category,
                    attempts,
                    latency_ms,
                    status: FixtureStatus::Parsed(Box::new(evaluation)),
                });
            }
            Err(error) => {
                let attempts = match &error {
                    ParseError::InvalidOutput { attempts, .. } => Some(*attempts),
                    _ => None,
                };
                let kind = error.kind().to_owned();
                println!(
                    "FAIL {:<30} {kind} attempts {} {:.1} ms: {error}",
                    fixture.id,
                    attempts.map_or_else(|| "unknown".to_owned(), |value| value.to_string()),
                    latency_ms
                );
                report.push(FixtureRun {
                    fixture_id: fixture.id.clone(),
                    category: fixture.category,
                    attempts,
                    latency_ms,
                    status: FixtureStatus::Failed {
                        kind,
                        detail: error.to_string(),
                        attempts,
                    },
                });
            }
        }
    }

    let failed = report
        .runs
        .iter()
        .any(|run| matches!(run.status, FixtureStatus::Failed { .. }));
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

/// The Epic 008 comparison: every project-grounded fixture parsed without and
/// with its fixed project context. Same gating, provider settings, and report
/// path as the plain evaluation; `scribe-v4` only (the v3 prompt has no context).
async fn run_grounded(options: &Options) -> Result<ExitCode, String> {
    let set = load_grounded(&options.fixtures)
        .map_err(|error| format!("could not load the project-grounded fixtures: {error}"))?;
    let mut set = set;
    if let Some(limit) = options.limit {
        set.fixtures.truncate(limit);
    }
    let ModelSettings { provider, model } = resolve_model_settings(
        "DAFTPROMPT_EVAL_PROVIDER",
        "DAFTPROMPT_EVAL_MODEL",
        |name| env::var(name).ok(),
    );
    let max_attempts = env_u32("DAFTPROMPT_EVAL_MAX_ATTEMPTS", DEFAULT_MAX_ATTEMPTS)?;
    let timeout = Duration::from_secs(env_u64(
        "DAFTPROMPT_EVAL_TIMEOUT_SECS",
        DEFAULT_TIMEOUT.as_secs(),
    )?);
    if env_string("DAFTPROMPT_EVAL_PROMPT_VERSION").is_some_and(|value| value != PROMPT_VERSION) {
        return Err(format!(
            "--project-grounded supports only DAFTPROMPT_EVAL_PROMPT_VERSION={PROMPT_VERSION}"
        ));
    }
    let metadata = RunMetadata {
        provider: Some(provider.clone()),
        model: Some(model.clone()),
        prompt_version: PROMPT_VERSION.to_owned(),
        max_attempts,
        timeout,
        fixtures_path: options.fixtures.clone(),
        generated_at: now_timestamp(),
    };
    let mut report = GroundedReport::new(metadata, set.clone());

    if !env_flag("DAFTPROMPT_EVAL_LIVE") {
        report.not_run = Some(
            "DAFTPROMPT_EVAL_LIVE was not set, so no model was called and no model results are recorded."
                .to_owned(),
        );
        write_report(&options.output, &report.render())?;
        return Ok(ExitCode::SUCCESS);
    }
    if !matches!(
        provider.as_str(),
        PROVIDER_OPENAI | PROVIDER_NEURALWATT | PROVIDER_CEREBRAS | PROVIDER_GROQ
    ) {
        report.not_run = Some(format!(
            "provider {provider:?} is not wired into this evaluation."
        ));
        write_report(&options.output, &report.render())?;
        return Ok(ExitCode::from(2));
    }
    let completion_model = match build_model(&provider, &model) {
        Ok(model) => model,
        Err(error) => {
            report.not_run = Some(format!(
                "the live run could not start because provider credentials were unavailable: {error}"
            ));
            write_report(&options.output, &report.render())?;
            return Ok(ExitCode::from(2));
        }
    };
    let config = ScribeConfig::new()
        .with_provider(provider)
        .with_model(model)
        .with_max_attempts(max_attempts)
        .with_timeout(timeout);
    let scribe = Scribe::from_rig_model(config, completion_model);
    println!(
        "running {} project-grounded fixture(s), each without and with context",
        set.fixtures.len()
    );
    report.runs = run_comparison(&scribe, &set, |run| {
        let line = |label: &str, run: &FixtureRun| match &run.status {
            FixtureStatus::Parsed(e) => format!(
                "{label} ok labels {}/{} (predicted {}) spans {}/{} issues {} {:.1} ms",
                e.label_lenient.matched,
                e.label_lenient.expected,
                e.label_lenient.predicted,
                e.span_lenient.matched,
                e.span_lenient.expected,
                e.issues.len(),
                run.latency_ms
            ),
            FixtureStatus::Failed { kind, .. } => {
                format!("{label} FAIL {kind} {:.1} ms", run.latency_ms)
            }
        };
        println!(
            "{:<30} | {} | {} | bytes {} -> {}",
            run.fixture_id,
            line("without", &run.without),
            line("with", &run.with),
            run.input_bytes_without,
            run.input_bytes_with
        );
    })
    .await;
    let (without, with) = totals(&report.runs);
    println!(
        "missed labels {} -> {}, false labels {} -> {}, invalid {} -> {}, mean latency {:.1} -> {:.1} ms, bytes {} -> {}",
        without.missed_labels(),
        with.missed_labels(),
        without.false_labels(),
        with.false_labels(),
        without.invalid,
        with.invalid,
        without.mean_latency_ms(),
        with.mean_latency_ms(),
        without.input_bytes,
        with.input_bytes
    );
    write_report(&options.output, &report.render())?;
    Ok(if without.failed + with.failed > 0 {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    })
}

fn write_report(path: &Path, content: &str) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .map_err(|error| format!("could not create {}: {error}", parent.display()))?;
    }
    fs::write(path, content)
        .map_err(|error| format!("could not write {}: {error}", path.display()))?;
    println!("report written to {}", path.display());
    Ok(())
}

/// Load `.env` if present: missing is fine, real environment variables win,
/// and a malformed file is a startup error.
fn load_dotenv() -> Result<(), String> {
    match dotenvy::dotenv() {
        Ok(_) => Ok(()),
        Err(error) if error.not_found() => Ok(()),
        Err(error) => Err(format!("could not load .env: {error}")),
    }
}

/// Build the completion model for `provider`; the same selection as the API.
///
/// Neuralwatt, Cerebras, and Groq serve OpenAI-compatible Chat Completions, so they use the
/// explicit chat wire rather than OpenAI's default Responses route.
fn build_model(provider: &str, model: &str) -> Result<DynModel<Completion>, String> {
    match provider {
        PROVIDER_NEURALWATT | PROVIDER_CEREBRAS | PROVIDER_GROQ => {
            let (key_name, base_name, default_base) = if provider == PROVIDER_GROQ {
                ("GROQ_API_KEY", "GROQ_BASE_URL", DEFAULT_GROQ_BASE_URL)
            } else if provider == PROVIDER_CEREBRAS {
                (
                    "CEREBRAS_API_KEY",
                    "CEREBRAS_BASE_URL",
                    DEFAULT_CEREBRAS_BASE_URL,
                )
            } else {
                (
                    "NEURALWATT_API_KEY",
                    "NEURALWATT_BASE_URL",
                    DEFAULT_NEURALWATT_BASE_URL,
                )
            };
            let api_key = env_string(key_name).ok_or_else(|| format!("set {key_name}"))?;
            let base_url = env_string(base_name).unwrap_or_else(|| default_base.to_owned());
            let client = OpenAIConfig::new(api_key).with_base_url(base_url).client();
            Ok(client.chat(model.to_owned()).into())
        }
        PROVIDER_OPENAI => {
            let client = OpenAI::from_env().map_err(|error| error.to_string())?;
            Ok(client.completion(model.to_owned()).into())
        }
        _ => Err(format!("unsupported provider {provider:?}")),
    }
}

fn finish(path: &Path, report: &Report, code: ExitCode) -> Result<ExitCode, String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .map_err(|error| format!("could not create {}: {error}", parent.display()))?;
    }
    fs::write(path, report.render())
        .map_err(|error| format!("could not write {}: {error}", path.display()))?;
    println!("report written to {}", path.display());
    Ok(code)
}

#[derive(Debug)]
struct Options {
    fixtures: PathBuf,
    output: PathBuf,
    limit: Option<usize>,
    project_grounded: bool,
}

fn parse_args(args: impl Iterator<Item = String>) -> Result<Option<Options>, String> {
    let mut fixtures = default_fixture_dir();
    let mut output = default_output();
    let mut limit = None;
    let mut project_grounded = false;
    let mut fixtures_given = false;
    let mut output_given = false;
    let mut args = args.peekable();

    while let Some(argument) = args.next() {
        match argument.as_str() {
            "--help" | "-h" => return Ok(None),
            "--fixtures" => {
                fixtures = PathBuf::from(next_value(&mut args, "--fixtures")?);
                fixtures_given = true;
            }
            "--output" => {
                output = PathBuf::from(next_value(&mut args, "--output")?);
                output_given = true;
            }
            "--project-grounded" => project_grounded = true,
            "--limit" => {
                let value = next_value(&mut args, "--limit")?;
                let parsed: usize = value
                    .parse()
                    .map_err(|_| format!("--limit expects a positive integer, got {value:?}"))?;
                if parsed == 0 {
                    return Err("--limit must be at least 1".to_owned());
                }
                limit = Some(parsed);
            }
            unknown => return Err(format!("unknown argument {unknown:?}; try --help")),
        }
    }

    if project_grounded {
        if !fixtures_given {
            fixtures = default_grounded_dir();
        }
        if !output_given {
            output = output.with_file_name("project-grounded-baseline.md");
        }
    }
    Ok(Some(Options {
        fixtures,
        output,
        limit,
        project_grounded,
    }))
}

fn next_value(
    args: &mut std::iter::Peekable<impl Iterator<Item = String>>,
    flag: &str,
) -> Result<String, String> {
    args.next().ok_or_else(|| format!("{flag} needs a value"))
}

fn default_output() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .map_or_else(
            || PathBuf::from("docs/evaluations/scribe-baseline.md"),
            |root| root.join("docs/evaluations/scribe-baseline.md"),
        )
}

fn print_usage() {
    println!(
        "Usage: evaluate-scribe [--project-grounded] [--fixtures DIR] [--output FILE] [--limit N]\n\
         \n\
         Runs Scribe over the annotated fixture set. Without DAFTPROMPT_EVAL_LIVE=1\n\
         it writes a baseline report and makes no model calls.\n\
         \n\
         With --project-grounded it instead runs the Epic 008 comparison: each fixture in\n\
         fixtures/project-grounded/cases is parsed without and with the fixed context in\n\
         fixtures/project-grounded/context.json (--fixtures then names that directory).\n\
         \n\
         Options:\n\
           --project-grounded  compare parsing without and with project context\n\
           --fixtures DIR  fixture directory (default: crates/daftprompt-core/fixtures/scribe)\n\
           --output FILE   report path (default: docs/evaluations/scribe-baseline.md)\n\
           --limit N       evaluate only the first N fixtures, in file-name order\n\
           -h, --help      show this help"
    );
}

fn env_string(name: &str) -> Option<String> {
    env::var(name)
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

fn env_flag(name: &str) -> bool {
    env_string(name).is_some_and(|value| matches!(value.as_str(), "1" | "true" | "yes"))
}

fn env_u32(name: &str, default: u32) -> Result<u32, String> {
    match env_string(name) {
        Some(value) => value
            .parse()
            .map_err(|_| format!("{name} expects an integer, got {value:?}")),
        None => Ok(default),
    }
}

fn env_u64(name: &str, default: u64) -> Result<u64, String> {
    match env_string(name) {
        Some(value) => value
            .parse()
            .map_err(|_| format!("{name} expects an integer, got {value:?}")),
        None => Ok(default),
    }
}

// Preserve the original v3 submit schema as well as its prompt and rendering:
// using the extended v4 schema would confound the baseline comparison.
#[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
struct BaselineExtraction {
    #[serde(default)]
    spans: Vec<BaselineSpan>,
    #[serde(default)]
    annotations: Vec<daftprompt_types::ExtractedAnnotation>,
}

#[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
struct BaselineSpan {
    id: String,
    start_segment: u32,
    end_segment: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    quote: Option<String>,
}

struct BaselineModel(rig::extractor::Extractor<BaselineExtraction>);

impl BaselineModel {
    fn new(model: DynModel<Completion>) -> Self {
        Self(
            rig::extractor::ExtractorBuilder::new(model)
                .append_preamble(include_str!("../../prompts/scribe-v3.md"))
                .retries(0)
                .build(),
        )
    }
}

impl daftprompt_core::ExtractionModel for BaselineModel {
    fn extract(
        &self,
        input: daftprompt_core::ModelInput,
    ) -> daftprompt_core::BoxFuture<
        '_,
        Result<daftprompt_types::Extraction, daftprompt_core::ModelError>,
    > {
        Box::pin(async move {
            use daftprompt_core::ModelError;
            use rig::completion::StructuredOutputError;
            let response = self
                .0
                .extract(input.segments)
                .await
                .map_err(|error| match error {
                    StructuredOutputError::Deserialization { error, .. } => {
                        ModelError::Invalid(error.to_string())
                    }
                    StructuredOutputError::EmptyResponse => {
                        ModelError::Invalid("the model did not call submit".into())
                    }
                    StructuredOutputError::Prompt(error) => ModelError::Provider(error.to_string()),
                })?;
            Ok(daftprompt_types::Extraction {
                spans: response
                    .output
                    .spans
                    .into_iter()
                    .map(|span| daftprompt_types::ExtractedSpan::Segments {
                        id: span.id,
                        start_segment: span.start_segment,
                        end_segment: span.end_segment,
                        quote: span.quote,
                    })
                    .collect(),
                annotations: response.output.annotations,
            })
        })
    }
}
