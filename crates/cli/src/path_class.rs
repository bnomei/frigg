//! Repository-relative path classification for runtime, support, and project surfaces.
//!
//! Maps normalized repository-relative paths into `PathClass` tiers shared by hybrid ranking,
//! path-witness recall, and diversification guardrails across language ecosystems.

use std::borrow::Cow;
use std::path::Path;

use crate::domain::PathClass;
use crate::languages::{
    LanguageCapability, is_blood_manifest_path, is_blood_path, is_blood_test_path, is_goose_path,
    is_goose_test_path, supported_language_for_path,
};

/// The path without a leading `./`. The path predicates ask for this many times per file, and
/// `trim_start_matches` prepares a text search each time.
pub(crate) fn without_current_folder(mut path: &str) -> &str {
    while let Some(rest) = path.strip_prefix("./") {
        path = rest;
    }
    path
}

/// The path without a leading `./` and in lower case. Borrows a path that is so already, because
/// the path predicates call each other and each one starts with this.
pub(crate) fn lower_path(path: &str) -> Cow<'_, str> {
    let path = without_current_folder(path);
    // Looks at all bytes, because the compiler turns that into a few vector instructions.
    let has_uppercase = path
        .bytes()
        .fold(false, |found, byte| found | byte.is_ascii_uppercase());
    if has_uppercase {
        Cow::Owned(path.to_ascii_lowercase())
    } else {
        Cow::Borrowed(path)
    }
}

/// Classify a repository-relative path into runtime / project / support for ranking and witnesses.
///
/// Prefers support for tests/examples/vendor-like boundaries, runtime for `src/`, app/routes,
/// and first-party language roots, and project for remaining non-support surfaces.
pub(crate) fn classify_repository_path(relative_path: &str) -> PathClass {
    let normalized = without_current_folder(relative_path);
    let components = normalized
        .split('/')
        .filter(|component| !component.is_empty())
        .collect::<Vec<_>>();
    let src_index = components.iter().position(|component| *component == "src");
    let support_component_index = components
        .iter()
        .position(|component| is_generic_support_component(component));
    let has_non_first_party_boundary = components
        .iter()
        .any(|component| is_non_first_party_boundary_component(component));
    if support_component_index
        .is_some_and(|support_index| src_index.is_none_or(|src_index| support_index < src_index))
        || has_non_first_party_boundary
        || is_blood_test_path(Path::new(normalized))
        || is_goose_test_path(Path::new(normalized))
    {
        PathClass::Support
    } else if is_blood_manifest_path(Path::new(normalized)) {
        PathClass::Project
    } else if is_roc_platform_source_path(normalized)
        || normalized == "bootstrap/app.php"
        || normalized.starts_with("app/")
        || normalized.starts_with("bootstrap/")
        || normalized.starts_with("routes/")
        || normalized.starts_with("database/migrations/")
        || normalized.starts_with("database/seeders/")
        || normalized.starts_with("database/factories/")
    {
        PathClass::Runtime
    } else if normalized.starts_with("resources/views/") {
        PathClass::Support
    } else if src_index.is_some()
        || is_repo_root_supported_source_file(normalized)
        // Blood and Goose packages keep source in any folder, so there is no `src/` to look for.
        || is_blood_path(Path::new(normalized))
        || is_goose_path(Path::new(normalized))
    {
        PathClass::Runtime
    } else {
        PathClass::Project
    }
}

fn is_generic_support_component(component: &str) -> bool {
    matches!(
        component,
        "benches" | "bench" | "examples" | "example" | "tests" | "test"
    )
}

fn is_non_first_party_boundary_component(component: &str) -> bool {
    matches!(
        component,
        "vendor" | "node_modules" | "generated" | "dist" | "build" | "out"
    )
}

fn is_repo_root_supported_source_file(relative_path: &str) -> bool {
    !relative_path.contains('/')
        && supported_language_for_path(Path::new(relative_path), LanguageCapability::SymbolCorpus)
            .is_some()
}

fn is_roc_platform_source_path(relative_path: &str) -> bool {
    relative_path.ends_with(".roc")
        && (relative_path.starts_with("platform/") || relative_path.contains("/platform/"))
}

/// Snake-case path-class label for wire payloads and diagnostics.
pub(crate) fn repository_path_class(relative_path: &str) -> &'static str {
    classify_repository_path(relative_path).as_str()
}

/// Rank for path-class labels; unknown labels sort after support (`3`).
pub(crate) fn repository_path_class_rank(path_class: &str) -> u8 {
    PathClass::from_label(path_class)
        .map(PathClass::rank)
        .unwrap_or(3)
}

#[cfg(test)]
mod tests {
    use crate::domain::PathClass;

    use super::{classify_repository_path, repository_path_class};

    #[test]
    fn repository_path_class_treats_laravel_runtime_surfaces_as_runtime() {
        assert_eq!(
            repository_path_class("app/Livewire/Dashboard.php"),
            "runtime"
        );
        assert_eq!(repository_path_class("bootstrap/app.php"), "runtime");
        assert_eq!(repository_path_class("routes/web.php"), "runtime");
        assert_eq!(
            repository_path_class("database/migrations/2014_10_12_000000_create_users_table.php"),
            "runtime"
        );
        assert_eq!(
            repository_path_class("database/seeders/DatabaseSeeder.php"),
            "runtime"
        );
        assert_eq!(
            repository_path_class("database/factories/UserFactory.php"),
            "runtime"
        );
    }

    #[test]
    fn classify_repository_path_knows_blood_file_names() {
        for (path, class) in [
            ("pkg/app/cart.blood", PathClass::Runtime),
            ("spec.blood", PathClass::Runtime),
            ("src/cart_tests.blood", PathClass::Support),
            ("src/cart_spec.blood", PathClass::Support),
            ("src/tests.blood", PathClass::Support),
            ("src/package.blood", PathClass::Project),
            ("workspace.blood", PathClass::Project),
            ("examples/shop/main.blood", PathClass::Support),
        ] {
            assert_eq!(classify_repository_path(path), class, "{path}");
        }
    }

    #[test]
    fn classify_repository_path_knows_goose_file_names() {
        for (path, class) in [
            ("bank/account.goose", PathClass::Runtime),
            ("bank/latest.goose", PathClass::Runtime),
            ("bank/testing.goose", PathClass::Runtime),
            ("bank/account_test.goose", PathClass::Support),
            ("bank/test_account.goose", PathClass::Support),
            ("src/tests.goose", PathClass::Support),
            ("examples/bank.goose", PathClass::Support),
        ] {
            assert_eq!(classify_repository_path(path), class, "{path}");
        }
    }

    #[test]
    fn classify_repository_path_returns_typed_classes() {
        assert_eq!(
            classify_repository_path("crates/cli/src/mcp/server.rs"),
            PathClass::Runtime
        );
        assert_eq!(
            classify_repository_path("crates/cli/examples/server.rs"),
            PathClass::Support
        );
        assert_eq!(
            classify_repository_path("crates/cli/src/examples/server.rs"),
            PathClass::Runtime
        );
        assert_eq!(
            classify_repository_path("src/examples/live_handler.rs"),
            PathClass::Runtime
        );
        assert_eq!(
            classify_repository_path("tests/fixtures/src/server.rs"),
            PathClass::Support
        );
        assert_eq!(
            classify_repository_path("vendor/laravel/framework/src/Foundation/Application.php"),
            PathClass::Support
        );
        assert_eq!(
            classify_repository_path("node_modules/pkg/src/index.ts"),
            PathClass::Support
        );
        assert_eq!(
            classify_repository_path("generated/client/src/api.rs"),
            PathClass::Support
        );
        assert_eq!(classify_repository_path("Cargo.toml"), PathClass::Project);
    }

    #[test]
    fn repository_path_class_treats_laravel_views_and_tests_as_support() {
        assert_eq!(
            repository_path_class("resources/views/auth/login.blade.php"),
            "support"
        );
        assert_eq!(repository_path_class("tests/DuskTestCase.php"), "support");
    }

    #[test]
    fn repository_path_class_treats_repo_root_supported_source_files_as_runtime() {
        assert_eq!(repository_path_class("main.py"), "runtime");
        assert_eq!(repository_path_class("index.tsx"), "runtime");
        assert_eq!(repository_path_class("main.go"), "runtime");
        assert_eq!(repository_path_class("Main.kt"), "runtime");
        assert_eq!(repository_path_class("init.lua"), "runtime");
        assert_eq!(repository_path_class("Main.roc"), "runtime");
        assert_eq!(repository_path_class("config.nims"), "runtime");
    }

    #[test]
    fn repository_path_class_treats_roc_platform_surfaces_as_runtime() {
        assert_eq!(repository_path_class("platform/main.roc"), "runtime");
        assert_eq!(repository_path_class("platform/Arg.roc"), "runtime");
    }
}
