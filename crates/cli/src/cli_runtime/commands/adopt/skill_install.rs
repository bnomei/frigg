//! Install or remove the bundled `frigg-first-code-search` skill in a host's skills directory.
//! The parent skills directory must exist unless the installer can add `skills/` to `~/.claude`.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use frigg::mcp::SKILL_FILES;

use crate::cli_args::SkillProvider;

pub(crate) const SKILL_DIR_NAME: &str = "frigg-first-code-search";

/// Relative installation path and embedded contents.
type SkillFile = (&'static str, &'static str);

macro_rules! host_file {
    ($path:literal) => {
        (
            $path,
            include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/skill/", $path)),
        )
    };
}

/// Host-specific additions to [`SKILL_FILES`]. Amp reads a flat `mcp.json` with `includeTools`.
/// Claude loads `.mcp.json` and PreToolUse hooks through the plugin manifest. Exclude the OpenAI
/// prompt from Claude because the plugin loader interprets `agents/` as agent definitions.
const HOST_FILES: &[(SkillFile, &[SkillProvider])] = &[
    (host_file!("mcp.json"), &[SkillProvider::Amp]),
    (
        host_file!(".claude-plugin/plugin.json"),
        &[SkillProvider::Claude],
    ),
    (host_file!(".mcp.json"), &[SkillProvider::Claude]),
    (host_file!("hooks/hooks.json"), &[SkillProvider::Claude]),
    (
        host_file!("agents/openai.yaml"),
        &[
            SkillProvider::Amp,
            SkillProvider::Codex,
            SkillProvider::Cursor,
            SkillProvider::Copilot,
        ],
    ),
];

/// Planned skill install outcome for one provider under one workspace root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SkillInstallPlan {
    pub(crate) provider: SkillProvider,
    pub(crate) skills_parent: Option<PathBuf>,
    pub(crate) dest: Option<PathBuf>,
    /// Authorize one exact parent path, independent of environment changes before apply.
    pub(crate) parent_to_create: Option<PathBuf>,
    pub(crate) action: SkillInstallAction,
    pub(crate) reason: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SkillInstallAction {
    Create,
    Update,
    Unchanged,
    Remove,
    Skipped,
    Error,
}

impl SkillInstallAction {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Create => "create",
            Self::Update => "update",
            Self::Unchanged => "unchanged",
            Self::Remove => "remove",
            Self::Skipped => "skipped",
            Self::Error => "error",
        }
    }

    pub(crate) fn is_pending_change(self) -> bool {
        matches!(
            self,
            Self::Create | Self::Update | Self::Remove | Self::Error
        )
    }
}

impl SkillProvider {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Amp => "amp",
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Cursor => "cursor",
            Self::Copilot => "copilot",
        }
    }
}

/// Candidate skills directories in host-specific preference order.
pub(crate) fn skill_parent_candidates(
    provider: SkillProvider,
    workspace_root: &Path,
    home: Option<&Path>,
) -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    match provider {
        SkillProvider::Amp => {
            if let Some(home) = home {
                candidates.push(home.join(".config/agents/skills"));
                candidates.push(home.join(".config/amp/skills"));
            }
            candidates.push(workspace_root.join(".agents/skills"));
        }
        SkillProvider::Claude => {
            if let Some(home) = home {
                candidates.push(home.join(".claude/skills"));
            }
            candidates.push(workspace_root.join(".claude/skills"));
        }
        SkillProvider::Codex => {
            if let Some(home) = home {
                candidates.push(home.join(".codex/skills"));
            }
        }
        SkillProvider::Cursor => {
            candidates.push(workspace_root.join(".cursor/skills"));
            if let Some(home) = home {
                candidates.push(home.join(".cursor/skills"));
            }
        }
        SkillProvider::Copilot => {
            candidates.push(workspace_root.join(".github/skills"));
            if let Some(home) = home {
                candidates.push(home.join(".copilot/skills"));
            }
        }
    }
    candidates
}

/// An existing project directory outranks a personal directory that would need creation.
pub(crate) fn resolve_existing_skills_parent(
    provider: SkillProvider,
    workspace_root: &Path,
    home: Option<&Path>,
) -> Option<PathBuf> {
    skill_parent_candidates(provider, workspace_root, home)
        .into_iter()
        .find(|path| path.is_dir())
}

/// Require Claude's own configuration directory as evidence that the host is installed.
pub(crate) fn creatable_skills_parent(
    provider: SkillProvider,
    home: Option<&Path>,
) -> Option<PathBuf> {
    if provider != SkillProvider::Claude {
        return None;
    }
    let home = home?;
    let claude_home = home.join(".claude");
    claude_home
        .is_dir()
        .then(|| claude_home.join("skills"))
        .filter(|skills| !skills.exists())
}

/// Plan skill install/uninstall for one provider without writing.
pub(crate) fn plan_skill_install(
    provider: SkillProvider,
    workspace_root: &Path,
    home: Option<&Path>,
    uninstall: bool,
) -> SkillInstallPlan {
    let existing_parent = resolve_existing_skills_parent(provider, workspace_root, home);
    // Uninstall must not create a missing parent.
    let creatable_parent = if uninstall {
        None
    } else {
        creatable_skills_parent(provider, home)
    };

    let parent_to_create = existing_parent
        .is_none()
        .then(|| creatable_parent.clone())
        .flatten();
    let Some(skills_parent) = existing_parent.or(creatable_parent) else {
        let tried = skill_parent_candidates(provider, workspace_root, home)
            .into_iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join(", ");
        return SkillInstallPlan {
            provider,
            skills_parent: None,
            dest: None,
            parent_to_create: None,
            action: SkillInstallAction::Skipped,
            reason: format!(
                "skills-parent-missing: never create parent skills dir (tried: {tried})"
            ),
        };
    };

    let dest = skills_parent.join(SKILL_DIR_NAME);

    if uninstall {
        if dest.is_dir() {
            return SkillInstallPlan {
                provider,
                skills_parent: Some(skills_parent),
                dest: Some(dest),
                parent_to_create: None,
                action: SkillInstallAction::Remove,
                reason: "skill-tree-present".to_owned(),
            };
        }
        return SkillInstallPlan {
            provider,
            skills_parent: Some(skills_parent),
            dest: Some(dest),
            parent_to_create: None,
            action: SkillInstallAction::Unchanged,
            reason: "skill-tree-absent".to_owned(),
        };
    }

    if dest.exists() && !dest.is_dir() {
        return SkillInstallPlan {
            provider,
            skills_parent: Some(skills_parent),
            dest: Some(dest),
            parent_to_create: None,
            action: SkillInstallAction::Error,
            reason: "dest-not-directory".to_owned(),
        };
    }

    if is_current(&dest, provider) {
        return SkillInstallPlan {
            provider,
            skills_parent: Some(skills_parent),
            dest: Some(dest),
            parent_to_create: None,
            action: SkillInstallAction::Unchanged,
            reason: "skill-tree-current".to_owned(),
        };
    }

    let (action, reason) = if dest.is_dir() {
        (SkillInstallAction::Update, "skill-tree-outdated")
    } else {
        (SkillInstallAction::Create, "skill-tree-absent")
    };

    SkillInstallPlan {
        provider,
        skills_parent: Some(skills_parent),
        dest: Some(dest),
        action,
        reason: match &parent_to_create {
            // Dry runs must disclose creation of the skills parent as well as the skill itself.
            Some(path) => format!("{reason} creating-skills-parent:{}", path.display()),
            None => reason.to_owned(),
        },
        parent_to_create,
    }
}

/// Apply the planned tree replacement or removal without resolving the destination again.
pub(crate) fn apply_skill_install(plan: &SkillInstallPlan) -> io::Result<()> {
    match plan.action {
        SkillInstallAction::Skipped | SkillInstallAction::Unchanged => Ok(()),
        SkillInstallAction::Error => Err(io::Error::other(plan.reason.clone())),
        SkillInstallAction::Remove => {
            let dest = plan
                .dest
                .as_ref()
                .ok_or_else(|| io::Error::other("skill remove missing dest"))?;
            if dest.is_dir() {
                fs::remove_dir_all(dest)?;
            } else if dest.exists() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("skill remove dest is not a directory: {}", dest.display()),
                ));
            }
            Ok(())
        }
        SkillInstallAction::Create | SkillInstallAction::Update => {
            let dest = plan
                .dest
                .as_ref()
                .ok_or_else(|| io::Error::other("skill install missing dest"))?;
            let parent = plan
                .skills_parent
                .as_ref()
                .ok_or_else(|| io::Error::other("skill install missing skills parent"))?;
            if !parent.is_dir() {
                // Nonrecursive creation fails if the host's configuration directory disappeared.
                if plan.parent_to_create.as_deref() == Some(parent.as_path()) {
                    fs::create_dir(parent).map_err(|err| {
                        // A dangling symlink looks absent to `exists()` but collides at mkdir.
                        let detail = if fs::symlink_metadata(parent).is_ok() {
                            "path already exists as a symlink or non-directory; remove or repoint it"
                        } else {
                            "could not create the directory"
                        };
                        io::Error::new(
                            err.kind(),
                            format!(
                                "failed to create skills parent {}: {detail} ({err})",
                                parent.display()
                            ),
                        )
                    })?;
                } else {
                    return Err(io::Error::new(
                        io::ErrorKind::NotFound,
                        format!(
                            "refusing to create missing skills parent {}",
                            parent.display()
                        ),
                    ));
                }
            }
            if dest.exists() && !dest.is_dir() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!(
                        "skill dest exists and is not a directory: {}",
                        dest.display()
                    ),
                ));
            }
            write_skill_tree_atomic(dest, parent, plan.provider)
        }
    }
}

fn provider_files(provider: SkillProvider) -> impl Iterator<Item = SkillFile> {
    let host_files = HOST_FILES
        .iter()
        .filter(move |(_, providers)| providers.contains(&provider))
        .map(|(file, _)| *file);
    SKILL_FILES.iter().copied().chain(host_files)
}

/// Compare regular file paths and contents with the provider's bundle, ignoring symlinks.
fn is_current(dest: &Path, provider: SkillProvider) -> bool {
    let Ok(installed) = collect_relative_files(dest) else {
        return false;
    };
    installed.len() == provider_files(provider).count()
        && provider_files(provider).all(|(path, text)| {
            installed.contains(&PathBuf::from(path))
                && fs::read(dest.join(path)).is_ok_and(|bytes| bytes == text.as_bytes())
        })
}

fn collect_relative_files(root: &Path) -> io::Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    collect_relative_files_rec(root, root, &mut files)?;
    files.sort();
    Ok(files)
}

fn collect_relative_files_rec(
    root: &Path,
    current: &Path,
    files: &mut Vec<PathBuf>,
) -> io::Result<()> {
    for entry in fs::read_dir(current)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        let path = entry.path();
        if file_type.is_dir() {
            collect_relative_files_rec(root, &path, files)?;
        } else if file_type.is_file() {
            let rel = path
                .strip_prefix(root)
                .map_err(|err| io::Error::other(format!("strip prefix: {err}")))?
                .to_path_buf();
            files.push(rel);
        }
    }
    Ok(())
}

/// Stage before renaming so staging failures leave the installed tree intact.
/// Replacing the entire directory removes assets outside the provider's file set.
fn write_skill_tree_atomic(
    dest: &Path,
    skills_parent: &Path,
    provider: SkillProvider,
) -> io::Result<()> {
    let staging_name = format!(".{SKILL_DIR_NAME}.staging-{}", std::process::id());
    let staging = skills_parent.join(&staging_name);
    if staging.exists() {
        if staging.is_dir() {
            fs::remove_dir_all(&staging)?;
        } else {
            fs::remove_file(&staging)?;
        }
    }

    fs::create_dir(&staging).map_err(|err| {
        io::Error::new(
            err.kind(),
            format!(
                "failed to create skill staging dir under existing skills parent {}: {err}",
                skills_parent.display()
            ),
        )
    })?;

    if let Err(err) = write_provider_files(&staging, provider) {
        let _ = fs::remove_dir_all(&staging);
        return Err(err);
    }

    let backup_name = format!(".{SKILL_DIR_NAME}.backup-{}", std::process::id());
    let backup = skills_parent.join(&backup_name);
    if dest.exists() {
        if backup.exists() {
            if backup.is_dir() {
                fs::remove_dir_all(&backup)?;
            } else {
                fs::remove_file(&backup)?;
            }
        }
        fs::rename(dest, &backup).map_err(|err| {
            let _ = fs::remove_dir_all(&staging);
            io::Error::new(
                err.kind(),
                format!("failed to move existing skill tree aside: {err}"),
            )
        })?;
    }

    if let Err(err) = fs::rename(&staging, dest) {
        if backup.exists() {
            let _ = fs::rename(&backup, dest);
        }
        let _ = fs::remove_dir_all(&staging);
        return Err(io::Error::new(
            err.kind(),
            format!("failed to promote staged skill tree: {err}"),
        ));
    }

    if backup.exists() {
        let _ = fs::remove_dir_all(&backup);
    }
    Ok(())
}

fn write_provider_files(dest: &Path, provider: SkillProvider) -> io::Result<()> {
    for (path, text) in provider_files(provider) {
        let to = dest.join(path);
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(to, text)?;
    }
    Ok(())
}

pub(crate) fn resolve_home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn install_drops_asset_left_by_a_previous_unfiltered_install() {
        let root = temp_dir("skill-stale-root");
        let home = temp_dir("skill-stale-home");
        fs::create_dir_all(&root).expect("root");
        fs::create_dir_all(home.join(".claude/skills")).expect("skills parent");

        // Simulate a tree containing assets for multiple providers.
        let dest = home.join(".claude/skills").join(SKILL_DIR_NAME);
        fs::create_dir_all(&dest).expect("dest");
        fs::write(dest.join("SKILL.md"), "version=test-skill\n").expect("stale skill md");
        fs::write(dest.join("mcp.json"), "{\"frigg\":{}}\n").expect("stale mcp");

        let plan = plan_skill_install(SkillProvider::Claude, &root, Some(&home), false);
        assert_eq!(
            plan.action,
            SkillInstallAction::Update,
            "a stale unowned asset is pending work"
        );
        apply_skill_install(&plan).expect("apply");

        assert!(
            !dest.join("mcp.json").exists(),
            "the unowned asset must be gone, not merged forward"
        );
        assert!(dest.join("SKILL.md").is_file());

        let plan2 = plan_skill_install(SkillProvider::Claude, &root, Some(&home), false);
        assert_eq!(plan2.action, SkillInstallAction::Unchanged);

        fs::remove_dir_all(root).ok();
        fs::remove_dir_all(home).ok();
    }

    // Older Claude Code versions need an explicit skills path for a root-level SKILL.md.
    #[test]
    fn bundled_claude_plugin_manifest_is_well_formed() {
        let (_, manifest) = provider_files(SkillProvider::Claude)
            .find(|(path, _)| *path == ".claude-plugin/plugin.json")
            .expect("Claude gets a plugin manifest");
        let value: serde_json::Value =
            serde_json::from_str(manifest).expect("plugin.json must be JSON");

        assert_eq!(
            value["name"], SKILL_DIR_NAME,
            "plugin name must match the installed directory name"
        );
        assert_eq!(
            value["version"],
            env!("CARGO_PKG_VERSION"),
            "plugin version must track the crate version; a stale pin suppresses plugin updates"
        );
        assert!(
            value["agents"].is_null(),
            "no agents key should be needed: agents/openai.yaml is withheld from Claude, so there \
             is no default agents/ folder for a manifest key to override"
        );
        assert_eq!(
            value["skills"].as_array().map(Vec::len),
            Some(1),
            "an explicit skills path keeps the root SKILL.md loading on Claude Code < 2.1.142, \
             where the single-skill-plugin layout is not auto-detected"
        );
        assert!(
            provider_files(SkillProvider::Claude).all(|(path, _)| !path.starts_with("skills/")),
            "single-skill-plugin layout: SKILL.md at root and no skills/ subdirectory"
        );
    }

    #[test]
    fn creates_the_claude_skills_leaf_when_claude_home_exists() {
        let root = temp_dir("skill-create-root");
        let home = temp_dir("skill-create-home");
        fs::create_dir_all(&root).expect("root");
        fs::create_dir_all(home.join(".claude")).expect("claude home");

        let plan = plan_skill_install(SkillProvider::Claude, &root, Some(&home), false);
        assert_eq!(plan.action, SkillInstallAction::Create, "{}", plan.reason);
        assert_eq!(
            plan.parent_to_create.as_deref(),
            Some(home.join(".claude/skills").as_path()),
            "plan should name the exact leaf it authorizes creating"
        );
        assert!(
            plan.reason.contains("creating-skills-parent"),
            "the mkdir must be visible in the plan reason: {}",
            plan.reason
        );

        apply_skill_install(&plan).expect("apply");
        assert!(
            home.join(".claude/skills")
                .join(SKILL_DIR_NAME)
                .join("SKILL.md")
                .is_file()
        );

        let plan2 = plan_skill_install(SkillProvider::Claude, &root, Some(&home), false);
        assert_eq!(plan2.action, SkillInstallAction::Unchanged);
        assert!(
            plan2.parent_to_create.is_none(),
            "the leaf now exists, so nothing left to create"
        );

        fs::remove_dir_all(root).ok();
        fs::remove_dir_all(home).ok();
    }

    #[test]
    fn does_not_create_claude_home_itself() {
        let root = temp_dir("skill-nohome-root");
        let home = temp_dir("skill-nohome-home");
        fs::create_dir_all(&root).expect("root");
        fs::create_dir_all(&home).expect("home");

        let plan = plan_skill_install(SkillProvider::Claude, &root, Some(&home), false);
        assert_eq!(plan.action, SkillInstallAction::Skipped);
        assert!(!home.join(".claude").exists(), "must not create ~/.claude");

        fs::remove_dir_all(root).ok();
        fs::remove_dir_all(home).ok();
    }

    #[test]
    fn other_providers_still_never_create_their_skills_parent() {
        let home = temp_dir("skill-other-home");
        fs::create_dir_all(home.join(".codex")).expect("codex home");
        fs::create_dir_all(home.join(".cursor")).expect("cursor home");
        fs::create_dir_all(home.join(".config/amp")).expect("amp home");

        for provider in [
            SkillProvider::Codex,
            SkillProvider::Cursor,
            SkillProvider::Amp,
            SkillProvider::Copilot,
        ] {
            assert!(
                creatable_skills_parent(provider, Some(&home)).is_none(),
                "{} must not create its skills parent",
                provider.as_str()
            );
        }

        fs::remove_dir_all(home).ok();
    }

    #[test]
    fn uninstall_does_not_create_the_claude_skills_leaf() {
        let root = temp_dir("skill-uninst-root");
        let home = temp_dir("skill-uninst-home");
        fs::create_dir_all(&root).expect("root");
        fs::create_dir_all(home.join(".claude")).expect("claude home");

        let plan = plan_skill_install(SkillProvider::Claude, &root, Some(&home), true);

        assert_eq!(plan.action, SkillInstallAction::Skipped, "{}", plan.reason);
        assert!(plan.parent_to_create.is_none());
        apply_skill_install(&plan).expect("apply");
        assert!(
            !home.join(".claude/skills").exists(),
            "uninstall must not create the leaf it is about to find empty"
        );

        fs::remove_dir_all(root).ok();
        fs::remove_dir_all(home).ok();
    }

    #[test]
    fn refuses_to_replace_a_file_at_the_claude_skills_path() {
        let root = temp_dir("skill-filepath-root");
        let home = temp_dir("skill-filepath-home");
        fs::create_dir_all(&root).expect("root");
        fs::create_dir_all(home.join(".claude")).expect("claude home");
        fs::write(home.join(".claude/skills"), "user data").expect("file at skills path");

        let plan = plan_skill_install(SkillProvider::Claude, &root, Some(&home), false);
        assert_eq!(plan.action, SkillInstallAction::Skipped, "{}", plan.reason);
        assert!(plan.parent_to_create.is_none());
        apply_skill_install(&plan).expect("apply must be a no-op");
        assert_eq!(
            fs::read_to_string(home.join(".claude/skills")).expect("file survives"),
            "user data",
            "the user's file must be untouched"
        );

        fs::remove_dir_all(root).ok();
        fs::remove_dir_all(home).ok();
    }

    #[test]
    fn reports_a_dangling_symlink_at_the_claude_skills_path() {
        let root = temp_dir("skill-symlink-root");
        let home = temp_dir("skill-symlink-home");
        fs::create_dir_all(&root).expect("root");
        fs::create_dir_all(home.join(".claude")).expect("claude home");
        std::os::unix::fs::symlink(home.join("nowhere"), home.join(".claude/skills"))
            .expect("dangling symlink");

        let plan = plan_skill_install(SkillProvider::Claude, &root, Some(&home), false);
        let err = apply_skill_install(&plan).expect_err("dangling symlink must fail");
        let message = err.to_string();
        assert!(
            message.contains("symlink"),
            "error should name the symlink so the user can fix it: {message}"
        );

        fs::remove_dir_all(root).ok();
        fs::remove_dir_all(home).ok();
    }

    #[test]
    fn tolerates_the_skills_parent_appearing_after_planning() {
        let root = temp_dir("skill-race-root");
        let home = temp_dir("skill-race-home");
        fs::create_dir_all(&root).expect("root");
        fs::create_dir_all(home.join(".claude")).expect("claude home");

        let plan = plan_skill_install(SkillProvider::Claude, &root, Some(&home), false);
        assert!(plan.parent_to_create.is_some());
        fs::create_dir(home.join(".claude/skills")).expect("someone else creates it first");

        apply_skill_install(&plan).expect("apply should tolerate the parent already existing");
        assert!(
            home.join(".claude/skills")
                .join(SKILL_DIR_NAME)
                .join("SKILL.md")
                .is_file()
        );

        fs::remove_dir_all(root).ok();
        fs::remove_dir_all(home).ok();
    }

    #[test]
    fn skips_when_skills_parent_missing() {
        let root = temp_dir("skill-skip-parent");
        fs::create_dir_all(&root).expect("root");
        let home = temp_dir("skill-skip-home");
        fs::create_dir_all(&home).expect("home");

        let plan = plan_skill_install(SkillProvider::Claude, &root, Some(&home), false);
        assert_eq!(plan.action, SkillInstallAction::Skipped);
        assert!(plan.reason.contains("skills-parent-missing"));
        assert!(!home.join(".claude/skills").exists());

        fs::remove_dir_all(root).ok();
        fs::remove_dir_all(home).ok();
    }

    #[test]
    fn installs_into_existing_claude_skills_parent() {
        let root = temp_dir("skill-install-root");
        let home = temp_dir("skill-install-home");
        fs::create_dir_all(&root).expect("root");
        fs::create_dir_all(home.join(".claude/skills")).expect("skills parent");

        let plan = plan_skill_install(SkillProvider::Claude, &root, Some(&home), false);
        assert_eq!(plan.action, SkillInstallAction::Create);
        apply_skill_install(&plan).expect("apply");

        let dest = home.join(".claude/skills").join(SKILL_DIR_NAME);
        assert!(dest.join("SKILL.md").is_file());
        assert!(
            !dest.join("mcp.json").exists(),
            "mcp.json is Amp's config shape and filename; Claude never reads it"
        );
        assert!(dest.join("references/workflows.md").is_file());

        let plan2 = plan_skill_install(SkillProvider::Claude, &root, Some(&home), false);
        assert_eq!(plan2.action, SkillInstallAction::Unchanged);

        let reference = dest.join("references/workflows.md");
        let current = fs::read_to_string(&reference).expect("read reference");
        fs::write(&reference, "of an older Frigg\n").expect("change reference");
        let plan3 = plan_skill_install(SkillProvider::Claude, &root, Some(&home), false);
        assert_eq!(plan3.action, SkillInstallAction::Update);
        apply_skill_install(&plan3).expect("apply update");
        assert_eq!(
            fs::read_to_string(&reference).expect("read reference again"),
            current
        );

        fs::remove_dir_all(root).ok();
        fs::remove_dir_all(home).ok();
    }

    #[test]
    fn copilot_prefers_project_github_skills_for_ci() {
        let root = temp_dir("skill-copilot-root");
        let home = temp_dir("skill-copilot-home");
        fs::create_dir_all(root.join(".github/skills")).expect("project skills");
        fs::create_dir_all(home.join(".copilot/skills")).expect("personal skills");

        let parent = resolve_existing_skills_parent(SkillProvider::Copilot, &root, Some(&home));
        assert_eq!(parent, Some(root.join(".github/skills")));

        fs::remove_dir_all(root).ok();
        fs::remove_dir_all(home).ok();
    }

    #[test]
    fn amp_prefers_standard_global_then_legacy_then_project_skills() {
        let root = temp_dir("skill-amp-root");
        let home = temp_dir("skill-amp-home");
        fs::create_dir_all(root.join(".agents/skills")).expect("project skills");
        fs::create_dir_all(home.join(".config/amp/skills")).expect("legacy skills");
        fs::create_dir_all(home.join(".config/agents/skills")).expect("standard skills");

        let parent = resolve_existing_skills_parent(SkillProvider::Amp, &root, Some(&home));
        assert_eq!(parent, Some(home.join(".config/agents/skills")));

        fs::remove_dir_all(home.join(".config/agents/skills")).expect("remove standard skills");
        let parent = resolve_existing_skills_parent(SkillProvider::Amp, &root, Some(&home));
        assert_eq!(parent, Some(home.join(".config/amp/skills")));

        fs::remove_dir_all(home.join(".config/amp/skills")).expect("remove legacy skills");
        let parent = resolve_existing_skills_parent(SkillProvider::Amp, &root, Some(&home));
        assert_eq!(parent, Some(root.join(".agents/skills")));

        fs::remove_dir_all(root).ok();
        fs::remove_dir_all(home).ok();
    }

    #[test]
    fn never_creates_skills_parent_on_apply_error_path() {
        let root = temp_dir("skill-no-mkdir-root");
        fs::create_dir_all(&root).expect("root");
        let home = temp_dir("skill-no-mkdir-home");
        fs::create_dir_all(&home).expect("home");
        let plan = plan_skill_install(SkillProvider::Claude, &root, Some(&home), false);
        assert_eq!(plan.action, SkillInstallAction::Skipped);
        apply_skill_install(&plan).expect("skip is ok");
        assert!(!home.join(".claude").exists());

        fs::remove_dir_all(root).ok();
        fs::remove_dir_all(home).ok();
    }

    // Parallel tests can read the same timestamp, so include the PID and a per-process counter.
    fn temp_dir(stem: &str) -> PathBuf {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("time")
            .as_nanos();
        let sequence = COUNTER.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "frigg-{stem}-{}-{unique}-{sequence}",
            std::process::id()
        ))
    }
}
