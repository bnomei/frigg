//! Reuses compiled safe regexes across requests without caching query results.

use super::*;
use crate::mcp::server_cache::COMPILED_PATTERN_BYTES;

impl FriggMcpServer {
    /// Caches successful compilations by exact pattern. Invalid patterns cannot evict
    /// a working regex from the shared cache.
    pub(crate) fn compile_cached_safe_regex(
        &self,
        raw: &str,
    ) -> Result<regex::Regex, crate::searcher::RegexSearchError> {
        let family = RuntimeCacheFamily::CompiledSafeRegex;
        let cache = || {
            let cache = self.cache_state.compiled_safe_regex_cache.write();
            cache.unwrap_or_else(|poisoned| poisoned.into_inner())
        };
        if let Some(cached) = cache().get(raw) {
            self.record_runtime_cache_event(family, RuntimeCacheEvent::Hit, 1);
            return Ok(cached);
        }
        self.record_runtime_cache_event(family, RuntimeCacheEvent::Miss, 1);
        let compiled = compile_safe_regex(raw)?;
        cache().insert(raw.to_owned(), compiled.clone(), COMPILED_PATTERN_BYTES);
        self.record_runtime_cache_event(family, RuntimeCacheEvent::Insert, 1);
        Ok(compiled)
    }
}
