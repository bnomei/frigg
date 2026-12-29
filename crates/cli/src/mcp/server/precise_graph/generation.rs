//! Precise-artifact generation for synchronous CLI runs and background index or attach tasks.
//!
//! Generator selection keys off manifest path deltas and workspace markers, then invokes external
//! SCIP tools with bounded timeouts and writes artifacts under `.frigg/`.

use super::*;
use crate::languages::{RESOLVERS, resolver_for};
use crate::manifest_validation::{forget_file_checks, with_listed_files};

#[cfg(test)]
static PRECISE_GENERATION_FORCE_THREAD_SPAWN_FAILURE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

const PRECISE_GENERATION_EXCLUDED_DIRECTORY_NAMES: &[&str] = &[
    ".git",
    ".frigg",
    "node_modules",
    ".venv",
    "venv",
    ".mypy_cache",
    ".pytest_cache",
    ".ruff_cache",
    ".gradle",
    "build",
    "dist",
    "target",
];

struct PreciseGeneratorCommandRequest<'a> {
    workspace: &'a AttachedWorkspace,
    spec: &'a PreciseGeneratorSpec,
    tool: &'a ResolvedPreciseGeneratorTool,
    version: &'a str,
    generator_workspace_root: &'a Path,
    output_path: &'a Path,
    generator_extra_args: &'a [String],
    extra_args: &'a [String],
    generated_at_ms: u64,
}

struct WorkspacePythonGenerationRequest<'a> {
    workspace: &'a AttachedWorkspace,
    spec: &'a PreciseGeneratorSpec,
    tool: &'a ResolvedPreciseGeneratorTool,
    version: &'a str,
    generator_workspace_root: &'a Path,
    output_dir: &'a Path,
    generator_extra_args: &'a [String],
    generated_at_ms: u64,
}

impl FriggMcpServer {
    #[cfg(test)]
    pub(in crate::mcp::server) fn force_next_precise_generation_thread_spawn_failure() {
        PRECISE_GENERATION_FORCE_THREAD_SPAWN_FAILURE
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }

    fn workspace_source_scan_includes_entry(
        workspace_root: &Path,
        entry: &walkdir::DirEntry,
    ) -> bool {
        let path = entry.path();
        if path == workspace_root || !entry.file_type().is_dir() {
            return true;
        }

        let directory_name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        !PRECISE_GENERATION_EXCLUDED_DIRECTORY_NAMES.contains(&directory_name.as_str())
    }

    pub(in crate::mcp::server) fn precise_generator_specs() -> Vec<PreciseGeneratorSpec> {
        let mut specs = vec![
            PreciseGeneratorSpec {
                language: SymbolLanguage::Rust,
                generator_id: "rust",
                tool_name: "rust-analyzer",
                tool_candidates: &["rust-analyzer"],
                version_arg_sets: &[&["--version"], &["version"]],
                generate_args: &["scip", "."],
                infer_tsconfig: false,
                trigger_markers: &["Cargo.toml", "Cargo.lock"],
                output_artifact_name: "rust.scip",
                stdout_artifact_fallback: true,
                output_flag: None,
            },
            PreciseGeneratorSpec {
                language: SymbolLanguage::Go,
                generator_id: "go",
                tool_name: "scip-go",
                tool_candidates: &["$GOPATH/bin/scip-go", "scip-go"],
                version_arg_sets: &[&["version"], &["--version"]],
                generate_args: &["-q"],
                infer_tsconfig: false,
                trigger_markers: &["go.mod", "go.sum"],
                output_artifact_name: "go.scip",
                stdout_artifact_fallback: false,
                output_flag: Some("-o"),
            },
            PreciseGeneratorSpec {
                language: SymbolLanguage::TypeScript,
                generator_id: "typescript",
                tool_name: "scip-typescript",
                tool_candidates: &[
                    "node_modules/.bin/scip-typescript",
                    "$NPM_PREFIX/bin/scip-typescript",
                    "$PNPM_BIN/scip-typescript",
                    "$BUN_BIN/scip-typescript",
                    "scip-typescript",
                ],
                version_arg_sets: &[&["--version"], &["version"]],
                generate_args: &["index"],
                infer_tsconfig: true,
                trigger_markers: &[
                    "package.json",
                    "tsconfig.json",
                    "jsconfig.json",
                    "src/index.ts",
                    "src/index.tsx",
                ],
                output_artifact_name: "typescript.scip",
                stdout_artifact_fallback: false,
                output_flag: None,
            },
            PreciseGeneratorSpec {
                language: SymbolLanguage::Php,
                generator_id: "php",
                tool_name: "scip-php",
                tool_candidates: &["vendor/bin/scip-php", "scip-php"],
                version_arg_sets: &[&["--help"], &["--version"], &["version"]],
                generate_args: &[],
                infer_tsconfig: false,
                trigger_markers: &["composer.json", "composer.lock"],
                output_artifact_name: "php.scip",
                stdout_artifact_fallback: true,
                output_flag: None,
            },
            PreciseGeneratorSpec {
                language: SymbolLanguage::Python,
                generator_id: "python",
                tool_name: "scip-python",
                tool_candidates: &[
                    "node_modules/.bin/scip-python",
                    "$NPM_PREFIX/bin/scip-python",
                    "scip-python",
                ],
                version_arg_sets: &[&["--version"], &["version"], &["index", "--help"]],
                generate_args: &["index", "--quiet"],
                infer_tsconfig: false,
                trigger_markers: &[
                    "pyproject.toml",
                    "setup.py",
                    "setup.cfg",
                    "requirements.txt",
                    "Pipfile",
                    "poetry.lock",
                    "uv.lock",
                ],
                output_artifact_name: "python.scip",
                stdout_artifact_fallback: false,
                output_flag: Some("--output"),
            },
            PreciseGeneratorSpec {
                language: SymbolLanguage::Kotlin,
                generator_id: "kotlin",
                tool_name: "scip-java",
                tool_candidates: &["scip-java"],
                version_arg_sets: &[&["--version"], &["version"], &["--help"]],
                generate_args: &["index"],
                infer_tsconfig: false,
                trigger_markers: &[
                    "build.gradle",
                    "build.gradle.kts",
                    "settings.gradle",
                    "settings.gradle.kts",
                    "gradle.properties",
                    "gradlew",
                    "gradlew.bat",
                ],
                output_artifact_name: "kotlin.scip",
                stdout_artifact_fallback: false,
                output_flag: None,
            },
        ];
        // The other languages that Frigg resolves itself have no tool to find or to run.
        for (language, resolver) in RESOLVERS {
            if specs.iter().all(|spec| spec.language != *language) {
                specs.push(PreciseGeneratorSpec {
                    language: *language,
                    generator_id: resolver.name(),
                    tool_name: OWN_TOOL,
                    tool_candidates: &[],
                    version_arg_sets: &[],
                    generate_args: &[],
                    infer_tsconfig: false,
                    trigger_markers: &[],
                    output_artifact_name: "",
                    stdout_artifact_fallback: false,
                    output_flag: None,
                });
            }
        }
        specs
    }

    pub(in crate::mcp::server) fn precise_generator_expected_output_path(
        workspace_root: &Path,
        spec: &PreciseGeneratorSpec,
    ) -> PathBuf {
        if let Some(own) = OwnIndex::of(workspace_root, spec)
            && (spec.tool_candidates.is_empty() || own.path().is_file() && !own.is_unwanted())
        {
            return own.path();
        }
        workspace_root
            .join(".frigg/scip")
            .join(spec.output_artifact_name)
    }

    pub(in crate::mcp::server) fn precise_generator_tool_candidates(
        workspace_root: &Path,
        spec: &PreciseGeneratorSpec,
    ) -> Vec<&'static str> {
        match spec.language {
            SymbolLanguage::Php => php_precise_generator_tool_candidates(workspace_root),
            _ => spec.tool_candidates.to_vec(),
        }
    }

    pub(in crate::mcp::server) fn precise_generator_language_label(
        spec: &PreciseGeneratorSpec,
    ) -> &'static str {
        match spec.language {
            SymbolLanguage::TypeScript => "typescript",
            SymbolLanguage::Kotlin => "kotlin",
            SymbolLanguage::Python => "python",
            SymbolLanguage::Rust => "rust",
            SymbolLanguage::Go => "go",
            SymbolLanguage::Php => "php",
            _ => spec.generator_id,
        }
    }

    fn workspace_contains_source_extensions(
        workspace_root: &Path,
        extensions: &[&str],
        excluded_files: &[&str],
    ) -> bool {
        WalkDir::new(workspace_root)
            .follow_links(false)
            .into_iter()
            .filter_entry(|entry| Self::workspace_source_scan_includes_entry(workspace_root, entry))
            .filter_map(Result::ok)
            .filter(|entry| entry.file_type().is_file())
            .any(|entry| {
                let path = entry.path();
                let file_name = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                if excluded_files.contains(&file_name.as_str()) {
                    return false;
                }
                path.extension()
                    .and_then(|extension| extension.to_str())
                    .is_some_and(|extension| {
                        extensions
                            .iter()
                            .any(|candidate| extension.eq_ignore_ascii_case(candidate))
                    })
            })
    }

    pub(in crate::mcp::server) fn derived_python_precise_project_name(
        workspace: &AttachedWorkspace,
    ) -> String {
        let source = if workspace.display_name.trim().is_empty() {
            workspace
                .root
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("python-workspace")
        } else {
            workspace.display_name.as_str()
        };

        let mut sanitized = String::with_capacity(source.len());
        let mut last_was_separator = false;
        for ch in source.chars() {
            if ch.is_ascii_alphanumeric() {
                sanitized.push(ch.to_ascii_lowercase());
                last_was_separator = false;
            } else if matches!(ch, '.' | '_' | '-') {
                sanitized.push(ch);
                last_was_separator = false;
            } else if !last_was_separator {
                sanitized.push('-');
                last_was_separator = true;
            }
        }

        let trimmed = sanitized.trim_matches(|ch| ch == '-' || ch == '_' || ch == '.');
        if trimmed.is_empty() {
            "python-workspace".to_owned()
        } else {
            trimmed.to_owned()
        }
    }

    fn scip_precise_generation_cache_key(repository_id: &str, generator_id: &str) -> String {
        format!("{repository_id}:{generator_id}")
    }

    pub(in crate::mcp::server) fn scip_now_unix_ms() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_millis() as u64)
            .unwrap_or(0)
    }

    /// Whether a repository has something for a generator.
    pub(in crate::mcp::server) fn workspace_has_precise_generator_work(
        spec: &PreciseGeneratorSpec,
        workspace_root: &Path,
        files: &RepositoryFiles<'_>,
        config: &WorkspacePreciseConfig,
    ) -> bool {
        // Sources alone are work only for Frigg. If another index covers them, that must not
        // start a tool that does not fit the project, such as scip-java without Kotlin sources.
        Self::workspace_has_precise_generator_markers(workspace_root, spec)
            || OwnIndex::of(workspace_root, spec)
                .is_some_and(|own| own.has_sources(files) && !own.has_rival(config))
    }

    /// Whether a repository looks like what the external tool of a generator works on.
    fn workspace_has_precise_generator_markers(
        workspace_root: &Path,
        spec: &PreciseGeneratorSpec,
    ) -> bool {
        let has_markers = spec
            .trigger_markers
            .iter()
            .any(|marker| workspace_root.join(marker).exists());

        match spec.language {
            SymbolLanguage::Python => {
                has_markers
                    || Self::workspace_contains_source_extensions(workspace_root, &["py"], &[])
            }
            SymbolLanguage::Kotlin => {
                has_markers
                    && Self::workspace_contains_source_extensions(
                        workspace_root,
                        &["kt", "kts"],
                        &["build.gradle.kts", "settings.gradle.kts", "init.gradle.kts"],
                    )
            }
            _ => has_markers,
        }
    }

    pub(in crate::mcp::server) fn scip_cached_workspace_precise_generation(
        &self,
        repository_id: &str,
        generator_id: &str,
    ) -> Option<WorkspacePreciseGenerationSummary> {
        let cache_key = Self::scip_precise_generation_cache_key(repository_id, generator_id);
        self.runtime_state
            .precise_generation_status_cache
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&cache_key)
            .map(|cached| cached.summary.clone())
    }

    pub(super) fn has_failed_precise_generation(
        &self,
        repository_id: &str,
        spec: &PreciseGeneratorSpec,
    ) -> bool {
        self.scip_cached_workspace_precise_generation(repository_id, spec.generator_id)
            .is_some_and(|run| run.status != WorkspacePreciseGenerationStatus::Succeeded)
    }

    pub(in crate::mcp::server) fn scip_cache_workspace_precise_generation(
        &self,
        repository_id: &str,
        generator_id: &str,
        summary: WorkspacePreciseGenerationSummary,
    ) {
        let cache_key = Self::scip_precise_generation_cache_key(repository_id, generator_id);
        self.runtime_state
            .precise_generation_status_cache
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(
                cache_key,
                CachedWorkspacePreciseGeneration {
                    summary,
                    generated_at: Instant::now(),
                },
            );
    }

    pub(in crate::mcp::server) fn scip_invalidate_repository_precise_generation_cache(
        &self,
        repository_id: &str,
    ) {
        let mut cache = self
            .runtime_state
            .precise_generation_status_cache
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let prefix = format!("{repository_id}:");
        cache.retain(|key, _| !key.starts_with(&prefix));
    }

    fn resolve_generator_candidate(
        workspace_root: &Path,
        candidate: &str,
    ) -> Option<ResolvedPreciseGeneratorTool> {
        let expanded = if candidate.contains("$GOPATH") {
            let gopath = std::env::var("GOPATH").ok().or_else(|| {
                let output = Command::new("go")
                    .args(["env", "GOPATH"])
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .output()
                    .ok()?;
                if !output.status.success() {
                    return None;
                }
                let value = String::from_utf8_lossy(&output.stdout).trim().to_owned();
                (!value.is_empty()).then_some(value)
            })?;
            candidate.replace("$GOPATH", &gopath)
        } else if candidate.contains("$NPM_PREFIX") {
            let npm_prefix = std::env::var("NPM_PREFIX").ok().or_else(|| {
                let output = Command::new("npm")
                    .args(["prefix", "-g"])
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .output()
                    .ok()?;
                if !output.status.success() {
                    return None;
                }
                let value = String::from_utf8_lossy(&output.stdout).trim().to_owned();
                (!value.is_empty()).then_some(value)
            })?;
            candidate.replace("$NPM_PREFIX", &npm_prefix)
        } else if candidate.contains("$PNPM_BIN") {
            let pnpm_bin = std::env::var("PNPM_BIN").ok().or_else(|| {
                let output = Command::new("pnpm")
                    .args(["bin", "-g"])
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .output()
                    .ok()?;
                if !output.status.success() {
                    return None;
                }
                let value = String::from_utf8_lossy(&output.stdout).trim().to_owned();
                (!value.is_empty()).then_some(value)
            })?;
            candidate.replace("$PNPM_BIN", &pnpm_bin)
        } else if candidate.contains("$BUN_BIN") {
            let bun_bin = std::env::var("BUN_BIN").ok().or_else(|| {
                let output = Command::new("bun")
                    .args(["pm", "bin", "-g"])
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .output()
                    .ok()?;
                if !output.status.success() {
                    return None;
                }
                let value = String::from_utf8_lossy(&output.stdout).trim().to_owned();
                (!value.is_empty()).then_some(value)
            })?;
            candidate.replace("$BUN_BIN", &bun_bin)
        } else {
            candidate.to_owned()
        };

        if expanded.contains('/') || expanded.contains('\\') {
            let path = PathBuf::from(&expanded);
            let path = if path.is_absolute() {
                path
            } else {
                workspace_root.join(path)
            };
            if !path.is_file() {
                return None;
            }
            let display = path.display().to_string();
            return Some(ResolvedPreciseGeneratorTool {
                command: display.clone(),
                display,
            });
        }

        #[cfg(test)]
        if let Some(bin_dir) = Self::test_precise_generator_bin_override()
            && !expanded.contains('/')
            && !expanded.contains('\\')
        {
            let candidate_path = bin_dir.join(&expanded);
            if candidate_path.is_file() {
                let display = candidate_path.display().to_string();
                return Some(ResolvedPreciseGeneratorTool {
                    command: display.clone(),
                    display,
                });
            }
        }

        Some(ResolvedPreciseGeneratorTool {
            command: expanded.clone(),
            display: expanded,
        })
    }

    pub(in crate::mcp::server) fn resolve_precise_generator_tools(
        workspace_root: &Path,
        tool_candidates: &[&str],
    ) -> Vec<ResolvedPreciseGeneratorTool> {
        let mut resolved = Vec::new();
        let mut seen = BTreeSet::new();
        for candidate in tool_candidates {
            #[cfg(test)]
            if Self::test_precise_generator_bin_override().is_some() && candidate.contains('$') {
                continue;
            }
            #[cfg(test)]
            if !candidate.contains(std::path::MAIN_SEPARATOR)
                && !candidate.contains('/')
                && !candidate.contains('\\')
                && let Some(bin_dir) = Self::test_precise_generator_bin_override()
            {
                let tool_name = Path::new(candidate)
                    .file_name()
                    .and_then(|name| name.to_str())
                    .map(|name| name.trim_start_matches('$'))
                    .unwrap_or(candidate);
                let override_path = bin_dir.join(tool_name);
                if override_path.is_file() {
                    let display = override_path.display().to_string();
                    if seen.insert(display.clone()) {
                        resolved.push(ResolvedPreciseGeneratorTool {
                            command: display.clone(),
                            display,
                        });
                    }
                }
                continue;
            }
            let Some(tool) = Self::resolve_generator_candidate(workspace_root, candidate) else {
                continue;
            };
            if seen.insert(tool.display.clone()) {
                resolved.push(tool);
            }
        }
        resolved
    }

    /// Finds the tool that a generator runs. Frigg stands in for one that does not work or does not
    /// fit, if it resolves the language itself.
    pub(in crate::mcp::server) fn probe_precise_generator_tool(
        workspace_root: &Path,
        spec: &PreciseGeneratorSpec,
    ) -> PreciseToolLookup {
        let found = Self::probe_external_precise_generator_tool(workspace_root, spec);
        let own = OwnIndex::of(workspace_root, spec).filter(|own| !own.is_unwanted());
        let Some(own) = own else {
            return found;
        };
        let fits = Self::workspace_has_precise_generator_markers(workspace_root, spec);
        if let Some(found) = found.ok().filter(|_| fits) {
            return Ok(found);
        }
        Self::probe_own_generator(own, &RepositoryFiles::new(workspace_root))
    }

    fn probe_own_generator(own: OwnIndex<'_>, files: &RepositoryFiles<'_>) -> PreciseToolLookup {
        if own.is_too_large(files) {
            return Err(PreciseToolProbeError::TooLarge(own.why_left_out()));
        }
        let command = OWN_TOOL.to_owned();
        let display = command.clone();
        let tool = ResolvedPreciseGeneratorTool { command, display };
        Ok((tool, env!("CARGO_PKG_VERSION").to_owned()))
    }

    fn probe_external_precise_generator_tool(
        workspace_root: &Path,
        spec: &PreciseGeneratorSpec,
    ) -> PreciseToolLookup {
        let tool_candidates = Self::precise_generator_tool_candidates(workspace_root, spec);
        // This can ask package managers, so it is done once for all the ways to ask for a version.
        let tools = Self::resolve_precise_generator_tools(workspace_root, &tool_candidates);
        for version_args in spec.version_arg_sets {
            for tool in &tools {
                let output = Command::new(&tool.command)
                    .current_dir(workspace_root)
                    .args(*version_args)
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .output();
                let output = match output {
                    Ok(output) => output,
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                        continue;
                    }
                    Err(err) => return Err(PreciseToolProbeError::Failed(err.to_string())),
                };
                let mut version = String::from_utf8_lossy(&output.stdout).trim().to_owned();
                if version.is_empty() {
                    version = String::from_utf8_lossy(&output.stderr).trim().to_owned();
                }
                // rustup puts a `rust-analyzer` there that only prints an error until the component
                // is installed. Frigg stands in for a tool that fails like this, if it can.
                let is_replaceable = resolver_for(spec.language).is_some();
                if !output.status.success() && (version.is_empty() || is_replaceable) {
                    continue;
                }
                if version.is_empty() {
                    version = "unknown".to_owned();
                }
                return Ok((tool.clone(), version));
            }
        }
        Err(PreciseToolProbeError::MissingTool)
    }

    pub(in crate::mcp::server) fn generator_dirty_path_matches(
        spec: &PreciseGeneratorSpec,
        path: &str,
    ) -> bool {
        let path = path.replace('\\', "/");
        if resolver_for(spec.language).is_some_and(|own| own.role_of(&path).is_some()) {
            return true;
        }
        let normalized = path.to_ascii_lowercase();
        match spec.language {
            SymbolLanguage::Rust => {
                normalized.ends_with(".rs")
                    || normalized.ends_with("cargo.toml")
                    || normalized.ends_with("cargo.lock")
            }
            SymbolLanguage::Go => {
                normalized.ends_with(".go")
                    || normalized.ends_with("go.mod")
                    || normalized.ends_with("go.sum")
            }
            SymbolLanguage::TypeScript => {
                normalized.ends_with(".ts")
                    || normalized.ends_with(".tsx")
                    || normalized.ends_with(".js")
                    || normalized.ends_with(".jsx")
                    || normalized.ends_with(".mjs")
                    || normalized.ends_with(".cjs")
                    || normalized.ends_with("package.json")
                    || normalized.ends_with("tsconfig.json")
                    || normalized.ends_with("jsconfig.json")
            }
            SymbolLanguage::Php => {
                normalized.ends_with(".php")
                    || normalized.ends_with("composer.json")
                    || normalized.ends_with("composer.lock")
            }
            SymbolLanguage::Python => {
                normalized.ends_with(".py")
                    || normalized.ends_with("pyproject.toml")
                    || normalized.ends_with("setup.py")
                    || normalized.ends_with("setup.cfg")
                    || normalized.ends_with("requirements.txt")
                    || normalized.ends_with("requirements-dev.txt")
                    || normalized.ends_with("requirements-test.txt")
                    || normalized.ends_with("pipfile")
                    || normalized.ends_with("poetry.lock")
                    || normalized.ends_with("uv.lock")
            }
            SymbolLanguage::Kotlin => {
                normalized.ends_with(".kt")
                    || normalized.ends_with(".kts")
                    || normalized.ends_with("build.gradle")
                    || normalized.ends_with("build.gradle.kts")
                    || normalized.ends_with("settings.gradle")
                    || normalized.ends_with("settings.gradle.kts")
                    || normalized.ends_with("gradle.properties")
                    || normalized.ends_with("gradle/libs.versions.toml")
                    || normalized.ends_with("gradle-wrapper.properties")
                    || normalized.ends_with("gradlew")
                    || normalized.ends_with("gradlew.bat")
            }
            _ => false,
        }
    }

    fn precise_generation_command_args(
        workspace: &AttachedWorkspace,
        generator_workspace_root: &Path,
        spec: &PreciseGeneratorSpec,
    ) -> Vec<String> {
        let mut args = Vec::new();

        if spec.language == SymbolLanguage::TypeScript {
            let has_tsconfig = generator_workspace_root.join("tsconfig.json").is_file()
                || generator_workspace_root.join("jsconfig.json").is_file();
            if spec.infer_tsconfig && !has_tsconfig {
                args.push("--infer-tsconfig".to_owned());
            }
        }

        if spec.language == SymbolLanguage::Python {
            args.push("--project-name".to_owned());
            args.push(Self::derived_python_precise_project_name(workspace));
        }

        args
    }

    fn append_precise_output_arg(
        command: &mut Command,
        spec: &PreciseGeneratorSpec,
        output_path: &Path,
    ) {
        if let Some(output_flag) = spec.output_flag {
            let output_path_arg = output_path.to_string_lossy().to_string();
            command.args([output_flag, output_path_arg.as_str()]);
        }
    }

    fn display_precise_artifact_path(path: &Path) -> String {
        fs::canonicalize(path)
            .unwrap_or_else(|_| path.to_path_buf())
            .display()
            .to_string()
    }

    fn precise_generation_artifact_bytes(artifact_paths: &[PathBuf]) -> Option<u64> {
        artifact_paths.iter().try_fold(0u64, |total, path| {
            fs::metadata(path)
                .ok()
                .filter(|metadata| metadata.is_file())
                .map(|metadata| total.saturating_add(metadata.len()))
        })
    }

    pub(super) fn precise_generation_succeeded_summary(
        generated_at_ms: u64,
        artifact_paths: &[PathBuf],
        detail: String,
    ) -> WorkspacePreciseGenerationSummary {
        let artifact_bytes = Self::precise_generation_artifact_bytes(artifact_paths);
        let mut published_paths = artifact_paths
            .iter()
            .map(|path| Self::display_precise_artifact_path(path))
            .collect::<Vec<_>>();
        published_paths.sort();
        published_paths.dedup();
        let artifact_count = published_paths.len();
        let artifact_path = (artifact_count == 1).then(|| published_paths[0].clone());
        let artifact_sample_paths = if artifact_count > 1 {
            published_paths
                .iter()
                .take(Self::PRECISE_DISCOVERY_SAMPLE_LIMIT)
                .cloned()
                .collect()
        } else {
            Vec::new()
        };
        WorkspacePreciseGenerationSummary {
            status: WorkspacePreciseGenerationStatus::Succeeded,
            generated_at_ms,
            duration_ms: None,
            artifact_path,
            artifact_count: Some(artifact_count),
            artifact_bytes,
            artifact_sample_paths,
            failure_class: None,
            recommended_action: None,
            detail: Some(detail),
        }
    }

    pub(super) fn remove_file_if_exists(path: &Path) -> Result<(), String> {
        match fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(format!("failed to remove {}: {err}", path.display())),
        }
    }

    fn python_managed_artifact_paths(
        output_dir: &Path,
        spec: &PreciseGeneratorSpec,
    ) -> Result<Vec<PathBuf>, String> {
        let mut paths = Vec::new();
        let entries = match fs::read_dir(output_dir) {
            Ok(entries) => entries,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(paths),
            Err(err) => {
                return Err(format!(
                    "failed to read precise artifact directory {}: {err}",
                    output_dir.display()
                ));
            }
        };
        for entry in entries {
            let entry = entry.map_err(|err| {
                format!(
                    "failed to inspect precise artifact entry in {}: {err}",
                    output_dir.display()
                )
            })?;
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(file_name) = path.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            if file_name == spec.output_artifact_name
                || (file_name.starts_with("python--") && file_name.ends_with(".scip"))
            {
                paths.push(path);
            }
        }
        paths.sort();
        Ok(paths)
    }

    fn clear_python_managed_artifacts(
        output_dir: &Path,
        spec: &PreciseGeneratorSpec,
        keep_path: Option<&Path>,
    ) -> Result<(), String> {
        for path in Self::python_managed_artifact_paths(output_dir, spec)? {
            if keep_path.is_some_and(|keep_path| keep_path == path) {
                continue;
            }
            Self::remove_file_if_exists(&path)?;
        }
        Ok(())
    }

    fn run_precise_generator_command(
        request: PreciseGeneratorCommandRequest<'_>,
    ) -> Result<PathBuf, Box<WorkspacePreciseGenerationSummary>> {
        let output_dir = request
            .output_path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| request.generator_workspace_root.to_path_buf());
        if let Err(detail) = Self::remove_file_if_exists(request.output_path) {
            return Err(Box::new(Self::precise_failed_summary(
                request.generated_at_ms,
                None,
                detail,
            )));
        }

        let mut command = Command::new(&request.tool.command);
        command
            .current_dir(request.generator_workspace_root)
            .stdin(Stdio::null())
            .stderr(Stdio::piped())
            .stdout(Stdio::piped());
        command.args(request.spec.generate_args);
        command.args(Self::precise_generation_command_args(
            request.workspace,
            request.generator_workspace_root,
            request.spec,
        ));
        Self::append_precise_output_arg(&mut command, request.spec, request.output_path);
        if !request.extra_args.is_empty() {
            command.args(request.extra_args.iter());
        }
        if !request.generator_extra_args.is_empty() {
            command.args(request.generator_extra_args.iter());
        }
        Self::apply_generator_environment(&mut command, request.workspace, request.spec);

        let output = match command.output() {
            Ok(output) => output,
            Err(err) => {
                if err.kind() == std::io::ErrorKind::NotFound {
                    return Err(Box::new(WorkspacePreciseGenerationSummary {
                        status: WorkspacePreciseGenerationStatus::MissingTool,
                        generated_at_ms: request.generated_at_ms,
                        duration_ms: None,
                        artifact_path: None,
                        artifact_count: None,
                        artifact_bytes: None,
                        artifact_sample_paths: Vec::new(),
                        failure_class: Some(WorkspacePreciseFailureClass::MissingTool),
                        recommended_action: Some(WorkspaceRecommendedAction::InstallTool),
                        detail: Some(err.to_string()),
                    }));
                }
                return Err(Box::new(Self::precise_failed_summary(
                    request.generated_at_ms,
                    None,
                    err.to_string(),
                )));
            }
        };

        if !output.status.success() {
            let stderr_detail = String::from_utf8_lossy(&output.stderr).trim().to_owned();
            return Err(Box::new(Self::precise_failed_summary(
                request.generated_at_ms,
                None,
                if stderr_detail.is_empty() {
                    format!(
                        "generator '{}' exited unsuccessfully (version={})",
                        request.tool.display, request.version
                    )
                } else {
                    stderr_detail
                },
            )));
        }

        match Self::write_precise_artifact(
            request.generator_workspace_root,
            &output_dir,
            request
                .output_path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or(request.spec.output_artifact_name),
            &output.stdout,
            request.spec.stdout_artifact_fallback,
        ) {
            Ok(Some(path)) => Ok(path),
            Ok(None) => Err(Box::new(Self::precise_failed_summary(
                request.generated_at_ms,
                None,
                format!(
                    "generator '{}' succeeded but no SCIP artifact was produced",
                    request.tool.display
                ),
            ))),
            Err(detail) => Err(Box::new(Self::precise_failed_summary(
                request.generated_at_ms,
                None,
                detail,
            ))),
        }
    }

    fn run_workspace_python_precise_generation(
        request: WorkspacePythonGenerationRequest<'_>,
    ) -> WorkspacePreciseGenerationSummary {
        let output_path = request.output_dir.join(request.spec.output_artifact_name);
        let result =
            (|| -> Result<
                WorkspacePreciseGenerationSummary,
                Box<WorkspacePreciseGenerationSummary>,
            > {
                let artifact_path =
                    Self::run_precise_generator_command(PreciseGeneratorCommandRequest {
                        workspace: request.workspace,
                        spec: request.spec,
                        tool: request.tool,
                        version: request.version,
                        generator_workspace_root: request.generator_workspace_root,
                        output_path: &output_path,
                        generator_extra_args: request.generator_extra_args,
                        extra_args: &[],
                        generated_at_ms: request.generated_at_ms,
                    })?;
                Self::clear_python_managed_artifacts(
                    request.output_dir,
                    request.spec,
                    Some(&artifact_path),
                )
                .map_err(|detail| {
                    Box::new(Self::precise_failed_summary(
                        request.generated_at_ms,
                        None,
                        detail,
                    ))
                })?;
                Ok(Self::precise_generation_succeeded_summary(
                    request.generated_at_ms,
                    &[artifact_path],
                    format!(
                        "generator={} tool={} version={}",
                        request.spec.generator_id, request.tool.display, request.version
                    ),
                ))
            })();

        match result {
            Ok(summary) => summary,
            Err(summary) => *summary,
        }
    }

    pub(super) fn workspace_precise_generation_needed(
        &self,
        workspace: &AttachedWorkspace,
        spec: &PreciseGeneratorSpec,
        changed_paths: &[String],
        deleted_paths: &[String],
        files: &RepositoryFiles<'_>,
    ) -> bool {
        let mut dirty_paths = changed_paths.iter().chain(deleted_paths).peekable();
        let is_about_paths = dirty_paths.peek().is_some();
        if is_about_paths && !dirty_paths.any(|path| Self::generator_dirty_path_matches(spec, path))
        {
            return false;
        }
        let precise_config = Self::load_workspace_precise_config(&workspace.root);
        if Self::workspace_precise_generator_disabled(&precise_config, spec.generator_id) {
            return false;
        }
        if !Self::workspace_has_precise_generator_work(
            spec,
            &workspace.root,
            files,
            &precise_config,
        ) {
            return false;
        }
        let own = OwnIndex::of(&workspace.root, spec);
        let expected_artifact = Self::precise_generator_expected_output_path(&workspace.root, spec);
        let own = own.filter(|own| expected_artifact == own.path());
        // A workspace can adopt a complete index before anybody asks a navigation question.
        let needs_index = |own: OwnIndex<'_>, ready: bool| {
            if ready {
                own.set_active(self, &workspace.repository_id, true);
            }
            !ready
        };
        // The index tells what it was made from, so this also knows the changes that an earlier run
        // has seen.
        if is_about_paths && let Some(own) = own {
            return needs_index(own, own.is_current(files));
        }
        let generation_matcher = Self::compile_workspace_precise_exclude_matcher(
            &workspace.root,
            &precise_config.generation_excludes,
        );
        if !is_about_paths {
            return match self.scip_cached_workspace_precise_generation(
                &workspace.repository_id,
                spec.generator_id,
            ) {
                None => own.map_or_else(
                    || !expected_artifact.is_file(),
                    |own| needs_index(own, own.is_complete()),
                ),
                Some(summary) => match summary.status {
                    // A tool can be installed, and a repository can become small enough.
                    WorkspacePreciseGenerationStatus::Failed
                    | WorkspacePreciseGenerationStatus::MissingTool
                    | WorkspacePreciseGenerationStatus::Unsupported
                    | WorkspacePreciseGenerationStatus::Timeout => true,
                    WorkspacePreciseGenerationStatus::Succeeded => match own {
                        Some(own) => needs_index(own, own.is_current(files)),
                        None => summary.artifact_path.as_deref().is_some_and(|path| {
                            let path = Path::new(path);
                            let path = if path.is_absolute() {
                                path.to_path_buf()
                            } else {
                                workspace.root.join(path)
                            };
                            !path.is_file()
                        }),
                    },
                    WorkspacePreciseGenerationStatus::Skipped
                    | WorkspacePreciseGenerationStatus::NotConfigured => false,
                },
            };
        }
        changed_paths
            .iter()
            .chain(deleted_paths.iter())
            .filter(|path| {
                !Self::workspace_precise_excludes_path(
                    &workspace.root,
                    Path::new(path.as_str()),
                    generation_matcher.as_ref(),
                    false,
                )
            })
            .any(|path| Self::generator_dirty_path_matches(spec, path))
    }

    pub(super) fn workspace_for_precise_generation(
        &self,
        repository_id: &str,
    ) -> Result<AttachedWorkspace, String> {
        self.runtime_state
            .workspace_registry
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .workspace_by_any_repository_id(repository_id)
            .ok_or_else(|| format!("repository '{repository_id}' is not configured"))
    }

    fn selected_precise_generation_specs(
        &self,
        workspace: &AttachedWorkspace,
        changed_paths: &[String],
        deleted_paths: &[String],
        pending: Option<&BTreeSet<&'static str>>,
    ) -> Vec<PreciseGeneratorSpec> {
        let files = RepositoryFiles::new(&workspace.root);
        Self::precise_generator_specs()
            .into_iter()
            .filter(|spec| {
                if let Some(pending) = pending {
                    if !pending.contains(spec.generator_id) {
                        return false;
                    }
                    if let Some(own) = OwnIndex::of(&workspace.root, spec)
                        && own.needs_restore(self, &workspace.repository_id)
                    {
                        return !own.is_unwanted();
                    }
                }
                self.workspace_precise_generation_needed(
                    workspace,
                    spec,
                    changed_paths,
                    deleted_paths,
                    &files,
                )
            })
            .collect()
    }

    pub(super) fn precise_generation_plan_item(
        workspace: &AttachedWorkspace,
        spec: &PreciseGeneratorSpec,
    ) -> WorkspacePreciseGenerationPlanItem {
        WorkspacePreciseGenerationPlanItem {
            generator_id: spec.generator_id.to_owned(),
            language: Self::precise_generator_language_label(spec).to_owned(),
            tool: spec.tool_name.to_owned(),
            expected_output_path: Self::precise_generator_expected_output_path(
                &workspace.root,
                spec,
            )
            .display()
            .to_string(),
        }
    }

    fn write_precise_artifact(
        root: &Path,
        output_dir: &Path,
        artifact_name: &str,
        stdout: &[u8],
        stdout_artifact_fallback: bool,
    ) -> Result<Option<PathBuf>, String> {
        let expected_path = output_dir.join(artifact_name);
        if expected_path.is_file() {
            return Ok(Some(expected_path));
        }

        let candidate_names = [
            "index.scip",
            artifact_name,
            "output.scip",
            "scip.index.scip",
        ];
        for candidate_name in candidate_names {
            let candidate = [root.join(candidate_name), output_dir.join(candidate_name)]
                .into_iter()
                .find(|path| path.is_file())
                .unwrap_or_else(|| output_dir.join(candidate_name));
            if candidate == expected_path {
                continue;
            }
            if candidate.is_file() {
                match fs::rename(&candidate, &expected_path) {
                    Ok(()) => return Ok(Some(expected_path)),
                    Err(rename_err) => {
                        fs::copy(&candidate, &expected_path).map_err(|copy_err| {
                            format!(
                                "failed to move artifact {} to {}: rename={rename_err}; copy={copy_err}",
                                candidate.display(),
                                expected_path.display()
                            )
                        })?;
                        return Ok(Some(expected_path));
                    }
                }
            }
        }

        if stdout_artifact_fallback && !stdout.is_empty() {
            fs::write(&expected_path, stdout).map_err(|err| {
                format!(
                    "failed to write artifact {}: {err}",
                    expected_path.display()
                )
            })?;
            return Ok(Some(expected_path));
        }

        Ok(None)
    }

    fn precise_failure_class(detail: &str) -> WorkspacePreciseFailureClass {
        let normalized = detail.to_ascii_lowercase();
        if normalized.contains("not installed")
            || normalized.contains("not on path")
            || normalized.contains("no such file")
        {
            return WorkspacePreciseFailureClass::MissingTool;
        }
        if normalized.contains("timed out") {
            return WorkspacePreciseFailureClass::ToolTimeout;
        }
        if normalized.contains("operation not permitted")
            || normalized.contains("permission denied")
            || normalized.contains("failed to create")
            || normalized.contains("failed to prepare")
            || normalized.contains("failed to write")
            || normalized.contains("unable to locate a java runtime")
            || normalized.contains("java_home")
            || normalized.contains("jdk")
            || normalized.contains("jvm")
            || normalized.contains("gradle")
            || normalized.contains("python interpreter")
            || normalized.contains("virtual environment")
            || normalized.contains("virtualenv")
            || normalized.contains(".venv")
            || normalized.contains("venv")
            || normalized.contains("no module named")
            || normalized.contains("pip")
        {
            return WorkspacePreciseFailureClass::ToolEnvFailure;
        }
        if normalized.contains("panic")
            || normalized.contains("invariant violation")
            || normalized.contains("stack trace")
        {
            return WorkspacePreciseFailureClass::ToolPanic;
        }
        if normalized.contains("no scip artifact was produced")
            || normalized.contains("invalid input")
            || normalized.contains("protobuf")
        {
            return WorkspacePreciseFailureClass::ToolInvalidOutput;
        }
        WorkspacePreciseFailureClass::ToolFailed
    }

    fn precise_recommended_action(
        failure_class: WorkspacePreciseFailureClass,
    ) -> WorkspaceRecommendedAction {
        match failure_class {
            WorkspacePreciseFailureClass::MissingTool => WorkspaceRecommendedAction::InstallTool,
            WorkspacePreciseFailureClass::ToolEnvFailure => {
                WorkspaceRecommendedAction::CheckEnvironment
            }
            WorkspacePreciseFailureClass::ToolPanic => {
                WorkspaceRecommendedAction::UpstreamToolFailure
            }
            WorkspacePreciseFailureClass::ToolTimeout => WorkspaceRecommendedAction::RerunIndex,
            WorkspacePreciseFailureClass::ToolInvalidOutput
            | WorkspacePreciseFailureClass::ToolFailed => {
                WorkspaceRecommendedAction::UseHeuristicMode
            }
        }
    }

    pub(super) fn precise_failed_summary(
        generated_at_ms: u64,
        artifact_path: Option<String>,
        detail: String,
    ) -> WorkspacePreciseGenerationSummary {
        let failure_class = Self::precise_failure_class(&detail);
        WorkspacePreciseGenerationSummary {
            status: WorkspacePreciseGenerationStatus::Failed,
            generated_at_ms,
            duration_ms: None,
            artifact_path,
            artifact_count: None,
            artifact_bytes: None,
            artifact_sample_paths: Vec::new(),
            failure_class: Some(failure_class),
            recommended_action: Some(Self::precise_recommended_action(failure_class)),
            detail: Some(detail),
        }
    }

    fn apply_generator_environment(
        command: &mut Command,
        workspace: &AttachedWorkspace,
        spec: &PreciseGeneratorSpec,
    ) {
        if spec.language != SymbolLanguage::Go {
            return;
        }

        let go_root = workspace.root.join(".frigg").join("go");
        let gocache = go_root.join("build-cache");
        let gomodcache = go_root.join("mod-cache");
        let _ = fs::create_dir_all(&gocache);
        let _ = fs::create_dir_all(&gomodcache);
        command.env("GOCACHE", &gocache);
        command.env("GOMODCACHE", &gomodcache);
        command.env("GOPATH", &go_root);
    }

    fn maybe_patch_repo_local_scip_php_vendor_dir(
        workspace_root: &Path,
        spec: &PreciseGeneratorSpec,
        tool: &ResolvedPreciseGeneratorTool,
    ) -> Result<(), String> {
        if spec.language != SymbolLanguage::Php || !tool.display.contains("vendor/bin/scip-php") {
            return Ok(());
        }

        let composer_path =
            workspace_root.join("vendor/davidrjenni/scip-php/src/Composer/Composer.php");
        let source = match fs::read_to_string(&composer_path) {
            Ok(source) => source,
            Err(_) => return Ok(()),
        };
        if source.contains("https://github.com/davidrjenni/scip-php/issues/235") {
            return Ok(());
        }

        let broken = r#"        $scipPhpVendorDir = self::join(__DIR__, '..', '..', 'vendor');
        if (realpath($scipPhpVendorDir) === false) {
            throw new RuntimeException("Invalid scip-php vendor directory: {$scipPhpVendorDir}.");
        }
        $this->scipPhpVendorDir = realpath($scipPhpVendorDir);"#;
        let fixed = r#"        $scipPhpVendorDir = self::join(__DIR__, '..', '..', 'vendor');
        if (realpath($scipPhpVendorDir) === false) {
            // FRIGG workaround for davidrjenni/scip-php v0.0.2 vendor resolution. See https://github.com/davidrjenni/scip-php/issues/235
            $scipPhpVendorDir = self::join($projectRoot, 'vendor');
        }
        if (realpath($scipPhpVendorDir) === false) {
            throw new RuntimeException("Invalid scip-php vendor directory: {$scipPhpVendorDir}.");
        }
        $this->scipPhpVendorDir = realpath($scipPhpVendorDir);"#;

        if !source.contains(broken) {
            return Ok(());
        }

        let patched = source.replacen(broken, fixed, 1);
        fs::write(&composer_path, patched).map_err(|err| {
            format!(
                "failed to patch repo-local scip-php vendor workaround at {}: {err}",
                composer_path.display()
            )
        })
    }

    /// Runs one generator. `threads` limits the generators that are part of Frigg; external tools
    /// decide for themselves. What has `begun` is not done again.
    pub(super) fn run_workspace_precise_generation(
        &self,
        workspace: &AttachedWorkspace,
        spec: &PreciseGeneratorSpec,
        threads: usize,
        begun: Option<BegunGeneration>,
        restore: Option<OwnIndex<'_>>,
    ) -> WorkspacePreciseGenerationSummary {
        let started_at = Instant::now();
        let generated_at_ms = Self::scip_now_unix_ms();
        let finish =
            |mut summary: WorkspacePreciseGenerationSummary| -> WorkspacePreciseGenerationSummary {
                let duration_ms = started_at.elapsed().as_millis() as u64;
                let duration_ms = *summary.duration_ms.get_or_insert(duration_ms);
                match summary.status {
                    WorkspacePreciseGenerationStatus::Succeeded => {
                        tracing::info!(
                            repository_id = %workspace.repository_id,
                            root = %workspace.root.display(),
                            generator = spec.generator_id,
                            status = ?summary.status,
                            artifact_path = summary.artifact_path.as_deref().unwrap_or(""),
                            artifact_count = summary.artifact_count.unwrap_or(1),
                            duration_ms,
                            detail = summary.detail.as_deref().unwrap_or(""),
                            "workspace precise generator completed"
                        );
                    }
                    WorkspacePreciseGenerationStatus::NotConfigured
                    | WorkspacePreciseGenerationStatus::Unsupported => {
                        tracing::info!(
                            repository_id = %workspace.repository_id,
                            root = %workspace.root.display(),
                            generator = spec.generator_id,
                            status = ?summary.status,
                            duration_ms,
                            detail = summary.detail.as_deref().unwrap_or(""),
                            "workspace precise generator skipped"
                        );
                    }
                    _ => {
                        warn!(
                            repository_id = %workspace.repository_id,
                            root = %workspace.root.display(),
                            generator = spec.generator_id,
                            status = ?summary.status,
                            artifact_path = summary.artifact_path.as_deref().unwrap_or(""),
                            failure_class = ?summary.failure_class,
                            recommended_action = ?summary.recommended_action,
                            duration_ms,
                            detail = summary.detail.as_deref().unwrap_or(""),
                            "workspace precise generator failed"
                        );
                    }
                }
                summary
            };
        let looked_up = match begun {
            Some(BegunGeneration::Finished(summary)) => return finish(summary),
            Some(BegunGeneration::LookedUp(found)) => Some(found),
            None => None,
        };
        let own = OwnIndex::of(&workspace.root, spec);
        let precise_config = Self::load_workspace_precise_config(&workspace.root);
        let files = RepositoryFiles::new(&workspace.root);
        let skip = if Self::workspace_precise_generator_disabled(&precise_config, spec.generator_id)
        {
            Some("disabled_by_workspace_precise_config")
        } else if restore.is_some_and(|own| own.has_rival(&precise_config)) {
            Some("covered_by_another_index")
        } else if looked_up.is_none()
            && !Self::workspace_has_precise_generator_work(
                spec,
                &workspace.root,
                &files,
                &precise_config,
            )
        {
            Some("missing_language_markers")
        } else {
            None
        };
        if let Some(reason) = skip {
            if let Some(own) = restore {
                own.set_active(self, &workspace.repository_id, false);
            }
            return finish(WorkspacePreciseGenerationSummary {
                status: WorkspacePreciseGenerationStatus::NotConfigured,
                generated_at_ms,
                duration_ms: None,
                artifact_path: None,
                artifact_count: None,
                artifact_bytes: None,
                artifact_sample_paths: Vec::new(),
                failure_class: None,
                recommended_action: None,
                detail: Some(reason.to_owned()),
            });
        }

        // Recovery still checks the memory limit, but never looks for a different tool.
        let found = looked_up.unwrap_or_else(|| match restore {
            Some(own) => Self::probe_own_generator(own, &files),
            None => Self::probe_precise_generator_tool(&workspace.root, spec),
        });
        if let Some(own) = &own {
            let is_left_out = matches!(found, Err(PreciseToolProbeError::TooLarge(_)));
            self.note_whether_left_out(&workspace.repository_id, own, is_left_out);
        }
        let (tool, version) = match found {
            Ok((tool, version)) => (tool, version),
            Err(PreciseToolProbeError::TooLarge(reason)) => {
                if let Some(Err(error)) = own.map(|own| own.remove()) {
                    warn!(%error, "failed to remove the index of a repository that is too large");
                }
                return finish(WorkspacePreciseGenerationSummary {
                    status: WorkspacePreciseGenerationStatus::Unsupported,
                    generated_at_ms,
                    duration_ms: None,
                    artifact_path: None,
                    artifact_count: None,
                    artifact_bytes: None,
                    artifact_sample_paths: Vec::new(),
                    failure_class: None,
                    recommended_action: Some(WorkspaceRecommendedAction::UseHeuristicMode),
                    detail: Some(reason),
                });
            }
            Err(PreciseToolProbeError::MissingTool) => {
                let tool_candidates =
                    Self::precise_generator_tool_candidates(&workspace.root, spec);
                return finish(WorkspacePreciseGenerationSummary {
                    status: WorkspacePreciseGenerationStatus::MissingTool,
                    generated_at_ms,
                    duration_ms: None,
                    artifact_path: None,
                    artifact_count: None,
                    artifact_bytes: None,
                    artifact_sample_paths: Vec::new(),
                    failure_class: Some(WorkspacePreciseFailureClass::MissingTool),
                    recommended_action: Some(WorkspaceRecommendedAction::InstallTool),
                    detail: Some(format!(
                        "precise generator tool '{}' is not installed",
                        tool_candidates.join(" or ")
                    )),
                });
            }
            Err(PreciseToolProbeError::Failed(error)) => {
                return finish(Self::precise_failed_summary(generated_at_ms, None, error));
            }
        };
        self.end_precise_tool_lookup(&workspace.repository_id);

        if tool.command == OWN_TOOL
            && let Some(own) = own
        {
            let repository_id = &workspace.repository_id;
            return finish(self.run_own_index(repository_id, &own, generated_at_ms, threads));
        }

        let output_dir = workspace.root.join(".frigg").join("scip");
        if let Err(err) = fs::create_dir_all(&output_dir) {
            return finish(Self::precise_failed_summary(
                generated_at_ms,
                None,
                format!(
                    "failed to prepare SCIP artifact directory {}: {err}",
                    output_dir.display()
                ),
            ));
        }

        if let Err(detail) =
            Self::maybe_patch_repo_local_scip_php_vendor_dir(&workspace.root, spec, &tool)
        {
            return finish(Self::precise_failed_summary(generated_at_ms, None, detail));
        }

        let generation_matcher = Self::compile_workspace_precise_exclude_matcher(
            &workspace.root,
            &precise_config.generation_excludes,
        );
        let filtered_generation_root = match generation_matcher.as_ref() {
            Some(matcher) => match Self::create_precise_generation_workspace(
                &workspace.root,
                matcher,
                spec.generator_id,
            ) {
                Ok(path) => Some(path),
                Err(detail) => {
                    return finish(Self::precise_failed_summary(generated_at_ms, None, detail));
                }
            },
            None => None,
        };
        let generator_workspace_root = filtered_generation_root
            .as_deref()
            .unwrap_or(&workspace.root)
            .to_path_buf();
        let generator_extra_args =
            Self::workspace_precise_generator_extra_args(&precise_config, spec.generator_id);
        tracing::info!(
            repository_id = %workspace.repository_id,
            root = %workspace.root.display(),
            generator = spec.generator_id,
            tool = %tool.display,
            workspace_root = %generator_workspace_root.display(),
            filtered_generation_root = filtered_generation_root.is_some(),
            version = %version,
            "workspace precise generator started"
        );

        let generation_result = (|| {
            if spec.language == SymbolLanguage::Python {
                return Self::run_workspace_python_precise_generation(
                    WorkspacePythonGenerationRequest {
                        workspace,
                        spec,
                        tool: &tool,
                        version: &version,
                        generator_workspace_root: &generator_workspace_root,
                        output_dir: &output_dir,
                        generator_extra_args: &generator_extra_args,
                        generated_at_ms,
                    },
                );
            }

            let output_path = output_dir.join(spec.output_artifact_name);
            match Self::run_precise_generator_command(PreciseGeneratorCommandRequest {
                workspace,
                spec,
                tool: &tool,
                version: &version,
                generator_workspace_root: &generator_workspace_root,
                output_path: &output_path,
                generator_extra_args: &generator_extra_args,
                extra_args: &[],
                generated_at_ms,
            }) {
                Ok(artifact_path) => Self::precise_generation_succeeded_summary(
                    generated_at_ms,
                    &[artifact_path],
                    format!(
                        "generator={} tool={} version={version}",
                        spec.generator_id, tool.display
                    ),
                ),
                Err(summary) => *summary,
            }
        })();

        if let Some(filtered_generation_root) = filtered_generation_root
            && let Err(error) = fs::remove_dir_all(&filtered_generation_root)
        {
            warn!(
                path = %filtered_generation_root.display(),
                error = %error,
                "failed to clean filtered precise generation workspace"
            );
        }

        finish(generation_result)
    }

    /// Brings the stored projections in line with the SCIP files that a generator just wrote.
    ///
    /// A failure leaves the previous rows, which the next index run replaces.
    pub(super) fn refresh_projections_for_generated_scip(&self, workspace: &AttachedWorkspace) {
        match crate::indexer::refresh_projections_after_scip_change(
            &workspace.runtime_repository_id,
            &workspace.root,
            &workspace.db_path,
        ) {
            Ok(true) => {
                self.runtime_state
                    .searcher_projection_store_service
                    .invalidate_repository(&workspace.repository_id);
            }
            Ok(false) => {}
            Err(err) => warn!(
                repository_id = %workspace.repository_id,
                root = %workspace.root.display(),
                error = %err,
                "failed to refresh retrieval projections after precise generation"
            ),
        }
    }

    /// From here on `workspace` can promise precise data.
    fn end_precise_tool_lookup(&self, repository_id: &str) {
        self.runtime_state
            .runtime_task_registry
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .set_active_phase(
                crate::mcp::types::RuntimeTaskKind::PreciseGenerate,
                repository_id,
                "precise_generation",
            );
    }

    #[cfg(test)]
    pub(in crate::mcp::server) fn take_pending_precise_dirty_paths(
        &self,
        repository_id: &str,
    ) -> Option<(Vec<String>, Vec<String>)> {
        let mut pending = self
            .runtime_state
            .precise_generation_pending_dirty_paths
            .write()
            .expect("precise generation pending dirty paths poisoned");
        let request = pending.remove(repository_id)?;
        Some((
            request.changed.into_iter().collect(),
            request.deleted.into_iter().collect(),
        ))
    }

    pub(in crate::mcp::server) fn record_pending_precise_dirty_paths_locked(
        pending: &mut BTreeMap<String, PendingPreciseGeneration>,
        repository_id: &str,
        changed_paths: &[String],
        deleted_paths: &[String],
        generators: &[&'static str],
    ) {
        let entry = pending.entry(repository_id.to_owned()).or_default();
        entry.changed.extend(changed_paths.iter().cloned());
        entry.deleted.extend(deleted_paths.iter().cloned());
        entry.generators.extend(generators);
    }

    fn repository_has_active_precise_generation_consumer(
        &self,
        workspace: &AttachedWorkspace,
    ) -> bool {
        let active_sessions = self
            .runtime_state
            .workspace_registry
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .active_session_count(&workspace.repository_id)
            > 0;
        active_sessions || self.repository_has_active_watch_lease(&workspace.repository_id)
    }

    pub(in crate::mcp::server) fn maybe_spawn_workspace_precise_generation(
        &self,
        workspace: &AttachedWorkspace,
        changed_paths: &[String],
        deleted_paths: &[String],
    ) -> WorkspacePreciseGenerationAction {
        let selected =
            self.selected_precise_generation_specs(workspace, changed_paths, deleted_paths, None);
        if selected.is_empty() {
            tracing::info!(
                repository_id = %workspace.repository_id,
                root = %workspace.root.display(),
                changed_paths = changed_paths.len(),
                deleted_paths = deleted_paths.len(),
                "workspace precise generation skipped because no generators need refresh"
            );
            return WorkspacePreciseGenerationAction::SkippedNoWork;
        }
        self.spawn_workspace_precise_generation(
            workspace,
            selected,
            RepeatFailed::Yes,
            changed_paths,
            deleted_paths,
        )
    }

    pub(super) fn spawn_workspace_precise_generation(
        &self,
        workspace: &AttachedWorkspace,
        mut selected_generators: Vec<PreciseGeneratorSpec>,
        repeat_failed: RepeatFailed,
        changed_paths: &[String],
        deleted_paths: &[String],
    ) -> WorkspacePreciseGenerationAction {
        let server = self.for_background_work();
        let workspace = workspace.clone();
        let changed_paths = changed_paths.to_vec();
        let deleted_paths = deleted_paths.to_vec();
        let selected_generator_ids;
        let task_guard = {
            let mut pending = self
                .runtime_state
                .precise_generation_pending_dirty_paths
                .write()
                .expect("precise generation pending dirty paths poisoned");
            // A run can fail after the caller looked. It only ends under this lock, and says before
            // that it failed.
            if repeat_failed == RepeatFailed::No {
                selected_generators.retain(|spec| {
                    !self.has_failed_precise_generation(&workspace.repository_id, spec)
                });
                if selected_generators.is_empty() {
                    return WorkspacePreciseGenerationAction::SkippedNoWork;
                }
            }
            selected_generator_ids = selected_generators
                .iter()
                .map(|spec| spec.generator_id)
                .collect::<Vec<_>>();
            match RuntimeTaskGuard::try_start_if_no_active_for_any_repository(
                Arc::clone(&self.runtime_state.runtime_task_registry),
                &[crate::mcp::types::RuntimeTaskKind::PreciseGenerate],
                &[workspace.repository_id.as_str()],
                crate::mcp::types::RuntimeTaskKind::PreciseGenerate,
                workspace.repository_id.clone(),
                PRECISE_TOOL_LOOKUP_PHASE,
                Some(format!(
                    "changed_paths={} deleted_paths={}",
                    changed_paths.len(),
                    deleted_paths.len()
                )),
            ) {
                Ok(task_guard) => task_guard,
                Err(active_tasks) => {
                    tracing::info!(
                        repository_id = %workspace.repository_id,
                        root = %workspace.root.display(),
                        changed_paths = changed_paths.len(),
                        deleted_paths = deleted_paths.len(),
                        generators = %selected_generator_ids.join(","),
                        active_tasks = active_tasks.len(),
                        "workspace precise generation skipped because a generation task is already active"
                    );
                    Self::record_pending_precise_dirty_paths_locked(
                        &mut pending,
                        &workspace.repository_id,
                        &changed_paths,
                        &deleted_paths,
                        &selected_generator_ids,
                    );
                    return WorkspacePreciseGenerationAction::SkippedActiveTask;
                }
            }
        };
        tracing::info!(
            repository_id = %workspace.repository_id,
            root = %workspace.root.display(),
            changed_paths = changed_paths.len(),
            deleted_paths = deleted_paths.len(),
            generators = %selected_generator_ids.join(","),
            "workspace precise generation started"
        );
        let spawn_task_id = task_guard.task_id().to_owned();
        let spawn_repository_id = workspace.repository_id.clone();
        let task_guard_slot = Arc::new(Mutex::new(Some(task_guard)));
        let task_guard_slot_for_thread = Arc::clone(&task_guard_slot);
        let spawn_result = spawn_precise_generation_thread(
            format!("frigg-precise-generate-{}", workspace.repository_id),
            workspace.root.clone(),
            move || {
                let mut task_guard = {
                    let mut slot = task_guard_slot_for_thread
                        .lock()
                        .expect("precise generation task guard slot poisoned");
                    slot.take()
                        .expect("precise generation worker should own its task guard")
                };
                let mut succeeded = 0usize;
                let mut failed = Vec::new();
                // The other half is for the requests that come in meanwhile.
                let processors = std::thread::available_parallelism().map_or(1, usize::from);
                let threads = processors.div_ceil(2);
                for spec in selected_generators {
                    let restore = OwnIndex::of(&workspace.root, &spec)
                        .filter(|own| own.needs_restore(&server, &workspace.repository_id));
                    let summary = server.run_workspace_precise_generation(
                        &workspace, &spec, threads, None, restore,
                    );
                    match summary.status {
                        WorkspacePreciseGenerationStatus::Succeeded => succeeded += 1,
                        _ => failed.push((spec.generator_id, restore.is_some())),
                    }
                    server.scip_cache_workspace_precise_generation(
                        &workspace.repository_id,
                        spec.generator_id,
                        summary,
                    );
                }
                if succeeded > 0 {
                    server.refresh_projections_for_generated_scip(&workspace);
                }
                server.invalidate_repository_navigation_caches(&workspace.repository_id);
                server.forget_whether_own_indexes_are_current(&workspace.repository_id);
                let detail = Some(format!(
                    "generators={} succeeded={} failed={}",
                    succeeded + failed.len(),
                    succeeded,
                    failed.len()
                ));
                tracing::info!(
                    repository_id = %workspace.repository_id,
                    root = %workspace.root.display(),
                    generators = succeeded + failed.len(),
                    succeeded,
                    failed = failed.len(),
                    "workspace precise generation finished"
                );
                let pending_after_finish = {
                    let mut pending = server
                        .runtime_state
                        .precise_generation_pending_dirty_paths
                        .write()
                        .expect("precise generation pending dirty paths poisoned");
                    task_guard.finish(
                        if failed.is_empty() {
                            crate::mcp::types::RuntimeTaskStatus::Succeeded
                        } else {
                            crate::mcp::types::RuntimeTaskStatus::Failed
                        },
                        detail,
                    );
                    pending.remove(&workspace.repository_id)
                };
                if let Some(mut request) = pending_after_finish {
                    let pending_changed = request.changed.into_iter().collect::<Vec<_>>();
                    let pending_deleted = request.deleted.into_iter().collect::<Vec<_>>();
                    if server.repository_has_active_precise_generation_consumer(&workspace) {
                        // One of these files may be new, and only a watcher reports new files.
                        if !pending_changed.is_empty()
                            || !server.repository_has_active_watch_lease(&workspace.repository_id)
                        {
                            forget_file_checks(&workspace.root);
                        }
                        // A request is no reason to fail again. Nor may a second notification
                        // turn a failed restore into a fresh search for external tools.
                        let edited = !pending_changed.is_empty() || !pending_deleted.is_empty();
                        for (generator, restoring) in failed {
                            if restoring || !edited {
                                request.generators.remove(generator);
                            }
                        }
                        let selected = server.selected_precise_generation_specs(
                            &workspace,
                            &pending_changed,
                            &pending_deleted,
                            Some(&request.generators),
                        );
                        if !selected.is_empty() {
                            server.spawn_workspace_precise_generation(
                                &workspace,
                                selected,
                                RepeatFailed::Yes,
                                &pending_changed,
                                &pending_deleted,
                            );
                            return;
                        }
                    } else {
                        tracing::info!(
                            repository_id = %workspace.repository_id,
                            root = %workspace.root.display(),
                            changed_paths = pending_changed.len(),
                            deleted_paths = pending_deleted.len(),
                            "workspace precise generation dropped pending replay because the repository is no longer adopted"
                        );
                    }
                }
                // What is new is loaded before someone asks. Not earlier, because no other task starts
                // as long as this one is active. Without an earlier version nobody asks, or the
                // repository gave its caches back. A call that is running loads it itself, and both at
                // once take longer.
                let uses = &server.runtime_state.repository_uses;
                let is_awaited = uses.has_running_call(&workspace.repository_id);
                let is_in_use = || {
                    let cache = server.cache_state.precise_graph_cache.write();
                    let mut cache = cache.unwrap_or_else(|poisoned| poisoned.into_inner());
                    cache.get(workspace.repository_id.as_str()).is_some()
                };
                if !is_awaited && is_in_use() {
                    with_listed_files(&workspace.root, None, || {
                        server.maybe_spawn_precise_prewarm(&workspace);
                    });
                }
            },
        );
        if let Err(err) = spawn_result {
            let detail = format!("failed to spawn precise generation thread: {err}");
            let task_guard = {
                let mut slot = task_guard_slot
                    .lock()
                    .expect("precise generation task guard slot poisoned");
                slot.take()
            };
            if let Some(mut task_guard) = task_guard {
                task_guard.finish(
                    crate::mcp::types::RuntimeTaskStatus::Failed,
                    Some(detail.clone()),
                );
            } else {
                self.runtime_state
                    .runtime_task_registry
                    .write()
                    .expect("runtime task registry poisoned")
                    .update_task_detail(&spawn_task_id, Some(detail.clone()));
            }
            {
                let mut pending = self
                    .runtime_state
                    .precise_generation_pending_dirty_paths
                    .write()
                    .expect("precise generation pending dirty paths poisoned");
                Self::record_pending_precise_dirty_paths_locked(
                    &mut pending,
                    &spawn_repository_id,
                    &changed_paths,
                    &deleted_paths,
                    &selected_generator_ids,
                );
            }
            tracing::warn!(
                repository_id = spawn_repository_id,
                error = %err,
                changed_paths = changed_paths.len(),
                deleted_paths = deleted_paths.len(),
                "failed to spawn precise generation thread; dirty paths re-queued as pending"
            );
            return WorkspacePreciseGenerationAction::Failed;
        }

        WorkspacePreciseGenerationAction::Triggered
    }
}

/// `f` lists the files of `root` once. Own indexes look at the size and date of every file in the list
/// again whenever they compare, so only a new file can be missing.
fn spawn_precise_generation_thread<F>(
    name: String,
    root: PathBuf,
    f: F,
) -> std::io::Result<std::thread::JoinHandle<()>>
where
    F: FnOnce() + Send + 'static,
{
    #[cfg(test)]
    if PRECISE_GENERATION_FORCE_THREAD_SPAWN_FAILURE
        .swap(false, std::sync::atomic::Ordering::SeqCst)
    {
        return Err(std::io::Error::other(
            "forced precise generation thread spawn failure",
        ));
    }

    std::thread::Builder::new()
        .name(name)
        .spawn(move || with_listed_files(&root, None, f))
}
