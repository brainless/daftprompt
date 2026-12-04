//! Scribe's versioned prompt and the segment rendering handed to the model.

use crate::text::segments;

/// Identifier of the prompt revision recorded on every run.
pub const PROMPT_VERSION: &str = "scribe-v4";

/// The complete system instructions for Scribe.
///
/// The file is versioned in the repository and included at compile time, so a
/// build cannot accidentally run with a stale prompt from disk.
pub const SYSTEM_PROMPT: &str = include_str!("../../prompts/scribe-v4.md");

/// Combined prompt version recorded on a run. The `+context-v1` part is added
/// only when project context was sent to the model.
pub fn prompt_version(
    content_type: daftprompt_types::ContentType,
    with_context: bool,
) -> &'static str {
    match (content_type, with_context) {
        (daftprompt_types::ContentType::Plain, false) => "scribe-v4+plain-v1",
        (daftprompt_types::ContentType::Markdown, false) => "scribe-v4+markdown-v1",
        (daftprompt_types::ContentType::Plain, true) => "scribe-v4+plain-v1+context-v1",
        (daftprompt_types::ContentType::Markdown, true) => "scribe-v4+markdown-v1+context-v1",
    }
}

/// Instructions that open the per-call project reference section.
const CONTEXT_INSTRUCTIONS: &str = include_str!("../../prompts/scribe-context-v1.md");

/// Marker line that separates the reference section from the submitted text.
pub const SUBMITTED_TEXT_MARKER: &str = "=== Submitted text ===";

/// The per-call user message: the structured text, preceded by the project
/// reference section when `context` has entries. Without entries the message
/// is exactly `segments`.
pub fn user_message(segments: &str, context: &daftprompt_types::ProjectContext) -> String {
    if context.is_empty() {
        return segments.to_owned();
    }
    format!(
        "{}\n{}\n{SUBMITTED_TEXT_MARKER}\n{segments}",
        CONTEXT_INSTRUCTIONS.trim_end(),
        render_context(context)
    )
}

/// Render the entries. Summary lines are indented so that nothing in them can
/// look like a segment line, block marker, or section marker.
pub fn render_context(context: &daftprompt_types::ProjectContext) -> String {
    let mut out = String::from("\n=== Project reference (not part of the submitted text) ===\n");
    for entry in &context.entries {
        let agent = match entry.agent {
            daftprompt_types::ContextAgent::Chronicler => "Chronicler",
            daftprompt_types::ContextAgent::Surveyor => "Surveyor",
        };
        out.push_str(&format!(
            "\n--- {agent} briefing, captured {}",
            entry.captured_at
        ));
        if let Some(commit) = &entry.commit_hash {
            out.push_str(&format!(", commit {commit}"));
        }
        out.push_str(" ---\n");
        for line in entry.summary.lines() {
            out.push_str("    ");
            out.push_str(line);
            out.push('\n');
        }
        if entry.truncated {
            out.push_str("    [This briefing was truncated here; the rest is not shown.]\n");
        }
    }
    out.push_str("\n=== End of project reference ===\n");
    out
}

/// Assemble the shared semantic rules and exactly one format section.
pub fn system_prompt(content_type: daftprompt_types::ContentType) -> String {
    let format = match content_type {
        daftprompt_types::ContentType::Plain => {
            include_str!("../../prompts/scribe-format-plain-v1.md")
        }
        daftprompt_types::ContentType::Markdown => {
            include_str!("../../prompts/scribe-format-markdown-v1.md")
        }
    };
    // Keep the shared final semantic checks last so format/granularity examples
    // cannot overshadow the unchanged label rules.
    let (core, checks) = SYSTEM_PROMPT
        .split_once("## Final checks")
        .expect("the compile-time Scribe core has final checks");
    format!("{core}\n{format}\n## Final checks{checks}")
}

/// Interleave unnumbered block markers immediately before their first segment.
pub fn render_structure(source: &str, tree: &crate::text::structure::Structure) -> String {
    let mut output = Vec::new();
    for segment in segments(source) {
        for block in tree
            .blocks
            .iter()
            .filter(|block| block.segments.start == segment.number)
        {
            output.push(format!(
                "{}{{{} {} {}-{}}}",
                "  ".repeat(block.depth),
                block.id,
                block.kind.as_str(),
                block.segments.start,
                block.segments.end
            ));
        }
        output.push(format!("[{}] {}", segment.number, segment.text(source)));
    }
    output.join("\n")
}

/// Render the text as the numbered `[n] text` segments the model refers to.
///
/// Empty segments render as `[n] ` so their numbering stays visible. CRLF
/// terminators are not part of segment text, matching how segmentation works.
pub fn render_segments(source: &str) -> String {
    segments(source)
        .into_iter()
        .map(|segment| format!("[{}] {}", segment.number, segment.text(source)))
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_numbered_segments() {
        assert_eq!(
            render_segments("first\n\nthird"),
            "[1] first\n[2] \n[3] third"
        );
    }

    #[test]
    fn crlf_is_not_part_of_the_rendered_segment() {
        assert_eq!(render_segments("a\r\nb\r\n"), "[1] a\n[2] b\n[3] ");
    }

    #[test]
    fn empty_context_leaves_the_message_unchanged() {
        let empty = daftprompt_types::ProjectContext::default();
        assert_eq!(user_message("[1] a", &empty), "[1] a");
    }

    #[test]
    fn prompt_version_gains_context_only_with_context() {
        use daftprompt_types::ContentType::*;
        assert_eq!(prompt_version(Plain, false), "scribe-v4+plain-v1");
        assert_eq!(
            prompt_version(Markdown, true),
            "scribe-v4+markdown-v1+context-v1"
        );
    }

    #[test]
    fn prompt_version_matches_the_file_name() {
        assert_eq!(PROMPT_VERSION, "scribe-v4");
        assert!(SYSTEM_PROMPT.contains("Scribe v4"));
    }
}
