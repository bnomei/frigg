//! State that all clients without a session share.
//!
//! Since MCP `2026-07-28` every HTTP request stands alone, and nothing in it says reliably which
//! client sent it. So match ids, continuations and close keys carry their own content and a
//! checksum that only this server can compute, instead of naming something stored per client. No
//! client can push out or guess what another one got, and memory follows the open repositories and
//! their files, not the number of requests.

use super::workspace::WorkspaceResolutionGuard;
use super::*;
use crate::graph::{Interner, TableFull};
use crate::indexer::StableSymbolId;
use crate::mcp::server_cache::{
    ContinuationBinding, ResultHandleMatchAnchor, ResultHandleSourceRevision,
    ResultHandleSourceSnapshot,
};
use crate::mcp::types::{
    ContinuationValidationError, OpenRepositorySummary, PUBLIC_TOOL_NAMES, WorkspaceClosing,
    WorkspaceClosingState,
};
use crate::watch::DirectoryIdentity;
use base64::Engine;
use base64::prelude::BASE64_URL_SAFE_NO_PAD;
use std::fmt;
use std::sync::{MutexGuard, atomic::AtomicBool};

/// A repository with fewer files in its handles is not searched for deleted ones.
const MIN_FILES_BEFORE_SWEEP: usize = 1024;
const CONTINUATION_PREFIX: &str = "continuation-";
/// How many open repositories an answer or an error lists. Nobody has to close any, so there can be
/// hundreds.
const MAX_LISTED_REPOSITORIES: usize = 10;

type Checksum = [u8; 6];

pub(super) struct SessionlessState {
    /// Random per server start, so nothing that an earlier server issued is valid.
    key: [u8; 32],
    issued_handles: AtomicU64,
    /// Last number given to a repository, a revision or an opening. None is ever used twice.
    numbers: AtomicU64,
    open: Mutex<BTreeMap<String, Opened>>,
    /// Whether a client has opened a repository by path. From then on, a call that names none must
    /// not get the working directory instead of a repository that was closed.
    opened_by_path: AtomicBool,
}

struct Opened {
    repository: Arc<OpenRepository>,
    kept_open_by: KeptOpenBy,
}

enum KeptOpenBy {
    /// Named with `--workspace-root`.
    Config,
    WorkingDirectory,
    /// Numbers of the openings that no client has closed yet.
    Clients(BTreeSet<u64>),
}

/// An open repository. Each call that uses it holds a clone, and the last one to end after it was
/// closed frees everything here.
struct OpenRepository {
    workspace: AttachedWorkspace,
    root: Option<DirectoryIdentity>,
    number: u64,
    /// Changes when files may have changed, which ends all continuations.
    revision: AtomicU64,
    files: Mutex<HandleFiles>,
    /// Holds the watcher the way the session of a client does, until the repository is unused. Nobody
    /// has to close it, so it would otherwise be watched until the server stops.
    watching: Mutex<Option<FriggMcpSessionState>>,
    /// Keeps `workspace` in the registry, also while nothing holds the watcher.
    _registered: Option<WorkspaceResolutionGuard>,
}

/// Files that appeared in results. They are there as long as the repository is in use, which can be
/// weeks. Small allocations of that age keep the freed memory around them from the system, so all
/// paths share one and each file has at most one more.
#[derive(Default)]
struct HandleFiles {
    paths: Interner,
    /// The file of each path, in the order of their numbers.
    files: Vec<HandleFile>,
    issued_numbers: u64,
    sweep_at: usize,
}

/// The last revision of a file that a result showed, with the symbols results named in it.
struct HandleFile {
    /// What match ids call the file. No other file ever gets the same one.
    number: u64,
    revision: ResultHandleSourceRevision,
    /// Match ids name a symbol by its place here, starting at 1.
    symbols: Vec<HandleSymbol>,
}

#[derive(PartialEq, Eq)]
enum HandleSymbol {
    Indexed(StableSymbolId),
    /// One that only a SCIP file knows.
    Named(Box<str>),
}

impl From<&str> for HandleSymbol {
    fn from(id: &str) -> Self {
        StableSymbolId::parse(id).map_or_else(|| Self::Named(id.into()), Self::Indexed)
    }
}

impl fmt::Display for HandleSymbol {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Indexed(id) => id.fmt(formatter),
            Self::Named(id) => id.fmt(formatter),
        }
    }
}

impl HandleFiles {
    /// Ends all match ids. The numbers go on, because the checksum of a match id does not cover the
    /// path: an old one would name another file with the same text.
    fn forget_all(&mut self) {
        *self = Self {
            issued_numbers: self.issued_numbers,
            ..Self::default()
        };
    }

    fn forget_deleted(&mut self, root: &Path) {
        let mut paths = Interner::default();
        let mut position = 0;
        self.files.retain(|_| {
            let path = self.paths.get(position);
            position += 1;
            root.join(path).is_file() && paths.intern(path).is_ok()
        });
        paths.shrink_to_fit();
        self.paths = paths;
        self.files.shrink_to_fit();
        self.sweep_at = (2 * self.files.len()).max(MIN_FILES_BEFORE_SWEEP);
    }

    /// Returns the numbers of the file and the symbol of `anchor`.
    fn numbers_of(
        &mut self,
        root: &Path,
        anchor: &ResultHandleMatchAnchor,
    ) -> Result<(u64, u64), TableFull> {
        let position = if let Some(position) = self.paths.find(&anchor.path) {
            position
        } else {
            if self.files.len() >= self.sweep_at.max(MIN_FILES_BEFORE_SWEEP) {
                self.forget_deleted(root);
            }
            let position = self.paths.intern(&anchor.path)?;
            self.issued_numbers += 1;
            self.files.push(HandleFile {
                number: self.issued_numbers,
                revision: anchor.revision,
                symbols: Vec::new(),
            });
            position
        };
        let file = &mut self.files[position as usize];
        if file.revision != anchor.revision {
            file.revision = anchor.revision;
            file.symbols = Vec::new();
        }
        let symbol = anchor.stable_symbol_id.as_deref().map_or(0, |id| {
            let id = HandleSymbol::from(id);
            let known = file.symbols.iter().position(|symbol| *symbol == id);
            known.unwrap_or_else(|| {
                file.symbols.push(id);
                file.symbols.len() - 1
            }) + 1
        });
        Ok((file.number, symbol as u64))
    }

    /// Returns the path and the file with this number.
    fn numbered(&self, number: u64) -> Option<(&str, &HandleFile)> {
        let position = self.files.binary_search_by_key(&number, |file| file.number);
        let position = position.ok()?;
        Some((self.paths.get(position as u32), &self.files[position]))
    }
}

/// One request without a session.
pub(super) struct SessionlessCall {
    state: Arc<SessionlessState>,
    used: Mutex<BTreeMap<String, UsedRepository>>,
}

struct UsedRepository {
    repository: Arc<OpenRepository>,
    /// Revision when this call began to use the repository.
    revision: u64,
}

/// An opening whose key the client has not got yet. Without the key nobody could close it.
struct UnconfirmedOpening {
    state: Arc<SessionlessState>,
    repository: u64,
    opening: Option<u64>,
}

impl UnconfirmedOpening {
    fn confirm(mut self, scope: &str) -> Option<String> {
        let opening = self.opening.take()?;
        Some(self.state.close_key(scope, self.repository, opening))
    }
}

impl Drop for UnconfirmedOpening {
    fn drop(&mut self) {
        if let Some(opening) = self.opening {
            self.state.close(self.repository, opening);
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Joins `numbers` and `rest`. A number takes one byte per seven bits, and most are small.
fn encode_token(numbers: &[u64], rest: &[u8]) -> String {
    let mut bytes = Vec::with_capacity(32);
    for number in numbers {
        let mut number = *number;
        while number >= 0x80 {
            bytes.push(number as u8 | 0x80);
            number >>= 7;
        }
        bytes.push(number as u8);
    }
    bytes.extend(rest);
    BASE64_URL_SAFE_NO_PAD.encode(bytes)
}

fn decode_token<const N: usize>(token: &str) -> Option<([u64; N], Vec<u8>)> {
    let mut bytes = BASE64_URL_SAFE_NO_PAD.decode(token).ok()?.into_iter();
    let mut numbers = [0; N];
    for number in &mut numbers {
        for shift in (0..).step_by(7) {
            let byte = bytes.next()?;
            *number |= u64::from(byte & 0x7f).checked_shl(shift)?;
            if byte < 0x80 {
                break;
            }
        }
    }
    Some((numbers, bytes.collect()))
}

fn number_bytes(numbers: &[u64]) -> Vec<u8> {
    numbers
        .iter()
        .flat_map(|number| number.to_le_bytes())
        .collect()
}

impl SessionlessState {
    pub(super) fn new(startup_workspaces: Vec<AttachedWorkspace>) -> Self {
        let mut seed = blake3::Hasher::new();
        for _ in 0..4 {
            seed.update(Uuid::now_v7().as_bytes());
        }
        let state = Self {
            key: *seed.finalize().as_bytes(),
            issued_handles: AtomicU64::new(0),
            numbers: AtomicU64::new(0),
            open: Mutex::default(),
            opened_by_path: AtomicBool::new(false),
        };
        for workspace in startup_workspaces {
            state.open(workspace, None, KeptOpenBy::Config);
        }
        state
    }

    pub(super) fn next_number(&self) -> u64 {
        self.numbers.fetch_add(1, Ordering::Relaxed) + 1
    }

    fn next_result_handle(&self) -> String {
        let number = self.issued_handles.fetch_add(1, Ordering::Relaxed) + 1;
        format!("result-{number:06}")
    }

    fn checksum<'a>(&self, parts: impl IntoIterator<Item = &'a [u8]>) -> Checksum {
        let mut hasher = blake3::Hasher::new_keyed(&self.key);
        for part in parts {
            hasher.update(&part.len().to_le_bytes());
            hasher.update(part);
        }
        let mut checksum = Checksum::default();
        hasher.finalize_xof().fill(&mut checksum);
        checksum
    }

    /// Returns the key that takes back one opening. `scope` is the session it belongs to.
    pub(super) fn close_key(&self, scope: &str, repository: u64, opening: u64) -> String {
        let numbers = [repository, opening];
        let checksum = self.checksum([
            b"close".as_slice(),
            scope.as_bytes(),
            &number_bytes(&numbers),
        ]);
        encode_token(&numbers, &checksum)
    }

    /// Returns the repository and the opening of a key that this server issued for `scope`.
    pub(super) fn opening_of_key(&self, scope: &str, close_key: &str) -> Option<(u64, u64)> {
        let ([repository, opening], _) = decode_token(close_key)?;
        (self.close_key(scope, repository, opening) == close_key).then_some((repository, opening))
    }

    /// Lists the open repositories and drops those whose directory is gone.
    fn repositories(&self) -> Vec<Arc<OpenRepository>> {
        // Dropping a repository takes other locks, so it waits until this one is free.
        let mut gone = Vec::new();
        let mut open = lock(&self.open);
        open.retain(|_, opened| {
            let workspace = &opened.repository.workspace;
            if DirectoryIdentity::of(&workspace.root) == opened.repository.root {
                return true;
            }
            gone.push(Arc::clone(&opened.repository));
            let is_configured = matches!(opened.kept_open_by, KeptOpenBy::Config);
            if is_configured {
                opened.repository = Arc::new(self.repository(workspace.clone(), None));
            }
            is_configured
        });
        let repositories = open
            .values()
            .map(|opened| Arc::clone(&opened.repository))
            .collect();
        drop(open);
        repositories
    }

    fn repository(
        &self,
        workspace: AttachedWorkspace,
        registered: Option<WorkspaceResolutionGuard>,
    ) -> OpenRepository {
        OpenRepository {
            root: DirectoryIdentity::of_opened(&workspace.root),
            workspace,
            number: self.next_number(),
            revision: AtomicU64::new(self.next_number()),
            files: Mutex::default(),
            watching: Mutex::default(),
            _registered: registered,
        }
    }

    /// Opens a repository, or returns it when it is open already. A client gets an opening with it.
    fn open(
        &self,
        workspace: AttachedWorkspace,
        registered: Option<WorkspaceResolutionGuard>,
        kept_open_by: KeptOpenBy,
    ) -> (Arc<OpenRepository>, Option<u64>) {
        let mut open = lock(&self.open);
        let opened = open
            .entry(workspace.repository_id.clone())
            .or_insert_with(|| Opened {
                repository: Arc::new(self.repository(workspace, registered)),
                kept_open_by,
            });
        let opening = match &mut opened.kept_open_by {
            KeptOpenBy::Clients(openings) => {
                let opening = self.next_number();
                openings.insert(opening);
                Some(opening)
            }
            KeptOpenBy::Config | KeptOpenBy::WorkingDirectory => None,
        };
        (Arc::clone(&opened.repository), opening)
    }

    /// Takes back one opening and closes the repository with the last one. Calls that are running
    /// keep it until they end.
    fn close(&self, repository: u64, opening: u64) -> WorkspaceClosing {
        let mut open = lock(&self.open);
        let found = open.iter_mut().find_map(|(repository_id, opened)| {
            let KeptOpenBy::Clients(openings) = &mut opened.kept_open_by else {
                return None;
            };
            (opened.repository.number == repository).then(|| (repository_id.clone(), openings))
        });
        let Some((repository_id, openings)) = found else {
            return WorkspaceClosing {
                state: WorkspaceClosingState::Closed,
                repository_id: None,
                key_already_used: true,
            };
        };
        let key_already_used = !openings.remove(&opening);
        let is_closed = openings.is_empty();
        let closed = is_closed.then(|| open.remove(&repository_id));
        // Dropping a repository takes other locks, so it waits until this one is free.
        drop(open);
        drop(closed);
        WorkspaceClosing {
            state: if is_closed {
                WorkspaceClosingState::Closed
            } else {
                WorkspaceClosingState::OpenForOtherClients
            },
            repository_id: Some(repository_id),
            key_already_used,
        }
    }

    /// Ends the continuations of a repository whose files changed.
    pub(super) fn report_change(&self, repository_id: &str) {
        if let Some(opened) = lock(&self.open).get(repository_id) {
            let revision = self.next_number();
            opened
                .repository
                .revision
                .store(revision, Ordering::Relaxed);
        }
    }

    /// Ends the match ids and continuations of a repository that no call uses, and returns what holds
    /// its watcher: nobody will report its changes until the next call.
    pub(super) fn take_watcher(&self, repository_id: &str) -> Option<FriggMcpSessionState> {
        let repository = Arc::clone(&lock(&self.open).get(repository_id)?.repository);
        lock(&repository.files).forget_all();
        let watcher = lock(&repository.watching).take()?;
        repository
            .revision
            .store(self.next_number(), Ordering::Relaxed);
        Some(watcher)
    }
}

fn listed(open: &[Arc<OpenRepository>]) -> Vec<OpenRepositorySummary> {
    open.iter()
        .take(MAX_LISTED_REPOSITORIES)
        .map(|repository| OpenRepositorySummary {
            repository_id: repository.workspace.repository_id.clone(),
            root_path: repository.workspace.root.display().to_string(),
        })
        .collect()
}

impl SessionlessCall {
    /// Returns the first open repositories and how many there are.
    pub(super) fn open_repositories(&self) -> (Vec<OpenRepositorySummary>, usize) {
        let open = self.state.repositories();
        (listed(&open), open.len())
    }

    /// The repository of this call, unless it used several.
    pub(super) fn only_used_repository_id(&self) -> Option<String> {
        let used = lock(&self.used);
        let mut repository_ids = used.keys();
        let only = repository_ids.next()?;
        repository_ids.next().is_none().then(|| only.clone())
    }

    pub(super) fn open_workspaces(&self) -> Vec<AttachedWorkspace> {
        self.state
            .repositories()
            .iter()
            .map(|repository| repository.workspace.clone())
            .collect()
    }

    fn used_repository(&self, repository_id: &str) -> Option<Arc<OpenRepository>> {
        lock(&self.used)
            .get(repository_id)
            .map(|used| Arc::clone(&used.repository))
    }

    fn match_checksum(
        &self,
        result_handle: &str,
        numbers: &[u64],
        source: &ResultHandleSourceSnapshot,
        stable_symbol_id: Option<&str>,
    ) -> Checksum {
        self.state.checksum([
            b"match".as_slice(),
            result_handle.as_bytes(),
            &number_bytes(numbers),
            source.revision.blake3.as_bytes(),
            &source.revision.byte_len.to_le_bytes(),
            stable_symbol_id.unwrap_or_default().as_bytes(),
        ])
    }

    /// Returns a handle and one match id per anchor. Each id holds its anchor and only works
    /// together with the handle.
    pub(super) fn issue_match_ids(
        &self,
        origin_tool: &'static str,
        anchors: &[Option<ResultHandleMatchAnchor>],
    ) -> (String, Vec<Option<String>>) {
        let result_handle = self.state.next_result_handle();
        let match_ids = anchors
            .iter()
            .map(|anchor| self.match_id(&result_handle, origin_tool, anchor.as_ref()?))
            .collect();
        (result_handle, match_ids)
    }

    fn match_id(
        &self,
        result_handle: &str,
        origin_tool: &'static str,
        anchor: &ResultHandleMatchAnchor,
    ) -> Option<String> {
        let tool = PUBLIC_TOOL_NAMES
            .iter()
            .position(|tool| *tool == origin_tool)?;
        let repository = self.used_repository(&anchor.repository_id)?;
        let (file, symbol) = lock(&repository.files)
            .numbers_of(&repository.workspace.root, anchor)
            .ok()?;
        let numbers = [
            tool as u64,
            repository.number,
            file,
            anchor.line as u64,
            anchor.column.unwrap_or(0) as u64,
            symbol,
        ];
        let checksum = self.match_checksum(
            result_handle,
            &numbers,
            &anchor.source,
            anchor.stable_symbol_id.as_deref(),
        );
        Some(encode_token(&numbers, &checksum))
    }

    /// Returns what a match id of this server holds and the tool that issued it. There is none for
    /// a match id of another result, of a repository that was closed or unused for a while, or of a
    /// file that a later result showed changed.
    pub(super) fn anchor(
        &self,
        result_handle: &str,
        match_id: &str,
    ) -> Option<(&'static str, ResultHandleMatchAnchor)> {
        let (numbers, checksum) = decode_token(match_id)?;
        let [tool, repository, file, line, column, symbol] = numbers;
        let is_meant = |candidate: &&Arc<OpenRepository>| candidate.number == repository;
        let used = lock(&self.used)
            .values()
            .map(|used| &used.repository)
            .find(is_meant)
            .map(Arc::clone);
        let repository = used.or_else(|| {
            let open = lock(&self.state.open);
            let mut open = open.values().map(|opened| &opened.repository);
            open.find(is_meant).map(Arc::clone)
        })?;
        let files = lock(&repository.files);
        let (path, file) = files.numbered(file)?;
        let stable_symbol_id = match usize::try_from(symbol).ok()?.checked_sub(1) {
            None => None,
            Some(place) => Some(file.symbols.get(place)?.to_string()),
        };
        let source = ResultHandleSourceSnapshot {
            repository_id: repository.workspace.repository_id.clone(),
            path: path.to_owned(),
            revision: file.revision,
        };
        drop(files);
        let expected = self.match_checksum(
            result_handle,
            &numbers,
            &source,
            stable_symbol_id.as_deref(),
        );
        if checksum != expected {
            return None;
        }
        let anchor = ResultHandleMatchAnchor {
            source: Arc::new(source),
            line: usize::try_from(line).ok()?,
            column: usize::try_from(column).ok().filter(|column| *column > 0),
            stable_symbol_id,
        };
        Some((PUBLIC_TOOL_NAMES.get(usize::try_from(tool).ok()?)?, anchor))
    }

    /// Two checksums, so that a changed request and a changed repository give different errors.
    fn continuation_checksums(&self, binding: &ContinuationBinding) -> [Checksum; 2] {
        let unit = format!("{:?}", binding.unit);
        let position = number_bytes(&[binding.next_position as u64]);
        let mut request = vec![
            b"request".as_slice(),
            binding.tool.as_bytes(),
            binding.request_digest.as_bytes(),
            unit.as_bytes(),
            &position,
        ];
        request.extend(binding.repository_ids.iter().map(String::as_bytes));
        let revisions = {
            let used = lock(&self.used);
            binding
                .repository_ids
                .iter()
                .map(|id| used.get(id).map_or(0, |used| used.revision))
                .collect::<Vec<_>>()
        };
        let revisions = number_bytes(&revisions);
        let mut snapshot = vec![b"snapshot".as_slice(), &revisions];
        snapshot.extend(binding.snapshot_fingerprints.iter().map(String::as_bytes));
        [self.state.checksum(request), self.state.checksum(snapshot)]
    }

    pub(super) fn continuation(&self, binding: &ContinuationBinding) -> String {
        let checksums = self.continuation_checksums(binding).concat();
        let token = encode_token(&[binding.next_position as u64], &checksums);
        format!("{CONTINUATION_PREFIX}{token}")
    }

    fn continuation_parts(token: &str) -> Option<(usize, Vec<u8>)> {
        let ([position], checksums) = decode_token(token.strip_prefix(CONTINUATION_PREFIX)?)?;
        Some((usize::try_from(position).ok()?, checksums))
    }

    /// Returns where the page of a token starts when it belongs to the request in `binding`. Only
    /// [`Self::continue_from`] can tell whether the files are still the same.
    pub(super) fn continuation_position(
        &self,
        token: &str,
        mut binding: ContinuationBinding,
    ) -> Result<usize, ContinuationValidationError> {
        let (position, checksums) = Self::continuation_parts(token)
            .ok_or_else(ContinuationValidationError::scope_mismatch)?;
        binding.next_position = position;
        let [request, _] = self.continuation_checksums(&binding);
        checksums
            .starts_with(&request)
            .then_some(position)
            .ok_or_else(ContinuationValidationError::scope_mismatch)
    }

    /// Completes `binding`, which describes the current request, with the position of `token`.
    pub(super) fn continue_from(
        &self,
        token: &str,
        mut binding: ContinuationBinding,
    ) -> Result<ContinuationBinding, ContinuationValidationError> {
        let (position, checksums) = Self::continuation_parts(token)
            .ok_or_else(ContinuationValidationError::scope_mismatch)?;
        binding.next_position = position;
        let [request, snapshot] = self.continuation_checksums(&binding);
        match checksums.strip_prefix(&request) {
            Some(rest) if rest == snapshot => Ok(binding),
            Some(_) => Err(ContinuationValidationError::stale()),
            None => Err(ContinuationValidationError::scope_mismatch()),
        }
    }
}

impl FriggMcpServer {
    /// The server for one request without a session. Its default repository lasts for the request.
    pub(super) fn without_session(&self) -> Self {
        let mut server = self.clone();
        server.session_state.call = Some(Arc::new(SessionlessCall {
            state: Arc::clone(&self.sessionless),
            used: Mutex::default(),
        }));
        server
    }

    /// Returns the repository that a call without a session names, or the only open one.
    pub(super) fn workspace_without_session(
        &self,
        call: &SessionlessCall,
        repository_id: Option<&str>,
    ) -> Result<AttachedWorkspace, ErrorData> {
        let named = repository_id
            .map(str::to_owned)
            .or_else(|| self.current_repository_id());
        if let Some(used) = named.as_deref().and_then(|id| call.used_repository(id)) {
            return Ok(used.workspace.clone());
        }
        let open = call.state.repositories();
        let repository = match (&named, open.as_slice()) {
            (Some(named), open) => open
                .iter()
                .find(|repository| repository.workspace.repository_id == *named)
                .map(Arc::clone)
                .ok_or_else(|| {
                    Self::open_repositories_error(
                        &format!("repository_id {named:?} is not open"),
                        open,
                        "Use the repository_id of an open repository, or open this one again by calling workspace with its path.",
                    )
                })?,
            (None, [only]) => Arc::clone(only),
            (None, []) => self.open_working_directory(call)?,
            (None, several) => {
                return Err(Self::open_repositories_error(
                    "several repositories are open, so the call must name one",
                    several,
                    "Retry with the repository_id of the repository you mean.",
                ));
            }
        };
        drop(open);
        let workspace = self.use_repository(call, repository)?;
        if named.is_none() {
            self.set_current_repository_id(Some(workspace.repository_id.clone()));
        }
        Ok(workspace)
    }

    fn open_repositories_error(
        problem: &str,
        open: &[Arc<OpenRepository>],
        hint: &str,
    ) -> ErrorData {
        let listed = listed(open);
        let named = listed
            .iter()
            .map(|repository| format!("{} ({})", repository.repository_id, repository.root_path))
            .collect::<Vec<_>>()
            .join(", ");
        let more = match open.len() - listed.len() {
            0 => String::new(),
            more => format!(
                " and {more} more. Call workspace with a path to get the repository_id of one that is not listed"
            ),
        };
        let message = if open.is_empty() {
            format!("{problem}. No repository is open. {hint}")
        } else {
            format!("{problem}. Open repositories: {named}{more}. {hint}")
        };
        Self::invalid_params(
            message,
            Some(json!({
                "open_repositories": listed,
                "open_repository_total": open.len(),
                "hint": hint,
            })),
        )
    }

    /// Opens the repository that the server was started in, as long as no client has chosen one.
    fn open_working_directory(
        &self,
        call: &SessionlessCall,
    ) -> Result<Arc<OpenRepository>, ErrorData> {
        let is_allowed = !call.state.opened_by_path.load(Ordering::Relaxed);
        let resolved = is_allowed
            .then(std::env::current_dir)
            .and_then(|directory| {
                let directory = directory.ok()?.display().to_string();
                self.resolve_workspace_target(Some(&directory), None, WorkspaceResolveMode::GitRoot)
                    .ok()
            });
        let Some((workspace, _, _, registered)) = resolved else {
            return Err(Self::open_repositories_error(
                "the call names no repository",
                &[],
                "Open one by calling workspace with its path.",
            ));
        };
        Ok(call
            .state
            .open(workspace, registered, KeptOpenBy::WorkingDirectory)
            .0)
    }

    /// Whether a repository stays open until the server or the session ends, so that no client
    /// gets a key for it.
    pub(super) fn stays_open(&self, workspace: &AttachedWorkspace) -> bool {
        let is_working_directory = || {
            let current_dir = std::env::current_dir().ok()?;
            Self::find_git_root(&current_dir)?.canonicalize().ok()
        };
        self.startup_workspaces()
            .iter()
            .any(|startup| startup.repository_id == workspace.repository_id)
            || is_working_directory().is_some_and(|root| root == workspace.root)
    }

    /// Watches a repository for this call, and until no call has used it for a while.
    fn use_repository(
        &self,
        call: &SessionlessCall,
        repository: Arc<OpenRepository>,
    ) -> Result<AttachedWorkspace, ErrorData> {
        let workspace = repository.workspace.clone();
        self.record_use(&workspace);
        {
            let mut watching = lock(&repository.watching);
            if watching.is_none() {
                self.repeat_stopped_index_run(&workspace);
                let holder = self.clone_for_new_session();
                holder.adopt_workspace(&workspace, false)?;
                *watching = Some(holder.session_state);
            }
        }
        lock(&call.used)
            .entry(workspace.repository_id.clone())
            .or_insert_with(|| UsedRepository {
                revision: repository.revision.load(Ordering::Relaxed),
                repository,
            });
        Ok(workspace)
    }

    /// Lets a call that gives an absolute path and no repository use the one that contains it.
    pub(super) fn use_repository_of_path(
        &self,
        call: &SessionlessCall,
        arguments: Option<&rmcp::model::JsonObject>,
    ) -> Result<(), ErrorData> {
        let argument = |name| arguments?.get(name)?.as_str();
        let Some(path) = argument("path").map(Path::new) else {
            return Ok(());
        };
        if !path.is_absolute() || argument("repository_id").is_some() {
            return Ok(());
        }
        let open = call.state.repositories();
        let mut containing = Vec::new();
        for repository in &open {
            if Self::candidate_within_root(path, &repository.workspace.root)? {
                containing.push(Arc::clone(repository));
            }
        }
        let [repository] = containing.as_slice() else {
            let (problem, listed) = if containing.is_empty() {
                ("is in no open repository", &open)
            } else {
                ("is in several open repositories", &containing)
            };
            return Err(Self::open_repositories_error(
                &format!("{} {problem}", path.display()),
                listed,
                "Pass repository_id, or open the repository by calling workspace with its path.",
            ));
        };
        let workspace = self.use_repository(call, Arc::clone(repository))?;
        self.set_current_repository_id(Some(workspace.repository_id));
        Ok(())
    }

    /// Opens or selects the repository of a `workspace` call without a session. Returns the key
    /// that closes it again when this call opened it by path.
    pub(super) async fn select_workspace_without_session(
        &self,
        call: &SessionlessCall,
        params: &WorkspaceParams,
    ) -> Result<Option<String>, ErrorData> {
        let mut unconfirmed = None;
        let workspace = if let Some(path) = params.path.as_deref() {
            let (workspace, _, _, registered) = self.resolve_workspace_target(
                Some(path),
                params.repository_id.as_deref(),
                params.resolve_mode.unwrap_or(WorkspaceResolveMode::GitRoot),
            )?;
            let kept_open_by = if self.stays_open(&workspace) {
                KeptOpenBy::WorkingDirectory
            } else {
                call.state.opened_by_path.store(true, Ordering::Relaxed);
                KeptOpenBy::Clients(BTreeSet::new())
            };
            // Drops a repository whose directory was deleted and created again.
            drop(call.state.repositories());
            let (repository, opening) = call.state.open(workspace, registered, kept_open_by);
            unconfirmed = Some(UnconfirmedOpening {
                state: Arc::clone(&call.state),
                repository: repository.number,
                opening,
            });
            self.use_repository(call, repository)?
        } else if params.repository_id.is_none() && call.state.repositories().len() > 1 {
            return Ok(None);
        } else {
            self.workspace_without_session(call, params.repository_id.as_deref())?
        };
        self.set_current_repository_id(Some(workspace.repository_id.clone()));
        // This walks the repository. While it is open, its watcher keeps the index fresh.
        if params.path.is_some() {
            self.ensure_workspace_index_for_attach(&workspace, true, Duration::from_secs(10))
                .await;
        } else {
            self.repeat_stopped_index_run(&workspace);
        }
        Ok(unconfirmed.and_then(|opening| opening.confirm(&self.result_target_scope())))
    }

    /// Closes the repository of a key, in a session only for that session.
    pub(super) fn close_workspace(&self, close_key: &str) -> Result<WorkspaceClosing, ErrorData> {
        let Some((repository, opening)) = self
            .sessionless
            .opening_of_key(&self.result_target_scope(), close_key)
        else {
            return Err(Self::invalid_params(
                "close_key is not from this server or belongs to another session",
                Some(json!({
                    "close_key": Self::bounded_text(close_key),
                    "hint": "Repositories are closed when the server or the session ends, so an older key needs no call.",
                })),
            ));
        };
        if let Some(call) = &self.session_state.call {
            return Ok(call.state.close(repository, opening));
        }
        let opened = lock(&self.session_state.inner.openings)
            .iter()
            .find(|(_, number)| **number == opening)
            .map(|(repository_id, _)| repository_id.clone());
        if let Some(repository_id) = &opened {
            self.detach_workspace(repository_id)?;
        }
        Ok(WorkspaceClosing {
            state: WorkspaceClosingState::Closed,
            key_already_used: opened.is_none(),
            repository_id: opened,
        })
    }
}
