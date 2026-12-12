//! Scribe's versioned prompt and the segment rendering handed to the model.

use crate::text::segments;

/// Identifier of the prompt revision recorded on every run.
pub const PROMPT_VERSION: &str = "scribe-v4";

/// The complete system instructions for Scribe.
///
/// The file is versioned in the repository and included at compile time, so a
/// build cannot accidentally run with a stale prompt from disk.
pub const SYSTEM_PROMPT: &str = include_str!("../../prompts/scribe-v4.md");

/// A named, optional section added to Scribe's system prompt.
///
/// Variants let several prompt experiments be compared on the same text. The
/// original prompt is "no variant" and is never changed by a variant. To add
/// one: put its text in `prompts/`, and add one entry to [`VARIANTS`].
#[derive(Debug, PartialEq, Eq)]
pub struct PromptVariant {
    /// Stable identifier used in configuration and in the recorded version
    /// (`scribe-v4+<id>+<format>`), for example `chat-v1`.
    pub id: &'static str,
    /// One line describing what the variant changes.
    pub description: &'static str,
    /// Section text, placed before the format section.
    pub section: &'static str,
}

/// Every registered prompt variant.
pub static VARIANTS: &[PromptVariant] = &[PromptVariant {
    id: "chat-v1",
    description: "Text is one user/agent chat exchange; label the agent's reply.",
    section: include_str!("../../prompts/scribe-framing-chat-v1.md"),
}];

/// The registered variants, for listings and switchers.
pub fn variants() -> &'static [PromptVariant] {
    VARIANTS
}

/// An id that names no registered variant.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("unknown Scribe prompt variant {id:?}; valid variants: {valid}")]
pub struct UnknownVariant {
    /// The rejected id.
    pub id: String,
    /// Comma-separated valid ids.
    pub valid: String,
}

/// Look a variant up by id.
pub fn variant(id: &str) -> Result<&'static PromptVariant, UnknownVariant> {
    VARIANTS
        .iter()
        .find(|variant| variant.id == id)
        .ok_or_else(|| UnknownVariant {
            id: id.to_owned(),
            valid: VARIANTS
                .iter()
                .map(|variant| variant.id)
                .collect::<Vec<_>>()
                .join(", "),
        })
}

/// Environment variable naming the process-wide prompt variant.
pub const PROMPT_VARIANT_ENV: &str = "DAFTPROMPT_SCRIBE_PROMPT_VARIANT";

/// Read the variant from [`PROMPT_VARIANT_ENV`]. Unset or empty is `None`
/// (the original prompt); an unknown id is an error.
pub fn variant_from_env() -> Result<Option<&'static PromptVariant>, UnknownVariant> {
    crate::llm::env_string(PROMPT_VARIANT_ENV)
        .map(|id| variant(&id))
        .transpose()
}

/// Combined prompt version recorded on a run:
/// `scribe-v4[+<variant>]+<format>-v1[+context-v1]`. The context part is added
/// only when project context was sent to the model.
pub fn prompt_version(
    content_type: daftprompt_types::ContentType,
    variant: Option<&PromptVariant>,
    with_context: bool,
) -> String {
    let format = match content_type {
        daftprompt_types::ContentType::Plain => "plain-v1",
        daftprompt_types::ContentType::Markdown => "markdown-v1",
    };
    let variant = variant.map_or(String::new(), |variant| format!("+{}", variant.id));
    let context = if with_context { "+context-v1" } else { "" };
    format!("{PROMPT_VERSION}{variant}+{format}{context}")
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

/// Assemble the shared semantic rules and exactly one format section, with no
/// variant: the original prompt.
pub fn system_prompt(content_type: daftprompt_types::ContentType) -> String {
    system_prompt_with(content_type, None)
}

/// Assemble the shared semantic rules, the variant section (if any), and
/// exactly one format section. `## Final checks` stays last.
pub fn system_prompt_with(
    content_type: daftprompt_types::ContentType,
    variant: Option<&PromptVariant>,
) -> String {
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
    match variant {
        None => format!(
            "{core}
{format}
## Final checks{checks}"
        ),
        Some(variant) => format!(
            "{core}
{}
{format}
## Final checks{checks}",
            variant.section
        ),
    }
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
        assert_eq!(prompt_version(Plain, None, false), "scribe-v4+plain-v1");
        assert_eq!(
            prompt_version(Markdown, None, true),
            "scribe-v4+markdown-v1+context-v1"
        );
    }

    #[test]
    fn prompt_version_matches_the_file_name() {
        assert_eq!(PROMPT_VERSION, "scribe-v4");
        assert!(SYSTEM_PROMPT.contains("Scribe v4"));
    }

    const PLAIN: &str = include_str!("../../prompts/scribe-format-plain-v1.md");
    const MARKDOWN: &str = include_str!("../../prompts/scribe-format-markdown-v1.md");

    #[test]
    fn original_prompt_is_unchanged_without_a_variant() {
        use daftprompt_types::ContentType::*;
        for (ct, format) in [(Plain, PLAIN), (Markdown, MARKDOWN)] {
            let (core, checks) = SYSTEM_PROMPT.split_once("## Final checks").unwrap();
            let expected = format!("{core}\n{format}\n## Final checks{checks}");
            assert_eq!(system_prompt(ct), expected);
            assert_eq!(system_prompt_with(ct, None), expected);
        }
    }

    #[test]
    fn registry_ids_are_unique_and_sections_non_empty() {
        let mut ids: Vec<_> = variants().iter().map(|v| v.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), variants().len());
        for v in variants() {
            assert!(!v.section.trim().is_empty() && !v.description.is_empty());
            assert!(!v.id.contains('+') && !v.id.is_empty());
            assert_eq!(variant(v.id).unwrap(), v);
        }
    }

    #[test]
    fn unknown_variant_is_rejected_and_lists_valid_ids() {
        let error = variant("nope").unwrap_err();
        assert_eq!(error.id, "nope");
        assert!(error.to_string().contains("chat-v1"));
    }

    #[test]
    fn variant_section_precedes_format_and_final_checks_stay_last() {
        use daftprompt_types::ContentType::*;
        let chat = variant("chat-v1").unwrap();
        for (ct, format) in [(Plain, PLAIN), (Markdown, MARKDOWN)] {
            let prompt = system_prompt_with(ct, Some(chat));
            assert_eq!(prompt.matches("## Chat framing v1").count(), 1);
            let section = prompt.find("## Chat framing v1").unwrap();
            let format_at = prompt.find(format.lines().next().unwrap()).unwrap();
            let checks = prompt.rfind("## Final checks").unwrap();
            assert!(section < format_at && format_at < checks);
            assert_eq!(prompt.matches("## Final checks").count(), 1);
            assert!(!prompt[checks..].contains("## Chat framing"));
        }
    }

    #[test]
    fn variant_prompt_versions() {
        use daftprompt_types::ContentType::*;
        let chat = variant("chat-v1").ok();
        assert_eq!(
            prompt_version(Plain, chat, false),
            "scribe-v4+chat-v1+plain-v1"
        );
        assert_eq!(
            prompt_version(Markdown, chat, false),
            "scribe-v4+chat-v1+markdown-v1"
        );
        assert_eq!(
            prompt_version(Plain, chat, true),
            "scribe-v4+chat-v1+plain-v1+context-v1"
        );
    }
}
