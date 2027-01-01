//! Bundled Java and Kotlin declarations for type propagation through library calls.
//!
//! These signatures were written for this crate, not copied from library sources. Missing
//! methods interrupt type propagation along a call chain.

use std::sync::LazyLock;

use rustc_hash::FxHashSet;

macro_rules! files {
    ($($path:literal),+ $(,)?) => {
        &[$(($path, include_str!(concat!("../library/", $path)))),+]
    };
}

pub(crate) const FILES: &[(&str, &str)] = files![
    "android/app.java",
    "android/content.java",
    "android/net.java",
    "android/os.java",
    "android/view.java",
    "android/widget.java",
    "androidx/activity.kt",
    "androidx/appcompat/app.java",
    "androidx/compose/material3.kt",
    "androidx/compose/runtime.kt",
    "androidx/compose/ui/graphics.kt",
    "androidx/compose/ui/platform.kt",
    "androidx/fragment/app.java",
    "androidx/hilt/lifecycle/viewmodel/compose.kt",
    "androidx/lifecycle.kt",
    "androidx/lifecycle/compose.kt",
    "androidx/preference.java",
    "androidx/room3.kt",
    "java/io.java",
    "java/lang.java",
    "java/lang/annotation.java",
    "java/lang/invoke.java",
    "java/lang/ref.java",
    "java/lang/reflect.java",
    "java/math.java",
    "java/net.java",
    "java/nio.java",
    "java/nio/channels.java",
    "java/nio/channels/spi.java",
    "java/nio/charset.java",
    "java/nio/file.java",
    "java/nio/file/attribute.java",
    "java/security.java",
    "java/security/cert.java",
    "java/security/spec.java",
    "java/sql.java",
    "java/text.java",
    "java/time.java",
    "java/time/chrono.java",
    "java/time/format.java",
    "java/time/temporal.java",
    "java/util.java",
    "java/util/concurrent.java",
    "java/util/concurrent/atomic.java",
    "java/util/concurrent/locks.java",
    "java/util/function.java",
    "java/util/jar.java",
    "java/util/logging.java",
    "java/util/regex.java",
    "java/util/stream.java",
    "java/util/zip.java",
    "javax/crypto.java",
    "javax/crypto/spec.java",
    "javax/net.java",
    "javax/net/ssl.java",
    "javax/security/auth.java",
    "kotlin/builtin.kt",
    "kotlin/collections.kt",
    "kotlin/comparisons.kt",
    "kotlin/concurrent.kt",
    "kotlin/core.kt",
    "kotlin/coroutines.kt",
    "kotlin/experimental.kt",
    "kotlin/io.kt",
    "kotlin/jvm.kt",
    "kotlin/math.kt",
    "kotlin/numbers.kt",
    "kotlin/properties.kt",
    "kotlin/random.kt",
    "kotlin/ranges.kt",
    "kotlin/reflect.kt",
    "kotlin/sequences.kt",
    "kotlin/test.kt",
    "kotlin/text.kt",
    "kotlin/time.kt",
    "kotlinx/channels.kt",
    "kotlinx/coroutines.kt",
    "kotlinx/flow.kt",
    "kotlinx/sync.kt",
    "kotlinx/test.kt",
    "rikka/core/ktx.kt",
    "rikka/recyclerview.java",
];

/// Check for a word anywhere in the bundled signatures. A match suppresses
/// speculative project links but does not establish a library declaration.
pub fn is_library_name(name: &str) -> bool {
    static WORDS: LazyLock<FxHashSet<&str>> = LazyLock::new(|| {
        let is_end = |char: char| !(char.is_alphanumeric() || char == '_');
        let words = FILES.iter().flat_map(|(_, text)| text.split(is_end));
        words.collect()
    });
    WORDS.contains(name)
}
