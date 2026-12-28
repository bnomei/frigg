//! Workspace ignore matching shared by manifest walks and runtime path filtering.
//!
//! Evaluates workspace `.gitignore` and `.ignore` files at every directory level so runtime
//! candidates and filesystem watching honor the same nested project rules as manifest walks.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::SystemTime;

use ignore::Match;
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use tracing::warn;

/// A workspace-scoped matcher for nested project ignore rules.
#[derive(Debug, Clone)]
pub(crate) struct WorkspaceIgnoreMatcher {
    root: PathBuf,
    compiled: Arc<Mutex<HashMap<PathBuf, CompiledIgnoreFile>>>,
}

/// Rules of one ignore file, valid while the file keeps its modification time and size.
#[derive(Debug, Clone)]
struct CompiledIgnoreFile {
    modified: Option<SystemTime>,
    size_bytes: u64,
    /// Absent when the rules cannot be compiled.
    rules: Option<Arc<Gitignore>>,
}

/// Build a workspace ignore matcher. Ignore files are looked up when a path is checked, so edits to
/// nested ones take effect immediately. Only a file that changed is compiled again.
pub(crate) fn build_root_ignore_matcher(root: &Path) -> WorkspaceIgnoreMatcher {
    WorkspaceIgnoreMatcher {
        root: root.to_path_buf(),
        compiled: Arc::default(),
    }
}

impl WorkspaceIgnoreMatcher {
    /// Returns whether the path is excluded by the workspace ignore hierarchy.
    ///
    /// Paths are matched even after deletion so ignored generated files do not spuriously dirty a
    /// watched repository.
    fn is_ignored(&self, path: &Path) -> bool {
        let path = if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.root.join(path)
        };
        let Ok(relative) = path.strip_prefix(&self.root) else {
            return false;
        };
        let Some(parent) = relative.parent() else {
            return false;
        };

        let is_dir = path.is_dir();
        let mut decision = None;
        let mut directory = self.root.clone();
        for component in parent.components() {
            directory.push(component.as_os_str());
            decision = self.match_rules(&directory, &path, is_dir).or(decision);
        }
        decision.or(self.match_rules(&self.root, &path, is_dir)) == Some(true)
    }

    /// Returns the last rule result from one directory, where `.ignore` takes precedence over the
    /// sibling `.gitignore` as it does in the `ignore` crate's standard walkers.
    fn match_rules(&self, directory: &Path, path: &Path, is_dir: bool) -> Option<bool> {
        let mut decision = None;
        for filename in [".gitignore", ".ignore"] {
            let Some(rules) = self.rules_of(directory, filename) else {
                continue;
            };
            decision = match rules.matched_path_or_any_parents(path, is_dir) {
                Match::Ignore(_) => Some(true),
                Match::Whitelist(_) => Some(false),
                Match::None => decision,
            };
        }
        decision
    }

    fn rules_of(&self, directory: &Path, filename: &str) -> Option<Arc<Gitignore>> {
        let ignore_path = directory.join(filename);
        let file = fs::metadata(&ignore_path)
            .ok()
            .filter(fs::Metadata::is_file)?;
        let (modified, size_bytes) = (file.modified().ok(), file.len());
        let mut compiled = self.compiled.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(known) = compiled.get(&ignore_path)
            && (known.modified, known.size_bytes) == (modified, size_bytes)
        {
            return known.rules.clone();
        }
        let rules = compile_ignore_file(directory, &ignore_path).map(Arc::new);
        compiled.insert(
            ignore_path,
            CompiledIgnoreFile {
                modified,
                size_bytes,
                rules: rules.clone(),
            },
        );
        rules
    }
}

fn compile_ignore_file(directory: &Path, ignore_path: &Path) -> Option<Gitignore> {
    let mut builder = GitignoreBuilder::new(directory);
    if let Some(error) = builder.add(ignore_path) {
        warn!(path = %ignore_path.display(), error = %error, "could not load workspace ignore rules");
    }
    let rules = builder.build().ok();
    if rules.is_none() {
        warn!(path = %ignore_path.display(), "could not compile workspace ignore rules");
    }
    rules
}

/// True for paths under hard-excluded roots (`.frigg`, `.git`, `target`) regardless of gitignore.
pub(crate) fn hard_excluded_runtime_path(root: &Path, path: &Path) -> bool {
    let Some(relative) = repository_relative_runtime_path(root, path) else {
        return true;
    };
    let Some(component) = relative.components().next() else {
        return false;
    };
    matches!(
        component.as_os_str().to_string_lossy().as_ref(),
        ".frigg" | ".git" | "target"
    )
}

/// True when path is hard-excluded or matched by the workspace ignore hierarchy.
pub(crate) fn should_ignore_runtime_path(
    root: &Path,
    path: &Path,
    root_ignore_matcher: Option<&WorkspaceIgnoreMatcher>,
) -> bool {
    if hard_excluded_runtime_path(root, path) {
        return true;
    }
    let Some(root_ignore_matcher) = root_ignore_matcher else {
        return false;
    };
    if repository_relative_runtime_path(root, path).is_none() {
        return true;
    }
    root_ignore_matcher.is_ignored(path)
}

/// Ignore-rule files must always reach the watcher so a changed rule can reconcile the manifest.
pub(crate) fn is_ignore_rule_file(path: &Path) -> bool {
    matches!(
        path.file_name().and_then(|name| name.to_str()),
        Some(".gitignore" | ".ignore")
    )
}

fn repository_relative_runtime_path<'a>(root: &'a Path, path: &'a Path) -> Option<&'a Path> {
    if path.is_absolute() {
        path.strip_prefix(root).ok()
    } else {
        Some(path)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::{
        build_root_ignore_matcher, hard_excluded_runtime_path, should_ignore_runtime_path,
    };

    fn unique_root(prefix: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system time before unix epoch")
            .as_nanos();
        std::env::temp_dir().join(format!("frigg-{prefix}-{nanos}"))
    }

    #[test]
    fn hard_excluded_runtime_path_detects_forbidden_first_component() {
        let root = Path::new("/");

        assert!(hard_excluded_runtime_path(root, Path::new(".git/config")));
        assert!(hard_excluded_runtime_path(
            root,
            Path::new("target/obj/main.o")
        ));
        assert!(!hard_excluded_runtime_path(root, Path::new("src/main.rs")));
        assert!(!hard_excluded_runtime_path(
            root,
            Path::new(".github/workflows/ci.yml")
        ));
    }

    #[test]
    fn should_ignore_runtime_path_applies_gitignore_rules() {
        let root = unique_root("ignore-workspace");
        fs::create_dir_all(&root).expect("temporary root should be created");

        fs::write(root.join(".gitignore"), "ignored/\n").expect(".gitignore should be writable");

        let matcher = build_root_ignore_matcher(&root);
        fs::create_dir_all(root.join("ignored")).expect("ignored dir should be created");

        assert!(should_ignore_runtime_path(
            &root,
            &root.join("ignored/secret.txt"),
            Some(&matcher)
        ));
        assert!(!should_ignore_runtime_path(
            &root,
            &root.join("src/main.rs"),
            Some(&matcher)
        ));

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn should_ignore_runtime_path_applies_nested_gitignore_rules() {
        let root = unique_root("nested-ignore-workspace");
        let views = root.join("storage/framework/views");
        fs::create_dir_all(&views).expect("nested views directory should exist");
        fs::write(views.join(".gitignore"), "*\n!.gitignore\n")
            .expect("nested ignore file should be writable");
        fs::write(views.join("compiled.php"), "<?php").expect("compiled view should be writable");
        fs::create_dir_all(root.join("app")).expect("source directory should exist");
        fs::write(root.join("app/Controller.php"), "<?php")
            .expect("source file should be writable");

        let matcher = build_root_ignore_matcher(&root);
        assert!(should_ignore_runtime_path(
            &root,
            &views.join("compiled.php"),
            Some(&matcher)
        ));
        assert!(!should_ignore_runtime_path(
            &root,
            &root.join("app/Controller.php"),
            Some(&matcher)
        ));

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn nested_gitignore_rule_overrides_a_matching_root_rule() {
        let root = unique_root("nested-ignore-precedence");
        let storage = root.join("storage");
        fs::create_dir_all(&storage).expect("nested storage directory should exist");
        fs::write(root.join(".gitignore"), "*.php\n").expect("root ignore should be writable");
        fs::write(storage.join(".gitignore"), "!keep.php\n")
            .expect("nested ignore should be writable");
        fs::write(storage.join("keep.php"), "<?php").expect("kept PHP file should be writable");
        fs::write(storage.join("discard.php"), "<?php")
            .expect("discarded PHP file should be writable");

        let matcher = build_root_ignore_matcher(&root);
        assert!(!should_ignore_runtime_path(
            &root,
            &storage.join("keep.php"),
            Some(&matcher)
        ));
        assert!(should_ignore_runtime_path(
            &root,
            &storage.join("discard.php"),
            Some(&matcher)
        ));

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn matcher_follows_edits_of_ignore_files() {
        let root = unique_root("edited-ignore-rules");
        fs::create_dir_all(root.join("logs")).expect("log directory should exist");
        let path = root.join("logs/today.txt");
        let matcher = build_root_ignore_matcher(&root);
        let is_ignored = || should_ignore_runtime_path(&root, &path, Some(&matcher));

        assert!(!is_ignored());
        fs::write(root.join(".gitignore"), "*.txt\n").expect("rules should be writable");
        assert!(is_ignored());
        fs::write(root.join("logs/.gitignore"), "!today.txt\n").expect("rules should be writable");
        assert!(!is_ignored());
        fs::write(root.join("logs/.gitignore"), "!yesterday.txt\n")
            .expect("rules should be writable");
        assert!(is_ignored());
        fs::remove_file(root.join(".gitignore")).expect("rules should be removable");
        assert!(!is_ignored());

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn should_ignore_runtime_path_defaults_to_true_for_outside_root_without_matcher() {
        let root = unique_root("ignore-workspace-empty");
        let absolute_path = root.join("src/main.rs");
        let _ = fs::create_dir_all(&root);

        assert!(!should_ignore_runtime_path(&root, &absolute_path, None,));

        let _ = fs::remove_dir_all(root);
    }
}
