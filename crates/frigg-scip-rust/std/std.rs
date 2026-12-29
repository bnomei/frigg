// Signatures of the Rust standard library 1.103.0-nightly (2026-12-25), made by generate.py
// from its published documentation. MIT OR Apache-2.0, (c) The Rust Project Contributors.
struct Hidden;
trait Send {  }
trait Sized {  }
trait Sync {  }
trait Unpin {  }
trait Drop { fn drop(&mut self); }
trait Fn<Args>: FnMut<Args> {  }
trait FnMut<Args>: FnOnce<Args> {  }
trait FnOnce<Args> { type Output; }
trait AsyncFn<Args>: AsyncFnMut<Args> {  }
trait AsyncFnMut<Args>: AsyncFnOnce<Args> {  }
trait AsyncFnOnce<Args> {  }
fn drop<T>(_: T);
fn align_of<T>() -> usize;
fn align_of_val<T>(_: &T) -> usize;
fn size_of<T>() -> usize;
fn size_of_val<T>(_: &T) -> usize;
trait AsMut<T> { fn as_mut(&mut self) -> &mut T; }
trait AsRef<T> { fn as_ref(&self) -> &T; }
trait From<T> { fn from(_: T) -> Self; }
trait Into<T> { fn into(self) -> T; }
trait DoubleEndedIterator: Iterator { fn next_back(&mut self) -> Option<<Self as Iterator>::Item>; fn nth_back(&mut self, _: usize) -> Option<<Self as Iterator>::Item>; fn try_rfold<B, F, R>(&mut self, _: B, _: F) -> R where F: FnMut(B, <Self as Iterator>::Item) -> R; fn rfold<B, F>(self, _: B, _: F) -> B where F: FnMut(B, <Self as Iterator>::Item) -> B; fn rfind<P>(&mut self, _: P) -> Option<<Self as Iterator>::Item> where P: FnMut(&<Self as Iterator>::Item) -> bool; }
trait ExactSizeIterator: Iterator { fn len(&self) -> usize; }
trait Extend<T> { fn extend<I: IntoIterator<Item=T>>(&mut self, _: I); }
trait IntoIterator { type Item; type IntoIter: Iterator<Item=<Self as IntoIterator>::Item>; fn into_iter(self) -> <Self as IntoIterator>::IntoIter; }
trait Iterator { type Item; fn next(&mut self) -> Option<<Self as Iterator>::Item>; fn size_hint(&self) -> (usize, Option<usize>); fn count(self) -> usize; fn last(self) -> Option<<Self as Iterator>::Item>; fn nth(&mut self, _: usize) -> Option<<Self as Iterator>::Item>; fn step_by(self, _: usize) -> StepBy<Self>; fn chain<U>(self, _: U) -> iter_Chain<Self, <U as IntoIterator>::IntoIter> where U: IntoIterator<Item=<Self as Iterator>::Item>; fn zip<U>(self, _: U) -> Zip<Self, <U as IntoIterator>::IntoIter> where U: IntoIterator; fn map<B, F>(self, _: F) -> Map<Self, F> where F: FnMut(<Self as Iterator>::Item) -> B; fn for_each<F>(self, _: F) where F: FnMut(<Self as Iterator>::Item); fn filter<P>(self, _: P) -> Filter<Self, P> where P: FnMut(&<Self as Iterator>::Item) -> bool; fn filter_map<B, F>(self, _: F) -> FilterMap<Self, F> where F: FnMut(<Self as Iterator>::Item) -> Option<B>; fn enumerate(self) -> Enumerate<Self>; fn peekable(self) -> Peekable<Self>; fn skip_while<P>(self, _: P) -> SkipWhile<Self, P> where P: FnMut(&<Self as Iterator>::Item) -> bool; fn take_while<P>(self, _: P) -> TakeWhile<Self, P> where P: FnMut(&<Self as Iterator>::Item) -> bool; fn map_while<B, P>(self, _: P) -> MapWhile<Self, P> where P: FnMut(<Self as Iterator>::Item) -> Option<B>; fn skip(self, _: usize) -> Skip<Self>; fn take(self, _: usize) -> iter_Take<Self>; fn scan<St, B, F>(self, _: St, _: F) -> Scan<Self, St, F> where F: FnMut(&mut St, <Self as Iterator>::Item) -> Option<B>; fn flat_map<U, F>(self, _: F) -> FlatMap<Self, U, F> where U: IntoIterator, F: FnMut(<Self as Iterator>::Item) -> U; fn flatten(self) -> Flatten<Self> where <Self as Iterator>::Item: IntoIterator; fn fuse(self) -> Fuse<Self>; fn inspect<F>(self, _: F) -> Inspect<Self, F> where F: FnMut(&<Self as Iterator>::Item); fn by_ref(&mut self) -> &mut Self; fn collect<B: FromIterator<<Self as Iterator>::Item>>(self) -> B; fn partition<B, F>(self, _: F) -> (B, B) where B: Default + Extend<<Self as Iterator>::Item>, F: FnMut(&<Self as Iterator>::Item) -> bool; fn try_fold<B, F, R>(&mut self, _: B, _: F) -> R where F: FnMut(B, <Self as Iterator>::Item) -> R; fn try_for_each<F, R>(&mut self, _: F) -> R where F: FnMut(<Self as Iterator>::Item) -> R; fn fold<B, F>(self, _: B, _: F) -> B where F: FnMut(B, <Self as Iterator>::Item) -> B; fn reduce<F>(self, _: F) -> Option<<Self as Iterator>::Item> where F: FnMut(<Self as Iterator>::Item, <Self as Iterator>::Item) -> <Self as Iterator>::Item; fn all<F>(&mut self, _: F) -> bool where F: FnMut(<Self as Iterator>::Item) -> bool; fn any<F>(&mut self, _: F) -> bool where F: FnMut(<Self as Iterator>::Item) -> bool; fn find<P>(&mut self, _: P) -> Option<<Self as Iterator>::Item> where P: FnMut(&<Self as Iterator>::Item) -> bool; fn find_map<B, F>(&mut self, _: F) -> Option<B> where F: FnMut(<Self as Iterator>::Item) -> Option<B>; fn position<P>(&mut self, _: P) -> Option<usize> where P: FnMut(<Self as Iterator>::Item) -> bool; fn rposition<P>(&mut self, _: P) -> Option<usize> where P: FnMut(<Self as Iterator>::Item) -> bool, Self: ExactSizeIterator + DoubleEndedIterator; fn max(self) -> Option<<Self as Iterator>::Item> where <Self as Iterator>::Item: Ord; fn min(self) -> Option<<Self as Iterator>::Item> where <Self as Iterator>::Item: Ord; fn max_by_key<B: Ord, F>(self, _: F) -> Option<<Self as Iterator>::Item> where F: FnMut(&<Self as Iterator>::Item) -> B; fn max_by<F>(self, _: F) -> Option<<Self as Iterator>::Item> where F: FnMut(&<Self as Iterator>::Item, &<Self as Iterator>::Item) -> cmp_Ordering; fn min_by_key<B: Ord, F>(self, _: F) -> Option<<Self as Iterator>::Item> where F: FnMut(&<Self as Iterator>::Item) -> B; fn min_by<F>(self, _: F) -> Option<<Self as Iterator>::Item> where F: FnMut(&<Self as Iterator>::Item, &<Self as Iterator>::Item) -> cmp_Ordering; fn rev(self) -> Rev<Self> where Self: DoubleEndedIterator; fn unzip<A, B, FromA, FromB>(self) -> (FromA, FromB) where FromA: Default + Extend<A>, FromB: Default + Extend<B>, Self: Iterator<Item=(A, B)>; fn copied<T>(self) -> Copied<Self> where Self: Iterator<Item=&T>; fn cloned<T>(self) -> Cloned<Self> where T: Clone, Self: Iterator<Item=&T>; fn cycle(self) -> Cycle<Self> where Self: Clone; fn sum<S>(self) -> S where S: Sum<<Self as Iterator>::Item>; fn product<P>(self) -> P where P: Product<<Self as Iterator>::Item>; fn cmp<I>(self, _: I) -> cmp_Ordering where I: IntoIterator<Item=<Self as Iterator>::Item>, <Self as Iterator>::Item: Ord; fn partial_cmp<I>(self, _: I) -> Option<cmp_Ordering> where I: IntoIterator, <Self as Iterator>::Item: PartialOrd<<I as IntoIterator>::Item>; fn eq<I>(self, _: I) -> bool where I: IntoIterator, <Self as Iterator>::Item: PartialEq<<I as IntoIterator>::Item>; fn ne<I>(self, _: I) -> bool where I: IntoIterator, <Self as Iterator>::Item: PartialEq<<I as IntoIterator>::Item>; fn lt<I>(self, _: I) -> bool where I: IntoIterator, <Self as Iterator>::Item: PartialOrd<<I as IntoIterator>::Item>; fn le<I>(self, _: I) -> bool where I: IntoIterator, <Self as Iterator>::Item: PartialOrd<<I as IntoIterator>::Item>; fn gt<I>(self, _: I) -> bool where I: IntoIterator, <Self as Iterator>::Item: PartialOrd<<I as IntoIterator>::Item>; fn ge<I>(self, _: I) -> bool where I: IntoIterator, <Self as Iterator>::Item: PartialOrd<<I as IntoIterator>::Item>; fn is_sorted(self) -> bool where <Self as Iterator>::Item: PartialOrd; fn is_sorted_by<F>(self, _: F) -> bool where F: FnMut(&<Self as Iterator>::Item, &<Self as Iterator>::Item) -> bool; fn is_sorted_by_key<F, K>(self, _: F) -> bool where F: FnMut(<Self as Iterator>::Item) -> K, K: PartialOrd; }
enum Option<T> { None, Some(T) }
enum Result<T, E> { Ok(T), Err(E) }
trait Clone { fn clone(&self) -> Self; fn clone_from(&mut self, _: &Self); }
trait Copy: Clone {  }
trait Default { fn default() -> Self; }
trait Eq: PartialEq<Self> { fn assert_receiver_is_total_eq(&self); }
trait Ord: PartialOrd<Self> { fn cmp(&self, _: &Self) -> cmp_Ordering; fn max(self, _: Self) -> Self; fn min(self, _: Self) -> Self; fn clamp(self, _: Self, _: Self) -> Self; }
trait PartialEq<Rhs = Self> { fn eq(&self, _: &Rhs) -> bool; fn ne(&self, _: &Rhs) -> bool; }
trait PartialOrd<Rhs = Self>: PartialEq<Rhs> { fn partial_cmp(&self, _: &Rhs) -> Option<cmp_Ordering>; fn lt(&self, _: &Rhs) -> bool; fn le(&self, _: &Rhs) -> bool; fn gt(&self, _: &Rhs) -> bool; fn ge(&self, _: &Rhs) -> bool; }
trait ToOwned { type Owned: Borrow<Self>; fn to_owned(&self) -> <Self as ToOwned>::Owned; fn clone_into(&self, _: &mut <Self as ToOwned>::Owned); }
struct Box<T>(Hidden, Hidden);
struct String {  }
trait ToString { fn to_string(&self) -> String; }
struct Vec<T> {  }
trait FromIterator<T> { fn from_iter<I: IntoIterator<Item=T>>(_: I) -> Self; }
trait TryFrom<T> { type Error; fn try_from(_: T) -> Result<Self, <Self as TryFrom<Self>>::Error>; }
trait TryInto<T> { type Error; fn try_into(self) -> Result<T, <Self as TryInto<Self>>::Error>; }
trait Future { type Output; fn poll(self: Pin<&mut Self>, _: &mut Context) -> Poll<<Self as Future>::Output>; }
trait IntoFuture { type Output; type IntoFuture: Future<Output=<Self as IntoFuture>::Output>; fn into_future(self) -> <Self as IntoFuture>::IntoFuture; }
const DIGITS: u32;
const EPSILON: f32;
const INFINITY: f32;
const MANTISSA_DIGITS: u32;
const MAX: f32;
const MAX_10_EXP: i32;
const MAX_EXP: i32;
const MIN: f32;
const MIN_10_EXP: i32;
const MIN_EXP: i32;
const MIN_POSITIVE: f32;
const NAN: f32;
const NEG_INFINITY: f32;
const RADIX: u32;
const PI: f32;
const TAU: f32;
const GOLDEN_RATIO: f32;
const EULER_GAMMA: f32;
const FRAC_PI_2: f32;
const FRAC_PI_3: f32;
const FRAC_PI_4: f32;
const FRAC_PI_6: f32;
const FRAC_PI_8: f32;
const FRAC_1_PI: f32;
const FRAC_2_PI: f32;
const FRAC_2_SQRT_PI: f32;
const SQRT_2: f32;
const FRAC_1_SQRT_2: f32;
const E: f32;
const LOG2_E: f32;
const LOG2_10: f32;
const LOG10_E: f32;
const LOG10_2: f32;
const LN_2: f32;
const LN_10: f32;
const f64_DIGITS: u32;
const f64_EPSILON: f64;
const f64_INFINITY: f64;
const f64_MANTISSA_DIGITS: u32;
const f64_MAX: f64;
const f64_MAX_10_EXP: i32;
const f64_MAX_EXP: i32;
const f64_MIN: f64;
const f64_MIN_10_EXP: i32;
const f64_MIN_EXP: i32;
const f64_MIN_POSITIVE: f64;
const f64_NAN: f64;
const f64_NEG_INFINITY: f64;
const f64_RADIX: u32;
const consts_PI: f64;
const consts_TAU: f64;
const consts_GOLDEN_RATIO: f64;
const consts_EULER_GAMMA: f64;
const consts_FRAC_PI_2: f64;
const consts_FRAC_PI_3: f64;
const consts_FRAC_PI_4: f64;
const consts_FRAC_PI_6: f64;
const consts_FRAC_PI_8: f64;
const consts_FRAC_1_PI: f64;
const consts_FRAC_2_PI: f64;
const consts_FRAC_2_SQRT_PI: f64;
const consts_SQRT_2: f64;
const consts_FRAC_1_SQRT_2: f64;
const consts_E: f64;
const consts_LOG2_10: f64;
const consts_LOG2_E: f64;
const consts_LOG10_2: f64;
const consts_LOG10_E: f64;
const consts_LN_2: f64;
const consts_LN_10: f64;
struct Builder {  }
fn current() -> Thread;
fn available_parallelism() -> io_Result<NonZero<usize>>;
fn park_timeout(_: Duration);
fn sleep(_: Duration);
fn panicking() -> bool;
fn park();
fn park_timeout_ms(_: u32);
fn sleep_ms(_: u32);
fn spawn<F, T>(_: F) -> JoinHandle<T> where F: FnOnce() -> T;
fn yield_now();
struct ThreadId(Hidden);
struct JoinHandle<T>(Hidden);
struct AccessError {  }
struct LocalKey<T> {  }
struct Scope {  }
struct ScopedJoinHandle<T>(Hidden);
fn scope<F, T>(_: F) -> T where F: FnOnce(&Scope) -> T;
struct Thread {  }
type thread_Result<T> = Result<T, Box<(dyn Any)>>;
struct EscapeDefault(Hidden);
fn escape_default(_: u8) -> EscapeDefault;
trait AsciiExt { type Owned; fn is_ascii(&self) -> bool; fn to_ascii_uppercase(&self) -> <Self as AsciiExt>::Owned; fn to_ascii_lowercase(&self) -> <Self as AsciiExt>::Owned; fn eq_ignore_ascii_case(&self, _: &Self) -> bool; fn make_ascii_uppercase(&mut self); fn make_ascii_lowercase(&mut self); }
struct DefaultHasher(Hidden);
struct RandomState {  }
struct HashMap<K, V, S = RandomState> {  }
struct Iter<K, V> {  }
struct IterMut<K, V> {  }
struct IntoIter<K, V> {  }
struct Keys<K, V> {  }
struct Values<K, V> {  }
struct Drain<K, V> {  }
struct ExtractIf<K, V, F> {  }
struct ValuesMut<K, V> {  }
struct IntoKeys<K, V> {  }
struct IntoValues<K, V> {  }
enum Entry<K, V> { Occupied(OccupiedEntry<K, V>), Vacant(VacantEntry<K, V>) }
struct OccupiedEntry<K, V> {  }
struct VacantEntry<K, V> {  }
struct HashSet<T, S = RandomState> {  }
struct hash_set_Iter<K> {  }
struct hash_set_IntoIter<K> {  }
struct hash_set_Drain<K> {  }
struct hash_set_ExtractIf<K, F> {  }
struct Intersection<T, S> {  }
struct Difference<T, S> {  }
struct SymmetricDifference<T, S> {  }
struct Union<T, S> {  }
struct TryReserveError {  }
struct BTreeMap<K, V> {  }
struct BTreeSet<T> {  }
struct BinaryHeap<T> {  }
struct LinkedList<T> {  }
struct VecDeque<T> {  }
struct PeekMut<T: Ord> {  }
struct binary_heap_Iter<T> {  }
struct binary_heap_IntoIter<T> {  }
struct binary_heap_Drain<T> {  }
enum btree_map_Entry<K, V> { Vacant(btree_map_VacantEntry<K, V>), Occupied(btree_map_OccupiedEntry<K, V>) }
struct btree_map_OccupiedEntry<K, V> {  }
struct btree_map_VacantEntry<K, V> {  }
struct btree_map_Iter<K, V> {  }
struct btree_map_IterMut<K, V> {  }
struct btree_map_IntoIter<K, V> {  }
struct btree_map_Keys<K, V> {  }
struct btree_map_Values<K, V> {  }
struct btree_map_ValuesMut<K, V> {  }
struct btree_map_IntoKeys<K, V> {  }
struct btree_map_IntoValues<K, V> {  }
struct Range<K, V> {  }
struct RangeMut<K, V> {  }
struct btree_map_ExtractIf<K, V, R, F> {  }
struct btree_set_Iter<T> {  }
struct btree_set_IntoIter<T> {  }
struct btree_set_Range<T> {  }
struct btree_set_Difference<T> {  }
struct btree_set_SymmetricDifference<T>(Hidden);
struct btree_set_Intersection<T> {  }
struct btree_set_Union<T>(Hidden);
struct btree_set_ExtractIf<T, R, F> {  }
struct linked_list_Iter<T> {  }
struct linked_list_IterMut<T> {  }
struct linked_list_IntoIter<T> {  }
struct linked_list_ExtractIf<T, F> {  }
struct vec_deque_Drain<T> {  }
struct vec_deque_IterMut<T> {  }
struct vec_deque_IntoIter<T> {  }
struct vec_deque_Iter<T> {  }
enum Bound<T> { Included(T), Excluded(T), Unbounded }
const ARCH: &str;
const FAMILY: &str;
const OS: &str;
const DLL_PREFIX: &str;
const DLL_SUFFIX: &str;
const DLL_EXTENSION: &str;
const EXE_SUFFIX: &str;
const EXE_EXTENSION: &str;
fn current_dir() -> io_Result<PathBuf>;
fn set_current_dir<P: AsRef<Path>>(_: P) -> io_Result<()>;
struct Vars {  }
struct VarsOs {  }
fn vars() -> Vars;
fn vars_os() -> VarsOs;
fn var<K: AsRef<OsStr>>(_: K) -> Result<String, VarError>;
fn var_os<K: AsRef<OsStr>>(_: K) -> Option<OsString>;
enum VarError { NotPresent, NotUnicode(OsString) }
fn set_var<K: AsRef<OsStr>, V: AsRef<OsStr>>(_: K, _: V);
fn remove_var<K: AsRef<OsStr>>(_: K);
struct SplitPaths {  }
fn split_paths<T: AsRef<OsStr>>(_: &T) -> SplitPaths;
struct JoinPathsError {  }
fn join_paths<I, T>(_: I) -> Result<OsString, JoinPathsError> where I: IntoIterator<Item=T>, T: AsRef<OsStr>;
fn home_dir() -> Option<PathBuf>;
fn temp_dir() -> PathBuf;
fn current_exe() -> io_Result<PathBuf>;
struct Args {  }
struct ArgsOs {  }
fn args() -> Args;
fn args_os() -> ArgsOs;
trait Error: fmt_Display { fn source(&self) -> Option<&(dyn Error)>; fn description(&self) -> &str; fn cause(&self) -> Option<&(dyn Error)>; }
struct FromVecWithNulError {  }
struct IntoStringError {  }
struct CString {  }
struct NulError(Hidden, Hidden);
struct CStr {  }
struct Display {  }
struct FromBytesUntilNulError(Hidden);
enum FromBytesWithNulError { InteriorNul { position: usize }, NotNulTerminated }
struct OsString {  }
struct OsStr {  }
struct os_str_Display {  }
struct VaList {  }
enum c_void { __variant1, __variant2 }
type c_char = i8;
type c_double = f64;
type c_float = f32;
type c_int = i32;
type c_long = i64;
type c_longlong = i64;
type c_schar = i8;
type c_short = i16;
type c_uchar = u8;
type c_uint = u32;
type c_ulong = u64;
type c_ulonglong = u64;
type c_ushort = u16;
struct File {  }
enum TryLockError { Error(io_Error), WouldBlock }
struct Metadata(Hidden);
struct ReadDir(Hidden);
struct DirEntry(Hidden);
struct OpenOptions(Hidden);
struct FileTimes(Hidden);
struct Permissions(Hidden);
struct FileType(Hidden);
struct DirBuilder {  }
fn read<P: AsRef<Path>>(_: P) -> io_Result<Vec<u8>>;
fn read_to_string<P: AsRef<Path>>(_: P) -> io_Result<String>;
fn write<P: AsRef<Path>, C: AsRef<[u8]>>(_: P, _: C) -> io_Result<()>;
fn set_times<P: AsRef<Path>>(_: P, _: FileTimes) -> io_Result<()>;
fn set_times_nofollow<P: AsRef<Path>>(_: P, _: FileTimes) -> io_Result<()>;
fn remove_file<P: AsRef<Path>>(_: P) -> io_Result<()>;
fn metadata<P: AsRef<Path>>(_: P) -> io_Result<Metadata>;
fn symlink_metadata<P: AsRef<Path>>(_: P) -> io_Result<Metadata>;
fn rename<P: AsRef<Path>, Q: AsRef<Path>>(_: P, _: Q) -> io_Result<()>;
fn copy<P: AsRef<Path>, Q: AsRef<Path>>(_: P, _: Q) -> io_Result<u64>;
fn hard_link<P: AsRef<Path>, Q: AsRef<Path>>(_: P, _: Q) -> io_Result<()>;
fn soft_link<P: AsRef<Path>, Q: AsRef<Path>>(_: P, _: Q) -> io_Result<()>;
fn read_link<P: AsRef<Path>>(_: P) -> io_Result<PathBuf>;
fn canonicalize<P: AsRef<Path>>(_: P) -> io_Result<PathBuf>;
fn create_dir<P: AsRef<Path>>(_: P) -> io_Result<()>;
fn create_dir_all<P: AsRef<Path>>(_: P) -> io_Result<()>;
fn remove_dir<P: AsRef<Path>>(_: P) -> io_Result<()>;
fn remove_dir_all<P: AsRef<Path>>(_: P) -> io_Result<()>;
fn read_dir<P: AsRef<Path>>(_: P) -> io_Result<ReadDir>;
fn set_permissions<P: AsRef<Path>>(_: P, _: Permissions) -> io_Result<()>;
fn exists<P: AsRef<Path>>(_: P) -> io_Result<bool>;
struct SipHasher(Hidden);
trait Hash { fn hash<H: Hasher>(&self, _: &mut H); fn hash_slice<H: Hasher>(_: &[Self], _: &mut H); }
trait Hasher { fn finish(&self) -> u64; fn write(&mut self, _: &[u8]); fn write_u8(&mut self, _: u8); fn write_u16(&mut self, _: u16); fn write_u32(&mut self, _: u32); fn write_u64(&mut self, _: u64); fn write_u128(&mut self, _: u128); fn write_usize(&mut self, _: usize); fn write_i8(&mut self, _: i8); fn write_i16(&mut self, _: i16); fn write_i32(&mut self, _: i32); fn write_i64(&mut self, _: i64); fn write_i128(&mut self, _: i128); fn write_isize(&mut self, _: isize); }
trait BuildHasher { type Hasher: Hasher; fn build_hasher(&self) -> <Self as BuildHasher>::Hasher; fn hash_one<T>(&self, _: T) -> u64 where <Self as BuildHasher>::Hasher: Hasher; }
struct BuildHasherDefault<H>(Hidden);
trait BufRead: Read { fn fill_buf(&mut self) -> io_Result<&[u8]>; fn consume(&mut self, _: usize); fn read_until(&mut self, _: u8, _: &mut Vec<u8>) -> io_Result<usize>; fn skip_until(&mut self, _: u8) -> io_Result<usize>; fn read_line(&mut self, _: &mut String) -> io_Result<usize>; fn split(self, _: u8) -> Split<Self>; fn lines(self) -> Lines<Self>; }
trait Read { fn read(&mut self, _: &mut [u8]) -> io_Result<usize>; fn read_vectored(&mut self, _: &mut [IoSliceMut]) -> io_Result<usize>; fn read_to_end(&mut self, _: &mut Vec<u8>) -> io_Result<usize>; fn read_to_string(&mut self, _: &mut String) -> io_Result<usize>; fn read_exact(&mut self, _: &mut [u8]) -> io_Result<()>; fn by_ref(&mut self) -> &mut Self; fn bytes(self) -> Bytes<Self>; fn chain<R: Read>(self, _: R) -> Chain<Self, R>; fn take(self, _: u64) -> Take<Self>; }
trait Seek { fn seek(&mut self, _: SeekFrom) -> io_Result<u64>; fn rewind(&mut self) -> io_Result<()>; fn stream_position(&mut self) -> io_Result<u64>; fn seek_relative(&mut self, _: i64) -> io_Result<()>; }
trait Write { fn write(&mut self, _: &[u8]) -> io_Result<usize>; fn write_vectored(&mut self, _: &[IoSlice]) -> io_Result<usize>; fn flush(&mut self) -> io_Result<()>; fn write_all(&mut self, _: &[u8]) -> io_Result<()>; fn write_fmt(&mut self, _: Arguments) -> io_Result<()>; fn by_ref(&mut self) -> &mut Self; }
struct WriterPanicked {  }
fn io_read_to_string<R: Read>(_: R) -> io_Result<String>;
struct BufReader<R> {  }
struct BufWriter<W: Write> {  }
struct Bytes<R> {  }
struct Chain<T, U> {  }
struct Cursor<T> {  }
struct Empty {  }
struct io_Error {  }
enum ErrorKind { NotFound, PermissionDenied, ConnectionRefused, ConnectionReset, HostUnreachable, NetworkUnreachable, ConnectionAborted, NotConnected, AddrInUse, AddrNotAvailable, NetworkDown, BrokenPipe, AlreadyExists, WouldBlock, NotADirectory, IsADirectory, DirectoryNotEmpty, ReadOnlyFilesystem, FilesystemLoop, StaleNetworkFileHandle, InvalidInput, InvalidData, TimedOut, WriteZero, StorageFull, NotSeekable, QuotaExceeded, FileTooLarge, ResourceBusy, ExecutableFileBusy, Deadlock, CrossesDevices, TooManyLinks, InvalidFilename, ArgumentListTooLong, Interrupted, Unsupported, UnexpectedEof, OutOfMemory, InProgress, TooManyOpenFiles, InputOutputError, Other, Uncategorized }
struct IntoInnerError<W>(Hidden, Hidden);
struct LineWriter<W: Write> {  }
struct Lines<B> {  }
struct Repeat {  }
type io_Result<T> = Result<T, io_Error>;
enum SeekFrom { Start(u64), End(i64), Current(i64) }
struct Sink {  }
struct Split<B> {  }
struct Take<T> {  }
fn io_copy<R, W>(_: &mut R, _: &mut W) -> io_Result<u64> where R: Read, W: Write;
fn empty() -> Empty;
fn repeat(_: u8) -> Repeat;
fn sink() -> Sink;
struct IoSlice(Hidden);
struct IoSliceMut(Hidden);
struct PipeReader(Hidden);
struct PipeWriter(Hidden);
fn pipe() -> io_Result<(PipeReader, PipeWriter)>;
trait IsTerminal { fn is_terminal(&self) -> bool; }
struct Stderr {  }
struct StderrLock {  }
struct Stdin {  }
struct StdinLock {  }
struct Stdout {  }
struct StdoutLock {  }
fn stderr() -> Stderr;
fn stdin() -> Stdin;
fn stdout() -> Stdout;
struct AddrParseError(Hidden);
enum IpAddr { V4(Ipv4Addr), V6(Ipv6Addr) }
struct Ipv4Addr {  }
struct Ipv6Addr {  }
enum SocketAddr { V4(SocketAddrV4), V6(SocketAddrV6) }
struct SocketAddrV4 {  }
struct SocketAddrV6 {  }
trait ToSocketAddrs { type Iter: Iterator<Item=SocketAddr>; fn to_socket_addrs(&self) -> io_Result<<Self as ToSocketAddrs>::Iter>; }
struct Incoming {  }
struct TcpListener(Hidden);
struct TcpStream(Hidden);
struct UdpSocket(Hidden);
enum Shutdown { Read, Write, Both }
enum IntErrorKind { Empty, InvalidDigit, PosOverflow, NegOverflow, Zero, NotAPowerOfTwo }
struct NonZero<T>(Hidden);
struct Saturating<T>(T);
struct Wrapping<T>(T);
enum FpCategory { Nan, Infinite, Zero, Subnormal, Normal }
struct ParseFloatError {  }
struct ParseIntError {  }
struct TryFromIntError(Hidden);
type NonZeroI8 = NonZero<i8>;
type NonZeroI16 = NonZero<i16>;
type NonZeroI32 = NonZero<i32>;
type NonZeroI64 = NonZero<i64>;
type NonZeroI128 = NonZero<i128>;
type NonZeroIsize = NonZero<isize>;
type NonZeroU8 = NonZero<u8>;
type NonZeroU16 = NonZero<u16>;
type NonZeroU32 = NonZero<u32>;
type NonZeroU64 = NonZero<u64>;
type NonZeroU128 = NonZero<u128>;
type NonZeroUsize = NonZero<usize>;
type PanicInfo = PanicHookInfo;
struct PanicHookInfo {  }
struct Location {  }
struct AssertUnwindSafe<T>(T);
trait RefUnwindSafe {  }
trait UnwindSafe {  }
fn set_hook(_: Box<(dyn Fn(&PanicHookInfo))>);
fn take_hook() -> Box<(dyn Fn(&PanicHookInfo))>;
fn panic_any<M: Any>(_: M) -> !;
fn catch_unwind<F: FnOnce() -> R, R>(_: F) -> thread_Result<R>;
fn resume_unwind(_: Box<(dyn Any)>) -> !;
enum Prefix { Verbatim(&OsStr), VerbatimUNC(&OsStr, &OsStr), VerbatimDisk(u8), DeviceNS(&OsStr), UNC(&OsStr, &OsStr), Disk(u8) }
fn is_separator(_: char) -> bool;
const MAIN_SEPARATOR: char;
const MAIN_SEPARATOR_STR: &str;
struct PrefixComponent {  }
enum Component { Prefix(PrefixComponent), RootDir, CurDir, ParentDir, Normal(&OsStr) }
struct Components {  }
struct path_Iter {  }
struct Ancestors {  }
struct PathBuf {  }
struct Path {  }
struct StripPrefixError(Hidden);
struct path_Display {  }
fn absolute<P: AsRef<Path>>(_: P) -> io_Result<PathBuf>;
struct Child { stdin: Option<ChildStdin>, stdout: Option<ChildStdout>, stderr: Option<ChildStderr> }
struct ChildStdin {  }
struct ChildStdout {  }
struct ChildStderr {  }
struct Command {  }
struct CommandArgs {  }
struct CommandEnvs {  }
struct Output { status: ExitStatus, stdout: Vec<u8>, stderr: Vec<u8> }
struct Stdio(Hidden);
struct ExitStatus(Hidden);
struct ExitCode(Hidden);
fn exit(_: i32) -> !;
fn abort() -> !;
fn id() -> u32;
trait Termination { fn report(self) -> ExitCode; }
struct Receiver<T> {  }
struct mpsc_Iter<T> {  }
struct TryIter<T> {  }
struct mpsc_IntoIter<T> {  }
struct Sender<T> {  }
struct SyncSender<T> {  }
struct SendError<T>(T);
struct RecvError {  }
enum TryRecvError { Empty, Disconnected }
enum RecvTimeoutError { Timeout, Disconnected }
enum TrySendError<T> { Full(T), Disconnected(T) }
fn channel<T>() -> (Sender<T>, Receiver<T>);
fn sync_channel<T>(_: usize) -> (SyncSender<T>, Receiver<T>);
struct SyncView<T> {  }
type AtomicBool = Atomic<bool>;
struct Atomic<T> {  }
type AtomicPtr<T> = Atomic<*mut T>;
enum Ordering { Relaxed, Release, Acquire, AcqRel, SeqCst }
const ATOMIC_BOOL_INIT: AtomicBool;
type AtomicI8 = Atomic<i8>;
type AtomicU8 = Atomic<u8>;
type AtomicI16 = Atomic<i16>;
type AtomicU16 = Atomic<u16>;
type AtomicI32 = Atomic<i32>;
type AtomicU32 = Atomic<u32>;
type AtomicI64 = Atomic<i64>;
type AtomicU64 = Atomic<u64>;
type AtomicIsize = Atomic<isize>;
type AtomicUsize = Atomic<usize>;
const ATOMIC_ISIZE_INIT: AtomicIsize;
const ATOMIC_USIZE_INIT: AtomicUsize;
fn fence(_: Ordering);
fn compiler_fence(_: Ordering);
fn spin_loop_hint();
struct Arc<T> {  }
struct Weak<T> {  }
struct Once {  }
struct OnceState {  }
const ONCE_INIT: Once;
struct Barrier {  }
struct BarrierWaitResult(Hidden);
struct LazyLock<T, F = fn() -> T> {  }
struct OnceLock<T> {  }
type LockResult<T> = Result<T, PoisonError<T>>;
struct PoisonError<T> {  }
enum sync_TryLockError<T> { Poisoned(PoisonError<T>), WouldBlock }
type TryLockResult<Guard> = Result<Guard, sync_TryLockError<Guard>>;
struct Mutex<T> {  }
struct MutexGuard<T> {  }
struct RwLock<T> {  }
struct RwLockReadGuard<T> {  }
struct RwLockWriteGuard<T> {  }
struct Condvar {  }
struct WaitTimeoutResult(Hidden);
struct Duration {  }
struct TryFromFloatSecsError {  }
struct Instant {  }
struct SystemTime(Hidden);
struct SystemTimeError(Hidden);
const UNIX_EPOCH: SystemTime;
trait Wake { fn wake(self: Arc<Self>); fn wake_by_ref(self: &Arc<Self>); }
enum Poll<T> { Ready(T), Pending }
struct Context {  }
struct RawWaker {  }
struct RawWakerVTable {  }
struct Waker {  }
struct System {  }
struct Global {  }
fn alloc(_: Layout) -> *mut u8;
fn dealloc(_: *mut u8, _: Layout);
fn realloc(_: *mut u8, _: Layout, _: usize) -> *mut u8;
fn alloc_zeroed(_: Layout) -> *mut u8;
fn handle_alloc_error(_: Layout) -> !;
trait GlobalAlloc { fn alloc(&self, _: Layout) -> *mut u8; fn dealloc(&self, _: *mut u8, _: Layout); fn alloc_zeroed(&self, _: Layout) -> *mut u8; fn realloc(&self, _: *mut u8, _: Layout, _: usize) -> *mut u8; }
struct Layout {  }
type LayoutErr = LayoutError;
struct LayoutError {  }
struct AllocError {  }
trait Allocator { fn allocate(&self, _: Layout) -> Result<NonNull<[u8]>, AllocError>; fn allocate_zeroed(&self, _: Layout) -> Result<NonNull<[u8]>, AllocError>; fn deallocate(&self, _: NonNull<u8>, _: Layout); fn grow(&self, _: NonNull<u8>, _: Layout, _: Layout) -> Result<NonNull<[u8]>, AllocError>; fn grow_zeroed(&self, _: NonNull<u8>, _: Layout, _: Layout) -> Result<NonNull<[u8]>, AllocError>; fn shrink(&self, _: NonNull<u8>, _: Layout, _: Layout) -> Result<NonNull<[u8]>, AllocError>; }
trait Any { fn type_id(&self) -> TypeId; }
struct TypeId {  }
fn type_name<T>() -> &str;
fn type_name_of_val<T>(_: &T) -> &str;
struct array_IntoIter<T, const N: usize> {  }
fn array_repeat<T: Clone, const N: usize>(_: T) -> [T; N];
fn from_fn<T, const N: usize, F>(_: F) -> [T; N] where F: FnMut(usize) -> T;
fn from_ref<T>(_: &T) -> &[T; 1];
fn from_mut<T>(_: &mut T) -> &mut [T; 1];
struct TryFromSliceError(Hidden);
struct LazyCell<T, F = fn() -> T> {  }
struct OnceCell<T> {  }
struct Cell<T> {  }
struct RefCell<T> {  }
struct BorrowError {  }
struct BorrowMutError {  }
struct Ref<T> {  }
struct RefMut<T> {  }
struct UnsafeCell<T> {  }
struct CharTryFromError(Hidden);
struct ParseCharError {  }
struct DecodeUtf16<I> {  }
struct DecodeUtf16Error {  }
const char_MAX: char;
const REPLACEMENT_CHARACTER: char;
const UNICODE_VERSION: (u8, u8, u8);
fn decode_utf16<I: IntoIterator<Item=u16>>(_: I) -> DecodeUtf16<<I as IntoIterator>::IntoIter>;
fn from_u32(_: u32) -> Option<char>;
fn from_u32_unchecked(_: u32) -> char;
fn from_digit(_: u32, _: u32) -> Option<char>;
struct EscapeUnicode(Hidden);
struct char_EscapeDefault(Hidden);
struct EscapeDebug(Hidden);
struct ToUppercase(Hidden);
struct ToTitlecase(Hidden);
struct ToLowercase(Hidden);
struct TryFromCharError(Hidden);
enum cmp_Ordering { Less, Equal, Greater }
struct Reverse<T>(T);
fn min<T: Ord>(_: T, _: T) -> T;
fn min_by<T, F: FnOnce(&T, &T) -> cmp_Ordering>(_: T, _: T, _: F) -> T;
fn min_by_key<T, F, K>(_: T, _: T, _: F) -> T where F: FnMut(&T) -> K, K: Ord;
fn max<T: Ord>(_: T, _: T) -> T;
fn max_by<T, F: FnOnce(&T, &T) -> cmp_Ordering>(_: T, _: T, _: F) -> T;
fn max_by_key<T, F, K>(_: T, _: T, _: F) -> T where F: FnMut(&T) -> K, K: Ord;
fn identity<T>(_: T) -> T;
type Infallible = !;
struct Pending<T> {  }
fn pending<T>() -> Pending<T>;
struct PollFn<F> {  }
fn poll_fn<T, F>(_: F) -> PollFn<F> where F: FnMut(&mut Context) -> Poll<T>;
struct Ready<T>(Hidden);
fn ready<T>(_: T) -> Ready<T>;
fn unreachable_unchecked() -> !;
fn assert_unchecked(_: bool);
fn spin_loop();
fn black_box<T>(_: T) -> T;
fn cold_path();
fn select_unpredictable<T>(_: bool, _: T, _: T) -> T;
const i8_MIN: i8;
const i8_MAX: i8;
const i16_MIN: i16;
const i16_MAX: i16;
const i32_MIN: i32;
const i32_MAX: i32;
const i64_MIN: i64;
const i64_MAX: i64;
const i128_MIN: i128;
const i128_MAX: i128;
const isize_MIN: isize;
const isize_MAX: isize;
struct Cloned<I> {  }
struct Copied<I> {  }
struct Flatten<I: Iterator<Item: IntoIterator>> {  }
struct MapWhile<I, P> {  }
struct StepBy<I> {  }
fn chain<A, B>(_: A, _: B) -> iter_Chain<<A as IntoIterator>::IntoIter, <B as IntoIterator>::IntoIter> where A: IntoIterator, B: IntoIterator<Item=<A as IntoIterator>::Item>;
fn zip<A, B>(_: A, _: B) -> Zip<<A as IntoIterator>::IntoIter, <B as IntoIterator>::IntoIter> where A: IntoIterator, B: IntoIterator;
struct iter_Chain<A, B> {  }
struct Cycle<I> {  }
struct Enumerate<I> {  }
struct Filter<I, P> {  }
struct FilterMap<I, F> {  }
struct FlatMap<I, U: IntoIterator, F> {  }
struct Fuse<I> {  }
struct Inspect<I, F> {  }
struct Map<I, F> {  }
struct Peekable<I: Iterator> {  }
struct Rev<T> {  }
struct Scan<I, St, F> {  }
struct Skip<I> {  }
struct SkipWhile<I, P> {  }
struct iter_Take<I> {  }
struct TakeWhile<I, P> {  }
struct Zip<A, B> {  }
struct iter_Empty<T>(Hidden);
fn iter_empty<T>() -> iter_Empty<T>;
struct FromFn<F>(Hidden);
fn iter_from_fn<T, F>(_: F) -> FromFn<F> where F: FnMut() -> Option<T>;
struct iter_Once<T> {  }
fn once<T>(_: T) -> iter_Once<T>;
struct OnceWith<F> {  }
fn once_with<A, F: FnOnce() -> A>(_: F) -> OnceWith<F>;
struct iter_Repeat<A> {  }
fn iter_repeat<T: Clone>(_: T) -> iter_Repeat<T>;
struct RepeatN<A> {  }
fn repeat_n<T: Clone>(_: T, _: usize) -> RepeatN<T>;
struct RepeatWith<F> {  }
fn repeat_with<A, F: FnMut() -> A>(_: F) -> RepeatWith<F>;
struct Successors<T, F> {  }
fn successors<T, F>(_: Option<T>, _: F) -> Successors<T, F> where F: FnMut(&T) -> Option<T>;
trait FusedIterator: Iterator {  }
trait Product<A = Self> { fn product<I: Iterator<Item=A>>(_: I) -> Self; }
trait Sum<A = Self> { fn sum<I: Iterator<Item=A>>(_: I) -> Self; }
struct PhantomData<T> {  }
struct PhantomPinned {  }
struct Alignment {  }
struct ManuallyDrop<T> {  }
struct MaybeUninit<T> {  }
struct DropGuard<T, F> {  }
fn transmute<Src, Dst>(_: Src) -> Dst;
fn forget<T>(_: T);
fn size_of_val_raw<T>(_: *const T) -> usize;
fn min_align_of<T>() -> usize;
fn min_align_of_val<T>(_: &T) -> usize;
fn align_of_val_raw<T>(_: *const T) -> usize;
fn needs_drop<T>() -> bool;
fn zeroed<T>() -> T;
fn uninitialized<T>() -> T;
fn swap<T>(_: &mut T, _: &mut T);
fn take<T: Default>(_: &mut T) -> T;
fn replace<T>(_: &mut T, _: T) -> T;
fn transmute_copy<Src, Dst>(_: &Src) -> Dst;
struct Discriminant<T>(Hidden);
fn discriminant<T>(_: &T) -> Discriminant<T>;
fn conjure_zst<T>() -> T;
trait Add<Rhs = Self> { type Output; fn add(self, _: Rhs) -> <Self as Add>::Output; }
trait Div<Rhs = Self> { type Output; fn div(self, _: Rhs) -> <Self as Div>::Output; }
trait Mul<Rhs = Self> { type Output; fn mul(self, _: Rhs) -> <Self as Mul>::Output; }
trait Neg { type Output; fn neg(self) -> <Self as Neg>::Output; }
trait Rem<Rhs = Self> { type Output; fn rem(self, _: Rhs) -> <Self as Rem>::Output; }
trait Sub<Rhs = Self> { type Output; fn sub(self, _: Rhs) -> <Self as Sub>::Output; }
trait AddAssign<Rhs = Self> { fn add_assign(&mut self, _: Rhs); }
trait DivAssign<Rhs = Self> { fn div_assign(&mut self, _: Rhs); }
trait MulAssign<Rhs = Self> { fn mul_assign(&mut self, _: Rhs); }
trait RemAssign<Rhs = Self> { fn rem_assign(&mut self, _: Rhs); }
trait SubAssign<Rhs = Self> { fn sub_assign(&mut self, _: Rhs); }
trait BitAnd<Rhs = Self> { type Output; fn bitand(self, _: Rhs) -> <Self as BitAnd>::Output; }
trait BitOr<Rhs = Self> { type Output; fn bitor(self, _: Rhs) -> <Self as BitOr>::Output; }
trait BitXor<Rhs = Self> { type Output; fn bitxor(self, _: Rhs) -> <Self as BitXor>::Output; }
trait Not { type Output; fn not(self) -> <Self as Not>::Output; }
trait Shl<Rhs = Self> { type Output; fn shl(self, _: Rhs) -> <Self as Shl>::Output; }
trait Shr<Rhs = Self> { type Output; fn shr(self, _: Rhs) -> <Self as Shr>::Output; }
trait BitAndAssign<Rhs = Self> { fn bitand_assign(&mut self, _: Rhs); }
trait BitOrAssign<Rhs = Self> { fn bitor_assign(&mut self, _: Rhs); }
trait BitXorAssign<Rhs = Self> { fn bitxor_assign(&mut self, _: Rhs); }
trait ShlAssign<Rhs = Self> { fn shl_assign(&mut self, _: Rhs); }
trait ShrAssign<Rhs = Self> { fn shr_assign(&mut self, _: Rhs); }
enum ControlFlow<B, C = ()> { Continue(C), Break(B) }
trait Deref { type Target; fn deref(&self) -> &<Self as Deref>::Target; }
trait DerefMut: Deref { fn deref_mut(&mut self) -> &mut <Self as Deref>::Target; }
trait Index<Idx> { type Output; fn index(&self, _: Idx) -> &<Self as Index<Self>>::Output; }
trait IndexMut<Idx>: Index<Idx> { fn index_mut(&mut self, _: Idx) -> &mut <Self as Index<Self>>::Output; }
trait RangeBounds<T> { fn start_bound(&self) -> Bound<&T>; fn end_bound(&self) -> Bound<&T>; fn contains<U>(&self, _: &U) -> bool where T: PartialOrd<U>, U: PartialOrd<T>; }
struct RangeInclusive<Idx> {  }
struct RangeToInclusive<Idx> { end: Idx }
struct ops_Range<Idx> { start: Idx, end: Idx }
struct RangeFrom<Idx> { start: Idx }
struct RangeFull {  }
struct RangeTo<Idx> { end: Idx }
struct option_Iter<A> {  }
struct option_IterMut<A> {  }
struct option_IntoIter<A> {  }
struct Pin<Ptr> {  }
struct NonNull<T> {  }
fn copy_nonoverlapping<T>(_: *const T, _: *mut T, _: usize);
fn ptr_copy<T>(_: *const T, _: *mut T, _: usize);
fn write_bytes<T>(_: *mut T, _: u8, _: usize);
fn drop_in_place<T>(_: *mut T);
fn null<T>() -> *const T;
fn null_mut<T>() -> *mut T;
fn without_provenance<T>(_: usize) -> *const T;
fn dangling<T>() -> *const T;
fn without_provenance_mut<T>(_: usize) -> *mut T;
fn dangling_mut<T>() -> *mut T;
fn with_exposed_provenance<T>(_: usize) -> *const T;
fn with_exposed_provenance_mut<T>(_: usize) -> *mut T;
fn ptr_from_ref<T>(_: &T) -> *const T;
fn ptr_from_mut<T>(_: &mut T) -> *mut T;
fn slice_from_raw_parts<T>(_: *const T, _: usize) -> *const [T];
fn slice_from_raw_parts_mut<T>(_: *mut T, _: usize) -> *mut [T];
fn ptr_swap<T>(_: *mut T, _: *mut T);
fn swap_nonoverlapping<T>(_: *mut T, _: *mut T, _: usize);
fn ptr_replace<T>(_: *mut T, _: T) -> T;
fn ptr_read<T>(_: *const T) -> T;
fn read_unaligned<T>(_: *const T) -> T;
fn ptr_write<T>(_: *mut T, _: T);
fn write_unaligned<T>(_: *mut T, _: T);
fn read_volatile<T>(_: *const T) -> T;
fn write_volatile<T>(_: *mut T, _: T);
fn eq<T>(_: *const T, _: *const T) -> bool;
fn addr_eq<T, U>(_: *const T, _: *const U) -> bool;
fn fn_addr_eq<T, U>(_: T, _: U) -> bool;
fn hash<T, S: Hasher>(_: *const T, _: &mut S);
struct RangeFromIter<A> {  }
struct RangeInclusiveIter<A>(Hidden);
struct RangeIter<A>(Hidden);
struct range_Range<Idx> { start: Idx, end: Idx }
struct range_RangeInclusive<Idx> { start: Idx, last: Idx }
struct range_RangeFrom<Idx> { start: Idx }
struct range_RangeToInclusive<Idx> { last: Idx }
struct result_Iter<T> {  }
struct result_IterMut<T> {  }
struct result_IntoIter<T> {  }
const u8_MIN: u8;
const u8_MAX: u8;
const u16_MIN: u16;
const u16_MAX: u16;
const u32_MIN: u32;
const u32_MAX: u32;
const u64_MIN: u64;
const u64_MAX: u64;
const u128_MIN: u128;
const u128_MAX: u128;
const usize_MIN: usize;
const usize_MAX: usize;
trait Borrow<Borrowed> { fn borrow(&self) -> &Borrowed; }
trait BorrowMut<Borrowed>: Borrow<Borrowed> { fn borrow_mut(&mut self) -> &mut Borrowed; }
enum Cow<B> { Borrowed(&B), Owned(<B as ToOwned>::Owned) }
struct BoxedArrayIntoIter<T, const N: usize> {  }
enum fmt_Alignment { Left, Right, Center }
struct fmt_Error {  }
struct NumBuffer<T> {  }
struct Arguments {  }
fn fmt_write(_: &mut (dyn fmt_Write), _: Arguments) -> fmt_Result;
trait Binary { fn fmt(&self, _: &mut Formatter) -> fmt_Result; }
trait Octal { fn fmt(&self, _: &mut Formatter) -> fmt_Result; }
trait Debug { fn fmt(&self, _: &mut Formatter) -> fmt_Result; }
trait fmt_Display { fn fmt(&self, _: &mut Formatter) -> fmt_Result; }
struct DebugList {  }
struct DebugMap {  }
struct DebugSet {  }
struct DebugStruct {  }
struct DebugTuple {  }
struct Formatter {  }
type fmt_Result = Result<(), fmt_Error>;
trait fmt_Write { fn write_str(&mut self, _: &str) -> fmt_Result; fn write_char(&mut self, _: char) -> fmt_Result; fn write_fmt(&mut self, _: Arguments) -> fmt_Result; }
struct fmt_FromFn<F>(Hidden);
fn fmt_from_fn<F: Fn(&mut Formatter) -> fmt_Result>(_: F) -> fmt_FromFn<F>;
trait LowerExp { fn fmt(&self, _: &mut Formatter) -> fmt_Result; }
trait UpperExp { fn fmt(&self, _: &mut Formatter) -> fmt_Result; }
trait LowerHex { fn fmt(&self, _: &mut Formatter) -> fmt_Result; }
trait Pointer { fn fmt(&self, _: &mut Formatter) -> fmt_Result; }
trait UpperHex { fn fmt(&self, _: &mut Formatter) -> fmt_Result; }
fn format(_: Arguments) -> String;
struct Rc<T> {  }
struct rc_Weak<T> {  }
struct ArrayWindows<T, const N: usize> {  }
struct EscapeAscii {  }
enum GetDisjointMutError { IndexOutOfBounds, OverlappingIndices }
trait SliceIndex<T> { type Output; }
struct ChunkBy<T, P> {  }
struct ChunkByMut<T, P> {  }
struct Chunks<T> {  }
struct Windows<T> {  }
struct ChunksExact<T> {  }
struct ChunksExactMut<T> {  }
struct ChunksMut<T> {  }
struct slice_Split<T, P> {  }
struct SplitMut<T, P> {  }
struct slice_Iter<T> {  }
struct slice_IterMut<T> {  }
struct RChunks<T> {  }
struct RChunksExact<T> {  }
struct RChunksExactMut<T> {  }
struct RChunksMut<T> {  }
struct RSplit<T, P> {  }
struct RSplitMut<T, P> {  }
struct RSplitN<T, P> {  }
struct RSplitNMut<T, P> {  }
struct SplitN<T, P> {  }
struct SplitNMut<T, P> {  }
struct SplitInclusive<T, P> {  }
struct SplitInclusiveMut<T, P> {  }
fn slice_from_mut<T>(_: &mut T) -> &mut [T];
fn slice_from_ref<T>(_: &T) -> &[T];
fn from_raw_parts<T>(_: *const T, _: usize) -> &[T];
fn from_raw_parts_mut<T>(_: *mut T, _: usize) -> &mut [T];
struct EncodeUtf16 {  }
struct SplitAsciiWhitespace {  }
struct str_SplitInclusive<P>(Hidden);
struct SplitWhitespace {  }
struct str_Bytes(Hidden);
struct CharIndices {  }
struct Chars {  }
fn from_utf8(_: &[u8]) -> Result<&str, Utf8Error>;
fn from_utf8_mut(_: &mut [u8]) -> Result<&mut str, Utf8Error>;
struct str_EscapeDebug {  }
struct str_EscapeDefault {  }
struct str_EscapeUnicode {  }
trait FromStr { type Err; fn from_str(_: &str) -> Result<Self, <Self as FromStr>::Err>; }
struct Utf8Error {  }
struct str_Lines(Hidden);
struct LinesAny(Hidden);
struct MatchIndices<P>(Hidden);
struct RMatchIndices<P>(Hidden);
struct Matches<P>(Hidden);
struct RMatches<P>(Hidden);
struct ParseBoolError {  }
fn from_utf8_unchecked(_: &[u8]) -> &str;
fn from_utf8_unchecked_mut(_: &mut [u8]) -> &mut str;
struct str_RSplit<P>(Hidden);
struct str_Split<P>(Hidden);
struct str_RSplitN<P>(Hidden);
struct str_SplitN<P>(Hidden);
struct RSplitTerminator<P>(Hidden);
struct SplitTerminator<P>(Hidden);
struct Utf8Chunk {  }
struct Utf8Chunks {  }
fn from_boxed_utf8_unchecked(_: Box<[u8]>) -> Box<str>;
struct FromUtf8Error {  }
struct FromUtf16Error {  }
type ParseError = !;
struct IntoChars {  }
struct string_Drain {  }
struct vec_ExtractIf<T, F> {  }
struct Splice<I: Iterator> {  }
struct vec_Drain<T> {  }
struct vec_IntoIter<T> {  }
fn from_elem<T: Clone>(_: T, _: usize) -> Vec<T>;
struct panic_PanicInfo {  }
struct PanicMessage {  }
impl Ord for TypeId {  }
impl TryFrom<&i128> for &NonZero<i128> { type Error = TryFromIntError; }
impl<I: Clone, P: Clone> Clone for SkipWhile<I, P> {  }
impl<T> RangeBounds<T> for range_RangeFrom<T> {  }
impl<B, C> ControlFlow<B, C> { fn is_break(&self) -> bool; fn is_continue(&self) -> bool; fn break_value(self) -> Option<B>; fn break_ok(self) -> Result<B, C>; fn map_break<T, F>(self, _: F) -> ControlFlow<T, C> where F: FnOnce(B) -> T; fn continue_value(self) -> Option<C>; fn continue_ok(self) -> Result<C, B>; fn map_continue<T, F>(self, _: F) -> ControlFlow<B, T> where F: FnOnce(C) -> T; }
impl Clone for AllocError {  }
impl Saturating<u16> { const MIN: Self; const MAX: Self; const BITS: u32; fn count_ones(self) -> u32; fn count_zeros(self) -> u32; fn trailing_zeros(self) -> u32; fn rotate_left(self, _: u32) -> Self; fn rotate_right(self, _: u32) -> Self; fn swap_bytes(self) -> Self; fn reverse_bits(self) -> Self; fn from_be(_: Self) -> Self; fn from_le(_: Self) -> Self; fn to_be(self) -> Self; fn to_le(self) -> Self; fn pow(self, _: u32) -> Self; }
impl<T> Default for [T; 26] where T: Default {  }
impl<T> SyncView<T> { fn as_pin_ref(self: Pin<&Self>) -> Pin<&T>; }
impl<T> From<[T; 9]> for (T, T, T, T, T, T, T, T, T) {  }
impl PartialOrd for i16 {  }
impl TryFrom<NonZero<isize>> for NonZero<i16> { type Error = TryFromIntError; }
impl<T: Seek> Seek for Take<T> {  }
impl<F, Args> FnMut<Args> for SyncView<F> where F: FnMut<Args> {  }
impl<T, P> DoubleEndedIterator for ChunkByMut<T, P> where P: FnMut(&T, &T) -> bool {  }
impl<T: PartialOrd> PartialOrd for Saturating<T> {  }
impl Clone for bool {  }
impl<T> BitOr<T> for NonZero<T> where T: BitOr<Output=T> { type Output = NonZero<T>; }
impl<A: Clone, B: Clone> Clone for Zip<A, B> {  }
impl<T, P> Iterator for ChunkByMut<T, P> where P: FnMut(&T, &T) -> bool { type Item = &mut [T]; }
impl<T> ExactSizeIterator for iter_Empty<T> {  }
impl<A: Clone> DoubleEndedIterator for iter_Repeat<A> {  }
impl DoubleEndedIterator for ToUppercase {  }
impl<T> Default for [T; 20] where T: Default {  }
impl Wrapping<i128> { fn reverse_bits(self) -> Self; }
impl<T> From<[T; 12]> for (T, T, T, T, T, T, T, T, T, T, T, T) {  }
impl<T> ExactSizeIterator for ChunksExactMut<T> {  }
impl<T> Iterator for ChunksMut<T> { type Item = &mut [T]; }
impl fmt_Write for Formatter {  }
impl BitOr for Ipv4Addr { type Output = Ipv4Addr; }
impl SliceIndex<str> for RangeToInclusive<usize> { type Output = str; }
impl<P> Iterator for str_SplitInclusive<P> { type Item = &str; }
impl<T> ExactSizeIterator for iter_Once<T> {  }
impl u8 { const MIN: Self; const MAX: Self; const BITS: u32; fn count_ones(self) -> u32; fn count_zeros(self) -> u32; fn leading_zeros(self) -> u32; fn trailing_zeros(self) -> u32; fn leading_ones(self) -> u32; fn trailing_ones(self) -> u32; fn bit_width(self) -> u32; fn isolate_highest_one(self) -> Self; fn isolate_lowest_one(self) -> Self; fn highest_one(self) -> Option<u32>; fn lowest_one(self) -> Option<u32>; fn cast_signed(self) -> i8; fn rotate_left(self, _: u32) -> Self; fn rotate_right(self, _: u32) -> Self; fn funnel_shl(self, _: Self, _: u32) -> Self; fn funnel_shr(self, _: Self, _: u32) -> Self; fn unchecked_funnel_shl(self, _: Self, _: u32) -> Self; fn unchecked_funnel_shr(self, _: Self, _: u32) -> Self; fn swap_bytes(self) -> Self; fn reverse_bits(self) -> Self; fn from_be(_: Self) -> Self; fn from_le(_: Self) -> Self; fn to_be(self) -> Self; fn to_le(self) -> Self; fn checked_add(self, _: Self) -> Option<Self>; fn strict_add(self, _: Self) -> Self; fn unchecked_add(self, _: Self) -> Self; fn checked_add_signed(self, _: i8) -> Option<Self>; fn strict_add_signed(self, _: i8) -> Self; fn checked_sub(self, _: Self) -> Option<Self>; fn strict_sub(self, _: Self) -> Self; fn unchecked_sub(self, _: Self) -> Self; fn checked_sub_signed(self, _: i8) -> Option<Self>; fn strict_sub_signed(self, _: i8) -> Self; fn checked_signed_diff(self, _: Self) -> Option<i8>; fn checked_mul(self, _: Self) -> Option<Self>; fn strict_mul(self, _: Self) -> Self; fn unchecked_mul(self, _: Self) -> Self; fn checked_div(self, _: Self) -> Option<Self>; fn strict_div(self, _: Self) -> Self; fn checked_div_euclid(self, _: Self) -> Option<Self>; fn strict_div_euclid(self, _: Self) -> Self; fn checked_rem(self, _: Self) -> Option<Self>; fn strict_rem(self, _: Self) -> Self; fn checked_rem_euclid(self, _: Self) -> Option<Self>; fn strict_rem_euclid(self, _: Self) -> Self; fn ilog(self, _: Self) -> u32; fn ilog2(self) -> u32; fn ilog10(self) -> u32; fn checked_ilog(self, _: Self) -> Option<u32>; fn checked_ilog2(self) -> Option<u32>; fn checked_ilog10(self) -> Option<u32>; fn checked_neg(self) -> Option<Self>; fn strict_neg(self) -> Self; fn checked_shl(self, _: u32) -> Option<Self>; fn strict_shl(self, _: u32) -> Self; fn unchecked_shl(self, _: u32) -> Self; fn unbounded_shl(self, _: u32) -> u8; fn checked_shr(self, _: u32) -> Option<Self>; fn strict_shr(self, _: u32) -> Self; fn unchecked_shr(self, _: u32) -> Self; fn unbounded_shr(self, _: u32) -> u8; fn checked_pow(self, _: u32) -> Option<Self>; fn strict_pow(self, _: u32) -> Self; fn saturating_add(self, _: Self) -> Self; fn saturating_add_signed(self, _: i8) -> Self; fn saturating_sub(self, _: Self) -> Self; fn saturating_sub_signed(self, _: i8) -> Self; fn saturating_mul(self, _: Self) -> Self; fn saturating_div(self, _: Self) -> Self; fn saturating_pow(self, _: u32) -> Self; fn wrapping_add(self, _: Self) -> Self; fn wrapping_add_signed(self, _: i8) -> Self; fn wrapping_sub(self, _: Self) -> Self; fn wrapping_sub_signed(self, _: i8) -> Self; fn wrapping_mul(self, _: Self) -> Self; fn wrapping_div(self, _: Self) -> Self; fn wrapping_div_euclid(self, _: Self) -> Self; fn wrapping_rem(self, _: Self) -> Self; fn wrapping_rem_euclid(self, _: Self) -> Self; fn wrapping_neg(self) -> Self; fn wrapping_shl(self, _: u32) -> Self; fn wrapping_shr(self, _: u32) -> Self; fn wrapping_pow(self, _: u32) -> Self; fn overflowing_add(self, _: Self) -> (Self, bool); fn carrying_add(self, _: Self, _: bool) -> (Self, bool); fn overflowing_add_signed(self, _: i8) -> (Self, bool); fn overflowing_sub(self, _: Self) -> (Self, bool); fn borrowing_sub(self, _: Self, _: bool) -> (Self, bool); fn overflowing_sub_signed(self, _: i8) -> (Self, bool); fn abs_diff(self, _: Self) -> Self; fn overflowing_mul(self, _: Self) -> (Self, bool); fn carrying_mul(self, _: Self, _: Self) -> (Self, Self); fn carrying_mul_add(self, _: Self, _: Self, _: Self) -> (Self, Self); fn overflowing_div(self, _: Self) -> (Self, bool); fn overflowing_div_euclid(self, _: Self) -> (Self, bool); fn overflowing_rem(self, _: Self) -> (Self, bool); fn overflowing_rem_euclid(self, _: Self) -> (Self, bool); fn overflowing_neg(self) -> (Self, bool); fn overflowing_shl(self, _: u32) -> (Self, bool); fn overflowing_shr(self, _: u32) -> (Self, bool); fn overflowing_pow(self, _: u32) -> (Self, bool); fn pow(self, _: u32) -> Self; fn isqrt(self) -> Self; fn div_euclid(self, _: Self) -> Self; fn rem_euclid(self, _: Self) -> Self; fn div_ceil(self, _: Self) -> Self; fn next_multiple_of(self, _: Self) -> Self; fn checked_next_multiple_of(self, _: Self) -> Option<Self>; fn is_multiple_of(self, _: Self) -> bool; fn is_power_of_two(self) -> bool; fn next_power_of_two(self) -> Self; fn checked_next_power_of_two(self) -> Option<Self>; fn to_be_bytes(self) -> [u8; 1]; fn to_le_bytes(self) -> [u8; 1]; fn to_ne_bytes(self) -> [u8; 1]; fn from_be_bytes(_: [u8; 1]) -> Self; fn from_le_bytes(_: [u8; 1]) -> Self; fn from_ne_bytes(_: [u8; 1]) -> Self; fn min_value() -> Self; fn max_value() -> Self; fn midpoint(self, _: u8) -> u8; fn is_ascii(&self) -> bool; fn to_ascii_uppercase(&self) -> u8; fn to_ascii_lowercase(&self) -> u8; fn eq_ignore_ascii_case(&self, _: &u8) -> bool; fn make_ascii_uppercase(&mut self); fn make_ascii_lowercase(&mut self); fn is_ascii_alphabetic(&self) -> bool; fn is_ascii_uppercase(&self) -> bool; fn is_ascii_lowercase(&self) -> bool; fn is_ascii_alphanumeric(&self) -> bool; fn is_ascii_digit(&self) -> bool; fn is_ascii_hexdigit(&self) -> bool; fn is_ascii_punctuation(&self) -> bool; fn is_ascii_graphic(&self) -> bool; fn is_ascii_whitespace(&self) -> bool; fn is_ascii_control(&self) -> bool; fn escape_ascii(self) -> EscapeDefault; }
impl<T: PartialOrd> PartialOrd for (T,) {  }
impl<T: fmt_Display> fmt_Display for RefMut<T> {  }
impl TryFrom<NonZero<u8>> for NonZero<i8> { type Error = TryFromIntError; }
impl Iterator for char_EscapeDefault { type Item = char; }
impl From<u32> for AtomicU32 {  }
impl<T> Option<T> { fn is_some(&self) -> bool; fn is_some_and(self, _: impl FnOnce(T) -> bool) -> bool; fn is_none(&self) -> bool; fn is_none_or(self, _: impl FnOnce(T) -> bool) -> bool; fn as_ref(&self) -> Option<&T>; fn as_mut(&mut self) -> Option<&mut T>; fn as_pin_ref(self: Pin<&Self>) -> Option<Pin<&T>>; fn as_pin_mut(self: Pin<&mut Self>) -> Option<Pin<&mut T>>; fn as_slice(&self) -> &[T]; fn as_mut_slice(&mut self) -> &mut [T]; fn expect(self, _: &str) -> T; fn unwrap(self) -> T; fn unwrap_or(self, _: T) -> T; fn unwrap_or_else<F>(self, _: F) -> T where F: FnOnce() -> T; fn unwrap_or_default(self) -> T where T: Default; fn unwrap_unchecked(self) -> T; fn map<U, F>(self, _: F) -> Option<U> where F: FnOnce(T) -> U; fn inspect<F>(self, _: F) -> Self where F: FnOnce(&T); fn map_or<U, F>(self, _: U, _: F) -> U where F: FnOnce(T) -> U; fn map_or_else<U, D, F>(self, _: D, _: F) -> U where D: FnOnce() -> U, F: FnOnce(T) -> U; fn map_or_default<U, F>(self, _: F) -> U where U: Default, F: FnOnce(T) -> U; fn ok_or<E>(self, _: E) -> Result<T, E>; fn ok_or_else<E, F>(self, _: F) -> Result<T, E> where F: FnOnce() -> E; fn as_deref(&self) -> Option<&<T as Deref>::Target> where T: Deref; fn as_deref_mut(&mut self) -> Option<&mut <T as Deref>::Target> where T: DerefMut; fn iter(&self) -> option_Iter<T>; fn iter_mut(&mut self) -> option_IterMut<T>; fn and<U>(self, _: Option<U>) -> Option<U>; fn and_then<U, F>(self, _: F) -> Option<U> where F: FnOnce(T) -> Option<U>; fn filter<P>(self, _: P) -> Self where P: FnOnce(&T) -> bool; fn or(self, _: Option<T>) -> Option<T>; fn or_else<F>(self, _: F) -> Option<T> where F: FnOnce() -> Option<T>; fn xor(self, _: Option<T>) -> Option<T>; fn insert(&mut self, _: T) -> &mut T; fn get_or_insert(&mut self, _: T) -> &mut T; fn get_or_insert_default(&mut self) -> &mut T where T: Default; fn get_or_insert_with<F>(&mut self, _: F) -> &mut T where F: FnOnce() -> T; fn take(&mut self) -> Option<T>; fn take_if<P>(&mut self, _: P) -> Option<T> where P: FnOnce(&mut T) -> bool; fn replace(&mut self, _: T) -> Option<T>; fn zip<U>(self, _: Option<U>) -> Option<(T, U)>; }
impl ExactSizeIterator for ops_Range<NonZero<u8>> {  }
impl Ord for Ipv6Addr {  }
impl<T: Clone> Clone for iter_Once<T> {  }
impl From<NonZero<u8>> for NonZero<u32> {  }
impl RawWaker { fn new(_: *const (), _: &RawWakerVTable) -> RawWaker; }
impl<T, U> AsRef<U> for &mut T where T: AsRef<U> {  }
impl<I> Iterator for Skip<I> where I: Iterator { type Item = <I as Iterator>::Item; }
impl<T> Default for [T; 14] where T: Default {  }
impl From<u128> for Ipv6Addr {  }
impl<A, B> DoubleEndedIterator for iter_Chain<A, B> where A: DoubleEndedIterator, B: DoubleEndedIterator<Item=<A as Iterator>::Item> {  }
impl BitOr for Ipv6Addr { type Output = Ipv6Addr; }
impl Neg for &NonZero<i8> { type Output = <NonZero<i8> as Neg>::Output; }
impl PartialOrd for i128 {  }
impl<P> Clone for str_Split<P> {  }
impl TryFrom<NonZero<u32>> for NonZero<i8> { type Error = TryFromIntError; }
impl Atomic<i16> { fn new(_: i16) -> Self; fn from_ptr(_: *mut i16) -> &AtomicI16; fn get_mut(&mut self) -> &mut i16; fn from_mut(_: &mut i16) -> &mut Self; fn get_mut_slice(_: &mut [Self]) -> &mut [i16]; fn from_mut_slice(_: &mut [i16]) -> &mut [Self]; fn into_inner(self) -> i16; fn load(&self, _: Ordering) -> i16; fn store(&self, _: i16, _: Ordering); fn swap(&self, _: i16, _: Ordering) -> i16; fn compare_and_swap(&self, _: i16, _: i16, _: Ordering) -> i16; fn compare_exchange(&self, _: i16, _: i16, _: Ordering, _: Ordering) -> Result<i16, i16>; fn compare_exchange_weak(&self, _: i16, _: i16, _: Ordering, _: Ordering) -> Result<i16, i16>; fn fetch_add(&self, _: i16, _: Ordering) -> i16; fn fetch_sub(&self, _: i16, _: Ordering) -> i16; fn fetch_and(&self, _: i16, _: Ordering) -> i16; fn fetch_nand(&self, _: i16, _: Ordering) -> i16; fn fetch_or(&self, _: i16, _: Ordering) -> i16; fn fetch_xor(&self, _: i16, _: Ordering) -> i16; fn fetch_update<F>(&self, _: Ordering, _: Ordering, _: F) -> Result<i16, i16> where F: FnMut(i16) -> Option<i16>; fn try_update(&self, _: Ordering, _: Ordering, _: impl FnMut(i16) -> Option<i16>) -> Result<i16, i16>; fn update(&self, _: Ordering, _: Ordering, _: impl FnMut(i16) -> i16) -> i16; fn fetch_max(&self, _: i16, _: Ordering) -> i16; fn fetch_min(&self, _: i16, _: Ordering) -> i16; fn as_ptr(&self) -> *mut i16; }
impl<T, E> Option<Result<T, E>> { fn transpose(self) -> Result<Option<T>, E>; }
impl<T: Clone> Clone for Wrapping<T> {  }
impl i64 { fn format_into(self, _: &mut NumBuffer<Self>) -> &str; }
impl<Ptr: Deref<Target: Ord>> Ord for Pin<Ptr> {  }
impl<A: Clone> Clone for RepeatN<A> {  }
impl From<NonZero<u16>> for NonZero<u128> {  }
impl<T> Ref<T> { fn clone(_: &Ref<T>) -> Ref<T>; fn map<U, F>(_: Ref<T>, _: F) -> Ref<U> where F: FnOnce(&T) -> &U; fn filter_map<U, F>(_: Ref<T>, _: F) -> Result<Ref<U>, Self> where F: FnOnce(&T) -> Option<&U>; fn map_split<U, V, F>(_: Ref<T>, _: F) -> (Ref<U>, Ref<V>) where F: FnOnce(&T) -> (&U, &V); }
impl MulAssign<u32> for Duration {  }
impl<T> Default for [T; 8] where T: Default {  }
impl isize { fn format_into(self, _: &mut NumBuffer<Self>) -> &str; }
impl<T: Error> Error for &T {  }
impl DoubleEndedIterator for EscapeDefault {  }
impl<T, const N: usize> Iterator for ArrayWindows<T, N> { type Item = &[T; N]; }
impl FromStr for NonZero<i32> { type Err = ParseIntError; }
impl<T, E> Result<&T, E> { fn copied(self) -> Result<T, E>; fn cloned(self) -> Result<T, E> where T: Clone; }
impl<W: PartialOrd, V: PartialOrd, U: PartialOrd, T: PartialOrd> PartialOrd for (W, V, U, T) {  }
impl TryFrom<NonZero<u64>> for NonZero<i8> { type Error = TryFromIntError; }
impl<T, F: FnOnce() -> T> DerefMut for LazyCell<T, F> {  }
impl Default for AtomicI16 {  }
impl<T> Ord for *mut T {  }
impl Ord for Duration {  }
impl Clone for Ipv4Addr {  }
impl<P> Iterator for SplitTerminator<P> { type Item = &str; }
impl From<NonZero<i8>> for NonZero<i32> {  }
impl<T> Clone for slice_Iter<T> {  }
impl<T> AsRef<T> for SyncView<T> {  }
impl<A, F> Fn<A> for &F where F: Fn<A> {  }
impl Iterator for ToTitlecase { type Item = char; }
impl Saturating<u128> { const MIN: Self; const MAX: Self; const BITS: u32; fn count_ones(self) -> u32; fn count_zeros(self) -> u32; fn trailing_zeros(self) -> u32; fn rotate_left(self, _: u32) -> Self; fn rotate_right(self, _: u32) -> Self; fn swap_bytes(self) -> Self; fn reverse_bits(self) -> Self; fn from_be(_: Self) -> Self; fn from_le(_: Self) -> Self; fn to_be(self) -> Self; fn to_le(self) -> Self; fn pow(self, _: u32) -> Self; }
impl<T> Default for [T; 2] where T: Default {  }
impl<F, Args> AsyncFn<Args> for SyncView<F> where F: AsyncFn<Args> {  }
impl<T> DoubleEndedIterator for Windows<T> {  }
impl NonZero<i16> { const BITS: u32; fn leading_zeros(self) -> u32; fn trailing_zeros(self) -> u32; fn isolate_highest_one(self) -> Self; fn isolate_lowest_one(self) -> Self; fn highest_one(self) -> u32; fn lowest_one(self) -> u32; fn count_ones(self) -> NonZero<u32>; const MIN: Self; const MAX: Self; fn abs(self) -> Self; fn checked_abs(self) -> Option<Self>; fn overflowing_abs(self) -> (Self, bool); fn saturating_abs(self) -> Self; fn wrapping_abs(self) -> Self; fn unsigned_abs(self) -> NonZero<u16>; fn is_positive(self) -> bool; fn is_negative(self) -> bool; fn checked_neg(self) -> Option<Self>; fn overflowing_neg(self) -> (Self, bool); fn saturating_neg(self) -> Self; fn wrapping_neg(self) -> Self; fn cast_unsigned(self) -> NonZero<u16>; fn checked_mul(self, _: Self) -> Option<Self>; fn saturating_mul(self, _: Self) -> Self; fn unchecked_mul(self, _: Self) -> Self; fn checked_pow(self, _: u32) -> Option<Self>; fn saturating_pow(self, _: u32) -> Self; fn from_ascii_bytes<T>(_: T) -> Result<Self, ParseIntError> where T: AsRef<[u8]>; fn from_ascii_bytes_radix<T>(_: T, _: u32) -> Result<Self, ParseIntError> where T: AsRef<[u8]>; fn from_str_radix(_: &str, _: u32) -> Result<Self, ParseIntError>; }
impl Error for DecodeUtf16Error {  }
impl<T> RangeBounds<T> for RangeFrom<&T> {  }
impl<Idx> range_RangeFrom<Idx> { fn iter(&self) -> RangeFromIter<Idx>; }
impl Neg for NonZero<i64> { type Output = NonZero<i64>; }
impl CharIndices { fn as_str(&self) -> &str; fn offset(&self) -> usize; }
impl<T> Clone for SyncView<T> where T: Clone {  }
impl<P> Clone for MatchIndices<P> {  }
impl TryFrom<NonZero<u64>> for NonZero<isize> { type Error = TryFromIntError; }
impl Allocator for &mut A {  }
impl fmt_Display for EscapeDebug {  }
impl<T> From<T> for UnsafeCell<T> {  }
impl<T> Borrow<T> for &mut T {  }
impl<A> Iterator for option_Iter<A> { type Item = &A; }
impl<V: Ord, U: Ord, T: Ord> Ord for (V, U, T) {  }
impl<T> RangeBounds<T> for RangeToInclusive<T> {  }
impl<P> Iterator for MatchIndices<P> { type Item = (usize, &str); }
impl SliceIndex<str> for range_RangeToInclusive<usize> { type Output = str; }
impl From<NonZero<i16>> for NonZero<i128> {  }
impl<T> Clone for Windows<T> {  }
impl ExactSizeIterator for EscapeUnicode {  }
impl<T> Default for OnceCell<T> {  }
impl i16 { const MIN: Self; const MAX: Self; const BITS: u32; fn count_ones(self) -> u32; fn count_zeros(self) -> u32; fn leading_zeros(self) -> u32; fn trailing_zeros(self) -> u32; fn leading_ones(self) -> u32; fn trailing_ones(self) -> u32; fn isolate_highest_one(self) -> Self; fn isolate_lowest_one(self) -> Self; fn highest_one(self) -> Option<u32>; fn lowest_one(self) -> Option<u32>; fn cast_unsigned(self) -> u16; fn rotate_left(self, _: u32) -> Self; fn rotate_right(self, _: u32) -> Self; fn swap_bytes(self) -> Self; fn reverse_bits(self) -> Self; fn from_be(_: Self) -> Self; fn from_le(_: Self) -> Self; fn to_be(self) -> Self; fn to_le(self) -> Self; fn checked_add(self, _: Self) -> Option<Self>; fn strict_add(self, _: Self) -> Self; fn unchecked_add(self, _: Self) -> Self; fn checked_add_unsigned(self, _: u16) -> Option<Self>; fn strict_add_unsigned(self, _: u16) -> Self; fn checked_sub(self, _: Self) -> Option<Self>; fn strict_sub(self, _: Self) -> Self; fn unchecked_sub(self, _: Self) -> Self; fn checked_sub_unsigned(self, _: u16) -> Option<Self>; fn strict_sub_unsigned(self, _: u16) -> Self; fn checked_mul(self, _: Self) -> Option<Self>; fn strict_mul(self, _: Self) -> Self; fn unchecked_mul(self, _: Self) -> Self; fn checked_div(self, _: Self) -> Option<Self>; fn strict_div(self, _: Self) -> Self; fn checked_div_euclid(self, _: Self) -> Option<Self>; fn strict_div_euclid(self, _: Self) -> Self; fn checked_rem(self, _: Self) -> Option<Self>; fn strict_rem(self, _: Self) -> Self; fn checked_rem_euclid(self, _: Self) -> Option<Self>; fn strict_rem_euclid(self, _: Self) -> Self; fn checked_neg(self) -> Option<Self>; fn unchecked_neg(self) -> Self; fn strict_neg(self) -> Self; fn checked_shl(self, _: u32) -> Option<Self>; fn strict_shl(self, _: u32) -> Self; fn unchecked_shl(self, _: u32) -> Self; fn unbounded_shl(self, _: u32) -> i16; fn checked_shr(self, _: u32) -> Option<Self>; fn strict_shr(self, _: u32) -> Self; fn unchecked_shr(self, _: u32) -> Self; fn unbounded_shr(self, _: u32) -> i16; fn checked_abs(self) -> Option<Self>; fn strict_abs(self) -> Self; fn checked_pow(self, _: u32) -> Option<Self>; fn strict_pow(self, _: u32) -> Self; fn checked_isqrt(self) -> Option<Self>; fn saturating_add(self, _: Self) -> Self; fn saturating_add_unsigned(self, _: u16) -> Self; fn saturating_sub(self, _: Self) -> Self; fn saturating_sub_unsigned(self, _: u16) -> Self; fn saturating_neg(self) -> Self; fn saturating_abs(self) -> Self; fn saturating_mul(self, _: Self) -> Self; fn saturating_div(self, _: Self) -> Self; fn saturating_pow(self, _: u32) -> Self; fn wrapping_add(self, _: Self) -> Self; fn wrapping_add_unsigned(self, _: u16) -> Self; fn wrapping_sub(self, _: Self) -> Self; fn wrapping_sub_unsigned(self, _: u16) -> Self; fn wrapping_mul(self, _: Self) -> Self; fn wrapping_div(self, _: Self) -> Self; fn wrapping_div_euclid(self, _: Self) -> Self; fn wrapping_rem(self, _: Self) -> Self; fn wrapping_rem_euclid(self, _: Self) -> Self; fn wrapping_neg(self) -> Self; fn wrapping_shl(self, _: u32) -> Self; fn wrapping_shr(self, _: u32) -> Self; fn wrapping_abs(self) -> Self; fn unsigned_abs(self) -> u16; fn wrapping_pow(self, _: u32) -> Self; fn overflowing_add(self, _: Self) -> (Self, bool); fn overflowing_add_unsigned(self, _: u16) -> (Self, bool); fn overflowing_sub(self, _: Self) -> (Self, bool); fn overflowing_sub_unsigned(self, _: u16) -> (Self, bool); fn overflowing_mul(self, _: Self) -> (Self, bool); fn overflowing_div(self, _: Self) -> (Self, bool); fn overflowing_div_euclid(self, _: Self) -> (Self, bool); fn overflowing_rem(self, _: Self) -> (Self, bool); fn overflowing_rem_euclid(self, _: Self) -> (Self, bool); fn overflowing_neg(self) -> (Self, bool); fn overflowing_shl(self, _: u32) -> (Self, bool); fn overflowing_shr(self, _: u32) -> (Self, bool); fn overflowing_abs(self) -> (Self, bool); fn overflowing_pow(self, _: u32) -> (Self, bool); fn pow(self, _: u32) -> Self; fn isqrt(self) -> Self; fn div_euclid(self, _: Self) -> Self; fn rem_euclid(self, _: Self) -> Self; fn ilog(self, _: Self) -> u32; fn ilog2(self) -> u32; fn ilog10(self) -> u32; fn checked_ilog(self, _: Self) -> Option<u32>; fn checked_ilog2(self) -> Option<u32>; fn checked_ilog10(self) -> Option<u32>; fn abs(self) -> Self; fn abs_diff(self, _: Self) -> u16; fn signum(self) -> Self; fn is_positive(self) -> bool; fn is_negative(self) -> bool; fn to_be_bytes(self) -> [u8; 2]; fn to_le_bytes(self) -> [u8; 2]; fn to_ne_bytes(self) -> [u8; 2]; fn from_be_bytes(_: [u8; 2]) -> Self; fn from_le_bytes(_: [u8; 2]) -> Self; fn from_ne_bytes(_: [u8; 2]) -> Self; fn min_value() -> Self; fn max_value() -> Self; fn midpoint(self, _: i16) -> i16; }
impl<T> DoubleEndedIterator for ChunksExactMut<T> {  }
impl<T> Iterator for RChunksExact<T> { type Item = &[T]; }
impl Neg for &NonZero<i128> { type Output = <NonZero<i128> as Neg>::Output; }
impl Clone for fmt_Error {  }
impl PartialOrd for PhantomPinned {  }
impl<P> Clone for RMatches<P> {  }
impl<T> Poll<T> { fn map<U, F>(self, _: F) -> Poll<U> where F: FnOnce(T) -> U; fn is_ready(&self) -> bool; fn is_pending(&self) -> bool; }
impl<Z: PartialOrd, Y: PartialOrd, X: PartialOrd, W: PartialOrd, V: PartialOrd, U: PartialOrd, T: PartialOrd> PartialOrd for (Z, Y, X, W, V, U, T) {  }
impl TryFrom<NonZero<u128>> for NonZero<i64> { type Error = TryFromIntError; }
impl SocketAddrV6 { fn new(_: Ipv6Addr, _: u16, _: u32, _: u32) -> SocketAddrV6; fn ip(&self) -> &Ipv6Addr; fn set_ip(&mut self, _: Ipv6Addr); fn port(&self) -> u16; fn set_port(&mut self, _: u16); fn flowinfo(&self) -> u32; fn set_flowinfo(&mut self, _: u32); fn scope_id(&self) -> u32; fn set_scope_id(&mut self, _: u32); }
impl<I: DoubleEndedIterator> DoubleEndedIterator for &mut I {  }
impl ExactSizeIterator for RangeIter<i8> {  }
impl Ord for u8 {  }
impl<T> *mut T { fn cast_slice(self, _: usize) -> *mut [T]; }
impl<B: Ord, A: Ord, Z: Ord, Y: Ord, X: Ord, W: Ord, V: Ord, U: Ord, T: Ord> Ord for (B, A, Z, Y, X, W, V, U, T) {  }
impl Clone for SocketAddrV6 {  }
impl From<NonZero<u8>> for NonZero<i32> {  }
impl<T> Clone for RChunks<T> {  }
impl<T> AsMut<T> for ! {  }
impl Default for bool {  }
impl<A, B, C, ExA, ExB, ExC> Extend<(A, B, C)> for (ExA, ExB, ExC) where ExA: Extend<A>, ExB: Extend<B>, ExC: Extend<C> {  }
impl Atomic<usize> { fn new(_: usize) -> Self; fn from_ptr(_: *mut usize) -> &AtomicUsize; fn get_mut(&mut self) -> &mut usize; fn from_mut(_: &mut usize) -> &mut Self; fn get_mut_slice(_: &mut [Self]) -> &mut [usize]; fn from_mut_slice(_: &mut [usize]) -> &mut [Self]; fn into_inner(self) -> usize; fn load(&self, _: Ordering) -> usize; fn store(&self, _: usize, _: Ordering); fn swap(&self, _: usize, _: Ordering) -> usize; fn compare_and_swap(&self, _: usize, _: usize, _: Ordering) -> usize; fn compare_exchange(&self, _: usize, _: usize, _: Ordering, _: Ordering) -> Result<usize, usize>; fn compare_exchange_weak(&self, _: usize, _: usize, _: Ordering, _: Ordering) -> Result<usize, usize>; fn fetch_add(&self, _: usize, _: Ordering) -> usize; fn fetch_sub(&self, _: usize, _: Ordering) -> usize; fn fetch_and(&self, _: usize, _: Ordering) -> usize; fn fetch_nand(&self, _: usize, _: Ordering) -> usize; fn fetch_or(&self, _: usize, _: Ordering) -> usize; fn fetch_xor(&self, _: usize, _: Ordering) -> usize; fn fetch_update<F>(&self, _: Ordering, _: Ordering, _: F) -> Result<usize, usize> where F: FnMut(usize) -> Option<usize>; fn try_update(&self, _: Ordering, _: Ordering, _: impl FnMut(usize) -> Option<usize>) -> Result<usize, usize>; fn update(&self, _: Ordering, _: Ordering, _: impl FnMut(usize) -> usize) -> usize; fn fetch_max(&self, _: usize, _: Ordering) -> usize; fn fetch_min(&self, _: usize, _: Ordering) -> usize; fn as_ptr(&self) -> *mut usize; }
impl<T: Default> Default for Cursor<T> {  }
impl<T> DoubleEndedIterator for RChunksExact<T> {  }
impl BitAnd for Ipv4Addr { type Output = Ipv4Addr; }
impl<T> *const T { fn cast_slice(self, _: usize) -> *const [T]; }
impl Clone for EscapeUnicode {  }
impl TryFrom<NonZero<usize>> for Alignment { type Error = TryFromIntError; }
impl Clone for Arguments {  }
impl<T: PartialOrd, const N: usize> PartialOrd for [T; N] {  }
impl Clone for SplitAsciiWhitespace {  }
impl TryFrom<NonZero<usize>> for NonZero<i16> { type Error = TryFromIntError; }
impl<T, const N: usize> IntoIterator for &mut [T; N] { type Item = &mut T; type IntoIter = slice_IterMut<T>; }
impl<T: Clone> DoubleEndedIterator for iter_Take<iter_Repeat<T>> {  }
impl<T> ExactSizeIterator for slice_IterMut<T> {  }
impl<T> RChunksExact<T> { fn remainder(&self) -> &[T]; }
impl SliceIndex<str> for RangeTo<usize> { type Output = str; }
impl<T> *mut [T] { fn len(self) -> usize; fn is_empty(self) -> bool; fn as_mut_array<const N: usize>(self) -> Option<*mut [T; N]>; }
impl FromStr for NonZero<usize> { type Err = ParseIntError; }
impl<A: Clone> Clone for option_IntoIter<A> {  }
impl From<NonZero<u16>> for NonZero<i128> {  }
impl Clone for Utf8Error {  }
impl<I> ExactSizeIterator for Rev<I> where I: ExactSizeIterator + DoubleEndedIterator {  }
impl<T, U> Into<U> for T where U: From<T> {  }
impl Default for u32 {  }
impl<I: Default> Default for Enumerate<I> {  }
impl i32 { fn from_str_radix(_: &str, _: u32) -> Result<i32, ParseIntError>; fn from_ascii_bytes<T>(_: T) -> Result<i32, ParseIntError> where T: AsRef<[u8]>; fn from_ascii_bytes_radix<T>(_: T, _: u32) -> Result<i32, ParseIntError> where T: AsRef<[u8]>; }
impl ExactSizeIterator for ops_Range<usize> {  }
impl BitAnd for Ipv6Addr { type Output = Ipv6Addr; }
impl<P> Future for Pin<P> where P: DerefMut<Target: Future> { type Output = <<P as Deref>::Target as Future>::Output; }
impl Clone for ToTitlecase {  }
impl Clone for str_EscapeDefault {  }
impl IoSliceMut { fn new(_: &mut [u8]) -> IoSliceMut; fn advance(&mut self, _: usize); fn advance_slices(_: &mut &mut [IoSliceMut], _: usize); }
impl<C: PartialOrd, B: PartialOrd, A: PartialOrd, Z: PartialOrd, Y: PartialOrd, X: PartialOrd, W: PartialOrd, V: PartialOrd, U: PartialOrd, T: PartialOrd> PartialOrd for (C, B, A, Z, Y, X, W, V, U, T) {  }
impl TryFrom<NonZero<usize>> for NonZero<isize> { type Error = TryFromIntError; }
impl<A, B> Iterator for iter_Chain<A, B> where A: Iterator, B: Iterator<Item=<A as Iterator>::Item> { type Item = <A as Iterator>::Item; }
impl<T> From<&mut T> for NonNull<T> {  }
impl<T> DoubleEndedIterator for result_Iter<T> {  }
impl u128 { fn format_into(self, _: &mut NumBuffer<Self>) -> &str; }
impl<T> Default for slice_Iter<T> {  }
impl Not for &Ipv4Addr { type Output = Ipv4Addr; }
impl Iterator for EncodeUtf16 { type Item = u16; }
impl TryFrom<u16> for NonZero<u16> { type Error = TryFromIntError; }
impl Clone for str_Bytes {  }
impl Clone for Duration {  }
impl fmt_Display for char_EscapeDefault {  }
impl Default for i32 {  }
impl ExactSizeIterator for ToLowercase {  }
impl Saturating<i16> { const MIN: Self; const MAX: Self; const BITS: u32; fn count_ones(self) -> u32; fn count_zeros(self) -> u32; fn trailing_zeros(self) -> u32; fn rotate_left(self, _: u32) -> Self; fn rotate_right(self, _: u32) -> Self; fn swap_bytes(self) -> Self; fn reverse_bits(self) -> Self; fn from_be(_: Self) -> Self; fn from_le(_: Self) -> Self; fn to_be(self) -> Self; fn to_le(self) -> Self; fn pow(self, _: u32) -> Self; }
impl From<u64> for AtomicU64 {  }
impl fmt_Display for u16 {  }
impl<P> DoubleEndedIterator for RSplitTerminator<P> {  }
impl bool { fn then_some<T>(self, _: T) -> Option<T>; fn then<T, F: FnOnce() -> T>(self, _: F) -> Option<T>; fn ok_or<E>(self, _: E) -> Result<(), E>; fn ok_or_else<E, F: FnOnce() -> E>(self, _: F) -> Result<(), E>; fn toggle(&mut self); }
impl<T: Clone> Clone for Reverse<T> {  }
impl Clone for TryFromCharError {  }
impl PartialOrd for IpAddr {  }
impl TryFrom<NonZero<i8>> for NonZero<u64> { type Error = TryFromIntError; }
impl<T> DoubleEndedIterator for slice_Iter<T> {  }
impl Default for Duration {  }
impl<T, F: FnOnce() -> T> LazyCell<T, F> { fn new(_: F) -> LazyCell<T, F>; fn force(_: &LazyCell<T, F>) -> &T; fn force_mut(_: &mut LazyCell<T, F>) -> &mut T; }
impl<T> [T] { fn len(&self) -> usize; fn is_empty(&self) -> bool; fn first(&self) -> Option<&T>; fn first_mut(&mut self) -> Option<&mut T>; fn split_first(&self) -> Option<(&T, &[T])>; fn split_first_mut(&mut self) -> Option<(&mut T, &mut [T])>; fn split_last(&self) -> Option<(&T, &[T])>; fn split_last_mut(&mut self) -> Option<(&mut T, &mut [T])>; fn last(&self) -> Option<&T>; fn last_mut(&mut self) -> Option<&mut T>; fn first_chunk<const N: usize>(&self) -> Option<&[T; N]>; fn first_chunk_mut<const N: usize>(&mut self) -> Option<&mut [T; N]>; fn split_first_chunk<const N: usize>(&self) -> Option<(&[T; N], &[T])>; fn split_first_chunk_mut<const N: usize>(&mut self) -> Option<(&mut [T; N], &mut [T])>; fn split_last_chunk<const N: usize>(&self) -> Option<(&[T], &[T; N])>; fn split_last_chunk_mut<const N: usize>(&mut self) -> Option<(&mut [T], &mut [T; N])>; fn last_chunk<const N: usize>(&self) -> Option<&[T; N]>; fn last_chunk_mut<const N: usize>(&mut self) -> Option<&mut [T; N]>; fn get<I>(&self, _: I) -> Option<&<I as SliceIndex<Self>>::Output> where I: SliceIndex<Self>; fn get_mut<I>(&mut self, _: I) -> Option<&mut <I as SliceIndex<Self>>::Output> where I: SliceIndex<Self>; fn get_unchecked<I>(&self, _: I) -> &<I as SliceIndex<Self>>::Output where I: SliceIndex<Self>; fn get_unchecked_mut<I>(&mut self, _: I) -> &mut <I as SliceIndex<Self>>::Output where I: SliceIndex<Self>; fn as_ptr(&self) -> *const T; fn as_mut_ptr(&mut self) -> *mut T; fn as_ptr_range(&self) -> ops_Range<*const T>; fn as_mut_ptr_range(&mut self) -> ops_Range<*mut T>; fn as_array<const N: usize>(&self) -> Option<&[T; N]>; fn as_mut_array<const N: usize>(&mut self) -> Option<&mut [T; N]>; fn swap(&mut self, _: usize, _: usize); fn reverse(&mut self); fn iter(&self) -> slice_Iter<T>; fn iter_mut(&mut self) -> slice_IterMut<T>; fn windows(&self, _: usize) -> Windows<T>; fn chunks(&self, _: usize) -> Chunks<T>; fn chunks_mut(&mut self, _: usize) -> ChunksMut<T>; fn chunks_exact(&self, _: usize) -> ChunksExact<T>; fn chunks_exact_mut(&mut self, _: usize) -> ChunksExactMut<T>; fn as_chunks_unchecked<const N: usize>(&self) -> &[[T; N]]; fn as_chunks<const N: usize>(&self) -> (&[[T; N]], &[T]); fn as_rchunks<const N: usize>(&self) -> (&[T], &[[T; N]]); fn as_chunks_unchecked_mut<const N: usize>(&mut self) -> &mut [[T; N]]; fn as_chunks_mut<const N: usize>(&mut self) -> (&mut [[T; N]], &mut [T]); fn as_rchunks_mut<const N: usize>(&mut self) -> (&mut [T], &mut [[T; N]]); fn array_windows<const N: usize>(&self) -> ArrayWindows<T, N>; fn rchunks(&self, _: usize) -> RChunks<T>; fn rchunks_mut(&mut self, _: usize) -> RChunksMut<T>; fn rchunks_exact(&self, _: usize) -> RChunksExact<T>; fn rchunks_exact_mut(&mut self, _: usize) -> RChunksExactMut<T>; fn chunk_by<F>(&self, _: F) -> ChunkBy<T, F> where F: FnMut(&T, &T) -> bool; fn chunk_by_mut<F>(&mut self, _: F) -> ChunkByMut<T, F> where F: FnMut(&T, &T) -> bool; fn split_at(&self, _: usize) -> (&[T], &[T]); fn split_at_mut(&mut self, _: usize) -> (&mut [T], &mut [T]); fn split_at_unchecked(&self, _: usize) -> (&[T], &[T]); fn split_at_mut_unchecked(&mut self, _: usize) -> (&mut [T], &mut [T]); fn split_at_checked(&self, _: usize) -> Option<(&[T], &[T])>; fn split_at_mut_checked(&mut self, _: usize) -> Option<(&mut [T], &mut [T])>; fn split<F>(&self, _: F) -> slice_Split<T, F> where F: FnMut(&T) -> bool; fn split_mut<F>(&mut self, _: F) -> SplitMut<T, F> where F: FnMut(&T) -> bool; fn split_inclusive<F>(&self, _: F) -> SplitInclusive<T, F> where F: FnMut(&T) -> bool; fn split_inclusive_mut<F>(&mut self, _: F) -> SplitInclusiveMut<T, F> where F: FnMut(&T) -> bool; fn rsplit<F>(&self, _: F) -> RSplit<T, F> where F: FnMut(&T) -> bool; fn rsplit_mut<F>(&mut self, _: F) -> RSplitMut<T, F> where F: FnMut(&T) -> bool; fn splitn<F>(&self, _: usize, _: F) -> SplitN<T, F> where F: FnMut(&T) -> bool; fn splitn_mut<F>(&mut self, _: usize, _: F) -> SplitNMut<T, F> where F: FnMut(&T) -> bool; fn rsplitn<F>(&self, _: usize, _: F) -> RSplitN<T, F> where F: FnMut(&T) -> bool; fn rsplitn_mut<F>(&mut self, _: usize, _: F) -> RSplitNMut<T, F> where F: FnMut(&T) -> bool; fn split_once<F>(&self, _: F) -> Option<(&[T], &[T])> where F: FnMut(&T) -> bool; fn rsplit_once<F>(&self, _: F) -> Option<(&[T], &[T])> where F: FnMut(&T) -> bool; fn contains(&self, _: &T) -> bool; fn starts_with(&self, _: &[T]) -> bool; fn ends_with(&self, _: &[T]) -> bool; fn strip_prefix<P>(&self, _: &P) -> Option<&[T]>; fn strip_suffix<P>(&self, _: &P) -> Option<&[T]>; fn strip_circumfix<S, P>(&self, _: &P, _: &S) -> Option<&[T]>; fn trim_prefix<P>(&self, _: &P) -> &[T]; fn trim_suffix<P>(&self, _: &P) -> &[T]; fn binary_search(&self, _: &T) -> Result<usize, usize> where T: Ord; fn binary_search_by<F>(&self, _: F) -> Result<usize, usize> where F: FnMut(&T) -> cmp_Ordering; fn binary_search_by_key<B, F>(&self, _: &B, _: F) -> Result<usize, usize> where F: FnMut(&T) -> B, B: Ord; fn sort_unstable(&mut self) where T: Ord; fn sort_unstable_by<F>(&mut self, _: F) where F: FnMut(&T, &T) -> cmp_Ordering; fn sort_unstable_by_key<K, F>(&mut self, _: F) where F: FnMut(&T) -> K, K: Ord; fn select_nth_unstable(&mut self, _: usize) -> (&mut [T], &mut T, &mut [T]) where T: Ord; fn select_nth_unstable_by<F>(&mut self, _: usize, _: F) -> (&mut [T], &mut T, &mut [T]) where F: FnMut(&T, &T) -> cmp_Ordering; fn select_nth_unstable_by_key<K, F>(&mut self, _: usize, _: F) -> (&mut [T], &mut T, &mut [T]) where F: FnMut(&T) -> K, K: Ord; fn rotate_left(&mut self, _: usize); fn rotate_right(&mut self, _: usize); fn fill(&mut self, _: T) where T: Clone; fn fill_with<F>(&mut self, _: F) where F: FnMut() -> T; fn clone_from_slice(&mut self, _: &[T]) where T: Clone; fn copy_from_slice(&mut self, _: &[T]); fn copy_within<R: RangeBounds<usize>>(&mut self, _: R, _: usize); fn swap_with_slice(&mut self, _: &mut [T]); fn align_to<U>(&self) -> (&[T], &[U], &[T]); fn align_to_mut<U>(&mut self) -> (&mut [T], &mut [U], &mut [T]); fn is_sorted(&self) -> bool where T: PartialOrd; fn is_sorted_by<F>(&self, _: F) -> bool where F: FnMut(&T, &T) -> bool; fn is_sorted_by_key<F, K>(&self, _: F) -> bool where F: FnMut(&T) -> K, K: PartialOrd; fn partition_point<P>(&self, _: P) -> usize where P: FnMut(&T) -> bool; fn split_off<R>(self: &mut &Self, _: R) -> Option<&Self>; fn split_off_mut<R>(self: &mut &mut Self, _: R) -> Option<&mut Self>; fn split_off_first(self: &mut &Self) -> Option<&T>; fn split_off_first_mut(self: &mut &mut Self) -> Option<&mut T>; fn split_off_last(self: &mut &Self) -> Option<&T>; fn split_off_last_mut(self: &mut &mut Self) -> Option<&mut T>; fn get_disjoint_unchecked_mut<I, const N: usize>(&mut self, _: [I; N]) -> [&mut <I as SliceIndex<Self>>::Output; N] where I: SliceIndex<Self>; fn get_disjoint_mut<I, const N: usize>(&mut self, _: [I; N]) -> Result<[&mut <I as SliceIndex<Self>>::Output; N], GetDisjointMutError> where I: SliceIndex<Self>; fn element_offset(&self, _: &T) -> Option<usize>; fn subslice_range(&self, _: &[T]) -> Option<range_Range<usize>>; }
impl Iterator for str_EscapeDefault { type Item = char; }
impl<T: Default> RefCell<T> { fn take(&self) -> T; }
impl TryFrom<usize> for NonZero<usize> { type Error = TryFromIntError; }
impl<T, ExtendT> FromIterator<(T,)> for (ExtendT,) where ExtendT: Default + Extend<T> {  }
impl Default for f128 {  }
impl fmt_Display for usize {  }
impl DoubleEndedIterator for LinesAny {  }
impl DebugTuple { fn field(&mut self, _: &(dyn Debug)) -> &mut Self; fn field_with(&mut self, _: impl FnOnce(&mut Formatter) -> fmt_Result) -> &mut Self; fn finish_non_exhaustive(&mut self) -> fmt_Result; fn finish(&mut self) -> fmt_Result; }
impl TryFrom<usize> for Alignment { type Error = TryFromIntError; }
impl<P> Iterator for str_Split<P> { type Item = &str; }
impl PartialOrd<Ipv6Addr> for IpAddr {  }
impl fmt_Display for ParseIntError {  }
impl TryFrom<NonZero<i16>> for NonZero<u16> { type Error = TryFromIntError; }
impl i8 { const MIN: Self; const MAX: Self; const BITS: u32; fn count_ones(self) -> u32; fn count_zeros(self) -> u32; fn leading_zeros(self) -> u32; fn trailing_zeros(self) -> u32; fn leading_ones(self) -> u32; fn trailing_ones(self) -> u32; fn isolate_highest_one(self) -> Self; fn isolate_lowest_one(self) -> Self; fn highest_one(self) -> Option<u32>; fn lowest_one(self) -> Option<u32>; fn cast_unsigned(self) -> u8; fn rotate_left(self, _: u32) -> Self; fn rotate_right(self, _: u32) -> Self; fn swap_bytes(self) -> Self; fn reverse_bits(self) -> Self; fn from_be(_: Self) -> Self; fn from_le(_: Self) -> Self; fn to_be(self) -> Self; fn to_le(self) -> Self; fn checked_add(self, _: Self) -> Option<Self>; fn strict_add(self, _: Self) -> Self; fn unchecked_add(self, _: Self) -> Self; fn checked_add_unsigned(self, _: u8) -> Option<Self>; fn strict_add_unsigned(self, _: u8) -> Self; fn checked_sub(self, _: Self) -> Option<Self>; fn strict_sub(self, _: Self) -> Self; fn unchecked_sub(self, _: Self) -> Self; fn checked_sub_unsigned(self, _: u8) -> Option<Self>; fn strict_sub_unsigned(self, _: u8) -> Self; fn checked_mul(self, _: Self) -> Option<Self>; fn strict_mul(self, _: Self) -> Self; fn unchecked_mul(self, _: Self) -> Self; fn checked_div(self, _: Self) -> Option<Self>; fn strict_div(self, _: Self) -> Self; fn checked_div_euclid(self, _: Self) -> Option<Self>; fn strict_div_euclid(self, _: Self) -> Self; fn checked_rem(self, _: Self) -> Option<Self>; fn strict_rem(self, _: Self) -> Self; fn checked_rem_euclid(self, _: Self) -> Option<Self>; fn strict_rem_euclid(self, _: Self) -> Self; fn checked_neg(self) -> Option<Self>; fn unchecked_neg(self) -> Self; fn strict_neg(self) -> Self; fn checked_shl(self, _: u32) -> Option<Self>; fn strict_shl(self, _: u32) -> Self; fn unchecked_shl(self, _: u32) -> Self; fn unbounded_shl(self, _: u32) -> i8; fn checked_shr(self, _: u32) -> Option<Self>; fn strict_shr(self, _: u32) -> Self; fn unchecked_shr(self, _: u32) -> Self; fn unbounded_shr(self, _: u32) -> i8; fn checked_abs(self) -> Option<Self>; fn strict_abs(self) -> Self; fn checked_pow(self, _: u32) -> Option<Self>; fn strict_pow(self, _: u32) -> Self; fn checked_isqrt(self) -> Option<Self>; fn saturating_add(self, _: Self) -> Self; fn saturating_add_unsigned(self, _: u8) -> Self; fn saturating_sub(self, _: Self) -> Self; fn saturating_sub_unsigned(self, _: u8) -> Self; fn saturating_neg(self) -> Self; fn saturating_abs(self) -> Self; fn saturating_mul(self, _: Self) -> Self; fn saturating_div(self, _: Self) -> Self; fn saturating_pow(self, _: u32) -> Self; fn wrapping_add(self, _: Self) -> Self; fn wrapping_add_unsigned(self, _: u8) -> Self; fn wrapping_sub(self, _: Self) -> Self; fn wrapping_sub_unsigned(self, _: u8) -> Self; fn wrapping_mul(self, _: Self) -> Self; fn wrapping_div(self, _: Self) -> Self; fn wrapping_div_euclid(self, _: Self) -> Self; fn wrapping_rem(self, _: Self) -> Self; fn wrapping_rem_euclid(self, _: Self) -> Self; fn wrapping_neg(self) -> Self; fn wrapping_shl(self, _: u32) -> Self; fn wrapping_shr(self, _: u32) -> Self; fn wrapping_abs(self) -> Self; fn unsigned_abs(self) -> u8; fn wrapping_pow(self, _: u32) -> Self; fn overflowing_add(self, _: Self) -> (Self, bool); fn overflowing_add_unsigned(self, _: u8) -> (Self, bool); fn overflowing_sub(self, _: Self) -> (Self, bool); fn overflowing_sub_unsigned(self, _: u8) -> (Self, bool); fn overflowing_mul(self, _: Self) -> (Self, bool); fn overflowing_div(self, _: Self) -> (Self, bool); fn overflowing_div_euclid(self, _: Self) -> (Self, bool); fn overflowing_rem(self, _: Self) -> (Self, bool); fn overflowing_rem_euclid(self, _: Self) -> (Self, bool); fn overflowing_neg(self) -> (Self, bool); fn overflowing_shl(self, _: u32) -> (Self, bool); fn overflowing_shr(self, _: u32) -> (Self, bool); fn overflowing_abs(self) -> (Self, bool); fn overflowing_pow(self, _: u32) -> (Self, bool); fn pow(self, _: u32) -> Self; fn isqrt(self) -> Self; fn div_euclid(self, _: Self) -> Self; fn rem_euclid(self, _: Self) -> Self; fn ilog(self, _: Self) -> u32; fn ilog2(self) -> u32; fn ilog10(self) -> u32; fn checked_ilog(self, _: Self) -> Option<u32>; fn checked_ilog2(self) -> Option<u32>; fn checked_ilog10(self) -> Option<u32>; fn abs(self) -> Self; fn abs_diff(self, _: Self) -> u8; fn signum(self) -> Self; fn is_positive(self) -> bool; fn is_negative(self) -> bool; fn to_be_bytes(self) -> [u8; 1]; fn to_le_bytes(self) -> [u8; 1]; fn to_ne_bytes(self) -> [u8; 1]; fn from_be_bytes(_: [u8; 1]) -> Self; fn from_le_bytes(_: [u8; 1]) -> Self; fn from_ne_bytes(_: [u8; 1]) -> Self; fn min_value() -> Self; fn max_value() -> Self; fn midpoint(self, _: i8) -> i8; }
impl<T, P> DoubleEndedIterator for SplitInclusiveMut<T, P> where P: FnMut(&T) -> bool {  }
impl<Y: Default, X: Default, W: Default, V: Default, U: Default, T: Default> Default for (Y, X, W, V, U, T) {  }
impl fmt_Display for EscapeDefault {  }
impl Ord for ! {  }
impl<A, F: FnOnce() -> A> DoubleEndedIterator for OnceWith<F> {  }
impl<T, E> Result<Option<T>, E> { fn transpose(self) -> Option<Result<T, E>>; }
impl TryFrom<i64> for NonZero<i64> { type Error = TryFromIntError; }
impl<T: Clone> Clone for Ready<T> {  }
impl fmt_Display for IpAddr {  }
impl<B, I, St, F> Iterator for Scan<I, St, F> where I: Iterator, F: FnMut(&mut St, <I as Iterator>::Item) -> Option<B> { type Item = B; }
impl Allocator for &A {  }
impl<A, B, C, D, E, F, G, ExA, ExB, ExC, ExD, ExE, ExF, ExG> FromIterator<(A, B, C, D, E, F, G)> for (ExA, ExB, ExC, ExD, ExE, ExF, ExG) where ExA: Default + Extend<A>, ExB: Default + Extend<B>, ExC: Default + Extend<C>, ExD: Default + Extend<D>, ExE: Default + Extend<E>, ExF: Default + Extend<F>, ExG: Default + Extend<G> {  }
impl<T> From<(T, T)> for [T; 2] {  }
impl fmt_Display for ! {  }
impl Clone for ErrorKind {  }
impl i128 { fn from_str_radix(_: &str, _: u32) -> Result<i128, ParseIntError>; fn from_ascii_bytes<T>(_: T) -> Result<i128, ParseIntError> where T: AsRef<[u8]>; fn from_ascii_bytes_radix<T>(_: T, _: u32) -> Result<i128, ParseIntError> where T: AsRef<[u8]>; }
impl PartialOrd for Location {  }
impl TryFrom<NonZero<i16>> for NonZero<usize> { type Error = TryFromIntError; }
impl<T, I> IndexMut<I> for [T] where I: SliceIndex<[T]> {  }
impl<A, F> AsyncFnMut<A> for &F where F: AsyncFn<A> { type CallRefFuture = <F as AsyncFnMut<A>>::CallRefFuture; }
impl<E: Default, D: Default, C: Default, B: Default, A: Default, Z: Default, Y: Default, X: Default, W: Default, V: Default, U: Default, T: Default> Default for (E, D, C, B, A, Z, Y, X, W, V, U, T) {  }
impl Clone for u32 {  }
impl Error for io_Error {  }
impl<T, const N: usize> AsRef<[MaybeUninit<T>]> for MaybeUninit<[T; N]> {  }
impl ExactSizeIterator for RangeInclusive<i8> {  }
impl TryFrom<NonZero<u32>> for NonZero<u8> { type Error = TryFromIntError; }
impl<T, U> TryInto<U> for T where U: TryFrom<T> { type Error = <U as TryFrom<T>>::Error; }
impl BitOrAssign<&Ipv4Addr> for Ipv4Addr {  }
impl Atomic<u16> { fn new(_: u16) -> Self; fn from_ptr(_: *mut u16) -> &AtomicU16; fn get_mut(&mut self) -> &mut u16; fn from_mut(_: &mut u16) -> &mut Self; fn get_mut_slice(_: &mut [Self]) -> &mut [u16]; fn from_mut_slice(_: &mut [u16]) -> &mut [Self]; fn into_inner(self) -> u16; fn load(&self, _: Ordering) -> u16; fn store(&self, _: u16, _: Ordering); fn swap(&self, _: u16, _: Ordering) -> u16; fn compare_and_swap(&self, _: u16, _: u16, _: Ordering) -> u16; fn compare_exchange(&self, _: u16, _: u16, _: Ordering, _: Ordering) -> Result<u16, u16>; fn compare_exchange_weak(&self, _: u16, _: u16, _: Ordering, _: Ordering) -> Result<u16, u16>; fn fetch_add(&self, _: u16, _: Ordering) -> u16; fn fetch_sub(&self, _: u16, _: Ordering) -> u16; fn fetch_and(&self, _: u16, _: Ordering) -> u16; fn fetch_nand(&self, _: u16, _: Ordering) -> u16; fn fetch_or(&self, _: u16, _: Ordering) -> u16; fn fetch_xor(&self, _: u16, _: Ordering) -> u16; fn fetch_update<F>(&self, _: Ordering, _: Ordering, _: F) -> Result<u16, u16> where F: FnMut(u16) -> Option<u16>; fn try_update(&self, _: Ordering, _: Ordering, _: impl FnMut(u16) -> Option<u16>) -> Result<u16, u16>; fn update(&self, _: Ordering, _: Ordering, _: impl FnMut(u16) -> u16) -> u16; fn fetch_max(&self, _: u16, _: Ordering) -> u16; fn fetch_min(&self, _: u16, _: Ordering) -> u16; fn as_ptr(&self) -> *mut u16; }
impl<T, V: FromIterator<T>> FromIterator<Option<T>> for Option<V> {  }
impl u64 { const MIN: Self; const MAX: Self; const BITS: u32; fn count_ones(self) -> u32; fn count_zeros(self) -> u32; fn leading_zeros(self) -> u32; fn trailing_zeros(self) -> u32; fn leading_ones(self) -> u32; fn trailing_ones(self) -> u32; fn bit_width(self) -> u32; fn isolate_highest_one(self) -> Self; fn isolate_lowest_one(self) -> Self; fn highest_one(self) -> Option<u32>; fn lowest_one(self) -> Option<u32>; fn cast_signed(self) -> i64; fn rotate_left(self, _: u32) -> Self; fn rotate_right(self, _: u32) -> Self; fn funnel_shl(self, _: Self, _: u32) -> Self; fn funnel_shr(self, _: Self, _: u32) -> Self; fn unchecked_funnel_shl(self, _: Self, _: u32) -> Self; fn unchecked_funnel_shr(self, _: Self, _: u32) -> Self; fn swap_bytes(self) -> Self; fn reverse_bits(self) -> Self; fn from_be(_: Self) -> Self; fn from_le(_: Self) -> Self; fn to_be(self) -> Self; fn to_le(self) -> Self; fn checked_add(self, _: Self) -> Option<Self>; fn strict_add(self, _: Self) -> Self; fn unchecked_add(self, _: Self) -> Self; fn checked_add_signed(self, _: i64) -> Option<Self>; fn strict_add_signed(self, _: i64) -> Self; fn checked_sub(self, _: Self) -> Option<Self>; fn strict_sub(self, _: Self) -> Self; fn unchecked_sub(self, _: Self) -> Self; fn checked_sub_signed(self, _: i64) -> Option<Self>; fn strict_sub_signed(self, _: i64) -> Self; fn checked_signed_diff(self, _: Self) -> Option<i64>; fn checked_mul(self, _: Self) -> Option<Self>; fn strict_mul(self, _: Self) -> Self; fn unchecked_mul(self, _: Self) -> Self; fn checked_div(self, _: Self) -> Option<Self>; fn strict_div(self, _: Self) -> Self; fn checked_div_euclid(self, _: Self) -> Option<Self>; fn strict_div_euclid(self, _: Self) -> Self; fn checked_rem(self, _: Self) -> Option<Self>; fn strict_rem(self, _: Self) -> Self; fn checked_rem_euclid(self, _: Self) -> Option<Self>; fn strict_rem_euclid(self, _: Self) -> Self; fn ilog(self, _: Self) -> u32; fn ilog2(self) -> u32; fn ilog10(self) -> u32; fn checked_ilog(self, _: Self) -> Option<u32>; fn checked_ilog2(self) -> Option<u32>; fn checked_ilog10(self) -> Option<u32>; fn checked_neg(self) -> Option<Self>; fn strict_neg(self) -> Self; fn checked_shl(self, _: u32) -> Option<Self>; fn strict_shl(self, _: u32) -> Self; fn unchecked_shl(self, _: u32) -> Self; fn unbounded_shl(self, _: u32) -> u64; fn checked_shr(self, _: u32) -> Option<Self>; fn strict_shr(self, _: u32) -> Self; fn unchecked_shr(self, _: u32) -> Self; fn unbounded_shr(self, _: u32) -> u64; fn checked_pow(self, _: u32) -> Option<Self>; fn strict_pow(self, _: u32) -> Self; fn saturating_add(self, _: Self) -> Self; fn saturating_add_signed(self, _: i64) -> Self; fn saturating_sub(self, _: Self) -> Self; fn saturating_sub_signed(self, _: i64) -> Self; fn saturating_mul(self, _: Self) -> Self; fn saturating_div(self, _: Self) -> Self; fn saturating_pow(self, _: u32) -> Self; fn wrapping_add(self, _: Self) -> Self; fn wrapping_add_signed(self, _: i64) -> Self; fn wrapping_sub(self, _: Self) -> Self; fn wrapping_sub_signed(self, _: i64) -> Self; fn wrapping_mul(self, _: Self) -> Self; fn wrapping_div(self, _: Self) -> Self; fn wrapping_div_euclid(self, _: Self) -> Self; fn wrapping_rem(self, _: Self) -> Self; fn wrapping_rem_euclid(self, _: Self) -> Self; fn wrapping_neg(self) -> Self; fn wrapping_shl(self, _: u32) -> Self; fn wrapping_shr(self, _: u32) -> Self; fn wrapping_pow(self, _: u32) -> Self; fn overflowing_add(self, _: Self) -> (Self, bool); fn carrying_add(self, _: Self, _: bool) -> (Self, bool); fn overflowing_add_signed(self, _: i64) -> (Self, bool); fn overflowing_sub(self, _: Self) -> (Self, bool); fn borrowing_sub(self, _: Self, _: bool) -> (Self, bool); fn overflowing_sub_signed(self, _: i64) -> (Self, bool); fn abs_diff(self, _: Self) -> Self; fn overflowing_mul(self, _: Self) -> (Self, bool); fn carrying_mul(self, _: Self, _: Self) -> (Self, Self); fn carrying_mul_add(self, _: Self, _: Self, _: Self) -> (Self, Self); fn overflowing_div(self, _: Self) -> (Self, bool); fn overflowing_div_euclid(self, _: Self) -> (Self, bool); fn overflowing_rem(self, _: Self) -> (Self, bool); fn overflowing_rem_euclid(self, _: Self) -> (Self, bool); fn overflowing_neg(self) -> (Self, bool); fn overflowing_shl(self, _: u32) -> (Self, bool); fn overflowing_shr(self, _: u32) -> (Self, bool); fn overflowing_pow(self, _: u32) -> (Self, bool); fn pow(self, _: u32) -> Self; fn isqrt(self) -> Self; fn div_euclid(self, _: Self) -> Self; fn rem_euclid(self, _: Self) -> Self; fn div_ceil(self, _: Self) -> Self; fn next_multiple_of(self, _: Self) -> Self; fn checked_next_multiple_of(self, _: Self) -> Option<Self>; fn is_multiple_of(self, _: Self) -> bool; fn is_power_of_two(self) -> bool; fn next_power_of_two(self) -> Self; fn checked_next_power_of_two(self) -> Option<Self>; fn to_be_bytes(self) -> [u8; 8]; fn to_le_bytes(self) -> [u8; 8]; fn to_ne_bytes(self) -> [u8; 8]; fn from_be_bytes(_: [u8; 8]) -> Self; fn from_le_bytes(_: [u8; 8]) -> Self; fn from_ne_bytes(_: [u8; 8]) -> Self; fn min_value() -> Self; fn max_value() -> Self; fn midpoint(self, _: u64) -> u64; }
impl<T, const N: usize> Default for array_IntoIter<T, N> {  }
impl<T> From<(T, T, T, T, T)> for [T; 5] {  }
impl fmt_Display for Utf8Error {  }
impl<A> ExactSizeIterator for option_IterMut<A> {  }
impl<T> DerefMut for ManuallyDrop<T> {  }
impl Clone for SeekFrom {  }
impl<T> RangeBounds<T> for RangeToInclusive<&T> {  }
impl Arguments { fn as_str(&self) -> Option<&str>; }
impl PartialOrd for fmt_Error {  }
impl TryFrom<NonZero<i32>> for NonZero<u64> { type Error = TryFromIntError; }
impl Layout { fn from_size_align(_: usize, _: usize) -> Result<Self, LayoutError>; fn from_size_align_unchecked(_: usize, _: usize) -> Self; fn size(&self) -> usize; fn align(&self) -> usize; fn new<T>() -> Self; fn for_value<T>(_: &T) -> Self; fn for_value_raw<T>(_: *const T) -> Self; fn dangling_ptr(&self) -> NonNull<u8>; fn align_to(&self, _: usize) -> Result<Self, LayoutError>; fn pad_to_align(&self) -> Layout; fn repeat(&self, _: usize) -> Result<(Self, usize), LayoutError>; fn extend(&self, _: Self) -> Result<(Self, usize), LayoutError>; fn repeat_packed(&self, _: usize) -> Result<Self, LayoutError>; fn extend_packed(&self, _: Self) -> Result<Self, LayoutError>; fn array<T>(_: usize) -> Result<Self, LayoutError>; }
impl SocketAddr { fn new(_: IpAddr, _: u16) -> SocketAddr; fn ip(&self) -> IpAddr; fn set_ip(&mut self, _: IpAddr); fn port(&self) -> u16; fn set_port(&mut self, _: u16); fn is_ipv4(&self) -> bool; fn is_ipv6(&self) -> bool; }
impl<T> From<range_RangeFrom<T>> for RangeFrom<T> {  }
impl Clone for i32 {  }
impl<F> fmt_Display for fmt_FromFn<F> where F: Fn(&mut Formatter) -> fmt_Result {  }
impl Duration { const ZERO: Duration; const MAX: Duration; fn new(_: u64, _: u32) -> Duration; fn from_secs(_: u64) -> Duration; fn from_millis(_: u64) -> Duration; fn from_micros(_: u64) -> Duration; fn from_nanos(_: u64) -> Duration; fn from_nanos_u128(_: u128) -> Duration; fn from_hours(_: u64) -> Duration; fn from_mins(_: u64) -> Duration; fn is_zero(&self) -> bool; fn as_secs(&self) -> u64; fn subsec_millis(&self) -> u32; fn subsec_micros(&self) -> u32; fn subsec_nanos(&self) -> u32; fn as_millis(&self) -> u128; fn as_micros(&self) -> u128; fn as_nanos(&self) -> u128; fn abs_diff(self, _: Duration) -> Duration; fn checked_add(self, _: Duration) -> Option<Duration>; fn saturating_add(self, _: Duration) -> Duration; fn checked_sub(self, _: Duration) -> Option<Duration>; fn saturating_sub(self, _: Duration) -> Duration; fn checked_mul(self, _: u32) -> Option<Duration>; fn saturating_mul(self, _: u32) -> Duration; fn checked_div(self, _: u32) -> Option<Duration>; fn as_secs_f64(&self) -> f64; fn as_secs_f32(&self) -> f32; fn from_secs_f64(_: f64) -> Duration; fn from_secs_f32(_: f32) -> Duration; fn mul_f64(self, _: f64) -> Duration; fn mul_f32(self, _: f32) -> Duration; fn div_f64(self, _: f64) -> Duration; fn div_f32(self, _: f32) -> Duration; fn div_duration_f64(self, _: Duration) -> f64; fn div_duration_f32(self, _: Duration) -> f32; }
impl<T> [MaybeUninit<T>] { fn write_copy_of_slice(&mut self, _: &[T]) -> &mut [T]; fn write_clone_of_slice(&mut self, _: &[T]) -> &mut [T] where T: Clone; fn assume_init_drop(&mut self); fn assume_init_ref(&self) -> &[T]; fn assume_init_mut(&mut self) -> &mut [T]; }
impl TryFrom<NonZero<u64>> for NonZero<u16> { type Error = TryFromIntError; }
impl<T> Default for [T; 27] where T: Default {  }
impl NonZero<u64> { const BITS: u32; fn leading_zeros(self) -> u32; fn trailing_zeros(self) -> u32; fn isolate_highest_one(self) -> Self; fn isolate_lowest_one(self) -> Self; fn highest_one(self) -> u32; fn lowest_one(self) -> u32; fn count_ones(self) -> NonZero<u32>; const MIN: Self; const MAX: Self; fn checked_add(self, _: u64) -> Option<Self>; fn saturating_add(self, _: u64) -> Self; fn unchecked_add(self, _: u64) -> Self; fn div_ceil(self, _: Self) -> Self; fn checked_next_power_of_two(self) -> Option<Self>; fn ilog2(self) -> u32; fn ilog10(self) -> u32; fn midpoint(self, _: Self) -> Self; fn is_power_of_two(self) -> bool; fn isqrt(self) -> Self; fn cast_signed(self) -> NonZero<i64>; fn bit_width(self) -> NonZero<u32>; fn checked_mul(self, _: Self) -> Option<Self>; fn saturating_mul(self, _: Self) -> Self; fn unchecked_mul(self, _: Self) -> Self; fn checked_pow(self, _: u32) -> Option<Self>; fn saturating_pow(self, _: u32) -> Self; fn from_ascii_bytes<T>(_: T) -> Result<Self, ParseIntError> where T: AsRef<[u8]>; fn from_ascii_bytes_radix<T>(_: T, _: u32) -> Result<Self, ParseIntError> where T: AsRef<[u8]>; fn from_str_radix(_: &str, _: u32) -> Result<Self, ParseIntError>; }
impl Wrapping<u8> { fn reverse_bits(self) -> Self; }
impl<T> SyncView<T> { fn as_pin_mut(self: Pin<&mut Self>) -> Pin<&mut T>; fn from_mut(_: &mut T) -> &mut SyncView<T>; fn from_pin_mut(_: Pin<&mut T>) -> Pin<&mut SyncView<T>>; }
impl Saturating<i128> { const MIN: Self; const MAX: Self; const BITS: u32; fn count_ones(self) -> u32; fn count_zeros(self) -> u32; fn trailing_zeros(self) -> u32; fn rotate_left(self, _: u32) -> Self; fn rotate_right(self, _: u32) -> Self; fn swap_bytes(self) -> Self; fn reverse_bits(self) -> Self; fn from_be(_: Self) -> Self; fn from_le(_: Self) -> Self; fn to_be(self) -> Self; fn to_le(self) -> Self; fn pow(self, _: u32) -> Self; }
impl Default for fmt_Error {  }
impl<T> From<(T, T, T, T, T, T, T, T)> for [T; 8] {  }
impl fmt_Display for TryFromFloatSecsError {  }
impl<T> ExactSizeIterator for result_IterMut<T> {  }
impl<A> DoubleEndedIterator for ops_Range<A> {  }
impl fmt_Display for Location {  }
impl<Idx: Clone> Clone for RangeFrom<Idx> {  }
impl<A: Clone, B: Clone> Clone for iter_Chain<A, B> {  }
impl fmt_Display for fmt_Error {  }
impl PartialOrd for Duration {  }
impl<T> RefMut<T> { fn map<U, F>(_: RefMut<T>, _: F) -> RefMut<U> where F: FnOnce(&mut T) -> &mut U; fn filter_map<U, F>(_: RefMut<T>, _: F) -> Result<RefMut<U>, Self> where F: FnOnce(&mut T) -> Option<&mut U>; fn map_split<U, V, F>(_: RefMut<T>, _: F) -> (RefMut<U>, RefMut<V>) where F: FnOnce(&mut T) -> (&mut U, &mut V); }
impl TryFrom<NonZero<i64>> for NonZero<u16> { type Error = TryFromIntError; }
impl FromStr for i8 { type Err = ParseIntError; }
impl<A, B, C, D, ExA, ExB, ExC, ExD> Extend<(A, B, C, D)> for (ExA, ExB, ExC, ExD) where ExA: Extend<A>, ExB: Extend<B>, ExC: Extend<C>, ExD: Extend<D> {  }
impl From<i8> for AtomicI8 {  }
impl<T, P> DoubleEndedIterator for ChunkBy<T, P> where P: FnMut(&T, &T) -> bool {  }
impl Clone for f128 {  }
impl<T: Ord> Ord for RefCell<T> {  }
impl<T> DoubleEndedIterator for iter_Empty<T> {  }
impl<T> Future for Pending<T> { type Output = T; }
impl TryFrom<NonZero<u128>> for NonZero<u16> { type Error = TryFromIntError; }
impl<T> IntoIterator for Option<T> { type Item = T; type IntoIter = option_IntoIter<T>; }
impl<T> Default for [T; 21] where T: Default {  }
impl Saturating<i8> { fn leading_zeros(self) -> u32; fn abs(self) -> Saturating<i8>; fn signum(self) -> Saturating<i8>; fn is_positive(self) -> bool; fn is_negative(self) -> bool; }
impl<T> From<(T, T, T, T, T, T, T, T, T, T, T)> for [T; 11] {  }
impl<T> ExactSizeIterator for ChunksExact<T> {  }
impl<T: Clone> Clone for Bound<T> {  }
impl<I: Clone> Clone for Enumerate<I> {  }
impl<T> DoubleEndedIterator for iter_Once<T> {  }
impl<T, F: FnOnce() -> T> Deref for LazyCell<T, F> { type Target = T; }
impl<I: Iterator<Item=u16>> Iterator for DecodeUtf16<I> { type Item = Result<char, DecodeUtf16Error>; }
impl TryFrom<NonZero<i64>> for NonZero<usize> { type Error = TryFromIntError; }
impl FromStr for i64 { type Err = ParseIntError; }
impl From<i32> for AtomicI32 {  }
impl<P> DoubleEndedIterator for str_Split<P> {  }
impl ExactSizeIterator for ops_Range<i16> {  }
impl<T> Clone for &T {  }
impl VaList { fn next_arg<T>(&mut self) -> T; }
impl<T> Iterator for slice_IterMut<T> { type Item = &mut T; }
impl Ord for Ipv4Addr {  }
impl<Idx> range_Range<Idx> { fn iter(&self) -> RangeIter<Idx>; }
impl From<NonZero<u8>> for NonZero<u16> {  }
impl<F: Future> IntoFuture for F { type Output = <F as Future>::Output; type IntoFuture = F; }
impl TryFrom<NonZero<usize>> for NonZero<u8> { type Error = TryFromIntError; }
impl<T, U> AsRef<U> for &T where T: AsRef<U> {  }
impl Index<RangeFrom<usize>> for CStr { type Output = CStr; }
impl fmt_Display for ToUppercase {  }
impl<A> IntoIterator for range_Range<A> { type Item = A; type IntoIter = RangeIter<A>; }
impl<T> Default for [T; 15] where T: Default {  }
impl Saturating<i32> { fn leading_zeros(self) -> u32; fn abs(self) -> Saturating<i32>; fn signum(self) -> Saturating<i32>; fn is_positive(self) -> bool; fn is_negative(self) -> bool; }
impl Clone for TypeId {  }
impl<A> Iterator for RangeInclusiveIter<A> { type Item = A; }
impl<I, U> Clone for Flatten<I> where I: Clone + Iterator<Item: IntoIterator<IntoIter=U, Item=<U as Iterator>::Item>>, U: Clone + Iterator {  }
impl<T> PartialOrd for *mut T {  }
impl<A: Clone> Clone for RangeFromIter<A> {  }
impl io_Error { fn raw_os_error(&self) -> Option<Hidden>; fn get_ref(&self) -> Option<&(dyn Error)>; fn get_mut(&mut self) -> Option<&mut (dyn Error)>; fn kind(&self) -> ErrorKind; }
impl<T> Ready<T> { fn into_inner(self) -> T; }
impl<T> UnsafeCell<T> { fn new(_: T) -> UnsafeCell<T>; fn into_inner(self) -> T; fn replace(&self, _: T) -> T; }
impl Deref for IoSlice { type Target = [u8]; }
impl IpAddr { fn is_unspecified(&self) -> bool; fn is_loopback(&self) -> bool; fn is_multicast(&self) -> bool; fn is_ipv4(&self) -> bool; fn is_ipv6(&self) -> bool; fn to_canonical(&self) -> IpAddr; }
impl TryFrom<NonZero<i128>> for NonZero<u64> { type Error = TryFromIntError; }
impl FromStr for u8 { type Err = ParseIntError; }
impl<T: Default> Default for AssertUnwindSafe<T> {  }
impl<T> Option<&mut T> { fn copied(self) -> Option<T>; fn cloned(self) -> Option<T> where T: Clone; }
impl<T: Ord> Ord for Wrapping<T> {  }
impl i64 { fn from_str_radix(_: &str, _: u32) -> Result<i64, ParseIntError>; fn from_ascii_bytes<T>(_: T) -> Result<i64, ParseIntError> where T: AsRef<[u8]>; fn from_ascii_bytes_radix<T>(_: T, _: u32) -> Result<i64, ParseIntError> where T: AsRef<[u8]>; }
impl<T, P> Iterator for SplitMut<T, P> where P: FnMut(&T) -> bool { type Item = &mut [T]; }
impl Ord for Location {  }
impl From<NonZero<u16>> for NonZero<u64> {  }
impl TryFrom<NonZero<usize>> for NonZero<u128> { type Error = TryFromIntError; }
impl Clone for ParseIntError {  }
impl<I> DoubleEndedIterator for Peekable<I> where I: DoubleEndedIterator {  }
impl<T, const N: usize> TryFrom<&[T]> for &[T; N] { type Error = TryFromSliceError; }
impl<T, E> IntoIterator for Result<T, E> { type Item = T; type IntoIter = result_IntoIter<T>; }
impl<T> Default for [T; 9] where T: Default {  }
impl Saturating<i128> { fn leading_zeros(self) -> u32; fn abs(self) -> Saturating<i128>; fn signum(self) -> Saturating<i128>; fn is_positive(self) -> bool; fn is_negative(self) -> bool; }
impl isize { fn from_str_radix(_: &str, _: u32) -> Result<isize, ParseIntError>; fn from_ascii_bytes<T>(_: T) -> Result<isize, ParseIntError> where T: AsRef<[u8]>; fn from_ascii_bytes_radix<T>(_: T, _: u32) -> Result<isize, ParseIntError> where T: AsRef<[u8]>; }
impl<T: Clone, const N: usize> Clone for [T; N] {  }
impl Ord for i64 {  }
impl<T> From<&NonZero<T>> for &T {  }
impl PartialOrd for bool {  }
impl<T> SliceIndex<[T]> for range_RangeInclusive<usize> { type Output = [T]; }
impl<Idx: Clone> Clone for range_RangeToInclusive<Idx> {  }
impl<A, B> PartialOrd<&B> for &A where A: PartialOrd<B> {  }
impl u16 { const MIN: Self; const MAX: Self; const BITS: u32; fn count_ones(self) -> u32; fn count_zeros(self) -> u32; fn leading_zeros(self) -> u32; fn trailing_zeros(self) -> u32; fn leading_ones(self) -> u32; fn trailing_ones(self) -> u32; fn bit_width(self) -> u32; fn isolate_highest_one(self) -> Self; fn isolate_lowest_one(self) -> Self; fn highest_one(self) -> Option<u32>; fn lowest_one(self) -> Option<u32>; fn cast_signed(self) -> i16; fn rotate_left(self, _: u32) -> Self; fn rotate_right(self, _: u32) -> Self; fn funnel_shl(self, _: Self, _: u32) -> Self; fn funnel_shr(self, _: Self, _: u32) -> Self; fn unchecked_funnel_shl(self, _: Self, _: u32) -> Self; fn unchecked_funnel_shr(self, _: Self, _: u32) -> Self; fn swap_bytes(self) -> Self; fn reverse_bits(self) -> Self; fn from_be(_: Self) -> Self; fn from_le(_: Self) -> Self; fn to_be(self) -> Self; fn to_le(self) -> Self; fn checked_add(self, _: Self) -> Option<Self>; fn strict_add(self, _: Self) -> Self; fn unchecked_add(self, _: Self) -> Self; fn checked_add_signed(self, _: i16) -> Option<Self>; fn strict_add_signed(self, _: i16) -> Self; fn checked_sub(self, _: Self) -> Option<Self>; fn strict_sub(self, _: Self) -> Self; fn unchecked_sub(self, _: Self) -> Self; fn checked_sub_signed(self, _: i16) -> Option<Self>; fn strict_sub_signed(self, _: i16) -> Self; fn checked_signed_diff(self, _: Self) -> Option<i16>; fn checked_mul(self, _: Self) -> Option<Self>; fn strict_mul(self, _: Self) -> Self; fn unchecked_mul(self, _: Self) -> Self; fn checked_div(self, _: Self) -> Option<Self>; fn strict_div(self, _: Self) -> Self; fn checked_div_euclid(self, _: Self) -> Option<Self>; fn strict_div_euclid(self, _: Self) -> Self; fn checked_rem(self, _: Self) -> Option<Self>; fn strict_rem(self, _: Self) -> Self; fn checked_rem_euclid(self, _: Self) -> Option<Self>; fn strict_rem_euclid(self, _: Self) -> Self; fn ilog(self, _: Self) -> u32; fn ilog2(self) -> u32; fn ilog10(self) -> u32; fn checked_ilog(self, _: Self) -> Option<u32>; fn checked_ilog2(self) -> Option<u32>; fn checked_ilog10(self) -> Option<u32>; fn checked_neg(self) -> Option<Self>; fn strict_neg(self) -> Self; fn checked_shl(self, _: u32) -> Option<Self>; fn strict_shl(self, _: u32) -> Self; fn unchecked_shl(self, _: u32) -> Self; fn unbounded_shl(self, _: u32) -> u16; fn checked_shr(self, _: u32) -> Option<Self>; fn strict_shr(self, _: u32) -> Self; fn unchecked_shr(self, _: u32) -> Self; fn unbounded_shr(self, _: u32) -> u16; fn checked_pow(self, _: u32) -> Option<Self>; fn strict_pow(self, _: u32) -> Self; fn saturating_add(self, _: Self) -> Self; fn saturating_add_signed(self, _: i16) -> Self; fn saturating_sub(self, _: Self) -> Self; fn saturating_sub_signed(self, _: i16) -> Self; fn saturating_mul(self, _: Self) -> Self; fn saturating_div(self, _: Self) -> Self; fn saturating_pow(self, _: u32) -> Self; fn wrapping_add(self, _: Self) -> Self; fn wrapping_add_signed(self, _: i16) -> Self; fn wrapping_sub(self, _: Self) -> Self; fn wrapping_sub_signed(self, _: i16) -> Self; fn wrapping_mul(self, _: Self) -> Self; fn wrapping_div(self, _: Self) -> Self; fn wrapping_div_euclid(self, _: Self) -> Self; fn wrapping_rem(self, _: Self) -> Self; fn wrapping_rem_euclid(self, _: Self) -> Self; fn wrapping_neg(self) -> Self; fn wrapping_shl(self, _: u32) -> Self; fn wrapping_shr(self, _: u32) -> Self; fn wrapping_pow(self, _: u32) -> Self; fn overflowing_add(self, _: Self) -> (Self, bool); fn carrying_add(self, _: Self, _: bool) -> (Self, bool); fn overflowing_add_signed(self, _: i16) -> (Self, bool); fn overflowing_sub(self, _: Self) -> (Self, bool); fn borrowing_sub(self, _: Self, _: bool) -> (Self, bool); fn overflowing_sub_signed(self, _: i16) -> (Self, bool); fn abs_diff(self, _: Self) -> Self; fn overflowing_mul(self, _: Self) -> (Self, bool); fn carrying_mul(self, _: Self, _: Self) -> (Self, Self); fn carrying_mul_add(self, _: Self, _: Self, _: Self) -> (Self, Self); fn overflowing_div(self, _: Self) -> (Self, bool); fn overflowing_div_euclid(self, _: Self) -> (Self, bool); fn overflowing_rem(self, _: Self) -> (Self, bool); fn overflowing_rem_euclid(self, _: Self) -> (Self, bool); fn overflowing_neg(self) -> (Self, bool); fn overflowing_shl(self, _: u32) -> (Self, bool); fn overflowing_shr(self, _: u32) -> (Self, bool); fn overflowing_pow(self, _: u32) -> (Self, bool); fn pow(self, _: u32) -> Self; fn isqrt(self) -> Self; fn div_euclid(self, _: Self) -> Self; fn rem_euclid(self, _: Self) -> Self; fn div_ceil(self, _: Self) -> Self; fn next_multiple_of(self, _: Self) -> Self; fn checked_next_multiple_of(self, _: Self) -> Option<Self>; fn is_multiple_of(self, _: Self) -> bool; fn is_power_of_two(self) -> bool; fn next_power_of_two(self) -> Self; fn checked_next_power_of_two(self) -> Option<Self>; fn to_be_bytes(self) -> [u8; 2]; fn to_le_bytes(self) -> [u8; 2]; fn to_ne_bytes(self) -> [u8; 2]; fn from_be_bytes(_: [u8; 2]) -> Self; fn from_le_bytes(_: [u8; 2]) -> Self; fn from_ne_bytes(_: [u8; 2]) -> Self; fn min_value() -> Self; fn max_value() -> Self; fn midpoint(self, _: u16) -> u16; }
impl TryFrom<NonZero<isize>> for NonZero<u16> { type Error = TryFromIntError; }
impl FromStr for u64 { type Err = ParseIntError; }
impl<R, F: FnOnce() -> R> FnOnce() for AssertUnwindSafe<F> { type Output = R; }
impl FromStr for SocketAddrV4 { type Err = AddrParseError; }
impl Default for AtomicU8 {  }
impl<T> Ord for *const T {  }
impl<T, P> Iterator for RSplitMut<T, P> where P: FnMut(&T) -> bool { type Item = &mut [T]; }
impl Ord for str {  }
impl From<NonZero<i8>> for NonZero<i16> {  }
impl TryFrom<NonZero<i32>> for NonZero<isize> { type Error = TryFromIntError; }
impl AsRef<CStr> for CStr {  }
impl<T> IntoIterator for &[T] { type Item = &T; type IntoIter = slice_Iter<T>; }
impl<T> Default for [T; 3] where T: Default {  }
impl<A, F> AsyncFn<A> for &F where F: AsyncFn<A> {  }
impl Wrapping<u64> { fn reverse_bits(self) -> Self; }
impl Saturating<u32> { fn leading_zeros(self) -> u32; fn is_power_of_two(self) -> bool; }
impl Error for TryFromSliceError {  }
impl<Ptr: Deref> Pin<Ptr> { fn into_inner_unchecked(_: Pin<Ptr>) -> Ptr; }
impl<T: Clone> Clone for OnceCell<T> {  }
impl TryFrom<&u64> for &NonZero<u64> { type Error = TryFromIntError; }
impl Clone for Ordering {  }
impl FromStr for IpAddr { type Err = AddrParseError; }
impl TryFrom<NonZero<isize>> for NonZero<usize> { type Error = TryFromIntError; }
impl<T> From<T> for RefCell<T> {  }
impl Default for AtomicU64 {  }
impl<T> Borrow<T> for &T {  }
impl Location { fn caller() -> &Location; fn file(&self) -> &str; fn file_as_c_str(&self) -> &CStr; fn line(&self) -> u32; fn column(&self) -> u32; }
impl<T: Ord> Ord for ManuallyDrop<T> {  }
impl<U: Ord, T: Ord> Ord for (U, T) {  }
impl FromStr for NonZero<u64> { type Err = ParseIntError; }
impl<T, const N: usize> Cell<[T; N]> { fn as_array_of_cells(&self) -> &[Cell<T>; N]; }
impl From<NonZero<i16>> for NonZero<i64> {  }
impl TryFrom<NonZero<i64>> for NonZero<isize> { type Error = TryFromIntError; }
impl Write for Sink {  }
impl Iterator for EscapeUnicode { type Item = char; }
impl<T> NonNull<T> { fn without_provenance(_: NonZero<usize>) -> Self; fn dangling() -> Self; fn with_exposed_provenance(_: NonZero<usize>) -> Self; }
impl<T: Default> Default for LazyCell<T> {  }
impl Error for LayoutError {  }
impl<T> Pin<&mut T> { fn static_mut(_: &mut T) -> Pin<&mut T>; }
impl NonZero<i128> { const BITS: u32; fn leading_zeros(self) -> u32; fn trailing_zeros(self) -> u32; fn isolate_highest_one(self) -> Self; fn isolate_lowest_one(self) -> Self; fn highest_one(self) -> u32; fn lowest_one(self) -> u32; fn count_ones(self) -> NonZero<u32>; const MIN: Self; const MAX: Self; fn abs(self) -> Self; fn checked_abs(self) -> Option<Self>; fn overflowing_abs(self) -> (Self, bool); fn saturating_abs(self) -> Self; fn wrapping_abs(self) -> Self; fn unsigned_abs(self) -> NonZero<u128>; fn is_positive(self) -> bool; fn is_negative(self) -> bool; fn checked_neg(self) -> Option<Self>; fn overflowing_neg(self) -> (Self, bool); fn saturating_neg(self) -> Self; fn wrapping_neg(self) -> Self; fn cast_unsigned(self) -> NonZero<u128>; fn checked_mul(self, _: Self) -> Option<Self>; fn saturating_mul(self, _: Self) -> Self; fn unchecked_mul(self, _: Self) -> Self; fn checked_pow(self, _: u32) -> Option<Self>; fn saturating_pow(self, _: u32) -> Self; fn from_ascii_bytes<T>(_: T) -> Result<Self, ParseIntError> where T: AsRef<[u8]>; fn from_ascii_bytes_radix<T>(_: T, _: u32) -> Result<Self, ParseIntError> where T: AsRef<[u8]>; fn from_str_radix(_: &str, _: u32) -> Result<Self, ParseIntError>; }
impl TryFrom<&i16> for &NonZero<i16> { type Error = TryFromIntError; }
impl ExactSizeIterator for RangeInclusive<i16> {  }
impl<T: Clone> Clone for Rev<T> {  }
impl PartialOrd for f64 {  }
impl<T> RangeBounds<T> for range_Range<&T> {  }
impl<T> PartialOrd for PhantomData<T> {  }
impl fmt_Display for BorrowError {  }
impl ExactSizeIterator for RangeIter<u16> {  }
impl<A: Ord, Z: Ord, Y: Ord, X: Ord, W: Ord, V: Ord, U: Ord, T: Ord> Ord for (A, Z, Y, X, W, V, U, T) {  }
impl From<NonZero<u8>> for NonZero<i16> {  }
impl TryFrom<NonZero<i128>> for NonZero<i64> { type Error = TryFromIntError; }
impl<S: Seek> Seek for &mut S {  }
impl FromStr for f64 { type Err = ParseFloatError; }
impl AsMut<str> for str {  }
impl Default for () {  }
impl Default for &CStr {  }
impl<A, F> AsyncFnOnce<A> for &mut F where F: AsyncFnMut<A> { type Output = <F as AsyncFnOnce<A>>::Output; type CallOnceFuture = <F as AsyncFnMut<A>>::CallRefFuture; }
impl TryFrom<&isize> for &NonZero<isize> { type Error = TryFromIntError; }
impl<I: Clone> Clone for StepBy<I> {  }
impl<T> RangeBounds<T> for range_RangeFrom<&T> {  }
impl<I: Iterator, P> Iterator for Filter<I, P> where P: FnMut(&<I as Iterator>::Item) -> bool { type Item = <I as Iterator>::Item; }
impl From<NonZero<u16>> for NonZero<i64> {  }
impl TryFrom<NonZero<isize>> for NonZero<i32> { type Error = TryFromIntError; }
impl Default for u16 {  }
impl<A, B, C, D, E, ExA, ExB, ExC, ExD, ExE> Extend<(A, B, C, D, E)> for (ExA, ExB, ExC, ExD, ExE) where ExA: Extend<A>, ExB: Extend<B>, ExC: Extend<C>, ExD: Extend<D>, ExE: Extend<E> {  }
impl<I: Default> Default for Copied<I> {  }
impl SliceIndex<str> for RangeFrom<usize> { type Output = str; }
impl PartialOrd for usize {  }
impl<T> SliceIndex<[T]> for range_RangeFrom<usize> { type Output = [T]; }
impl<T: PartialOrd> PartialOrd for Cell<T> {  }
impl fmt_Display for Ipv4Addr {  }
impl Atomic<i32> { fn new(_: i32) -> Self; fn from_ptr(_: *mut i32) -> &AtomicI32; fn get_mut(&mut self) -> &mut i32; fn from_mut(_: &mut i32) -> &mut Self; fn get_mut_slice(_: &mut [Self]) -> &mut [i32]; fn from_mut_slice(_: &mut [i32]) -> &mut [Self]; fn into_inner(self) -> i32; fn load(&self, _: Ordering) -> i32; fn store(&self, _: i32, _: Ordering); fn swap(&self, _: i32, _: Ordering) -> i32; fn compare_and_swap(&self, _: i32, _: i32, _: Ordering) -> i32; fn compare_exchange(&self, _: i32, _: i32, _: Ordering, _: Ordering) -> Result<i32, i32>; fn compare_exchange_weak(&self, _: i32, _: i32, _: Ordering, _: Ordering) -> Result<i32, i32>; fn fetch_add(&self, _: i32, _: Ordering) -> i32; fn fetch_sub(&self, _: i32, _: Ordering) -> i32; fn fetch_and(&self, _: i32, _: Ordering) -> i32; fn fetch_nand(&self, _: i32, _: Ordering) -> i32; fn fetch_or(&self, _: i32, _: Ordering) -> i32; fn fetch_xor(&self, _: i32, _: Ordering) -> i32; fn fetch_update<F>(&self, _: Ordering, _: Ordering, _: F) -> Result<i32, i32> where F: FnMut(i32) -> Option<i32>; fn try_update(&self, _: Ordering, _: Ordering, _: impl FnMut(i32) -> Option<i32>) -> Result<i32, i32>; fn update(&self, _: Ordering, _: Ordering, _: impl FnMut(i32) -> i32) -> i32; fn fetch_max(&self, _: i32, _: Ordering) -> i32; fn fetch_min(&self, _: i32, _: Ordering) -> i32; fn as_ptr(&self) -> *mut i32; }
impl<A> DoubleEndedIterator for RangeInclusiveIter<A> {  }
impl<H> Default for BuildHasherDefault<H> {  }
impl<T> ExactSizeIterator for RChunks<T> {  }
impl BitOr<&Ipv4Addr> for Ipv4Addr { type Output = Ipv4Addr; }
impl TryFrom<NonZero<u16>> for NonZero<i8> { type Error = TryFromIntError; }
impl Default for i16 {  }
impl Wrapping<i8> { fn reverse_bits(self) -> Self; }
impl SliceIndex<str> for RangeFull { type Output = str; }
impl fmt_Display for i8 {  }
impl<P> DoubleEndedIterator for SplitTerminator<P> {  }
impl ExactSizeIterator for ops_Range<i32> {  }
impl<F: Clone> Clone for OnceWith<F> {  }
impl PartialOrd for ErrorKind {  }
impl f32 { const RADIX: u32; const BITS: u32; const MANTISSA_DIGITS: u32; const DIGITS: u32; const EPSILON: Self; const MIN: Self; const MIN_POSITIVE: Self; const MAX: Self; const MIN_EXP: i32; const MAX_EXP: i32; const MIN_10_EXP: i32; const MAX_10_EXP: i32; const NAN: Self; const INFINITY: Self; const NEG_INFINITY: Self; fn is_nan(self) -> bool; fn is_infinite(self) -> bool; fn is_finite(self) -> bool; fn is_subnormal(self) -> bool; fn is_normal(self) -> bool; fn classify(self) -> FpCategory; fn is_sign_positive(self) -> bool; fn is_sign_negative(self) -> bool; fn next_up(self) -> Self; fn next_down(self) -> Self; fn recip(self) -> f32; fn to_degrees(self) -> f32; fn to_radians(self) -> f32; fn max(self, _: f32) -> f32; fn min(self, _: f32) -> f32; fn midpoint(self, _: f32) -> f32; fn to_int_unchecked<Int>(self) -> Int; fn to_bits(self) -> u32; fn from_bits(_: u32) -> Self; fn to_be_bytes(self) -> [u8; 4]; fn to_le_bytes(self) -> [u8; 4]; fn to_ne_bytes(self) -> [u8; 4]; fn from_be_bytes(_: [u8; 4]) -> Self; fn from_le_bytes(_: [u8; 4]) -> Self; fn from_ne_bytes(_: [u8; 4]) -> Self; fn total_cmp(&self, _: &Self) -> cmp_Ordering; fn clamp(self, _: f32, _: f32) -> f32; fn abs(self) -> f32; fn signum(self) -> f32; fn copysign(self, _: f32) -> f32; fn algebraic_add(self, _: f32) -> f32; fn algebraic_sub(self, _: f32) -> f32; fn algebraic_mul(self, _: f32) -> f32; fn algebraic_div(self, _: f32) -> f32; fn algebraic_rem(self, _: f32) -> f32; }
impl Default for &mut str {  }
impl<T: Clone, const N: usize> Clone for array_IntoIter<T, N> {  }
impl<A> Iterator for RangeFromIter<A> { type Item = A; }
impl BitOr<&Ipv6Addr> for Ipv6Addr { type Output = Ipv6Addr; }
impl FromStr for NonZero<i16> { type Err = ParseIntError; }
impl<T> RefCell<T> { fn borrow(&self) -> Ref<T>; fn try_borrow(&self) -> Result<Ref<T>, BorrowError>; fn borrow_mut(&self) -> RefMut<T>; fn try_borrow_mut(&self) -> Result<RefMut<T>, BorrowMutError>; fn as_ptr(&self) -> *mut T; fn get_mut(&mut self) -> &mut T; fn try_borrow_unguarded(&self) -> Result<&T, BorrowError>; }
impl<P> Clone for str_RSplit<P> {  }
impl<T> UnsafeCell<T> { fn from_mut(_: &mut T) -> &mut UnsafeCell<T>; fn get(&self) -> *mut T; fn get_mut(&mut self) -> &mut T; fn raw_get(_: *const Self) -> *mut T; fn as_ref_unchecked(&self) -> &T; fn as_mut_unchecked(&self) -> &mut T; }
impl TryFrom<NonZero<u32>> for NonZero<i16> { type Error = TryFromIntError; }
impl<T> NonZero<T> { fn new(_: T) -> Option<Self>; fn new_unchecked(_: T) -> Self; fn get(self) -> T; }
impl Default for f64 {  }
impl DivAssign<u32> for Duration {  }
impl<T> NonNull<T> { fn new_unchecked(_: *mut T) -> Self; fn new(_: *mut T) -> Option<Self>; fn from_ref(_: &T) -> Self; fn from_mut(_: &mut T) -> Self; fn addr(self) -> NonZero<usize>; fn expose_provenance(self) -> NonZero<usize>; fn with_addr(self, _: NonZero<usize>) -> Self; fn map_addr(self, _: impl FnOnce(NonZero<usize>) -> NonZero<usize>) -> Self; fn as_ptr(self) -> *mut T; fn as_ref(&self) -> &T; fn as_mut(&mut self) -> &mut T; fn cast<U>(self) -> NonNull<U>; fn try_cast_aligned<U>(self) -> Option<NonNull<U>>; fn offset(self, _: isize) -> Self; fn byte_offset(self, _: isize) -> Self; fn add(self, _: usize) -> Self; fn byte_add(self, _: usize) -> Self; fn sub(self, _: usize) -> Self; fn byte_sub(self, _: usize) -> Self; fn offset_from(self, _: NonNull<T>) -> isize; fn byte_offset_from<U>(self, _: NonNull<U>) -> isize; fn offset_from_unsigned(self, _: NonNull<T>) -> usize; fn byte_offset_from_unsigned<U>(self, _: NonNull<U>) -> usize; fn read(self) -> T; fn read_volatile(self) -> T; fn read_unaligned(self) -> T; fn copy_to(self, _: NonNull<T>, _: usize); fn copy_to_nonoverlapping(self, _: NonNull<T>, _: usize); fn copy_from(self, _: NonNull<T>, _: usize); fn copy_from_nonoverlapping(self, _: NonNull<T>, _: usize); fn drop_in_place(self); fn write(self, _: T); fn write_bytes(self, _: u8, _: usize); fn write_volatile(self, _: T); fn write_unaligned(self, _: T); fn replace(self, _: T) -> T; fn swap(self, _: NonNull<T>); fn align_offset(self, _: usize) -> usize; fn is_aligned(self) -> bool; }
impl fmt_Display for i64 {  }
impl DoubleEndedIterator for str_Lines {  }
impl<T: Default> Default for Wrapping<T> {  }
impl<F: Clone> Clone for RepeatWith<F> {  }
impl PartialOrd for u32 {  }
impl PartialOrd for Ipv6Addr {  }
impl RawWakerVTable { fn new(_: fn(*const ()) -> RawWaker, _: fn(*const ()), _: fn(*const ()), _: fn(*const ())) -> Self; }
impl SliceIndex<str> for (Bound<usize>, Bound<usize>) { type Output = str; }
impl<T, P> DoubleEndedIterator for SplitMut<T, P> where P: FnMut(&T) -> bool {  }
impl<X: Default, W: Default, V: Default, U: Default, T: Default> Default for (X, W, V, U, T) {  }
impl Clone for EscapeDefault {  }
impl<T> Iterator for result_IntoIter<T> { type Item = T; }
impl Ord for i128 {  }
impl Neg for NonZero<i32> { type Output = NonZero<i32>; }
impl<A, F: FnOnce() -> A> Iterator for OnceWith<F> { type Item = A; }
impl<T, E> Result<&mut T, E> { fn copied(self) -> Result<T, E>; fn cloned(self) -> Result<T, E> where T: Clone; }
impl<P> Clone for str_SplitN<P> {  }
impl TryFrom<NonZero<u64>> for NonZero<i16> { type Error = TryFromIntError; }
impl Clone for ParseFloatError {  }
impl<A, B, C, D, E, F, ExA, ExB, ExC, ExD, ExE, ExF> FromIterator<(A, B, C, D, E, F)> for (ExA, ExB, ExC, ExD, ExE, ExF) where ExA: Default + Extend<A>, ExB: Default + Extend<B>, ExC: Default + Extend<C>, ExD: Default + Extend<D>, ExE: Default + Extend<E>, ExF: Default + Extend<F> {  }
impl<T> slice_IterMut<T> { fn into_slice(self) -> &mut [T]; fn as_slice(&self) -> &[T]; }
impl<T, F> From<T> for LazyCell<T, F> {  }
impl<T> From<[T; 2]> for (T, T) {  }
impl<T: fmt_Display> fmt_Display for &mut T {  }
impl Default for Alignment {  }
impl Clone for Ipv6Addr {  }
impl<P> Iterator for RSplitTerminator<P> { type Item = &str; }
impl<T, P> Clone for slice_Split<T, P> where P: Clone + FnMut(&T) -> bool {  }
impl<T: PartialOrd> PartialOrd for Option<T> {  }
impl<T> From<T> for AssertUnwindSafe<T> {  }
impl<T> DoubleEndedIterator for Chunks<T> {  }
impl<D: Default, C: Default, B: Default, A: Default, Z: Default, Y: Default, X: Default, W: Default, V: Default, U: Default, T: Default> Default for (D, C, B, A, Z, Y, X, W, V, U, T) {  }
impl Clone for u16 {  }
impl Iterator for EscapeAscii { type Item = u8; }
impl<T, const N: usize> AsRef<[MaybeUninit<T>; N]> for MaybeUninit<[T; N]> {  }
impl<T, F> DropGuard<T, F> where F: FnOnce(T) { fn new(_: T, _: F) -> Self; fn dismiss(_: Self) -> T; }
impl Neg for &NonZero<i64> { type Output = <NonZero<i64> as Neg>::Output; }
impl<H: Default + Hasher> BuildHasher for BuildHasherDefault<H> { type Hasher = H; }
impl<P> Clone for RMatchIndices<P> {  }
impl BitOrAssign for Ipv4Addr {  }
impl TryFrom<NonZero<u128>> for NonZero<i8> { type Error = TryFromIntError; }
impl<A, B, C, D, E, F, G, H, I, J, K, L, ExA, ExB, ExC, ExD, ExE, ExF, ExG, ExH, ExI, ExJ, ExK, ExL> FromIterator<(A, B, C, D, E, F, G, H, I, J, K, L)> for (ExA, ExB, ExC, ExD, ExE, ExF, ExG, ExH, ExI, ExJ, ExK, ExL) where ExA: Default + Extend<A>, ExB: Default + Extend<B>, ExC: Default + Extend<C>, ExD: Default + Extend<D>, ExE: Default + Extend<E>, ExF: Default + Extend<F>, ExG: Default + Extend<G>, ExH: Default + Extend<H>, ExI: Default + Extend<I>, ExJ: Default + Extend<J>, ExK: Default + Extend<K>, ExL: Default + Extend<L> {  }
impl Saturating<u8> { const MIN: Self; const MAX: Self; const BITS: u32; fn count_ones(self) -> u32; fn count_zeros(self) -> u32; fn trailing_zeros(self) -> u32; fn rotate_left(self, _: u32) -> Self; fn rotate_right(self, _: u32) -> Self; fn swap_bytes(self) -> Self; fn reverse_bits(self) -> Self; fn from_be(_: Self) -> Self; fn from_le(_: Self) -> Self; fn to_be(self) -> Self; fn to_le(self) -> Self; fn pow(self, _: u32) -> Self; }
impl<Idx: Default> Default for ops_Range<Idx> {  }
impl<I> Iterator for StepBy<I> where I: Iterator { type Item = <I as Iterator>::Item; }
impl<T> From<[T; 5]> for (T, T, T, T, T) {  }
impl<I, T> Iterator for Copied<I> where I: Iterator<Item=&T> { type Item = T; }
impl fmt_Display for GetDisjointMutError {  }
impl<T> Deref for ManuallyDrop<T> { type Target = T; }
impl<T, P> Iterator for SplitNMut<T, P> where P: FnMut(&T) -> bool { type Item = &mut [T]; }
impl Clone for AddrParseError {  }
impl<P> Iterator for RMatchIndices<P> { type Item = (usize, &str); }
impl PartialOrd for isize {  }
impl<T> Clone for Chunks<T> {  }
impl<T, U> PartialOrd<SyncView<U>> for SyncView<T> where T: PartialOrd<U> {  }
impl<A: Clone> ExactSizeIterator for RepeatN<A> {  }
impl Clone for Utf8Chunk {  }
impl fmt_Display for EscapeUnicode {  }
impl<T> From<RangeInclusive<T>> for range_RangeInclusive<T> {  }
impl<T, const N: usize> DoubleEndedIterator for ArrayWindows<T, N> {  }
impl Clone for i16 {  }
impl<B, I: Iterator, F> Iterator for FilterMap<I, F> where F: FnMut(<I as Iterator>::Item) -> Option<B> { type Item = B; }
impl Clone for CharTryFromError {  }
impl Ord for PhantomPinned {  }
impl FromStr for NonZero<isize> { type Err = ParseIntError; }
impl Clone for str_Lines {  }
impl<T, E> Poll<Result<T, E>> { fn map_ok<U, F>(self, _: F) -> Poll<Result<U, E>> where F: FnOnce(T) -> U; fn map_err<U, F>(self, _: F) -> Poll<Result<T, U>> where F: FnOnce(E) -> U; }
impl TryFrom<NonZero<u128>> for NonZero<i128> { type Error = TryFromIntError; }
impl Ipv4Addr { fn new(_: u8, _: u8, _: u8, _: u8) -> Ipv4Addr; const BITS: u32; fn to_bits(self) -> u32; fn from_bits(_: u32) -> Ipv4Addr; const LOCALHOST: Self; const UNSPECIFIED: Self; const BROADCAST: Self; fn octets(&self) -> [u8; 4]; fn from_octets(_: [u8; 4]) -> Ipv4Addr; fn is_unspecified(&self) -> bool; fn is_loopback(&self) -> bool; fn is_private(&self) -> bool; fn is_link_local(&self) -> bool; fn is_multicast(&self) -> bool; fn is_broadcast(&self) -> bool; fn is_documentation(&self) -> bool; fn to_ipv6_compatible(&self) -> Ipv6Addr; fn to_ipv6_mapped(&self) -> Ipv6Addr; }
impl<T> Default for [T; 28] where T: Default {  }
impl NonZero<i8> { const BITS: u32; fn leading_zeros(self) -> u32; fn trailing_zeros(self) -> u32; fn isolate_highest_one(self) -> Self; fn isolate_lowest_one(self) -> Self; fn highest_one(self) -> u32; fn lowest_one(self) -> u32; fn count_ones(self) -> NonZero<u32>; const MIN: Self; const MAX: Self; fn abs(self) -> Self; fn checked_abs(self) -> Option<Self>; fn overflowing_abs(self) -> (Self, bool); fn saturating_abs(self) -> Self; fn wrapping_abs(self) -> Self; fn unsigned_abs(self) -> NonZero<u8>; fn is_positive(self) -> bool; fn is_negative(self) -> bool; fn checked_neg(self) -> Option<Self>; fn overflowing_neg(self) -> (Self, bool); fn saturating_neg(self) -> Self; fn wrapping_neg(self) -> Self; fn cast_unsigned(self) -> NonZero<u8>; fn checked_mul(self, _: Self) -> Option<Self>; fn saturating_mul(self, _: Self) -> Self; fn unchecked_mul(self, _: Self) -> Self; fn checked_pow(self, _: u32) -> Option<Self>; fn saturating_pow(self, _: u32) -> Self; fn from_ascii_bytes<T>(_: T) -> Result<Self, ParseIntError> where T: AsRef<[u8]>; fn from_ascii_bytes_radix<T>(_: T, _: u32) -> Result<Self, ParseIntError> where T: AsRef<[u8]>; fn from_str_radix(_: &str, _: u32) -> Result<Self, ParseIntError>; }
impl Wrapping<i64> { fn reverse_bits(self) -> Self; }
impl<T> From<[T; 8]> for (T, T, T, T, T, T, T, T) {  }
impl ExactSizeIterator for RangeInclusiveIter<i8> {  }
impl DebugSet { fn entry(&mut self, _: &(dyn Debug)) -> &mut Self; fn entry_with(&mut self, _: impl FnOnce(&mut Formatter) -> fmt_Result) -> &mut Self; fn entries<D, I>(&mut self, _: I) -> &mut Self where I: IntoIterator<Item=D>; fn finish_non_exhaustive(&mut self) -> fmt_Result; fn finish(&mut self) -> fmt_Result; }
impl Mul<u32> for Duration { type Output = Duration; }
impl Ord for u16 {  }
impl<T> Iterator for Windows<T> { type Item = &[T]; }
impl<Idx> range_RangeInclusive<Idx> { fn iter(&self) -> RangeInclusiveIter<Idx>; }
impl PartialOrd for str {  }
impl<A, F> FnMut<A> for &mut F where F: FnMut<A> {  }
impl<T> From<*mut T> for AtomicPtr<T> {  }
impl<T> DoubleEndedIterator for RChunksExactMut<T> {  }
impl Clone for f64 {  }
impl<T: Ord> Ord for Reverse<T> {  }
impl BitAnd<&Ipv4Addr> for Ipv4Addr { type Output = Ipv4Addr; }
impl Clone for char_EscapeDefault {  }
impl<T: Ord> Ord for Cell<T> {  }
impl<T, F> DerefMut for DropGuard<T, F> where F: FnOnce(T) {  }
impl<T> Iterator for iter_Empty<T> { type Item = T; }
impl<A: Clone> Iterator for iter_Repeat<A> { type Item = A; }
impl<P> Clone for str_SplitInclusive<P> {  }
impl TryFrom<NonZero<usize>> for NonZero<i32> { type Error = TryFromIntError; }
impl Iterator for ToUppercase { type Item = char; }
impl<T> Default for [T; 22] where T: Default {  }
impl From<Ipv6Addr> for IpAddr {  }
impl<T> From<[T; 11]> for (T, T, T, T, T, T, T, T, T, T, T) {  }
impl<T> ExactSizeIterator for ChunksMut<T> {  }
impl cmp_Ordering { fn is_eq(self) -> bool; fn is_ne(self) -> bool; fn is_lt(self) -> bool; fn is_gt(self) -> bool; fn is_le(self) -> bool; fn is_ge(self) -> bool; fn reverse(self) -> cmp_Ordering; fn then(self, _: cmp_Ordering) -> cmp_Ordering; fn then_with<F>(self, _: F) -> cmp_Ordering where F: FnOnce() -> cmp_Ordering; }
impl<T> SliceIndex<[T]> for ops_Range<usize> { type Output = [T]; }
impl<W: fmt_Write> fmt_Write for &mut W {  }
impl PartialOrd for i32 {  }
impl<T> Iterator for iter_Once<T> { type Item = T; }
impl Clone for ParseBoolError {  }
impl fmt_Display for ErrorKind {  }
impl<A, B, C, D, E, F, ExA, ExB, ExC, ExD, ExE, ExF> Extend<(A, B, C, D, E, F)> for (ExA, ExB, ExC, ExD, ExE, ExF) where ExA: Extend<A>, ExB: Extend<B>, ExC: Extend<C>, ExD: Extend<D>, ExE: Extend<E>, ExF: Extend<F> {  }
impl DoubleEndedIterator for str_Bytes {  }
impl DebugStruct { fn field(&mut self, _: &str, _: &(dyn Debug)) -> &mut Self; fn field_with(&mut self, _: &str, _: impl FnOnce(&mut Formatter) -> fmt_Result) -> &mut Self; fn finish_non_exhaustive(&mut self) -> fmt_Result; fn finish(&mut self) -> fmt_Result; }
impl<T> ChunksExactMut<T> { fn into_remainder(self) -> &mut [T]; }
impl ExactSizeIterator for ops_Range<isize> {  }
impl<T> Clone for *mut T {  }
impl BitAnd<&Ipv6Addr> for Ipv6Addr { type Output = Ipv6Addr; }
impl Clone for ToLowercase {  }
impl Clone for str_EscapeUnicode {  }
impl<T> Atomic<*mut T> { fn new(_: *mut T) -> AtomicPtr<T>; fn from_ptr(_: *mut *mut T) -> &AtomicPtr<T>; fn get_mut(&mut self) -> &mut *mut T; fn from_mut(_: &mut *mut T) -> &mut Self; fn get_mut_slice(_: &mut [Self]) -> &mut [*mut T]; fn from_mut_slice(_: &mut [*mut T]) -> &mut [Self]; fn into_inner(self) -> *mut T; fn load(&self, _: Ordering) -> *mut T; fn store(&self, _: *mut T, _: Ordering); fn swap(&self, _: *mut T, _: Ordering) -> *mut T; fn compare_and_swap(&self, _: *mut T, _: *mut T, _: Ordering) -> *mut T; fn compare_exchange(&self, _: *mut T, _: *mut T, _: Ordering, _: Ordering) -> Result<*mut T, *mut T>; fn compare_exchange_weak(&self, _: *mut T, _: *mut T, _: Ordering, _: Ordering) -> Result<*mut T, *mut T>; fn fetch_update<F>(&self, _: Ordering, _: Ordering, _: F) -> Result<*mut T, *mut T> where F: FnMut(*mut T) -> Option<*mut T>; fn try_update(&self, _: Ordering, _: Ordering, _: impl FnMut(*mut T) -> Option<*mut T>) -> Result<*mut T, *mut T>; fn update(&self, _: Ordering, _: Ordering, _: impl FnMut(*mut T) -> *mut T) -> *mut T; fn fetch_ptr_add(&self, _: usize, _: Ordering) -> *mut T; fn fetch_ptr_sub(&self, _: usize, _: Ordering) -> *mut T; fn fetch_byte_add(&self, _: usize, _: Ordering) -> *mut T; fn fetch_byte_sub(&self, _: usize, _: Ordering) -> *mut T; fn fetch_or(&self, _: usize, _: Ordering) -> *mut T; fn fetch_and(&self, _: usize, _: Ordering) -> *mut T; fn fetch_xor(&self, _: usize, _: Ordering) -> *mut T; fn as_ptr(&self) -> *mut *mut T; }
impl TryFrom<NonZero<i8>> for NonZero<u8> { type Error = TryFromIntError; }
impl FromStr for Ipv4Addr { type Err = AddrParseError; }
impl<T> Default for [T; 16] where T: Default {  }
impl Not for Ipv6Addr { type Output = Ipv6Addr; }
impl<T> ExactSizeIterator for RChunksExactMut<T> {  }
impl SliceIndex<str> for ops_Range<usize> { type Output = str; }
impl<I, U> Iterator for Flatten<I> where I: Iterator<Item: IntoIterator<IntoIter=U, Item=<U as Iterator>::Item>>, U: Iterator { type Item = <U as Iterator>::Item; }
impl<T> Iterator for ChunksExact<T> { type Item = &[T]; }
impl TryFrom<u32> for NonZero<u32> { type Error = TryFromIntError; }
impl u8 { fn format_into(self, _: &mut NumBuffer<Self>) -> &str; }
impl<U: PartialOrd, T: PartialOrd> PartialOrd for (U, T) {  }
impl Clone for TryFromFloatSecsError {  }
impl<T> Default for Option<T> {  }
impl<Idx: PartialOrd<Idx>> ops_Range<Idx> { fn contains<U>(&self, _: &U) -> bool where Idx: PartialOrd<U>, U: PartialOrd<Idx>; fn is_empty(&self) -> bool where Idx: PartialOrd<Idx>; }
impl<T: PartialOrd> PartialOrd for Wrapping<T> {  }
impl<T: Ord> Ord for Option<T> {  }
impl FromStr for NonZero<u16> { type Err = ParseIntError; }
impl Div<u32> for Duration { type Output = Duration; }
impl From<NonZero<u16>> for NonZero<u32> {  }
impl TryFrom<NonZero<i8>> for NonZero<u128> { type Error = TryFromIntError; }
impl<T, const N: usize> AsRef<[T]> for [T; N] {  }
impl Saturating<u64> { const MIN: Self; const MAX: Self; const BITS: u32; fn count_ones(self) -> u32; fn count_zeros(self) -> u32; fn trailing_zeros(self) -> u32; fn rotate_left(self, _: u32) -> Self; fn rotate_right(self, _: u32) -> Self; fn swap_bytes(self) -> Self; fn reverse_bits(self) -> Self; fn from_be(_: Self) -> Self; fn from_le(_: Self) -> Self; fn to_be(self) -> Self; fn to_le(self) -> Self; fn pow(self, _: u32) -> Self; }
impl<T> Default for [T; 10] where T: Default {  }
impl From<[u16; 8]> for IpAddr {  }
impl Ord for cmp_Ordering {  }
impl Error for ! {  }
impl PanicMessage { fn as_str(&self) -> Option<&str>; }
impl<T, F> LazyCell<T, F> { fn get_mut(_: &mut LazyCell<T, F>) -> Option<&mut T>; fn get(_: &LazyCell<T, F>) -> Option<&T>; }
impl<T, const N: usize> [[T; N]] { fn as_flattened(&self) -> &[T]; fn as_flattened_mut(&mut self) -> &mut [T]; }
impl TryFrom<i8> for NonZero<i8> { type Error = TryFromIntError; }
impl<T> DerefMut for &mut T {  }
impl u32 { fn from_str_radix(_: &str, _: u32) -> Result<u32, ParseIntError>; fn from_ascii_bytes<T>(_: T) -> Result<u32, ParseIntError> where T: AsRef<[u8]>; fn from_ascii_bytes_radix<T>(_: T, _: u32) -> Result<u32, ParseIntError> where T: AsRef<[u8]>; }
impl Default for AtomicI8 {  }
impl CStr { fn from_ptr(_: *const c_char) -> &CStr; fn from_bytes_until_nul(_: &[u8]) -> Result<&CStr, FromBytesUntilNulError>; fn from_bytes_with_nul(_: &[u8]) -> Result<&Self, FromBytesWithNulError>; fn from_bytes_with_nul_unchecked(_: &[u8]) -> &CStr; fn as_ptr(&self) -> *const c_char; fn count_bytes(&self) -> usize; fn is_empty(&self) -> bool; fn to_bytes(&self) -> &[u8]; fn to_bytes_with_nul(&self) -> &[u8]; fn to_str(&self) -> Result<&str, Utf8Error>; fn display(&self) -> Display; }
impl<T: Ord> Ord for [T] {  }
impl<P> Iterator for str_RSplit<P> { type Item = &str; }
impl<T> Cell<T> { fn new(_: T) -> Cell<T>; fn set(&self, _: T); fn swap(&self, _: &Self); fn replace(&self, _: T) -> T; fn into_inner(self) -> T; }
impl From<NonZero<u64>> for NonZero<u128> {  }
impl TryFrom<NonZero<i16>> for NonZero<u32> { type Error = TryFromIntError; }
impl<T> AsRef<[Cell<T>]> for Cell<[T]> {  }
impl Atomic<u32> { fn new(_: u32) -> Self; fn from_ptr(_: *mut u32) -> &AtomicU32; fn get_mut(&mut self) -> &mut u32; fn from_mut(_: &mut u32) -> &mut Self; fn get_mut_slice(_: &mut [Self]) -> &mut [u32]; fn from_mut_slice(_: &mut [u32]) -> &mut [Self]; fn into_inner(self) -> u32; fn load(&self, _: Ordering) -> u32; fn store(&self, _: u32, _: Ordering); fn swap(&self, _: u32, _: Ordering) -> u32; fn compare_and_swap(&self, _: u32, _: u32, _: Ordering) -> u32; fn compare_exchange(&self, _: u32, _: u32, _: Ordering, _: Ordering) -> Result<u32, u32>; fn compare_exchange_weak(&self, _: u32, _: u32, _: Ordering, _: Ordering) -> Result<u32, u32>; fn fetch_add(&self, _: u32, _: Ordering) -> u32; fn fetch_sub(&self, _: u32, _: Ordering) -> u32; fn fetch_and(&self, _: u32, _: Ordering) -> u32; fn fetch_nand(&self, _: u32, _: Ordering) -> u32; fn fetch_or(&self, _: u32, _: Ordering) -> u32; fn fetch_xor(&self, _: u32, _: Ordering) -> u32; fn fetch_update<F>(&self, _: Ordering, _: Ordering, _: F) -> Result<u32, u32> where F: FnMut(u32) -> Option<u32>; fn try_update(&self, _: Ordering, _: Ordering, _: impl FnMut(u32) -> Option<u32>) -> Result<u32, u32>; fn update(&self, _: Ordering, _: Ordering, _: impl FnMut(u32) -> u32) -> u32; fn fetch_max(&self, _: u32, _: Ordering) -> u32; fn fetch_min(&self, _: u32, _: Ordering) -> u32; fn as_ptr(&self) -> *mut u32; }
impl<T> Default for [T; 4] where T: Default {  }
impl NonZero<u128> { const BITS: u32; fn leading_zeros(self) -> u32; fn trailing_zeros(self) -> u32; fn isolate_highest_one(self) -> Self; fn isolate_lowest_one(self) -> Self; fn highest_one(self) -> u32; fn lowest_one(self) -> u32; fn count_ones(self) -> NonZero<u32>; const MIN: Self; const MAX: Self; fn checked_add(self, _: u128) -> Option<Self>; fn saturating_add(self, _: u128) -> Self; fn unchecked_add(self, _: u128) -> Self; fn div_ceil(self, _: Self) -> Self; fn checked_next_power_of_two(self) -> Option<Self>; fn ilog2(self) -> u32; fn ilog10(self) -> u32; fn midpoint(self, _: Self) -> Self; fn is_power_of_two(self) -> bool; fn isqrt(self) -> Self; fn cast_signed(self) -> NonZero<i128>; fn bit_width(self) -> NonZero<u32>; fn checked_mul(self, _: Self) -> Option<Self>; fn saturating_mul(self, _: Self) -> Self; fn unchecked_mul(self, _: Self) -> Self; fn checked_pow(self, _: u32) -> Option<Self>; fn saturating_pow(self, _: u32) -> Self; fn from_ascii_bytes<T>(_: T) -> Result<Self, ParseIntError> where T: AsRef<[u8]>; fn from_ascii_bytes_radix<T>(_: T, _: u32) -> Result<Self, ParseIntError> where T: AsRef<[u8]>; fn from_str_radix(_: &str, _: u32) -> Result<Self, ParseIntError>; }
impl<T> From<T> for Option<T> {  }
impl Error for FromBytesUntilNulError {  }
impl<Ptr: DerefMut> Pin<Ptr> { fn as_mut(&mut self) -> Pin<&mut <Ptr as Deref>::Target> where Ptr: DerefMut; fn as_deref_mut(self: Pin<&mut Self>) -> Pin<&mut <Ptr as Deref>::Target> where Ptr: DerefMut; fn set(&mut self, _: <Ptr as Deref>::Target); }
impl<T> Clone for MaybeUninit<T> {  }
impl<T> Iterator for RChunks<T> { type Item = &[T]; }
impl<H: Hasher> Hasher for &mut H {  }
impl TryFrom<i128> for NonZero<i128> { type Error = TryFromIntError; }
impl<X: PartialOrd, W: PartialOrd, V: PartialOrd, U: PartialOrd, T: PartialOrd> PartialOrd for (X, W, V, U, T) {  }
impl<T, F> Iterator for Successors<T, F> where F: FnMut(&T) -> Option<T> { type Item = T; }
impl<Ptr> DerefMut for Pin<Ptr> where Ptr: DerefMut {  }
impl<T> From<T> for Cell<T> {  }
impl Default for AtomicI64 {  }
impl<T> Borrow<T> for T {  }
impl<T: PartialOrd> PartialOrd for ManuallyDrop<T> {  }
impl Hasher for SipHasher {  }
impl<T: Ord> Ord for (T,) {  }
impl<T> Cell<[T]> { fn as_slice_of_cells(&self) -> &[Cell<T>]; }
impl From<NonZero<i16>> for NonZero<i32> {  }
impl<B, I: Iterator, P> Iterator for MapWhile<I, P> where P: FnMut(<I as Iterator>::Item) -> Option<B> { type Item = B; }
impl TryFrom<NonZero<i32>> for NonZero<u8> { type Error = TryFromIntError; }
impl ExactSizeIterator for ToTitlecase {  }
impl<A, F> AsyncFnMut<A> for &mut F where F: AsyncFnMut<A> { type CallRefFuture = <F as AsyncFnMut<A>>::CallRefFuture; }
impl fmt_Display for Display {  }
impl Error for ParseBoolError {  }
impl<T> Pin<&T> { fn static_ref(_: &T) -> Pin<&T>; }
impl ExactSizeIterator for RangeInclusive<NonZero<usize>> {  }
impl TryFrom<NonZero<u32>> for NonZero<u16> { type Error = TryFromIntError; }
impl Atomic<bool> { fn new(_: bool) -> AtomicBool; fn from_ptr(_: *mut bool) -> &AtomicBool; fn get_mut(&mut self) -> &mut bool; fn from_mut(_: &mut bool) -> &mut Self; fn get_mut_slice(_: &mut [Self]) -> &mut [bool]; fn from_mut_slice(_: &mut [bool]) -> &mut [Self]; fn into_inner(self) -> bool; fn load(&self, _: Ordering) -> bool; fn store(&self, _: bool, _: Ordering); fn swap(&self, _: bool, _: Ordering) -> bool; fn compare_and_swap(&self, _: bool, _: bool, _: Ordering) -> bool; fn compare_exchange(&self, _: bool, _: bool, _: Ordering, _: Ordering) -> Result<bool, bool>; fn compare_exchange_weak(&self, _: bool, _: bool, _: Ordering, _: Ordering) -> Result<bool, bool>; fn fetch_and(&self, _: bool, _: Ordering) -> bool; fn fetch_nand(&self, _: bool, _: Ordering) -> bool; fn fetch_or(&self, _: bool, _: Ordering) -> bool; fn fetch_xor(&self, _: bool, _: Ordering) -> bool; fn fetch_not(&self, _: Ordering) -> bool; fn as_ptr(&self) -> *mut bool; fn fetch_update<F>(&self, _: Ordering, _: Ordering, _: F) -> Result<bool, bool> where F: FnMut(bool) -> Option<bool>; fn try_update(&self, _: Ordering, _: Ordering, _: impl FnMut(bool) -> Option<bool>) -> Result<bool, bool>; fn update(&self, _: Ordering, _: Ordering, _: impl FnMut(bool) -> bool) -> bool; }
impl Write for &mut [u8] {  }
impl<I> DoubleEndedIterator for StepBy<I> where I: DoubleEndedIterator + ExactSizeIterator {  }
impl Clone for FpCategory {  }
impl<T> Default for SyncView<T> where T: Default {  }
impl<I> ExactSizeIterator for iter_Take<I> where I: ExactSizeIterator {  }
impl<I, T> DoubleEndedIterator for Copied<I> where I: DoubleEndedIterator<Item=&T> {  }
impl ExactSizeIterator for RangeIter<usize> {  }
impl<A> Iterator for option_IntoIter<A> { type Item = A; }
impl<T> *mut T { fn is_null(self) -> bool; fn cast<U>(self) -> *mut U; fn try_cast_aligned<U>(self) -> Option<*mut U>; fn cast_const(self) -> *const T; fn addr(self) -> usize; fn expose_provenance(self) -> usize; fn with_addr(self, _: usize) -> Self; fn map_addr(self, _: impl FnOnce(usize) -> usize) -> Self; fn as_ref(self) -> Option<&T>; fn as_ref_unchecked(self) -> &T; fn offset(self, _: isize) -> *mut T; fn byte_offset(self, _: isize) -> Self; fn wrapping_offset(self, _: isize) -> *mut T; fn wrapping_byte_offset(self, _: isize) -> Self; fn as_mut(self) -> Option<&mut T>; fn as_mut_unchecked(self) -> &mut T; fn offset_from(self, _: *const T) -> isize; fn byte_offset_from<U>(self, _: *const U) -> isize; fn offset_from_unsigned(self, _: *const T) -> usize; fn byte_offset_from_unsigned<U>(self, _: *mut U) -> usize; fn add(self, _: usize) -> Self; fn byte_add(self, _: usize) -> Self; fn sub(self, _: usize) -> Self; fn byte_sub(self, _: usize) -> Self; fn wrapping_add(self, _: usize) -> Self; fn wrapping_byte_add(self, _: usize) -> Self; fn wrapping_sub(self, _: usize) -> Self; fn wrapping_byte_sub(self, _: usize) -> Self; fn read(self) -> T; fn read_volatile(self) -> T; fn read_unaligned(self) -> T; fn copy_to(self, _: *mut T, _: usize); fn copy_to_nonoverlapping(self, _: *mut T, _: usize); fn copy_from(self, _: *const T, _: usize); fn copy_from_nonoverlapping(self, _: *const T, _: usize); fn drop_in_place(self); fn write(self, _: T); fn write_bytes(self, _: u8, _: usize); fn write_volatile(self, _: T); fn write_unaligned(self, _: T); fn replace(self, _: T) -> T; fn swap(self, _: *mut T); fn align_offset(self, _: usize) -> usize; fn is_aligned(self) -> bool; }
impl Clone for Empty {  }
impl<Z: Ord, Y: Ord, X: Ord, W: Ord, V: Ord, U: Ord, T: Ord> Ord for (Z, Y, X, W, V, U, T) {  }
impl SliceIndex<str> for range_Range<usize> { type Output = str; }
impl From<NonZero<i64>> for NonZero<i128> {  }
impl BitAndAssign<&Ipv6Addr> for Ipv6Addr {  }
impl TryFrom<NonZero<i32>> for NonZero<u128> { type Error = TryFromIntError; }
impl<T> AsMut<[T]> for [T] {  }
impl<T> Default for *mut T {  }
impl<I, T> DoubleEndedIterator for Cloned<I> where I: DoubleEndedIterator<Item=&T>, T: Clone {  }
impl<T> ChunksExact<T> { fn remainder(&self) -> &[T]; }
impl<T> *const T { fn is_null(self) -> bool; fn cast<U>(self) -> *const U; fn try_cast_aligned<U>(self) -> Option<*const U>; fn cast_mut(self) -> *mut T; fn addr(self) -> usize; fn expose_provenance(self) -> usize; fn with_addr(self, _: usize) -> Self; fn map_addr(self, _: impl FnOnce(usize) -> usize) -> Self; fn as_ref(self) -> Option<&T>; fn as_ref_unchecked(self) -> &T; fn offset(self, _: isize) -> *const T; fn byte_offset(self, _: isize) -> Self; fn wrapping_offset(self, _: isize) -> *const T; fn wrapping_byte_offset(self, _: isize) -> Self; fn offset_from(self, _: *const T) -> isize; fn byte_offset_from<U>(self, _: *const U) -> isize; fn offset_from_unsigned(self, _: *const T) -> usize; fn byte_offset_from_unsigned<U>(self, _: *const U) -> usize; fn add(self, _: usize) -> Self; fn byte_add(self, _: usize) -> Self; fn sub(self, _: usize) -> Self; fn byte_sub(self, _: usize) -> Self; fn wrapping_add(self, _: usize) -> Self; fn wrapping_byte_add(self, _: usize) -> Self; fn wrapping_sub(self, _: usize) -> Self; fn wrapping_byte_sub(self, _: usize) -> Self; fn read(self) -> T; fn read_volatile(self) -> T; fn read_unaligned(self) -> T; fn copy_to(self, _: *mut T, _: usize); fn copy_to_nonoverlapping(self, _: *mut T, _: usize); fn align_offset(self, _: usize) -> usize; fn is_aligned(self) -> bool; }
impl Duration { fn try_from_secs_f32(_: f32) -> Result<Duration, TryFromFloatSecsError>; fn try_from_secs_f64(_: f64) -> Result<Duration, TryFromFloatSecsError>; }
impl<W> Write for Cursor<W> {  }
impl<T> Iterator for RChunksExactMut<T> { type Item = &mut [T]; }
impl TryFrom<NonZero<u64>> for NonZero<u32> { type Error = TryFromIntError; }
impl fmt_Display for TryFromIntError {  }
impl<A: PartialOrd, Z: PartialOrd, Y: PartialOrd, X: PartialOrd, W: PartialOrd, V: PartialOrd, U: PartialOrd, T: PartialOrd> PartialOrd for (A, Z, Y, X, W, V, U, T) {  }
impl<T, const N: usize> IntoIterator for &[T; N] { type Item = &T; type IntoIter = slice_Iter<T>; }
impl<A> DoubleEndedIterator for option_IntoIter<A> {  }
impl<Idx: Clone> Clone for RangeTo<Idx> {  }
impl Ord for u32 {  }
impl<I: Clone> Clone for Cloned<I> {  }
impl fmt_Display for Arguments {  }
impl From<NonZero<u16>> for NonZero<i32> {  }
impl TryFrom<NonZero<i64>> for NonZero<u32> { type Error = TryFromIntError; }
impl Default for u8 {  }
impl Saturating<i8> { const MIN: Self; const MAX: Self; const BITS: u32; fn count_ones(self) -> u32; fn count_zeros(self) -> u32; fn trailing_zeros(self) -> u32; fn rotate_left(self, _: u32) -> Self; fn rotate_right(self, _: u32) -> Self; fn swap_bytes(self) -> Self; fn reverse_bits(self) -> Self; fn from_be(_: Self) -> Self; fn from_le(_: Self) -> Self; fn to_be(self) -> Self; fn to_le(self) -> Self; fn pow(self, _: u32) -> Self; }
impl<I: Default> Default for Cloned<I> {  }
impl From<u8> for AtomicU8 {  }
impl i32 { const MIN: Self; const MAX: Self; const BITS: u32; fn count_ones(self) -> u32; fn count_zeros(self) -> u32; fn leading_zeros(self) -> u32; fn trailing_zeros(self) -> u32; fn leading_ones(self) -> u32; fn trailing_ones(self) -> u32; fn isolate_highest_one(self) -> Self; fn isolate_lowest_one(self) -> Self; fn highest_one(self) -> Option<u32>; fn lowest_one(self) -> Option<u32>; fn cast_unsigned(self) -> u32; fn rotate_left(self, _: u32) -> Self; fn rotate_right(self, _: u32) -> Self; fn swap_bytes(self) -> Self; fn reverse_bits(self) -> Self; fn from_be(_: Self) -> Self; fn from_le(_: Self) -> Self; fn to_be(self) -> Self; fn to_le(self) -> Self; fn checked_add(self, _: Self) -> Option<Self>; fn strict_add(self, _: Self) -> Self; fn unchecked_add(self, _: Self) -> Self; fn checked_add_unsigned(self, _: u32) -> Option<Self>; fn strict_add_unsigned(self, _: u32) -> Self; fn checked_sub(self, _: Self) -> Option<Self>; fn strict_sub(self, _: Self) -> Self; fn unchecked_sub(self, _: Self) -> Self; fn checked_sub_unsigned(self, _: u32) -> Option<Self>; fn strict_sub_unsigned(self, _: u32) -> Self; fn checked_mul(self, _: Self) -> Option<Self>; fn strict_mul(self, _: Self) -> Self; fn unchecked_mul(self, _: Self) -> Self; fn checked_div(self, _: Self) -> Option<Self>; fn strict_div(self, _: Self) -> Self; fn checked_div_euclid(self, _: Self) -> Option<Self>; fn strict_div_euclid(self, _: Self) -> Self; fn checked_rem(self, _: Self) -> Option<Self>; fn strict_rem(self, _: Self) -> Self; fn checked_rem_euclid(self, _: Self) -> Option<Self>; fn strict_rem_euclid(self, _: Self) -> Self; fn checked_neg(self) -> Option<Self>; fn unchecked_neg(self) -> Self; fn strict_neg(self) -> Self; fn checked_shl(self, _: u32) -> Option<Self>; fn strict_shl(self, _: u32) -> Self; fn unchecked_shl(self, _: u32) -> Self; fn unbounded_shl(self, _: u32) -> i32; fn checked_shr(self, _: u32) -> Option<Self>; fn strict_shr(self, _: u32) -> Self; fn unchecked_shr(self, _: u32) -> Self; fn unbounded_shr(self, _: u32) -> i32; fn checked_abs(self) -> Option<Self>; fn strict_abs(self) -> Self; fn checked_pow(self, _: u32) -> Option<Self>; fn strict_pow(self, _: u32) -> Self; fn checked_isqrt(self) -> Option<Self>; fn saturating_add(self, _: Self) -> Self; fn saturating_add_unsigned(self, _: u32) -> Self; fn saturating_sub(self, _: Self) -> Self; fn saturating_sub_unsigned(self, _: u32) -> Self; fn saturating_neg(self) -> Self; fn saturating_abs(self) -> Self; fn saturating_mul(self, _: Self) -> Self; fn saturating_div(self, _: Self) -> Self; fn saturating_pow(self, _: u32) -> Self; fn wrapping_add(self, _: Self) -> Self; fn wrapping_add_unsigned(self, _: u32) -> Self; fn wrapping_sub(self, _: Self) -> Self; fn wrapping_sub_unsigned(self, _: u32) -> Self; fn wrapping_mul(self, _: Self) -> Self; fn wrapping_div(self, _: Self) -> Self; fn wrapping_div_euclid(self, _: Self) -> Self; fn wrapping_rem(self, _: Self) -> Self; fn wrapping_rem_euclid(self, _: Self) -> Self; fn wrapping_neg(self) -> Self; fn wrapping_shl(self, _: u32) -> Self; fn wrapping_shr(self, _: u32) -> Self; fn wrapping_abs(self) -> Self; fn unsigned_abs(self) -> u32; fn wrapping_pow(self, _: u32) -> Self; fn overflowing_add(self, _: Self) -> (Self, bool); fn overflowing_add_unsigned(self, _: u32) -> (Self, bool); fn overflowing_sub(self, _: Self) -> (Self, bool); fn overflowing_sub_unsigned(self, _: u32) -> (Self, bool); fn overflowing_mul(self, _: Self) -> (Self, bool); fn overflowing_div(self, _: Self) -> (Self, bool); fn overflowing_div_euclid(self, _: Self) -> (Self, bool); fn overflowing_rem(self, _: Self) -> (Self, bool); fn overflowing_rem_euclid(self, _: Self) -> (Self, bool); fn overflowing_neg(self) -> (Self, bool); fn overflowing_shl(self, _: u32) -> (Self, bool); fn overflowing_shr(self, _: u32) -> (Self, bool); fn overflowing_abs(self) -> (Self, bool); fn overflowing_pow(self, _: u32) -> (Self, bool); fn pow(self, _: u32) -> Self; fn isqrt(self) -> Self; fn div_euclid(self, _: Self) -> Self; fn rem_euclid(self, _: Self) -> Self; fn ilog(self, _: Self) -> u32; fn ilog2(self) -> u32; fn ilog10(self) -> u32; fn checked_ilog(self, _: Self) -> Option<u32>; fn checked_ilog2(self) -> Option<u32>; fn checked_ilog10(self) -> Option<u32>; fn abs(self) -> Self; fn abs_diff(self, _: Self) -> u32; fn signum(self) -> Self; fn is_positive(self) -> bool; fn is_negative(self) -> bool; fn to_be_bytes(self) -> [u8; 4]; fn to_le_bytes(self) -> [u8; 4]; fn to_ne_bytes(self) -> [u8; 4]; fn from_be_bytes(_: [u8; 4]) -> Self; fn from_le_bytes(_: [u8; 4]) -> Self; fn from_ne_bytes(_: [u8; 4]) -> Self; fn min_value() -> Self; fn max_value() -> Self; fn midpoint(self, _: i32) -> i32; }
impl<T, F> Future for PollFn<F> where F: FnMut(&mut Context) -> Poll<T> { type Output = T; }
impl TryFrom<NonZero<u128>> for NonZero<u32> { type Error = TryFromIntError; }
impl fmt_Display for SocketAddrV6 {  }
impl<T> PartialOrd for NonNull<T> {  }
impl u128 { fn from_str_radix(_: &str, _: u32) -> Result<u128, ParseIntError>; fn from_ascii_bytes<T>(_: T) -> Result<u128, ParseIntError> where T: AsRef<[u8]>; fn from_ascii_bytes_radix<T>(_: T, _: u32) -> Result<u128, ParseIntError> where T: AsRef<[u8]>; }
impl fmt_Display for FromBytesUntilNulError {  }
impl panic_PanicInfo { fn message(&self) -> PanicMessage; fn location(&self) -> Option<&Location>; fn payload(&self) -> &(dyn Any); }
impl<I: Clone, P: Clone> Clone for Filter<I, P> {  }
impl<Ptr: Clone> Clone for Pin<Ptr> {  }
impl<T> Deref for Ref<T> { type Target = T; }
impl TryFrom<NonZero<i128>> for NonZero<u8> { type Error = TryFromIntError; }
impl<T, const N: usize> From<[NonZero<T>; N]> for [T; N] {  }
impl Default for i8 {  }
impl DoubleEndedIterator for ToLowercase {  }
impl<A, B, C, D, E, F, G, ExA, ExB, ExC, ExD, ExE, ExF, ExG> Extend<(A, B, C, D, E, F, G)> for (ExA, ExB, ExC, ExD, ExE, ExF, ExG) where ExA: Extend<A>, ExB: Extend<B>, ExC: Extend<C>, ExD: Extend<D>, ExE: Extend<E>, ExF: Extend<F>, ExG: Extend<G> {  }
impl<T> Default for iter_Empty<T> {  }
impl fmt_Display for u8 {  }
impl<P> DoubleEndedIterator for str_RSplit<P> {  }
impl<T: fmt_Display> fmt_Display for Saturating<T> {  }
impl ExactSizeIterator for ops_Range<NonZero<u16>> {  }
impl<I> DoubleEndedIterator for Enumerate<I> where I: ExactSizeIterator + DoubleEndedIterator {  }
impl Clone for cmp_Ordering {  }
impl<Idx: PartialOrd<Idx>> range_Range<Idx> { fn contains<U>(&self, _: &U) -> bool where Idx: PartialOrd<U>, U: PartialOrd<Idx>; fn is_empty(&self) -> bool where Idx: PartialOrd; }
impl Iterator for CharIndices { type Item = (usize, char); }
impl str { fn len(&self) -> usize; fn is_empty(&self) -> bool; fn from_utf8(_: &[u8]) -> Result<&str, Utf8Error>; fn from_utf8_mut(_: &mut [u8]) -> Result<&mut str, Utf8Error>; fn from_utf8_unchecked(_: &[u8]) -> &str; fn from_utf8_unchecked_mut(_: &mut [u8]) -> &mut str; fn is_char_boundary(&self, _: usize) -> bool; fn floor_char_boundary(&self, _: usize) -> usize; fn ceil_char_boundary(&self, _: usize) -> usize; fn as_bytes(&self) -> &[u8]; fn as_bytes_mut(&mut self) -> &mut [u8]; fn as_ptr(&self) -> *const u8; fn as_mut_ptr(&mut self) -> *mut u8; fn get<I: SliceIndex<str>>(&self, _: I) -> Option<&<I as SliceIndex<Self>>::Output>; fn get_mut<I: SliceIndex<str>>(&mut self, _: I) -> Option<&mut <I as SliceIndex<Self>>::Output>; fn get_unchecked<I: SliceIndex<str>>(&self, _: I) -> &<I as SliceIndex<Self>>::Output; fn get_unchecked_mut<I: SliceIndex<str>>(&mut self, _: I) -> &mut <I as SliceIndex<Self>>::Output; fn slice_unchecked(&self, _: usize, _: usize) -> &str; fn slice_mut_unchecked(&mut self, _: usize, _: usize) -> &mut str; fn split_at(&self, _: usize) -> (&str, &str); fn split_at_mut(&mut self, _: usize) -> (&mut str, &mut str); fn split_at_checked(&self, _: usize) -> Option<(&str, &str)>; fn split_at_mut_checked(&mut self, _: usize) -> Option<(&mut str, &mut str)>; fn chars(&self) -> Chars; fn char_indices(&self) -> CharIndices; fn bytes(&self) -> str_Bytes; fn split_whitespace(&self) -> SplitWhitespace; fn split_ascii_whitespace(&self) -> SplitAsciiWhitespace; fn lines(&self) -> str_Lines; fn lines_any(&self) -> LinesAny; fn encode_utf16(&self) -> EncodeUtf16; fn contains<P>(&self, _: P) -> bool; fn starts_with<P>(&self, _: P) -> bool; fn ends_with<P>(&self, _: P) -> bool; fn find<P>(&self, _: P) -> Option<usize>; fn rfind<P>(&self, _: P) -> Option<usize>; fn split<P>(&self, _: P) -> str_Split<P>; fn split_inclusive<P>(&self, _: P) -> str_SplitInclusive<P>; fn rsplit<P>(&self, _: P) -> str_RSplit<P>; fn split_terminator<P>(&self, _: P) -> SplitTerminator<P>; fn rsplit_terminator<P>(&self, _: P) -> RSplitTerminator<P>; fn splitn<P>(&self, _: usize, _: P) -> str_SplitN<P>; fn rsplitn<P>(&self, _: usize, _: P) -> str_RSplitN<P>; fn split_once<P>(&self, _: P) -> Option<(&str, &str)>; fn rsplit_once<P>(&self, _: P) -> Option<(&str, &str)>; fn matches<P>(&self, _: P) -> Matches<P>; fn rmatches<P>(&self, _: P) -> RMatches<P>; fn match_indices<P>(&self, _: P) -> MatchIndices<P>; fn rmatch_indices<P>(&self, _: P) -> RMatchIndices<P>; fn trim(&self) -> &str; fn trim_start(&self) -> &str; fn trim_end(&self) -> &str; fn trim_left(&self) -> &str; fn trim_right(&self) -> &str; fn trim_matches<P>(&self, _: P) -> &str; fn trim_start_matches<P>(&self, _: P) -> &str; fn strip_prefix<P>(&self, _: P) -> Option<&str>; fn strip_suffix<P>(&self, _: P) -> Option<&str>; fn strip_circumfix<P, S>(&self, _: P, _: S) -> Option<&str>; fn trim_prefix<P>(&self, _: P) -> &str; fn trim_suffix<P>(&self, _: P) -> &str; fn trim_end_matches<P>(&self, _: P) -> &str; fn trim_left_matches<P>(&self, _: P) -> &str; fn trim_right_matches<P>(&self, _: P) -> &str; fn parse<F: FromStr>(&self) -> Result<F, <F as FromStr>::Err>; fn is_ascii(&self) -> bool; fn eq_ignore_ascii_case(&self, _: &str) -> bool; fn make_ascii_uppercase(&mut self); fn make_ascii_lowercase(&mut self); fn trim_ascii_start(&self) -> &str; fn trim_ascii_end(&self) -> &str; fn trim_ascii(&self) -> &str; fn escape_debug(&self) -> str_EscapeDebug; fn escape_default(&self) -> str_EscapeDefault; fn escape_unicode(&self) -> str_EscapeUnicode; fn substr_range(&self, _: &str) -> Option<range_Range<usize>>; }
impl PartialOrd for CStr {  }
impl TryFrom<NonZero<usize>> for NonZero<u16> { type Error = TryFromIntError; }
impl<D: PartialOrd, C: PartialOrd, B: PartialOrd, A: PartialOrd, Z: PartialOrd, Y: PartialOrd, X: PartialOrd, W: PartialOrd, V: PartialOrd, U: PartialOrd, T: PartialOrd> PartialOrd for (D, C, B, A, Z, Y, X, W, V, U, T) {  }
impl fmt_Display for ParseCharError {  }
impl<T, U> TryFrom<U> for T where U: Into<T> { type Error = !; }
impl<I> ExactSizeIterator for Skip<I> where I: ExactSizeIterator {  }
impl Index<range_RangeFrom<usize>> for CStr { type Output = CStr; }
impl DoubleEndedIterator for EscapeAscii {  }
impl<T> Future for SyncView<T> where T: Future { type Output = <T as Future>::Output; }
impl Default for &str {  }
impl<T> PartialOrd for NonZero<T> where T: PartialOrd {  }
impl<I, U> DoubleEndedIterator for Flatten<I> where I: DoubleEndedIterator<Item: IntoIterator<IntoIter=U, Item=<U as Iterator>::Item>>, U: DoubleEndedIterator {  }
impl<T> Cursor<T> { fn new(_: T) -> Cursor<T>; fn into_inner(self) -> T; fn get_ref(&self) -> &T; fn get_mut(&mut self) -> &mut T; fn position(&self) -> u64; fn set_position(&mut self, _: u64); }
impl<T: Clone> Bound<&T> { fn cloned(self) -> Bound<T> where T: Clone; }
impl<Idx: Clone> Clone for range_Range<Idx> {  }
impl<T> Deref for AssertUnwindSafe<T> { type Target = T; }
impl TryFrom<NonZero<i128>> for NonZero<u128> { type Error = TryFromIntError; }
impl<A, F> FnOnce<A> for &F where F: Fn<A> { type Output = <F as FnOnce<A>>::Output; }
impl Default for f32 {  }
impl From<!> for TryFromSliceError {  }
impl fmt_Display for u64 {  }
impl<P> DoubleEndedIterator for RMatches<P> {  }
impl SliceIndex<str> for RangeInclusive<usize> { type Output = str; }
impl<I: DoubleEndedIterator, F> DoubleEndedIterator for Inspect<I, F> where F: FnMut(&<I as Iterator>::Item) {  }
impl PartialOrd<IpAddr> for Ipv4Addr {  }
impl TryFrom<NonZero<i16>> for NonZero<i8> { type Error = TryFromIntError; }
impl IoSlice { fn new(_: &[u8]) -> IoSlice; fn advance(&mut self, _: usize); fn advance_slices(_: &mut &mut [IoSlice], _: usize); }
impl<T, const N: usize> TryFrom<&mut [T]> for &mut [T; N] { type Error = TryFromSliceError; }
impl<T, P> DoubleEndedIterator for SplitInclusive<T, P> where P: FnMut(&T) -> bool {  }
impl Saturating<usize> { fn leading_zeros(self) -> u32; fn is_power_of_two(self) -> bool; }
impl<W: Default, V: Default, U: Default, T: Default> Default for (W, V, U, T) {  }
impl Error for fmt_Error {  }
impl<Ptr: Deref> Pin<Ptr> { fn new(_: Ptr) -> Pin<Ptr>; fn into_inner(_: Pin<Ptr>) -> Ptr; }
impl TryFrom<&u8> for &NonZero<u8> { type Error = TryFromIntError; }
impl [u8] { fn utf8_chunks(&self) -> Utf8Chunks; }
impl fmt_Display for io_Error {  }
impl TryFrom<NonZero<isize>> for NonZero<u32> { type Error = TryFromIntError; }
impl u32 { fn format_into(self, _: &mut NumBuffer<Self>) -> &str; }
impl<F, Args> FnOnce<Args> for SyncView<F> where F: FnOnce<Args> { type Output = <F as FnOnce<Args>>::Output; }
impl<A, B, C, D, E, ExA, ExB, ExC, ExD, ExE> FromIterator<(A, B, C, D, E)> for (ExA, ExB, ExC, ExD, ExE) where ExA: Default + Extend<A>, ExB: Default + Extend<B>, ExC: Default + Extend<C>, ExD: Default + Extend<D>, ExE: Default + Extend<E> {  }
impl<T> From<(T,)> for [T; 1] {  }
impl<T: fmt_Display> fmt_Display for &T {  }
impl<T: Default> Default for ManuallyDrop<T> {  }
impl Utf8Error { fn valid_up_to(&self) -> usize; fn error_len(&self) -> Option<usize>; }
impl i128 { const MIN: Self; const MAX: Self; const BITS: u32; fn count_ones(self) -> u32; fn count_zeros(self) -> u32; fn leading_zeros(self) -> u32; fn trailing_zeros(self) -> u32; fn leading_ones(self) -> u32; fn trailing_ones(self) -> u32; fn isolate_highest_one(self) -> Self; fn isolate_lowest_one(self) -> Self; fn highest_one(self) -> Option<u32>; fn lowest_one(self) -> Option<u32>; fn cast_unsigned(self) -> u128; fn rotate_left(self, _: u32) -> Self; fn rotate_right(self, _: u32) -> Self; fn swap_bytes(self) -> Self; fn reverse_bits(self) -> Self; fn from_be(_: Self) -> Self; fn from_le(_: Self) -> Self; fn to_be(self) -> Self; fn to_le(self) -> Self; fn checked_add(self, _: Self) -> Option<Self>; fn strict_add(self, _: Self) -> Self; fn unchecked_add(self, _: Self) -> Self; fn checked_add_unsigned(self, _: u128) -> Option<Self>; fn strict_add_unsigned(self, _: u128) -> Self; fn checked_sub(self, _: Self) -> Option<Self>; fn strict_sub(self, _: Self) -> Self; fn unchecked_sub(self, _: Self) -> Self; fn checked_sub_unsigned(self, _: u128) -> Option<Self>; fn strict_sub_unsigned(self, _: u128) -> Self; fn checked_mul(self, _: Self) -> Option<Self>; fn strict_mul(self, _: Self) -> Self; fn unchecked_mul(self, _: Self) -> Self; fn checked_div(self, _: Self) -> Option<Self>; fn strict_div(self, _: Self) -> Self; fn checked_div_euclid(self, _: Self) -> Option<Self>; fn strict_div_euclid(self, _: Self) -> Self; fn checked_rem(self, _: Self) -> Option<Self>; fn strict_rem(self, _: Self) -> Self; fn checked_rem_euclid(self, _: Self) -> Option<Self>; fn strict_rem_euclid(self, _: Self) -> Self; fn checked_neg(self) -> Option<Self>; fn unchecked_neg(self) -> Self; fn strict_neg(self) -> Self; fn checked_shl(self, _: u32) -> Option<Self>; fn strict_shl(self, _: u32) -> Self; fn unchecked_shl(self, _: u32) -> Self; fn unbounded_shl(self, _: u32) -> i128; fn checked_shr(self, _: u32) -> Option<Self>; fn strict_shr(self, _: u32) -> Self; fn unchecked_shr(self, _: u32) -> Self; fn unbounded_shr(self, _: u32) -> i128; fn checked_abs(self) -> Option<Self>; fn strict_abs(self) -> Self; fn checked_pow(self, _: u32) -> Option<Self>; fn strict_pow(self, _: u32) -> Self; fn checked_isqrt(self) -> Option<Self>; fn saturating_add(self, _: Self) -> Self; fn saturating_add_unsigned(self, _: u128) -> Self; fn saturating_sub(self, _: Self) -> Self; fn saturating_sub_unsigned(self, _: u128) -> Self; fn saturating_neg(self) -> Self; fn saturating_abs(self) -> Self; fn saturating_mul(self, _: Self) -> Self; fn saturating_div(self, _: Self) -> Self; fn saturating_pow(self, _: u32) -> Self; fn wrapping_add(self, _: Self) -> Self; fn wrapping_add_unsigned(self, _: u128) -> Self; fn wrapping_sub(self, _: Self) -> Self; fn wrapping_sub_unsigned(self, _: u128) -> Self; fn wrapping_mul(self, _: Self) -> Self; fn wrapping_div(self, _: Self) -> Self; fn wrapping_div_euclid(self, _: Self) -> Self; fn wrapping_rem(self, _: Self) -> Self; fn wrapping_rem_euclid(self, _: Self) -> Self; fn wrapping_neg(self) -> Self; fn wrapping_shl(self, _: u32) -> Self; fn wrapping_shr(self, _: u32) -> Self; fn wrapping_abs(self) -> Self; fn unsigned_abs(self) -> u128; fn wrapping_pow(self, _: u32) -> Self; fn overflowing_add(self, _: Self) -> (Self, bool); fn overflowing_add_unsigned(self, _: u128) -> (Self, bool); fn overflowing_sub(self, _: Self) -> (Self, bool); fn overflowing_sub_unsigned(self, _: u128) -> (Self, bool); fn overflowing_mul(self, _: Self) -> (Self, bool); fn overflowing_div(self, _: Self) -> (Self, bool); fn overflowing_div_euclid(self, _: Self) -> (Self, bool); fn overflowing_rem(self, _: Self) -> (Self, bool); fn overflowing_rem_euclid(self, _: Self) -> (Self, bool); fn overflowing_neg(self) -> (Self, bool); fn overflowing_shl(self, _: u32) -> (Self, bool); fn overflowing_shr(self, _: u32) -> (Self, bool); fn overflowing_abs(self) -> (Self, bool); fn overflowing_pow(self, _: u32) -> (Self, bool); fn pow(self, _: u32) -> Self; fn isqrt(self) -> Self; fn div_euclid(self, _: Self) -> Self; fn rem_euclid(self, _: Self) -> Self; fn ilog(self, _: Self) -> u32; fn ilog2(self) -> u32; fn ilog10(self) -> u32; fn checked_ilog(self, _: Self) -> Option<u32>; fn checked_ilog2(self) -> Option<u32>; fn checked_ilog10(self) -> Option<u32>; fn abs(self) -> Self; fn abs_diff(self, _: Self) -> u128; fn signum(self) -> Self; fn is_positive(self) -> bool; fn is_negative(self) -> bool; fn to_be_bytes(self) -> [u8; 16]; fn to_le_bytes(self) -> [u8; 16]; fn to_ne_bytes(self) -> [u8; 16]; fn from_be_bytes(_: [u8; 16]) -> Self; fn from_le_bytes(_: [u8; 16]) -> Self; fn from_ne_bytes(_: [u8; 16]) -> Self; fn min_value() -> Self; fn max_value() -> Self; fn midpoint(self, _: Self) -> Self; }
impl PartialOrd for SocketAddrV6 {  }
impl TryFrom<NonZero<i64>> for NonZero<i8> { type Error = TryFromIntError; }
impl<T, I, const N: usize> IndexMut<I> for [T; N] where [T]: IndexMut<I> {  }
impl<T> From<&mut Option<T>> for Option<&mut T> {  }
impl Saturating<u64> { fn leading_zeros(self) -> u32; fn is_power_of_two(self) -> bool; }
impl<C: Default, B: Default, A: Default, Z: Default, Y: Default, X: Default, W: Default, V: Default, U: Default, T: Default> Default for (C, B, A, Z, Y, X, W, V, U, T) {  }
impl Clone for u8 {  }
impl Error for TryFromCharError {  }
impl<T> Pin<&T> { fn map_unchecked<U, F>(self, _: F) -> Pin<&U> where F: FnOnce(&T) -> &U; fn get_ref(self) -> &T; }
impl<T> Clone for Cell<T> {  }
impl<T, const N: usize> From<[MaybeUninit<T>; N]> for MaybeUninit<[T; N]> {  }
impl TryFrom<&u128> for &NonZero<u128> { type Error = TryFromIntError; }
impl<T> RangeBounds<T> for (Bound<T>, Bound<T>) {  }
impl<W: Write> Write for &mut W {  }
impl<A, B, C, D, E, F, G, H, I, J, K, ExA, ExB, ExC, ExD, ExE, ExF, ExG, ExH, ExI, ExJ, ExK> FromIterator<(A, B, C, D, E, F, G, H, I, J, K)> for (ExA, ExB, ExC, ExD, ExE, ExF, ExG, ExH, ExI, ExJ, ExK) where ExA: Default + Extend<A>, ExB: Default + Extend<B>, ExC: Default + Extend<C>, ExD: Default + Extend<D>, ExE: Default + Extend<E>, ExF: Default + Extend<F>, ExG: Default + Extend<G>, ExH: Default + Extend<H>, ExI: Default + Extend<I>, ExJ: Default + Extend<J>, ExK: Default + Extend<K> {  }
impl Default for RangeFull {  }
impl Wrapping<usize> { fn reverse_bits(self) -> Self; }
impl Saturating<i64> { const MIN: Self; const MAX: Self; const BITS: u32; fn count_ones(self) -> u32; fn count_zeros(self) -> u32; fn trailing_zeros(self) -> u32; fn rotate_left(self, _: u32) -> Self; fn rotate_right(self, _: u32) -> Self; fn swap_bytes(self) -> Self; fn reverse_bits(self) -> Self; fn from_be(_: Self) -> Self; fn from_le(_: Self) -> Self; fn to_be(self) -> Self; fn to_le(self) -> Self; fn pow(self, _: u32) -> Self; }
impl<F: Future> Future for AssertUnwindSafe<F> { type Output = <F as Future>::Output; }
impl<T> From<(T, T, T, T)> for [T; 4] {  }
impl fmt_Display for EscapeAscii {  }
impl<I: ExactSizeIterator> ExactSizeIterator for &mut I {  }
impl<I: Iterator, U: IntoIterator, F> Iterator for FlatMap<I, U, F> where F: FnMut(<I as Iterator>::Item) -> U { type Item = <U as IntoIterator>::Item; }
impl<T: PartialOrd, E: PartialOrd> PartialOrd for Result<T, E> {  }
impl<A: Clone> Iterator for RepeatN<A> { type Item = A; }
impl TryFrom<NonZero<i128>> for NonZero<i8> { type Error = TryFromIntError; }
impl fmt_Display for CharTryFromError {  }
impl<T> From<range_RangeInclusive<T>> for RangeInclusive<T> {  }
impl Clone for i8 {  }
impl<T> Ord for PhantomData<T> {  }
impl TryFrom<&i32> for &NonZero<i32> { type Error = TryFromIntError; }
impl<I: Clone, St: Clone, F: Clone> Clone for Scan<I, St, F> {  }
impl<T> Seek for Cursor<T> where T: AsRef<[u8]> {  }
impl<T> RangeBounds<T> for range_RangeInclusive<T> {  }
impl Clone for TryFromIntError {  }
impl<T> Default for [T; 29] where T: Default {  }
impl<T> SyncView<T> { fn new(_: T) -> Self; fn into_inner(self) -> T; }
impl<T> Default for NumBuffer<T> {  }
impl<T> From<(T, T, T, T, T, T, T)> for [T; 7] {  }
impl fmt_Display for str_EscapeUnicode {  }
impl ExactSizeIterator for RangeIter<i16> {  }
impl<Idx: PartialOrd<Idx>> range_RangeInclusive<Idx> { fn contains<U>(&self, _: &U) -> bool where Idx: PartialOrd<U>, U: PartialOrd<Idx>; fn is_empty(&self) -> bool where Idx: PartialOrd; }
impl<T: PartialOrd> PartialOrd for [T] {  }
impl TryFrom<NonZero<i128>> for NonZero<isize> { type Error = TryFromIntError; }
impl Context { fn from_waker(_: &Waker) -> Self; fn waker(&self) -> &Waker; }
impl<A, F> FnMut<A> for &F where F: Fn<A> {  }
impl<T, U> Chain<T, U> { fn into_inner(self) -> (T, U); fn get_ref(&self) -> (&T, &U); fn get_mut(&mut self) -> (&mut T, &mut U); }
impl Atomic<i64> { fn new(_: i64) -> Self; fn from_ptr(_: *mut i64) -> &AtomicI64; fn get_mut(&mut self) -> &mut i64; fn from_mut(_: &mut i64) -> &mut Self; fn get_mut_slice(_: &mut [Self]) -> &mut [i64]; fn from_mut_slice(_: &mut [i64]) -> &mut [Self]; fn into_inner(self) -> i64; fn load(&self, _: Ordering) -> i64; fn store(&self, _: i64, _: Ordering); fn swap(&self, _: i64, _: Ordering) -> i64; fn compare_and_swap(&self, _: i64, _: i64, _: Ordering) -> i64; fn compare_exchange(&self, _: i64, _: i64, _: Ordering, _: Ordering) -> Result<i64, i64>; fn compare_exchange_weak(&self, _: i64, _: i64, _: Ordering, _: Ordering) -> Result<i64, i64>; fn fetch_add(&self, _: i64, _: Ordering) -> i64; fn fetch_sub(&self, _: i64, _: Ordering) -> i64; fn fetch_and(&self, _: i64, _: Ordering) -> i64; fn fetch_nand(&self, _: i64, _: Ordering) -> i64; fn fetch_or(&self, _: i64, _: Ordering) -> i64; fn fetch_xor(&self, _: i64, _: Ordering) -> i64; fn fetch_update<F>(&self, _: Ordering, _: Ordering, _: F) -> Result<i64, i64> where F: FnMut(i64) -> Option<i64>; fn try_update(&self, _: Ordering, _: Ordering, _: impl FnMut(i64) -> Option<i64>) -> Result<i64, i64>; fn update(&self, _: Ordering, _: Ordering, _: impl FnMut(i64) -> i64) -> i64; fn fetch_max(&self, _: i64, _: Ordering) -> i64; fn fetch_min(&self, _: i64, _: Ordering) -> i64; fn as_ptr(&self) -> *mut i64; }
impl From<bool> for AtomicBool {  }
impl Clone for f32 {  }
impl<T: PartialOrd> PartialOrd for Reverse<T> {  }
impl TryFrom<&char> for &NonZero<char> { type Error = TryFromIntError; }
impl<I: Clone> Clone for iter_Take<I> {  }
impl<T, F> Deref for DropGuard<T, F> where F: FnOnce(T) { type Target = T; }
impl<T> RangeBounds<T> for range_RangeToInclusive<T> {  }
impl fmt_Display for BorrowMutError {  }
impl<B, I: DoubleEndedIterator, F> DoubleEndedIterator for Map<I, F> where F: FnMut(<I as Iterator>::Item) -> B {  }
impl<I: Iterator> Peekable<I> { fn peek(&mut self) -> Option<&<I as Iterator>::Item>; fn peek_mut(&mut self) -> Option<&mut <I as Iterator>::Item>; fn next_if(&mut self, _: impl FnOnce(&<I as Iterator>::Item) -> bool) -> Option<<I as Iterator>::Item>; fn next_if_eq<T>(&mut self, _: &T) -> Option<<I as Iterator>::Item> where <I as Iterator>::Item: PartialEq<T>; fn next_if_map<R>(&mut self, _: impl FnOnce(<I as Iterator>::Item) -> Result<R, <I as Iterator>::Item>) -> Option<R>; fn next_if_map_mut<R>(&mut self, _: impl FnOnce(&mut <I as Iterator>::Item) -> Option<R>) -> Option<R>; }
impl NonZero<u8> { const BITS: u32; fn leading_zeros(self) -> u32; fn trailing_zeros(self) -> u32; fn isolate_highest_one(self) -> Self; fn isolate_lowest_one(self) -> Self; fn highest_one(self) -> u32; fn lowest_one(self) -> u32; fn count_ones(self) -> NonZero<u32>; const MIN: Self; const MAX: Self; fn checked_add(self, _: u8) -> Option<Self>; fn saturating_add(self, _: u8) -> Self; fn unchecked_add(self, _: u8) -> Self; fn div_ceil(self, _: Self) -> Self; fn checked_next_power_of_two(self) -> Option<Self>; fn ilog2(self) -> u32; fn ilog10(self) -> u32; fn midpoint(self, _: Self) -> Self; fn is_power_of_two(self) -> bool; fn isqrt(self) -> Self; fn cast_signed(self) -> NonZero<i8>; fn bit_width(self) -> NonZero<u32>; fn checked_mul(self, _: Self) -> Option<Self>; fn saturating_mul(self, _: Self) -> Self; fn unchecked_mul(self, _: Self) -> Self; fn checked_pow(self, _: u32) -> Option<Self>; fn saturating_pow(self, _: u32) -> Self; fn from_ascii_bytes<T>(_: T) -> Result<Self, ParseIntError> where T: AsRef<[u8]>; fn from_ascii_bytes_radix<T>(_: T, _: u32) -> Result<Self, ParseIntError> where T: AsRef<[u8]>; fn from_str_radix(_: &str, _: u32) -> Result<Self, ParseIntError>; }
impl<I: Iterator> IntoIterator for I { type Item = <I as Iterator>::Item; type IntoIter = I; }
impl<T> Default for [T; 23] where T: Default {  }
impl From<Ipv4Addr> for IpAddr {  }
impl<T> From<(T, T, T, T, T, T, T, T, T, T)> for [T; 10] {  }
impl<T> ExactSizeIterator for Windows<T> {  }
impl NonZero<i64> { const BITS: u32; fn leading_zeros(self) -> u32; fn trailing_zeros(self) -> u32; fn isolate_highest_one(self) -> Self; fn isolate_lowest_one(self) -> Self; fn highest_one(self) -> u32; fn lowest_one(self) -> u32; fn count_ones(self) -> NonZero<u32>; const MIN: Self; const MAX: Self; fn abs(self) -> Self; fn checked_abs(self) -> Option<Self>; fn overflowing_abs(self) -> (Self, bool); fn saturating_abs(self) -> Self; fn wrapping_abs(self) -> Self; fn unsigned_abs(self) -> NonZero<u64>; fn is_positive(self) -> bool; fn is_negative(self) -> bool; fn checked_neg(self) -> Option<Self>; fn overflowing_neg(self) -> (Self, bool); fn saturating_neg(self) -> Self; fn wrapping_neg(self) -> Self; fn cast_unsigned(self) -> NonZero<u64>; fn checked_mul(self, _: Self) -> Option<Self>; fn saturating_mul(self, _: Self) -> Self; fn unchecked_mul(self, _: Self) -> Self; fn checked_pow(self, _: u32) -> Option<Self>; fn saturating_pow(self, _: u32) -> Self; fn from_ascii_bytes<T>(_: T) -> Result<Self, ParseIntError> where T: AsRef<[u8]>; fn from_ascii_bytes_radix<T>(_: T, _: u32) -> Result<Self, ParseIntError> where T: AsRef<[u8]>; fn from_str_radix(_: &str, _: u32) -> Result<Self, ParseIntError>; }
impl Ord for u64 {  }
impl TryFrom<NonZero<isize>> for NonZero<i64> { type Error = TryFromIntError; }
impl FromStr for i32 { type Err = ParseIntError; }
impl<T> Any for T {  }
impl fmt_Display for SocketAddr {  }
impl ExactSizeIterator for ops_Range<u8> {  }
impl<T> Clone for *const T {  }
impl<Idx: PartialOrd<Idx>> RangeTo<Idx> { fn contains<U>(&self, _: &U) -> bool where Idx: PartialOrd<U>, U: PartialOrd<Idx>; }
impl Ord for IpAddr {  }
impl<T> IntoIterator for &mut Option<T> { type Item = &mut T; type IntoIter = option_IterMut<T>; }
impl<T> Default for [T; 17] where T: Default {  }
impl From<[u8; 4]> for IpAddr {  }
impl<T> ExactSizeIterator for RChunksExact<T> {  }
impl<Idx: PartialOrd<Idx>> RangeInclusive<Idx> { fn contains<U>(&self, _: &U) -> bool where Idx: PartialOrd<U>, U: PartialOrd<Idx>; fn is_empty(&self) -> bool where Idx: PartialOrd; }
impl BitOr<Ipv4Addr> for &Ipv4Addr { type Output = Ipv4Addr; }
impl FromStr for NonZero<i8> { type Err = ParseIntError; }
impl<I> DoubleEndedIterator for Fuse<I> where I: DoubleEndedIterator {  }
impl TryFrom<NonZero<u16>> for NonZero<i16> { type Error = TryFromIntError; }
impl FromStr for usize { type Err = ParseIntError; }
impl TypeId { fn of<T>() -> TypeId; }
impl<T> Take<T> { fn limit(&self) -> u64; fn set_limit(&mut self, _: u64); fn into_inner(self) -> T; fn get_ref(&self) -> &T; fn get_mut(&mut self) -> &mut T; }
impl SocketAddrV4 { fn new(_: Ipv4Addr, _: u16) -> SocketAddrV4; fn ip(&self) -> &Ipv4Addr; fn set_ip(&mut self, _: Ipv4Addr); fn port(&self) -> u16; fn set_port(&mut self, _: u16); }
impl<A, B, C, D, E, F, G, H, ExA, ExB, ExC, ExD, ExE, ExF, ExG, ExH> Extend<(A, B, C, D, E, F, G, H)> for (ExA, ExB, ExC, ExD, ExE, ExF, ExG, ExH) where ExA: Extend<A>, ExB: Extend<B>, ExC: Extend<C>, ExD: Extend<D>, ExE: Extend<E>, ExF: Extend<F>, ExG: Extend<G>, ExH: Extend<H> {  }
impl Utf8Chunk { fn valid(&self) -> &str; fn invalid(&self) -> &[u8]; }
impl Clone for Alignment {  }
impl<A, B> DoubleEndedIterator for Zip<A, B> where A: DoubleEndedIterator + ExactSizeIterator, B: DoubleEndedIterator + ExactSizeIterator {  }
impl i64 { const MIN: Self; const MAX: Self; const BITS: u32; fn count_ones(self) -> u32; fn count_zeros(self) -> u32; fn leading_zeros(self) -> u32; fn trailing_zeros(self) -> u32; fn leading_ones(self) -> u32; fn trailing_ones(self) -> u32; fn isolate_highest_one(self) -> Self; fn isolate_lowest_one(self) -> Self; fn highest_one(self) -> Option<u32>; fn lowest_one(self) -> Option<u32>; fn cast_unsigned(self) -> u64; fn rotate_left(self, _: u32) -> Self; fn rotate_right(self, _: u32) -> Self; fn swap_bytes(self) -> Self; fn reverse_bits(self) -> Self; fn from_be(_: Self) -> Self; fn from_le(_: Self) -> Self; fn to_be(self) -> Self; fn to_le(self) -> Self; fn checked_add(self, _: Self) -> Option<Self>; fn strict_add(self, _: Self) -> Self; fn unchecked_add(self, _: Self) -> Self; fn checked_add_unsigned(self, _: u64) -> Option<Self>; fn strict_add_unsigned(self, _: u64) -> Self; fn checked_sub(self, _: Self) -> Option<Self>; fn strict_sub(self, _: Self) -> Self; fn unchecked_sub(self, _: Self) -> Self; fn checked_sub_unsigned(self, _: u64) -> Option<Self>; fn strict_sub_unsigned(self, _: u64) -> Self; fn checked_mul(self, _: Self) -> Option<Self>; fn strict_mul(self, _: Self) -> Self; fn unchecked_mul(self, _: Self) -> Self; fn checked_div(self, _: Self) -> Option<Self>; fn strict_div(self, _: Self) -> Self; fn checked_div_euclid(self, _: Self) -> Option<Self>; fn strict_div_euclid(self, _: Self) -> Self; fn checked_rem(self, _: Self) -> Option<Self>; fn strict_rem(self, _: Self) -> Self; fn checked_rem_euclid(self, _: Self) -> Option<Self>; fn strict_rem_euclid(self, _: Self) -> Self; fn checked_neg(self) -> Option<Self>; fn unchecked_neg(self) -> Self; fn strict_neg(self) -> Self; fn checked_shl(self, _: u32) -> Option<Self>; fn strict_shl(self, _: u32) -> Self; fn unchecked_shl(self, _: u32) -> Self; fn unbounded_shl(self, _: u32) -> i64; fn checked_shr(self, _: u32) -> Option<Self>; fn strict_shr(self, _: u32) -> Self; fn unchecked_shr(self, _: u32) -> Self; fn unbounded_shr(self, _: u32) -> i64; fn checked_abs(self) -> Option<Self>; fn strict_abs(self) -> Self; fn checked_pow(self, _: u32) -> Option<Self>; fn strict_pow(self, _: u32) -> Self; fn checked_isqrt(self) -> Option<Self>; fn saturating_add(self, _: Self) -> Self; fn saturating_add_unsigned(self, _: u64) -> Self; fn saturating_sub(self, _: Self) -> Self; fn saturating_sub_unsigned(self, _: u64) -> Self; fn saturating_neg(self) -> Self; fn saturating_abs(self) -> Self; fn saturating_mul(self, _: Self) -> Self; fn saturating_div(self, _: Self) -> Self; fn saturating_pow(self, _: u32) -> Self; fn wrapping_add(self, _: Self) -> Self; fn wrapping_add_unsigned(self, _: u64) -> Self; fn wrapping_sub(self, _: Self) -> Self; fn wrapping_sub_unsigned(self, _: u64) -> Self; fn wrapping_mul(self, _: Self) -> Self; fn wrapping_div(self, _: Self) -> Self; fn wrapping_div_euclid(self, _: Self) -> Self; fn wrapping_rem(self, _: Self) -> Self; fn wrapping_rem_euclid(self, _: Self) -> Self; fn wrapping_neg(self) -> Self; fn wrapping_shl(self, _: u32) -> Self; fn wrapping_shr(self, _: u32) -> Self; fn wrapping_abs(self) -> Self; fn unsigned_abs(self) -> u64; fn wrapping_pow(self, _: u32) -> Self; fn overflowing_add(self, _: Self) -> (Self, bool); fn overflowing_add_unsigned(self, _: u64) -> (Self, bool); fn overflowing_sub(self, _: Self) -> (Self, bool); fn overflowing_sub_unsigned(self, _: u64) -> (Self, bool); fn overflowing_mul(self, _: Self) -> (Self, bool); fn overflowing_div(self, _: Self) -> (Self, bool); fn overflowing_div_euclid(self, _: Self) -> (Self, bool); fn overflowing_rem(self, _: Self) -> (Self, bool); fn overflowing_rem_euclid(self, _: Self) -> (Self, bool); fn overflowing_neg(self) -> (Self, bool); fn overflowing_shl(self, _: u32) -> (Self, bool); fn overflowing_shr(self, _: u32) -> (Self, bool); fn overflowing_abs(self) -> (Self, bool); fn overflowing_pow(self, _: u32) -> (Self, bool); fn pow(self, _: u32) -> Self; fn isqrt(self) -> Self; fn div_euclid(self, _: Self) -> Self; fn rem_euclid(self, _: Self) -> Self; fn ilog(self, _: Self) -> u32; fn ilog2(self) -> u32; fn ilog10(self) -> u32; fn checked_ilog(self, _: Self) -> Option<u32>; fn checked_ilog2(self) -> Option<u32>; fn checked_ilog10(self) -> Option<u32>; fn abs(self) -> Self; fn abs_diff(self, _: Self) -> u64; fn signum(self) -> Self; fn is_positive(self) -> bool; fn is_negative(self) -> bool; fn to_be_bytes(self) -> [u8; 8]; fn to_le_bytes(self) -> [u8; 8]; fn to_ne_bytes(self) -> [u8; 8]; fn from_be_bytes(_: [u8; 8]) -> Self; fn from_le_bytes(_: [u8; 8]) -> Self; fn from_ne_bytes(_: [u8; 8]) -> Self; fn min_value() -> Self; fn max_value() -> Self; fn midpoint(self, _: Self) -> Self; }
impl<T, P> Iterator for SplitInclusive<T, P> where P: FnMut(&T) -> bool { type Item = &[T]; }
impl Ord for SocketAddrV6 {  }
impl<A: Clone> Clone for iter_Repeat<A> {  }
impl From<NonZero<u8>> for NonZero<usize> {  }
impl<I: Iterator> Iterator for Peekable<I> { type Item = <I as Iterator>::Item; }
impl<T> AsRef<T> for ! {  }
impl<A> IntoIterator for range_RangeFrom<A> { type Item = A; type IntoIter = RangeFromIter<A>; }
impl<T> Default for [T; 11] where T: Default {  }
impl Wrapping<u32> { fn reverse_bits(self) -> Self; }
impl From<[u8; 16]> for IpAddr {  }
impl isize { const MIN: Self; const MAX: Self; const BITS: u32; fn count_ones(self) -> u32; fn count_zeros(self) -> u32; fn leading_zeros(self) -> u32; fn trailing_zeros(self) -> u32; fn leading_ones(self) -> u32; fn trailing_ones(self) -> u32; fn isolate_highest_one(self) -> Self; fn isolate_lowest_one(self) -> Self; fn highest_one(self) -> Option<u32>; fn lowest_one(self) -> Option<u32>; fn cast_unsigned(self) -> usize; fn rotate_left(self, _: u32) -> Self; fn rotate_right(self, _: u32) -> Self; fn swap_bytes(self) -> Self; fn reverse_bits(self) -> Self; fn from_be(_: Self) -> Self; fn from_le(_: Self) -> Self; fn to_be(self) -> Self; fn to_le(self) -> Self; fn checked_add(self, _: Self) -> Option<Self>; fn strict_add(self, _: Self) -> Self; fn unchecked_add(self, _: Self) -> Self; fn checked_add_unsigned(self, _: usize) -> Option<Self>; fn strict_add_unsigned(self, _: usize) -> Self; fn checked_sub(self, _: Self) -> Option<Self>; fn strict_sub(self, _: Self) -> Self; fn unchecked_sub(self, _: Self) -> Self; fn checked_sub_unsigned(self, _: usize) -> Option<Self>; fn strict_sub_unsigned(self, _: usize) -> Self; fn checked_mul(self, _: Self) -> Option<Self>; fn strict_mul(self, _: Self) -> Self; fn unchecked_mul(self, _: Self) -> Self; fn checked_div(self, _: Self) -> Option<Self>; fn strict_div(self, _: Self) -> Self; fn checked_div_euclid(self, _: Self) -> Option<Self>; fn strict_div_euclid(self, _: Self) -> Self; fn checked_rem(self, _: Self) -> Option<Self>; fn strict_rem(self, _: Self) -> Self; fn checked_rem_euclid(self, _: Self) -> Option<Self>; fn strict_rem_euclid(self, _: Self) -> Self; fn checked_neg(self) -> Option<Self>; fn unchecked_neg(self) -> Self; fn strict_neg(self) -> Self; fn checked_shl(self, _: u32) -> Option<Self>; fn strict_shl(self, _: u32) -> Self; fn unchecked_shl(self, _: u32) -> Self; fn unbounded_shl(self, _: u32) -> isize; fn checked_shr(self, _: u32) -> Option<Self>; fn strict_shr(self, _: u32) -> Self; fn unchecked_shr(self, _: u32) -> Self; fn unbounded_shr(self, _: u32) -> isize; fn checked_abs(self) -> Option<Self>; fn strict_abs(self) -> Self; fn checked_pow(self, _: u32) -> Option<Self>; fn strict_pow(self, _: u32) -> Self; fn checked_isqrt(self) -> Option<Self>; fn saturating_add(self, _: Self) -> Self; fn saturating_add_unsigned(self, _: usize) -> Self; fn saturating_sub(self, _: Self) -> Self; fn saturating_sub_unsigned(self, _: usize) -> Self; fn saturating_neg(self) -> Self; fn saturating_abs(self) -> Self; fn saturating_mul(self, _: Self) -> Self; fn saturating_div(self, _: Self) -> Self; fn saturating_pow(self, _: u32) -> Self; fn wrapping_add(self, _: Self) -> Self; fn wrapping_add_unsigned(self, _: usize) -> Self; fn wrapping_sub(self, _: Self) -> Self; fn wrapping_sub_unsigned(self, _: usize) -> Self; fn wrapping_mul(self, _: Self) -> Self; fn wrapping_div(self, _: Self) -> Self; fn wrapping_div_euclid(self, _: Self) -> Self; fn wrapping_rem(self, _: Self) -> Self; fn wrapping_rem_euclid(self, _: Self) -> Self; fn wrapping_neg(self) -> Self; fn wrapping_shl(self, _: u32) -> Self; fn wrapping_shr(self, _: u32) -> Self; fn wrapping_abs(self) -> Self; fn unsigned_abs(self) -> usize; fn wrapping_pow(self, _: u32) -> Self; fn overflowing_add(self, _: Self) -> (Self, bool); fn overflowing_add_unsigned(self, _: usize) -> (Self, bool); fn overflowing_sub(self, _: Self) -> (Self, bool); fn overflowing_sub_unsigned(self, _: usize) -> (Self, bool); fn overflowing_mul(self, _: Self) -> (Self, bool); fn overflowing_div(self, _: Self) -> (Self, bool); fn overflowing_div_euclid(self, _: Self) -> (Self, bool); fn overflowing_rem(self, _: Self) -> (Self, bool); fn overflowing_rem_euclid(self, _: Self) -> (Self, bool); fn overflowing_neg(self) -> (Self, bool); fn overflowing_shl(self, _: u32) -> (Self, bool); fn overflowing_shr(self, _: u32) -> (Self, bool); fn overflowing_abs(self) -> (Self, bool); fn overflowing_pow(self, _: u32) -> (Self, bool); fn pow(self, _: u32) -> Self; fn isqrt(self) -> Self; fn div_euclid(self, _: Self) -> Self; fn rem_euclid(self, _: Self) -> Self; fn ilog(self, _: Self) -> u32; fn ilog2(self) -> u32; fn ilog10(self) -> u32; fn checked_ilog(self, _: Self) -> Option<u32>; fn checked_ilog2(self) -> Option<u32>; fn checked_ilog10(self) -> Option<u32>; fn abs(self) -> Self; fn abs_diff(self, _: Self) -> usize; fn signum(self) -> Self; fn is_positive(self) -> bool; fn is_negative(self) -> bool; fn to_be_bytes(self) -> [u8; 8]; fn to_le_bytes(self) -> [u8; 8]; fn to_ne_bytes(self) -> [u8; 8]; fn from_be_bytes(_: [u8; 8]) -> Self; fn from_le_bytes(_: [u8; 8]) -> Self; fn from_ne_bytes(_: [u8; 8]) -> Self; fn min_value() -> Self; fn max_value() -> Self; fn midpoint(self, _: Self) -> Self; }
impl PartialOrd for cmp_Ordering {  }
impl Clone for TryFromSliceError {  }
impl<T> Ord for NonZero<T> where T: Ord {  }
impl BitOr<Ipv6Addr> for &Ipv6Addr { type Output = Ipv6Addr; }
impl Neg for NonZero<i16> { type Output = NonZero<i16>; }
impl<P> Clone for SplitTerminator<P> {  }
impl TryFrom<NonZero<u32>> for NonZero<i32> { type Error = TryFromIntError; }
impl fmt_Display for DecodeUtf16Error {  }
impl FromStr for u32 { type Err = ParseIntError; }
impl<T> Default for AtomicPtr<T> {  }
impl<T> From<T> for SyncView<T> {  }
impl SipHasher { fn new() -> SipHasher; fn new_with_keys(_: u64, _: u64) -> SipHasher; }
impl<T, P> Iterator for RSplit<T, P> where P: FnMut(&T) -> bool { type Item = &[T]; }
impl Ord for fmt_Error {  }
impl<T: Clone, F: Clone> Clone for Successors<T, F> {  }
impl From<NonZero<u32>> for NonZero<u128> {  }
impl Clone for EscapeAscii {  }
impl Error for ParseIntError {  }
impl AddAssign for Duration {  }
impl<T, const N: usize> AsRef<[Cell<T>]> for Cell<[T; N]> {  }
impl<T, E> IntoIterator for &mut Result<T, E> { type Item = &mut T; type IntoIter = result_IterMut<T>; }
impl<T> Default for [T; 5] where T: Default {  }
impl<I: Into<IpAddr>> From<(I, u16)> for SocketAddr {  }
impl Sub for Duration { type Output = Duration; }
impl<I> Iterator for Cycle<I> where I: Clone + Iterator { type Item = <I as Iterator>::Item; }
impl Error for CharTryFromError {  }
impl PartialOrd for f16 {  }
impl Neg for &NonZero<i32> { type Output = <NonZero<i32> as Neg>::Output; }
impl<A, B> PartialOrd<&mut B> for &mut A where A: PartialOrd<B> {  }
impl<P> Clone for str_RSplitN<P> {  }
impl TryFrom<NonZero<u64>> for NonZero<i32> { type Error = TryFromIntError; }
impl<T> DerefMut for AssertUnwindSafe<T> {  }
impl<T, const N: usize> Iterator for array_IntoIter<T, N> { type Item = T; }
impl<T> From<T> for OnceCell<T> {  }
impl Default for AtomicU32 {  }
impl<T: Ord> Ord for Poll<T> {  }
impl<P> Iterator for str_SplitN<P> { type Item = &str; }
impl<T: Default> Cell<T> { fn take(&self) -> T where T: Default; }
impl From<NonZero<i8>> for NonZero<isize> {  }
impl<T, P> Clone for SplitInclusive<T, P> where P: Clone + FnMut(&T) -> bool {  }
impl<T> DoubleEndedIterator for ChunksMut<T> {  }
impl Error for AddrParseError {  }
impl<T> Pin<&mut T> { fn into_ref(self) -> Pin<&T>; fn get_mut(self) -> &mut T; fn get_unchecked_mut(self) -> &mut T; fn map_unchecked_mut<U, F>(self, _: F) -> Pin<&mut U> where F: FnOnce(&mut T) -> &mut U; }
impl ExactSizeIterator for RangeInclusive<NonZero<u8>> {  }
impl FromStr for NonZero<i128> { type Err = ParseIntError; }
impl<H> BuildHasherDefault<H> { fn new() -> Self; }
impl TryFrom<NonZero<u128>> for NonZero<i16> { type Error = TryFromIntError; }
impl Default for AtomicUsize {  }
impl<A> ExactSizeIterator for option_IntoIter<A> {  }
impl<T> fmt_Display for NonZero<T> where T: fmt_Display {  }
impl<I: DoubleEndedIterator, U, F> DoubleEndedIterator for FlatMap<I, U, F> where F: FnMut(<I as Iterator>::Item) -> U, U: IntoIterator<IntoIter: DoubleEndedIterator> {  }
impl<Y: Ord, X: Ord, W: Ord, V: Ord, U: Ord, T: Ord> Ord for (Y, X, W, V, U, T) {  }
impl Clone for SocketAddr {  }
impl<P> Iterator for Matches<P> { type Item = &str; }
impl From<NonZero<i32>> for NonZero<i128> {  }
impl<T> Clone for ChunksExact<T> {  }
impl BitAndAssign for Ipv6Addr {  }
impl Clone for Utf8Chunks {  }
impl<T, U> AsMut<U> for &mut T where T: AsMut<U> {  }
impl Write for &Sink {  }
impl<T> Default for *const T {  }
impl<T: Default> Default for UnsafeCell<T> {  }
impl<A, F> AsyncFnOnce<A> for &F where F: AsyncFn<A> { type Output = <F as AsyncFnOnce<A>>::Output; type CallOnceFuture = <F as AsyncFnMut<A>>::CallRefFuture; }
impl i16 { fn format_into(self, _: &mut NumBuffer<Self>) -> &str; }
impl<T> DoubleEndedIterator for RChunks<T> {  }
impl<I> Clone for DecodeUtf16<I> where I: Iterator<Item=u16> + Clone {  }
impl PartialOrd for f128 {  }
impl<T> OnceCell<T> { fn new() -> OnceCell<T>; fn get(&self) -> Option<&T>; fn get_mut(&mut self) -> Option<&mut T>; fn set(&self, _: T) -> Result<(), T>; fn get_or_init<F>(&self, _: F) -> &T where F: FnOnce() -> T; fn get_mut_or_init<F>(&mut self, _: F) -> &mut T where F: FnOnce() -> T; fn into_inner(self) -> Option<T>; fn take(&mut self) -> Option<T>; }
impl Neg for NonZero<isize> { type Output = NonZero<isize>; }
impl Clone for LinesAny {  }
impl<T, E> Poll<Option<Result<T, E>>> { fn map_ok<U, F>(self, _: F) -> Poll<Option<Result<U, E>>> where F: FnOnce(T) -> U; fn map_err<U, F>(self, _: F) -> Poll<Option<Result<T, U>>> where F: FnOnce(E) -> U; }
impl TryFrom<NonZero<u128>> for NonZero<isize> { type Error = TryFromIntError; }
impl<A> DoubleEndedIterator for option_IterMut<A> {  }
impl<T> ExactSizeIterator for result_IntoIter<T> {  }
impl<E: Ord, D: Ord, C: Ord, B: Ord, A: Ord, Z: Ord, Y: Ord, X: Ord, W: Ord, V: Ord, U: Ord, T: Ord> Ord for (E, D, C, B, A, Z, Y, X, W, V, U, T) {  }
impl Iterator for LinesAny { type Item = &str; }
impl From<NonZero<u8>> for NonZero<isize> {  }
impl<T, P: Clone> Clone for ChunkBy<T, P> {  }
impl<T> Deref for &T { type Target = T; }
impl<T> AsMut<T> for SyncView<T> {  }
impl Default for usize {  }
impl<I: Iterator, P> Iterator for SkipWhile<I, P> where P: FnMut(&<I as Iterator>::Item) -> bool { type Item = <I as Iterator>::Item; }
impl<A: Default, B: Default> Default for iter_Chain<A, B> {  }
impl Wrapping<isize> { fn reverse_bits(self) -> Self; }
impl BitAnd<Ipv4Addr> for &Ipv4Addr { type Output = Ipv4Addr; }
impl<Ptr: fmt_Display> fmt_Display for Pin<Ptr> {  }
impl Clone for EscapeDebug {  }
impl<A> Iterator for RangeInclusive<A> { type Item = A; }
impl ParseIntError { fn kind(&self) -> &IntErrorKind; }
impl Clone for EncodeUtf16 {  }
impl TryFrom<NonZero<usize>> for NonZero<i64> { type Error = TryFromIntError; }
impl Write for Empty {  }
impl From<Ipv4Addr> for u32 {  }
impl<T> Ord for NonNull<T> {  }
impl<A> DoubleEndedIterator for RangeIter<A> {  }
impl<A> Iterator for RangeIter<A> { type Item = A; }
impl Ord for u128 {  }
impl<T> Clone for NonZero<T> {  }
impl<I> Iterator for Fuse<I> where I: Iterator { type Item = <I as Iterator>::Item; }
impl Clone for Location {  }
impl From<NonZero<u64>> for NonZero<i128> {  }
impl Clone for Chars {  }
impl Default for isize {  }
impl<I: Default> Default for Rev<I> {  }
impl NonZero<usize> { const BITS: u32; fn leading_zeros(self) -> u32; fn trailing_zeros(self) -> u32; fn isolate_highest_one(self) -> Self; fn isolate_lowest_one(self) -> Self; fn highest_one(self) -> u32; fn lowest_one(self) -> u32; fn count_ones(self) -> NonZero<u32>; const MIN: Self; const MAX: Self; fn checked_add(self, _: usize) -> Option<Self>; fn saturating_add(self, _: usize) -> Self; fn unchecked_add(self, _: usize) -> Self; fn div_ceil(self, _: Self) -> Self; fn checked_next_power_of_two(self) -> Option<Self>; fn ilog2(self) -> u32; fn ilog10(self) -> u32; fn midpoint(self, _: Self) -> Self; fn is_power_of_two(self) -> bool; fn isqrt(self) -> Self; fn cast_signed(self) -> NonZero<isize>; fn bit_width(self) -> NonZero<u32>; fn checked_mul(self, _: Self) -> Option<Self>; fn saturating_mul(self, _: Self) -> Self; fn unchecked_mul(self, _: Self) -> Self; fn checked_pow(self, _: u32) -> Option<Self>; fn saturating_pow(self, _: u32) -> Self; fn from_ascii_bytes<T>(_: T) -> Result<Self, ParseIntError> where T: AsRef<[u8]>; fn from_ascii_bytes_radix<T>(_: T, _: u32) -> Result<Self, ParseIntError> where T: AsRef<[u8]>; fn from_str_radix(_: &str, _: u32) -> Result<Self, ParseIntError>; }
impl fmt_Display for f16 {  }
impl ExactSizeIterator for ops_Range<NonZero<usize>> {  }
impl BitAnd<Ipv6Addr> for &Ipv6Addr { type Output = Ipv6Addr; }
impl PartialOrd for u8 {  }
impl SliceIndex<str> for range_RangeFrom<usize> { type Output = str; }
impl TryFrom<NonZero<i8>> for NonZero<u16> { type Error = TryFromIntError; }
impl<T> SliceIndex<[T]> for usize { type Output = T; }
impl<T> Default for &mut [T] {  }
impl Not for &Ipv6Addr { type Output = Ipv6Addr; }
impl ExactSizeIterator for str_Bytes {  }
impl<T> RChunksExactMut<T> { fn into_remainder(self) -> &mut [T]; }
impl<Idx: PartialOrd<Idx>> RangeFrom<Idx> { fn contains<U>(&self, _: &U) -> bool where Idx: PartialOrd<U>, U: PartialOrd<Idx>; }
impl Iterator for str_EscapeDebug { type Item = char; }
impl TryFrom<u64> for NonZero<u64> { type Error = TryFromIntError; }
impl Atomic<u64> { fn new(_: u64) -> Self; fn from_ptr(_: *mut u64) -> &AtomicU64; fn get_mut(&mut self) -> &mut u64; fn from_mut(_: &mut u64) -> &mut Self; fn get_mut_slice(_: &mut [Self]) -> &mut [u64]; fn from_mut_slice(_: &mut [u64]) -> &mut [Self]; fn into_inner(self) -> u64; fn load(&self, _: Ordering) -> u64; fn store(&self, _: u64, _: Ordering); fn swap(&self, _: u64, _: Ordering) -> u64; fn compare_and_swap(&self, _: u64, _: u64, _: Ordering) -> u64; fn compare_exchange(&self, _: u64, _: u64, _: Ordering, _: Ordering) -> Result<u64, u64>; fn compare_exchange_weak(&self, _: u64, _: u64, _: Ordering, _: Ordering) -> Result<u64, u64>; fn fetch_add(&self, _: u64, _: Ordering) -> u64; fn fetch_sub(&self, _: u64, _: Ordering) -> u64; fn fetch_and(&self, _: u64, _: Ordering) -> u64; fn fetch_nand(&self, _: u64, _: Ordering) -> u64; fn fetch_or(&self, _: u64, _: Ordering) -> u64; fn fetch_xor(&self, _: u64, _: Ordering) -> u64; fn fetch_update<F>(&self, _: Ordering, _: Ordering, _: F) -> Result<u64, u64> where F: FnMut(u64) -> Option<u64>; fn try_update(&self, _: Ordering, _: Ordering, _: impl FnMut(u64) -> Option<u64>) -> Result<u64, u64>; fn update(&self, _: Ordering, _: Ordering, _: impl FnMut(u64) -> u64) -> u64; fn fetch_max(&self, _: u64, _: Ordering) -> u64; fn fetch_min(&self, _: u64, _: Ordering) -> u64; fn as_ptr(&self) -> *mut u64; }
impl Default for f16 {  }
impl<T> From<T> for T {  }
impl fmt_Display for ToLowercase {  }
impl<A, B, C, D, E, F, G, H, I, ExA, ExB, ExC, ExD, ExE, ExF, ExG, ExH, ExI> Extend<(A, B, C, D, E, F, G, H, I)> for (ExA, ExB, ExC, ExD, ExE, ExF, ExG, ExH, ExI) where ExA: Extend<A>, ExB: Extend<B>, ExC: Extend<C>, ExD: Extend<D>, ExE: Extend<E>, ExF: Extend<F>, ExG: Extend<G>, ExH: Extend<H>, ExI: Extend<I> {  }
impl fmt_Display for i32 {  }
impl<P> DoubleEndedIterator for Matches<P> {  }
impl Clone for FromBytesWithNulError {  }
impl PartialOrd<Ipv4Addr> for IpAddr {  }
impl TryFrom<NonZero<i8>> for NonZero<usize> { type Error = TryFromIntError; }
impl<I: ExactSizeIterator> ExactSizeIterator for Peekable<I> {  }
impl From<SocketAddrV4> for SocketAddr {  }
impl<T, P> DoubleEndedIterator for slice_Split<T, P> where P: FnMut(&T) -> bool {  }
impl<V: Default, U: Default, T: Default> Default for (V, U, T) {  }
impl<T> Iterator for result_IterMut<T> { type Item = &mut T; }
impl Iterator for str_EscapeUnicode { type Item = char; }
impl TryFrom<i16> for NonZero<i16> { type Error = TryFromIntError; }
impl<A, B, C, D, ExA, ExB, ExC, ExD> FromIterator<(A, B, C, D)> for (ExA, ExB, ExC, ExD) where ExA: Default + Extend<A>, ExB: Default + Extend<B>, ExC: Default + Extend<C>, ExD: Default + Extend<D> {  }
impl Saturating<usize> { const MIN: Self; const MAX: Self; const BITS: u32; fn count_ones(self) -> u32; fn count_zeros(self) -> u32; fn trailing_zeros(self) -> u32; fn rotate_left(self, _: u32) -> Self; fn rotate_right(self, _: u32) -> Self; fn swap_bytes(self) -> Self; fn reverse_bits(self) -> Self; fn from_be(_: Self) -> Self; fn from_le(_: Self) -> Self; fn to_be(self) -> Self; fn to_le(self) -> Self; fn pow(self, _: u32) -> Self; }
impl<T> From<[T; 1]> for (T,) {  }
impl fmt_Display for i128 {  }
impl<P> DoubleEndedIterator for str_SplitInclusive<P> {  }
impl PartialOrd for Alignment {  }
impl Clone for VaList {  }
impl PartialOrd for u64 {  }
impl<T> Cell<T> { fn get(&self) -> T; fn update(&self, _: impl FnOnce(T) -> T); }
impl PartialOrd for SocketAddrV4 {  }
impl TryFrom<NonZero<i16>> for NonZero<u64> { type Error = TryFromIntError; }
impl i8 { fn format_into(self, _: &mut NumBuffer<Self>) -> &str; }
impl fmt_Display for TryFromSliceError {  }
impl<T> From<&Option<T>> for Option<&T> {  }
impl<B: Default, A: Default, Z: Default, Y: Default, X: Default, W: Default, V: Default, U: Default, T: Default> Default for (B, A, Z, Y, X, W, V, U, T) {  }
impl<I: Iterator, P> Iterator for TakeWhile<I, P> where P: FnMut(&<I as Iterator>::Item) -> bool { type Item = <I as Iterator>::Item; }
impl Clone for usize {  }
impl Error for ParseCharError {  }
impl TryFrom<isize> for NonZero<isize> { type Error = TryFromIntError; }
impl fmt_Display for ParseFloatError {  }
impl<T: Clone> Clone for Poll<T> {  }
impl<A, B, C, D, E, F, G, H, I, J, ExA, ExB, ExC, ExD, ExE, ExF, ExG, ExH, ExI, ExJ> FromIterator<(A, B, C, D, E, F, G, H, I, J)> for (ExA, ExB, ExC, ExD, ExE, ExF, ExG, ExH, ExI, ExJ) where ExA: Default + Extend<A>, ExB: Default + Extend<B>, ExC: Default + Extend<C>, ExD: Default + Extend<D>, ExE: Default + Extend<E>, ExF: Default + Extend<F>, ExG: Default + Extend<G>, ExH: Default + Extend<H>, ExI: Default + Extend<I>, ExJ: Default + Extend<J> {  }
impl Default for PhantomPinned {  }
impl<T, const N: usize> DoubleEndedIterator for array_IntoIter<T, N> {  }
impl Wrapping<i32> { fn reverse_bits(self) -> Self; }
impl<T> From<[T; 4]> for (T, T, T, T) {  }
impl fmt_Display for char {  }
impl Clone for PhantomPinned {  }
impl<T, P> Iterator for RSplitN<T, P> where P: FnMut(&T) -> bool { type Item = &[T]; }
impl<T, F> Iterator for FromFn<F> where F: FnMut() -> Option<T> { type Item = T; }
impl<Ptr: Deref, Q: Deref> PartialOrd<Pin<Q>> for Pin<Ptr> where <Ptr as Deref>::Target: PartialOrd<<Q as Deref>::Target> {  }
impl TryFrom<NonZero<i32>> for NonZero<u16> { type Error = TryFromIntError; }
impl fmt_Display for Ipv6Addr {  }
impl<F, Args> AsyncFnMut<Args> for SyncView<F> where F: AsyncFnMut<Args> { type CallRefFuture = <F as AsyncFnMut<Args>>::CallRefFuture; }
impl<T> From<ops_Range<T>> for range_Range<T> {  }
impl Clone for isize {  }
impl Error for AllocError {  }
impl<T, const N: usize> From<MaybeUninit<[T; N]>> for [MaybeUninit<T>; N] {  }
impl TryFrom<NonZero<u32>> for NonZero<usize> { type Error = TryFromIntError; }
impl<T> TryFrom<&[T]> for &[NonZero<T>] { type Error = TryFromIntError; }
impl<T> Default for [T; 30] where T: Default {  }
impl<T> From<[T; 7]> for (T, T, T, T, T, T, T) {  }
impl<I, T> ExactSizeIterator for Copied<I> where I: ExactSizeIterator<Item=&T> {  }
impl fmt_Display for str_EscapeDefault {  }
impl<T, const N: usize> BorrowMut<[T]> for [T; N] {  }
impl ExactSizeIterator for RangeIter<isize> {  }
impl Clone for RangeFull {  }
impl Clone for Sink {  }
impl FromStr for NonZero<u128> { type Err = ParseIntError; }
impl PartialOrd for i8 {  }
impl TryFrom<NonZero<i32>> for NonZero<usize> { type Error = TryFromIntError; }
impl<T> From<range_RangeToInclusive<T>> for RangeToInclusive<T> {  }
impl<I, T> ExactSizeIterator for Cloned<I> where I: ExactSizeIterator<Item=&T>, T: Clone {  }
impl Clone for f16 {  }
impl<T> Iterator for slice_Iter<T> { type Item = &T; }
impl<F: Future> Future for &mut F { type Output = <F as Future>::Output; }
impl TryFrom<NonZero<u64>> for NonZero<usize> { type Error = TryFromIntError; }
impl From<!> for TryFromIntError {  }
impl<T> Default for [T; 24] where T: Default {  }
impl From<ErrorKind> for io_Error {  }
impl<T> RangeBounds<T> for RangeFull {  }
impl Saturating<isize> { fn leading_zeros(self) -> u32; fn abs(self) -> Saturating<isize>; fn signum(self) -> Saturating<isize>; fn is_positive(self) -> bool; fn is_negative(self) -> bool; }
impl<T> From<[T; 10]> for (T, T, T, T, T, T, T, T, T, T) {  }
impl fmt_Display for AllocError {  }
impl<Idx: Clone> Clone for RangeInclusive<Idx> {  }
impl<I: Clone> Clone for Copied<I> {  }
impl<T> Iterator for Chunks<T> { type Item = &[T]; }
impl<T> SliceIndex<[T]> for RangeToInclusive<usize> { type Output = [T]; }
impl Iterator for SplitWhitespace { type Item = &str; }
impl<T: PartialOrd> PartialOrd for Poll<T> {  }
impl TryFrom<NonZero<i64>> for NonZero<u64> { type Error = TryFromIntError; }
impl From<i16> for AtomicI16 {  }
impl DoubleEndedIterator for CharIndices {  }
impl<T: Clone> Clone for Saturating<T> {  }
impl<A> Iterator for ops_Range<A> { type Item = A; }
impl Clone for ! {  }
impl<T> ManuallyDrop<T> { fn new(_: T) -> ManuallyDrop<T>; fn into_inner(_: ManuallyDrop<T>) -> T; fn take(_: &mut ManuallyDrop<T>) -> T; }
impl Ord for ErrorKind {  }
impl<T> BitOrAssign<T> for NonZero<T> where Self: BitOr<T, Output=Self> {  }
impl<A> DoubleEndedIterator for RangeInclusive<A> {  }
impl [u8] { fn is_ascii(&self) -> bool; fn eq_ignore_ascii_case(&self, _: &[u8]) -> bool; fn make_ascii_uppercase(&mut self); fn make_ascii_lowercase(&mut self); fn escape_ascii(&self) -> EscapeAscii; fn trim_ascii_start(&self) -> &[u8]; fn trim_ascii_end(&self) -> &[u8]; fn trim_ascii(&self) -> &[u8]; }
impl<T> Clone for iter_Empty<T> {  }
impl<T> Future for Ready<T> { type Output = T; }
impl TryFrom<NonZero<u128>> for NonZero<u64> { type Error = TryFromIntError; }
impl<T, I, const N: usize> Index<I> for [T; N] where [T]: Index<I> { type Output = <[T] as Index<I>>::Output; }
impl ExactSizeIterator for ToUppercase {  }
impl Saturating<u32> { const MIN: Self; const MAX: Self; const BITS: u32; fn count_ones(self) -> u32; fn count_zeros(self) -> u32; fn trailing_zeros(self) -> u32; fn rotate_left(self, _: u32) -> Self; fn rotate_right(self, _: u32) -> Self; fn swap_bytes(self) -> Self; fn reverse_bits(self) -> Self; fn from_be(_: Self) -> Self; fn from_le(_: Self) -> Self; fn to_be(self) -> Self; fn to_le(self) -> Self; fn pow(self, _: u32) -> Self; }
impl<T> Default for [T; 18] where T: Default {  }
impl From<[u8; 4]> for Ipv4Addr {  }
impl Saturating<i16> { fn leading_zeros(self) -> u32; fn abs(self) -> Saturating<i16>; fn signum(self) -> Saturating<i16>; fn is_positive(self) -> bool; fn is_negative(self) -> bool; }
impl<T> ExactSizeIterator for RChunksMut<T> {  }
impl Ord for isize {  }
impl<I: Clone, F: Clone> Clone for FilterMap<I, F> {  }
impl<T> PartialOrd for *const T {  }
impl<A: Clone> Clone for RangeIter<A> {  }
impl PartialOrd for i64 {  }
impl u8 { fn from_str_radix(_: &str, _: u32) -> Result<u8, ParseIntError>; fn from_ascii_bytes<T>(_: T) -> Result<u8, ParseIntError> where T: AsRef<[u8]>; fn from_ascii_bytes_radix<T>(_: T, _: u32) -> Result<u8, ParseIntError> where T: AsRef<[u8]>; }
impl<T> Deref for RefMut<T> { type Target = T; }
impl TryFrom<NonZero<i128>> for NonZero<u16> { type Error = TryFromIntError; }
impl<A> Default for RepeatN<A> {  }
impl<T, U> Option<(T, U)> { fn unzip(self) -> (Option<T>, Option<U>); }
impl<A, B> Iterator for Zip<A, B> where A: Iterator, B: Iterator { type Item = (<A as Iterator>::Item, <B as Iterator>::Item); }
impl<I> ExactSizeIterator for Enumerate<I> where I: ExactSizeIterator {  }
impl Ord for SocketAddrV4 {  }
impl From<NonZero<u8>> for NonZero<u128> {  }
impl TryFrom<NonZero<usize>> for NonZero<u32> { type Error = TryFromIntError; }
impl AsRef<str> for str {  }
impl<T, const N: usize> TryFrom<&[T]> for [T; N] { type Error = TryFromSliceError; }
impl<T, I> Index<I> for [T] where I: SliceIndex<[T]> { type Output = <I as SliceIndex<[T]>>::Output; }
impl<T> Default for [T; 12] where T: Default {  }
impl From<[u16; 8]> for Ipv6Addr {  }
impl Saturating<i64> { fn leading_zeros(self) -> u32; fn abs(self) -> Saturating<i64>; fn signum(self) -> Saturating<i64>; fn is_positive(self) -> bool; fn is_negative(self) -> bool; }
impl fmt_Display for panic_PanicInfo {  }
impl<I: Clone> Clone for Fuse<I> {  }
impl<T> Iterator for ChunksExactMut<T> { type Item = &mut [T]; }
impl<Idx: Clone> Clone for range_RangeInclusive<Idx> {  }
impl<V: PartialOrd, U: PartialOrd, T: PartialOrd> PartialOrd for (V, U, T) {  }
impl<Ptr: Deref> Deref for Pin<Ptr> { type Target = <Ptr as Deref>::Target; }
impl TryFrom<NonZero<i128>> for NonZero<usize> { type Error = TryFromIntError; }
impl u32 { const MIN: Self; const MAX: Self; const BITS: u32; fn count_ones(self) -> u32; fn count_zeros(self) -> u32; fn leading_zeros(self) -> u32; fn trailing_zeros(self) -> u32; fn leading_ones(self) -> u32; fn trailing_ones(self) -> u32; fn bit_width(self) -> u32; fn isolate_highest_one(self) -> Self; fn isolate_lowest_one(self) -> Self; fn highest_one(self) -> Option<u32>; fn lowest_one(self) -> Option<u32>; fn cast_signed(self) -> i32; fn rotate_left(self, _: u32) -> Self; fn rotate_right(self, _: u32) -> Self; fn funnel_shl(self, _: Self, _: u32) -> Self; fn funnel_shr(self, _: Self, _: u32) -> Self; fn unchecked_funnel_shl(self, _: Self, _: u32) -> Self; fn unchecked_funnel_shr(self, _: Self, _: u32) -> Self; fn swap_bytes(self) -> Self; fn reverse_bits(self) -> Self; fn from_be(_: Self) -> Self; fn from_le(_: Self) -> Self; fn to_be(self) -> Self; fn to_le(self) -> Self; fn checked_add(self, _: Self) -> Option<Self>; fn strict_add(self, _: Self) -> Self; fn unchecked_add(self, _: Self) -> Self; fn checked_add_signed(self, _: i32) -> Option<Self>; fn strict_add_signed(self, _: i32) -> Self; fn checked_sub(self, _: Self) -> Option<Self>; fn strict_sub(self, _: Self) -> Self; fn unchecked_sub(self, _: Self) -> Self; fn checked_sub_signed(self, _: i32) -> Option<Self>; fn strict_sub_signed(self, _: i32) -> Self; fn checked_signed_diff(self, _: Self) -> Option<i32>; fn checked_mul(self, _: Self) -> Option<Self>; fn strict_mul(self, _: Self) -> Self; fn unchecked_mul(self, _: Self) -> Self; fn checked_div(self, _: Self) -> Option<Self>; fn strict_div(self, _: Self) -> Self; fn checked_div_euclid(self, _: Self) -> Option<Self>; fn strict_div_euclid(self, _: Self) -> Self; fn checked_rem(self, _: Self) -> Option<Self>; fn strict_rem(self, _: Self) -> Self; fn checked_rem_euclid(self, _: Self) -> Option<Self>; fn strict_rem_euclid(self, _: Self) -> Self; fn ilog(self, _: Self) -> u32; fn ilog2(self) -> u32; fn ilog10(self) -> u32; fn checked_ilog(self, _: Self) -> Option<u32>; fn checked_ilog2(self) -> Option<u32>; fn checked_ilog10(self) -> Option<u32>; fn checked_neg(self) -> Option<Self>; fn strict_neg(self) -> Self; fn checked_shl(self, _: u32) -> Option<Self>; fn strict_shl(self, _: u32) -> Self; fn unchecked_shl(self, _: u32) -> Self; fn unbounded_shl(self, _: u32) -> u32; fn checked_shr(self, _: u32) -> Option<Self>; fn strict_shr(self, _: u32) -> Self; fn unchecked_shr(self, _: u32) -> Self; fn unbounded_shr(self, _: u32) -> u32; fn checked_pow(self, _: u32) -> Option<Self>; fn strict_pow(self, _: u32) -> Self; fn saturating_add(self, _: Self) -> Self; fn saturating_add_signed(self, _: i32) -> Self; fn saturating_sub(self, _: Self) -> Self; fn saturating_sub_signed(self, _: i32) -> Self; fn saturating_mul(self, _: Self) -> Self; fn saturating_div(self, _: Self) -> Self; fn saturating_pow(self, _: u32) -> Self; fn wrapping_add(self, _: Self) -> Self; fn wrapping_add_signed(self, _: i32) -> Self; fn wrapping_sub(self, _: Self) -> Self; fn wrapping_sub_signed(self, _: i32) -> Self; fn wrapping_mul(self, _: Self) -> Self; fn wrapping_div(self, _: Self) -> Self; fn wrapping_div_euclid(self, _: Self) -> Self; fn wrapping_rem(self, _: Self) -> Self; fn wrapping_rem_euclid(self, _: Self) -> Self; fn wrapping_neg(self) -> Self; fn wrapping_shl(self, _: u32) -> Self; fn wrapping_shr(self, _: u32) -> Self; fn wrapping_pow(self, _: u32) -> Self; fn overflowing_add(self, _: Self) -> (Self, bool); fn carrying_add(self, _: Self, _: bool) -> (Self, bool); fn overflowing_add_signed(self, _: i32) -> (Self, bool); fn overflowing_sub(self, _: Self) -> (Self, bool); fn borrowing_sub(self, _: Self, _: bool) -> (Self, bool); fn overflowing_sub_signed(self, _: i32) -> (Self, bool); fn abs_diff(self, _: Self) -> Self; fn overflowing_mul(self, _: Self) -> (Self, bool); fn carrying_mul(self, _: Self, _: Self) -> (Self, Self); fn carrying_mul_add(self, _: Self, _: Self, _: Self) -> (Self, Self); fn overflowing_div(self, _: Self) -> (Self, bool); fn overflowing_div_euclid(self, _: Self) -> (Self, bool); fn overflowing_rem(self, _: Self) -> (Self, bool); fn overflowing_rem_euclid(self, _: Self) -> (Self, bool); fn overflowing_neg(self) -> (Self, bool); fn overflowing_shl(self, _: u32) -> (Self, bool); fn overflowing_shr(self, _: u32) -> (Self, bool); fn overflowing_pow(self, _: u32) -> (Self, bool); fn pow(self, _: u32) -> Self; fn isqrt(self) -> Self; fn div_euclid(self, _: Self) -> Self; fn rem_euclid(self, _: Self) -> Self; fn div_ceil(self, _: Self) -> Self; fn next_multiple_of(self, _: Self) -> Self; fn checked_next_multiple_of(self, _: Self) -> Option<Self>; fn is_multiple_of(self, _: Self) -> bool; fn is_power_of_two(self) -> bool; fn next_power_of_two(self) -> Self; fn checked_next_power_of_two(self) -> Option<Self>; fn to_be_bytes(self) -> [u8; 4]; fn to_le_bytes(self) -> [u8; 4]; fn to_ne_bytes(self) -> [u8; 4]; fn from_be_bytes(_: [u8; 4]) -> Self; fn from_le_bytes(_: [u8; 4]) -> Self; fn from_ne_bytes(_: [u8; 4]) -> Self; fn min_value() -> Self; fn max_value() -> Self; fn midpoint(self, _: u32) -> u32; }
impl<A, F> FnOnce<A> for &mut F where F: FnMut<A> { type Output = <F as FnOnce<A>>::Output; }
impl<A, B, C, D, E, F, G, H, I, J, ExA, ExB, ExC, ExD, ExE, ExF, ExG, ExH, ExI, ExJ> Extend<(A, B, C, D, E, F, G, H, I, J)> for (ExA, ExB, ExC, ExD, ExE, ExF, ExG, ExH, ExI, ExJ) where ExA: Extend<A>, ExB: Extend<B>, ExC: Extend<C>, ExD: Extend<D>, ExE: Extend<E>, ExF: Extend<F>, ExG: Extend<G>, ExH: Extend<H>, ExI: Extend<I>, ExJ: Extend<J> {  }
impl Default for AtomicBool {  }
impl From<usize> for AtomicUsize {  }
impl<T> Ord for SyncView<T> where T: Ord {  }
impl<Idx: PartialOrd<Idx>> RangeToInclusive<Idx> { fn contains<U>(&self, _: &U) -> bool where Idx: PartialOrd<U>, U: PartialOrd<Idx>; }
impl From<NonZero<u32>> for NonZero<u64> {  }
impl<I: ExactSizeIterator, F> ExactSizeIterator for Inspect<I, F> where F: FnMut(&<I as Iterator>::Item) {  }
impl TryFrom<NonZero<i32>> for NonZero<i8> { type Error = TryFromIntError; }
impl<T, const N: usize> AsRef<[Cell<T>; N]> for Cell<[T; N]> {  }
impl Ipv6Addr { fn new(_: u16, _: u16, _: u16, _: u16, _: u16, _: u16, _: u16, _: u16) -> Ipv6Addr; const BITS: u32; fn to_bits(self) -> u128; fn from_bits(_: u128) -> Ipv6Addr; const LOCALHOST: Self; const UNSPECIFIED: Self; fn segments(&self) -> [u16; 8]; fn from_segments(_: [u16; 8]) -> Ipv6Addr; fn is_unspecified(&self) -> bool; fn is_loopback(&self) -> bool; fn is_unique_local(&self) -> bool; fn is_unicast_link_local(&self) -> bool; fn is_multicast(&self) -> bool; fn to_ipv4_mapped(&self) -> Option<Ipv4Addr>; fn to_ipv4(&self) -> Option<Ipv4Addr>; fn to_canonical(&self) -> IpAddr; fn octets(&self) -> [u8; 16]; fn from_octets(_: [u8; 16]) -> Ipv6Addr; }
impl<T> Default for [T; 6] where T: Default {  }
impl Saturating<u8> { fn leading_zeros(self) -> u32; fn is_power_of_two(self) -> bool; }
impl DebugMap { fn entry(&mut self, _: &(dyn Debug), _: &(dyn Debug)) -> &mut Self; fn key(&mut self, _: &(dyn Debug)) -> &mut Self; fn key_with(&mut self, _: impl FnOnce(&mut Formatter) -> fmt_Result) -> &mut Self; fn value(&mut self, _: &(dyn Debug)) -> &mut Self; fn value_with(&mut self, _: impl FnOnce(&mut Formatter) -> fmt_Result) -> &mut Self; fn entries<K, V, I>(&mut self, _: I) -> &mut Self where I: IntoIterator<Item=(K, V)>; fn finish_non_exhaustive(&mut self) -> fmt_Result; fn finish(&mut self) -> fmt_Result; }
impl Error for BorrowMutError {  }
impl<Ptr: Deref> Pin<Ptr> { fn new_unchecked(_: Ptr) -> Pin<Ptr>; fn as_ref(&self) -> Pin<&<Ptr as Deref>::Target> where Ptr: Deref; }
impl TryFrom<&u16> for &NonZero<u16> { type Error = TryFromIntError; }
impl<I: Clone, F: Clone> Clone for Map<I, F> {  }
impl<T> Clone for result_Iter<T> {  }
impl DerefMut for IoSliceMut {  }
impl TryFrom<NonZero<isize>> for NonZero<u64> { type Error = TryFromIntError; }
impl FromStr for char { type Err = ParseCharError; }
impl Default for AtomicI32 {  }
impl<T> RangeBounds<T> for ops_Range<T> {  }
impl<I: Iterator> Iterator for &mut I { type Item = <I as Iterator>::Item; }
impl Ord for () {  }
impl<T> Cell<T> { fn as_ptr(&self) -> *mut T; fn get_mut(&mut self) -> &mut T; fn from_mut(_: &mut T) -> &Cell<T>; }
impl<T> SliceIndex<[T]> for range_RangeToInclusive<usize> { type Output = [T]; }
impl From<NonZero<i8>> for NonZero<i128> {  }
impl TryFrom<NonZero<i64>> for NonZero<i16> { type Error = TryFromIntError; }
impl<T> AsRef<[T]> for slice_IterMut<T> {  }
impl<T> Clone for Discriminant<T> {  }
impl NonZero<u16> { const BITS: u32; fn leading_zeros(self) -> u32; fn trailing_zeros(self) -> u32; fn isolate_highest_one(self) -> Self; fn isolate_lowest_one(self) -> Self; fn highest_one(self) -> u32; fn lowest_one(self) -> u32; fn count_ones(self) -> NonZero<u32>; const MIN: Self; const MAX: Self; fn checked_add(self, _: u16) -> Option<Self>; fn saturating_add(self, _: u16) -> Self; fn unchecked_add(self, _: u16) -> Self; fn div_ceil(self, _: Self) -> Self; fn checked_next_power_of_two(self) -> Option<Self>; fn ilog2(self) -> u32; fn ilog10(self) -> u32; fn midpoint(self, _: Self) -> Self; fn is_power_of_two(self) -> bool; fn isqrt(self) -> Self; fn cast_signed(self) -> NonZero<i16>; fn bit_width(self) -> NonZero<u32>; fn checked_mul(self, _: Self) -> Option<Self>; fn saturating_mul(self, _: Self) -> Self; fn unchecked_mul(self, _: Self) -> Self; fn checked_pow(self, _: u32) -> Option<Self>; fn saturating_pow(self, _: u32) -> Self; fn from_ascii_bytes<T>(_: T) -> Result<Self, ParseIntError> where T: AsRef<[u8]>; fn from_ascii_bytes_radix<T>(_: T, _: u32) -> Result<Self, ParseIntError> where T: AsRef<[u8]>; fn from_str_radix(_: &str, _: u32) -> Result<Self, ParseIntError>; }
impl DoubleEndedIterator for ToTitlecase {  }
impl<T> Default for [T; 0] {  }
impl Saturating<u128> { fn leading_zeros(self) -> u32; fn is_power_of_two(self) -> bool; }
impl<T: Clone> Clone for RefCell<T> {  }
impl TryFrom<&usize> for &NonZero<usize> { type Error = TryFromIntError; }
impl ExactSizeIterator for RangeInclusive<u8> {  }
impl<T> Iterator for RChunksMut<T> { type Item = &mut [T]; }
impl<T> RangeBounds<T> for (Bound<&T>, Bound<&T>) {  }
impl<Y: PartialOrd, X: PartialOrd, W: PartialOrd, V: PartialOrd, U: PartialOrd, T: PartialOrd> PartialOrd for (Y, X, W, V, U, T) {  }
impl Atomic<i128> { fn from_ptr(_: *mut i128) -> &Hidden; fn from_mut(_: &mut i128) -> &mut Self; fn get_mut_slice(_: &mut [Self]) -> &mut [i128]; fn from_mut_slice(_: &mut [i128]) -> &mut [Self]; fn fetch_update<F>(&self, _: Ordering, _: Ordering, _: F) -> Result<i128, i128> where F: FnMut(i128) -> Option<i128>; fn try_update(&self, _: Ordering, _: Ordering, _: impl FnMut(i128) -> Option<i128>) -> Result<i128, i128>; fn update(&self, _: Ordering, _: Ordering, _: impl FnMut(i128) -> i128) -> i128; fn fetch_max(&self, _: i128, _: Ordering) -> i128; fn fetch_min(&self, _: i128, _: Ordering) -> i128; fn as_ptr(&self) -> *mut i128; }
impl Default for AtomicIsize {  }
impl<A> ExactSizeIterator for option_Iter<A> {  }
impl<A> Iterator for option_IterMut<A> { type Item = &mut A; }
impl<X: Ord, W: Ord, V: Ord, U: Ord, T: Ord> Ord for (X, W, V, U, T) {  }
impl From<NonZero<i32>> for NonZero<i64> {  }
impl BitAndAssign<&Ipv4Addr> for Ipv4Addr {  }
impl TryFrom<NonZero<i128>> for NonZero<i16> { type Error = TryFromIntError; }
impl FromStr for f16 { type Err = ParseFloatError; }
impl FromStr for Ipv6Addr { type Err = AddrParseError; }
impl Saturating<isize> { const MIN: Self; const MAX: Self; const BITS: u32; fn count_ones(self) -> u32; fn count_zeros(self) -> u32; fn trailing_zeros(self) -> u32; fn rotate_left(self, _: u32) -> Self; fn rotate_right(self, _: u32) -> Self; fn swap_bytes(self) -> Self; fn reverse_bits(self) -> Self; fn from_be(_: Self) -> Self; fn from_le(_: Self) -> Self; fn to_be(self) -> Self; fn to_le(self) -> Self; fn pow(self, _: u32) -> Self; }
impl<T: Default> Default for RefCell<T> {  }
impl i16 { fn from_str_radix(_: &str, _: u32) -> Result<i16, ParseIntError>; fn from_ascii_bytes<T>(_: T) -> Result<i16, ParseIntError> where T: AsRef<[u8]>; fn from_ascii_bytes_radix<T>(_: T, _: u32) -> Result<i16, ParseIntError> where T: AsRef<[u8]>; }
impl<I, T> Iterator for Cloned<I> where I: Iterator<Item=&T>, T: Clone { type Item = T; }
impl<A> Iterator for RangeFrom<A> { type Item = A; }
impl TryFrom<&i64> for &NonZero<i64> { type Error = TryFromIntError; }
impl<I: Clone> Clone for Skip<I> {  }
impl<T> RangeBounds<T> for range_RangeInclusive<&T> {  }
impl PartialOrd for TypeId {  }
impl Clone for LayoutError {  }
impl<T, const N: usize> IntoIterator for [T; N] { type Item = T; type IntoIter = array_IntoIter<T, N>; }
impl<T> Clone for NonNull<T> {  }
impl<A> DoubleEndedIterator for option_Iter<A> {  }
impl<T> ExactSizeIterator for result_Iter<T> {  }
impl<T> SliceIndex<[T]> for RangeTo<usize> { type Output = [T]; }
impl<D: Ord, C: Ord, B: Ord, A: Ord, Z: Ord, Y: Ord, X: Ord, W: Ord, V: Ord, U: Ord, T: Ord> Ord for (D, C, B, A, Z, Y, X, W, V, U, T) {  }
impl<T> Clone for Option<T> where T: Clone {  }
impl From<NonZero<u8>> for NonZero<i128> {  }
impl<T> Clone for RChunksExact<T> {  }
impl TryFrom<NonZero<isize>> for NonZero<i8> { type Error = TryFromIntError; }
impl Default for Sink {  }
impl<T> BitOr for NonZero<T> where T: BitOr<Output=T> { type Output = NonZero<T>; }
impl<I: Clone, P: Clone> Clone for TakeWhile<I, P> {  }
impl<T> RangeBounds<T> for range_RangeToInclusive<&T> {  }
impl<B, I: ExactSizeIterator, F> ExactSizeIterator for Map<I, F> where F: FnMut(<I as Iterator>::Item) -> B {  }
impl<B: PartialOrd, A: PartialOrd, Z: PartialOrd, Y: PartialOrd, X: PartialOrd, W: PartialOrd, V: PartialOrd, U: PartialOrd, T: PartialOrd> PartialOrd for (B, A, Z, Y, X, W, V, U, T) {  }
impl FromStr for SocketAddrV6 { type Err = AddrParseError; }
impl u128 { const MIN: Self; const MAX: Self; const BITS: u32; fn count_ones(self) -> u32; fn count_zeros(self) -> u32; fn leading_zeros(self) -> u32; fn trailing_zeros(self) -> u32; fn leading_ones(self) -> u32; fn trailing_ones(self) -> u32; fn bit_width(self) -> u32; fn isolate_highest_one(self) -> Self; fn isolate_lowest_one(self) -> Self; fn highest_one(self) -> Option<u32>; fn lowest_one(self) -> Option<u32>; fn cast_signed(self) -> i128; fn rotate_left(self, _: u32) -> Self; fn rotate_right(self, _: u32) -> Self; fn funnel_shl(self, _: Self, _: u32) -> Self; fn funnel_shr(self, _: Self, _: u32) -> Self; fn unchecked_funnel_shl(self, _: Self, _: u32) -> Self; fn unchecked_funnel_shr(self, _: Self, _: u32) -> Self; fn swap_bytes(self) -> Self; fn reverse_bits(self) -> Self; fn from_be(_: Self) -> Self; fn from_le(_: Self) -> Self; fn to_be(self) -> Self; fn to_le(self) -> Self; fn checked_add(self, _: Self) -> Option<Self>; fn strict_add(self, _: Self) -> Self; fn unchecked_add(self, _: Self) -> Self; fn checked_add_signed(self, _: i128) -> Option<Self>; fn strict_add_signed(self, _: i128) -> Self; fn checked_sub(self, _: Self) -> Option<Self>; fn strict_sub(self, _: Self) -> Self; fn unchecked_sub(self, _: Self) -> Self; fn checked_sub_signed(self, _: i128) -> Option<Self>; fn strict_sub_signed(self, _: i128) -> Self; fn checked_signed_diff(self, _: Self) -> Option<i128>; fn checked_mul(self, _: Self) -> Option<Self>; fn strict_mul(self, _: Self) -> Self; fn unchecked_mul(self, _: Self) -> Self; fn checked_div(self, _: Self) -> Option<Self>; fn strict_div(self, _: Self) -> Self; fn checked_div_euclid(self, _: Self) -> Option<Self>; fn strict_div_euclid(self, _: Self) -> Self; fn checked_rem(self, _: Self) -> Option<Self>; fn strict_rem(self, _: Self) -> Self; fn checked_rem_euclid(self, _: Self) -> Option<Self>; fn strict_rem_euclid(self, _: Self) -> Self; fn ilog(self, _: Self) -> u32; fn ilog2(self) -> u32; fn ilog10(self) -> u32; fn checked_ilog(self, _: Self) -> Option<u32>; fn checked_ilog2(self) -> Option<u32>; fn checked_ilog10(self) -> Option<u32>; fn checked_neg(self) -> Option<Self>; fn strict_neg(self) -> Self; fn checked_shl(self, _: u32) -> Option<Self>; fn strict_shl(self, _: u32) -> Self; fn unchecked_shl(self, _: u32) -> Self; fn unbounded_shl(self, _: u32) -> u128; fn checked_shr(self, _: u32) -> Option<Self>; fn strict_shr(self, _: u32) -> Self; fn unchecked_shr(self, _: u32) -> Self; fn unbounded_shr(self, _: u32) -> u128; fn checked_pow(self, _: u32) -> Option<Self>; fn strict_pow(self, _: u32) -> Self; fn saturating_add(self, _: Self) -> Self; fn saturating_add_signed(self, _: i128) -> Self; fn saturating_sub(self, _: Self) -> Self; fn saturating_sub_signed(self, _: i128) -> Self; fn saturating_mul(self, _: Self) -> Self; fn saturating_div(self, _: Self) -> Self; fn saturating_pow(self, _: u32) -> Self; fn wrapping_add(self, _: Self) -> Self; fn wrapping_add_signed(self, _: i128) -> Self; fn wrapping_sub(self, _: Self) -> Self; fn wrapping_sub_signed(self, _: i128) -> Self; fn wrapping_mul(self, _: Self) -> Self; fn wrapping_div(self, _: Self) -> Self; fn wrapping_div_euclid(self, _: Self) -> Self; fn wrapping_rem(self, _: Self) -> Self; fn wrapping_rem_euclid(self, _: Self) -> Self; fn wrapping_neg(self) -> Self; fn wrapping_shl(self, _: u32) -> Self; fn wrapping_shr(self, _: u32) -> Self; fn wrapping_pow(self, _: u32) -> Self; fn overflowing_add(self, _: Self) -> (Self, bool); fn carrying_add(self, _: Self, _: bool) -> (Self, bool); fn overflowing_add_signed(self, _: i128) -> (Self, bool); fn overflowing_sub(self, _: Self) -> (Self, bool); fn borrowing_sub(self, _: Self, _: bool) -> (Self, bool); fn overflowing_sub_signed(self, _: i128) -> (Self, bool); fn abs_diff(self, _: Self) -> Self; fn overflowing_mul(self, _: Self) -> (Self, bool); fn carrying_mul(self, _: Self, _: Self) -> (Self, Self); fn carrying_mul_add(self, _: Self, _: Self, _: Self) -> (Self, Self); fn overflowing_div(self, _: Self) -> (Self, bool); fn overflowing_div_euclid(self, _: Self) -> (Self, bool); fn overflowing_rem(self, _: Self) -> (Self, bool); fn overflowing_rem_euclid(self, _: Self) -> (Self, bool); fn overflowing_neg(self) -> (Self, bool); fn overflowing_shl(self, _: u32) -> (Self, bool); fn overflowing_shr(self, _: u32) -> (Self, bool); fn overflowing_pow(self, _: u32) -> (Self, bool); fn pow(self, _: u32) -> Self; fn isqrt(self) -> Self; fn div_euclid(self, _: Self) -> Self; fn rem_euclid(self, _: Self) -> Self; fn div_ceil(self, _: Self) -> Self; fn next_multiple_of(self, _: Self) -> Self; fn checked_next_multiple_of(self, _: Self) -> Option<Self>; fn is_multiple_of(self, _: Self) -> bool; fn is_power_of_two(self) -> bool; fn next_power_of_two(self) -> Self; fn checked_next_power_of_two(self) -> Option<Self>; fn to_be_bytes(self) -> [u8; 16]; fn to_le_bytes(self) -> [u8; 16]; fn to_ne_bytes(self) -> [u8; 16]; fn from_be_bytes(_: [u8; 16]) -> Self; fn from_le_bytes(_: [u8; 16]) -> Self; fn from_ne_bytes(_: [u8; 16]) -> Self; fn min_value() -> Self; fn max_value() -> Self; fn midpoint(self, _: u128) -> u128; }
impl<F: FnMut() -> A, A> ExactSizeIterator for iter_Take<RepeatWith<F>> {  }
impl Iterator for SplitAsciiWhitespace { type Item = &str; }
impl From<NonZero<u32>> for NonZero<i128> {  }
impl TryFrom<NonZero<isize>> for NonZero<i128> { type Error = TryFromIntError; }
impl Add for Duration { type Output = Duration; }
impl Default for u128 {  }
impl Iterator for ToLowercase { type Item = char; }
impl<I: Default> Default for Fuse<I> {  }
impl fmt_Display for f64 {  }
impl ExactSizeIterator for ops_Range<i8> {  }
impl<F: Clone> Clone for FromFn<F> {  }
impl<T: PartialOrd> PartialOrd for RefCell<T> {  }
impl From<Ipv6Addr> for u128 {  }
impl<T> DoubleEndedIterator for result_IntoIter<T> {  }
impl<T> Default for &[T] {  }
impl char { const MIN: char; const MAX: char; const MAX_LEN_UTF8: usize; const MAX_LEN_UTF16: usize; const REPLACEMENT_CHARACTER: char; const UNICODE_VERSION: (u8, u8, u8); fn decode_utf16<I: IntoIterator<Item=u16>>(_: I) -> DecodeUtf16<<I as IntoIterator>::IntoIter>; fn from_u32(_: u32) -> Option<char>; fn from_u32_unchecked(_: u32) -> char; fn from_digit(_: u32, _: u32) -> Option<char>; fn is_digit(self, _: u32) -> bool; fn to_digit(self, _: u32) -> Option<u32>; fn escape_unicode(self) -> EscapeUnicode; fn escape_debug(self) -> EscapeDebug; fn escape_default(self) -> char_EscapeDefault; fn len_utf8(self) -> usize; fn len_utf16(self) -> usize; fn encode_utf8(self, _: &mut [u8]) -> &mut str; fn encode_utf16(self, _: &mut [u16]) -> &mut [u16]; fn is_alphabetic(self) -> bool; fn is_cased(self) -> bool; fn is_lowercase(self) -> bool; fn is_titlecase(self) -> bool; fn is_uppercase(self) -> bool; fn is_numeric(self) -> bool; fn is_alphanumeric(self) -> bool; fn is_whitespace(self) -> bool; fn is_control(self) -> bool; fn is_case_ignorable(self) -> bool; fn to_lowercase(self) -> ToLowercase; fn to_titlecase(self) -> ToTitlecase; fn to_uppercase(self) -> ToUppercase; fn is_ascii(&self) -> bool; fn to_ascii_uppercase(&self) -> char; fn to_ascii_lowercase(&self) -> char; fn eq_ignore_ascii_case(&self, _: &char) -> bool; fn make_ascii_uppercase(&mut self); fn make_ascii_lowercase(&mut self); fn is_ascii_alphabetic(&self) -> bool; fn is_ascii_uppercase(&self) -> bool; fn is_ascii_lowercase(&self) -> bool; fn is_ascii_alphanumeric(&self) -> bool; fn is_ascii_digit(&self) -> bool; fn is_ascii_hexdigit(&self) -> bool; fn is_ascii_punctuation(&self) -> bool; fn is_ascii_graphic(&self) -> bool; fn is_ascii_whitespace(&self) -> bool; fn is_ascii_control(&self) -> bool; }
impl Ord for i8 {  }
impl BitOr<&Ipv4Addr> for &Ipv4Addr { type Output = Ipv4Addr; }
impl Neg for NonZero<i8> { type Output = NonZero<i8>; }
impl<T> Bound<T> { fn as_ref(&self) -> Bound<&T>; fn map<U, F: FnOnce(T) -> U>(self, _: F) -> Bound<U>; }
impl<I> ExactSizeIterator for Fuse<I> where I: ExactSizeIterator {  }
impl TryFrom<NonZero<u16>> for NonZero<isize> { type Error = TryFromIntError; }
impl Default for i128 {  }
impl fmt_Display for u32 {  }
impl<P> DoubleEndedIterator for RMatchIndices<P> {  }
impl NonZero<i32> { const BITS: u32; fn leading_zeros(self) -> u32; fn trailing_zeros(self) -> u32; fn isolate_highest_one(self) -> Self; fn isolate_lowest_one(self) -> Self; fn highest_one(self) -> u32; fn lowest_one(self) -> u32; fn count_ones(self) -> NonZero<u32>; const MIN: Self; const MAX: Self; fn abs(self) -> Self; fn checked_abs(self) -> Option<Self>; fn overflowing_abs(self) -> (Self, bool); fn saturating_abs(self) -> Self; fn wrapping_abs(self) -> Self; fn unsigned_abs(self) -> NonZero<u32>; fn is_positive(self) -> bool; fn is_negative(self) -> bool; fn checked_neg(self) -> Option<Self>; fn overflowing_neg(self) -> (Self, bool); fn saturating_neg(self) -> Self; fn wrapping_neg(self) -> Self; fn cast_unsigned(self) -> NonZero<u32>; fn checked_mul(self, _: Self) -> Option<Self>; fn saturating_mul(self, _: Self) -> Self; fn unchecked_mul(self, _: Self) -> Self; fn checked_pow(self, _: u32) -> Option<Self>; fn saturating_pow(self, _: u32) -> Self; fn from_ascii_bytes<T>(_: T) -> Result<Self, ParseIntError> where T: AsRef<[u8]>; fn from_ascii_bytes_radix<T>(_: T, _: u32) -> Result<Self, ParseIntError> where T: AsRef<[u8]>; fn from_str_radix(_: &str, _: u32) -> Result<Self, ParseIntError>; }
impl<I: Iterator, F> Iterator for Inspect<I, F> where F: FnMut(&<I as Iterator>::Item) { type Item = <I as Iterator>::Item; }
impl PartialOrd for Ipv4Addr {  }
impl<E: PartialOrd, D: PartialOrd, C: PartialOrd, B: PartialOrd, A: PartialOrd, Z: PartialOrd, Y: PartialOrd, X: PartialOrd, W: PartialOrd, V: PartialOrd, U: PartialOrd, T: PartialOrd> PartialOrd for (E, D, C, B, A, Z, Y, X, W, V, U, T) {  }
impl<T> DoubleEndedIterator for slice_IterMut<T> {  }
impl<U: Default, T: Default> Default for (U, T) {  }
impl Iterator for EscapeDefault { type Item = u8; }
impl BitOr<&Ipv6Addr> for &Ipv6Addr { type Output = Ipv6Addr; }
impl Neg for &NonZero<i16> { type Output = <NonZero<i16> as Neg>::Output; }
impl<T, E> Result<T, E> { fn is_ok(&self) -> bool; fn is_ok_and<F>(self, _: F) -> bool where F: FnOnce(T) -> bool; fn is_err(&self) -> bool; fn is_err_and<F>(self, _: F) -> bool where F: FnOnce(E) -> bool; fn ok(self) -> Option<T>; fn err(self) -> Option<E>; fn as_ref(&self) -> Result<&T, &E>; fn as_mut(&mut self) -> Result<&mut T, &mut E>; fn map<U, F>(self, _: F) -> Result<U, E> where F: FnOnce(T) -> U; fn map_or<U, F>(self, _: U, _: F) -> U where F: FnOnce(T) -> U; fn map_or_else<U, D, F>(self, _: D, _: F) -> U where D: FnOnce(E) -> U, F: FnOnce(T) -> U; fn map_or_default<U, F>(self, _: F) -> U where F: FnOnce(T) -> U, U: Default; fn map_err<F, O>(self, _: O) -> Result<T, F> where O: FnOnce(E) -> F; fn inspect<F>(self, _: F) -> Self where F: FnOnce(&T); fn inspect_err<F>(self, _: F) -> Self where F: FnOnce(&E); fn as_deref(&self) -> Result<&<T as Deref>::Target, &E> where T: Deref; fn as_deref_mut(&mut self) -> Result<&mut <T as Deref>::Target, &mut E> where T: DerefMut; fn iter(&self) -> result_Iter<T>; fn iter_mut(&mut self) -> result_IterMut<T>; fn expect(self, _: &str) -> T; fn unwrap(self) -> T; fn unwrap_or_default(self) -> T where T: Default; fn expect_err(self, _: &str) -> E; fn unwrap_err(self) -> E; fn into_ok(self) -> T where E: Into<!>; fn into_err(self) -> E where T: Into<!>; fn and<U>(self, _: Result<U, E>) -> Result<U, E>; fn and_then<U, F>(self, _: F) -> Result<U, E> where F: FnOnce(T) -> Result<U, E>; fn or<F>(self, _: Result<T, F>) -> Result<T, F>; fn or_else<F, O>(self, _: O) -> Result<T, F> where O: FnOnce(E) -> Result<T, F>; fn unwrap_or(self, _: T) -> T; fn unwrap_or_else<F>(self, _: F) -> T where F: FnOnce(E) -> T; fn unwrap_unchecked(self) -> T; fn unwrap_err_unchecked(self) -> E; }
impl<P> Clone for RSplitTerminator<P> {  }
impl TryFrom<NonZero<u32>> for NonZero<isize> { type Error = TryFromIntError; }
impl Waker { fn wake(self); fn wake_by_ref(&self); fn will_wake(&self, _: &Waker) -> bool; fn new(_: *const (), _: &RawWakerVTable) -> Self; fn from_raw(_: RawWaker) -> Waker; fn noop() -> &Waker; fn data(&self) -> *const (); fn vtable(&self) -> &RawWakerVTable; }
impl SubAssign for Duration {  }
impl<A, B, C, ExA, ExB, ExC> FromIterator<(A, B, C)> for (ExA, ExB, ExC) where ExA: Default + Extend<A>, ExB: Default + Extend<B>, ExC: Default + Extend<C> {  }
impl<A, B, C, D, E, F, G, H, I, J, K, ExA, ExB, ExC, ExD, ExE, ExF, ExG, ExH, ExI, ExJ, ExK> Extend<(A, B, C, D, E, F, G, H, I, J, K)> for (ExA, ExB, ExC, ExD, ExE, ExF, ExG, ExH, ExI, ExJ, ExK) where ExA: Extend<A>, ExB: Extend<B>, ExC: Extend<C>, ExD: Extend<D>, ExE: Extend<E>, ExF: Extend<F>, ExG: Extend<G>, ExH: Extend<H>, ExI: Extend<I>, ExJ: Extend<J>, ExK: Extend<K> {  }
impl Saturating<i32> { const MIN: Self; const MAX: Self; const BITS: u32; fn count_ones(self) -> u32; fn count_zeros(self) -> u32; fn trailing_zeros(self) -> u32; fn rotate_left(self, _: u32) -> Self; fn rotate_right(self, _: u32) -> Self; fn swap_bytes(self) -> Self; fn reverse_bits(self) -> Self; fn from_be(_: Self) -> Self; fn from_le(_: Self) -> Self; fn to_be(self) -> Self; fn to_le(self) -> Self; fn pow(self, _: u32) -> Self; }
impl<T> From<T> for Poll<T> {  }
impl fmt_Display for u128 {  }
impl DoubleEndedIterator for SplitAsciiWhitespace {  }
impl Ord for Alignment {  }
impl<T: fmt_Display> fmt_Display for Wrapping<T> {  }
impl<T: Clone> Clone for ManuallyDrop<T> {  }
impl FromStr for NonZero<u32> { type Err = ParseIntError; }
impl Clone for IpAddr {  }
impl Formatter { fn pad_integral(&mut self, _: bool, _: &str, _: &str) -> fmt_Result; fn pad(&mut self, _: &str) -> fmt_Result; fn write_str(&mut self, _: &str) -> fmt_Result; fn write_fmt(&mut self, _: Arguments) -> fmt_Result; fn flags(&self) -> u32; fn fill(&self) -> char; fn align(&self) -> Option<fmt_Alignment>; fn width(&self) -> Option<usize>; fn precision(&self) -> Option<usize>; fn sign_plus(&self) -> bool; fn sign_minus(&self) -> bool; fn alternate(&self) -> bool; fn sign_aware_zero_pad(&self) -> bool; fn debug_struct(&mut self, _: &str) -> DebugStruct; fn debug_tuple(&mut self, _: &str) -> DebugTuple; fn debug_list(&mut self) -> DebugList; fn debug_set(&mut self) -> DebugSet; fn debug_map(&mut self) -> DebugMap; }
impl PartialOrd for SocketAddr {  }
impl Atomic<i8> { fn new(_: i8) -> Self; fn from_ptr(_: *mut i8) -> &AtomicI8; fn get_mut(&mut self) -> &mut i8; fn from_mut(_: &mut i8) -> &mut Self; fn get_mut_slice(_: &mut [Self]) -> &mut [i8]; fn from_mut_slice(_: &mut [i8]) -> &mut [Self]; fn into_inner(self) -> i8; fn load(&self, _: Ordering) -> i8; fn store(&self, _: i8, _: Ordering); fn swap(&self, _: i8, _: Ordering) -> i8; fn compare_and_swap(&self, _: i8, _: i8, _: Ordering) -> i8; fn compare_exchange(&self, _: i8, _: i8, _: Ordering, _: Ordering) -> Result<i8, i8>; fn compare_exchange_weak(&self, _: i8, _: i8, _: Ordering, _: Ordering) -> Result<i8, i8>; fn fetch_add(&self, _: i8, _: Ordering) -> i8; fn fetch_sub(&self, _: i8, _: Ordering) -> i8; fn fetch_and(&self, _: i8, _: Ordering) -> i8; fn fetch_nand(&self, _: i8, _: Ordering) -> i8; fn fetch_or(&self, _: i8, _: Ordering) -> i8; fn fetch_xor(&self, _: i8, _: Ordering) -> i8; fn fetch_update<F>(&self, _: Ordering, _: Ordering, _: F) -> Result<i8, i8> where F: FnMut(i8) -> Option<i8>; fn try_update(&self, _: Ordering, _: Ordering, _: impl FnMut(i8) -> Option<i8>) -> Result<i8, i8>; fn update(&self, _: Ordering, _: Ordering, _: impl FnMut(i8) -> i8) -> i8; fn fetch_max(&self, _: i8, _: Ordering) -> i8; fn fetch_min(&self, _: i8, _: Ordering) -> i8; fn as_ptr(&self) -> *mut i8; }
impl i8 { fn from_str_radix(_: &str, _: u32) -> Result<i8, ParseIntError>; fn from_ascii_bytes<T>(_: T) -> Result<i8, ParseIntError> where T: AsRef<[u8]>; fn from_ascii_bytes_radix<T>(_: T, _: u32) -> Result<i8, ParseIntError> where T: AsRef<[u8]>; }
impl fmt_Display for AddrParseError {  }
impl<T, P> DoubleEndedIterator for RSplitMut<T, P> where P: FnMut(&T) -> bool {  }
impl<A: Default, Z: Default, Y: Default, X: Default, W: Default, V: Default, U: Default, T: Default> Default for (A, Z, Y, X, W, V, U, T) {  }
impl Error for GetDisjointMutError {  }
impl fmt_Display for PanicMessage {  }
impl<A> Ord for &mut A where A: Ord {  }
impl SliceIndex<str> for range_RangeInclusive<usize> { type Output = str; }
impl FromStr for NonZero<i64> { type Err = ParseIntError; }
impl TryFrom<NonZero<u64>> for NonZero<i64> { type Error = TryFromIntError; }
impl Error for ParseFloatError {  }
impl ExactSizeIterator for EscapeDebug {  }
impl<A, B, C, D, E, F, G, H, I, ExA, ExB, ExC, ExD, ExE, ExF, ExG, ExH, ExI> FromIterator<(A, B, C, D, E, F, G, H, I)> for (ExA, ExB, ExC, ExD, ExE, ExF, ExG, ExH, ExI) where ExA: Default + Extend<A>, ExB: Default + Extend<B>, ExC: Default + Extend<C>, ExD: Default + Extend<D>, ExE: Default + Extend<E>, ExF: Default + Extend<F>, ExG: Default + Extend<G>, ExH: Default + Extend<H>, ExI: Default + Extend<I> {  }
impl<T> Default for PhantomData<T> {  }
impl<T> From<(T, T, T)> for [T; 3] {  }
impl<T> RangeBounds<T> for ops_Range<&T> {  }
impl fmt_Display for str {  }
impl<T> Clone for PhantomData<T> {  }
impl Ord for bool {  }
impl<T> SliceIndex<[T]> for range_Range<usize> { type Output = [T]; }
impl<P> Iterator for str_RSplitN<P> { type Item = &str; }
impl<T, P> Clone for RSplit<T, P> where P: Clone + FnMut(&T) -> bool {  }
impl Extend<()> for () {  }
impl<T> From<range_Range<T>> for ops_Range<T> {  }
impl<T> DoubleEndedIterator for ChunksExact<T> {  }
impl Clone for u128 {  }
impl Clone for ParseCharError {  }
impl usize { fn from_str_radix(_: &str, _: u32) -> Result<usize, ParseIntError>; fn from_ascii_bytes<T>(_: T) -> Result<usize, ParseIntError> where T: AsRef<[u8]>; fn from_ascii_bytes_radix<T>(_: T, _: u32) -> Result<usize, ParseIntError> where T: AsRef<[u8]>; }
impl<T, const N: usize> AsMut<[MaybeUninit<T>]> for MaybeUninit<[T; N]> {  }
impl ExactSizeIterator for RangeInclusive<u16> {  }
impl<const N: usize> Write for Cursor<[u8; N]> {  }
impl Neg for NonZero<i128> { type Output = NonZero<i128>; }
impl Clone for fmt_Alignment {  }
impl<P> Clone for Matches<P> {  }
impl BitOrAssign<&Ipv6Addr> for Ipv6Addr {  }
impl TryFrom<NonZero<u128>> for NonZero<i32> { type Error = TryFromIntError; }
impl FromIterator<()> for () {  }
impl u64 { fn from_str_radix(_: &str, _: u32) -> Result<u64, ParseIntError>; fn from_ascii_bytes<T>(_: T) -> Result<u64, ParseIntError> where T: AsRef<[u8]>; fn from_ascii_bytes_radix<T>(_: T, _: u32) -> Result<u64, ParseIntError> where T: AsRef<[u8]>; }
impl<T> Default for [T; 31] where T: Default {  }
impl<I> ExactSizeIterator for StepBy<I> where I: ExactSizeIterator {  }
impl<T> From<(T, T, T, T, T, T)> for [T; 6] {  }
impl fmt_Display for str_EscapeDebug {  }
impl<T> BorrowMut<T> for &mut T {  }
impl ExactSizeIterator for RangeIter<u8> {  }
impl Clone for SocketAddrV4 {  }
impl<P> Iterator for RMatches<P> { type Item = &str; }
impl<T, const N: usize> Clone for ArrayWindows<T, N> {  }
impl<A: Clone> DoubleEndedIterator for RepeatN<A> {  }
impl<T> From<RangeToInclusive<T>> for range_RangeToInclusive<T> {  }
impl<T> DoubleEndedIterator for RChunksMut<T> {  }
impl Clone for i128 {  }
impl Clone for DecodeUtf16Error {  }
impl<T: Ord, const N: usize> Ord for [T; N] {  }
impl Neg for &NonZero<isize> { type Output = <NonZero<isize> as Neg>::Output; }
impl<B, I: Iterator, F> Iterator for Map<I, F> where F: FnMut(<I as Iterator>::Item) -> B { type Item = B; }
impl Error for TryFromIntError {  }
impl Clone for SplitWhitespace {  }
impl TryFrom<NonZero<usize>> for NonZero<i8> { type Error = TryFromIntError; }
impl<T> Default for [T; 25] where T: Default {  }
impl<T> From<(T, T, T, T, T, T, T, T, T)> for [T; 9] {  }
impl fmt_Display for LayoutError {  }
impl<T> ExactSizeIterator for slice_Iter<T> {  }
impl<A> Clone for option_Iter<A> {  }
impl Clone for GetDisjointMutError {  }
impl<T> Deref for &mut T { type Target = T; }
impl FromStr for i16 { type Err = ParseIntError; }
impl<I> DoubleEndedIterator for Rev<I> where I: DoubleEndedIterator {  }
impl FromStr for SocketAddr { type Err = AddrParseError; }
impl DoubleEndedIterator for Chars {  }
impl<T: Ord> Ord for Saturating<T> {  }
impl Clone for char {  }
impl BitAnd<&Ipv4Addr> for &Ipv4Addr { type Output = Ipv4Addr; }
impl<T> *const [T] { fn len(self) -> usize; fn is_empty(self) -> bool; fn as_array<const N: usize>(self) -> Option<*const [T; N]>; }
impl Clone for ToUppercase {  }
impl Ord for CStr {  }
impl<T> BitOrAssign for NonZero<T> where Self: BitOr<Output=Self> {  }
impl Clone for SipHasher {  }
impl Clone for str_EscapeDebug {  }
impl TryFrom<NonZero<usize>> for NonZero<i128> { type Error = TryFromIntError; }
impl<T> IntoIterator for &Option<T> { type Item = &T; type IntoIter = option_Iter<T>; }
impl Atomic<u128> { fn from_ptr(_: *mut u128) -> &Hidden; fn from_mut(_: &mut u128) -> &mut Self; fn get_mut_slice(_: &mut [Self]) -> &mut [u128]; fn from_mut_slice(_: &mut [u128]) -> &mut [Self]; fn fetch_update<F>(&self, _: Ordering, _: Ordering, _: F) -> Result<u128, u128> where F: FnMut(u128) -> Option<u128>; fn try_update(&self, _: Ordering, _: Ordering, _: impl FnMut(u128) -> Option<u128>) -> Result<u128, u128>; fn update(&self, _: Ordering, _: Ordering, _: impl FnMut(u128) -> u128) -> u128; fn fetch_max(&self, _: u128, _: Ordering) -> u128; fn fetch_min(&self, _: u128, _: Ordering) -> u128; fn as_ptr(&self) -> *mut u128; }
impl<T> Default for [T; 19] where T: Default {  }
impl Wrapping<u16> { fn reverse_bits(self) -> Self; }
impl From<u32> for Ipv4Addr {  }
impl Not for Ipv4Addr { type Output = Ipv4Addr; }
impl<T> From<(T, T, T, T, T, T, T, T, T, T, T, T)> for [T; 12] {  }
impl<T, const N: usize> ExactSizeIterator for ArrayWindows<T, N> {  }
impl DebugList { fn entry(&mut self, _: &(dyn Debug)) -> &mut Self; fn entry_with(&mut self, _: impl FnOnce(&mut Formatter) -> fmt_Result) -> &mut Self; fn entries<D, I>(&mut self, _: I) -> &mut Self where I: IntoIterator<Item=D>; fn finish_non_exhaustive(&mut self) -> fmt_Result; fn finish(&mut self) -> fmt_Result; }
impl<T> NumBuffer<T> { fn new() -> Self; }
impl<Idx> RangeInclusive<Idx> { fn new(_: Idx, _: Idx) -> Self; fn start(&self) -> &Idx; fn end(&self) -> &Idx; fn into_inner(self) -> (Idx, Idx); }
impl TryFrom<u8> for NonZero<u8> { type Error = TryFromIntError; }
impl Clone for CharIndices {  }
impl DecodeUtf16Error { fn unpaired_surrogate(&self) -> u16; }
impl FromStr for i128 { type Err = ParseIntError; }
impl ExactSizeIterator for char_EscapeDefault {  }
impl<T> slice_Iter<T> { fn as_slice(&self) -> &[T]; }
impl From<i64> for AtomicI64 {  }
impl ExactSizeIterator for ops_Range<u32> {  }
impl BitAnd<&Ipv6Addr> for &Ipv6Addr { type Output = Ipv6Addr; }
impl<T, P> Iterator for slice_Split<T, P> where P: FnMut(&T) -> bool { type Item = &[T]; }
impl Ord for SocketAddr {  }
impl<T> SliceIndex<[T]> for RangeInclusive<usize> { type Output = [T]; }
impl<Idx: PartialOrd<Idx>> range_RangeToInclusive<Idx> { fn contains<U>(&self, _: &U) -> bool where Idx: PartialOrd<U>, U: PartialOrd<Idx>; }
impl From<NonZero<u8>> for NonZero<u64> {  }
impl TryFrom<NonZero<i8>> for NonZero<u32> { type Error = TryFromIntError; }
impl<T> AsRef<[T]> for [T] {  }
impl<A> IntoIterator for range_RangeInclusive<A> { type Item = A; type IntoIter = RangeInclusiveIter<A>; }
impl<T> Default for [T; 13] where T: Default {  }
impl From<[u8; 16]> for Ipv6Addr {  }
impl Ord for i16 {  }
impl PartialOrd for () {  }
impl PartialOrd for ! {  }
impl TryFrom<u128> for NonZero<u128> { type Error = TryFromIntError; }
impl FromStr for u16 { type Err = ParseIntError; }
impl<Idx: Default> Default for range_Range<Idx> {  }
impl From<isize> for AtomicIsize {  }
impl<T> Option<Option<T>> { fn flatten(self) -> Option<T>; }
impl<T> RangeBounds<T> for RangeTo<T> {  }
impl Clone for FromBytesUntilNulError {  }
impl<T, P> Iterator for SplitInclusiveMut<T, P> where P: FnMut(&T) -> bool { type Item = &mut [T]; }
impl<T: Ord, E: Ord> Ord for Result<T, E> {  }
impl Iterator for str_Bytes { type Item = u8; }
impl From<NonZero<u16>> for NonZero<usize> {  }
impl TryFrom<NonZero<i16>> for NonZero<u8> { type Error = TryFromIntError; }
impl<T, E> IntoIterator for &Result<T, E> { type Item = &T; type IntoIter = result_Iter<T>; }
impl<T> Default for [T; 7] where T: Default {  }
impl From<SocketAddrV6> for SocketAddr {  }
impl Error for BorrowError {  }
impl ExactSizeIterator for EscapeDefault {  }
impl<T> RangeBounds<T> for RangeInclusive<T> {  }
impl<T, const N: usize> [T; N] { fn map<F, U>(self, _: F) -> [U; N] where F: FnMut(T) -> U; fn as_slice(&self) -> &[T]; fn as_mut_slice(&mut self) -> &mut [T]; fn each_ref(&self) -> [&T; N]; fn each_mut(&mut self) -> [&mut T; N]; }
impl<T, E> Clone for Result<T, E> where T: Clone, E: Clone {  }
impl Iterator for Utf8Chunks { type Item = Utf8Chunk; }
impl TryFrom<i32> for NonZero<i32> { type Error = TryFromIntError; }
impl u16 { fn from_str_radix(_: &str, _: u32) -> Result<u16, ParseIntError>; fn from_ascii_bytes<T>(_: T) -> Result<u16, ParseIntError> where T: AsRef<[u8]>; fn from_ascii_bytes_radix<T>(_: T, _: u32) -> Result<u16, ParseIntError> where T: AsRef<[u8]>; }
impl<T> Clone for Pending<T> {  }
impl<T> DerefMut for RefMut<T> {  }
impl FromStr for u128 { type Err = ParseIntError; }
impl fmt_Display for SocketAddrV4 {  }
impl<A, B, C, D, E, F, G, H, I, J, K, L, ExA, ExB, ExC, ExD, ExE, ExF, ExG, ExH, ExI, ExJ, ExK, ExL> Extend<(A, B, C, D, E, F, G, H, I, J, K, L)> for (ExA, ExB, ExC, ExD, ExE, ExF, ExG, ExH, ExI, ExJ, ExK, ExL) where ExA: Extend<A>, ExB: Extend<B>, ExC: Extend<C>, ExD: Extend<D>, ExE: Extend<E>, ExF: Extend<F>, ExG: Extend<G>, ExH: Extend<H>, ExI: Extend<I>, ExJ: Extend<J>, ExK: Extend<K>, ExL: Extend<L> {  }
impl Default for AtomicU16 {  }
impl<T> Clone for Cursor<T> where T: Clone {  }
impl From<NonZero<i8>> for NonZero<i64> {  }
impl<T: fmt_Display> fmt_Display for Ref<T> {  }
impl TryFrom<NonZero<i16>> for NonZero<u128> { type Error = TryFromIntError; }
impl<T> AsRef<[T]> for slice_Iter<T> {  }
impl<F, Args> Fn<Args> for SyncView<F> where F: Fn<Args> {  }
impl<T> IntoIterator for &mut [T] { type Item = &mut T; type IntoIter = slice_IterMut<T>; }
impl<T> Default for [T; 1] where T: Default {  }
impl Error for FromBytesWithNulError {  }
impl usize { const MIN: Self; const MAX: Self; const BITS: u32; fn count_ones(self) -> u32; fn count_zeros(self) -> u32; fn leading_zeros(self) -> u32; fn trailing_zeros(self) -> u32; fn leading_ones(self) -> u32; fn trailing_ones(self) -> u32; fn bit_width(self) -> u32; fn isolate_highest_one(self) -> Self; fn isolate_lowest_one(self) -> Self; fn highest_one(self) -> Option<u32>; fn lowest_one(self) -> Option<u32>; fn cast_signed(self) -> isize; fn rotate_left(self, _: u32) -> Self; fn rotate_right(self, _: u32) -> Self; fn funnel_shl(self, _: Self, _: u32) -> Self; fn funnel_shr(self, _: Self, _: u32) -> Self; fn unchecked_funnel_shl(self, _: Self, _: u32) -> Self; fn unchecked_funnel_shr(self, _: Self, _: u32) -> Self; fn swap_bytes(self) -> Self; fn reverse_bits(self) -> Self; fn from_be(_: Self) -> Self; fn from_le(_: Self) -> Self; fn to_be(self) -> Self; fn to_le(self) -> Self; fn checked_add(self, _: Self) -> Option<Self>; fn strict_add(self, _: Self) -> Self; fn unchecked_add(self, _: Self) -> Self; fn checked_add_signed(self, _: isize) -> Option<Self>; fn strict_add_signed(self, _: isize) -> Self; fn checked_sub(self, _: Self) -> Option<Self>; fn strict_sub(self, _: Self) -> Self; fn unchecked_sub(self, _: Self) -> Self; fn checked_sub_signed(self, _: isize) -> Option<Self>; fn strict_sub_signed(self, _: isize) -> Self; fn checked_signed_diff(self, _: Self) -> Option<isize>; fn checked_mul(self, _: Self) -> Option<Self>; fn strict_mul(self, _: Self) -> Self; fn unchecked_mul(self, _: Self) -> Self; fn checked_div(self, _: Self) -> Option<Self>; fn strict_div(self, _: Self) -> Self; fn checked_div_euclid(self, _: Self) -> Option<Self>; fn strict_div_euclid(self, _: Self) -> Self; fn checked_rem(self, _: Self) -> Option<Self>; fn strict_rem(self, _: Self) -> Self; fn checked_rem_euclid(self, _: Self) -> Option<Self>; fn strict_rem_euclid(self, _: Self) -> Self; fn ilog(self, _: Self) -> u32; fn ilog2(self) -> u32; fn ilog10(self) -> u32; fn checked_ilog(self, _: Self) -> Option<u32>; fn checked_ilog2(self) -> Option<u32>; fn checked_ilog10(self) -> Option<u32>; fn checked_neg(self) -> Option<Self>; fn strict_neg(self) -> Self; fn checked_shl(self, _: u32) -> Option<Self>; fn strict_shl(self, _: u32) -> Self; fn unchecked_shl(self, _: u32) -> Self; fn unbounded_shl(self, _: u32) -> usize; fn checked_shr(self, _: u32) -> Option<Self>; fn strict_shr(self, _: u32) -> Self; fn unchecked_shr(self, _: u32) -> Self; fn unbounded_shr(self, _: u32) -> usize; fn checked_pow(self, _: u32) -> Option<Self>; fn strict_pow(self, _: u32) -> Self; fn saturating_add(self, _: Self) -> Self; fn saturating_add_signed(self, _: isize) -> Self; fn saturating_sub(self, _: Self) -> Self; fn saturating_sub_signed(self, _: isize) -> Self; fn saturating_mul(self, _: Self) -> Self; fn saturating_div(self, _: Self) -> Self; fn saturating_pow(self, _: u32) -> Self; fn wrapping_add(self, _: Self) -> Self; fn wrapping_add_signed(self, _: isize) -> Self; fn wrapping_sub(self, _: Self) -> Self; fn wrapping_sub_signed(self, _: isize) -> Self; fn wrapping_mul(self, _: Self) -> Self; fn wrapping_div(self, _: Self) -> Self; fn wrapping_div_euclid(self, _: Self) -> Self; fn wrapping_rem(self, _: Self) -> Self; fn wrapping_rem_euclid(self, _: Self) -> Self; fn wrapping_neg(self) -> Self; fn wrapping_shl(self, _: u32) -> Self; fn wrapping_shr(self, _: u32) -> Self; fn wrapping_pow(self, _: u32) -> Self; fn overflowing_add(self, _: Self) -> (Self, bool); fn carrying_add(self, _: Self, _: bool) -> (Self, bool); fn overflowing_add_signed(self, _: isize) -> (Self, bool); fn overflowing_sub(self, _: Self) -> (Self, bool); fn borrowing_sub(self, _: Self, _: bool) -> (Self, bool); fn overflowing_sub_signed(self, _: isize) -> (Self, bool); fn abs_diff(self, _: Self) -> Self; fn overflowing_mul(self, _: Self) -> (Self, bool); fn carrying_mul(self, _: Self, _: Self) -> (Self, Self); fn carrying_mul_add(self, _: Self, _: Self, _: Self) -> (Self, Self); fn overflowing_div(self, _: Self) -> (Self, bool); fn overflowing_div_euclid(self, _: Self) -> (Self, bool); fn overflowing_rem(self, _: Self) -> (Self, bool); fn overflowing_rem_euclid(self, _: Self) -> (Self, bool); fn overflowing_neg(self) -> (Self, bool); fn overflowing_shl(self, _: u32) -> (Self, bool); fn overflowing_shr(self, _: u32) -> (Self, bool); fn overflowing_pow(self, _: u32) -> (Self, bool); fn pow(self, _: u32) -> Self; fn isqrt(self) -> Self; fn div_euclid(self, _: Self) -> Self; fn rem_euclid(self, _: Self) -> Self; fn div_ceil(self, _: Self) -> Self; fn next_multiple_of(self, _: Self) -> Self; fn checked_next_multiple_of(self, _: Self) -> Option<Self>; fn is_multiple_of(self, _: Self) -> bool; fn is_power_of_two(self) -> bool; fn next_power_of_two(self) -> Self; fn checked_next_power_of_two(self) -> Option<Self>; fn to_be_bytes(self) -> [u8; 8]; fn to_le_bytes(self) -> [u8; 8]; fn to_ne_bytes(self) -> [u8; 8]; fn from_be_bytes(_: [u8; 8]) -> Self; fn from_le_bytes(_: [u8; 8]) -> Self; fn from_ne_bytes(_: [u8; 8]) -> Self; fn min_value() -> Self; fn max_value() -> Self; fn midpoint(self, _: usize) -> usize; }
impl Write for Cursor<&mut [u8]> {  }
impl PartialOrd for f32 {  }
impl<Idx: PartialOrd<Idx>> range_RangeFrom<Idx> { fn contains<U>(&self, _: &U) -> bool where Idx: PartialOrd<U>, U: PartialOrd<Idx>; }
impl TryFrom<NonZero<u16>> for NonZero<u8> { type Error = TryFromIntError; }
impl Clone for RawWakerVTable {  }
impl<T, const N: usize> ExactSizeIterator for array_IntoIter<T, N> {  }
impl<T, const N: usize> Borrow<[T]> for [T; N] {  }
impl<B: Clone, C: Clone> Clone for ControlFlow<B, C> {  }
impl Ord for char {  }
impl Clone for IoSlice {  }
impl<W: Ord, V: Ord, U: Ord, T: Ord> Ord for (W, V, U, T) {  }
impl From<NonZero<i16>> for NonZero<isize> {  }
impl BitAndAssign for Ipv4Addr {  }
impl TryFrom<NonZero<i32>> for NonZero<u32> { type Error = TryFromIntError; }
impl fmt_Display for ToTitlecase {  }
impl<T, ExtendT> Extend<(T,)> for (ExtendT,) where ExtendT: Extend<T> {  }
impl<T: Default> Default for Cell<T> {  }
impl Wrapping<u128> { fn reverse_bits(self) -> Self; }
impl<T: Default> Default for Reverse<T> {  }
impl usize { fn format_into(self, _: &mut NumBuffer<Self>) -> &str; }
impl TryFrom<NonZero<u64>> for NonZero<u8> { type Error = TryFromIntError; }
impl<T, const N: usize> TryFrom<[T; N]> for [NonZero<T>; N] { type Error = TryFromIntError; }
impl Clone for Layout {  }
impl u64 { fn format_into(self, _: &mut NumBuffer<Self>) -> &str; }
impl fmt_Display for FromBytesWithNulError {  }
impl ExactSizeIterator for RangeInclusiveIter<u8> {  }
impl<Idx: Clone> Clone for ops_Range<Idx> {  }
impl<C: Ord, B: Ord, A: Ord, Z: Ord, Y: Ord, X: Ord, W: Ord, V: Ord, U: Ord, T: Ord> Ord for (C, B, A, Z, Y, X, W, V, U, T) {  }
impl Iterator for str_Lines { type Item = &str; }
impl From<NonZero<u8>> for NonZero<i64> {  }
impl Clone for IntErrorKind {  }
impl Seek for Empty {  }
impl Atomic<u8> { fn new(_: u8) -> Self; fn from_ptr(_: *mut u8) -> &AtomicU8; fn get_mut(&mut self) -> &mut u8; fn from_mut(_: &mut u8) -> &mut Self; fn get_mut_slice(_: &mut [Self]) -> &mut [u8]; fn from_mut_slice(_: &mut [u8]) -> &mut [Self]; fn into_inner(self) -> u8; fn load(&self, _: Ordering) -> u8; fn store(&self, _: u8, _: Ordering); fn swap(&self, _: u8, _: Ordering) -> u8; fn compare_and_swap(&self, _: u8, _: u8, _: Ordering) -> u8; fn compare_exchange(&self, _: u8, _: u8, _: Ordering, _: Ordering) -> Result<u8, u8>; fn compare_exchange_weak(&self, _: u8, _: u8, _: Ordering, _: Ordering) -> Result<u8, u8>; fn fetch_add(&self, _: u8, _: Ordering) -> u8; fn fetch_sub(&self, _: u8, _: Ordering) -> u8; fn fetch_and(&self, _: u8, _: Ordering) -> u8; fn fetch_nand(&self, _: u8, _: Ordering) -> u8; fn fetch_or(&self, _: u8, _: Ordering) -> u8; fn fetch_xor(&self, _: u8, _: Ordering) -> u8; fn fetch_update<F>(&self, _: Ordering, _: Ordering, _: F) -> Result<u8, u8> where F: FnMut(u8) -> Option<u8>; fn try_update(&self, _: Ordering, _: Ordering, _: impl FnMut(u8) -> Option<u8>) -> Result<u8, u8>; fn update(&self, _: Ordering, _: Ordering, _: impl FnMut(u8) -> u8) -> u8; fn fetch_max(&self, _: u8, _: Ordering) -> u8; fn fetch_min(&self, _: u8, _: Ordering) -> u8; fn as_ptr(&self) -> *mut u8; }
impl TryFrom<NonZero<i64>> for NonZero<u8> { type Error = TryFromIntError; }
impl FromStr for isize { type Err = ParseIntError; }
impl<I> Iterator for Rev<I> where I: DoubleEndedIterator { type Item = <I as Iterator>::Item; }
impl<T, const N: usize> AsMut<[T]> for [T; N] {  }
impl Default for char {  }
impl Default for Empty {  }
impl<F, Args> AsyncFnOnce<Args> for SyncView<F> where F: AsyncFnOnce<Args> { type CallOnceFuture = <F as AsyncFnOnce<Args>>::CallOnceFuture; type Output = <F as AsyncFnOnce<Args>>::Output; }
impl Alignment { const MIN: Self; fn of<T>() -> Self; fn of_val<T>(_: &T) -> Self; fn of_val_raw<T>(_: *const T) -> Self; fn new(_: usize) -> Option<Self>; fn new_unchecked(_: usize) -> Self; fn as_usize(self) -> usize; fn as_nonzero_usize(self) -> NonZero<usize>; }
impl<T> SliceIndex<[T]> for RangeFrom<usize> { type Output = [T]; }
impl<T, P> Iterator for ChunkBy<T, P> where P: FnMut(&T, &T) -> bool { type Item = &[T]; }
impl PartialOrd for char {  }
impl From<Alignment> for NonZero<usize> {  }
impl TryFrom<NonZero<u128>> for NonZero<u8> { type Error = TryFromIntError; }
impl Default for SipHasher {  }
impl<T: Clone> ExactSizeIterator for iter_Take<iter_Repeat<T>> {  }
impl<T> ExactSizeIterator for Chunks<T> {  }
impl<I: DoubleEndedIterator, P> DoubleEndedIterator for Filter<I, P> where P: FnMut(&<I as Iterator>::Item) -> bool {  }
impl<Idx: Clone> Clone for RangeToInclusive<Idx> {  }
impl<I: Clone> Clone for Cycle<I> {  }
impl From<NonZero<u32>> for NonZero<i64> {  }
impl f64 { const RADIX: u32; const BITS: u32; const MANTISSA_DIGITS: u32; const DIGITS: u32; const EPSILON: Self; const MIN: Self; const MIN_POSITIVE: Self; const MAX: Self; const MIN_EXP: i32; const MAX_EXP: i32; const MIN_10_EXP: i32; const MAX_10_EXP: i32; const NAN: Self; const INFINITY: Self; const NEG_INFINITY: Self; fn is_nan(self) -> bool; fn is_infinite(self) -> bool; fn is_finite(self) -> bool; fn is_subnormal(self) -> bool; fn is_normal(self) -> bool; fn classify(self) -> FpCategory; fn is_sign_positive(self) -> bool; fn is_sign_negative(self) -> bool; fn next_up(self) -> Self; fn next_down(self) -> Self; fn recip(self) -> f64; fn to_degrees(self) -> f64; fn to_radians(self) -> f64; fn max(self, _: f64) -> f64; fn min(self, _: f64) -> f64; fn midpoint(self, _: f64) -> f64; fn to_int_unchecked<Int>(self) -> Int; fn to_bits(self) -> u64; fn from_bits(_: u64) -> Self; fn to_be_bytes(self) -> [u8; 8]; fn to_le_bytes(self) -> [u8; 8]; fn to_ne_bytes(self) -> [u8; 8]; fn from_be_bytes(_: [u8; 8]) -> Self; fn from_le_bytes(_: [u8; 8]) -> Self; fn from_ne_bytes(_: [u8; 8]) -> Self; fn total_cmp(&self, _: &Self) -> cmp_Ordering; fn clamp(self, _: f64, _: f64) -> f64; fn abs(self) -> f64; fn signum(self) -> f64; fn copysign(self, _: f64) -> f64; fn algebraic_add(self, _: f64) -> f64; fn algebraic_sub(self, _: f64) -> f64; fn algebraic_mul(self, _: f64) -> f64; fn algebraic_div(self, _: f64) -> f64; fn algebraic_rem(self, _: f64) -> f64; }
impl TryFrom<NonZero<i64>> for NonZero<u128> { type Error = TryFromIntError; }
impl Default for u64 {  }
impl<I> Default for Flatten<I> where I: Default + Iterator<Item: IntoIterator> {  }
impl From<u16> for AtomicU16 {  }
impl<T> SliceIndex<[T]> for RangeFull { type Output = [T]; }
impl fmt_Display for f32 {  }
impl<T: Default> Default for Saturating<T> {  }
impl i32 { fn format_into(self, _: &mut NumBuffer<Self>) -> &str; }
impl ExactSizeIterator for ops_Range<u16> {  }
impl<I> Iterator for Enumerate<I> where I: Iterator { type Item = (usize, <I as Iterator>::Item); }
impl<T> ManuallyDrop<T> { fn drop(_: &mut ManuallyDrop<T>); }
impl FromStr for NonZero<u8> { type Err = ParseIntError; }
impl Iterator for Chars { type Item = char; }
impl TryFrom<NonZero<u128>> for NonZero<usize> { type Error = TryFromIntError; }
impl Write for &Empty {  }
impl<T> From<&T> for NonNull<T> {  }
impl<T> DoubleEndedIterator for result_IterMut<T> {  }
impl<T> Default for slice_IterMut<T> {  }
impl<T> MaybeUninit<T> { fn new(_: T) -> MaybeUninit<T>; fn uninit() -> MaybeUninit<T>; fn zeroed() -> MaybeUninit<T>; fn write(&mut self, _: T) -> &mut T; fn as_ptr(&self) -> *const T; fn as_mut_ptr(&mut self) -> *mut T; fn assume_init(self) -> T; fn assume_init_read(&self) -> T; fn assume_init_drop(&mut self); fn assume_init_ref(&self) -> &T; fn assume_init_mut(&mut self) -> &mut T; }
impl<I: Clone, U, F: Clone> Clone for FlatMap<I, U, F> where U: Clone + IntoIterator<IntoIter: Clone> {  }
impl<A: Clone> Clone for RangeInclusiveIter<A> {  }
impl<T> RefCell<T> { fn new(_: T) -> RefCell<T>; fn into_inner(self) -> T; fn replace(&self, _: T) -> T; fn replace_with<F: FnOnce(&mut T) -> T>(&self, _: F) -> T; fn swap(&self, _: &Self); }
impl<A, F: FnMut() -> A> Iterator for RepeatWith<F> { type Item = A; }
impl Deref for IoSliceMut { type Target = [u8]; }
impl TryFrom<NonZero<i128>> for NonZero<u32> { type Error = TryFromIntError; }
impl Default for i64 {  }
impl<T, const N: usize> array_IntoIter<T, N> { fn new(_: [T; N]) -> Self; fn as_slice(&self) -> &[T]; fn as_mut_slice(&mut self) -> &mut [T]; }
impl NonZero<u32> { const BITS: u32; fn leading_zeros(self) -> u32; fn trailing_zeros(self) -> u32; fn isolate_highest_one(self) -> Self; fn isolate_lowest_one(self) -> Self; fn highest_one(self) -> u32; fn lowest_one(self) -> u32; fn count_ones(self) -> NonZero<u32>; const MIN: Self; const MAX: Self; fn checked_add(self, _: u32) -> Option<Self>; fn saturating_add(self, _: u32) -> Self; fn unchecked_add(self, _: u32) -> Self; fn div_ceil(self, _: Self) -> Self; fn checked_next_power_of_two(self) -> Option<Self>; fn ilog2(self) -> u32; fn ilog10(self) -> u32; fn midpoint(self, _: Self) -> Self; fn is_power_of_two(self) -> bool; fn isqrt(self) -> Self; fn cast_signed(self) -> NonZero<i32>; fn bit_width(self) -> NonZero<u32>; fn checked_mul(self, _: Self) -> Option<Self>; fn saturating_mul(self, _: Self) -> Self; fn unchecked_mul(self, _: Self) -> Self; fn checked_pow(self, _: u32) -> Option<Self>; fn saturating_pow(self, _: u32) -> Self; fn from_ascii_bytes<T>(_: T) -> Result<Self, ParseIntError> where T: AsRef<[u8]>; fn from_ascii_bytes_radix<T>(_: T, _: u32) -> Result<Self, ParseIntError> where T: AsRef<[u8]>; fn from_str_radix(_: &str, _: u32) -> Result<Self, ParseIntError>; }
impl<T> Option<&T> { fn copied(self) -> Option<T>; fn cloned(self) -> Option<T> where T: Clone; }
impl fmt_Display for i16 {  }
impl<P> DoubleEndedIterator for MatchIndices<P> {  }
impl PartialOrd for u16 {  }
impl<H> Clone for BuildHasherDefault<H> {  }
impl TryFrom<NonZero<usize>> for NonZero<u64> { type Error = TryFromIntError; }
impl<T, const N: usize> TryFrom<&mut [T]> for [T; N] { type Error = TryFromSliceError; }
impl<I> DoubleEndedIterator for Skip<I> where I: DoubleEndedIterator + ExactSizeIterator {  }
impl<T> SliceIndex<[T]> for (Bound<usize>, Bound<usize>) { type Output = [T]; }
impl<I> Index<I> for str where I: SliceIndex<str> { type Output = <I as SliceIndex<str>>::Output; }
impl<T: Default> Default for (T,) {  }
impl<T> Iterator for result_Iter<T> { type Item = &T; }
impl Ord for i32 {  }
impl<I: Clone, F: Clone> Clone for Inspect<I, F> {  }
impl Chars { fn as_str(&self) -> &str; }
impl<Idx: Clone> Clone for range_RangeFrom<Idx> {  }
impl TryFrom<NonZero<isize>> for NonZero<u8> { type Error = TryFromIntError; }
impl<A, B, ExA, ExB> FromIterator<(A, B)> for (ExA, ExB) where ExA: Default + Extend<A>, ExB: Default + Extend<B> {  }
impl<T> NonNull<T> { fn cast_slice(self, _: usize) -> NonNull<[T]>; }
impl Wrapping<i16> { fn reverse_bits(self) -> Self; }
impl fmt_Display for isize {  }
impl DoubleEndedIterator for SplitWhitespace {  }
impl From<Alignment> for usize {  }
impl NonZero<isize> { const BITS: u32; fn leading_zeros(self) -> u32; fn trailing_zeros(self) -> u32; fn isolate_highest_one(self) -> Self; fn isolate_lowest_one(self) -> Self; fn highest_one(self) -> u32; fn lowest_one(self) -> u32; fn count_ones(self) -> NonZero<u32>; const MIN: Self; const MAX: Self; fn abs(self) -> Self; fn checked_abs(self) -> Option<Self>; fn overflowing_abs(self) -> (Self, bool); fn saturating_abs(self) -> Self; fn wrapping_abs(self) -> Self; fn unsigned_abs(self) -> NonZero<usize>; fn is_positive(self) -> bool; fn is_negative(self) -> bool; fn checked_neg(self) -> Option<Self>; fn overflowing_neg(self) -> (Self, bool); fn saturating_neg(self) -> Self; fn wrapping_neg(self) -> Self; fn cast_unsigned(self) -> NonZero<usize>; fn checked_mul(self, _: Self) -> Option<Self>; fn saturating_mul(self, _: Self) -> Self; fn unchecked_mul(self, _: Self) -> Self; fn checked_pow(self, _: u32) -> Option<Self>; fn saturating_pow(self, _: u32) -> Self; fn from_ascii_bytes<T>(_: T) -> Result<Self, ParseIntError> where T: AsRef<[u8]>; fn from_ascii_bytes_radix<T>(_: T, _: u32) -> Result<Self, ParseIntError> where T: AsRef<[u8]>; fn from_str_radix(_: &str, _: u32) -> Result<Self, ParseIntError>; }
impl<T> RangeBounds<T> for RangeTo<&T> {  }
impl PartialOrd<IpAddr> for Ipv6Addr {  }
impl TryFrom<NonZero<i32>> for NonZero<i16> { type Error = TryFromIntError; }
impl Atomic<isize> { fn new(_: isize) -> Self; fn from_ptr(_: *mut isize) -> &AtomicIsize; fn get_mut(&mut self) -> &mut isize; fn from_mut(_: &mut isize) -> &mut Self; fn get_mut_slice(_: &mut [Self]) -> &mut [isize]; fn from_mut_slice(_: &mut [isize]) -> &mut [Self]; fn into_inner(self) -> isize; fn load(&self, _: Ordering) -> isize; fn store(&self, _: isize, _: Ordering); fn swap(&self, _: isize, _: Ordering) -> isize; fn compare_and_swap(&self, _: isize, _: isize, _: Ordering) -> isize; fn compare_exchange(&self, _: isize, _: isize, _: Ordering, _: Ordering) -> Result<isize, isize>; fn compare_exchange_weak(&self, _: isize, _: isize, _: Ordering, _: Ordering) -> Result<isize, isize>; fn fetch_add(&self, _: isize, _: Ordering) -> isize; fn fetch_sub(&self, _: isize, _: Ordering) -> isize; fn fetch_and(&self, _: isize, _: Ordering) -> isize; fn fetch_nand(&self, _: isize, _: Ordering) -> isize; fn fetch_or(&self, _: isize, _: Ordering) -> isize; fn fetch_xor(&self, _: isize, _: Ordering) -> isize; fn fetch_update<F>(&self, _: Ordering, _: Ordering, _: F) -> Result<isize, isize> where F: FnMut(isize) -> Option<isize>; fn try_update(&self, _: Ordering, _: Ordering, _: impl FnMut(isize) -> Option<isize>) -> Result<isize, isize>; fn update(&self, _: Ordering, _: Ordering, _: impl FnMut(isize) -> isize) -> isize; fn fetch_max(&self, _: isize, _: Ordering) -> isize; fn fetch_min(&self, _: isize, _: Ordering) -> isize; fn as_ptr(&self) -> *mut isize; }
impl<T, P> DoubleEndedIterator for RSplit<T, P> where P: FnMut(&T) -> bool {  }
impl Saturating<u16> { fn leading_zeros(self) -> u32; fn is_power_of_two(self) -> bool; }
impl<Z: Default, Y: Default, X: Default, W: Default, V: Default, U: Default, T: Default> Default for (Z, Y, X, W, V, U, T) {  }
impl Error for TryFromFloatSecsError {  }
impl<T> RangeBounds<T> for RangeFrom<T> {  }
impl<A> Ord for &A where A: Ord {  }
impl TryFrom<&u32> for &NonZero<u32> { type Error = TryFromIntError; }
impl<T> RangeBounds<T> for RangeInclusive<&T> {  }
impl<I: Clone, P: Clone> Clone for MapWhile<I, P> {  }
impl<T: Clone> Clone for result_IntoIter<T> {  }
impl<A, F: FnOnce() -> A> ExactSizeIterator for OnceWith<F> {  }
impl<T, E> Result<Result<T, E>, E> { fn flatten(self) -> Result<T, E>; }
impl u16 { fn format_into(self, _: &mut NumBuffer<Self>) -> &str; }
impl TryFrom<NonZero<isize>> for NonZero<u128> { type Error = TryFromIntError; }
impl FromStr for bool { type Err = ParseBoolError; }
impl Iterator for EscapeDebug { type Item = char; }
impl<A, B, C, D, E, F, G, H, ExA, ExB, ExC, ExD, ExE, ExF, ExG, ExH> FromIterator<(A, B, C, D, E, F, G, H)> for (ExA, ExB, ExC, ExD, ExE, ExF, ExG, ExH) where ExA: Default + Extend<A>, ExB: Default + Extend<B>, ExC: Default + Extend<C>, ExD: Default + Extend<D>, ExE: Default + Extend<E>, ExF: Default + Extend<F>, ExG: Default + Extend<G>, ExH: Default + Extend<H> {  }
impl<T> NonNull<[T]> { fn slice_from_raw_parts(_: NonNull<T>, _: usize) -> Self; fn len(self) -> usize; fn is_empty(self) -> bool; }
impl<I> Iterator for iter_Take<I> where I: Iterator { type Item = <I as Iterator>::Item; }
impl<T> From<[T; 3]> for (T, T, T) {  }
impl fmt_Display for bool {  }
impl<A, B> ExactSizeIterator for Zip<A, B> where A: ExactSizeIterator, B: ExactSizeIterator {  }
impl<T, P> Iterator for SplitN<T, P> where P: FnMut(&T) -> bool { type Item = &[T]; }
impl i128 { fn format_into(self, _: &mut NumBuffer<Self>) -> &str; }
impl PartialOrd for u128 {  }
impl TryFrom<NonZero<i64>> for NonZero<i32> { type Error = TryFromIntError; }
impl AsRef<[u8]> for str {  }
impl<I> IndexMut<I> for str where I: SliceIndex<str> {  }
impl fmt_Display for TryFromCharError {  }
impl Clone for u64 {  }
impl Error for Utf8Error {  }
impl<T, const N: usize> AsMut<[MaybeUninit<T>; N]> for MaybeUninit<[T; N]> {  }
impl TryFrom<&i8> for &NonZero<i8> { type Error = TryFromIntError; }
impl ExactSizeIterator for RangeInclusive<NonZero<u16>> {  }
impl<I: Clone + Iterator> Clone for Peekable<I> where <I as Iterator>::Item: Clone {  }
impl<T> RangeBounds<T> for range_Range<T> {  }
impl BitOrAssign for Ipv6Addr {  }
impl Clone for Waker {  }
impl<T, E, V: FromIterator<T>> FromIterator<Result<T, E>> for Result<V, E> {  }
impl<T> Default for [T; 32] where T: Default {  }
impl<I> DoubleEndedIterator for iter_Take<I> where I: DoubleEndedIterator + ExactSizeIterator {  }
impl<T> From<[T; 6]> for (T, T, T, T, T, T) {  }
impl fmt_Display for ParseBoolError {  }
impl<T> BorrowMut<T> for T {  }
impl Ord for usize {  }
impl<T, P> Iterator for RSplitNMut<T, P> where P: FnMut(&T) -> bool { type Item = &mut [T]; }
impl TryFrom<NonZero<i128>> for NonZero<i32> { type Error = TryFromIntError; }
impl FromStr for f32 { type Err = ParseFloatError; }
impl<A, B, ExA, ExB> Extend<(A, B)> for (ExA, ExB) where ExA: Extend<A>, ExB: Extend<B> {  }
impl<T> From<RangeFrom<T>> for range_RangeFrom<T> {  }
impl Clone for i64 {  }
impl<B, I: DoubleEndedIterator, F> DoubleEndedIterator for FilterMap<I, F> where F: FnMut(<I as Iterator>::Item) -> Option<B> {  }
impl fmt_Display for String {  }
impl<T: Default> Default for Box<T> {  }
impl From<&str> for Arc<str> {  }
impl<Args, F: AsyncFnMut<Args>> AsyncFnMut<Args> for Box<F> { type CallRefFuture = <F as AsyncFnMut<Args>>::CallRefFuture; }
impl<K, V> DoubleEndedIterator for btree_map_Keys<K, V> {  }
impl<T: Default> Default for Rc<T> {  }
impl<T> vec_IntoIter<T> { fn as_slice(&self) -> &[T]; fn as_mut_slice(&mut self) -> &mut [T]; fn allocator(&self) -> &A; }
impl<T: Ord> PeekMut<T> { fn pop(_: PeekMut<T>) -> T; }
impl<K: Ord, V> Extend<(&K, &V)> for BTreeMap<K, V> {  }
impl<K, V> Iterator for btree_map_IntoValues<K, V> { type Item = V; }
impl<T> Read for Cursor<T> where T: AsRef<[u8]> {  }
impl<T: Clone> Clone for binary_heap_IntoIter<T> {  }
impl<K, V> ExactSizeIterator for btree_map_IntoIter<K, V> {  }
impl Box<(dyn Any)> { fn downcast<T: Any>(self) -> Result<Box<T>, Self>; }
impl<T> From<Box<[T]>> for Vec<T> {  }
impl<K, V> Iterator for btree_map_IntoKeys<K, V> { type Item = K; }
impl From<String> for Box<(dyn Error)> {  }
impl<K, V> Iterator for Range<K, V> { type Item = (&K, &V); }
impl<T: Clone> From<&[T]> for Cow<[T]> {  }
impl fmt_Display for NulError {  }
impl Default for Rc<str> {  }
impl<R: Read> Read for Box<R> {  }
impl fmt_Display for FromVecWithNulError {  }
impl<K, V> DoubleEndedIterator for btree_map_ValuesMut<K, V> {  }
impl<T> AsRef<Vec<T>> for Vec<T> {  }
impl CString { fn new<T: Into<Vec<u8>>>(_: T) -> Result<CString, NulError>; fn from_vec_unchecked(_: Vec<u8>) -> Self; fn from_raw(_: *mut c_char) -> CString; fn into_raw(self) -> *mut c_char; fn into_string(self) -> Result<String, IntoStringError>; fn into_bytes(self) -> Vec<u8>; fn into_bytes_with_nul(self) -> Vec<u8>; fn as_bytes(&self) -> &[u8]; fn as_bytes_with_nul(&self) -> &[u8]; fn as_c_str(&self) -> &CStr; fn into_boxed_c_str(self) -> Box<CStr>; fn from_vec_with_nul_unchecked(_: Vec<u8>) -> Self; fn from_vec_with_nul(_: Vec<u8>) -> Result<Self, FromVecWithNulError>; }
impl<T> BufRead for Cursor<T> where T: AsRef<[u8]> {  }
impl<K, V> Iterator for RangeMut<K, V> { type Item = (&K, &mut V); }
impl Clone for FromUtf16Error {  }
impl<K, V> ExactSizeIterator for btree_map_Values<K, V> {  }
impl<T> Default for BinaryHeap<T> {  }
impl fmt_Display for IntoStringError {  }
impl From<&str> for Box<(dyn Error)> {  }
impl<T> FromIterator<T> for Vec<T> {  }
impl<T> Default for Pin<Box<T>> where Box<T>: Default {  }
impl<T> From<Box<T>> for Arc<T> {  }
impl<T> Borrow<T> for Box<T> {  }
impl<T> FromIterator<T> for VecDeque<T> {  }
impl From<NulError> for io_Error {  }
impl<K, V> Clone for btree_map_Keys<K, V> {  }
impl<S> Seek for Arc<S> where &S: Seek, S: Seek {  }
impl<T> FromIterator<T> for Box<[T]> {  }
impl<T: Ord> Ord for Arc<T> {  }
impl<T> Iterator for binary_heap_IntoIter<T> { type Item = T; }
impl<T> Default for VecDeque<T> {  }
impl NulError { fn nul_position(&self) -> usize; fn into_vec(self) -> Vec<u8>; }
impl FromVecWithNulError { fn as_bytes(&self) -> &[u8]; fn into_bytes(self) -> Vec<u8>; }
impl PartialOrd for String {  }
impl AddAssign<&str> for String {  }
impl From<Cow<CStr>> for Box<CStr> {  }
impl<T: Clone> Clone for Box<T> {  }
impl<T> DoubleEndedIterator for binary_heap_Iter<T> {  }
impl<T: Clone> From<&Vec<T>> for Cow<[T]> {  }
impl<T> Clone for btree_set_Intersection<T> {  }
impl<T> IntoIterator for VecDeque<T> { type Item = T; type IntoIter = vec_deque_IntoIter<T>; }
impl<R: Seek> BufReader<R> { fn seek_relative(&mut self, _: i64) -> io_Result<()>; }
impl<T> IntoIterator for &BTreeSet<T> { type Item = &T; type IntoIter = btree_set_Iter<T>; }
impl IntoStringError { fn into_cstring(self) -> CString; fn utf8_error(&self) -> Utf8Error; }
impl<K, V> Default for btree_map_ValuesMut<K, V> {  }
impl<T> From<T> for Box<T> {  }
impl<K: PartialOrd, V: PartialOrd> PartialOrd for BTreeMap<K, V> {  }
impl Error for WriterPanicked {  }
impl<R: Read> Read for &mut R {  }
impl<T> AsMut<[T]> for Vec<T> {  }
impl<T: fmt_Display> fmt_Display for Arc<T> {  }
impl fmt_Write for String {  }
impl<T: fmt_Display> fmt_Display for Box<T> {  }
impl From<&mut CStr> for Arc<CStr> {  }
impl<K, V> Default for btree_map_Values<K, V> {  }
impl<T: Ord, const N: usize> From<[T; N]> for BinaryHeap<T> {  }
impl AddAssign<&str> for Cow<str> {  }
impl<T> Default for vec_IntoIter<T> {  }
impl<T: Clone> Clone for linked_list_IntoIter<T> {  }
impl<I> Index<I> for String where I: SliceIndex<str> { type Output = <I as SliceIndex<str>>::Output; }
impl<T: Clone> Clone for Box<[T]> {  }
impl<T> VecDeque<T> { fn get(&self, _: usize) -> Option<&T>; fn get_mut(&mut self, _: usize) -> Option<&mut T>; fn swap(&mut self, _: usize, _: usize); fn capacity(&self) -> usize; fn reserve_exact(&mut self, _: usize); fn reserve(&mut self, _: usize); fn try_reserve_exact(&mut self, _: usize) -> Result<(), TryReserveError>; fn try_reserve(&mut self, _: usize) -> Result<(), TryReserveError>; fn shrink_to_fit(&mut self); fn shrink_to(&mut self, _: usize); fn truncate(&mut self, _: usize); fn retain_back(&mut self, _: usize); fn iter(&self) -> vec_deque_Iter<T>; fn iter_mut(&mut self) -> vec_deque_IterMut<T>; fn as_slices(&self) -> (&[T], &[T]); fn as_mut_slices(&mut self) -> (&mut [T], &mut [T]); fn len(&self) -> usize; fn is_empty(&self) -> bool; fn range<R>(&self, _: R) -> vec_deque_Iter<T> where R: RangeBounds<usize>; fn range_mut<R>(&mut self, _: R) -> vec_deque_IterMut<T> where R: RangeBounds<usize>; fn drain<R>(&mut self, _: R) -> vec_deque_Drain<T> where R: RangeBounds<usize>; fn clear(&mut self); fn contains(&self, _: &T) -> bool where T: PartialEq<T>; fn front(&self) -> Option<&T>; fn front_mut(&mut self) -> Option<&mut T>; fn back(&self) -> Option<&T>; fn back_mut(&mut self) -> Option<&mut T>; fn pop_front(&mut self) -> Option<T>; fn pop_back(&mut self) -> Option<T>; fn pop_front_if(&mut self, _: impl FnOnce(&mut T) -> bool) -> Option<T>; fn pop_back_if(&mut self, _: impl FnOnce(&mut T) -> bool) -> Option<T>; fn push_front(&mut self, _: T); fn push_front_mut(&mut self, _: T) -> &mut T; fn push_back(&mut self, _: T); fn push_back_mut(&mut self, _: T) -> &mut T; fn swap_remove_front(&mut self, _: usize) -> Option<T>; fn swap_remove_back(&mut self, _: usize) -> Option<T>; fn insert(&mut self, _: usize, _: T); fn insert_mut(&mut self, _: usize, _: T) -> &mut T; fn remove(&mut self, _: usize) -> Option<T>; fn split_off(&mut self, _: usize) -> Self; fn append(&mut self, _: &mut Self); fn retain<F>(&mut self, _: F) where F: FnMut(&T) -> bool; fn retain_mut<F>(&mut self, _: F) where F: FnMut(&mut T) -> bool; fn resize_with(&mut self, _: usize, _: impl FnMut() -> T); fn make_contiguous(&mut self) -> &mut [T]; fn rotate_left(&mut self, _: usize); fn rotate_right(&mut self, _: usize); fn binary_search(&self, _: &T) -> Result<usize, usize> where T: Ord; fn binary_search_by<F>(&self, _: F) -> Result<usize, usize> where F: FnMut(&T) -> cmp_Ordering; fn binary_search_by_key<B, F>(&self, _: &B, _: F) -> Result<usize, usize> where F: FnMut(&T) -> B, B: Ord; fn partition_point<P>(&self, _: P) -> usize where P: FnMut(&T) -> bool; }
impl From<Arc<str>> for Arc<[u8]> {  }
impl<T> AsMut<T> for Box<T> {  }
impl<T: Ord> Extend<T> for BTreeSet<T> {  }
impl<T, const N: usize> BoxedArrayIntoIter<T, N> { fn as_slice(&self) -> &[T]; fn as_mut_slice(&mut self) -> &mut [T]; }
impl<T> Box<MaybeUninit<T>> { fn assume_init(self) -> Box<T>; fn write(_: Self, _: T) -> Box<T>; }
impl<T> Iterator for linked_list_IterMut<T> { type Item = &mut T; }
impl FromIterator<&str> for Box<str> {  }
impl fmt_Display for FromUtf16Error {  }
impl From<&mut CStr> for Box<CStr> {  }
impl<T: Clone> From<&[T]> for Rc<[T]> {  }
impl<T> DoubleEndedIterator for linked_list_Iter<T> {  }
impl From<&CString> for Cow<CStr> {  }
impl Borrow<CStr> for CString {  }
impl<T, const N: usize> TryFrom<Arc<[T]>> for Arc<[T; N]> { type Error = Arc<[T]>; }
impl fmt_Display for FromUtf8Error {  }
impl<T: Ord> Extend<&T> for BTreeSet<T> {  }
impl<T> AsRef<[T]> for vec_Drain<T> {  }
impl<T: Clone> From<&mut [T]> for Box<[T]> {  }
impl<T> ExactSizeIterator for linked_list_IterMut<T> {  }
impl<T> Default for vec_deque_IterMut<T> {  }
impl<T: Clone> Arc<T> { fn unwrap_or_clone(_: Self) -> T; }
impl<T: Clone, const N: usize> From<&[T; N]> for Vec<T> {  }
impl<T: Default> Default for Arc<T> {  }
impl ToOwned for str { type Owned = String; }
impl<T, const N: usize> ExactSizeIterator for BoxedArrayIntoIter<T, N> {  }
impl<K: Clone, V: Clone> Clone for BTreeMap<K, V> {  }
impl<W: Write + Seek> Seek for BufWriter<W> {  }
impl<T> Arc<[MaybeUninit<T>]> { fn assume_init(self) -> Arc<[T]>; }
impl FromIterator<char> for String {  }
impl From<Cow<str>> for Box<str> {  }
impl Clone for IntoChars {  }
impl<T> Iterator for linked_list_IntoIter<T> { type Item = T; }
impl<T> IntoIterator for &mut Vec<T> { type Item = &mut T; type IntoIter = slice_IterMut<T>; }
impl<K, V> Iterator for btree_map_Iter<K, V> { type Item = (&K, &V); }
impl<K: Ord, V, const N: usize> From<[(K, V); N]> for BTreeMap<K, V> {  }
impl Read for &[u8] {  }
impl<T> Arc<T> { fn get_mut(_: &mut Self) -> Option<&mut T>; }
impl FromUtf8Error { fn as_bytes(&self) -> &[u8]; fn into_utf8_lossy(self) -> String; fn into_bytes(self) -> Vec<u8>; fn utf8_error(&self) -> Utf8Error; }
impl<T> DerefMut for Box<T> {  }
impl<T> DoubleEndedIterator for vec_deque_Iter<T> {  }
impl From<CString> for Box<CStr> {  }
impl<T> ExactSizeIterator for binary_heap_Drain<T> {  }
impl<K, V> BTreeMap<K, V> { fn clear(&mut self); }
impl From<&mut str> for Rc<str> {  }
impl<T> Borrow<[T]> for Vec<T> {  }
impl<T> IntoIterator for BinaryHeap<T> { type Item = T; type IntoIter = binary_heap_IntoIter<T>; }
impl<T> ExactSizeIterator for linked_list_IntoIter<T> {  }
impl<K: Ord, V> btree_map_Entry<K, V> { fn or_insert(self, _: V) -> &mut V; fn or_insert_with<F: FnOnce() -> V>(self, _: F) -> &mut V; fn or_insert_with_key<F: FnOnce(&K) -> V>(self, _: F) -> &mut V; fn key(&self) -> &K; fn and_modify<F>(self, _: F) -> Self where F: FnOnce(&mut V); fn insert_entry(self, _: V) -> btree_map_OccupiedEntry<K, V>; }
impl<K, V> DoubleEndedIterator for btree_map_Iter<K, V> {  }
impl<T> Deref for Arc<T> { type Target = T; }
impl<K: Ord, V> btree_map_OccupiedEntry<K, V> { fn key(&self) -> &K; fn remove_entry(self) -> (K, V); fn get(&self) -> &V; fn get_mut(&mut self) -> &mut V; fn into_mut(self) -> &mut V; fn insert(&mut self, _: V) -> V; fn remove(self) -> V; }
impl<T> AsRef<T> for Arc<T> {  }
impl<T> Extend<T> for VecDeque<T> {  }
impl<B: BufRead> Iterator for Lines<B> { type Item = Result<String, io_Error>; }
impl<T> Iterator for vec_Drain<T> { type Item = T; }
impl From<Box<str>> for Box<[u8]> {  }
impl Arc<(dyn Any)> { fn downcast<T>(self) -> Result<Arc<T>, Self> where T: Any; }
impl From<&str> for Vec<u8> {  }
impl<T> Iterator for vec_deque_IntoIter<T> { type Item = T; }
impl<T> Default for Arc<[T]> {  }
impl From<Cow<str>> for String {  }
impl<T> ExactSizeIterator for vec_deque_Iter<T> {  }
impl<R> Read for Arc<R> where &R: Read, R: Read {  }
impl Error for TryReserveError {  }
impl FromIterator<String> for String {  }
impl FromIterator<Cow<str>> for Box<str> {  }
impl<T> Clone for btree_set_Range<T> {  }
impl<F: Future> Future for Box<F> { type Output = <F as Future>::Output; }
impl From<CString> for Rc<CStr> {  }
impl<T> Deref for Vec<T> { type Target = [T]; }
impl<T> Iterator for vec_deque_IterMut<T> { type Item = &mut T; }
impl AsRef<[u8]> for string_Drain {  }
impl<T> Clone for btree_set_Difference<T> {  }
impl<T, const N: usize> TryFrom<Vec<T>> for [T; N] { type Error = Vec<T>; }
impl<K, V> Iterator for btree_map_IterMut<K, V> { type Item = (&K, &mut V); }
impl<T> Deref for Rc<T> { type Target = T; }
impl Clone for Global {  }
impl<T> From<Vec<T>> for Rc<[T]> {  }
impl<B: ToOwned> Cow<B> { fn to_mut(&mut self) -> &mut <B as ToOwned>::Owned; fn into_owned(self) -> <B as ToOwned>::Owned; }
impl From<TryReserveError> for io_Error {  }
impl WriterPanicked { fn into_inner(self) -> Vec<u8>; }
impl<T> Arc<T> { fn from_raw(_: *const T) -> Self; fn into_raw(_: Self) -> *const T; fn increment_strong_count(_: *const T); fn decrement_strong_count(_: *const T); }
impl AsRef<str> for String {  }
impl<T: PartialOrd> PartialOrd for Rc<T> {  }
impl<T> Weak<T> { fn as_ptr(&self) -> *const T; }
impl<T> ExactSizeIterator for vec_Drain<T> {  }
impl<B: BufRead> BufRead for Box<B> {  }
impl<T> DoubleEndedIterator for btree_set_IntoIter<T> {  }
impl<T: Ord> Deref for PeekMut<T> { type Target = T; }
impl<T> Default for rc_Weak<T> {  }
impl Read for Empty {  }
impl<T, const N: usize> IntoIterator for &mut Box<[T; N]> { type IntoIter = slice_IterMut<T>; type Item = &mut T; }
impl<T> From<T> for Arc<T> {  }
impl From<&String> for Cow<str> {  }
impl<Args, F: Fn<Args>> Fn<Args> for Box<F> {  }
impl<T: PartialOrd> PartialOrd for BTreeSet<T> {  }
impl<T> DoubleEndedIterator for vec_deque_Drain<T> {  }
impl<K, V> IntoIterator for BTreeMap<K, V> { type Item = (K, V); type IntoIter = btree_map_IntoIter<K, V>; }
impl<T> Iterator for btree_set_Range<T> { type Item = &T; }
impl<T> PartialOrd<Vec<T>> for Vec<T> where T: PartialOrd {  }
impl<T> From<Vec<T>> for VecDeque<T> {  }
impl<T: Ord> Ord for Rc<T> {  }
impl FromIterator<Box<str>> for String {  }
impl Default for Rc<CStr> {  }
impl IntoChars { fn as_str(&self) -> &str; fn into_string(self) -> String; }
impl<T, const N: usize> TryFrom<Vec<T>> for Box<[T; N]> { type Error = Vec<T>; }
impl<T: Clone> Clone for Vec<T> {  }
impl<T: PartialOrd> PartialOrd for VecDeque<T> {  }
impl<T> ExactSizeIterator for btree_set_Iter<T> {  }
impl<T: Ord> Extend<&T> for BinaryHeap<T> {  }
impl<T> rc_Weak<T> { fn as_ptr(&self) -> *const T; fn upgrade(&self) -> Option<Rc<T>>; fn strong_count(&self) -> usize; fn weak_count(&self) -> usize; fn ptr_eq(&self, _: &Self) -> bool; }
impl<T: Ord> Ord for Vec<T> {  }
impl<T> Rc<T> { fn try_unwrap(_: Self) -> Result<T, Self>; fn into_inner(_: Self) -> Option<T>; fn map<U>(_: Self, _: impl FnOnce(&T) -> U) -> Rc<U>; }
impl From<&str> for String {  }
impl<T> Weak<T> { fn upgrade(&self) -> Option<Arc<T>>; fn strong_count(&self) -> usize; fn weak_count(&self) -> usize; fn ptr_eq(&self, _: &Self) -> bool; }
impl<T> Box<T> { fn from_raw_in(_: *mut T, _: A) -> Self; fn from_non_null_in(_: NonNull<T>, _: A) -> Self; fn into_raw_with_allocator(_: Self) -> (*mut T, A); fn into_non_null_with_allocator(_: Self) -> (NonNull<T>, A); fn as_mut_ptr(_: &mut Self) -> *mut T; fn as_ptr(_: &Self) -> *const T; fn allocator(_: &Self) -> &A; fn leak(_: Self) -> &mut T; fn into_pin(_: Self) -> Pin<Self>; }
impl<B> fmt_Display for Cow<B> where B: fmt_Display + ToOwned<Owned: fmt_Display> {  }
impl<T> Default for btree_set_IntoIter<T> {  }
impl Default for String {  }
impl<T> Default for binary_heap_Iter<T> {  }
impl Ord for CString {  }
impl<T: Clone> From<&mut [T]> for Arc<[T]> {  }
impl FromIterator<String> for Cow<str> {  }
impl<T, F> Iterator for vec_ExtractIf<T, F> where F: FnMut(&mut T) -> bool { type Item = T; }
impl<K, V> Iterator for btree_map_Keys<K, V> { type Item = &K; }
impl<W> Write for Arc<W> where &W: Write, W: Write {  }
impl<T: Clone> Vec<T> { fn resize(&mut self, _: usize, _: T); fn extend_from_slice(&mut self, _: &[T]); fn extend_from_within<R>(&mut self, _: R) where R: RangeBounds<usize>; }
impl Extend<&char> for String {  }
impl<T> Rc<[T]> { fn new_uninit_slice(_: usize) -> Rc<[MaybeUninit<T>]>; fn new_zeroed_slice(_: usize) -> Rc<[MaybeUninit<T>]>; }
impl AsRef<CStr> for CString {  }
impl<K, V> DoubleEndedIterator for btree_map_IntoIter<K, V> {  }
impl<W> From<IntoInnerError<W>> for io_Error {  }
impl<T> BTreeSet<T> { fn range<K, R>(&self, _: R) -> btree_set_Range<T> where K: Ord, T: Borrow<K> + Ord, R: RangeBounds<K>; fn difference(&self, _: &BTreeSet<T>) -> btree_set_Difference<T> where T: Ord; fn symmetric_difference(&self, _: &BTreeSet<T>) -> btree_set_SymmetricDifference<T> where T: Ord; fn intersection(&self, _: &BTreeSet<T>) -> btree_set_Intersection<T> where T: Ord; fn union(&self, _: &BTreeSet<T>) -> btree_set_Union<T> where T: Ord; fn clear(&mut self); fn contains<Q>(&self, _: &Q) -> bool where T: Borrow<Q> + Ord, Q: Ord; fn get<Q>(&self, _: &Q) -> Option<&T> where T: Borrow<Q> + Ord, Q: Ord; fn is_disjoint(&self, _: &BTreeSet<T>) -> bool where T: Ord; fn is_subset(&self, _: &BTreeSet<T>) -> bool where T: Ord; fn is_superset(&self, _: &BTreeSet<T>) -> bool where T: Ord; fn first(&self) -> Option<&T> where T: Ord; fn last(&self) -> Option<&T> where T: Ord; fn pop_first(&mut self) -> Option<T> where T: Ord; fn pop_last(&mut self) -> Option<T> where T: Ord; fn insert(&mut self, _: T) -> bool where T: Ord; fn replace(&mut self, _: T) -> Option<T> where T: Ord; fn remove<Q>(&mut self, _: &Q) -> bool where T: Borrow<Q> + Ord, Q: Ord; fn take<Q>(&mut self, _: &Q) -> Option<T> where T: Borrow<Q> + Ord, Q: Ord; fn retain<F>(&mut self, _: F) where T: Ord, F: FnMut(&T) -> bool; fn append(&mut self, _: &mut Self) where T: Ord; fn split_off<Q: Ord>(&mut self, _: &Q) -> Self where T: Borrow<Q> + Ord; fn extract_if<F, R>(&mut self, _: R, _: F) -> btree_set_ExtractIf<T, R, F> where T: Ord, R: RangeBounds<T>, F: FnMut(&T) -> bool; fn iter(&self) -> btree_set_Iter<T>; fn len(&self) -> usize; fn is_empty(&self) -> bool; }
impl<T> IntoIterator for &mut LinkedList<T> { type Item = &mut T; type IntoIter = linked_list_IterMut<T>; }
impl From<String> for Box<str> {  }
impl<T> Arc<T> { fn try_unwrap(_: Self) -> Result<T, Self>; fn into_inner(_: Self) -> Option<T>; fn map<U>(_: Self, _: impl FnOnce(&T) -> U) -> Arc<U>; }
impl<T> Iterator for vec_IntoIter<T> { type Item = T; }
impl Read for Repeat {  }
impl<T> Rc<T> { fn as_ptr(_: &Self) -> *const T; fn downgrade(_: &Self) -> rc_Weak<T>; fn weak_count(_: &Self) -> usize; fn strong_count(_: &Self) -> usize; fn get_mut(_: &mut Self) -> Option<&mut T>; fn ptr_eq(_: &Self, _: &Self) -> bool; }
impl<T: Ord, const N: usize> From<[T; N]> for BTreeSet<T> {  }
impl<T: Ord> Iterator for btree_set_Union<T> { type Item = &T; }
impl<T, const N: usize> Vec<[T; N]> { fn into_flattened(self) -> Vec<T>; }
impl<K, V> Iterator for btree_map_ValuesMut<K, V> { type Item = &mut V; }
impl Extend<&str> for String {  }
impl From<String> for Vec<u8> {  }
impl<W> fmt_Display for IntoInnerError<W> {  }
impl<I: Iterator> DoubleEndedIterator for Splice<I> {  }
impl<T> Extend<T> for LinkedList<T> {  }
impl<K, V> DoubleEndedIterator for btree_map_Values<K, V> {  }
impl<R: Read> Read for BufReader<R> {  }
impl<T: Clone> Clone for BinaryHeap<T> {  }
impl<T> Arc<[T]> { fn new_uninit_slice(_: usize) -> Arc<[MaybeUninit<T>]>; fn new_zeroed_slice(_: usize) -> Arc<[MaybeUninit<T>]>; }
impl BorrowMut<str> for String {  }
impl<T: ToOwned> AsRef<T> for Cow<T> {  }
impl Default for Box<str> {  }
impl<T: Clone> Rc<T> { fn unwrap_or_clone(_: Self) -> T; }
impl From<String> for Arc<str> {  }
impl<T> IndexMut<usize> for VecDeque<T> {  }
impl Error for NulError {  }
impl<T> Box<[T]> { fn new_uninit_slice(_: usize) -> Box<[MaybeUninit<T>]>; fn new_zeroed_slice(_: usize) -> Box<[MaybeUninit<T>]>; }
impl Error for FromVecWithNulError {  }
impl<T> AsRef<T> for Rc<T> {  }
impl String { fn new() -> String; fn with_capacity(_: usize) -> String; fn from_utf8(_: Vec<u8>) -> Result<String, FromUtf8Error>; fn from_utf8_lossy(_: &[u8]) -> Cow<str>; fn from_utf8_lossy_owned(_: Vec<u8>) -> String; fn from_utf16(_: &[u16]) -> Result<String, FromUtf16Error>; fn from_utf16_lossy(_: &[u16]) -> String; fn from_utf16le(_: &[u8]) -> Result<String, FromUtf16Error>; fn from_utf16le_lossy(_: &[u8]) -> String; fn from_utf16be(_: &[u8]) -> Result<String, FromUtf16Error>; fn from_utf16be_lossy(_: &[u8]) -> String; fn into_raw_parts(self) -> (*mut u8, usize, usize); fn from_raw_parts(_: *mut u8, _: usize, _: usize) -> String; fn from_utf8_unchecked(_: Vec<u8>) -> String; fn into_bytes(self) -> Vec<u8>; fn as_str(&self) -> &str; fn as_mut_str(&mut self) -> &mut str; fn push_str(&mut self, _: &str); fn extend_from_within<R>(&mut self, _: R) where R: RangeBounds<usize>; fn capacity(&self) -> usize; fn reserve(&mut self, _: usize); fn reserve_exact(&mut self, _: usize); fn try_reserve(&mut self, _: usize) -> Result<(), TryReserveError>; fn try_reserve_exact(&mut self, _: usize) -> Result<(), TryReserveError>; fn shrink_to_fit(&mut self); fn shrink_to(&mut self, _: usize); fn push(&mut self, _: char); fn as_bytes(&self) -> &[u8]; fn truncate(&mut self, _: usize); fn pop(&mut self) -> Option<char>; fn remove(&mut self, _: usize) -> char; fn retain<F>(&mut self, _: F) where F: FnMut(char) -> bool; fn insert(&mut self, _: usize, _: char); fn insert_str(&mut self, _: usize, _: &str); fn as_mut_vec(&mut self) -> &mut Vec<u8>; fn len(&self) -> usize; fn is_empty(&self) -> bool; fn split_off(&mut self, _: usize) -> String; fn clear(&mut self); fn drain<R>(&mut self, _: R) -> string_Drain where R: RangeBounds<usize>; fn into_chars(self) -> IntoChars; fn replace_range<R>(&mut self, _: R, _: &str) where R: RangeBounds<usize>; fn into_boxed_str(self) -> Box<str>; fn leak(self) -> &mut str; }
impl<K, V> Default for BTreeMap<K, V> {  }
impl<K, V> ExactSizeIterator for btree_map_IntoValues<K, V> {  }
impl Extend<String> for String {  }
impl<T> IntoIterator for &mut Box<[T]> { type IntoIter = slice_IterMut<T>; type Item = &mut T; }
impl<T: PartialOrd> PartialOrd for Arc<T> {  }
impl TryFrom<Vec<u8>> for String { type Error = FromUtf8Error; }
impl<T> Clone for vec_deque_Iter<T> {  }
impl<K, V> ExactSizeIterator for btree_map_IntoKeys<K, V> {  }
impl Add<&str> for Cow<str> { type Output = Cow<str>; }
impl<T> ExactSizeIterator for vec_IntoIter<T> {  }
impl<K, V> DoubleEndedIterator for Range<K, V> {  }
impl Add<&str> for String { type Output = String; }
impl From<Cow<CStr>> for CString {  }
impl<T> Iterator for binary_heap_Iter<T> { type Item = &T; }
impl Deref for CString { type Target = CStr; }
impl<T: Clone> From<Vec<T>> for Cow<[T]> {  }
impl<T> Default for Pin<Rc<T>> where Rc<T>: Default {  }
impl<T> AsRef<[T]> for Vec<T> {  }
impl<T: Hasher> Hasher for Box<T> {  }
impl From<&CStr> for Arc<CStr> {  }
impl Read for VecDeque<u8> {  }
impl<K, V> Clone for btree_map_Values<K, V> {  }
impl<T> From<T> for Rc<T> {  }
impl ToOwned for CStr { type Owned = CString; }
impl<T, const N: usize> Iterator for BoxedArrayIntoIter<T, N> { type Item = T; }
impl<T: Ord> From<Vec<T>> for BinaryHeap<T> {  }
impl<T> Arc<MaybeUninit<T>> { fn assume_init(self) -> Arc<T>; }
impl Add for Cow<str> { type Output = Cow<str>; }
impl<T> IntoIterator for Vec<T> { type Item = T; type IntoIter = vec_IntoIter<T>; }
impl<K, V> Clone for Range<K, V> {  }
impl<B> From<Cow<B>> for Arc<B> where B: ToOwned, Arc<B>: From<&B> + From<<B as ToOwned>::Owned> {  }
impl<T> AsRef<T> for Box<T> {  }
impl FromIterator<&char> for Box<str> {  }
impl<B: BufRead> BufRead for &mut B {  }
impl<T> ExactSizeIterator for binary_heap_IntoIter<T> {  }
impl From<&CStr> for Box<CStr> {  }
impl BufRead for VecDeque<u8> {  }
impl<R: Seek> Seek for BufReader<R> {  }
impl<T, const N: usize> From<[T; N]> for Rc<[T]> {  }
impl<T> Iterator for linked_list_Iter<T> { type Item = &T; }
impl Ord for String {  }
impl From<&CStr> for Cow<CStr> {  }
impl Default for CString {  }
impl Clone for FromUtf8Error {  }
impl<T> IntoIterator for &VecDeque<T> { type Item = &T; type IntoIter = vec_deque_Iter<T>; }
impl<W: Wake> From<Arc<W>> for RawWaker {  }
impl<K, V> BTreeMap<K, V> { fn get<Q>(&self, _: &Q) -> Option<&V> where K: Borrow<Q> + Ord, Q: Ord; fn get_key_value<Q>(&self, _: &Q) -> Option<(&K, &V)> where K: Borrow<Q> + Ord, Q: Ord; fn first_key_value(&self) -> Option<(&K, &V)> where K: Ord; fn first_entry(&mut self) -> Option<btree_map_OccupiedEntry<K, V>> where K: Ord; fn pop_first(&mut self) -> Option<(K, V)> where K: Ord; fn last_key_value(&self) -> Option<(&K, &V)> where K: Ord; fn last_entry(&mut self) -> Option<btree_map_OccupiedEntry<K, V>> where K: Ord; fn pop_last(&mut self) -> Option<(K, V)> where K: Ord; fn contains_key<Q>(&self, _: &Q) -> bool where K: Borrow<Q> + Ord, Q: Ord; fn get_mut<Q>(&mut self, _: &Q) -> Option<&mut V> where K: Borrow<Q> + Ord, Q: Ord; fn insert(&mut self, _: K, _: V) -> Option<V> where K: Ord; fn remove<Q>(&mut self, _: &Q) -> Option<V> where K: Borrow<Q> + Ord, Q: Ord; fn remove_entry<Q>(&mut self, _: &Q) -> Option<(K, V)> where K: Borrow<Q> + Ord, Q: Ord; fn retain<F>(&mut self, _: F) where K: Ord, F: FnMut(&K, &mut V) -> bool; fn append(&mut self, _: &mut Self) where K: Ord; fn range<T, R>(&self, _: R) -> Range<K, V> where T: Ord, K: Borrow<T> + Ord, R: RangeBounds<T>; fn range_mut<T, R>(&mut self, _: R) -> RangeMut<K, V> where T: Ord, K: Borrow<T> + Ord, R: RangeBounds<T>; fn entry(&mut self, _: K) -> btree_map_Entry<K, V> where K: Ord; fn split_off<Q: Ord>(&mut self, _: &Q) -> Self where K: Borrow<Q> + Ord; fn extract_if<F, R>(&mut self, _: R, _: F) -> btree_map_ExtractIf<K, V, R, F> where K: Ord, R: RangeBounds<K>, F: FnMut(&K, &mut V) -> bool; fn into_keys(self) -> btree_map_IntoKeys<K, V>; fn into_values(self) -> btree_map_IntoValues<K, V>; }
impl Allocator for Rc {  }
impl<B: ToOwned> Borrow<B> for Cow<B> {  }
impl<T: Clone> From<&[T]> for Box<[T]> {  }
impl<T> Arc<T> { fn make_mut(_: &mut Self) -> &mut T; }
impl<T: Clone> From<&mut [T]> for Vec<T> {  }
impl BufRead for &[u8] {  }
impl<T> Rc<[MaybeUninit<T>]> { fn assume_init(self) -> Rc<[T]>; }
impl<T> Iterator for vec_deque_Iter<T> { type Item = &T; }
impl Error for FromUtf16Error {  }
impl<T> ExactSizeIterator for linked_list_Iter<T> {  }
impl<T: Ord> FromIterator<T> for BinaryHeap<T> {  }
impl Clone for String {  }
impl<T: Clone> From<Cow<[T]>> for Box<[T]> {  }
impl<T> Rc<T> { fn new(_: T) -> Rc<T>; fn new_cyclic<F>(_: F) -> Rc<T> where F: FnOnce(&rc_Weak<T>) -> T; fn new_uninit() -> Rc<MaybeUninit<T>>; fn new_zeroed() -> Rc<MaybeUninit<T>>; fn pin(_: T) -> Pin<Rc<T>>; }
impl<T> Clone for Arc<T> {  }
impl<T: Clone> VecDeque<T> { fn resize(&mut self, _: usize, _: T); }
impl Error for FromUtf8Error {  }
impl<T> BinaryHeap<T> { fn iter(&self) -> binary_heap_Iter<T>; fn peek(&self) -> Option<&T>; fn capacity(&self) -> usize; fn reserve_exact(&mut self, _: usize); fn reserve(&mut self, _: usize); fn try_reserve_exact(&mut self, _: usize) -> Result<(), TryReserveError>; fn try_reserve(&mut self, _: usize) -> Result<(), TryReserveError>; fn shrink_to_fit(&mut self); fn shrink_to(&mut self, _: usize); fn as_slice(&self) -> &[T]; fn into_vec(self) -> Vec<T>; fn len(&self) -> usize; fn is_empty(&self) -> bool; fn drain(&mut self) -> binary_heap_Drain<T>; fn clear(&mut self); }
impl<B: ToOwned> Clone for Cow<B> {  }
impl<K, Q, V> Index<&Q> for BTreeMap<K, V> where K: Borrow<Q> + Ord, Q: Ord { type Output = V; }
impl FromIterator<Box<str>> for Box<str> {  }
impl<T: Ord> Iterator for btree_set_SymmetricDifference<T> { type Item = &T; }
impl<T> Deref for Box<T> { type Target = T; }
impl<T: Ord> Ord for LinkedList<T> {  }
impl Clone for Box<CStr> {  }
impl<T> DoubleEndedIterator for binary_heap_Drain<T> {  }
impl From<&str> for Rc<str> {  }
impl Write for Vec<u8> {  }
impl<T> Borrow<T> for Arc<T> {  }
impl<T> Default for LinkedList<T> {  }
impl<B: ToOwned> Deref for Cow<B> { type Target = B; }
impl From<&mut str> for Box<str> {  }
impl<T> Default for linked_list_IterMut<T> {  }
impl<T, const N: usize> From<[T; N]> for Vec<T> {  }
impl Default for Arc<CStr> {  }
impl<T: Clone> Clone for LinkedList<T> {  }
impl<T> Clone for btree_set_Iter<T> {  }
impl<K, V> IntoIterator for &BTreeMap<K, V> { type Item = (&K, &V); type IntoIter = btree_map_Iter<K, V>; }
impl FromIterator<&str> for String {  }
impl From<Cow<str>> for Box<(dyn Error)> {  }
impl<T> Extend<T> for Vec<T> {  }
impl<W: Write> Write for LineWriter<W> {  }
impl<T> Arc<T> { fn new(_: T) -> Arc<T>; fn new_cyclic<F>(_: F) -> Arc<T> where F: FnOnce(&Weak<T>) -> T; fn new_uninit() -> Arc<MaybeUninit<T>>; fn new_zeroed() -> Arc<MaybeUninit<T>>; fn pin(_: T) -> Pin<Arc<T>>; }
impl<T> Clone for rc_Weak<T> {  }
impl AsRef<str> for string_Drain {  }
impl<K: Ord, V> btree_map_VacantEntry<K, V> { fn key(&self) -> &K; fn into_key(self) -> K; fn insert(self, _: V) -> &mut V; fn insert_entry(self, _: V) -> btree_map_OccupiedEntry<K, V>; }
impl<T> From<Box<T>> for Rc<T> {  }
impl<T> Clone for Weak<T> {  }
impl<T> IntoIterator for &BinaryHeap<T> { type Item = &T; type IntoIter = binary_heap_Iter<T>; }
impl<T> Default for linked_list_IntoIter<T> {  }
impl<T: Ord> Ord for Box<T> {  }
impl From<&CStr> for CString {  }
impl<B> Ord for Cow<B> where B: Ord + ToOwned {  }
impl<T> Iterator for btree_set_IntoIter<T> { type Item = T; }
impl<T: BufRead, U: BufRead> BufRead for Chain<T, U> {  }
impl From<String> for Cow<str> {  }
impl<Args, F: FnMut<Args>> FnMut<Args> for Box<F> {  }
impl<T, const N: usize> From<[T; N]> for LinkedList<T> {  }
impl<T> Iterator for vec_deque_Drain<T> { type Item = T; }
impl<T> Default for Weak<T> {  }
impl DoubleEndedIterator for IntoChars {  }
impl<T> Extend<&T> for Vec<T> {  }
impl<K, V> Default for btree_map_IntoIter<K, V> {  }
impl<T: Error> Error for Arc<T> {  }
impl<T> IntoIterator for LinkedList<T> { type Item = T; type IntoIter = linked_list_IntoIter<T>; }
impl<E: Error> Error for Box<E> {  }
impl From<&mut CStr> for Rc<CStr> {  }
impl<T> ExactSizeIterator for vec_deque_IntoIter<T> {  }
impl<K, V> ExactSizeIterator for btree_map_IterMut<K, V> {  }
impl<T> BTreeSet<T> { fn new() -> BTreeSet<T>; }
impl<T> Box<T> { fn new_in(_: T, _: A) -> Self; fn take(_: Self) -> (T, Box<MaybeUninit<T>>); fn map<U>(_: Self, _: impl FnOnce(T) -> U) -> Box<U>; }
impl<T> ExactSizeIterator for vec_deque_Drain<T> {  }
impl From<Rc<str>> for Rc<[u8]> {  }
impl<T> DoubleEndedIterator for btree_set_Iter<T> {  }
impl AsRef<[u8]> for String {  }
impl<T> From<Cow<[T]>> for Vec<T> where [T]: ToOwned<Owned=Vec<T>> {  }
impl<T, R, F> Iterator for btree_set_ExtractIf<T, R, F> where T: PartialOrd, R: RangeBounds<T>, F: FnMut(&T) -> bool { type Item = T; }
impl<W: Write> LineWriter<W> { fn get_ref(&self) -> &W; }
impl DoubleEndedIterator for string_Drain {  }
impl<T, const N: usize> IntoIterator for Box<[T; N]> { type IntoIter = BoxedArrayIntoIter<T, N>; type Item = T; }
impl<T: Clone> From<&[T]> for Arc<[T]> {  }
impl FromIterator<&str> for Cow<str> {  }
impl<T> Clone for Rc<T> {  }
impl<B: BufRead> Iterator for Split<B> { type Item = Result<Vec<u8>, io_Error>; }
impl<T> Clone for btree_set_Union<T> {  }
impl<T, const N: usize> TryFrom<Rc<[T]>> for Rc<[T; N]> { type Error = Rc<[T]>; }
impl Index<RangeFull> for CString { type Output = CStr; }
impl<K, V> Iterator for btree_map_IntoIter<K, V> { type Item = (K, V); }
impl<T, const N: usize> From<[T; N]> for VecDeque<T> {  }
impl From<Box<str>> for String {  }
impl<E: Error> From<E> for Box<(dyn Error)> {  }
impl<K, V, R, F> Iterator for btree_map_ExtractIf<K, V, R, F> where K: PartialOrd, R: RangeBounds<K>, F: FnMut(&K, &mut V) -> bool { type Item = (K, V); }
impl<T> LinkedList<T> { fn iter(&self) -> linked_list_Iter<T>; fn iter_mut(&mut self) -> linked_list_IterMut<T>; fn is_empty(&self) -> bool; fn len(&self) -> usize; fn clear(&mut self); fn contains(&self, _: &T) -> bool where T: PartialEq<T>; fn front(&self) -> Option<&T>; fn front_mut(&mut self) -> Option<&mut T>; fn back(&self) -> Option<&T>; fn back_mut(&mut self) -> Option<&mut T>; fn push_front(&mut self, _: T); fn push_front_mut(&mut self, _: T) -> &mut T; fn pop_front(&mut self) -> Option<T>; fn push_back(&mut self, _: T); fn push_back_mut(&mut self, _: T) -> &mut T; fn pop_back(&mut self) -> Option<T>; fn split_off(&mut self, _: usize) -> LinkedList<T>; fn extract_if<F>(&mut self, _: F) -> linked_list_ExtractIf<T, F> where F: FnMut(&mut T) -> bool; }
impl<T: Ord> FromIterator<T> for BTreeSet<T> {  }
impl<T> FromIterator<T> for Rc<[T]> {  }
impl<T> Default for btree_set_Iter<T> {  }
impl<T> Arc<T> { fn as_ptr(_: &Self) -> *const T; fn downgrade(_: &Self) -> Weak<T>; fn weak_count(_: &Self) -> usize; fn strong_count(_: &Self) -> usize; fn ptr_eq(_: &Self, _: &Self) -> bool; }
impl<T> IntoIterator for &Box<[T]> { type IntoIter = slice_Iter<T>; type Item = &T; }
impl<T> Default for Vec<T> {  }
impl<R: Read> BufRead for BufReader<R> {  }
impl From<&String> for String {  }
impl<W> Error for IntoInnerError<W> {  }
impl<I: Iterator> Iterator for Splice<I> { type Item = <I as Iterator>::Item; }
impl<K, V> Iterator for btree_map_Values<K, V> { type Item = &V; }
impl<T: fmt_Display> fmt_Display for Rc<T> {  }
impl<T> ToOwned for T where T: Clone { type Owned = T; }
impl Borrow<str> for String {  }
impl<T, I: SliceIndex<[T]>> IndexMut<I> for Vec<T> {  }
impl<T> Default for Box<[T]> {  }
impl<T> Clone for binary_heap_Iter<T> {  }
impl Clone for CString {  }
impl<T> Rc<T> { fn make_mut(_: &mut Self) -> &mut T; }
impl From<&mut str> for Arc<str> {  }
impl<Args, F: AsyncFn<Args>> AsyncFn<Args> for Box<F> {  }
impl<T> Index<usize> for VecDeque<T> { type Output = T; }
impl<K, V> ExactSizeIterator for btree_map_Keys<K, V> {  }
impl Allocator for Global {  }
impl<T> Borrow<T> for Rc<T> {  }
impl<K, V> DoubleEndedIterator for btree_map_IntoValues<K, V> {  }
impl<T> LinkedList<T> { fn new() -> Self; fn append(&mut self, _: &mut Self); }
impl<T> Default for vec_deque_Iter<T> {  }
impl<T: Clone> Clone for VecDeque<T> {  }
impl<R: Read> Iterator for Bytes<R> { type Item = Result<u8, io_Error>; }
impl<I: Iterator> ExactSizeIterator for Splice<I> {  }
impl<T> From<Vec<T>> for Box<[T]> {  }
impl<K, V> DoubleEndedIterator for btree_map_IntoKeys<K, V> {  }
impl<T> DoubleEndedIterator for vec_IntoIter<T> {  }
impl<K, V> Default for Range<K, V> {  }
impl<T: Clone, const N: usize> From<&[T; N]> for Cow<[T]> {  }
impl<T> Vec<T> { fn new() -> Self; fn with_capacity(_: usize) -> Self; fn from_raw_parts(_: *mut T, _: usize, _: usize) -> Self; fn from_parts(_: NonNull<T>, _: usize, _: usize) -> Self; fn from_fn<F>(_: usize, _: F) -> Self where F: FnMut(usize) -> T; fn into_raw_parts(self) -> (*mut T, usize, usize); fn into_parts(self) -> (NonNull<T>, usize, usize); }
impl<R> BufReader<R> { fn get_ref(&self) -> &R; fn get_mut(&mut self) -> &mut R; fn buffer(&self) -> &[u8]; fn capacity(&self) -> usize; fn into_inner(self) -> R; }
impl<T> Default for Rc<[T]> {  }
impl<T> IntoIterator for BTreeSet<T> { type Item = T; type IntoIter = btree_set_IntoIter<T>; }
impl<T> Vec<T> { fn dedup(&mut self); }
impl<K, V> ExactSizeIterator for btree_map_ValuesMut<K, V> {  }
impl<T> AsMut<Vec<T>> for Vec<T> {  }
impl<K, V> DoubleEndedIterator for RangeMut<K, V> {  }
impl<T> Rc<MaybeUninit<T>> { fn assume_init(self) -> Rc<T>; }
impl From<CString> for Arc<CStr> {  }
impl<T> Clone for linked_list_Iter<T> {  }
impl Error for IntoStringError {  }
impl<T: Read, U: Read> Read for Chain<T, U> {  }
impl Rc<(dyn Any)> { fn downcast<T: Any>(self) -> Result<Rc<T>, Self>; }
impl<W> IntoInnerError<W> { fn error(&self) -> &io_Error; fn into_inner(self) -> W; fn into_error(self) -> io_Error; fn into_parts(self) -> (io_Error, W); }
impl<T> From<Vec<T>> for Arc<[T]> {  }
impl<T> BorrowMut<T> for Box<T> {  }
impl<T> Vec<T> { fn with_capacity_in(_: usize, _: A) -> Self; fn push(&mut self, _: T); fn push_mut(&mut self, _: T) -> &mut T; }
impl<K, V> Default for btree_map_Keys<K, V> {  }
impl<T> Vec<T> { fn splice<R, I>(&mut self, _: R, _: I) -> Splice<<I as IntoIterator>::IntoIter> where R: RangeBounds<usize>, I: IntoIterator<Item=T>; fn extract_if<F, R>(&mut self, _: R, _: F) -> vec_ExtractIf<T, F> where F: FnMut(&mut T) -> bool, R: RangeBounds<usize>; }
impl<K, V> Default for btree_map_IntoValues<K, V> {  }
impl FromIterator<char> for Box<str> {  }
impl<T: Clone> Clone for vec_deque_IntoIter<T> {  }
impl<T> DoubleEndedIterator for binary_heap_IntoIter<T> {  }
impl<T> Extend<&T> for LinkedList<T> {  }
impl Clone for TryReserveError {  }
impl<K, V> Default for btree_map_IntoKeys<K, V> {  }
impl<K, V> Default for btree_map_Iter<K, V> {  }
impl<T: Read> Read for Take<T> {  }
impl From<CString> for Cow<CStr> {  }
impl<T> ExactSizeIterator for binary_heap_Iter<T> {  }
impl From<CString> for Vec<u8> {  }
impl<T> FromIterator<T> for Cow<[T]> where T: Clone {  }
impl<W: Wake> From<Arc<W>> for Waker {  }
impl<T> From<Box<T>> for Pin<Box<T>> {  }
impl<K: Ord, V: Ord> Ord for BTreeMap<K, V> {  }
impl fmt_Display for WriterPanicked {  }
impl<T: Clone> From<&[T]> for Vec<T> {  }
impl From<char> for String {  }
impl<T> Clone for btree_set_SymmetricDifference<T> {  }
impl<T> BinaryHeap<T> { fn new() -> BinaryHeap<T>; fn with_capacity(_: usize) -> BinaryHeap<T>; }
impl<T: Clone> ToOwned for [T] { type Owned = Vec<T>; }
impl<T, const N: usize> DoubleEndedIterator for BoxedArrayIntoIter<T, N> {  }
impl<T> From<BinaryHeap<T>> for Vec<T> {  }
impl<W: Write> Write for BufWriter<W> {  }
impl AddAssign for Cow<str> {  }
impl<I: Iterator> Iterator for Box<I> { type Item = <I as Iterator>::Item; }
impl<T> IntoIterator for &Vec<T> { type Item = &T; type IntoIter = slice_Iter<T>; }
impl<I> IndexMut<I> for String where I: SliceIndex<str> {  }
impl Clone for Box<str> {  }
impl<T: Ord> Iterator for btree_set_Intersection<T> { type Item = &T; }
impl<T> Box<[MaybeUninit<T>]> { fn assume_init(self) -> Box<[T]>; }
impl<W: Write> Write for Box<W> {  }
impl<W: Write> BufWriter<W> { fn new(_: W) -> BufWriter<W>; fn with_capacity(_: usize, _: W) -> BufWriter<W>; fn into_inner(self) -> Result<W, IntoInnerError<BufWriter<W>>>; fn into_parts(self) -> (W, Result<Vec<u8>, WriterPanicked>); }
impl<T> DoubleEndedIterator for linked_list_IterMut<T> {  }
impl FromIterator<String> for Box<str> {  }
impl<T> Default for binary_heap_IntoIter<T> {  }
impl<T> Box<T> { fn new(_: T) -> Self; fn new_uninit() -> Box<MaybeUninit<T>>; fn new_zeroed() -> Box<MaybeUninit<T>>; fn pin(_: T) -> Pin<Box<T>>; }
impl<T: PartialOrd> PartialOrd for LinkedList<T> {  }
impl From<Box<CStr>> for CString {  }
impl<T> Iterator for binary_heap_Drain<T> { type Item = T; }
impl<K, V> BTreeMap<K, V> { fn new() -> BTreeMap<K, V>; }
impl<T: Clone> From<&mut [T]> for Rc<[T]> {  }
impl<T> rc_Weak<T> { fn new() -> rc_Weak<T>; }
impl<T: Clone> Clone for vec_IntoIter<T> {  }
impl<I: DoubleEndedIterator> DoubleEndedIterator for Box<I> {  }
impl Deref for String { type Target = str; }
impl From<Vec<NonZero<u8>>> for CString {  }
impl<T> FromIterator<T> for Arc<[T]> {  }
impl<T> IntoIterator for &mut VecDeque<T> { type Item = &mut T; type IntoIter = vec_deque_IterMut<T>; }
impl<T> Weak<T> { fn new() -> Weak<T>; }
impl<T> Default for BTreeSet<T> {  }
impl From<&str> for Box<str> {  }
impl<T: Clone, const N: usize> From<&mut [T; N]> for Vec<T> {  }
impl<K, V> Default for btree_map_IterMut<K, V> {  }
impl Default for Arc<str> {  }
impl Write for VecDeque<u8> {  }
impl<T> Default for linked_list_Iter<T> {  }
impl FromIterator<&char> for String {  }
impl<I: ExactSizeIterator> ExactSizeIterator for Box<I> {  }
impl<T> DoubleEndedIterator for linked_list_IntoIter<T> {  }
impl DerefMut for String {  }
impl FromStr for CString { type Err = NulError; }
impl<T: Ord + Clone> Sub<&BTreeSet<T>> for &BTreeSet<T> { type Output = BTreeSet<T>; }
impl<S: Seek> Seek for Box<S> {  }
impl BufRead for Empty {  }
impl Default for Box<CStr> {  }
impl From<String> for Rc<str> {  }
impl<T: Clone, const N: usize> Clone for BoxedArrayIntoIter<T, N> {  }
impl<T> BorrowMut<[T]> for Vec<T> {  }
impl fmt_Display for TryReserveError {  }
impl<T> rc_Weak<T> { fn from_raw(_: *const T) -> Self; fn into_raw(self) -> *const T; }
impl<K: Ord, V: Default> btree_map_Entry<K, V> { fn or_default(self) -> &mut V; }
impl<K, V> ExactSizeIterator for btree_map_Iter<K, V> {  }
impl FromStr for String { type Err = !; }
impl<T: PartialOrd> PartialOrd for Box<T> {  }
impl TryFrom<CString> for String { type Error = IntoStringError; }
impl<T> FromIterator<T> for LinkedList<T> {  }
impl<T> Weak<T> { fn from_raw(_: *const T) -> Self; fn into_raw(self) -> *const T; }
impl<T: Ord + Clone> BitXor<&BTreeSet<T>> for &BTreeSet<T> { type Output = BTreeSet<T>; }
impl<T> DoubleEndedIterator for vec_Drain<T> {  }
impl<T> Box<T> { fn from_raw(_: *mut T) -> Self; fn from_non_null(_: NonNull<T>) -> Self; fn into_raw(_: Self) -> *mut T; fn into_non_null(_: Self) -> NonNull<T>; }
impl<T> AsRef<[T]> for vec_IntoIter<T> {  }
impl<T, const N: usize> From<[T; N]> for Box<[T]> {  }
impl<T, const N: usize> IntoIterator for &Box<[T; N]> { type IntoIter = slice_Iter<T>; type Item = &T; }
impl<T> Rc<T> { fn from_raw(_: *const T) -> Self; fn into_raw(_: Self) -> *const T; fn increment_strong_count(_: *const T); fn decrement_strong_count(_: *const T); }
impl<T> Default for Pin<Arc<T>> where Arc<T>: Default {  }
impl From<&str> for Cow<str> {  }
impl<Args, F: FnOnce<Args>> FnOnce<Args> for Box<F> { type Output = <F as FnOnce<Args>>::Output; }
impl<K, V> IntoIterator for &mut BTreeMap<K, V> { type Item = (&K, &mut V); type IntoIter = btree_map_IterMut<K, V>; }
impl Iterator for IntoChars { type Item = char; }
impl<T> VecDeque<T> { fn new() -> VecDeque<T>; fn with_capacity(_: usize) -> VecDeque<T>; }
impl<K, V> Clone for btree_map_Iter<K, V> {  }
impl<T> Extend<&T> for VecDeque<T> {  }
impl<T: Ord + Clone> BitAnd<&BTreeSet<T>> for &BTreeSet<T> { type Output = BTreeSet<T>; }
impl<W: Write> BufWriter<W> { fn get_ref(&self) -> &W; fn get_mut(&mut self) -> &mut W; fn buffer(&self) -> &[u8]; fn capacity(&self) -> usize; }
impl From<&CStr> for Rc<CStr> {  }
impl<T, const N: usize> TryFrom<Box<[T]>> for Box<[T; N]> { type Error = Box<[T]>; }
impl<T> DerefMut for Vec<T> {  }
impl<T> DoubleEndedIterator for vec_deque_IntoIter<T> {  }
impl<K, V> DoubleEndedIterator for btree_map_IterMut<K, V> {  }
impl Default for Global {  }
impl<B> From<Cow<B>> for Rc<B> where B: ToOwned, Rc<B>: From<&B> + From<<B as ToOwned>::Owned> {  }
impl<T> Iterator for btree_set_Iter<T> { type Item = &T; }
impl<T: Ord> Extend<T> for BinaryHeap<T> {  }
impl AsMut<str> for String {  }
impl<T: Ord + Clone> BitOr<&BTreeSet<T>> for &BTreeSet<T> { type Output = BTreeSet<T>; }
impl<K, V> BTreeMap<K, V> { fn iter(&self) -> btree_map_Iter<K, V>; fn iter_mut(&mut self) -> btree_map_IterMut<K, V>; fn keys(&self) -> btree_map_Keys<K, V>; fn values(&self) -> btree_map_Values<K, V>; fn values_mut(&mut self) -> btree_map_ValuesMut<K, V>; fn len(&self) -> usize; fn is_empty(&self) -> bool; }
impl<B> PartialOrd for Cow<B> where B: PartialOrd + ToOwned {  }
impl<T> ExactSizeIterator for btree_set_IntoIter<T> {  }
impl<T> DoubleEndedIterator for vec_deque_IterMut<T> {  }
impl<T: Ord> DerefMut for PeekMut<T> {  }
impl<W: Write> LineWriter<W> { fn new(_: W) -> LineWriter<W>; fn with_capacity(_: usize, _: W) -> LineWriter<W>; fn get_mut(&mut self) -> &mut W; fn into_inner(self) -> Result<W, IntoInnerError<LineWriter<W>>>; }
impl Iterator for string_Drain { type Item = char; }
impl<T: Ord> Iterator for btree_set_Difference<T> { type Item = &T; }
impl PartialOrd for CString {  }
impl<T: BufRead> BufRead for Take<T> {  }
impl<T, const N: usize> From<[T; N]> for Arc<[T]> {  }
impl FromIterator<char> for Cow<str> {  }
impl<T, F> Iterator for linked_list_ExtractIf<T, F> where F: FnMut(&mut T) -> bool { type Item = T; }
impl Clone for NulError {  }
impl<T: Ord> Ord for BTreeSet<T> {  }
impl<T> vec_Drain<T> { fn as_slice(&self) -> &[T]; }
impl<T> Vec<T> { fn new_in(_: A) -> Self; fn from_raw_parts_in(_: *mut T, _: usize, _: usize, _: A) -> Self; fn from_parts_in(_: NonNull<T>, _: usize, _: usize, _: A) -> Self; fn into_raw_parts_with_allocator(self) -> (*mut T, usize, usize, A); fn into_parts_with_allocator(self) -> (NonNull<T>, usize, usize, A); fn capacity(&self) -> usize; fn reserve(&mut self, _: usize); fn reserve_exact(&mut self, _: usize); fn try_reserve(&mut self, _: usize) -> Result<(), TryReserveError>; fn try_reserve_exact(&mut self, _: usize) -> Result<(), TryReserveError>; fn shrink_to_fit(&mut self); fn shrink_to(&mut self, _: usize); fn into_boxed_slice(self) -> Box<[T]>; fn truncate(&mut self, _: usize); fn as_slice(&self) -> &[T]; fn as_mut_slice(&mut self) -> &mut [T]; fn as_ptr(&self) -> *const T; fn as_mut_ptr(&mut self) -> *mut T; fn allocator(&self) -> &A; fn set_len(&mut self, _: usize); fn swap_remove(&mut self, _: usize) -> T; fn insert(&mut self, _: usize, _: T); fn insert_mut(&mut self, _: usize, _: T) -> &mut T; fn remove(&mut self, _: usize) -> T; fn try_remove(&mut self, _: usize) -> Option<T>; fn retain<F>(&mut self, _: F) where F: FnMut(&T) -> bool; fn retain_mut<F>(&mut self, _: F) where F: FnMut(&mut T) -> bool; fn dedup_by_key<F, K>(&mut self, _: F) where F: FnMut(&mut T) -> K; fn dedup_by<F>(&mut self, _: F) where F: FnMut(&mut T, &mut T) -> bool; fn pop(&mut self) -> Option<T>; fn pop_if(&mut self, _: impl FnOnce(&mut T) -> bool) -> Option<T>; fn append(&mut self, _: &mut Self); fn drain<R>(&mut self, _: R) -> vec_Drain<T> where R: RangeBounds<usize>; fn clear(&mut self); fn len(&self) -> usize; fn is_empty(&self) -> bool; fn split_off(&mut self, _: usize) -> Self; fn resize_with<F>(&mut self, _: usize, _: F) where F: FnMut() -> T; fn leak(self) -> &mut [T]; fn spare_capacity_mut(&mut self) -> &mut [MaybeUninit<T>]; }
impl<T: Ord> BinaryHeap<T> { fn peek_mut(&mut self) -> Option<PeekMut<T>>; fn pop(&mut self) -> Option<T>; fn push(&mut self, _: T); fn into_sorted_vec(self) -> Vec<T>; fn append(&mut self, _: &mut Self); fn retain<F>(&mut self, _: F) where F: FnMut(&T) -> bool; }
impl Clone for FromVecWithNulError {  }
impl<K: Ord, V> FromIterator<(K, V)> for BTreeMap<K, V> {  }
impl Extend<char> for String {  }
impl<T> DoubleEndedIterator for btree_set_Range<T> {  }
impl<T> IntoIterator for Box<[T]> { type IntoIter = vec_IntoIter<T>; type Item = T; }
impl FromIterator<Cow<str>> for String {  }
impl<T> IntoIterator for &LinkedList<T> { type Item = &T; type IntoIter = linked_list_Iter<T>; }
impl<T> From<VecDeque<T>> for Vec<T> {  }
impl<T: fmt_Display> ToString for T {  }
impl Extend<Box<str>> for String {  }
impl Clone for IntoStringError {  }
impl<T> ExactSizeIterator for vec_deque_IterMut<T> {  }
impl<Args, F: AsyncFnOnce<Args>> AsyncFnOnce<Args> for Box<F> { type Output = <F as AsyncFnOnce<Args>>::Output; type CallOnceFuture = <F as AsyncFnOnce<Args>>::CallOnceFuture; }
impl<T: Ord> Ord for VecDeque<T> {  }
impl<R: Read> BufReader<R> { fn new(_: R) -> BufReader<R>; fn with_capacity(_: usize, _: R) -> BufReader<R>; }
impl<T: Clone> Clone for BTreeSet<T> {  }
impl<K: Ord, V> Extend<(K, V)> for BTreeMap<K, V> {  }
impl string_Drain { fn as_str(&self) -> &str; }
impl<T> Default for btree_set_Range<T> {  }
impl<K, V> Default for RangeMut<K, V> {  }
impl From<&mut str> for String {  }
impl Extend<Cow<str>> for String {  }
impl Allocator for Arc {  }
impl Allocator for Box {  }
impl<B> Default for Cow<B> where B: ToOwned<Owned: Default> {  }
impl<T, I: SliceIndex<[T]>> Index<I> for Vec<T> { type Output = <I as SliceIndex<[T]>>::Output; }
impl Clone for PathBuf {  }
impl From<TryLockError> for io_Error {  }
impl<K, V> OccupiedEntry<K, V> { fn key(&self) -> &K; fn remove_entry(self) -> (K, V); fn get(&self) -> &V; fn get_mut(&mut self) -> &mut V; fn into_mut(self) -> &mut V; fn insert(&mut self, _: V) -> V; fn remove(self) -> V; }
impl<T> Receiver<T> { fn try_recv(&self) -> Result<T, TryRecvError>; fn recv(&self) -> Result<T, RecvError>; fn recv_timeout(&self, _: Duration) -> Result<T, RecvTimeoutError>; fn iter(&self) -> mpsc_Iter<T>; fn try_iter(&self) -> TryIter<T>; }
impl AsRef<Path> for OsStr {  }
impl AddAssign<Duration> for SystemTime {  }
impl<T> Error for TrySendError<T> {  }
impl PartialOrd<PathBuf> for &Path {  }
impl fmt_Display for VarError {  }
impl Sub<Duration> for SystemTime { type Output = SystemTime; }
impl Clone for OpenOptions {  }
impl<K, V> ExactSizeIterator for Iter<K, V> {  }
impl<T> RwLock<T> { fn read(&self) -> LockResult<RwLockReadGuard<T>>; fn try_read(&self) -> TryLockResult<RwLockReadGuard<T>>; fn write(&self) -> LockResult<RwLockWriteGuard<T>>; fn try_write(&self) -> TryLockResult<RwLockWriteGuard<T>>; fn is_poisoned(&self) -> bool; fn clear_poison(&self); fn into_inner(self) -> LockResult<T>; fn get_mut(&mut self) -> LockResult<&mut T>; }
impl BufRead for StdinLock {  }
impl<K, V> ExactSizeIterator for IntoIter<K, V> {  }
impl Stderr { fn lock(&self) -> StderrLock; }
impl Clone for Ancestors {  }
impl<T: AsRef<OsStr>> From<&T> for PathBuf {  }
impl Barrier { fn new(_: usize) -> Barrier; fn wait(&self) -> BarrierWaitResult; }
impl PartialOrd for OsStr {  }
impl PartialOrd<OsStr> for PathBuf {  }
impl<T> Iterator for TryIter<T> { type Item = T; }
impl DirEntry { fn path(&self) -> PathBuf; fn metadata(&self) -> io_Result<Metadata>; fn file_type(&self) -> io_Result<FileType>; fn file_name(&self) -> OsString; }
impl Write for TcpStream {  }
impl From<ChildStdin> for Stdio {  }
impl<K, V> ExactSizeIterator for Values<K, V> {  }
impl<T, S> Iterator for SymmetricDifference<T, S> where S: BuildHasher { type Item = &T; }
impl PartialOrd<PathBuf> for Cow<Path> {  }
impl Allocator for System {  }
impl Read for Stdin {  }
impl PrefixComponent { fn kind(&self) -> Prefix; fn as_os_str(&self) -> &OsStr; }
impl<T, S> Clone for Intersection<T, S> {  }
impl f32 { fn floor(self) -> f32; fn ceil(self) -> f32; fn round(self) -> f32; fn round_ties_even(self) -> f32; fn trunc(self) -> f32; fn fract(self) -> f32; fn mul_add(self, _: f32, _: f32) -> f32; fn div_euclid(self, _: f32) -> f32; fn rem_euclid(self, _: f32) -> f32; fn powi(self, _: i32) -> f32; fn powf(self, _: f32) -> f32; fn sqrt(self) -> f32; fn exp(self) -> f32; fn exp2(self) -> f32; fn ln(self) -> f32; fn log(self, _: f32) -> f32; fn log2(self) -> f32; fn log10(self) -> f32; fn abs_sub(self, _: f32) -> f32; fn cbrt(self) -> f32; fn hypot(self, _: f32) -> f32; fn sin(self) -> f32; fn cos(self) -> f32; fn tan(self) -> f32; fn asin(self) -> f32; fn acos(self) -> f32; fn atan(self) -> f32; fn atan2(self, _: f32) -> f32; fn sin_cos(self) -> (f32, f32); fn exp_m1(self) -> f32; fn ln_1p(self) -> f32; fn sinh(self) -> f32; fn cosh(self) -> f32; fn tanh(self) -> f32; fn asinh(self) -> f32; fn acosh(self) -> f32; fn atanh(self) -> f32; }
impl Ord for Components {  }
impl Clone for ExitStatus {  }
impl Sub<Duration> for Instant { type Output = Instant; }
impl Extend<&OsStr> for OsString {  }
impl Default for Once {  }
impl<K, V> Default for IntoValues<K, V> {  }
impl From<Cow<Path>> for Box<Path> {  }
impl PartialOrd<Path> for Cow<OsStr> {  }
impl Clone for Prefix {  }
impl Clone for RecvError {  }
impl Default for DefaultHasher {  }
impl PartialOrd<Cow<OsStr>> for OsStr {  }
impl<T> Clone for SyncSender<T> {  }
impl<K, V, S> IntoIterator for &mut HashMap<K, V, S> { type Item = (&K, &mut V); type IntoIter = IterMut<K, V>; }
impl Read for &Stdin {  }
impl FromIterator<&OsStr> for OsString {  }
impl From<File> for Stdio {  }
impl IsTerminal for StderrLock {  }
impl Deref for PathBuf { type Target = Path; }
impl<K, V> Iterator for IntoValues<K, V> { type Item = V; }
impl Write for PipeWriter {  }
impl From<&Path> for Arc<Path> {  }
impl PartialOrd<Cow<OsStr>> for &Path {  }
impl fmt_Display for JoinPathsError {  }
impl PartialOrd for Prefix {  }
impl Error for RecvError {  }
impl OsStr { fn new<S: AsRef<OsStr>>(_: &S) -> &OsStr; fn from_encoded_bytes_unchecked(_: &[u8]) -> &Self; fn to_str(&self) -> Option<&str>; fn to_string_lossy(&self) -> Cow<str>; fn to_os_string(&self) -> OsString; fn is_empty(&self) -> bool; fn len(&self) -> usize; fn into_os_string(self: Box<Self>) -> OsString; fn as_encoded_bytes(&self) -> &[u8]; fn make_ascii_lowercase(&mut self); fn make_ascii_uppercase(&mut self); fn to_ascii_lowercase(&self) -> OsString; fn to_ascii_uppercase(&self) -> OsString; fn is_ascii(&self) -> bool; fn eq_ignore_ascii_case<S: AsRef<OsStr>>(&self, _: S) -> bool; fn display(&self) -> os_str_Display; }
impl PartialOrd<&OsStr> for Cow<OsStr> {  }
impl fmt_Display for PanicHookInfo {  }
impl PartialOrd<Path> for OsStr {  }
impl<K> Default for hash_set_Iter<K> {  }
impl<K> Iterator for hash_set_Drain<K> { type Item = K; }
impl PartialOrd<str> for OsString {  }
impl Default for PathBuf {  }
impl<K, V> VacantEntry<K, V> { fn key(&self) -> &K; fn into_key(self) -> K; fn insert(self, _: V) -> &mut V; fn insert_entry(self, _: V) -> OccupiedEntry<K, V>; }
impl<T> IntoIterator for Receiver<T> { type Item = T; type IntoIter = mpsc_IntoIter<T>; }
impl From<&mut Path> for Rc<Path> {  }
impl<T> From<T> for RwLock<T> {  }
impl Clone for Permissions {  }
impl Seek for File {  }
impl<K, V> ExactSizeIterator for ValuesMut<K, V> {  }
impl PartialOrd<&OsStr> for Path {  }
impl<T: Default> Default for Mutex<T> {  }
impl<T, S> Clone for HashSet<T, S> where T: Clone, S: Clone {  }
impl<K, V> Default for IterMut<K, V> {  }
impl<K, V> Clone for Keys<K, V> {  }
impl fmt_Write for OsString {  }
impl From<Cow<Path>> for PathBuf {  }
impl<T> HashSet<T, RandomState> { fn new() -> HashSet<T, RandomState>; fn with_capacity(_: usize) -> HashSet<T, RandomState>; }
impl SystemTime { const UNIX_EPOCH: SystemTime; fn now() -> SystemTime; fn duration_since(&self, _: SystemTime) -> Result<Duration, SystemTimeError>; fn elapsed(&self) -> Result<Duration, SystemTimeError>; fn checked_add(&self, _: Duration) -> Option<SystemTime>; fn checked_sub(&self, _: Duration) -> Option<SystemTime>; }
impl<K, V, S> Extend<(&K, &V)> for HashMap<K, V, S> where S: BuildHasher {  }
impl<T, S> Clone for Union<T, S> {  }
impl From<OsString> for PathBuf {  }
impl Default for ExitCode {  }
impl<K, V> Iterator for IterMut<K, V> { type Item = (&K, &mut V); }
impl Clone for path_Iter {  }
impl From<OsString> for Arc<OsStr> {  }
impl<T, S> HashSet<T, S> { fn with_hasher(_: S) -> HashSet<T, S>; fn with_capacity_and_hasher(_: usize, _: S) -> HashSet<T, S>; }
impl<T, const N: usize> From<[T; N]> for HashSet<T, RandomState> {  }
impl Thread { fn unpark(&self); fn id(&self) -> ThreadId; fn name(&self) -> Option<&str>; }
impl<K, V> ExactSizeIterator for Drain<K, V> {  }
impl Command { fn new<S: AsRef<OsStr>>(_: S) -> Command; fn arg<S: AsRef<OsStr>>(&mut self, _: S) -> &mut Command; fn args<I, S>(&mut self, _: I) -> &mut Command where I: IntoIterator<Item=S>, S: AsRef<OsStr>; fn env<K, V>(&mut self, _: K, _: V) -> &mut Command where K: AsRef<OsStr>, V: AsRef<OsStr>; fn envs<I, K, V>(&mut self, _: I) -> &mut Command where I: IntoIterator<Item=(K, V)>, K: AsRef<OsStr>, V: AsRef<OsStr>; fn env_remove<K: AsRef<OsStr>>(&mut self, _: K) -> &mut Command; fn env_clear(&mut self) -> &mut Command; fn current_dir<P: AsRef<Path>>(&mut self, _: P) -> &mut Command; fn stdin<T: Into<Stdio>>(&mut self, _: T) -> &mut Command; fn stdout<T: Into<Stdio>>(&mut self, _: T) -> &mut Command; fn stderr<T: Into<Stdio>>(&mut self, _: T) -> &mut Command; fn spawn(&mut self) -> io_Result<Child>; fn output(&mut self) -> io_Result<Output>; fn status(&mut self) -> io_Result<ExitStatus>; fn get_program(&self) -> &OsStr; fn get_args(&self) -> CommandArgs; fn get_envs(&self) -> CommandEnvs; fn get_current_dir(&self) -> Option<&Path>; }
impl Write for &Stderr {  }
impl From<&mut OsStr> for Box<OsStr> {  }
impl AsRef<OsStr> for str {  }
impl fmt_Display for SystemTimeError {  }
impl PartialOrd for PrefixComponent {  }
impl Components { fn as_path(&self) -> &Path; }
impl<K, V> ExactSizeIterator for Keys<K, V> {  }
impl<T, S> Clone for Difference<T, S> {  }
impl<T, S> Iterator for Union<T, S> where S: BuildHasher { type Item = &T; }
impl Default for Condvar {  }
impl<T> ScopedJoinHandle<T> { fn thread(&self) -> &Thread; fn join(self) -> thread_Result<T>; fn is_finished(&self) -> bool; }
impl DoubleEndedIterator for path_Iter {  }
impl PartialOrd<PathBuf> for OsString {  }
impl BarrierWaitResult { fn is_leader(&self) -> bool; }
impl PartialOrd<Cow<Path>> for OsStr {  }
impl<K, V, S> HashMap<K, V, S> where S: BuildHasher { fn reserve(&mut self, _: usize); fn try_reserve(&mut self, _: usize) -> Result<(), TryReserveError>; fn shrink_to_fit(&mut self); fn shrink_to(&mut self, _: usize); fn entry(&mut self, _: K) -> Entry<K, V>; fn get<Q>(&self, _: &Q) -> Option<&V> where K: Borrow<Q>; fn get_key_value<Q>(&self, _: &Q) -> Option<(&K, &V)> where K: Borrow<Q>; fn get_disjoint_mut<Q, const N: usize>(&mut self, _: [&Q; N]) -> [Option<&mut V>; N] where K: Borrow<Q>; fn get_disjoint_unchecked_mut<Q, const N: usize>(&mut self, _: [&Q; N]) -> [Option<&mut V>; N] where K: Borrow<Q>; fn contains_key<Q>(&self, _: &Q) -> bool where K: Borrow<Q>; fn get_mut<Q>(&mut self, _: &Q) -> Option<&mut V> where K: Borrow<Q>; fn insert(&mut self, _: K, _: V) -> Option<V>; fn remove<Q>(&mut self, _: &Q) -> Option<V> where K: Borrow<Q>; fn remove_entry<Q>(&mut self, _: &Q) -> Option<(K, V)> where K: Borrow<Q>; }
impl<T> fmt_Display for PoisonError<T> {  }
impl From<PipeWriter> for Stdio {  }
impl Termination for () {  }
impl<T: Clone> Clone for SendError<T> {  }
impl Clone for RandomState {  }
impl<T> From<PoisonError<T>> for sync_TryLockError<T> {  }
impl PartialOrd<OsString> for Path {  }
impl Ord for PathBuf {  }
impl From<&OsStr> for Rc<OsStr> {  }
impl<T> Iterator for mpsc_Iter<T> { type Item = T; }
impl AsRef<Path> for Path {  }
impl<T, S> HashSet<T, S> { fn capacity(&self) -> usize; fn iter(&self) -> hash_set_Iter<T>; fn len(&self) -> usize; fn is_empty(&self) -> bool; fn drain(&mut self) -> hash_set_Drain<T>; fn extract_if<F>(&mut self, _: F) -> hash_set_ExtractIf<T, F> where F: FnMut(&T) -> bool; fn retain<F>(&mut self, _: F) where F: FnMut(&T) -> bool; fn clear(&mut self); fn hasher(&self) -> &S; }
impl PartialOrd<&OsStr> for Cow<Path> {  }
impl OpenOptions { fn new() -> Self; fn read(&mut self, _: bool) -> &mut Self; fn write(&mut self, _: bool) -> &mut Self; fn append(&mut self, _: bool) -> &mut Self; fn truncate(&mut self, _: bool) -> &mut Self; fn create(&mut self, _: bool) -> &mut Self; fn create_new(&mut self, _: bool) -> &mut Self; fn open<P: AsRef<Path>>(&self, _: P) -> io_Result<File>; }
impl<K, F> Iterator for hash_set_ExtractIf<K, F> where F: FnMut(&K) -> bool { type Item = K; }
impl PartialOrd<OsString> for OsStr {  }
impl BuildHasher for RandomState { type Hasher = DefaultHasher; }
impl<T> Default for OnceLock<T> {  }
impl Error for StripPrefixError {  }
impl<T> Error for SendError<T> {  }
impl<T: AsRef<OsStr>> From<&T> for OsString {  }
impl IntoIterator for &PathBuf { type Item = &OsStr; type IntoIter = path_Iter; }
impl PipeWriter { fn try_clone(&self) -> io_Result<Self>; }
impl AsRef<OsStr> for Component {  }
impl AsRef<Path> for String {  }
impl<K> Default for hash_set_IntoIter<K> {  }
impl PartialOrd<&OsStr> for OsString {  }
impl<K, V> ExactSizeIterator for IntoKeys<K, V> {  }
impl AsRef<OsStr> for Components {  }
impl<T> From<T> for OnceLock<T> {  }
impl Prefix { fn is_verbatim(&self) -> bool; }
impl Default for FileTimes {  }
impl<T: fmt_Display> fmt_Display for RwLockReadGuard<T> {  }
impl IndexMut<RangeFull> for OsString {  }
impl Once { fn new() -> Once; fn call_once<F>(&self, _: F) where F: FnOnce(); fn call_once_force<F>(&self, _: F) where F: FnOnce(&OnceState); fn is_completed(&self) -> bool; fn wait(&self); fn wait_force(&self); }
impl PartialOrd<Path> for PathBuf {  }
impl Default for &OsStr {  }
impl Clone for System {  }
impl AsRef<OsStr> for path_Iter {  }
impl<T, F: FnOnce() -> T> DerefMut for LazyLock<T, F> {  }
impl ToSocketAddrs for &[SocketAddr] { type Iter = Cloned<slice_Iter<SocketAddr>>; }
impl<T> DerefMut for MutexGuard<T> {  }
impl<K, V> Default for Iter<K, V> {  }
impl<K> Iterator for hash_set_IntoIter<K> { type Item = K; }
impl f64 { fn floor(self) -> f64; fn ceil(self) -> f64; fn round(self) -> f64; fn round_ties_even(self) -> f64; fn trunc(self) -> f64; fn fract(self) -> f64; fn mul_add(self, _: f64, _: f64) -> f64; fn div_euclid(self, _: f64) -> f64; fn rem_euclid(self, _: f64) -> f64; fn powi(self, _: i32) -> f64; fn powf(self, _: f64) -> f64; fn sqrt(self) -> f64; fn exp(self) -> f64; fn exp2(self) -> f64; fn ln(self) -> f64; fn log(self, _: f64) -> f64; fn log2(self) -> f64; fn log10(self) -> f64; fn abs_sub(self, _: f64) -> f64; fn cbrt(self) -> f64; fn hypot(self, _: f64) -> f64; fn sin(self) -> f64; fn cos(self) -> f64; fn tan(self) -> f64; fn asin(self) -> f64; fn acos(self) -> f64; fn atan(self) -> f64; fn atan2(self, _: f64) -> f64; fn sin_cos(self) -> (f64, f64); fn exp_m1(self) -> f64; fn ln_1p(self) -> f64; fn sinh(self) -> f64; fn cosh(self) -> f64; fn tanh(self) -> f64; fn asinh(self) -> f64; fn acosh(self) -> f64; fn atanh(self) -> f64; }
impl AsRef<OsStr> for PathBuf {  }
impl<T: ToSocketAddrs> ToSocketAddrs for &T { type Iter = <T as ToSocketAddrs>::Iter; }
impl<T> SyncSender<T> { fn send(&self, _: T) -> Result<(), SendError<T>>; fn try_send(&self, _: T) -> Result<(), TrySendError<T>>; }
impl Read for StdinLock {  }
impl Write for &ChildStdin {  }
impl AsRef<Path> for Components {  }
impl<K, V> Default for Values<K, V> {  }
impl DerefMut for OsString {  }
impl PartialOrd<Cow<Path>> for OsString {  }
impl Clone for WaitTimeoutResult {  }
impl<T, F> From<T> for LazyLock<T, F> {  }
impl ToSocketAddrs for String { type Iter = vec_IntoIter<SocketAddr>; }
impl PartialOrd<Cow<Path>> for Path {  }
impl Iterator for ReadDir { type Item = Result<DirEntry, io_Error>; }
impl<T: fmt_Display> fmt_Display for MutexGuard<T> {  }
impl Error for AccessError {  }
impl<T> fmt_Display for TrySendError<T> {  }
impl IsTerminal for Stdout {  }
impl Iterator for Components { type Item = Component; }
impl Default for OsString {  }
impl Read for &File {  }
impl AsciiExt for [u8] { type Owned = Vec<u8>; }
impl Borrow<OsStr> for OsString {  }
impl From<Box<Path>> for PathBuf {  }
impl PartialOrd for Instant {  }
impl ExitCode { const SUCCESS: ExitCode; const FAILURE: ExitCode; }
impl<K, V, S> HashMap<K, V, S> { fn with_hasher(_: S) -> HashMap<K, V, S>; fn with_capacity_and_hasher(_: usize, _: S) -> HashMap<K, V, S>; }
impl Clone for OsString {  }
impl<T> fmt_Display for sync_TryLockError<T> {  }
impl PartialOrd<&Path> for Cow<Path> {  }
impl SubAssign<Duration> for SystemTime {  }
impl<K, V, S> Default for HashMap<K, V, S> where S: Default {  }
impl Permissions { fn readonly(&self) -> bool; fn set_readonly(&mut self, _: bool); }
impl Clone for FileType {  }
impl From<String> for PathBuf {  }
impl PartialOrd<str> for OsStr {  }
impl Add<Duration> for Instant { type Output = Instant; }
impl PartialOrd<PathBuf> for OsStr {  }
impl<T> Mutex<T> { fn lock(&self) -> LockResult<MutexGuard<T>>; fn try_lock(&self) -> TryLockResult<MutexGuard<T>>; fn is_poisoned(&self) -> bool; fn clear_poison(&self); fn get_mut(&mut self) -> LockResult<&mut T>; }
impl fmt_Display for os_str_Display {  }
impl<K, Q, V, S> Index<&Q> for HashMap<K, V, S> where K: Borrow<Q>, S: BuildHasher { type Output = V; }
impl Iterator for Ancestors { type Item = &Path; }
impl FromStr for OsString { type Err = !; }
impl FromStr for PathBuf { type Err = !; }
impl PartialOrd<Cow<Path>> for PathBuf {  }
impl From<&Path> for Box<Path> {  }
impl Read for &TcpStream {  }
impl From<ChildStderr> for Stdio {  }
impl Clone for DefaultHasher {  }
impl SubAssign<Duration> for Instant {  }
impl PartialOrd<&OsStr> for PathBuf {  }
impl SystemTimeError { fn duration(&self) -> Duration; }
impl<K, V, S> IntoIterator for &HashMap<K, V, S> { type Item = (&K, &V); type IntoIter = Iter<K, V>; }
impl PartialOrd for Component {  }
impl<T, S> Iterator for Intersection<T, S> where S: BuildHasher { type Item = &T; }
impl Extend<Cow<OsStr>> for OsString {  }
impl Write for StderrLock {  }
impl PartialOrd<Cow<OsStr>> for PathBuf {  }
impl Default for ExitStatus {  }
impl Clone for Box<Path> {  }
impl Sub for Instant { type Output = Duration; }
impl From<Stdout> for Stdio {  }
impl OnceState { fn is_poisoned(&self) -> bool; }
impl Scope { fn spawn<F, T>(&self, _: F) -> ScopedJoinHandle<T> where F: FnOnce() -> T; }
impl Iterator for ArgsOs { type Item = OsString; }
impl fmt_Display for RecvError {  }
impl IsTerminal for Stdin {  }
impl Iterator for CommandArgs { type Item = &OsStr; }
impl FromIterator<Cow<OsStr>> for OsString {  }
impl DerefMut for PathBuf {  }
impl<K, V> ExactSizeIterator for IntoValues<K, V> {  }
impl fmt_Display for ExitStatus {  }
impl Condvar { fn new() -> Condvar; fn wait<T>(&self, _: MutexGuard<T>) -> LockResult<MutexGuard<T>>; fn wait_while<T, F>(&self, _: MutexGuard<T>, _: F) -> LockResult<MutexGuard<T>> where F: FnMut(&mut T) -> bool; fn wait_timeout_ms<T>(&self, _: MutexGuard<T>, _: u32) -> LockResult<(MutexGuard<T>, bool)>; fn wait_timeout<T>(&self, _: MutexGuard<T>, _: Duration) -> LockResult<(MutexGuard<T>, WaitTimeoutResult)>; fn wait_timeout_while<T, F>(&self, _: MutexGuard<T>, _: Duration, _: F) -> LockResult<(MutexGuard<T>, WaitTimeoutResult)> where F: FnMut(&mut T) -> bool; fn notify_one(&self); fn notify_all(&self); }
impl From<&mut Path> for Arc<Path> {  }
impl PartialOrd<&Path> for Cow<OsStr> {  }
impl Error for JoinPathsError {  }
impl Ord for Prefix {  }
impl<K, V, S> IntoIterator for HashMap<K, V, S> { type Item = (K, V); type IntoIter = IntoIter<K, V>; }
impl ExactSizeIterator for ArgsOs {  }
impl From<RecvError> for TryRecvError {  }
impl<T> Deref for RwLockWriteGuard<T> { type Target = T; }
impl Builder { fn new() -> Builder; fn name(self, _: String) -> Builder; fn stack_size(self, _: usize) -> Builder; fn spawn<F, T>(self, _: F) -> io_Result<JoinHandle<T>> where F: FnOnce() -> T; fn spawn_unchecked<F, T>(self, _: F) -> io_Result<JoinHandle<T>> where F: FnOnce() -> T; }
impl Write for File {  }
impl ExactSizeIterator for CommandArgs {  }
impl PartialOrd<Cow<OsStr>> for &OsStr {  }
impl Clone for Metadata {  }
impl<K> Clone for hash_set_Iter<K> {  }
impl DoubleEndedIterator for ArgsOs {  }
impl<K> ExactSizeIterator for hash_set_Drain<K> {  }
impl Clone for RecvTimeoutError {  }
impl Iterator for Incoming { type Item = Result<TcpStream, io_Error>; }
impl Ord for OsString {  }
impl From<PathBuf> for Cow<Path> {  }
impl<K, V, S> HashMap<K, V, S> { fn capacity(&self) -> usize; fn keys(&self) -> Keys<K, V>; fn into_keys(self) -> IntoKeys<K, V>; fn values(&self) -> Values<K, V>; fn values_mut(&mut self) -> ValuesMut<K, V>; fn into_values(self) -> IntoValues<K, V>; fn iter(&self) -> Iter<K, V>; fn iter_mut(&mut self) -> IterMut<K, V>; fn len(&self) -> usize; fn is_empty(&self) -> bool; fn drain(&mut self) -> Drain<K, V>; fn extract_if<F>(&mut self, _: F) -> ExtractIf<K, V, F> where F: FnMut(&K, &mut V) -> bool; fn retain<F>(&mut self, _: F) where F: FnMut(&K, &mut V) -> bool; fn clear(&mut self); fn hasher(&self) -> &S; }
impl<K, V, S> Extend<(K, V)> for HashMap<K, V, S> where S: BuildHasher {  }
impl<T: fmt_Display> fmt_Display for RwLockWriteGuard<T> {  }
impl OsString { fn new() -> OsString; fn from_encoded_bytes_unchecked(_: Vec<u8>) -> Self; fn as_os_str(&self) -> &OsStr; fn into_encoded_bytes(self) -> Vec<u8>; fn into_string(self) -> Result<String, OsString>; fn push<T: AsRef<OsStr>>(&mut self, _: T); fn with_capacity(_: usize) -> OsString; fn clear(&mut self); fn capacity(&self) -> usize; fn reserve(&mut self, _: usize); fn try_reserve(&mut self, _: usize) -> Result<(), TryReserveError>; fn reserve_exact(&mut self, _: usize); fn try_reserve_exact(&mut self, _: usize) -> Result<(), TryReserveError>; fn shrink_to_fit(&mut self); fn shrink_to(&mut self, _: usize); fn into_boxed_os_str(self) -> Box<OsStr>; fn leak(self) -> &mut OsStr; }
impl RandomState { fn new() -> RandomState; }
impl PartialOrd<Path> for &OsStr {  }
impl<K> Iterator for hash_set_Iter<K> { type Item = &K; }
impl Error for RecvTimeoutError {  }
impl<K, V> Default for Keys<K, V> {  }
impl File { fn open<P: AsRef<Path>>(_: P) -> io_Result<File>; fn create<P: AsRef<Path>>(_: P) -> io_Result<File>; fn create_new<P: AsRef<Path>>(_: P) -> io_Result<File>; fn options() -> OpenOptions; fn sync_all(&self) -> io_Result<()>; fn sync_data(&self) -> io_Result<()>; fn lock(&self) -> io_Result<()>; fn lock_shared(&self) -> io_Result<()>; fn try_lock(&self) -> Result<(), TryLockError>; fn try_lock_shared(&self) -> Result<(), TryLockError>; fn unlock(&self) -> io_Result<()>; fn set_len(&self, _: u64) -> io_Result<()>; fn metadata(&self) -> io_Result<Metadata>; fn try_clone(&self) -> io_Result<File>; fn set_permissions(&self, _: Permissions) -> io_Result<()>; fn set_times(&self, _: FileTimes) -> io_Result<()>; fn set_modified(&self, _: SystemTime) -> io_Result<()>; }
impl From<Box<OsStr>> for OsString {  }
impl Clone for ThreadId {  }
impl From<PathBuf> for Arc<Path> {  }
impl Iterator for VarsOs { type Item = (OsString, OsString); }
impl<T> OnceLock<T> { fn new() -> OnceLock<T>; fn get(&self) -> Option<&T>; fn get_mut(&mut self) -> Option<&mut T>; fn wait(&self) -> &T; fn set(&self, _: T) -> Result<(), T>; fn get_or_init<F>(&self, _: F) -> &T where F: FnOnce() -> T; fn get_mut_or_init<F>(&mut self, _: F) -> &mut T where F: FnOnce() -> T; fn into_inner(self) -> Option<T>; fn take(&mut self) -> Option<T>; }
impl fmt_Display for path_Display {  }
impl UdpSocket { fn bind<A: ToSocketAddrs>(_: A) -> io_Result<UdpSocket>; fn recv_from(&self, _: &mut [u8]) -> io_Result<(usize, SocketAddr)>; fn peek_from(&self, _: &mut [u8]) -> io_Result<(usize, SocketAddr)>; fn send_to<A: ToSocketAddrs>(&self, _: &[u8], _: A) -> io_Result<usize>; fn peer_addr(&self) -> io_Result<SocketAddr>; fn local_addr(&self) -> io_Result<SocketAddr>; fn try_clone(&self) -> io_Result<UdpSocket>; fn set_read_timeout(&self, _: Option<Duration>) -> io_Result<()>; fn set_write_timeout(&self, _: Option<Duration>) -> io_Result<()>; fn read_timeout(&self) -> io_Result<Option<Duration>>; fn write_timeout(&self) -> io_Result<Option<Duration>>; fn set_broadcast(&self, _: bool) -> io_Result<()>; fn broadcast(&self) -> io_Result<bool>; fn set_multicast_loop_v4(&self, _: bool) -> io_Result<()>; fn multicast_loop_v4(&self) -> io_Result<bool>; fn set_multicast_ttl_v4(&self, _: u32) -> io_Result<()>; fn multicast_ttl_v4(&self) -> io_Result<u32>; fn set_multicast_loop_v6(&self, _: bool) -> io_Result<()>; fn multicast_loop_v6(&self) -> io_Result<bool>; fn set_ttl(&self, _: u32) -> io_Result<()>; fn ttl(&self) -> io_Result<u32>; fn join_multicast_v4(&self, _: &Ipv4Addr, _: &Ipv4Addr) -> io_Result<()>; fn join_multicast_v6(&self, _: &Ipv6Addr, _: u32) -> io_Result<()>; fn leave_multicast_v4(&self, _: &Ipv4Addr, _: &Ipv4Addr) -> io_Result<()>; fn leave_multicast_v6(&self, _: &Ipv6Addr, _: u32) -> io_Result<()>; fn take_error(&self) -> io_Result<Option<io_Error>>; fn connect<A: ToSocketAddrs>(&self, _: A) -> io_Result<()>; fn send(&self, _: &[u8]) -> io_Result<usize>; fn recv(&self, _: &mut [u8]) -> io_Result<usize>; fn peek(&self, _: &mut [u8]) -> io_Result<usize>; fn set_nonblocking(&self, _: bool) -> io_Result<()>; }
impl From<PathBuf> for OsString {  }
impl ToOwned for OsStr { type Owned = OsString; }
impl<T, F: FnOnce() -> T> LazyLock<T, F> { fn new(_: F) -> LazyLock<T, F>; fn force_mut(_: &mut LazyLock<T, F>) -> &mut T; fn force(_: &LazyLock<T, F>) -> &T; }
impl From<u8> for ExitCode {  }
impl PartialOrd<OsStr> for &Path {  }
impl<K, V> ExactSizeIterator for IterMut<K, V> {  }
impl From<OsString> for Rc<OsStr> {  }
impl<K, V> Entry<K, V> { fn or_insert(self, _: V) -> &mut V; fn or_insert_with<F: FnOnce() -> V>(self, _: F) -> &mut V; fn or_insert_with_key<F: FnOnce(&K) -> V>(self, _: F) -> &mut V; fn key(&self) -> &K; fn and_modify<F>(self, _: F) -> Self where F: FnOnce(&mut V); fn insert_entry(self, _: V) -> OccupiedEntry<K, V>; }
impl Instant { fn now() -> Instant; fn duration_since(&self, _: Instant) -> Duration; fn checked_duration_since(&self, _: Instant) -> Option<Duration>; fn saturating_duration_since(&self, _: Instant) -> Duration; fn elapsed(&self) -> Duration; fn checked_add(&self, _: Duration) -> Option<Instant>; fn checked_sub(&self, _: Duration) -> Option<Instant>; }
impl DirBuilder { fn new() -> DirBuilder; fn recursive(&mut self, _: bool) -> &mut Self; fn create<P: AsRef<Path>>(&self, _: P) -> io_Result<()>; }
impl From<OsString> for Cow<OsStr> {  }
impl IsTerminal for Stderr {  }
impl From<Cow<OsStr>> for Box<OsStr> {  }
impl AsRef<OsStr> for String {  }
impl Termination for ExitCode {  }
impl Ord for PrefixComponent {  }
impl From<ChildStdout> for Stdio {  }
impl From<&OsString> for Cow<OsStr> {  }
impl<T, S> Extend<&T> for HashSet<T, S> where S: BuildHasher {  }
impl<T, S> Iterator for Difference<T, S> where S: BuildHasher { type Item = &T; }
impl From<&OsStr> for Arc<OsStr> {  }
impl PartialOrd for Path {  }
impl TcpStream { fn connect<A: ToSocketAddrs>(_: A) -> io_Result<TcpStream>; fn connect_timeout(_: &SocketAddr, _: Duration) -> io_Result<TcpStream>; fn peer_addr(&self) -> io_Result<SocketAddr>; fn local_addr(&self) -> io_Result<SocketAddr>; fn shutdown(&self, _: Shutdown) -> io_Result<()>; fn try_clone(&self) -> io_Result<TcpStream>; fn set_read_timeout(&self, _: Option<Duration>) -> io_Result<()>; fn set_write_timeout(&self, _: Option<Duration>) -> io_Result<()>; fn read_timeout(&self) -> io_Result<Option<Duration>>; fn write_timeout(&self) -> io_Result<Option<Duration>>; fn peek(&self, _: &mut [u8]) -> io_Result<usize>; fn set_nodelay(&self, _: bool) -> io_Result<()>; fn nodelay(&self) -> io_Result<bool>; fn set_ttl(&self, _: u32) -> io_Result<()>; fn ttl(&self) -> io_Result<u32>; fn take_error(&self) -> io_Result<Option<io_Error>>; fn set_nonblocking(&self, _: bool) -> io_Result<()>; }
impl IsTerminal for StdoutLock {  }
impl Termination for ! {  }
impl Iterator for Args { type Item = String; }
impl FileType { fn is_dir(&self) -> bool; fn is_file(&self) -> bool; fn is_symlink(&self) -> bool; }
impl Iterator for CommandEnvs { type Item = (&OsStr, Option<&OsStr>); }
impl PartialOrd<Path> for OsString {  }
impl AsRef<Path> for PathBuf {  }
impl From<&mut OsStr> for Rc<OsStr> {  }
impl AsRef<Path> for Cow<OsStr> {  }
impl PartialOrd<Cow<Path>> for &OsStr {  }
impl fmt_Display for StripPrefixError {  }
impl ExactSizeIterator for Args {  }
impl<T> fmt_Display for SendError<T> {  }
impl AsciiExt for u8 { type Owned = u8; }
impl Default for RandomState {  }
impl ExactSizeIterator for CommandEnvs {  }
impl<T> JoinHandle<T> { fn thread(&self) -> &Thread; fn join(self) -> thread_Result<T>; fn is_finished(&self) -> bool; }
impl<T> Clone for Sender<T> {  }
impl<T> From<SendError<T>> for TrySendError<T> {  }
impl Clone for FileTimes {  }
impl<T> Deref for RwLockReadGuard<T> { type Target = T; }
impl From<Stderr> for Stdio {  }
impl PartialOrd<OsString> for &Path {  }
impl TryFrom<&OsStr> for &str { type Error = Utf8Error; }
impl Clone for TryRecvError {  }
impl Write for Stdout {  }
impl PartialOrd<OsString> for &OsStr {  }
impl PartialOrd for SystemTime {  }
impl<T, S> IntoIterator for &HashSet<T, S> { type Item = &T; type IntoIter = hash_set_Iter<T>; }
impl Child { fn kill(&mut self) -> io_Result<()>; fn id(&self) -> u32; fn wait(&mut self) -> io_Result<ExitStatus>; fn try_wait(&mut self) -> io_Result<Option<ExitStatus>>; fn wait_with_output(self) -> io_Result<Output>; }
impl Clone for Components {  }
impl PartialOrd<PathBuf> for Path {  }
impl Path { fn new<S: AsRef<OsStr>>(_: &S) -> &Path; fn as_os_str(&self) -> &OsStr; fn as_mut_os_str(&mut self) -> &mut OsStr; fn to_str(&self) -> Option<&str>; fn to_string_lossy(&self) -> Cow<str>; fn to_path_buf(&self) -> PathBuf; fn is_absolute(&self) -> bool; fn is_relative(&self) -> bool; fn has_root(&self) -> bool; fn parent(&self) -> Option<&Path>; fn ancestors(&self) -> Ancestors; fn file_name(&self) -> Option<&OsStr>; fn strip_prefix<P>(&self, _: P) -> Result<&Path, StripPrefixError> where P: AsRef<Path>; fn trim_prefix<P>(&self, _: P) -> &Path where P: AsRef<Path>; fn starts_with<P: AsRef<Path>>(&self, _: P) -> bool; fn ends_with<P: AsRef<Path>>(&self, _: P) -> bool; fn is_empty(&self) -> bool; fn file_stem(&self) -> Option<&OsStr>; fn file_prefix(&self) -> Option<&OsStr>; fn extension(&self) -> Option<&OsStr>; fn join<P: AsRef<Path>>(&self, _: P) -> PathBuf; fn with_file_name<S: AsRef<OsStr>>(&self, _: S) -> PathBuf; fn with_extension<S: AsRef<OsStr>>(&self, _: S) -> PathBuf; fn with_added_extension<S: AsRef<OsStr>>(&self, _: S) -> PathBuf; fn components(&self) -> Components; fn iter(&self) -> path_Iter; fn display(&self) -> path_Display; fn metadata(&self) -> io_Result<Metadata>; fn symlink_metadata(&self) -> io_Result<Metadata>; fn canonicalize(&self) -> io_Result<PathBuf>; fn read_link(&self) -> io_Result<PathBuf>; fn read_dir(&self) -> io_Result<ReadDir>; fn exists(&self) -> bool; fn try_exists(&self) -> io_Result<bool>; fn is_file(&self) -> bool; fn is_dir(&self) -> bool; fn is_symlink(&self) -> bool; fn into_path_buf(self: Box<Self>) -> PathBuf; }
impl Clone for Instant {  }
impl Default for System {  }
impl<T: Default> Default for LazyLock<T> {  }
impl<K> ExactSizeIterator for hash_set_IntoIter<K> {  }
impl Error for TryRecvError {  }
impl<K, V> Default for IntoIter<K, V> {  }
impl PartialOrd<OsString> for Cow<OsStr> {  }
impl fmt_Display for TryLockError {  }
impl AsRef<OsStr> for Path {  }
impl<K, V> HashMap<K, V, RandomState> { fn new() -> HashMap<K, V, RandomState>; fn with_capacity(_: usize) -> HashMap<K, V, RandomState>; }
impl Add<Duration> for SystemTime { type Output = SystemTime; }
impl<K, V, S> Clone for HashMap<K, V, S> where K: Clone, V: Clone, S: Clone {  }
impl<T> RwLockWriteGuard<T> { fn downgrade(_: Self) -> RwLockReadGuard<T>; }
impl fmt_Display for AccessError {  }
impl PartialOrd<&Path> for PathBuf {  }
impl PanicHookInfo { fn payload(&self) -> &(dyn Any); fn payload_as_str(&self) -> Option<&str>; fn location(&self) -> Option<&Location>; }
impl Clone for VarError {  }
impl<T> Mutex<T> { fn new(_: T) -> Mutex<T>; fn into_inner(self) -> LockResult<T>; }
impl Read for TcpStream {  }
impl<K, V> Iterator for Iter<K, V> { type Item = (&K, &V); }
impl<K, V> Iterator for IntoIter<K, V> { type Item = (K, V); }
impl DoubleEndedIterator for Components {  }
impl Read for ChildStderr {  }
impl<T, S> Clone for SymmetricDifference<T, S> {  }
impl AsRef<OsStr> for OsString {  }
impl From<PathBuf> for Box<Path> {  }
impl Metadata { fn file_type(&self) -> FileType; fn is_dir(&self) -> bool; fn is_file(&self) -> bool; fn is_symlink(&self) -> bool; fn len(&self) -> u64; fn permissions(&self) -> Permissions; fn modified(&self) -> io_Result<SystemTime>; fn accessed(&self) -> io_Result<SystemTime>; fn created(&self) -> io_Result<SystemTime>; }
impl Ord for Instant {  }
impl Error for VarError {  }
impl<K, V> Iterator for Values<K, V> { type Item = &V; }
impl<T> Error for sync_TryLockError<T> {  }
impl Iterator for Vars { type Item = (String, String); }
impl PartialOrd<Cow<Path>> for &Path {  }
impl<T, S> HashSet<T, S> where S: BuildHasher { fn reserve(&mut self, _: usize); fn try_reserve(&mut self, _: usize) -> Result<(), TryReserveError>; fn shrink_to_fit(&mut self); fn shrink_to(&mut self, _: usize); fn difference(&self, _: &HashSet<T, S>) -> Difference<T, S>; fn symmetric_difference(&self, _: &HashSet<T, S>) -> SymmetricDifference<T, S>; fn intersection(&self, _: &HashSet<T, S>) -> Intersection<T, S>; fn union(&self, _: &HashSet<T, S>) -> Union<T, S>; fn contains<Q>(&self, _: &Q) -> bool where T: Borrow<Q>; fn get<Q>(&self, _: &Q) -> Option<&T> where T: Borrow<Q>; fn is_disjoint(&self, _: &HashSet<T, S>) -> bool; fn is_subset(&self, _: &HashSet<T, S>) -> bool; fn is_superset(&self, _: &HashSet<T, S>) -> bool; fn insert(&mut self, _: T) -> bool; fn replace(&mut self, _: T) -> Option<T>; fn remove<Q>(&mut self, _: &Q) -> bool where T: Borrow<Q>; fn take<Q>(&mut self, _: &Q) -> Option<T> where T: Borrow<Q>; }
impl IsTerminal for StdinLock {  }
impl Clone for Component {  }
impl PartialOrd for Components {  }
impl Write for &File {  }
impl AsciiExt for str { type Owned = String; }
impl Ord for OsStr {  }
impl AddAssign<Duration> for Instant {  }
impl<K, V, const N: usize> From<[(K, V); N]> for HashMap<K, V, RandomState> {  }
impl Extend<OsString> for OsString {  }
impl<P: AsRef<Path>> FromIterator<P> for PathBuf {  }
impl Read for &PipeReader {  }
impl From<&mut Path> for Box<Path> {  }
impl PartialOrd<Cow<OsStr>> for Path {  }
impl path_Iter { fn as_path(&self) -> &Path; }
impl Seek for &File {  }
impl<P: AsRef<Path>> Extend<P> for PathBuf {  }
impl PartialOrd<OsStr> for Cow<OsStr> {  }
impl Write for &PipeWriter {  }
impl PartialOrd<PathBuf> for &OsStr {  }
impl Write for &TcpStream {  }
impl Ord for Component {  }
impl FromIterator<OsString> for OsString {  }
impl Read for PipeReader {  }
impl PartialOrd<PathBuf> for Cow<OsStr> {  }
impl From<&Path> for Cow<Path> {  }
impl Read for File {  }
impl<K, V> Default for ValuesMut<K, V> {  }
impl Hasher for DefaultHasher {  }
impl Clone for Output {  }
impl<T> IntoIterator for &Receiver<T> { type Item = T; type IntoIter = mpsc_Iter<T>; }
impl PartialOrd<OsStr> for Path {  }
impl TcpListener { fn bind<A: ToSocketAddrs>(_: A) -> io_Result<TcpListener>; fn local_addr(&self) -> io_Result<SocketAddr>; fn try_clone(&self) -> io_Result<TcpListener>; fn accept(&self) -> io_Result<(TcpStream, SocketAddr)>; fn incoming(&self) -> Incoming; fn set_ttl(&self, _: u32) -> io_Result<()>; fn ttl(&self) -> io_Result<u32>; fn set_only_v6(&self, _: bool) -> io_Result<()>; fn only_v6(&self) -> io_Result<bool>; fn take_error(&self) -> io_Result<Option<io_Error>>; fn set_nonblocking(&self, _: bool) -> io_Result<()>; }
impl AsRef<Path> for Component {  }
impl PartialOrd for OsString {  }
impl Borrow<Path> for PathBuf {  }
impl From<&Path> for Rc<Path> {  }
impl<K, V, S> FromIterator<(K, V)> for HashMap<K, V, S> where S: BuildHasher + Default {  }
impl From<RecvError> for RecvTimeoutError {  }
impl<T: Default> Default for RwLock<T> {  }
impl<T> DerefMut for RwLockWriteGuard<T> {  }
impl<K, V> Iterator for ValuesMut<K, V> { type Item = &mut V; }
impl<T> PoisonError<T> { fn new(_: T) -> PoisonError<T>; fn into_inner(self) -> T; fn get_ref(&self) -> &T; fn get_mut(&mut self) -> &mut T; }
impl Stdio { fn piped() -> Stdio; fn inherit() -> Stdio; fn null() -> Stdio; }
impl Clone for ExitCode {  }
impl<T> From<T> for Mutex<T> {  }
impl Builder { fn spawn_scoped<F, T>(self, _: &Scope, _: F) -> io_Result<ScopedJoinHandle<T>> where F: FnOnce() -> T; }
impl From<&PathBuf> for Cow<Path> {  }
impl ToOwned for Path { type Owned = PathBuf; }
impl<T> Iterator for mpsc_IntoIter<T> { type Item = T; }
impl fmt_Display for RecvTimeoutError {  }
impl IsTerminal for File {  }
impl Write for Stderr {  }
impl<K> ExactSizeIterator for hash_set_Iter<K> {  }
impl FileTimes { fn new() -> Self; fn set_accessed(self, _: SystemTime) -> Self; fn set_modified(self, _: SystemTime) -> Self; }
impl Clone for PrefixComponent {  }
impl Stdout { fn lock(&self) -> StdoutLock; }
impl Read for ChildStdout {  }
impl From<OsString> for Box<OsStr> {  }
impl From<PathBuf> for Rc<Path> {  }
impl ToSocketAddrs for SocketAddr { type Iter = option_IntoIter<SocketAddr>; }
impl Iterator for SplitPaths { type Item = PathBuf; }
impl<T> Sender<T> { fn send(&self, _: T) -> Result<(), SendError<T>>; }
impl<T, S> FromIterator<T> for HashSet<T, S> where S: BuildHasher + Default {  }
impl Clone for SystemTimeError {  }
impl<K, V> Iterator for Drain<K, V> { type Item = (K, V); }
impl AsRef<Path> for OsString {  }
impl WaitTimeoutResult { fn timed_out(&self) -> bool; }
impl From<&OsStr> for Box<OsStr> {  }
impl AsRef<OsStr> for OsStr {  }
impl ToSocketAddrs for SocketAddrV4 { type Iter = option_IntoIter<SocketAddr>; }
impl PartialOrd<&Path> for OsStr {  }
impl Error for SystemTimeError {  }
impl<K, V> Iterator for Keys<K, V> { type Item = &K; }
impl AsRef<Path> for path_Iter {  }
impl<K, V: Default> Entry<K, V> { fn or_default(self) -> &mut V; }
impl<T, F> LazyLock<T, F> { fn get_mut(_: &mut LazyLock<T, F>) -> Option<&mut T>; fn get(_: &LazyLock<T, F>) -> Option<&T>; }
impl ToSocketAddrs for SocketAddrV6 { type Iter = option_IntoIter<SocketAddr>; }
impl<T, S> Extend<T> for HashSet<T, S> where S: BuildHasher {  }
impl<T> LocalKey<T> { fn with<F, R>(&self, _: F) -> R where F: FnOnce(&T) -> R; fn try_with<F, R>(&self, _: F) -> Result<R, AccessError> where F: FnOnce(&T) -> R; }
impl Iterator for path_Iter { type Item = &OsStr; }
impl PartialOrd<OsString> for PathBuf {  }
impl Clone for Box<OsStr> {  }
impl ToSocketAddrs for (IpAddr, u16) { type Iter = option_IntoIter<SocketAddr>; }
impl PartialOrd<OsStr> for Cow<Path> {  }
impl Write for StdoutLock {  }
impl From<Cow<OsStr>> for OsString {  }
impl PathBuf { fn new() -> PathBuf; fn with_capacity(_: usize) -> PathBuf; fn as_path(&self) -> &Path; fn leak(self) -> &mut Path; fn push<P: AsRef<Path>>(&mut self, _: P); fn pop(&mut self) -> bool; fn set_file_name<S: AsRef<OsStr>>(&mut self, _: S); fn set_extension<S: AsRef<OsStr>>(&mut self, _: S) -> bool; fn add_extension<S: AsRef<OsStr>>(&mut self, _: S) -> bool; fn as_mut_os_string(&mut self) -> &mut OsString; fn into_os_string(self) -> OsString; fn into_string(self) -> Result<String, PathBuf>; fn into_boxed_path(self) -> Box<Path>; fn capacity(&self) -> usize; fn clear(&mut self); fn reserve(&mut self, _: usize); fn try_reserve(&mut self, _: usize) -> Result<(), TryReserveError>; fn reserve_exact(&mut self, _: usize); fn try_reserve_exact(&mut self, _: usize) -> Result<(), TryReserveError>; fn shrink_to_fit(&mut self); fn shrink_to(&mut self, _: usize); }
impl From<PipeReader> for Stdio {  }
impl ToSocketAddrs for (Ipv4Addr, u16) { type Iter = option_IntoIter<SocketAddr>; }
impl Clone for StripPrefixError {  }
impl<T, S> Default for HashSet<T, S> where S: Default {  }
impl<T> LocalKey<Cell<T>> { fn set(&self, _: T); fn get(&self) -> T; fn take(&self) -> T where T: Default; fn replace(&self, _: T) -> T; fn update(&self, _: impl FnOnce(T) -> T); }
impl<T> Error for PoisonError<T> {  }
impl PartialOrd for PathBuf {  }
impl From<&mut OsStr> for Arc<OsStr> {  }
impl ToSocketAddrs for (Ipv6Addr, u16) { type Iter = option_IntoIter<SocketAddr>; }
impl Ord for Path {  }
impl<T, S> BitOr<&HashSet<T, S>> for &HashSet<T, S> where T: Clone, S: BuildHasher + Default { type Output = HashSet<T, S>; }
impl Stdin { fn lock(&self) -> StdinLock; fn read_line(&self, _: &mut String) -> io_Result<usize>; fn lines(self) -> Lines<StdinLock>; }
impl PartialOrd<OsStr> for OsString {  }
impl<K, V> Default for IntoKeys<K, V> {  }
impl PipeReader { fn try_clone(&self) -> io_Result<Self>; }
impl ExitStatus { fn success(&self) -> bool; fn code(&self) -> Option<i32>; }
impl ToSocketAddrs for (&str, u16) { type Iter = vec_IntoIter<SocketAddr>; }
impl<T: Termination, E> Termination for Result<T, E> {  }
impl<T, S> BitAnd<&HashSet<T, S>> for &HashSet<T, S> where T: Clone, S: BuildHasher + Default { type Output = HashSet<T, S>; }
impl<T> LocalKey<RefCell<T>> { fn with_borrow<F, R>(&self, _: F) -> R where F: FnOnce(&T) -> R; fn with_borrow_mut<F, R>(&self, _: F) -> R where F: FnOnce(&mut T) -> R; fn set(&self, _: T); fn take(&self) -> T where T: Default; fn replace(&self, _: T) -> T; }
impl Component { fn as_os_str(self) -> &OsStr; }
impl From<String> for OsString {  }
impl From<&OsStr> for Cow<OsStr> {  }
impl ToSocketAddrs for (String, u16) { type Iter = vec_IntoIter<SocketAddr>; }
impl AsRef<Path> for str {  }
impl Clone for SystemTime {  }
impl<T, S> BitXor<&HashSet<T, S>> for &HashSet<T, S> where T: Clone, S: BuildHasher + Default { type Output = HashSet<T, S>; }
impl DoubleEndedIterator for Args {  }
impl<K, V> Iterator for IntoKeys<K, V> { type Item = K; }
impl Clone for Shutdown {  }
impl ToSocketAddrs for str { type Iter = vec_IntoIter<SocketAddr>; }
impl<T: Clone> Clone for OnceLock<T> {  }
impl<T, S> Sub<&HashSet<T, S>> for &HashSet<T, S> where T: Clone, S: BuildHasher + Default { type Output = HashSet<T, S>; }
impl Clone for AccessError {  }
impl Clone for Thread {  }
impl Index<RangeFull> for OsString { type Output = OsStr; }
impl DefaultHasher { fn new() -> DefaultHasher; }
impl PartialOrd<&Path> for OsString {  }
impl Default for Box<OsStr> {  }
impl<T, F: FnOnce() -> T> Deref for LazyLock<T, F> { type Target = T; }
impl IntoIterator for &Path { type Item = &OsStr; type IntoIter = path_Iter; }
impl<T> Deref for MutexGuard<T> { type Target = T; }
impl<K, V> Clone for Iter<K, V> {  }
impl<T> RwLock<T> { fn new(_: T) -> RwLock<T>; }
impl Write for ChildStdin {  }
impl AsciiExt for char { type Owned = char; }
impl Error for TryLockError {  }
impl Ord for SystemTime {  }
impl fmt_Display for TryRecvError {  }
impl<T: Clone> Clone for TrySendError<T> {  }
impl<K, V> Clone for Values<K, V> {  }
impl Deref for OsString { type Target = OsStr; }
impl<K, V, F> Iterator for ExtractIf<K, V, F> where F: FnMut(&K, &mut V) -> bool { type Item = (K, V); }
impl PartialOrd<OsString> for Cow<Path> {  }
impl PartialOrd<Path> for Cow<Path> {  }
impl<T, S> IntoIterator for HashSet<T, S> { type Item = T; type IntoIter = hash_set_IntoIter<T>; }
impl Write for &Stdout {  }
impl PartialOrd<Cow<OsStr>> for OsString {  }
// prelude
// prelude::v1
// prelude::rust_2015
// prelude::rust_2018
// prelude::rust_2021
// prelude::rust_2024
// f32
// f32::consts
// f64
// f64::consts
// thread
// ascii
// collections
// collections::hash_map
// collections::hash_set
// collections::binary_heap
// collections::btree_map
// collections::btree_set
// collections::linked_list
// collections::vec_deque
// env
// env::consts
// error
// ffi
// ffi::c_str
// ffi::os_str
// fs
// hash
// io
// io::prelude
// net
// num
// panic
// path
// process
// sync
// sync::mpsc
// sync::atomic
// time
// task
// alloc
// any
// array
// cell
// char
// clone
// cmp
// convert
// default
// future
// hint
// i8
// i16
// i32
// i64
// i128
// isize
// iter
// marker
// mem
// ops
// option
// pin
// ptr
// range
// range::legacy
// result
// u8
// u16
// u32
// u64
// u128
// usize
// borrow
// boxed
// fmt
// rc
// slice
// str
// string
// vec
// primitive
// core_crate
// core_crate::prelude
// core_crate::prelude::v1
// core_crate::prelude::rust_2015
// core_crate::prelude::rust_2018
// core_crate::prelude::rust_2021
// core_crate::prelude::rust_2024
// core_crate::num
// core_crate::f32
// core_crate::f64
// core_crate::borrow
// core_crate::error
// core_crate::ascii
// core_crate::ffi
// core_crate::ffi::c_str
// core_crate::net
// core_crate::panic
// core_crate::sync
// core_crate::fmt
// core_crate::hash
// core_crate::slice
// core_crate::str
// core_crate::time
// core_crate::task
// core_crate::alloc
// alloc_crate
// alloc_crate::alloc
// alloc_crate::collections
// alloc_crate::ffi
// alloc_crate::ffi::c_str
// alloc_crate::sync
// alloc_crate::task
pub mod prelude { pub mod v1 { pub use crate::Send; pub use crate::Sized; pub use crate::Sync; pub use crate::Unpin; pub use crate::Drop; pub use crate::Fn; pub use crate::FnMut; pub use crate::FnOnce; pub use crate::AsyncFn; pub use crate::AsyncFnMut; pub use crate::AsyncFnOnce; pub use crate::drop; pub use crate::align_of; pub use crate::align_of_val; pub use crate::size_of; pub use crate::size_of_val; pub use crate::AsMut; pub use crate::AsRef; pub use crate::From; pub use crate::Into; pub use crate::DoubleEndedIterator; pub use crate::ExactSizeIterator; pub use crate::Extend; pub use crate::IntoIterator; pub use crate::Iterator; pub use crate::Option; pub use crate::Option::None as None; pub use crate::Option::Some as Some; pub use crate::Result; pub use crate::Result::Err as Err; pub use crate::Result::Ok as Ok; pub use crate::Clone; pub use crate::Copy; pub use crate::Default; pub use crate::Eq; pub use crate::Ord; pub use crate::PartialEq; pub use crate::PartialOrd; pub use crate::ToOwned; pub use crate::Box; pub use crate::String; pub use crate::ToString; pub use crate::Vec; } pub mod rust_2015 { pub use crate::Send; pub use crate::Sized; pub use crate::Sync; pub use crate::Unpin; pub use crate::Drop; pub use crate::Fn; pub use crate::FnMut; pub use crate::FnOnce; pub use crate::AsyncFn; pub use crate::AsyncFnMut; pub use crate::AsyncFnOnce; pub use crate::drop; pub use crate::align_of; pub use crate::align_of_val; pub use crate::size_of; pub use crate::size_of_val; pub use crate::AsMut; pub use crate::AsRef; pub use crate::From; pub use crate::Into; pub use crate::DoubleEndedIterator; pub use crate::ExactSizeIterator; pub use crate::Extend; pub use crate::IntoIterator; pub use crate::Iterator; pub use crate::Option; pub use crate::Option::None as None; pub use crate::Option::Some as Some; pub use crate::Result; pub use crate::Result::Err as Err; pub use crate::Result::Ok as Ok; pub use crate::Clone; pub use crate::Copy; pub use crate::Default; pub use crate::Eq; pub use crate::Ord; pub use crate::PartialEq; pub use crate::PartialOrd; pub use crate::ToOwned; pub use crate::Box; pub use crate::String; pub use crate::ToString; pub use crate::Vec; } pub mod rust_2018 { pub use crate::Send; pub use crate::Sized; pub use crate::Sync; pub use crate::Unpin; pub use crate::Drop; pub use crate::Fn; pub use crate::FnMut; pub use crate::FnOnce; pub use crate::AsyncFn; pub use crate::AsyncFnMut; pub use crate::AsyncFnOnce; pub use crate::drop; pub use crate::align_of; pub use crate::align_of_val; pub use crate::size_of; pub use crate::size_of_val; pub use crate::AsMut; pub use crate::AsRef; pub use crate::From; pub use crate::Into; pub use crate::DoubleEndedIterator; pub use crate::ExactSizeIterator; pub use crate::Extend; pub use crate::IntoIterator; pub use crate::Iterator; pub use crate::Option; pub use crate::Option::None as None; pub use crate::Option::Some as Some; pub use crate::Result; pub use crate::Result::Err as Err; pub use crate::Result::Ok as Ok; pub use crate::Clone; pub use crate::Copy; pub use crate::Default; pub use crate::Eq; pub use crate::Ord; pub use crate::PartialEq; pub use crate::PartialOrd; pub use crate::ToOwned; pub use crate::Box; pub use crate::String; pub use crate::ToString; pub use crate::Vec; } pub mod rust_2021 { pub use crate::Send; pub use crate::Sized; pub use crate::Sync; pub use crate::Unpin; pub use crate::Drop; pub use crate::Fn; pub use crate::FnMut; pub use crate::FnOnce; pub use crate::AsyncFn; pub use crate::AsyncFnMut; pub use crate::AsyncFnOnce; pub use crate::drop; pub use crate::align_of; pub use crate::align_of_val; pub use crate::size_of; pub use crate::size_of_val; pub use crate::AsMut; pub use crate::AsRef; pub use crate::From; pub use crate::Into; pub use crate::DoubleEndedIterator; pub use crate::ExactSizeIterator; pub use crate::Extend; pub use crate::IntoIterator; pub use crate::Iterator; pub use crate::Option; pub use crate::Option::None as None; pub use crate::Option::Some as Some; pub use crate::Result; pub use crate::Result::Err as Err; pub use crate::Result::Ok as Ok; pub use crate::Clone; pub use crate::Copy; pub use crate::Default; pub use crate::Eq; pub use crate::Ord; pub use crate::PartialEq; pub use crate::PartialOrd; pub use crate::ToOwned; pub use crate::Box; pub use crate::String; pub use crate::ToString; pub use crate::Vec; pub use crate::FromIterator; pub use crate::TryFrom; pub use crate::TryInto; } pub mod rust_2024 { pub use crate::Send; pub use crate::Sized; pub use crate::Sync; pub use crate::Unpin; pub use crate::Drop; pub use crate::Fn; pub use crate::FnMut; pub use crate::FnOnce; pub use crate::AsyncFn; pub use crate::AsyncFnMut; pub use crate::AsyncFnOnce; pub use crate::drop; pub use crate::align_of; pub use crate::align_of_val; pub use crate::size_of; pub use crate::size_of_val; pub use crate::AsMut; pub use crate::AsRef; pub use crate::From; pub use crate::Into; pub use crate::DoubleEndedIterator; pub use crate::ExactSizeIterator; pub use crate::Extend; pub use crate::IntoIterator; pub use crate::Iterator; pub use crate::Option; pub use crate::Option::None as None; pub use crate::Option::Some as Some; pub use crate::Result; pub use crate::Result::Err as Err; pub use crate::Result::Ok as Ok; pub use crate::Clone; pub use crate::Copy; pub use crate::Default; pub use crate::Eq; pub use crate::Ord; pub use crate::PartialEq; pub use crate::PartialOrd; pub use crate::ToOwned; pub use crate::Box; pub use crate::String; pub use crate::ToString; pub use crate::Vec; pub use crate::FromIterator; pub use crate::TryFrom; pub use crate::TryInto; pub use crate::Future; pub use crate::IntoFuture; } }
pub mod f32 { pub use crate::DIGITS; pub use crate::EPSILON; pub use crate::INFINITY; pub use crate::MANTISSA_DIGITS; pub use crate::MAX; pub use crate::MAX_10_EXP; pub use crate::MAX_EXP; pub use crate::MIN; pub use crate::MIN_10_EXP; pub use crate::MIN_EXP; pub use crate::MIN_POSITIVE; pub use crate::NAN; pub use crate::NEG_INFINITY; pub use crate::RADIX; pub mod consts { pub use crate::PI; pub use crate::TAU; pub use crate::GOLDEN_RATIO; pub use crate::EULER_GAMMA; pub use crate::FRAC_PI_2; pub use crate::FRAC_PI_3; pub use crate::FRAC_PI_4; pub use crate::FRAC_PI_6; pub use crate::FRAC_PI_8; pub use crate::FRAC_1_PI; pub use crate::FRAC_2_PI; pub use crate::FRAC_2_SQRT_PI; pub use crate::SQRT_2; pub use crate::FRAC_1_SQRT_2; pub use crate::E; pub use crate::LOG2_E; pub use crate::LOG2_10; pub use crate::LOG10_E; pub use crate::LOG10_2; pub use crate::LN_2; pub use crate::LN_10; } }
pub mod f64 { pub use crate::f64_DIGITS as DIGITS; pub use crate::f64_EPSILON as EPSILON; pub use crate::f64_INFINITY as INFINITY; pub use crate::f64_MANTISSA_DIGITS as MANTISSA_DIGITS; pub use crate::f64_MAX as MAX; pub use crate::f64_MAX_10_EXP as MAX_10_EXP; pub use crate::f64_MAX_EXP as MAX_EXP; pub use crate::f64_MIN as MIN; pub use crate::f64_MIN_10_EXP as MIN_10_EXP; pub use crate::f64_MIN_EXP as MIN_EXP; pub use crate::f64_MIN_POSITIVE as MIN_POSITIVE; pub use crate::f64_NAN as NAN; pub use crate::f64_NEG_INFINITY as NEG_INFINITY; pub use crate::f64_RADIX as RADIX; pub mod consts { pub use crate::consts_PI as PI; pub use crate::consts_TAU as TAU; pub use crate::consts_GOLDEN_RATIO as GOLDEN_RATIO; pub use crate::consts_EULER_GAMMA as EULER_GAMMA; pub use crate::consts_FRAC_PI_2 as FRAC_PI_2; pub use crate::consts_FRAC_PI_3 as FRAC_PI_3; pub use crate::consts_FRAC_PI_4 as FRAC_PI_4; pub use crate::consts_FRAC_PI_6 as FRAC_PI_6; pub use crate::consts_FRAC_PI_8 as FRAC_PI_8; pub use crate::consts_FRAC_1_PI as FRAC_1_PI; pub use crate::consts_FRAC_2_PI as FRAC_2_PI; pub use crate::consts_FRAC_2_SQRT_PI as FRAC_2_SQRT_PI; pub use crate::consts_SQRT_2 as SQRT_2; pub use crate::consts_FRAC_1_SQRT_2 as FRAC_1_SQRT_2; pub use crate::consts_E as E; pub use crate::consts_LOG2_10 as LOG2_10; pub use crate::consts_LOG2_E as LOG2_E; pub use crate::consts_LOG10_2 as LOG10_2; pub use crate::consts_LOG10_E as LOG10_E; pub use crate::consts_LN_2 as LN_2; pub use crate::consts_LN_10 as LN_10; } }
pub mod thread { pub use crate::Builder; pub use crate::current; pub use crate::available_parallelism; pub use crate::park_timeout; pub use crate::sleep; pub use crate::panicking; pub use crate::park; pub use crate::park_timeout_ms; pub use crate::sleep_ms; pub use crate::spawn; pub use crate::yield_now; pub use crate::ThreadId; pub use crate::JoinHandle; pub use crate::AccessError; pub use crate::LocalKey; pub use crate::Scope; pub use crate::ScopedJoinHandle; pub use crate::scope; pub use crate::Thread; pub use crate::thread_Result as Result; }
pub mod ascii { pub use crate::EscapeDefault; pub use crate::escape_default; pub use crate::AsciiExt; }
pub mod collections { pub mod hash_map { pub use crate::DefaultHasher; pub use crate::RandomState; pub use crate::HashMap; pub use crate::Iter; pub use crate::IterMut; pub use crate::IntoIter; pub use crate::Keys; pub use crate::Values; pub use crate::Drain; pub use crate::ExtractIf; pub use crate::ValuesMut; pub use crate::IntoKeys; pub use crate::IntoValues; pub use crate::Entry; pub use crate::OccupiedEntry; pub use crate::VacantEntry; } pub mod hash_set { pub use crate::HashSet; pub use crate::hash_set_Iter as Iter; pub use crate::hash_set_IntoIter as IntoIter; pub use crate::hash_set_Drain as Drain; pub use crate::hash_set_ExtractIf as ExtractIf; pub use crate::Intersection; pub use crate::Difference; pub use crate::SymmetricDifference; pub use crate::Union; } pub use crate::TryReserveError; pub use crate::BTreeMap; pub use crate::BTreeSet; pub use crate::BinaryHeap; pub use crate::LinkedList; pub use crate::VecDeque; pub mod binary_heap { pub use crate::BinaryHeap; pub use crate::PeekMut; pub use crate::binary_heap_Iter as Iter; pub use crate::binary_heap_IntoIter as IntoIter; pub use crate::binary_heap_Drain as Drain; } pub mod btree_map { pub use crate::btree_map_Entry as Entry; pub use crate::btree_map_OccupiedEntry as OccupiedEntry; pub use crate::btree_map_VacantEntry as VacantEntry; pub use crate::BTreeMap; pub use crate::btree_map_Iter as Iter; pub use crate::btree_map_IterMut as IterMut; pub use crate::btree_map_IntoIter as IntoIter; pub use crate::btree_map_Keys as Keys; pub use crate::btree_map_Values as Values; pub use crate::btree_map_ValuesMut as ValuesMut; pub use crate::btree_map_IntoKeys as IntoKeys; pub use crate::btree_map_IntoValues as IntoValues; pub use crate::Range; pub use crate::RangeMut; pub use crate::btree_map_ExtractIf as ExtractIf; } pub mod btree_set { pub use crate::BTreeSet; pub use crate::btree_set_Iter as Iter; pub use crate::btree_set_IntoIter as IntoIter; pub use crate::btree_set_Range as Range; pub use crate::btree_set_Difference as Difference; pub use crate::btree_set_SymmetricDifference as SymmetricDifference; pub use crate::btree_set_Intersection as Intersection; pub use crate::btree_set_Union as Union; pub use crate::btree_set_ExtractIf as ExtractIf; } pub mod linked_list { pub use crate::LinkedList; pub use crate::linked_list_Iter as Iter; pub use crate::linked_list_IterMut as IterMut; pub use crate::linked_list_IntoIter as IntoIter; pub use crate::linked_list_ExtractIf as ExtractIf; } pub mod vec_deque { pub use crate::vec_deque_Drain as Drain; pub use crate::vec_deque_IterMut as IterMut; pub use crate::vec_deque_IntoIter as IntoIter; pub use crate::vec_deque_Iter as Iter; pub use crate::VecDeque; } pub use crate::HashMap; pub use crate::HashSet; pub use crate::Bound; }
pub mod env { pub mod consts { pub use crate::ARCH; pub use crate::FAMILY; pub use crate::OS; pub use crate::DLL_PREFIX; pub use crate::DLL_SUFFIX; pub use crate::DLL_EXTENSION; pub use crate::EXE_SUFFIX; pub use crate::EXE_EXTENSION; } pub use crate::current_dir; pub use crate::set_current_dir; pub use crate::Vars; pub use crate::VarsOs; pub use crate::vars; pub use crate::vars_os; pub use crate::var; pub use crate::var_os; pub use crate::VarError; pub use crate::set_var; pub use crate::remove_var; pub use crate::SplitPaths; pub use crate::split_paths; pub use crate::JoinPathsError; pub use crate::join_paths; pub use crate::home_dir; pub use crate::temp_dir; pub use crate::current_exe; pub use crate::Args; pub use crate::ArgsOs; pub use crate::args; pub use crate::args_os; }
pub mod error { pub use crate::Error; }
pub mod ffi { pub mod c_str { pub use crate::FromVecWithNulError; pub use crate::IntoStringError; pub use crate::CString; pub use crate::NulError; pub use crate::CStr; pub use crate::Display; pub use crate::FromBytesUntilNulError; pub use crate::FromBytesWithNulError; } pub mod os_str { pub use crate::OsString; pub use crate::OsStr; pub use crate::os_str_Display as Display; } pub use crate::VaList; pub use crate::c_void; pub use crate::c_char; pub use crate::c_double; pub use crate::c_float; pub use crate::c_int; pub use crate::c_long; pub use crate::c_longlong; pub use crate::c_schar; pub use crate::c_short; pub use crate::c_uchar; pub use crate::c_uint; pub use crate::c_ulong; pub use crate::c_ulonglong; pub use crate::c_ushort; pub use crate::FromBytesUntilNulError; pub use crate::FromBytesWithNulError; pub use crate::FromVecWithNulError; pub use crate::IntoStringError; pub use crate::NulError; pub use crate::CStr; pub use crate::CString; pub use crate::OsStr; pub use crate::OsString; }
pub mod fs { pub use crate::File; pub use crate::TryLockError; pub use crate::Metadata; pub use crate::ReadDir; pub use crate::DirEntry; pub use crate::OpenOptions; pub use crate::FileTimes; pub use crate::Permissions; pub use crate::FileType; pub use crate::DirBuilder; pub use crate::read; pub use crate::read_to_string; pub use crate::write; pub use crate::set_times; pub use crate::set_times_nofollow; pub use crate::remove_file; pub use crate::metadata; pub use crate::symlink_metadata; pub use crate::rename; pub use crate::copy; pub use crate::hard_link; pub use crate::soft_link; pub use crate::read_link; pub use crate::canonicalize; pub use crate::create_dir; pub use crate::create_dir_all; pub use crate::remove_dir; pub use crate::remove_dir_all; pub use crate::read_dir; pub use crate::set_permissions; pub use crate::exists; }
pub mod hash { pub use crate::DefaultHasher; pub use crate::RandomState; pub use crate::SipHasher; pub use crate::Hash; pub use crate::Hasher; pub use crate::BuildHasher; pub use crate::BuildHasherDefault; }
pub mod io { pub mod prelude { pub use crate::BufRead; pub use crate::Read; pub use crate::Seek; pub use crate::Write; } pub use crate::WriterPanicked; pub use crate::io_read_to_string as read_to_string; pub use crate::BufRead; pub use crate::BufReader; pub use crate::BufWriter; pub use crate::Bytes; pub use crate::Chain; pub use crate::Cursor; pub use crate::Empty; pub use crate::io_Error as Error; pub use crate::ErrorKind; pub use crate::IntoInnerError; pub use crate::LineWriter; pub use crate::Lines; pub use crate::Read; pub use crate::Repeat; pub use crate::io_Result as Result; pub use crate::Seek; pub use crate::SeekFrom; pub use crate::Sink; pub use crate::Split; pub use crate::Take; pub use crate::Write; pub use crate::io_copy as copy; pub use crate::empty; pub use crate::repeat; pub use crate::sink; pub use crate::IoSlice; pub use crate::IoSliceMut; pub use crate::PipeReader; pub use crate::PipeWriter; pub use crate::pipe; pub use crate::IsTerminal; pub use crate::Stderr; pub use crate::StderrLock; pub use crate::Stdin; pub use crate::StdinLock; pub use crate::Stdout; pub use crate::StdoutLock; pub use crate::stderr; pub use crate::stdin; pub use crate::stdout; }
pub mod net { pub use crate::AddrParseError; pub use crate::IpAddr; pub use crate::Ipv4Addr; pub use crate::Ipv6Addr; pub use crate::SocketAddr; pub use crate::SocketAddrV4; pub use crate::SocketAddrV6; pub use crate::ToSocketAddrs; pub use crate::Incoming; pub use crate::TcpListener; pub use crate::TcpStream; pub use crate::UdpSocket; pub use crate::Shutdown; }
pub mod num { pub use crate::IntErrorKind; pub use crate::NonZero; pub use crate::Saturating; pub use crate::Wrapping; pub use crate::FpCategory; pub use crate::ParseFloatError; pub use crate::ParseIntError; pub use crate::TryFromIntError; pub use crate::NonZeroI8; pub use crate::NonZeroI16; pub use crate::NonZeroI32; pub use crate::NonZeroI64; pub use crate::NonZeroI128; pub use crate::NonZeroIsize; pub use crate::NonZeroU8; pub use crate::NonZeroU16; pub use crate::NonZeroU32; pub use crate::NonZeroU64; pub use crate::NonZeroU128; pub use crate::NonZeroUsize; }
pub mod panic { pub use crate::PanicInfo; pub use crate::PanicHookInfo; pub use crate::Location; pub use crate::AssertUnwindSafe; pub use crate::RefUnwindSafe; pub use crate::UnwindSafe; pub use crate::set_hook; pub use crate::take_hook; pub use crate::panic_any; pub use crate::catch_unwind; pub use crate::resume_unwind; }
pub mod path { pub use crate::Prefix; pub use crate::is_separator; pub use crate::MAIN_SEPARATOR; pub use crate::MAIN_SEPARATOR_STR; pub use crate::PrefixComponent; pub use crate::Component; pub use crate::Components; pub use crate::path_Iter as Iter; pub use crate::Ancestors; pub use crate::PathBuf; pub use crate::Path; pub use crate::StripPrefixError; pub use crate::path_Display as Display; pub use crate::absolute; }
pub mod process { pub use crate::Child; pub use crate::ChildStdin; pub use crate::ChildStdout; pub use crate::ChildStderr; pub use crate::Command; pub use crate::CommandArgs; pub use crate::CommandEnvs; pub use crate::Output; pub use crate::Stdio; pub use crate::ExitStatus; pub use crate::ExitCode; pub use crate::exit; pub use crate::abort; pub use crate::id; pub use crate::Termination; }
pub mod sync { pub mod mpsc { pub use crate::Receiver; pub use crate::mpsc_Iter as Iter; pub use crate::TryIter; pub use crate::mpsc_IntoIter as IntoIter; pub use crate::Sender; pub use crate::SyncSender; pub use crate::SendError; pub use crate::RecvError; pub use crate::TryRecvError; pub use crate::RecvTimeoutError; pub use crate::TrySendError; pub use crate::channel; pub use crate::sync_channel; } pub use crate::SyncView; pub mod atomic { pub use crate::AtomicBool; pub use crate::AtomicPtr; pub use crate::Ordering; pub use crate::ATOMIC_BOOL_INIT; pub use crate::AtomicI8; pub use crate::AtomicU8; pub use crate::AtomicI16; pub use crate::AtomicU16; pub use crate::AtomicI32; pub use crate::AtomicU32; pub use crate::AtomicI64; pub use crate::AtomicU64; pub use crate::AtomicIsize; pub use crate::AtomicUsize; pub use crate::ATOMIC_ISIZE_INIT; pub use crate::ATOMIC_USIZE_INIT; pub use crate::fence; pub use crate::compiler_fence; pub use crate::spin_loop_hint; } pub use crate::Arc; pub use crate::Weak; pub use crate::Once; pub use crate::OnceState; pub use crate::ONCE_INIT; pub use crate::Barrier; pub use crate::BarrierWaitResult; pub use crate::LazyLock; pub use crate::OnceLock; pub use crate::LockResult; pub use crate::PoisonError; pub use crate::sync_TryLockError as TryLockError; pub use crate::TryLockResult; pub use crate::Mutex; pub use crate::MutexGuard; pub use crate::RwLock; pub use crate::RwLockReadGuard; pub use crate::RwLockWriteGuard; pub use crate::Condvar; pub use crate::WaitTimeoutResult; }
pub mod time { pub use crate::Duration; pub use crate::TryFromFloatSecsError; pub use crate::Instant; pub use crate::SystemTime; pub use crate::SystemTimeError; pub use crate::UNIX_EPOCH; }
pub mod task { pub use crate::Wake; pub use crate::Poll; pub use crate::Context; pub use crate::RawWaker; pub use crate::RawWakerVTable; pub use crate::Waker; }
pub mod alloc { pub use crate::System; pub use crate::Global; pub use crate::alloc; pub use crate::dealloc; pub use crate::realloc; pub use crate::alloc_zeroed; pub use crate::handle_alloc_error; pub use crate::GlobalAlloc; pub use crate::Layout; pub use crate::LayoutErr; pub use crate::LayoutError; pub use crate::AllocError; pub use crate::Allocator; }
pub mod any { pub use crate::Any; pub use crate::TypeId; pub use crate::type_name; pub use crate::type_name_of_val; }
pub mod array { pub use crate::array_IntoIter as IntoIter; pub use crate::array_repeat as repeat; pub use crate::from_fn; pub use crate::from_ref; pub use crate::from_mut; pub use crate::TryFromSliceError; }
pub mod cell { pub use crate::LazyCell; pub use crate::OnceCell; pub use crate::Cell; pub use crate::RefCell; pub use crate::BorrowError; pub use crate::BorrowMutError; pub use crate::Ref; pub use crate::RefMut; pub use crate::UnsafeCell; }
pub mod char { pub use crate::CharTryFromError; pub use crate::ParseCharError; pub use crate::DecodeUtf16; pub use crate::DecodeUtf16Error; pub use crate::char_MAX as MAX; pub use crate::REPLACEMENT_CHARACTER; pub use crate::UNICODE_VERSION; pub use crate::decode_utf16; pub use crate::from_u32; pub use crate::from_u32_unchecked; pub use crate::from_digit; pub use crate::EscapeUnicode; pub use crate::char_EscapeDefault as EscapeDefault; pub use crate::EscapeDebug; pub use crate::ToUppercase; pub use crate::ToTitlecase; pub use crate::ToLowercase; pub use crate::TryFromCharError; }
pub mod clone { pub use crate::Clone; }
pub mod cmp { pub use crate::PartialEq; pub use crate::Eq; pub use crate::cmp_Ordering as Ordering; pub use crate::Reverse; pub use crate::Ord; pub use crate::PartialOrd; pub use crate::min; pub use crate::min_by; pub use crate::min_by_key; pub use crate::max; pub use crate::max_by; pub use crate::max_by_key; }
pub mod convert { pub use crate::identity; pub use crate::AsRef; pub use crate::AsMut; pub use crate::Into; pub use crate::From; pub use crate::TryInto; pub use crate::TryFrom; pub use crate::Infallible; }
pub mod default { pub use crate::Default; }
pub mod future { pub use crate::IntoFuture; pub use crate::Pending; pub use crate::pending; pub use crate::PollFn; pub use crate::poll_fn; pub use crate::Ready; pub use crate::ready; pub use crate::Future; }
pub mod hint { pub use crate::unreachable_unchecked; pub use crate::assert_unchecked; pub use crate::spin_loop; pub use crate::black_box; pub use crate::cold_path; pub use crate::select_unpredictable; }
pub mod i8 { pub use crate::i8_MIN as MIN; pub use crate::i8_MAX as MAX; }
pub mod i16 { pub use crate::i16_MIN as MIN; pub use crate::i16_MAX as MAX; }
pub mod i32 { pub use crate::i32_MIN as MIN; pub use crate::i32_MAX as MAX; }
pub mod i64 { pub use crate::i64_MIN as MIN; pub use crate::i64_MAX as MAX; }
pub mod i128 { pub use crate::i128_MIN as MIN; pub use crate::i128_MAX as MAX; }
pub mod isize { pub use crate::isize_MIN as MIN; pub use crate::isize_MAX as MAX; }
pub mod iter { pub use crate::Cloned; pub use crate::Copied; pub use crate::Flatten; pub use crate::MapWhile; pub use crate::StepBy; pub use crate::chain; pub use crate::zip; pub use crate::iter_Chain as Chain; pub use crate::Cycle; pub use crate::Enumerate; pub use crate::Filter; pub use crate::FilterMap; pub use crate::FlatMap; pub use crate::Fuse; pub use crate::Inspect; pub use crate::Map; pub use crate::Peekable; pub use crate::Rev; pub use crate::Scan; pub use crate::Skip; pub use crate::SkipWhile; pub use crate::iter_Take as Take; pub use crate::TakeWhile; pub use crate::Zip; pub use crate::iter_Empty as Empty; pub use crate::iter_empty as empty; pub use crate::FromFn; pub use crate::iter_from_fn as from_fn; pub use crate::iter_Once as Once; pub use crate::once; pub use crate::OnceWith; pub use crate::once_with; pub use crate::iter_Repeat as Repeat; pub use crate::iter_repeat as repeat; pub use crate::RepeatN; pub use crate::repeat_n; pub use crate::RepeatWith; pub use crate::repeat_with; pub use crate::Successors; pub use crate::successors; pub use crate::FusedIterator; pub use crate::Iterator; pub use crate::DoubleEndedIterator; pub use crate::ExactSizeIterator; pub use crate::Extend; pub use crate::FromIterator; pub use crate::IntoIterator; pub use crate::Product; pub use crate::Sum; }
pub mod marker { pub use crate::Send; pub use crate::Sized; pub use crate::Copy; pub use crate::Sync; pub use crate::PhantomData; pub use crate::Unpin; pub use crate::PhantomPinned; }
pub mod mem { pub use crate::Alignment; pub use crate::ManuallyDrop; pub use crate::MaybeUninit; pub use crate::DropGuard; pub use crate::transmute; pub use crate::forget; pub use crate::size_of; pub use crate::size_of_val; pub use crate::size_of_val_raw; pub use crate::min_align_of; pub use crate::min_align_of_val; pub use crate::align_of; pub use crate::align_of_val; pub use crate::align_of_val_raw; pub use crate::needs_drop; pub use crate::zeroed; pub use crate::uninitialized; pub use crate::swap; pub use crate::take; pub use crate::replace; pub use crate::drop; pub use crate::transmute_copy; pub use crate::Discriminant; pub use crate::discriminant; pub use crate::conjure_zst; }
pub mod ops { pub use crate::Add; pub use crate::Div; pub use crate::Mul; pub use crate::Neg; pub use crate::Rem; pub use crate::Sub; pub use crate::AddAssign; pub use crate::DivAssign; pub use crate::MulAssign; pub use crate::RemAssign; pub use crate::SubAssign; pub use crate::AsyncFn; pub use crate::AsyncFnMut; pub use crate::AsyncFnOnce; pub use crate::BitAnd; pub use crate::BitOr; pub use crate::BitXor; pub use crate::Not; pub use crate::Shl; pub use crate::Shr; pub use crate::BitAndAssign; pub use crate::BitOrAssign; pub use crate::BitXorAssign; pub use crate::ShlAssign; pub use crate::ShrAssign; pub use crate::ControlFlow; pub use crate::Deref; pub use crate::DerefMut; pub use crate::Drop; pub use crate::Fn; pub use crate::FnMut; pub use crate::FnOnce; pub use crate::Index; pub use crate::IndexMut; pub use crate::Bound; pub use crate::RangeBounds; pub use crate::RangeInclusive; pub use crate::RangeToInclusive; pub use crate::ops_Range as Range; pub use crate::RangeFrom; pub use crate::RangeFull; pub use crate::RangeTo; }
pub mod option { pub use crate::Option; pub use crate::option_Iter as Iter; pub use crate::option_IterMut as IterMut; pub use crate::option_IntoIter as IntoIter; }
pub mod pin { pub use crate::Pin; }
pub mod ptr { pub use crate::NonNull; pub use crate::copy_nonoverlapping; pub use crate::ptr_copy as copy; pub use crate::write_bytes; pub use crate::drop_in_place; pub use crate::null; pub use crate::null_mut; pub use crate::without_provenance; pub use crate::dangling; pub use crate::without_provenance_mut; pub use crate::dangling_mut; pub use crate::with_exposed_provenance; pub use crate::with_exposed_provenance_mut; pub use crate::ptr_from_ref as from_ref; pub use crate::ptr_from_mut as from_mut; pub use crate::slice_from_raw_parts; pub use crate::slice_from_raw_parts_mut; pub use crate::ptr_swap as swap; pub use crate::swap_nonoverlapping; pub use crate::ptr_replace as replace; pub use crate::ptr_read as read; pub use crate::read_unaligned; pub use crate::ptr_write as write; pub use crate::write_unaligned; pub use crate::read_volatile; pub use crate::write_volatile; pub use crate::eq; pub use crate::addr_eq; pub use crate::fn_addr_eq; pub use crate::hash; }
pub mod range { pub mod legacy { pub use crate::ops_Range as Range; pub use crate::RangeFrom; pub use crate::RangeInclusive; pub use crate::RangeToInclusive; } pub use crate::RangeFromIter; pub use crate::RangeInclusiveIter; pub use crate::RangeIter; pub use crate::RangeFull; pub use crate::RangeTo; pub use crate::range_Range as Range; pub use crate::range_RangeInclusive as RangeInclusive; pub use crate::range_RangeFrom as RangeFrom; pub use crate::range_RangeToInclusive as RangeToInclusive; }
pub mod result { pub use crate::Result; pub use crate::result_Iter as Iter; pub use crate::result_IterMut as IterMut; pub use crate::result_IntoIter as IntoIter; }
pub mod u8 { pub use crate::u8_MIN as MIN; pub use crate::u8_MAX as MAX; }
pub mod u16 { pub use crate::u16_MIN as MIN; pub use crate::u16_MAX as MAX; }
pub mod u32 { pub use crate::u32_MIN as MIN; pub use crate::u32_MAX as MAX; }
pub mod u64 { pub use crate::u64_MIN as MIN; pub use crate::u64_MAX as MAX; }
pub mod u128 { pub use crate::u128_MIN as MIN; pub use crate::u128_MAX as MAX; }
pub mod usize { pub use crate::usize_MIN as MIN; pub use crate::usize_MAX as MAX; }
pub mod borrow { pub use crate::Borrow; pub use crate::BorrowMut; pub use crate::ToOwned; pub use crate::Cow; }
pub mod boxed { pub use crate::BoxedArrayIntoIter; pub use crate::Box; }
pub mod fmt { pub use crate::fmt_Alignment as Alignment; pub use crate::fmt_Error as Error; pub use crate::NumBuffer; pub use crate::Arguments; pub use crate::fmt_write as write; pub use crate::Binary; pub use crate::Octal; pub use crate::Debug; pub use crate::fmt_Display as Display; pub use crate::DebugList; pub use crate::DebugMap; pub use crate::DebugSet; pub use crate::DebugStruct; pub use crate::DebugTuple; pub use crate::Formatter; pub use crate::fmt_Result as Result; pub use crate::fmt_Write as Write; pub use crate::fmt_FromFn as FromFn; pub use crate::fmt_from_fn as from_fn; pub use crate::LowerExp; pub use crate::UpperExp; pub use crate::LowerHex; pub use crate::Pointer; pub use crate::UpperHex; pub use crate::format; }
pub mod rc { pub use crate::Rc; pub use crate::rc_Weak as Weak; }
pub mod slice { pub use crate::ArrayWindows; pub use crate::EscapeAscii; pub use crate::GetDisjointMutError; pub use crate::SliceIndex; pub use crate::ChunkBy; pub use crate::ChunkByMut; pub use crate::Chunks; pub use crate::Windows; pub use crate::ChunksExact; pub use crate::ChunksExactMut; pub use crate::ChunksMut; pub use crate::slice_Split as Split; pub use crate::SplitMut; pub use crate::slice_Iter as Iter; pub use crate::slice_IterMut as IterMut; pub use crate::RChunks; pub use crate::RChunksExact; pub use crate::RChunksExactMut; pub use crate::RChunksMut; pub use crate::RSplit; pub use crate::RSplitMut; pub use crate::RSplitN; pub use crate::RSplitNMut; pub use crate::SplitN; pub use crate::SplitNMut; pub use crate::SplitInclusive; pub use crate::SplitInclusiveMut; pub use crate::slice_from_mut as from_mut; pub use crate::slice_from_ref as from_ref; pub use crate::from_raw_parts; pub use crate::from_raw_parts_mut; }
pub mod str { pub use crate::EncodeUtf16; pub use crate::SplitAsciiWhitespace; pub use crate::str_SplitInclusive as SplitInclusive; pub use crate::SplitWhitespace; pub use crate::str_Bytes as Bytes; pub use crate::CharIndices; pub use crate::Chars; pub use crate::from_utf8; pub use crate::from_utf8_mut; pub use crate::str_EscapeDebug as EscapeDebug; pub use crate::str_EscapeDefault as EscapeDefault; pub use crate::str_EscapeUnicode as EscapeUnicode; pub use crate::FromStr; pub use crate::Utf8Error; pub use crate::str_Lines as Lines; pub use crate::LinesAny; pub use crate::MatchIndices; pub use crate::RMatchIndices; pub use crate::Matches; pub use crate::RMatches; pub use crate::ParseBoolError; pub use crate::from_utf8_unchecked; pub use crate::from_utf8_unchecked_mut; pub use crate::str_RSplit as RSplit; pub use crate::str_Split as Split; pub use crate::str_RSplitN as RSplitN; pub use crate::str_SplitN as SplitN; pub use crate::RSplitTerminator; pub use crate::SplitTerminator; pub use crate::Utf8Chunk; pub use crate::Utf8Chunks; pub use crate::from_boxed_utf8_unchecked; }
pub mod string { pub use crate::String; pub use crate::FromUtf8Error; pub use crate::FromUtf16Error; pub use crate::ParseError; pub use crate::ToString; pub use crate::IntoChars; pub use crate::string_Drain as Drain; }
pub mod vec { pub use crate::vec_ExtractIf as ExtractIf; pub use crate::Splice; pub use crate::vec_Drain as Drain; pub use crate::vec_IntoIter as IntoIter; pub use crate::Vec; pub use crate::from_elem; }
pub mod primitive {  }
pub mod core_crate { pub mod prelude { pub mod v1 { pub use crate::Copy; pub use crate::Send; pub use crate::Sized; pub use crate::Sync; pub use crate::Unpin; pub use crate::Drop; pub use crate::Fn; pub use crate::FnMut; pub use crate::FnOnce; pub use crate::AsyncFn; pub use crate::AsyncFnMut; pub use crate::AsyncFnOnce; pub use crate::drop; pub use crate::align_of; pub use crate::align_of_val; pub use crate::size_of; pub use crate::size_of_val; pub use crate::Clone; pub use crate::Eq; pub use crate::Ord; pub use crate::PartialEq; pub use crate::PartialOrd; pub use crate::AsMut; pub use crate::AsRef; pub use crate::From; pub use crate::Into; pub use crate::Default; pub use crate::DoubleEndedIterator; pub use crate::ExactSizeIterator; pub use crate::Extend; pub use crate::IntoIterator; pub use crate::Iterator; pub use crate::Option; pub use crate::Option::None as None; pub use crate::Option::Some as Some; pub use crate::Result; pub use crate::Result::Err as Err; pub use crate::Result::Ok as Ok; } pub mod rust_2015 { pub use crate::Copy; pub use crate::Send; pub use crate::Sized; pub use crate::Sync; pub use crate::Unpin; pub use crate::Drop; pub use crate::Fn; pub use crate::FnMut; pub use crate::FnOnce; pub use crate::AsyncFn; pub use crate::AsyncFnMut; pub use crate::AsyncFnOnce; pub use crate::drop; pub use crate::align_of; pub use crate::align_of_val; pub use crate::size_of; pub use crate::size_of_val; pub use crate::Clone; pub use crate::Eq; pub use crate::Ord; pub use crate::PartialEq; pub use crate::PartialOrd; pub use crate::AsMut; pub use crate::AsRef; pub use crate::From; pub use crate::Into; pub use crate::Default; pub use crate::DoubleEndedIterator; pub use crate::ExactSizeIterator; pub use crate::Extend; pub use crate::IntoIterator; pub use crate::Iterator; pub use crate::Option; pub use crate::Option::None as None; pub use crate::Option::Some as Some; pub use crate::Result; pub use crate::Result::Err as Err; pub use crate::Result::Ok as Ok; } pub mod rust_2018 { pub use crate::Copy; pub use crate::Send; pub use crate::Sized; pub use crate::Sync; pub use crate::Unpin; pub use crate::Drop; pub use crate::Fn; pub use crate::FnMut; pub use crate::FnOnce; pub use crate::AsyncFn; pub use crate::AsyncFnMut; pub use crate::AsyncFnOnce; pub use crate::drop; pub use crate::align_of; pub use crate::align_of_val; pub use crate::size_of; pub use crate::size_of_val; pub use crate::Clone; pub use crate::Eq; pub use crate::Ord; pub use crate::PartialEq; pub use crate::PartialOrd; pub use crate::AsMut; pub use crate::AsRef; pub use crate::From; pub use crate::Into; pub use crate::Default; pub use crate::DoubleEndedIterator; pub use crate::ExactSizeIterator; pub use crate::Extend; pub use crate::IntoIterator; pub use crate::Iterator; pub use crate::Option; pub use crate::Option::None as None; pub use crate::Option::Some as Some; pub use crate::Result; pub use crate::Result::Err as Err; pub use crate::Result::Ok as Ok; } pub mod rust_2021 { pub use crate::FromIterator; pub use crate::TryFrom; pub use crate::TryInto; pub use crate::Copy; pub use crate::Send; pub use crate::Sized; pub use crate::Sync; pub use crate::Unpin; pub use crate::Drop; pub use crate::Fn; pub use crate::FnMut; pub use crate::FnOnce; pub use crate::AsyncFn; pub use crate::AsyncFnMut; pub use crate::AsyncFnOnce; pub use crate::drop; pub use crate::align_of; pub use crate::align_of_val; pub use crate::size_of; pub use crate::size_of_val; pub use crate::Clone; pub use crate::Eq; pub use crate::Ord; pub use crate::PartialEq; pub use crate::PartialOrd; pub use crate::AsMut; pub use crate::AsRef; pub use crate::From; pub use crate::Into; pub use crate::Default; pub use crate::DoubleEndedIterator; pub use crate::ExactSizeIterator; pub use crate::Extend; pub use crate::IntoIterator; pub use crate::Iterator; pub use crate::Option; pub use crate::Option::None as None; pub use crate::Option::Some as Some; pub use crate::Result; pub use crate::Result::Err as Err; pub use crate::Result::Ok as Ok; } pub mod rust_2024 { pub use crate::FromIterator; pub use crate::TryFrom; pub use crate::TryInto; pub use crate::Future; pub use crate::IntoFuture; pub use crate::Copy; pub use crate::Send; pub use crate::Sized; pub use crate::Sync; pub use crate::Unpin; pub use crate::Drop; pub use crate::Fn; pub use crate::FnMut; pub use crate::FnOnce; pub use crate::AsyncFn; pub use crate::AsyncFnMut; pub use crate::AsyncFnOnce; pub use crate::drop; pub use crate::align_of; pub use crate::align_of_val; pub use crate::size_of; pub use crate::size_of_val; pub use crate::Clone; pub use crate::Eq; pub use crate::Ord; pub use crate::PartialEq; pub use crate::PartialOrd; pub use crate::AsMut; pub use crate::AsRef; pub use crate::From; pub use crate::Into; pub use crate::Default; pub use crate::DoubleEndedIterator; pub use crate::ExactSizeIterator; pub use crate::Extend; pub use crate::IntoIterator; pub use crate::Iterator; pub use crate::Option; pub use crate::Option::None as None; pub use crate::Option::Some as Some; pub use crate::Result; pub use crate::Result::Err as Err; pub use crate::Result::Ok as Ok; } } pub mod num { pub use crate::IntErrorKind; pub use crate::ParseIntError; pub use crate::TryFromIntError; pub use crate::ParseFloatError; pub use crate::NonZero; pub use crate::NonZeroI8; pub use crate::NonZeroI16; pub use crate::NonZeroI32; pub use crate::NonZeroI64; pub use crate::NonZeroI128; pub use crate::NonZeroIsize; pub use crate::NonZeroU8; pub use crate::NonZeroU16; pub use crate::NonZeroU32; pub use crate::NonZeroU64; pub use crate::NonZeroU128; pub use crate::NonZeroUsize; pub use crate::Saturating; pub use crate::Wrapping; pub use crate::FpCategory; } pub mod f32 { pub use crate::f32::consts as consts; pub use crate::RADIX; pub use crate::MANTISSA_DIGITS; pub use crate::DIGITS; pub use crate::EPSILON; pub use crate::MIN; pub use crate::MIN_POSITIVE; pub use crate::MAX; pub use crate::MIN_EXP; pub use crate::MAX_EXP; pub use crate::MIN_10_EXP; pub use crate::MAX_10_EXP; pub use crate::NAN; pub use crate::INFINITY; pub use crate::NEG_INFINITY; } pub mod f64 { pub use crate::f64::consts as consts; pub use crate::f64_RADIX as RADIX; pub use crate::f64_MANTISSA_DIGITS as MANTISSA_DIGITS; pub use crate::f64_DIGITS as DIGITS; pub use crate::f64_EPSILON as EPSILON; pub use crate::f64_MIN as MIN; pub use crate::f64_MIN_POSITIVE as MIN_POSITIVE; pub use crate::f64_MAX as MAX; pub use crate::f64_MIN_EXP as MIN_EXP; pub use crate::f64_MAX_EXP as MAX_EXP; pub use crate::f64_MIN_10_EXP as MIN_10_EXP; pub use crate::f64_MAX_10_EXP as MAX_10_EXP; pub use crate::f64_NAN as NAN; pub use crate::f64_INFINITY as INFINITY; pub use crate::f64_NEG_INFINITY as NEG_INFINITY; } pub use crate::hint; pub use crate::mem; pub use crate::ptr; pub mod borrow { pub use crate::Borrow; pub use crate::BorrowMut; } pub use crate::clone; pub use crate::cmp; pub use crate::convert; pub use crate::default; pub mod error { pub use crate::Error; } pub use crate::marker; pub use crate::ops; pub use crate::any; pub use crate::array; pub mod ascii { pub use crate::EscapeDefault; pub use crate::escape_default; } pub use crate::cell; pub use crate::char; pub mod ffi { pub mod c_str { pub use crate::CStr; pub use crate::FromBytesWithNulError; pub use crate::FromBytesUntilNulError; pub use crate::Display; } pub use crate::CStr; pub use crate::FromBytesUntilNulError; pub use crate::FromBytesWithNulError; pub use crate::VaList; pub use crate::c_char; pub use crate::c_double; pub use crate::c_float; pub use crate::c_int; pub use crate::c_long; pub use crate::c_longlong; pub use crate::c_schar; pub use crate::c_short; pub use crate::c_uchar; pub use crate::c_uint; pub use crate::c_ulong; pub use crate::c_ulonglong; pub use crate::c_ushort; pub use crate::c_void; } pub use crate::iter; pub mod net { pub use crate::IpAddr; pub use crate::Ipv4Addr; pub use crate::Ipv6Addr; pub use crate::AddrParseError; pub use crate::SocketAddr; pub use crate::SocketAddrV4; pub use crate::SocketAddrV6; } pub use crate::option; pub mod panic { pub use crate::Location; pub use crate::panic_PanicInfo as PanicInfo; pub use crate::PanicMessage; pub use crate::AssertUnwindSafe; pub use crate::RefUnwindSafe; pub use crate::UnwindSafe; } pub use crate::pin; pub use crate::range; pub use crate::result; pub mod sync { pub use crate::sync::atomic as atomic; pub use crate::SyncView; } pub mod fmt { pub use crate::fmt_Alignment as Alignment; pub use crate::NumBuffer; pub use crate::DebugList; pub use crate::DebugMap; pub use crate::DebugSet; pub use crate::DebugStruct; pub use crate::DebugTuple; pub use crate::fmt_FromFn as FromFn; pub use crate::fmt_from_fn as from_fn; pub use crate::fmt_Result as Result; pub use crate::fmt_Error as Error; pub use crate::fmt_Write as Write; pub use crate::Formatter; pub use crate::Arguments; pub use crate::Debug; pub use crate::fmt_Display as Display; pub use crate::Octal; pub use crate::Binary; pub use crate::LowerHex; pub use crate::UpperHex; pub use crate::Pointer; pub use crate::LowerExp; pub use crate::UpperExp; pub use crate::fmt_write as write; } pub mod hash { pub use crate::SipHasher; pub use crate::Hash; pub use crate::Hasher; pub use crate::BuildHasher; pub use crate::BuildHasherDefault; } pub mod slice { pub use crate::EscapeAscii; pub use crate::SliceIndex; pub use crate::ArrayWindows; pub use crate::ChunkBy; pub use crate::ChunkByMut; pub use crate::Chunks; pub use crate::ChunksMut; pub use crate::Windows; pub use crate::ChunksExact; pub use crate::ChunksExactMut; pub use crate::slice_Iter as Iter; pub use crate::slice_IterMut as IterMut; pub use crate::RChunks; pub use crate::RChunksExact; pub use crate::RChunksExactMut; pub use crate::RChunksMut; pub use crate::RSplit; pub use crate::RSplitMut; pub use crate::RSplitN; pub use crate::RSplitNMut; pub use crate::slice_Split as Split; pub use crate::SplitMut; pub use crate::SplitN; pub use crate::SplitNMut; pub use crate::SplitInclusive; pub use crate::SplitInclusiveMut; pub use crate::slice_from_mut as from_mut; pub use crate::slice_from_ref as from_ref; pub use crate::from_raw_parts; pub use crate::from_raw_parts_mut; pub use crate::GetDisjointMutError; } pub mod str { pub use crate::from_utf8; pub use crate::from_utf8_unchecked; pub use crate::from_utf8_mut; pub use crate::from_utf8_unchecked_mut; pub use crate::ParseBoolError; pub use crate::Utf8Error; pub use crate::EncodeUtf16; pub use crate::LinesAny; pub use crate::SplitAsciiWhitespace; pub use crate::str_SplitInclusive as SplitInclusive; pub use crate::str_Bytes as Bytes; pub use crate::CharIndices; pub use crate::Chars; pub use crate::str_Lines as Lines; pub use crate::SplitWhitespace; pub use crate::str_EscapeDebug as EscapeDebug; pub use crate::str_EscapeDefault as EscapeDefault; pub use crate::str_EscapeUnicode as EscapeUnicode; pub use crate::MatchIndices; pub use crate::RMatchIndices; pub use crate::Matches; pub use crate::RMatches; pub use crate::str_RSplit as RSplit; pub use crate::RSplitTerminator; pub use crate::str_Split as Split; pub use crate::SplitTerminator; pub use crate::str_RSplitN as RSplitN; pub use crate::str_SplitN as SplitN; pub use crate::Utf8Chunk; pub use crate::Utf8Chunks; pub use crate::FromStr; } pub mod time { pub use crate::Duration; pub use crate::TryFromFloatSecsError; } pub use crate::future; pub mod task { pub use crate::Poll; pub use crate::Context; pub use crate::RawWaker; pub use crate::RawWakerVTable; pub use crate::Waker; } pub mod alloc { pub use crate::GlobalAlloc; pub use crate::Layout; pub use crate::LayoutErr; pub use crate::LayoutError; pub use crate::AllocError; pub use crate::Allocator; } pub use crate::primitive; pub use crate::i8; pub use crate::i16; pub use crate::i32; pub use crate::i64; pub use crate::isize; pub use crate::u8; pub use crate::u16; pub use crate::u32; pub use crate::u64; pub use crate::usize; pub use crate::i128; pub use crate::u128; }
pub mod alloc_crate { pub mod alloc { pub use crate::Global; pub use crate::alloc; pub use crate::dealloc; pub use crate::realloc; pub use crate::alloc_zeroed; pub use crate::handle_alloc_error; pub use crate::GlobalAlloc; pub use crate::Layout; pub use crate::LayoutErr; pub use crate::LayoutError; pub use crate::AllocError; pub use crate::Allocator; } pub use crate::borrow; pub use crate::boxed; pub mod collections { pub use crate::collections::binary_heap as binary_heap; pub use crate::collections::linked_list as linked_list; pub use crate::collections::vec_deque as vec_deque; pub use crate::collections::btree_map as btree_map; pub use crate::collections::btree_set as btree_set; pub use crate::BinaryHeap; pub use crate::BTreeMap; pub use crate::BTreeSet; pub use crate::LinkedList; pub use crate::VecDeque; pub use crate::TryReserveError; } pub mod ffi { pub mod c_str { pub use crate::CString; pub use crate::NulError; pub use crate::FromVecWithNulError; pub use crate::IntoStringError; } pub use crate::CString; pub use crate::FromVecWithNulError; pub use crate::IntoStringError; pub use crate::NulError; } pub use crate::fmt; pub use crate::slice; pub use crate::str; pub use crate::string; pub mod sync { pub use crate::Arc; pub use crate::Weak; } pub mod task { pub use crate::Wake; } pub use crate::vec; pub use crate::rc; }
