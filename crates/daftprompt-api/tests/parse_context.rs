//! Project context on `POST /parse` (Epic 008): stored Chronicler and
//! Surveyor briefings reach Scribe as reference material. Stub models only.

use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode};
use daftprompt_api::{ApiConfig, AppState, router};
use daftprompt_core::store::{NewResponse, StoredAgent, StoredAgentResponseV1};
use daftprompt_core::{
    BoxFuture, ExtractionModel, ModelError, ModelInput, Scribe, ScribeConfig, Store,
};
use daftprompt_types::{AgentTask, BriefingResult, Extraction, Payload, Project, Run, RunStatus};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tower::ServiceExt;

const TEXT: &str = "change Scribe to take a project id";

struct Recording(Arc<Mutex<Vec<ModelInput>>>);

impl ExtractionModel for Recording {
    fn extract(&self, input: ModelInput) -> BoxFuture<'_, Result<Extraction, ModelError>> {
        self.0.lock().unwrap().push(input);
        Box::pin(async { Ok(Extraction::default()) })
    }
}

fn briefing(summary: &str, node: &str) -> BriefingResult {
    BriefingResult {
        project_id: "p".to_owned(),
        task: AgentTask::Default,
        prompt_payload: None,
        summary_payload: Payload {
            hash: format!("{:x}", Sha256::digest(summary.as_bytes())),
            content: summary.to_owned(),
            created_at: "2026-11-30T00:00:00Z".to_owned(),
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
            started_at: "2026-11-30T00:00:00Z".to_owned(),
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

fn seed(store: &Store, project: &Project, agent: StoredAgent, summary: &str, node: &str) {
    let result = briefing(summary, node);
    let dto = match agent {
        StoredAgent::Chronicler => StoredAgentResponseV1::chronicler(&result),
        _ => StoredAgentResponseV1::surveyor(&result),
    };
    store
        .insert_agent_response(NewResponse {
            project_id: &project.id,
            project_path_id: &project.default_path_id,
            request_key: "r",
            config_key: "c",
            commit_hash: None,
            repository_subpath: None,
            reusable: false,
            response: &dto,
        })
        .unwrap();
}

struct Fixture {
    app: Router,
    project: Project,
    inputs: Arc<Mutex<Vec<ModelInput>>>,
    db: std::path::PathBuf,
    _dir: tempfile::TempDir,
    _folder: tempfile::TempDir,
}

fn fixture(seed_briefings: bool) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("daftprompt.db");
    let store = Store::open(&db).unwrap();
    let folder = tempfile::tempdir().unwrap();
    let (project, _) = store.add_project(folder.path(), Some("daft")).unwrap();
    if seed_briefings {
        seed(
            &store,
            &project,
            StoredAgent::Chronicler,
            "Scribe is the parsing agent.",
            "node-chron",
        );
        seed(
            &store,
            &project,
            StoredAgent::Surveyor,
            "The API exposes POST /parse.",
            "node-survey",
        );
    }
    let inputs = Arc::new(Mutex::new(Vec::new()));
    let scribe = Scribe::new(ScribeConfig::new(), Recording(inputs.clone()));
    let state = AppState::new(Arc::new(scribe), ApiConfig::default()).with_store(Arc::new(store));
    Fixture {
        app: router(state),
        project,
        inputs,
        db,
        _dir: dir,
        _folder: folder,
    }
}

async fn parse(app: &Router, project_id: Option<&str>) -> (StatusCode, Value) {
    let mut body = json!({ "text": TEXT });
    if let Some(id) = project_id {
        body["project_id"] = json!(id);
    }
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/parse")
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[tokio::test]
async fn stored_briefings_are_sent_to_scribe_and_listed_as_sources() {
    let fx = fixture(true);
    let (status, json) = parse(&fx.app, Some(&fx.project.id)).await;
    assert_eq!(status, StatusCode::OK, "{json}");

    let inputs = fx.inputs.lock().unwrap();
    let context = &inputs[0].context;
    assert_eq!(context.entries.len(), 2);
    assert_eq!(context.entries[0].summary, "Scribe is the parsing agent.");

    let sources = json["context_sources"].as_array().unwrap();
    assert_eq!(sources.len(), 2);
    assert_eq!(sources[0]["agent"], "chronicler");
    assert_eq!(sources[0]["summary_node_id"], "node-chron");
    assert_eq!(sources[1]["agent"], "surveyor");
    assert_eq!(sources[1]["truncated"], false);
    assert!(sources[0]["captured_at"].is_string());
    assert!(sources[0].get("summary").is_none());
    let run_inputs: Vec<&str> = json["run_inputs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|input| input["node_id"].as_str().unwrap())
        .collect();
    assert_eq!(run_inputs[1..], ["node-chron", "node-survey"]);
    assert!(
        json["run"]["prompt_version"]
            .as_str()
            .unwrap()
            .ends_with("+context-v1")
    );
}

#[tokio::test]
async fn a_project_without_briefings_parses_exactly_like_no_project() {
    let fx = fixture(false);
    let (status, with_project) = parse(&fx.app, Some(&fx.project.id)).await;
    assert_eq!(status, StatusCode::OK);
    let (_, without) = parse(&fx.app, None).await;

    let inputs = fx.inputs.lock().unwrap();
    assert!(inputs[0].context.is_empty());
    assert_eq!(inputs[0], inputs[1]);
    for json in [&with_project, &without] {
        assert!(json.get("context_sources").is_none());
        assert_eq!(json["run_inputs"].as_array().unwrap().len(), 1);
        assert_eq!(json["run"]["prompt_version"], "scribe-v4+plain-v1");
    }
}

#[tokio::test]
async fn no_project_means_no_context_even_when_briefings_exist() {
    let fx = fixture(true);
    let (status, json) = parse(&fx.app, None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(fx.inputs.lock().unwrap()[0].context.is_empty());
    assert!(json.get("context_sources").is_none());
}

#[tokio::test]
async fn a_context_store_error_parses_without_context() {
    let fx = fixture(true);
    // Break the table the loader reads, behind the service's back.
    rusqlite::Connection::open(&fx.db)
        .unwrap()
        .execute_batch("DROP TABLE project_agent_response")
        .unwrap();
    let (status, json) = parse(&fx.app, Some(&fx.project.id)).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert!(fx.inputs.lock().unwrap()[0].context.is_empty());
    assert!(json.get("context_sources").is_none());
    assert_eq!(json["run"]["project_id"], fx.project.id);
}

#[tokio::test]
async fn configured_prompt_variant_is_recorded_on_parse() {
    let inputs = Arc::new(Mutex::new(Vec::new()));
    let config = ScribeConfig::new()
        .with_prompt_variant("chat-v1")
        .expect("known variant");
    let scribe = Scribe::new(config, Recording(inputs.clone()));
    let app = router(AppState::new(Arc::new(scribe), ApiConfig::default()));
    let response = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/parse")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({ "text": "User: how?\nClaude: Try a cache." }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let json: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(json["run"]["prompt_version"], "scribe-v4+chat-v1+plain-v1");
    assert_eq!(
        inputs.lock().unwrap()[0].prompt_variant.map(|v| v.id),
        Some("chat-v1")
    );
}
