//! Construction of the in-memory graph fragment from a validated extraction.
//!
//! Text is stored once in the payload. Span nodes carry no text; their
//! contexts point at ranges of that payload. The model never supplies graph
//! ids, statuses, timestamps, or author fields.

use daftprompt_types::{
    ContextTarget, Label, LabelKind, LabelStatus, Node, NodeContext, ParseRequest, ParseResult,
    Payload, Run, RunInput, RunStatus, SpanInfo, ToolCall,
};

use super::config::ScribeConfig;
use super::prompt;
use super::support::{content_hash, new_id, now};
use super::validate::ValidatedExtraction;

/// Build the complete parse result for an accepted extraction.
#[allow(clippy::too_many_arguments)]
pub(crate) fn build(
    request: &ParseRequest,
    extraction: &daftprompt_types::Extraction,
    validated: &ValidatedExtraction,
    config: &ScribeConfig,
    run_id: String,
    started_at: String,
    attempts: u32,
    consistency: super::ConsistencyOutcome,
    project_id: Option<String>,
    context: &daftprompt_types::ProjectContext,
) -> Result<ParseResult, daftprompt_types::ParseError> {
    let (content_type, content_type_source) = crate::text::structure::resolve_content_type(request);
    let created_at = now();
    let payload_hash = content_hash(&request.text);
    let payload = Payload {
        hash: payload_hash.clone(),
        content: request.text.clone(),
        created_at: created_at.clone(),
    };

    let root_node_id = new_id("node");
    let root = Node {
        id: root_node_id.clone(),
        parent_id: None,
        author: request.root_author().to_owned(),
        run_id: None,
        created_at: created_at.clone(),
    };
    let root_context = NodeContext {
        id: new_id("ctx"),
        node_id: root_node_id.clone(),
        seq: 0,
        target: ContextTarget::Payload {
            payload_hash: payload_hash.clone(),
        },
        range: None,
    };

    // Assign ids in validated order so labels can refer to them, then emit
    // nodes in source order for a stable, readable result.
    let span_node_ids: Vec<String> = validated.spans.iter().map(|_| new_id("node")).collect();

    let mut nodes = Vec::with_capacity(validated.spans.len() + 1);
    let mut node_contexts = Vec::with_capacity(validated.spans.len() + 1);
    let mut spans = Vec::with_capacity(validated.spans.len());
    nodes.push(root);
    node_contexts.push(root_context);

    let mut source_order: Vec<usize> = (0..validated.spans.len()).collect();
    source_order.sort_by_key(|index| {
        (
            validated.spans[*index].start_byte,
            validated.spans[*index].end_byte,
        )
    });

    for (number, index) in source_order.into_iter().enumerate() {
        let span = &validated.spans[index];
        let node_id = span_node_ids[index].clone();
        nodes.push(Node {
            id: node_id.clone(),
            parent_id: Some(root_node_id.clone()),
            author: "agent".to_owned(),
            run_id: Some(run_id.clone()),
            created_at: created_at.clone(),
        });
        node_contexts.push(NodeContext {
            id: new_id("ctx"),
            node_id: node_id.clone(),
            seq: 0,
            target: ContextTarget::Payload {
                payload_hash: payload_hash.clone(),
            },
            range: Some(span.range),
        });
        spans.push(SpanInfo {
            display_id: u32::try_from(number + 1).map_err(|_| {
                daftprompt_types::ParseError::Internal {
                    detail: "too many spans for display IDs".to_owned(),
                }
            })?,
            node_id,
            start_byte: span.start_byte,
            end_byte: span.end_byte,
        });
    }

    let mut labels = Vec::with_capacity(validated.questions.len() + validated.answers.len());

    for question in &validated.questions {
        labels.push(Label {
            id: new_id("label"),
            kind: LabelKind::Question,
            src_node_id: span_node_ids[question.span].clone(),
            dst_node_id: None,
            status: Some(if question.resolved {
                LabelStatus::Resolved
            } else {
                LabelStatus::Open
            }),
            assignee: question.assignee.clone(),
            note_node_id: None,
            created_by: "agent".to_owned(),
            run_id: Some(run_id.clone()),
            created_at: created_at.clone(),
        });
    }

    for answer in &validated.answers {
        labels.push(Label {
            id: new_id("label"),
            kind: LabelKind::Answer,
            src_node_id: span_node_ids[answer.source].clone(),
            dst_node_id: Some(span_node_ids[answer.target].clone()),
            status: None,
            assignee: None,
            note_node_id: None,
            created_by: "agent".to_owned(),
            run_id: Some(run_id.clone()),
            created_at: created_at.clone(),
        });
    }

    for label in &validated.extra_labels {
        labels.push(Label {
            id: new_id("label"),
            kind: label.kind,
            src_node_id: span_node_ids[label.source].clone(),
            dst_node_id: label.target.map(|target| span_node_ids[target].clone()),
            status: (label.kind == LabelKind::Task).then_some(LabelStatus::Open),
            assignee: label.assignee.clone(),
            note_node_id: None,
            created_by: "agent".to_owned(),
            run_id: Some(run_id.clone()),
            created_at: created_at.clone(),
        });
    }

    let submit_input = serde_json::to_string(extraction).map_err(|error| {
        daftprompt_types::ParseError::Internal {
            detail: format!("could not record the accepted submit arguments: {error}"),
        }
    })?;

    let run = Run {
        id: run_id.clone(),
        agent: "scribe".to_owned(),
        provider: config.provider.clone(),
        model: config.model.clone(),
        prompt_version: Some(
            if config.legacy_v3 {
                "scribe-v3"
            } else {
                prompt::prompt_version(content_type, !context.is_empty())
            }
            .to_owned(),
        ),
        started_at,
        ended_at: Some(now()),
        status: RunStatus::Done,
        attempts,
        consistency_followup: consistency.ran,
        consistency_used: consistency.used,
        project_id,
    };

    // The briefing summary node ids are recorded unverified: no graph table
    // exists yet to check them against.
    let mut run_inputs = vec![RunInput {
        run_id: run_id.clone(),
        node_id: root_node_id,
    }];
    run_inputs.extend(context.entries.iter().map(|entry| RunInput {
        run_id: run_id.clone(),
        node_id: entry.summary_node_id.clone(),
    }));
    let tool_calls = vec![ToolCall {
        id: new_id("tool"),
        run_id,
        seq: 0,
        tool: "submit".to_owned(),
        input: submit_input,
        output_hash: None,
        created_at,
    }];

    Ok(ParseResult {
        content_type,
        content_type_source,
        payload,
        source: request.source.clone(),
        nodes,
        node_contexts,
        labels,
        spans,
        run,
        run_inputs,
        tool_calls,
        context_sources: context.entries.iter().map(Into::into).collect(),
    })
}
