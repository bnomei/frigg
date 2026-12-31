//! Repository path tiers for hybrid ranking, path witnesses, and result diversification.

use std::borrow::Cow;
use std::path::Path;

use crate::domain::PathClass;
use crate::languages::{
    LanguageCapability, is_blood_manifest_path, is_blood_path, is_blood_test_path, is_goose_path,
    is_goose_test_path, is_rattle_test_path, supported_language_for_path,
};

/// Strip repeated `./` prefixes without setting up a substring search for each predicate.
pub(crate) fn without_current_folder(mut path: &str) -> &str {
    while let Some(rest) = path.strip_prefix("./") {
        path = rest;
    }
    path
}

/// Strip `./` prefixes and borrow the remainder unless ASCII case folding is needed.
pub(crate) fn lower_path(path: &str) -> Cow<'_, str> {
    let path = without_current_folder(path);
    // The non-short-circuiting fold permits vectorization.
    let has_uppercase = path
        .bytes()
        .fold(false, |found, byte| found | byte.is_ascii_uppercase());
    if has_uppercase {
        Cow::Owned(path.to_ascii_lowercase())
    } else {
        Cow::Borrowed(path)
    }
}

/// Tests and examples before `src/` and language-specific test roots count as support.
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
    let go_source = normalized.ends_with(".go");
    // Cargo can place a crate root beside a language binding instead of under src/.
    let rust_source = normalized.ends_with(".rs");
    let rust_binding = rust_source
        && components.last() != Some(&"build.rs")
        && components.iter().any(|part| {
            matches!(
                *part,
                "bindings" | "binding_rust" | "bindings_rust" | "rust-bindings" | "rust_bindings"
            )
        });
    let rust_runtime = matches!(components.last(), Some(&"lib.rs" | &"main.rs")) || rust_binding;
    // A Rust `tests` module can span tests.rs and tests/*.rs. `test` is also a CLI command.
    let rust_tests = rust_source
        && (components.last() == Some(&"tests.rs")
            || (rust_binding && normalized.ends_with("_tests.rs"))
            || components.contains(&"tests"));
    let python_source = normalized.ends_with(".py") || normalized.ends_with(".pyi");
    // Count the import package, not build scripts directly under its source root.
    let python_package = python_source
        && matches!(
            components.as_slice(),
            ["libs" | "packages", _, _, .., _] | ["backend", _, .., _]
        );
    // An outer src/ can contain several packages, each with its own test tree.
    let python_test = python_source
        && (components
            .iter()
            .any(|part| matches!(*part, "test" | "tests"))
            || components.last().is_some_and(|file| {
                file.starts_with("test_") || file.ends_with("_test.py") || *file == "conftest.py"
            }));
    if support_component_index
        .is_some_and(|support_index| src_index.is_none_or(|src_index| support_index < src_index))
        || has_non_first_party_boundary
        || (go_source && (normalized.ends_with("_test.go") || components.contains(&"testdata")))
        || (rust_runtime && src_index.is_none() && components.contains(&"fixtures"))
        || normalized.ends_with("_spec.lua")
        || normalized.ends_with("_test.sh")
        || rust_tests
        || python_test
        || is_jvm_test_source(normalized)
        || is_blood_test_path(Path::new(normalized))
        || is_goose_test_path(Path::new(normalized))
        || is_rattle_test_path(Path::new(normalized))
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
        // These languages keep package sources outside a `src/` directory too.
        || rust_runtime
        || go_source
        || python_package
        || is_blood_path(Path::new(normalized))
        || is_goose_path(Path::new(normalized))
        || normalized.ends_with(".rt")
    {
        PathClass::Runtime
    } else {
        PathClass::Project
    }
}

/// Gradle appends a capitalized variant to test source sets, e.g. `src/testDemo/`.
pub(crate) const JVM_TEST_SOURCE_ROOT: &str = r"(?:^|/)src/(?i:(?:android(?:Host|Device|Unit|Instrumented)?|jvm|common)?Test)(?:[A-Z][[:alnum:]_]*)?/";

pub(crate) fn is_jvm_test_source(path: &str) -> bool {
    static TEST_ROOT: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(JVM_TEST_SOURCE_ROOT).expect("valid JVM source set regex")
    });
    (path.ends_with(".java") || path.ends_with(".kt") || path.ends_with(".kts"))
        && TEST_ROOT.is_match(path)
}

/// Test helpers can be ordinary runtime packages. Avoid suggesting them as alternative reads.
pub(crate) fn is_test_helper_path(path: &str) -> bool {
    path.split('/')
        .any(|part| matches!(part, "testutil" | "testutils" | "test_helpers"))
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

/// Unknown labels rank last (3), after support (2).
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
    fn python_package_sources_can_live_beside_the_manifest() {
        for (path, class) in [
            ("libs/core/messages/history.py", PathClass::Runtime),
            ("packages/api/client/__init__.pyi", PathClass::Runtime),
            ("backend/api/routers/files.py", PathClass::Runtime),
            ("backend/api/main.py", PathClass::Runtime),
            ("backend/api/tests/files.py", PathClass::Support),
            ("backend/build_wheel.py", PathClass::Project),
            ("libs/core/tests/history.py", PathClass::Support),
            ("libs/core/messages/test_history.py", PathClass::Support),
            ("src/api/tests/data/component.py", PathClass::Support),
            ("src/api/test/client.pyi", PathClass::Support),
            ("src/api/src/api/component.py", PathClass::Runtime),
            ("src/api/testing/component.py", PathClass::Runtime),
            ("src/api/test_component.py", PathClass::Support),
            ("libs/core/setup.py", PathClass::Project),
            ("libs/core/pyproject.toml", PathClass::Project),
        ] {
            assert_eq!(classify_repository_path(path), class, "{path}");
        }
    }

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
            classify_repository_path("modules/http/proxy.go"),
            PathClass::Runtime
        );
        assert_eq!(
            classify_repository_path("modules/http/proxy_test.go"),
            PathClass::Support
        );
        assert_eq!(
            classify_repository_path("modules/testdata/proxy.go"),
            PathClass::Support
        );
        assert_eq!(
            classify_repository_path("crates/cli/src/mcp/server.rs"),
            PathClass::Runtime
        );
        for (path, class) in [
            ("lib/bindings/lib.rs", PathClass::Runtime),
            ("lib/binding_rust/ffi.rs", PathClass::Runtime),
            ("lib/bindings/platform/memory.rs", PathClass::Runtime),
            ("lib/bindings/platform/memory_tests.rs", PathClass::Support),
            ("cli/app/main.rs", PathClass::Runtime),
            ("lib/bindings/build.rs", PathClass::Project),
            ("cli/src/tests.rs", PathClass::Support),
            ("cli/src/tests/helpers/fixtures.rs", PathClass::Support),
            ("cli/src/test.rs", PathClass::Runtime),
            ("cli/src/test/command.rs", PathClass::Runtime),
            ("spec/parser_spec.lua", PathClass::Support),
            ("src/parser_spec.lua", PathClass::Support),
            ("src/spec/parser.lua", PathClass::Runtime),
            ("src/parser_spec.lua.md", PathClass::Runtime),
            ("test/fixtures/wasm/lib.rs", PathClass::Support),
            ("fixtures/demo/main.rs", PathClass::Support),
            ("vendor/package/lib.rs", PathClass::Support),
        ] {
            assert_eq!(classify_repository_path(path), class, "{path}");
        }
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
