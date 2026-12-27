//! Blood language adapter.

use std::path::Path;

pub(crate) fn is_blood_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("blood"))
}

/// `package.blood` and `workspace.blood` hold package metadata, not program source.
pub(crate) fn is_blood_manifest_path(path: &Path) -> bool {
    matches!(
        path.file_name().and_then(|name| name.to_str()),
        Some("package.blood" | "workspace.blood")
    )
}

/// The file names the compiler puts in its test batch. A file named only `spec.blood` is source.
pub(crate) fn is_blood_test_path(path: &Path) -> bool {
    is_blood_path(path)
        && path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .is_some_and(|stem| {
                stem == "tests" || stem.ends_with("_tests") || stem.ends_with("_spec")
            })
}
