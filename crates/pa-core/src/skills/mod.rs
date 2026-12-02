//! Skill discovery, validation, and prompt formatting.

mod clusters;
pub mod diagnostics;
pub mod discovery;
pub mod frontmatter;
mod index;
pub mod loader;
pub mod prompt_templates;

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::Serialize;

/// Max name length per the Agent Skills spec.
pub const MAX_NAME_LENGTH: usize = 64;
/// Max description length per the Agent Skills spec.
pub const MAX_DESCRIPTION_LENGTH: usize = 1024;

pub use diagnostics::{ResourceCollision, ResourceDiagnostic};
pub use discovery::load_skills_from_dir;
pub(crate) use index::SkillIndex;
pub use loader::{load_skills, LoadSkillsOptions, LoadSkillsResult};
pub use pa_types::slash_commands::parse_slash_command;
pub use prompt_templates::{
    expand_prompt_template, load_prompt_templates, parse_command_args, substitute_args,
    LoadPromptTemplatesOptions, PromptTemplate,
};

/// Source provenance for a resource (the TS source-info shape).
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SourceInfo {
    pub path: String,
    pub source: String,
    pub scope: SourceScope,
    pub origin: SourceOrigin,
    pub base_dir: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum SourceScope {
    User,
    Project,
    Temporary,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum SourceOrigin {
    Package,
    TopLevel,
}

/// Markdown entry test: the file name carries a lowercase `.md` extension
/// (TS `endsWith('.md')` parity: mixed-case suffixes stay undiscovered, and
/// a bare `.md` name has no extension and does not count).
#[must_use]
pub fn skill_markdown_name(name: &str) -> bool {
    std::path::Path::new(name)
        .extension()
        .is_some_and(|ext| ext == "md")
}

pub fn create_synthetic_source_info(
    path: &str,
    source: &str,
    scope: SourceScope,
    base_dir: Option<&str>,
) -> SourceInfo {
    SourceInfo {
        path: path.to_string(),
        source: source.to_string(),
        scope,
        origin: SourceOrigin::TopLevel,
        base_dir: base_dir.map(str::to_string),
    }
}

/// Python runtime metadata for a Python-backed skill.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SkillPythonMetadata {
    pub import_name: String,
    pub package_path: PathBuf,
    pub pyproject_path: PathBuf,
}

/// A discovered skill.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Skill {
    pub name: String,
    pub description: String,
    pub file_path: PathBuf,
    pub base_dir: PathBuf,
    pub source_info: SourceInfo,
    pub disable_model_invocation: bool,
    pub kind: SkillKind,
    pub python: Option<SkillPythonMetadata>,
    /// Optional frontmatter `category:`, the first key the skill clusters by.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    /// Optional frontmatter `tags:`: the first tag is the second clustering key, all of them
    /// feed `rlm.skills.search`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum SkillKind {
    Markdown,
    Python,
}

impl Skill {
    #[must_use]
    pub fn is_python(&self) -> bool {
        self.kind == SkillKind::Python
    }

    /// The kind label the prompt inventory and telemetry share
    /// (`<type>` in `format_skills_for_prompt`, `skill_kind` in events).
    #[must_use]
    pub fn kind_label(&self) -> &'static str {
        if self.is_python() {
            "python"
        } else {
            "markdown"
        }
    }
}

/// Runtime info for kernel-side Python skill preparation.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PythonSkillRuntimeInfo {
    pub name: String,
    pub import_name: String,
    pub package_path: PathBuf,
    pub pyproject_path: PathBuf,
}

/// The runtime info for every Python skill in the list.
///
/// # Panics
///
/// The `expect` cannot fire: a skill is marked `Python` only when its metadata was parsed.
#[must_use]
pub fn get_python_skill_runtime_info(skills: &[Skill]) -> Vec<PythonSkillRuntimeInfo> {
    skills
        .iter()
        .filter(|skill| skill.is_python() && skill.source_info.scope != SourceScope::Project)
        .map(|skill| {
            let python = skill.python.as_ref().expect("python skill has metadata");
            PythonSkillRuntimeInfo {
                name: skill.name.clone(),
                import_name: python.import_name.clone(),
                package_path: python.package_path.clone(),
                pyproject_path: python.pyproject_path.clone(),
            }
        })
        .collect()
}

pub(crate) fn validate_name(name: &str, parent_dir_name: &str) -> Vec<String> {
    let mut errors = Vec::new();
    if name != parent_dir_name {
        errors.push(format!(
            "name \"{name}\" does not match parent directory \"{parent_dir_name}\""
        ));
    }
    if name.len() > MAX_NAME_LENGTH {
        errors.push(format!(
            "name exceeds {MAX_NAME_LENGTH} characters ({})",
            name.len()
        ));
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        || name.is_empty()
    {
        errors.push(
            "name contains invalid characters (must be lowercase a-z, 0-9, hyphens only)"
                .to_string(),
        );
    }
    if name.starts_with('-') || name.ends_with('-') {
        errors.push("name must not start or end with a hyphen".to_string());
    }
    if name.contains("--") {
        errors.push("name must not contain consecutive hyphens".to_string());
    }
    errors
}

pub(crate) fn validate_description(description: &str) -> Vec<String> {
    let mut errors = Vec::new();
    if description.trim().is_empty() {
        errors.push("description is required".to_string());
    } else if description.len() > MAX_DESCRIPTION_LENGTH {
        errors.push(format!(
            "description exceeds {MAX_DESCRIPTION_LENGTH} characters ({})",
            description.len()
        ));
    }
    errors
}

pub(crate) use validate_description as validate_skill_description;
pub(crate) use validate_name as validate_skill_name;

/// Longest one-line summary `rlm.skills` rows carry; `SKILL.md` holds the full text.
/// The XML inventory below keeps the full description; this cap is only for the
/// local `rlm.skills` registry rows (`skills_host`) that share [`prompt_summary`].
const MAX_PROMPT_SKILL_DESCRIPTION_CHARS: usize = 160;

/// Visible-skill count above which the inventory clusters its markdown skills.
const CLUSTERED_INVENTORY_THRESHOLD: usize = 15;

/// One-line, length-capped form of a skill description (`rlm.skills` rows share it).
pub(crate) fn prompt_summary(description: &str) -> String {
    let description = description.split_whitespace().collect::<Vec<_>>().join(" ");
    if description.chars().count() <= MAX_PROMPT_SKILL_DESCRIPTION_CHARS {
        return description;
    }
    let budget = MAX_PROMPT_SKILL_DESCRIPTION_CHARS - 3;
    let cut: String = description.chars().take(budget + 1).collect();
    let head = match cut.rsplit_once(' ') {
        Some((head, _)) if !head.is_empty() => head.to_string(),
        _ => cut.chars().take(budget).collect(),
    };
    format!("{head}...")
}

pub(crate) fn escape_xml(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// One skill as an Agent Skills XML block (the inline form the prompt inventory keeps).
fn skill_inventory_lines(skill: &Skill) -> Vec<String> {
    let mut lines = vec![
        "  <skill>".to_string(),
        format!("    <name>{}</name>", escape_xml(&skill.name)),
        format!("    <type>{}</type>", skill.kind_label()),
    ];
    if let Some(python) = &skill.python {
        lines.push(format!(
            "    <python_import>{}</python_import>",
            escape_xml(&python.import_name)
        ));
    }
    lines.push(format!(
        "    <description>{}</description>",
        escape_xml(&skill.description)
    ));
    lines.push(format!(
        "    <location>{}</location>",
        escape_xml(&skill.file_path.display().to_string())
    ));
    lines.push("  </skill>".to_string());
    lines
}

/// `- <cluster> (<count>): name-1, name-2` lines, clusters alphabetical with `general` last.
fn cluster_index_lines(grouped: &[&Skill]) -> Vec<String> {
    let mut members: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    for (skill, cluster) in grouped.iter().zip(clusters::assign_clusters(grouped)) {
        members.entry(cluster).or_default().push(&skill.name);
    }
    let mut members: Vec<(String, Vec<&str>)> = members.into_iter().collect();
    members.sort_by(|(left, _), (right, _)| {
        clusters::cluster_order_key(left).cmp(&clusters::cluster_order_key(right))
    });
    members
        .into_iter()
        .map(|(cluster, mut names)| {
            names.sort_unstable();
            format!("- {cluster} ({}): {}", names.len(), names.join(", "))
        })
        .collect()
}

/// Format skills for a system prompt (Agent Skills XML standard); skills
/// with `disable-model-invocation` are excluded. Up to
/// [`CLUSTERED_INVENTORY_THRESHOLD`] skills list every visible skill as an XML
/// block. Above it, Python and project-scoped skills keep their XML blocks and
/// the remaining markdown skills collapse into a passive cluster-name index
/// that `rlm.skills` resolves on demand.
#[must_use]
pub fn format_skills_for_prompt(skills: &[Skill]) -> String {
    let visible: Vec<&Skill> = skills
        .iter()
        .filter(|skill| !skill.disable_model_invocation)
        .collect();
    if visible.is_empty() {
        return String::new();
    }
    let (inline, grouped): (Vec<&Skill>, Vec<&Skill>) =
        if visible.len() > CLUSTERED_INVENTORY_THRESHOLD {
            visible
                .into_iter()
                .partition(|skill| clusters::is_inline_skill(skill))
        } else {
            (visible, Vec::new())
        };
    let mut lines = vec![
        "\n\nThe following skills provide specialized instructions for specific tasks.".to_string(),
        "Use python_repl to inspect a skill's file when the task matches its description.".to_string(),
        "Skills with a python_import are prepared in the persistent Python kernel when available and can be called directly by that import name.".to_string(),
        "When a skill file references a relative path, resolve it against the skill directory (parent of SKILL.md / dirname of the path) and use that absolute path in tool commands.".to_string(),
    ];
    if !grouped.is_empty() {
        lines.push("`- <cluster> (<count>): names` lines list the remaining markdown skills by topic. Inside python_repl, resolve them with `await rlm.skills.search(query)`, `await rlm.skills.list(cluster)`, or `await rlm.skills.read(name)`.".to_string());
    }
    lines.push(String::new());
    lines.push("<available_skills>".to_string());
    for skill in inline {
        lines.extend(skill_inventory_lines(skill));
    }
    lines.extend(cluster_index_lines(&grouped));
    lines.push("</available_skills>".to_string());
    lines.join("\n")
}

/// The `<skill ...>` message block for a skill: its file's body,
/// frontmatter stripped. `None` when the file cannot be read.
fn skill_block(skill: &Skill) -> Option<String> {
    let content = std::fs::read_to_string(&skill.file_path).ok()?;
    let body = frontmatter::strip_frontmatter(&content).trim().to_string();
    Some(format!(
        "<skill name=\"{}\" location=\"{}\">\nReferences are relative to {}.\n\n{}\n</skill>",
        skill.name,
        skill.file_path.display(),
        skill.base_dir.display(),
        body
    ))
}

/// Expand the `/skill:<name>` references of a message into `<skill ...>`
/// blocks, each skill once (hidden skills included). A message that starts
/// with a known `/skill:<name>` becomes its block followed by the rest of
/// the message after a blank line; references elsewhere (standalone words
/// outside code, see [`pa_types::skill_blocks::skill_references`]) prepend
/// their blocks and leave the user's text as written. Unknown names, an
/// unreadable skill file, and an already-expanded message pass through.
/// Returns the skills the expansion used.
#[must_use]
pub fn expand_skill_command<'a>(text: &str, skills: &'a [Skill]) -> (String, Vec<&'a Skill>) {
    if pa_types::skill_blocks::parse_skill_block(text).is_some() {
        return (text.to_string(), Vec::new());
    }
    let find = |name: &str| skills.iter().find(|skill| skill.name == name);
    let leading = parse_slash_command(text).and_then(|(name, args)| {
        let skill = find(name.strip_prefix("skill:")?)?;
        Some((skill, args))
    });
    let mut used: Vec<&Skill> = leading.iter().map(|(skill, _)| *skill).collect();
    for name in pa_types::skill_blocks::skill_references(text) {
        if let Some(skill) = find(name) {
            if !used.iter().any(|known| known.name == skill.name) {
                used.push(skill);
            }
        }
    }
    let mut blocks: Vec<String> = Vec::new();
    used.retain(|skill| match skill_block(skill) {
        Some(block) => {
            blocks.push(block);
            true
        }
        None => false,
    });
    let leading_used = leading
        .as_ref()
        .is_some_and(|(leading, _)| used.first().is_some_and(|first| first.name == leading.name));
    let message = match leading {
        Some((_, args)) if leading_used => args,
        _ => text.to_string(),
    };
    if blocks.is_empty() {
        return (text.to_string(), used);
    }
    if !message.is_empty() {
        blocks.push(message);
    }
    (blocks.join("\n\n"), used)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_validation_rules() {
        assert!(validate_name("web-search", "web-search").is_empty());
        assert!(!validate_name("web_search", "web_search").is_empty());
        assert!(!validate_name("-lead", "-lead").is_empty());
        assert!(!validate_name("a--b", "a--b").is_empty());
        assert!(!validate_name("web", "other").is_empty());
    }

    #[test]
    fn description_validation_rules() {
        assert_eq!(validate_description(""), vec!["description is required"]);
        assert!(validate_description("ok").is_empty());
        let long = "x".repeat(MAX_DESCRIPTION_LENGTH + 1);
        assert_eq!(validate_description(&long).len(), 1);
    }

    fn temp_skill(name: &str, dir: &std::path::Path) -> Skill {
        let file_path = dir.join("SKILL.md");
        std::fs::write(
            &file_path,
            format!("---\nname: {name}\ndescription: test skill\n---\nUse {name} well."),
        )
        .expect("write skill file");
        Skill {
            name: name.to_string(),
            description: "test skill".to_string(),
            file_path: file_path.clone(),
            base_dir: dir.to_path_buf(),
            source_info: create_synthetic_source_info(
                &file_path.display().to_string(),
                "user",
                SourceScope::User,
                None,
            ),
            disable_model_invocation: false,
            kind: SkillKind::Markdown,
            python: None,
            category: None,
            tags: Vec::new(),
        }
    }

    #[test]
    fn expands_a_known_skill_command_with_and_without_args() {
        let dir = tempfile::tempdir().expect("tempdir");
        let skill = temp_skill("web-search", dir.path());
        let skills = [skill];
        let (expanded, used) = expand_skill_command("/skill:web-search", &skills);
        assert_eq!(used, vec![&skills[0]]);
        let parsed = pa_types::skill_blocks::parse_skill_block(&expanded).expect("parses");
        assert_eq!(parsed.name, "web-search");
        // TS block shape: the references note rides inside the body,
        // ahead of the frontmatter-stripped skill content.
        assert_eq!(
            parsed.content,
            format!(
                "References are relative to {}.\n\nUse web-search well.",
                dir.path().display()
            )
        );
        assert_eq!(parsed.user_message, None);
        assert!(parsed.location.ends_with("SKILL.md"));

        let (expanded, used) = expand_skill_command("/skill:web-search find rust tuis", &skills);
        assert_eq!(used, vec![&skills[0]]);
        let parsed = pa_types::skill_blocks::parse_skill_block(&expanded).expect("parses");
        assert_eq!(
            parsed.user_message.as_deref(),
            Some("find rust tuis"),
            "args follow the block after a blank line"
        );
    }

    #[test]
    fn an_empty_frontmatter_block_is_a_warned_skip_not_a_panic() {
        // TS no-frontmatter semantics: the whole document is the body, the
        // description is missing, the skill is NOT loaded (warning).
        let dir = tempfile::tempdir().expect("tempdir");
        let skill_dir = dir.path().join("bare");
        std::fs::create_dir_all(&skill_dir).expect("mkdir");
        std::fs::write(skill_dir.join("SKILL.md"), "---\n---\nUse it well.").expect("write");
        let result = crate::skills::load_skills_from_dir(dir.path(), "user");
        assert!(result.skills.is_empty());
        assert!(result.diagnostics.iter().any(
            |d| matches!(d, crate::skills::ResourceDiagnostic::Warning { message, .. }
                if message == "description is required")
        ));
    }

    #[test]
    fn invalid_yaml_frontmatter_reports_the_parse_error() {
        // An unquoted `: ` inside a plain scalar (the shipped factory skill's
        // old description) is invalid YAML: the warning carries the parser's
        // error instead of a misleading missing-description complaint.
        let dir = tempfile::tempdir().expect("tempdir");
        let skill_dir = dir.path().join("colon");
        std::fs::create_dir_all(&skill_dir).expect("mkdir");
        let yaml = "name: colon\ndescription: Run workflows: store and resume them";
        std::fs::write(
            skill_dir.join("SKILL.md"),
            format!("---\n{yaml}\n---\nbody"),
        )
        .expect("write");
        let yaml_error = serde_yaml::from_str::<serde_yaml::Value>(yaml).unwrap_err();
        let result = crate::skills::load_skills_from_dir(dir.path(), "user");
        assert!(result.skills.is_empty());
        assert_eq!(
            result.diagnostics,
            vec![crate::skills::ResourceDiagnostic::Warning {
                message: format!("invalid YAML frontmatter: {yaml_error}"),
                path: Some(skill_dir.join("SKILL.md").display().to_string()),
            }]
        );
    }

    #[test]
    fn an_empty_frontmatter_name_falls_back_to_the_parent_directory() {
        // TS `frontmatter.name || parentDirName`.
        let dir = tempfile::tempdir().expect("tempdir");
        let skill_dir = dir.path().join("named-dir");
        std::fs::create_dir_all(&skill_dir).expect("mkdir");
        std::fs::write(
            skill_dir.join("SKILL.md"),
            "---\nname: \"\"\ndescription: The named dir skill\n---\nbody",
        )
        .expect("write");
        let result = crate::skills::load_skills_from_dir(dir.path(), "user");
        assert_eq!(
            result
                .skills
                .iter()
                .map(|skill| skill.name.as_str())
                .collect::<Vec<_>>(),
            vec!["named-dir"]
        );
    }

    #[test]
    fn non_skill_and_unknown_inputs_pass_through() {
        let dir = tempfile::tempdir().expect("tempdir");
        let skills = [temp_skill("web-search", dir.path())];
        for text in [
            "hello world",
            "/compact",
            "/skill:missing do something",
            "/skill:",
            "see `/skill:web-search` inline",
            "```\n/skill:web-search\n```",
            "read /skill:web-search/SKILL.md",
        ] {
            let (expanded, used) = expand_skill_command(text, &skills);
            assert_eq!(expanded, text, "{text} must pass through");
            assert!(used.is_empty(), "{text} must not report a skill");
        }
    }

    #[test]
    fn hidden_skills_expand_at_the_start_and_anywhere_in_the_message() {
        let hidden_dir = tempfile::tempdir().expect("tempdir");
        let other_dir = tempfile::tempdir().expect("tempdir");
        let mut hidden = temp_skill("hidden-one", hidden_dir.path());
        hidden.disable_model_invocation = true;
        let skills = [hidden, temp_skill("other", other_dir.path())];
        let block = |skill: &Skill| skill_block(skill).expect("readable");

        let (expanded, used) = expand_skill_command("/skill:hidden-one go", &skills);
        assert_eq!(expanded, format!("{}\n\ngo", block(&skills[0])));
        assert_eq!(used, vec![&skills[0]]);

        let text = "use /skill:other, then /skill:hidden-one\nand /skill:other again";
        let (expanded, used) = expand_skill_command(text, &skills);
        assert_eq!(
            expanded,
            format!("{}\n\n{}\n\n{text}", block(&skills[0]), block(&skills[1])),
            "each referenced skill's block once, in first-use order, before the text"
        );
        assert_eq!(used, vec![&skills[0], &skills[1]]);
        assert_eq!(
            expand_skill_command(&expanded, &skills),
            (expanded.clone(), Vec::new()),
            "an expanded message passes through"
        );
    }

    #[test]
    fn an_unreadable_skill_file_passes_through() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut skill = temp_skill("gone", dir.path());
        std::fs::remove_file(&skill.file_path).expect("remove skill file");
        skill.file_path = dir.path().join("missing-SKILL.md");
        let skills = [skill];
        let (expanded, used) = expand_skill_command("/skill:gone", &skills);
        assert_eq!(expanded, "/skill:gone");
        assert!(used.is_empty());
    }

    #[test]
    fn prompt_formatting_excludes_hidden() {
        let skill = |name: &str, disable: bool| Skill {
            name: name.to_string(),
            description: format!("Does {name}"),
            file_path: PathBuf::from("/s/SKILL.md"),
            base_dir: PathBuf::from("/s"),
            source_info: create_synthetic_source_info("/s", "user", SourceScope::User, None),
            disable_model_invocation: disable,
            kind: SkillKind::Markdown,
            python: None,
            category: None,
            tags: Vec::new(),
        };
        let hidden = format_skills_for_prompt(&[skill("hidden", true)]);
        assert_eq!(hidden, "");
        let formatted = format_skills_for_prompt(&[skill("web-search", false)]);
        assert!(formatted.contains("<name>web-search</name>"));
        assert!(formatted.contains("<type>markdown</type>"));
        assert!(formatted.contains("<description>Does web-search</description>"));
    }

    #[test]
    fn prompt_summary_caps_long_descriptions_for_rlm_rows() {
        let long_description = format!("Line one\n  line two {}", "word ".repeat(60));
        let summary = prompt_summary(&long_description);
        let expected = format!("Line one line two {}...", "word ".repeat(28).trim_end());
        assert!(expected.chars().count() <= MAX_PROMPT_SKILL_DESCRIPTION_CHARS);
        assert_eq!(summary, expected);
    }

    fn inventory_skill(name: &str) -> Skill {
        Skill {
            name: name.to_string(),
            description: format!("Does {name}"),
            file_path: PathBuf::from(format!("/skills/{name}/SKILL.md")),
            base_dir: PathBuf::from(format!("/skills/{name}")),
            source_info: create_synthetic_source_info("/s", "user", SourceScope::User, None),
            disable_model_invocation: false,
            kind: SkillKind::Markdown,
            python: None,
            category: None,
            tags: Vec::new(),
        }
    }

    fn inventory_entries(skills: &[Skill]) -> Vec<String> {
        let formatted = format_skills_for_prompt(skills);
        formatted
            .lines()
            .skip_while(|line| *line != "<available_skills>")
            .skip(1)
            .take_while(|line| *line != "</available_skills>")
            .map(str::to_string)
            .collect()
    }

    #[test]
    fn the_inventory_stays_flat_up_to_the_threshold() {
        let skills: Vec<Skill> = (0..CLUSTERED_INVENTORY_THRESHOLD)
            .map(|index| inventory_skill(&format!("scientific-skill-{index:02}")))
            .collect();
        let formatted = format_skills_for_prompt(&skills);
        let entries = inventory_entries(&skills);
        // Flat XML: six lines per markdown skill, no cluster index, no registry hint.
        assert_eq!(entries.len(), CLUSTERED_INVENTORY_THRESHOLD * 6);
        assert!(formatted.contains("<name>scientific-skill-00</name>"));
        assert!(formatted.contains("<type>markdown</type>"));
        assert!(!formatted.contains("- oleafly ("));
        assert!(!formatted.contains("rlm.skills"));
    }

    #[test]
    fn above_the_threshold_markdown_skills_collapse_into_a_cluster_name_index() {
        let mut project = inventory_skill("repo-conventions");
        project.source_info.scope = SourceScope::Project;
        let mut python = inventory_skill("world-model");
        python.kind = SkillKind::Python;
        python.python = Some(SkillPythonMetadata {
            import_name: "world_model".to_string(),
            package_path: PathBuf::from("/skills/world-model"),
            pyproject_path: PathBuf::from("/skills/world-model/pyproject.toml"),
        });
        let mut declared = inventory_skill("handoff");
        declared.category = Some("Workflow".to_string());
        let mut skills = vec![project, python, declared, inventory_skill("grilling")];
        skills.extend(
            (0..CLUSTERED_INVENTORY_THRESHOLD - 3)
                .map(|index| inventory_skill(&format!("oleafly-{index:02}"))),
        );
        skills.push(inventory_skill("statistical-power"));
        skills.push(inventory_skill("statistical-analysis"));
        assert!(skills.len() > CLUSTERED_INVENTORY_THRESHOLD);

        let formatted = format_skills_for_prompt(&skills);
        let entries = inventory_entries(&skills);
        let oleafly_names = (0..CLUSTERED_INVENTORY_THRESHOLD - 3)
            .map(|index| format!("oleafly-{index:02}"))
            .collect::<Vec<_>>()
            .join(", ");
        // Inline skills keep their XML blocks; the rest collapse into cluster lines.
        assert!(formatted.contains("<name>repo-conventions</name>"));
        assert!(formatted.contains("<name>world-model</name>"));
        assert!(formatted.contains("<python_import>world_model</python_import>"));
        assert!(entries.iter().any(|line| line
            == &format!(
                "- oleafly ({}): {oleafly_names}",
                CLUSTERED_INVENTORY_THRESHOLD - 3
            )));
        assert!(entries
            .contains(&"- statistical (2): statistical-analysis, statistical-power".to_string()));
        assert!(entries.contains(&"- workflow (1): handoff".to_string()));
        assert!(entries.contains(&"- general (1): grilling".to_string()));
        assert!(formatted.contains("`await rlm.skills.search(query)`"));
        assert!(formatted.contains("`await rlm.skills.read(name)`"));
    }

    #[test]
    fn the_cluster_index_does_not_depend_on_discovery_order() {
        let skills: Vec<Skill> = [
            "oleafly-a",
            "scientific-a",
            "handoff",
            "oleafly-b",
            "scientific-b",
            "grilling",
            "oleafly-c",
            "scientific-c",
            "retro",
            "oleafly-d",
            "scientific-d",
            "teach",
            "oleafly-e",
            "scientific-e",
            "wizard",
            "oleafly-f",
        ]
        .iter()
        .map(|name| inventory_skill(name))
        .collect();
        let mut reversed = skills.clone();
        reversed.reverse();
        let forward = inventory_entries(&skills);
        assert_eq!(forward, inventory_entries(&reversed));
        assert_eq!(
            forward,
            [
                "- oleafly (6): oleafly-a, oleafly-b, oleafly-c, oleafly-d, oleafly-e, oleafly-f",
                "- scientific (5): scientific-a, scientific-b, scientific-c, scientific-d, scientific-e",
                "- general (5): grilling, handoff, retro, teach, wizard",
            ]
        );
    }

    #[test]
    fn frontmatter_category_and_tags_are_read_from_a_yaml_list_or_a_comma_string() {
        let dir = tempfile::tempdir().expect("tempdir");
        for (name, extra) in [
            (
                "listed",
                "category: Writing\ntags: [drafting, ' latex ', '']\n",
            ),
            ("csv", "tags: alpha, beta\n"),
            ("bare", ""),
        ] {
            let skill_dir = dir.path().join(name);
            std::fs::create_dir_all(&skill_dir).expect("mkdir");
            std::fs::write(
                skill_dir.join("SKILL.md"),
                format!("---\nname: {name}\ndescription: d\n{extra}---\nbody"),
            )
            .expect("write");
        }
        let mut skills = crate::skills::load_skills_from_dir(dir.path(), "user").skills;
        skills.sort_by(|left, right| left.name.cmp(&right.name));
        let facets: Vec<(&str, Option<&str>, Vec<&str>)> = skills
            .iter()
            .map(|skill| {
                (
                    skill.name.as_str(),
                    skill.category.as_deref(),
                    skill.tags.iter().map(String::as_str).collect(),
                )
            })
            .collect();
        assert_eq!(
            facets,
            [
                ("bare", None, vec![]),
                ("csv", None, vec!["alpha", "beta"]),
                ("listed", Some("Writing"), vec!["drafting", "latex"]),
            ]
        );
    }
}
