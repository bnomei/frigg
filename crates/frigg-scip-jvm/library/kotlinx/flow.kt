package kotlinx.coroutines.flow

import kotlin.coroutines.CoroutineContext
import kotlin.reflect.KClass
import kotlin.time.Duration
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.channels.*

fun interface FlowCollector<in T> { suspend fun emit(value: T) }
interface Flow<out T> { suspend fun collect(collector: FlowCollector<T>) }
interface SharedFlow<out T> : Flow<T> { val replayCache: List<T> }
interface MutableSharedFlow<T> : SharedFlow<T>, FlowCollector<T> { val subscriptionCount: StateFlow<Int>; fun tryEmit(value: T): Boolean; fun resetReplayCache() }
interface StateFlow<out T> : SharedFlow<T> { val value: T }
interface MutableStateFlow<T> : StateFlow<T>, MutableSharedFlow<T> { override var value: T; fun compareAndSet(expect: T, update: T): Boolean }
enum class SharingCommand { START, STOP, STOP_AND_RESET_REPLAY_CACHE }
fun interface SharingStarted { fun command(subscriptionCount: StateFlow<Int>): Flow<SharingCommand>; companion object { val Eagerly: SharingStarted; val Lazily: SharingStarted; fun WhileSubscribed(stopTimeoutMillis: Long = 0, replayExpirationMillis: Long = 0): SharingStarted } }
fun <T> MutableStateFlow(value: T): MutableStateFlow<T>
fun <T> MutableSharedFlow(replay: Int = 0, extraBufferCapacity: Int = 0, onBufferOverflow: BufferOverflow = BufferOverflow.SUSPEND): MutableSharedFlow<T>
fun <T> MutableStateFlow<T>.asStateFlow(): StateFlow<T>
fun <T> MutableSharedFlow<T>.asSharedFlow(): SharedFlow<T>
fun <T> MutableStateFlow<T>.update(function: (T) -> T)
fun <T> MutableStateFlow<T>.updateAndGet(function: (T) -> T): T
fun <T> MutableStateFlow<T>.getAndUpdate(function: (T) -> T): T
fun <T> flow(block: suspend FlowCollector<T>.() -> Unit): Flow<T>
fun <T> channelFlow(block: suspend ProducerScope<T>.() -> Unit): Flow<T>
fun <T> callbackFlow(block: suspend ProducerScope<T>.() -> Unit): Flow<T>
fun <T> flowOf(value: T): Flow<T>
fun <T> flowOf(vararg elements: T): Flow<T>
fun <T> emptyFlow(): Flow<T>
fun <T> Iterable<T>.asFlow(): Flow<T>
fun <T> Sequence<T>.asFlow(): Flow<T>
fun <T> (() -> T).asFlow(): Flow<T>
fun <T> (suspend () -> T).asFlow(): Flow<T>
fun <T> Iterator<T>.asFlow(): Flow<T>
fun <T> Array<T>.asFlow(): Flow<T>
fun IntRange.asFlow(): Flow<Int>
fun LongRange.asFlow(): Flow<Long>
fun <T> ReceiveChannel<T>.receiveAsFlow(): Flow<T>
fun <T> ReceiveChannel<T>.consumeAsFlow(): Flow<T>
suspend fun Flow<*>.collect()
suspend fun <T> Flow<T>.collect(action: suspend (value: T) -> Unit)
suspend fun <T> Flow<T>.collectIndexed(action: suspend (index: Int, value: T) -> Unit)
suspend fun <T> Flow<T>.collectLatest(action: suspend (value: T) -> Unit)
suspend fun <T> FlowCollector<T>.emitAll(flow: Flow<T>)
suspend fun <T> FlowCollector<T>.emitAll(channel: ReceiveChannel<T>)
fun <T> Flow<T>.launchIn(scope: CoroutineScope): Job
fun <T, R> Flow<T>.map(transform: suspend (value: T) -> R): Flow<R>
fun <T, R> Flow<T>.mapLatest(transform: suspend (value: T) -> R): Flow<R>
fun <T, R : Any> Flow<T>.mapNotNull(transform: suspend (value: T) -> R?): Flow<R>
fun <T> Flow<T>.filter(predicate: suspend (T) -> Boolean): Flow<T>
fun <T> Flow<T>.filterNot(predicate: suspend (T) -> Boolean): Flow<T>
fun <T : Any> Flow<T?>.filterNotNull(): Flow<T>
fun <R> Flow<*>.filterIsInstance(): Flow<R>
fun <T : Any> Flow<*>.filterIsInstance(klass: KClass<T>): Flow<T>
fun <T, R> Flow<T>.transform(transform: suspend FlowCollector<R>.(value: T) -> Unit): Flow<R>
fun <T, R> Flow<T>.transformLatest(transform: suspend FlowCollector<R>.(value: T) -> Unit): Flow<R>
fun <T, R> Flow<T>.flatMapLatest(transform: suspend (value: T) -> Flow<R>): Flow<R>
fun <T, R> Flow<T>.flatMapConcat(transform: suspend (value: T) -> Flow<R>): Flow<R>
fun <T, R> Flow<T>.flatMapMerge(concurrency: Int = 16, transform: suspend (value: T) -> Flow<R>): Flow<R>
fun <T> Flow<T>.onEach(action: suspend (T) -> Unit): Flow<T>
fun <T> Flow<T>.onStart(action: suspend FlowCollector<T>.() -> Unit): Flow<T>
fun <T> Flow<T>.onCompletion(action: suspend FlowCollector<T>.(cause: Throwable?) -> Unit): Flow<T>
fun <T> Flow<T>.catch(action: suspend FlowCollector<T>.(cause: Throwable) -> Unit): Flow<T>
fun <T> Flow<T>.retry(retries: Long = 0, predicate: suspend (cause: Throwable) -> Boolean): Flow<T>
fun <T> Flow<T>.distinctUntilChanged(): Flow<T>
fun <T> Flow<T>.distinctUntilChanged(areEquivalent: (T, T) -> Boolean): Flow<T>
fun <T, K> Flow<T>.distinctUntilChangedBy(keySelector: (T) -> K): Flow<T>
fun <T> Flow<T>.debounce(timeoutMillis: Long): Flow<T>
fun <T> Flow<T>.debounce(timeout: Duration): Flow<T>
fun <T> Flow<T>.debounce(timeoutMillis: (T) -> Long): Flow<T>
fun <T> Flow<T>.debounce(timeout: (T) -> Duration): Flow<T>
fun <T> Flow<T>.sample(periodMillis: Long): Flow<T>
fun <T> Flow<T>.sample(period: Duration): Flow<T>
fun <T> Flow<T>.take(count: Int): Flow<T>
fun <T> Flow<T>.takeWhile(predicate: suspend (T) -> Boolean): Flow<T>
fun <T> Flow<T>.drop(count: Int): Flow<T>
fun <T> Flow<T>.dropWhile(predicate: suspend (T) -> Boolean): Flow<T>
fun <T> Flow<T>.buffer(capacity: Int = 0, onBufferOverflow: BufferOverflow = BufferOverflow.SUSPEND): Flow<T>
fun <T> Flow<T>.conflate(): Flow<T>
fun <T> Flow<T>.flowOn(context: CoroutineContext): Flow<T>
fun <T, R> Flow<T>.scan(initial: R, operation: suspend (accumulator: R, value: T) -> R): Flow<R>
fun <T, R> Flow<T>.runningFold(initial: R, operation: suspend (accumulator: R, value: T) -> R): Flow<R>
suspend fun <T, R> Flow<T>.fold(initial: R, operation: suspend (acc: R, value: T) -> R): R
fun <T> Flow<T>.shareIn(scope: CoroutineScope, started: SharingStarted, replay: Int = 0): SharedFlow<T>
fun <T> Flow<T>.stateIn(scope: CoroutineScope, started: SharingStarted, initialValue: T): StateFlow<T>
suspend fun <T> Flow<T>.stateIn(scope: CoroutineScope): StateFlow<T>
suspend fun <T> Flow<T>.first(): T
suspend fun <T> Flow<T>.first(predicate: suspend (T) -> Boolean): T
suspend fun <T> Flow<T>.firstOrNull(): T?
suspend fun <T> Flow<T>.firstOrNull(predicate: suspend (T) -> Boolean): T?
suspend fun <T> Flow<T>.last(): T
suspend fun <T> Flow<T>.single(): T
suspend fun <T> Flow<T>.count(): Int
suspend fun <T> Flow<T>.count(predicate: suspend (T) -> Boolean): Int
suspend fun <T> Flow<T>.toList(destination: MutableList<T> = null!!): List<T>
suspend fun <T> Flow<T>.toList(destination: MutableList<T>): List<T>
suspend fun <T> SharedFlow<T>.toList(destination: MutableList<T>): Nothing
suspend fun <T> Flow<T>.toSet(destination: MutableSet<T> = null!!): Set<T>
suspend fun <T> SharedFlow<T>.toSet(destination: MutableSet<T>): Nothing
fun <T> merge(vararg flows: Flow<T>): Flow<T>
fun <T> Iterable<Flow<T>>.merge(): Flow<T>
fun <T1, T2, R> Flow<T1>.zip(other: Flow<T2>, transform: suspend (T1, T2) -> R): Flow<R>
fun <T1, T2, R> Flow<T1>.combine(flow: Flow<T2>, transform: suspend (a: T1, b: T2) -> R): Flow<R>
fun <T1, T2, R> combine(flow: Flow<T1>, flow2: Flow<T2>, transform: suspend (a: T1, b: T2) -> R): Flow<R>
fun <T1, T2, T3, R> combine(flow: Flow<T1>, flow2: Flow<T2>, flow3: Flow<T3>, transform: suspend (T1, T2, T3) -> R): Flow<R>
fun <T1, T2, T3, T4, R> combine(flow: Flow<T1>, flow2: Flow<T2>, flow3: Flow<T3>, flow4: Flow<T4>, transform: suspend (T1, T2, T3, T4) -> R): Flow<R>
fun <T1, T2, T3, T4, T5, R> combine(flow: Flow<T1>, flow2: Flow<T2>, flow3: Flow<T3>, flow4: Flow<T4>, flow5: Flow<T5>, transform: suspend (T1, T2, T3, T4, T5) -> R): Flow<R>
fun <T, R> combine(vararg flows: Flow<T>, transform: suspend (Array<T>) -> R): Flow<R>
fun <T, R> combine(flows: Iterable<Flow<T>>, transform: suspend (Array<T>) -> R): Flow<R>
