//! Keeps the pieces of the files that searches ask for.
//!
//! One thread collects them after the answer, so no search takes longer because of it. Only a question
//! that searches the files several times notes them while it reads, because its next search gains more.

use std::collections::HashMap;
use std::fs::File;
use std::hash::{BuildHasher, RandomState};
use std::io::{self, Read, Seek, SeekFrom};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender};
use std::sync::{Arc, OnceLock, PoisonError, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use memchr::{memchr, memchr_iter};

use crate::indexer::FileState;
use crate::workspace_file;

use super::super::content_scrub::should_scrub_leading_markdown_comment;
use super::super::scan_engine::{decode, searched_text, without_byte_order_mark};
use super::super::{Moment, SearchCandidateFile, SearchCandidateFiles};
use super::{MAX_BITS, Needed, PieceSet};

/// Heap budget for the sets of all files.
const MAX_BYTES: usize = 64 * 1024 * 1024;
/// A larger file has one set per block of this size. A block ends where a line ends.
const BLOCK_BYTES: usize = 64 * 1024;
/// Blocks next to each other are read at once up to this size.
const READ_BYTES: u64 = 1024 * 1024;
/// The least time after which the next edit gives a file a new time. Edits through a memory map do so
/// only once until the system writes them to disk.
const SETTLED_AFTER: Duration = Duration::from_secs(60);
/// What writing itself can take.
const WRITE_TIME: Duration = Duration::from_secs(25);
const KEEP_UNUSED: Duration = Duration::from_secs(15 * 60);

/// The set of a file that every search has to read.
const ANY_PIECE: [u64; 1] = [u64::MAX];

/// Whether another change would give the file another time. `settled` comes from [`settled_before`].
fn is_settled(state: &FileState, settled: SystemTime) -> bool {
    let settled = settled.duration_since(UNIX_EPOCH);
    settled.is_ok_and(|time| state.changed.0 < time.as_secs() as i64)
}

/// Files that last changed before this time get a new one with the next edit. Every search asks again,
/// because the settings change, for example when a laptop loses power.
pub(in crate::searcher) fn settled_before(now: SystemTime) -> SystemTime {
    let setting = |name| {
        let value = std::fs::read_to_string(Path::new("/proc/sys/vm").join(name));
        value.ok()?.trim().parse().ok()
    };
    let wait = setting("dirty_expire_centisecs")
        .zip(setting("dirty_writeback_centisecs"))
        .map_or(Some(SETTLED_AFTER), |(age, interval)| {
            settled_after(age, interval)
        });
    let settled = wait.and_then(|wait| now.checked_sub(wait));
    settled.unwrap_or(UNIX_EPOCH)
}

/// Linux writes edits to disk that are older than `age`, and looks for them once per `interval`, both in
/// hundredths of a second. With 0 it never looks, so no file ever settles.
fn settled_after(age: u64, interval: u64) -> Option<Duration> {
    let written = Duration::from_millis(10 * (age + interval));
    (interval > 0).then(|| SETTLED_AFTER.max(written + WRITE_TIME))
}

#[derive(Debug)]
struct FilePieces {
    state: FileState,
    /// The file was found in this state after this [`Moment`].
    seen_at: AtomicU64,
    sets: Sets,
}

#[derive(Debug)]
enum Sets {
    OfFile(Box<[u64]>),
    OfBlocks(Box<[Block]>),
}

/// The pieces of a block. The next one starts where it ends.
#[derive(Debug)]
struct Block {
    start: u64,
    first_line: u32,
    bits: Box<[u64]>,
}

/// Whole lines of a large file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::searcher) struct Lines {
    bytes: Range<u64>,
    /// Number of the first line.
    pub(in crate::searcher) first: usize,
}

/// The blocks of a large file that may match.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::searcher) struct KnownBlocks {
    state: FileState,
    pub(in crate::searcher) lines: Vec<Lines>,
}

impl KnownBlocks {
    /// Reads `lines` of the file at `path`. Returns `None` if they cannot be read or if the file has
    /// changed.
    pub(in crate::searcher) fn read(
        &self,
        root: &Path,
        path: &Path,
        lines: &Lines,
        content: &mut Vec<u8>,
    ) -> Option<()> {
        let mut file = workspace_file::open(root, path).ok()?;
        file.seek(SeekFrom::Start(lines.bytes.start)).ok()?;
        content.resize((lines.bytes.end - lines.bytes.start) as usize, 0);
        file.read_exact(content).ok()?;
        // An edit in the meantime has left the file in another state.
        let state = FileState::of(&file.metadata().ok()?);
        (state == Some(self.state)).then_some(())
    }
}

impl Sets {
    fn of_file(path: &str, content: &[u8], pieces: &mut PieceSet) -> Self {
        Self::OfFile(pieces.of(searched_text(path, content).as_bytes()))
    }

    fn of_blocks(content: &[u8], pieces: &mut PieceSet) -> Self {
        let mut rest = without_byte_order_mark(content);
        let mut first_line = 1;
        let mut blocks = Vec::new();
        while !rest.is_empty() {
            let least = rest.len().min(BLOCK_BYTES);
            let end = memchr(b'\n', &rest[least..]).map_or(rest.len(), |end| least + end + 1);
            let block = &rest[..end];
            blocks.push(Block {
                start: (content.len() - rest.len()) as u64,
                first_line,
                bits: pieces.of(decode(block).as_bytes()),
            });
            first_line += memchr_iter(b'\n', block).count() as u32;
            rest = &rest[end..];
        }
        Self::OfBlocks(blocks.into())
    }

    fn bytes(&self) -> usize {
        match self {
            Self::OfFile(bits) => size_of_val(&**bits),
            Self::OfBlocks(blocks) => {
                let bits = blocks.iter().map(|block| size_of_val(&*block.bits));
                size_of_val(&**blocks) + bits.sum::<usize>()
            }
        }
    }
}

impl FilePieces {
    fn is_current(&self, listed_at: Moment) -> bool {
        self.seen_at.load(Ordering::Relaxed) >= listed_at.0
    }

    /// A map has at worst about as many free places as entries.
    fn bytes(&self) -> usize {
        let place = 2 * size_of::<(u64, Arc<KeptPieces>)>() + size_of::<KeptPieces>();
        place + self.sets.bytes()
    }

    fn look_up(&self, needed: &Needed) -> Known {
        let blocks = match &self.sets {
            Sets::OfFile(bits) if needed.may_be_in(bits) => return Known::MayMatch,
            Sets::OfFile(_) => return Known::CannotMatch,
            Sets::OfBlocks(blocks) => blocks,
        };
        let mut lines = Vec::<Lines>::new();
        for (index, block) in blocks.iter().enumerate() {
            if !needed.may_be_in(&block.bits) {
                continue;
            }
            let end = blocks
                .get(index + 1)
                .map_or(self.state.size, |next| next.start);
            match lines.last_mut() {
                Some(last)
                    if last.bytes.end == block.start && end - last.bytes.start <= READ_BYTES =>
                {
                    last.bytes.end = end;
                }
                _ => lines.push(Lines {
                    bytes: block.start..end,
                    first: block.first_line as usize,
                }),
            }
        }
        if lines.is_empty() {
            return Known::CannotMatch;
        }
        Known::MayMatchIn(KnownBlocks {
            state: self.state,
            lines,
        })
    }
}

/// The pieces of one file, once they are collected. All lists with the file share them.
#[derive(Debug, Default)]
pub(in crate::searcher) struct KeptPieces {
    known: RwLock<Option<FilePieces>>,
    /// The last [`Moment`] at which a search found the file in a new state.
    unsettled_at: AtomicU64,
}

impl KeptPieces {
    /// Notes that the file is in this state. `at` is from before that was looked up, and `settled` comes
    /// from [`settled_before`].
    pub(in crate::searcher) fn confirm(&self, state: FileState, at: Moment, settled: SystemTime) {
        match &*self.known.read().unwrap_or_else(PoisonError::into_inner) {
            Some(known) if known.state == state => {
                known.seen_at.fetch_max(at.0, Ordering::Relaxed);
            }
            _ if !is_settled(&state, settled) => {
                self.unsettled_at.fetch_max(at.0, Ordering::Relaxed);
            }
            _ => {}
        }
    }
}

/// Files to collect, and when a search listed them.
type Listed = (Vec<OutdatedFiles>, Moment);
/// The root of a repository, and files of it.
type OutdatedFiles = (PathBuf, Vec<Arc<SearchCandidateFile>>);

/// The pieces of files that were searched in the last minutes, for all repositories.
pub(in crate::searcher) struct FilePiecesStore {
    /// By the hash of the path. Among 100,000 files, two have the same one in fewer than one of a
    /// billion runs.
    files: RwLock<HashMap<u64, Arc<KeptPieces>>>,
    hasher: RandomState,
    bytes: AtomicUsize,
    collector: SyncSender<Listed>,
}

/// What the store says about a file that a search has listed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::searcher) enum Known {
    CannotMatch,
    MayMatch,
    /// Only these blocks may match.
    MayMatchIn(KnownBlocks),
    /// The file is new or has changed, so its pieces should be collected.
    Outdated,
    /// The file does not fit any more or has just changed. Every search reads it.
    LeftOut,
}

impl FilePiecesStore {
    fn new() -> (Self, Receiver<Listed>) {
        // One list waits at most. Later searches offer their files again.
        let (collector, listed) = mpsc::sync_channel(1);
        let store = Self {
            files: RwLock::default(),
            hasher: RandomState::new(),
            bytes: AtomicUsize::new(0),
            collector,
        };
        (store, listed)
    }

    pub(in crate::searcher) fn of_process() -> &'static Self {
        static STORE: OnceLock<&FilePiecesStore> = OnceLock::new();
        STORE.get_or_init(|| {
            let (store, listed) = Self::new();
            let store: &'static Self = Box::leak(Box::new(store));
            // Without the thread nobody receives the lists, and every file is read as before.
            _ = std::thread::Builder::new()
                .name("frigg-file-pieces".to_owned())
                .spawn(move || store.keep_up(&listed));
            store
        })
    }

    /// A list of files, each with what earlier searches found out about it.
    pub(in crate::searcher) fn list(&self, files: Vec<(String, PathBuf)>) -> SearchCandidateFiles {
        let keys = files.iter().map(|(_, path)| self.hasher.hash_one(path));
        let keys = keys.collect::<Vec<_>>();
        let known = self.files.read().unwrap_or_else(PoisonError::into_inner);
        let mut pieces = keys
            .iter()
            .map(|key| known.get(key).cloned())
            .collect::<Vec<_>>();
        drop(known);
        if pieces.iter().any(Option::is_none) {
            let mut known = self.files.write().unwrap_or_else(PoisonError::into_inner);
            for (key, pieces) in keys.into_iter().zip(&mut pieces) {
                pieces.get_or_insert_with(|| Arc::clone(known.entry(key).or_default()));
            }
        }
        let files = files.into_iter().zip(pieces);
        let files = files.map(|((relative_path, absolute_path), pieces)| {
            Arc::new(SearchCandidateFile {
                relative_path,
                absolute_path,
                pieces: pieces.unwrap_or_default(),
            })
        });
        Arc::new(files.collect())
    }

    fn is_full(&self) -> bool {
        self.bytes.load(Ordering::Relaxed) + MAX_BITS / 8 > MAX_BYTES
    }

    /// `listed_at` is when the search began to look at the files.
    pub(in crate::searcher) fn look_up(
        &self,
        file: &SearchCandidateFile,
        needed: &Needed,
        listed_at: Moment,
    ) -> Known {
        let pieces = &file.pieces;
        match &*pieces.known.read().unwrap_or_else(PoisonError::into_inner) {
            Some(known) if known.is_current(listed_at) => known.look_up(needed),
            // Without the time of the last change, edits could stay hidden.
            None if self.is_full() || cfg!(not(unix)) => Known::LeftOut,
            _ if pieces.unsettled_at.load(Ordering::Relaxed) >= listed_at.0 => Known::LeftOut,
            _ => Known::Outdated,
        }
    }

    /// Has the pieces of outdated files collected soon.
    pub(in crate::searcher) fn collect(&self, files: Vec<OutdatedFiles>, listed_at: Moment) {
        _ = self.collector.try_send((files, listed_at));
    }

    fn keep_up(&self, listed: &Receiver<Listed>) {
        let mut pieces = PieceSet::new();
        loop {
            match listed.recv_timeout(KEEP_UNUSED / 10) {
                Ok((files, listed_at)) => {
                    let settled = settled_before(SystemTime::now());
                    for (root, files) in files {
                        self.add_files(&root, &files, listed_at, settled, &mut pieces);
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            self.drop_unused(Moment::now());
        }
    }

    fn add_files(
        &self,
        root: &Path,
        files: &[Arc<SearchCandidateFile>],
        listed_at: Moment,
        settled: SystemTime,
        pieces: &mut PieceSet,
    ) {
        let mut content = Vec::new();
        for file in files {
            self.add_file(root, file, listed_at, settled, pieces, &mut content);
        }
    }

    /// Notes the pieces of a file, if they are missing and there is room for them. Returns whether
    /// `content` has its text then.
    pub(in crate::searcher) fn add_file(
        &self,
        root: &Path,
        file: &SearchCandidateFile,
        listed_at: Moment,
        settled: SystemTime,
        pieces: &mut PieceSet,
        content: &mut Vec<u8>,
    ) -> bool {
        let kept = &file.pieces.known;
        let is_wanted = {
            let known = kept.read().unwrap_or_else(PoisonError::into_inner);
            let known = known.as_ref();
            known.map_or_else(|| !self.is_full(), |known| !known.is_current(listed_at))
        };
        if !is_wanted {
            return false;
        }
        // A file that cannot be read has no pieces, and the search reports it.
        let found = read_settled(root, &file.absolute_path, settled, content);
        let Ok(Some((state, seen_at, is_read))) = found else {
            return false;
        };
        let path = &file.relative_path;
        let mut sets = None;
        if !is_read {
            sets = Some(Sets::OfFile(Box::from(ANY_PIECE)));
        } else if content.len() > BLOCK_BYTES && !should_scrub_leading_markdown_comment(path) {
            let left = MAX_BYTES.saturating_sub(self.bytes.load(Ordering::Relaxed));
            sets = Some(Sets::of_blocks(content, pieces)).filter(|sets| sets.bytes() < left);
        }
        let new = FilePieces {
            state,
            seen_at: AtomicU64::new(seen_at.0),
            sets: sets.unwrap_or_else(|| Sets::of_file(path, content, pieces)),
        };
        self.bytes.fetch_add(new.bytes(), Ordering::Relaxed);
        let mut kept = kept.write().unwrap_or_else(PoisonError::into_inner);
        if let Some(old) = kept.replace(new) {
            self.bytes.fetch_sub(old.bytes(), Ordering::Relaxed);
        }
        is_read
    }

    /// Frees the pieces of the files that `replaced` has and no other list, after a new list took its
    /// place. After a rename of many folders, they would take the room of the files that exist.
    pub(in crate::searcher) fn forget_unlisted(&self, replaced: &SearchCandidateFiles) {
        for file in replaced.iter() {
            // One reference belongs to the store and one to `replaced`.
            if Arc::strong_count(&file.pieces) > 2 {
                continue;
            }
            let known = &file.pieces.known;
            if let Some(old) = known.write().unwrap_or_else(PoisonError::into_inner).take() {
                self.bytes.fetch_sub(old.bytes(), Ordering::Relaxed);
            }
        }
    }

    /// Files that no search lists are deleted, or their repository is closed or idle.
    fn drop_unused(&self, now: Moment) {
        let mut files = self.files.write().unwrap_or_else(PoisonError::into_inner);
        let count = files.len();
        files.retain(|_, pieces| {
            let mut kept = pieces.known.write().unwrap_or_else(PoisonError::into_inner);
            let unused = |known: &mut FilePieces| {
                let unused = now.0.saturating_sub(*known.seen_at.get_mut());
                u128::from(unused) >= KEEP_UNUSED.as_nanos()
            };
            if let Some(old) = kept.take_if(unused) {
                self.bytes.fetch_sub(old.bytes(), Ordering::Relaxed);
            }
            kept.is_some() || Arc::strong_count(pieces) > 1
        });
        if files.len() < count / 2 {
            files.shrink_to_fit();
        }
    }
}

/// Reads a file if it has not changed since `settled`. The state is taken before the content, so
/// an edit in the meantime leaves the file in another state. The last value is whether the file was
/// read, which makes sense only if its time tells every edit.
fn read_settled(
    root: &Path,
    path: &Path,
    settled: SystemTime,
    content: &mut Vec<u8>,
) -> io::Result<Option<(FileState, Moment, bool)>> {
    let seen_at = Moment::now();
    let file = workspace_file::open(root, path)?;
    let state = FileState::of(&file.metadata()?).filter(|state| is_settled(state, settled));
    let Some(state) = state else {
        return Ok(None);
    };
    let is_read = is_on_local_disk(&file);
    if is_read {
        content.clear();
        file.take(u64::MAX).read_to_end(content)?;
    }
    Ok(Some((state, seen_at, is_read)))
}

/// Whether the times of the file are always those of its last edit. A network or the host of a
/// container can tell the times of a moment ago, some file systems have only coarse ones, and tmpfs
/// does not notice every edit through a memory map.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[allow(unsafe_code)]
fn is_on_local_disk(file: &File) -> bool {
    use std::os::fd::AsRawFd;
    let mut system = std::mem::MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: the file is open, and a call that returns 0 has filled `system`.
    let system = unsafe {
        if libc::fstatfs(file.as_raw_fd(), system.as_mut_ptr()) != 0 {
            return false;
        }
        system.assume_init()
    };
    #[cfg(target_os = "linux")]
    {
        const EXT: u64 = 0xef53;
        const XFS: u64 = 0x5846_5342;
        const BTRFS: u64 = 0x9123_683e;
        const F2FS: u64 = 0xf2f5_2010;
        const ZFS: u64 = 0x2fc1_2fc1;
        const OVERLAY: u64 = 0x794c_7630;
        matches!(
            system.f_type as u64,
            EXT | XFS | BTRFS | F2FS | ZFS | OVERLAY
        )
    }
    #[cfg(target_os = "macos")]
    {
        let name = system.f_fstypename.map(|letter| letter as u8);
        name.starts_with(b"apfs\0") || name.starts_with(b"hfs\0")
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn is_on_local_disk(_file: &File) -> bool {
    false
}

#[cfg(all(test, unix))]
mod tests {
    use std::fs;

    use regex::Regex;

    use super::super::super::regex_support::LinePattern;
    use super::super::super::scan_engine::{search_blocks, search_file};
    use super::super::super::types::FileMatchSummary;
    use super::super::super::{NormalizedSearchFilters, SearchTextQuery, TextSearcher};
    use super::*;
    use crate::settings::FriggConfig;

    #[test]
    fn blocks_of_a_large_file_answer_like_the_whole_file() {
        let path = std::env::temp_dir().join(format!("frigg-blocks-{}.txt", std::process::id()));
        let mut content = b"\xef\xbb\xbfFirstName\r\n".to_vec();
        for line in 0..9_000 {
            content.extend(format!("line {line} of the text\r\n").bytes());
            match line {
                2_900..3_100 => content.extend(b"\xe2\x84 set OtherName \xff othername\r\n"),
                // Longer than two blocks.
                5_000 => content.extend("LongName and more ".repeat(9_000).bytes()),
                8_999 => content.extend(b"\n\nLastName\r"),
                _ => {}
            }
        }
        let file = SearchCandidateFile {
            relative_path: "a.txt".to_owned(),
            absolute_path: path.clone(),
            pieces: Arc::default(),
        };
        let look_up = |pattern: &LinePattern| {
            let content = fs::read(&path).expect("content");
            let pieces = FilePieces {
                state: FileState::of(&fs::metadata(&path).expect("metadata")).expect("state"),
                seen_at: AtomicU64::new(0),
                sets: Sets::of_blocks(&content, &mut PieceSet::new()),
            };
            match pieces.look_up(pattern.needed().expect("pieces")) {
                Known::MayMatchIn(blocks) => Some(blocks),
                _ => None,
            }
        };
        let rows = |found: FileMatchSummary| {
            let rows = found.retained.into_iter();
            let rows = rows.map(|row| (row.line, row.column, row.excerpt.to_string()));
            (found.count, rows.collect::<Vec<_>>())
        };
        let assert_same = |pattern: &LinePattern, known: &KnownBlocks| {
            let content = fs::read(&path).expect("content");
            for limit in [1, 150, 20_000] {
                let whole = search_file(pattern, "a.txt", &content, limit);
                let blocks = search_blocks(
                    pattern,
                    &std::env::temp_dir(),
                    &file,
                    known,
                    limit,
                    &mut Vec::new(),
                );
                assert!(whole.count > 0, "{pattern:?}");
                assert!(rows(blocks.expect("rows")) == rows(whole), "{pattern:?}");
            }
        };

        fs::write(&path, &content).expect("file");
        for (pattern, read_at_once) in [
            (LinePattern::regex("^FirstName$"), 1),
            (LinePattern::regex("(?i)othername"), 1),
            (LinePattern::regex(r"\bLongName\b"), 1),
            (LinePattern::regex("(First|Last)Name"), 2),
            (LinePattern::regex("of the text$"), 1),
            (Ok(LinePattern::literal("LastName")), 1),
        ] {
            let pattern = pattern.expect("valid regex");
            let known = look_up(&pattern).expect("a block may match");
            assert_eq!(known.lines.len(), read_at_once, "{pattern:?}");
            assert_same(&pattern, &known);
        }

        // The file changes between the look and the search.
        let pattern = LinePattern::literal("LastName");
        let known = look_up(&pattern).expect("a block may match");
        content.splice(0..100, *b"OtherName\n");
        fs::write(&path, &content).expect("file");
        assert_same(&pattern, &known);
        fs::remove_file(&path).expect("clean up");
    }

    #[test]
    fn a_changed_file_is_read_again() {
        let directory = std::env::temp_dir().join(format!("frigg-pieces-{}", std::process::id()));
        fs::create_dir_all(&directory).expect("directory");
        let path = directory.join("a.txt");
        fs::write(&path, "spawn one").expect("file");
        let written_at = fs::metadata(&path).and_then(|file| file.modified());
        let written_at = written_at.expect("modification time");
        let keep_date = |path: &Path| {
            let file = File::options().write(true).open(path).expect("open");
            file.set_modified(written_at).expect("date");
        };

        let (store, _listed) = FilePiecesStore::new();
        let list = store.list(vec![("a.txt".to_owned(), path.clone())]);
        let collect = |wait: Duration| {
            // Time stamps of files are coarser than the time between two edits here.
            std::thread::sleep(Duration::from_millis(50));
            let settled = SystemTime::now() + wait - SETTLED_AFTER;
            store.add_files(
                &directory,
                &list,
                Moment::now(),
                settled,
                &mut PieceSet::new(),
            );
        };
        let look_up_after = |wait: Duration, text| {
            let listed_at = Moment::now();
            let live = fs::symlink_metadata(&path).expect("metadata");
            let live = FileState::of(&live).expect("state");
            let settled = SystemTime::now() + wait - SETTLED_AFTER;
            list[0].pieces.confirm(live, listed_at, settled);
            let needed = Needed::by_text(text).expect("pieces");
            store.look_up(&list[0], &needed, listed_at)
        };
        let settled = SETTLED_AFTER + Duration::from_secs(2);
        let look_up = |text| look_up_after(settled, text);
        if !is_on_local_disk(&File::open(&path).expect("open")) {
            collect(settled);
            assert_eq!(look_up("join"), Known::MayMatch, "read by every search");
            return fs::remove_dir_all(&directory).expect("clean up");
        }

        // Another edit could follow.
        collect(SETTLED_AFTER / 2);
        assert_eq!(look_up_after(SETTLED_AFTER / 2, "join"), Known::LeftOut);
        assert_eq!(look_up("join"), Known::Outdated);
        collect(settled);
        assert_eq!(look_up("spawn"), Known::MayMatch);
        assert_eq!(look_up("join"), Known::CannotMatch);

        // Same size and same date.
        fs::write(&path, "join  one").expect("file");
        keep_date(&path);
        assert_eq!(look_up("join"), Known::Outdated);
        collect(settled);
        assert_eq!(look_up("join"), Known::MayMatch);
        assert_eq!(look_up("spawn"), Known::CannotMatch);

        let other = directory.join("b.txt");
        fs::write(&other, "spawn one").expect("file");
        keep_date(&other);
        fs::rename(&other, &path).expect("rename");
        assert_eq!(look_up("spawn"), Known::Outdated);

        assert!(store.bytes.load(Ordering::Relaxed) > 0);
        store.drop_unused(Moment(Moment::now().0 + 2 * KEEP_UNUSED.as_nanos() as u64));
        assert_eq!(store.bytes.load(Ordering::Relaxed), 0);
        fs::remove_dir_all(&directory).expect("clean up");
    }

    #[test]
    fn a_file_settles_once_the_system_has_written_it() {
        let seconds = |age, interval| settled_after(age, interval).map(|wait| wait.as_secs());
        assert_eq!(seconds(3_000, 500), Some(60), "as Linux comes");
        assert_eq!(seconds(100, 100), Some(60));
        assert_eq!(seconds(60_000, 60_000), Some(1_225), "on battery");
        assert_eq!(seconds(3_000, 0), None, "written only when a program asks");
    }

    #[test]
    fn files_that_left_the_list_make_room() {
        let directory = std::env::temp_dir().join(format!("frigg-gone-{}", std::process::id()));
        fs::create_dir_all(&directory).expect("directory");
        let files = ["kept.txt", "gone.txt"].map(|name| (name.to_owned(), directory.join(name)));
        for (_, path) in &files {
            fs::write(path, "spawn one").expect("file");
        }
        let is_local = is_on_local_disk(&File::open(&files[0].1).expect("open"));
        let (store, _listed) = FilePiecesStore::new();
        let before = store.list(files.to_vec());
        let settled = SystemTime::now() + Duration::from_secs(2);
        store.add_files(
            &directory,
            &before,
            Moment::now(),
            settled,
            &mut PieceSet::new(),
        );
        fs::remove_dir_all(&directory).expect("clean up");
        if !is_local {
            return;
        }

        let bytes = || store.bytes.load(Ordering::Relaxed);
        let bytes_of_both = bytes();
        let after = store.list(files[..1].to_vec());
        store.forget_unlisted(&before);
        assert_eq!(bytes(), bytes_of_both / 2);
        let needed = Needed::by_text("join").expect("pieces");
        let known = store.look_up(&after[0], &needed, Moment(0));
        assert_eq!(known, Known::CannotMatch, "it stays in the list");
    }

    #[test]
    fn a_search_without_an_index_makes_room_for_new_files() {
        let root = std::env::temp_dir().join(format!("frigg-walked-{}", std::process::id()));
        fs::create_dir_all(root.join(".git")).expect("directory");
        fs::write(root.join("old.txt"), "spawn one").expect("file");
        let is_local = is_on_local_disk(&File::open(root.join("old.txt")).expect("open"));
        let config = FriggConfig::from_workspace_roots(vec![root.clone()]).expect("config");
        let searcher = TextSearcher::new(config);
        let search = |scope: Option<&str>| {
            let query = SearchTextQuery {
                query: "spawn".to_owned(),
                path_regex: scope.map(|scope| Regex::new(scope).expect("scope")),
                limit: 5,
            };
            let filters = NormalizedSearchFilters::default();
            let found = searcher.build_candidate_universe(&query, &filters);
            Arc::clone(&found.repositories[0].candidates)
        };
        let before = search(None);
        let settled = SystemTime::now() + Duration::from_secs(2);
        let store = FilePiecesStore::of_process();
        store.add_files(&root, &before, Moment::now(), settled, &mut PieceSet::new());
        let has_pieces = || before[0].pieces.known.read().expect("lock").is_some();

        assert!(search(Some(r"\.rs$")).is_empty());
        assert_eq!(has_pieces(), is_local, "the file is still there");
        fs::rename(root.join("old.txt"), root.join("new.txt")).expect("rename");
        search(None);
        fs::remove_dir_all(&root).expect("clean up");
        assert!(!has_pieces());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_file_in_memory_is_read_by_every_search() {
        let path = PathBuf::from(format!("/dev/shm/frigg-pieces-{}", std::process::id()));
        if fs::write(&path, "spawn one").is_err() {
            return;
        }
        let (store, _listed) = FilePiecesStore::new();
        let list = store.list(vec![("a.txt".to_owned(), path.clone())]);
        let settled = SystemTime::now() + SETTLED_AFTER;
        store.add_files(
            Path::new("/dev/shm"),
            &list,
            Moment::now(),
            settled,
            &mut PieceSet::new(),
        );
        let needed = Needed::by_text("join").expect("pieces");
        let known = store.look_up(&list[0], &needed, Moment(0));
        fs::remove_file(&path).expect("clean up");
        assert_eq!(known, Known::MayMatch);
    }
}
