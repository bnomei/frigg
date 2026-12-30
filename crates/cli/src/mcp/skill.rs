//! Serves the bundled `frigg-first-code-search` skill through `skills/list` and `resources/read`.

use std::sync::LazyLock;

use rmcp::model::{
    ReadResourceResult, ResourceContents, SKILL_MD, Skill, SkillFrontmatter, SkillResource,
    SkillResources,
};

const ROOT_URI: &str = "skill://frigg-first-code-search/";

macro_rules! skill_files {
    ($($path:literal),* $(,)?) => {
        &[$(($path, include_str!(concat!("../../assets/skill/", $path)))),*]
    };
}

/// Skill paths and text copied into `assets/skill` for crate packaging. Host configuration,
/// plugins, and hooks are installed separately by `frigg adopt`.
pub const FILES: &[(&str, &str)] = skill_files![
    "SKILL.md",
    "references/discovery-and-evidence.md",
    "references/extended-tools.md",
    "references/navigation-and-structure.md",
    "references/workflows.md",
    "references/workspace-and-runtime.md",
];

static SKILL: LazyLock<Skill> = LazyLock::new(|| {
    let resources = FILES
        .iter()
        .map(|(path, text)| {
            let digest = ring::digest::digest(&ring::digest::SHA256, text.as_bytes());
            let digest = digest.as_ref().iter().map(|byte| format!("{byte:02x}"));
            SkillResource::new(
                format!("{ROOT_URI}{path}"),
                format!("sha256:{}", digest.collect::<String>()),
                text.len() as u64,
            )
        })
        .collect();
    Skill::new(
        format!("{ROOT_URI}{SKILL_MD}"),
        frontmatter(FILES[0].1),
        SkillResources::Files(resources),
    )
});

/// Expects `name` then `description`, with one JSON-quoted string per line for YAML compatibility.
fn frontmatter(skill_md: &str) -> SkillFrontmatter {
    let mut fields = skill_md
        .lines()
        .skip(1)
        .take_while(|line| *line != "---")
        .map(|line| {
            let (key, value) = line.split_once(": ").expect("a key and a value");
            let value = serde_json::from_str::<String>(value).expect("a quoted value");
            (key, value)
        });
    let (_, name) = fields.next().expect("the name comes first");
    let (_, description) = fields.next().expect("the description comes second");
    fields.fold(
        SkillFrontmatter::new(name, description),
        |frontmatter, (key, value)| frontmatter.with_field(key, value),
    )
}

pub(crate) fn skill() -> &'static Skill {
    &SKILL
}

/// Resolves only exact resource URIs from the embedded file list.
pub(crate) fn read_skill_file(uri: &str) -> Option<ReadResourceResult> {
    let path = uri.strip_prefix(ROOT_URI)?;
    let (_, text) = FILES.iter().find(|(file, _)| *file == path)?;
    let contents = ResourceContents::text(*text, uri).with_mime_type("text/markdown");
    Some(ReadResourceResult::new(vec![contents]))
}
