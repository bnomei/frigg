package kotlinx.coroutines

import java.util.concurrent.ExecutorService
import kotlin.coroutines.*
import kotlin.time.Duration

interface CoroutineScope { val coroutineContext: CoroutineContext }
object GlobalScope : CoroutineScope
abstract class CoroutineDispatcher : AbstractCoroutineContextElement(), ContinuationInterceptor {
    open fun limitedParallelism(parallelism: Int, name: String? = null): CoroutineDispatcher
    abstract fun dispatch(context: CoroutineContext, block: Runnable)
}
abstract class MainCoroutineDispatcher : CoroutineDispatcher() { abstract val immediate: MainCoroutineDispatcher }
abstract class ExecutorCoroutineDispatcher : CoroutineDispatcher(), java.io.Closeable
object Dispatchers { val Default: CoroutineDispatcher; val Main: MainCoroutineDispatcher; val Unconfined: CoroutineDispatcher; val IO: CoroutineDispatcher }
enum class CoroutineStart { DEFAULT, LAZY, ATOMIC, UNDISPATCHED }
interface Job : CoroutineContext.Element {
    val isActive: Boolean
    val isCompleted: Boolean
    val isCancelled: Boolean
    val children: Sequence<Job>
    fun start(): Boolean
    fun cancel(cause: CancellationException? = null)
    suspend fun join()
    fun invokeOnCompletion(handler: (cause: Throwable?) -> Unit): DisposableHandle
    companion object Key : CoroutineContext.Key<Job>
}
interface CompletableJob : Job { fun complete(): Boolean; fun completeExceptionally(exception: Throwable): Boolean }
interface Deferred<out T> : Job { suspend fun await(): T; fun getCompleted(): T }
interface CompletableDeferred<T> : Deferred<T> { fun complete(value: T): Boolean; fun completeExceptionally(exception: Throwable): Boolean }
fun interface DisposableHandle { fun dispose() }
interface CancellableContinuation<in T> : Continuation<T> { val isActive: Boolean; fun cancel(cause: Throwable? = null): Boolean; fun invokeOnCancellation(handler: (cause: Throwable?) -> Unit) }
interface CoroutineExceptionHandler : CoroutineContext.Element { fun handleException(context: CoroutineContext, exception: Throwable) }
typealias CancellationException = java.util.concurrent.CancellationException
class TimeoutCancellationException : CancellationException()
object NonCancellable : Job
fun CoroutineScope(context: CoroutineContext): CoroutineScope
fun MainScope(): CoroutineScope
fun Job(parent: Job? = null): CompletableJob
fun SupervisorJob(parent: Job? = null): CompletableJob
fun <T> CompletableDeferred(parent: Job? = null): CompletableDeferred<T>
fun <T> CompletableDeferred(value: T): CompletableDeferred<T>
fun CoroutineExceptionHandler(handler: (CoroutineContext, Throwable) -> Unit): CoroutineExceptionHandler
fun CoroutineScope.launch(context: CoroutineContext = EmptyCoroutineContext, start: CoroutineStart = CoroutineStart.DEFAULT, block: suspend CoroutineScope.() -> Unit): Job
fun <T> CoroutineScope.async(context: CoroutineContext = EmptyCoroutineContext, start: CoroutineStart = CoroutineStart.DEFAULT, block: suspend CoroutineScope.() -> T): Deferred<T>
fun <T> runBlocking(context: CoroutineContext = EmptyCoroutineContext, block: suspend CoroutineScope.() -> T): T
suspend fun <T> withContext(context: CoroutineContext, block: suspend CoroutineScope.() -> T): T
suspend fun <T> withTimeout(timeMillis: Long, block: suspend CoroutineScope.() -> T): T
suspend fun <T> withTimeout(timeout: Duration, block: suspend CoroutineScope.() -> T): T
suspend fun <T> withTimeoutOrNull(timeMillis: Long, block: suspend CoroutineScope.() -> T): T?
suspend fun <T> withTimeoutOrNull(timeout: Duration, block: suspend CoroutineScope.() -> T): T?
suspend fun <R> coroutineScope(block: suspend CoroutineScope.() -> R): R
suspend fun <R> supervisorScope(block: suspend CoroutineScope.() -> R): R
suspend fun <T> suspendCancellableCoroutine(block: (CancellableContinuation<T>) -> Unit): T
suspend fun delay(timeMillis: Long)
suspend fun delay(duration: Duration)
suspend fun yield()
suspend fun awaitCancellation(): Nothing
suspend fun <T> awaitAll(vararg deferreds: Deferred<T>): List<T>
suspend fun <T> Collection<Deferred<T>>.awaitAll(): List<T>
suspend fun joinAll(vararg jobs: Job)
suspend fun Collection<Job>.joinAll()
suspend fun Job.cancelAndJoin()
fun CoroutineScope.cancel(cause: CancellationException? = null)
fun CoroutineContext.cancel(cause: CancellationException? = null)
fun CoroutineScope.cancel(message: String, cause: Throwable? = null)
fun Job.cancel(message: String, cause: Throwable? = null)
fun CoroutineContext.cancelChildren(cause: CancellationException? = null)
fun Job.cancelChildren(cause: CancellationException? = null)
fun CoroutineScope.ensureActive()
fun CoroutineContext.ensureActive()
fun Job.ensureActive()
val CoroutineScope.isActive: Boolean
val CoroutineContext.isActive: Boolean
val CoroutineContext.job: Job
operator fun CoroutineScope.plus(context: CoroutineContext): CoroutineScope
fun java.util.concurrent.Executor.asCoroutineDispatcher(): CoroutineDispatcher
fun ExecutorService.asCoroutineDispatcher(): ExecutorCoroutineDispatcher
fun CoroutineDispatcher.asExecutor(): java.util.concurrent.Executor
annotation class ExperimentalCoroutinesApi
annotation class DelicateCoroutinesApi
annotation class FlowPreview
annotation class InternalCoroutinesApi
annotation class ObsoleteCoroutinesApi
class CoroutineName(val name: String) : AbstractCoroutineContextElement() { companion object Key : CoroutineContext.Key<CoroutineName> }
suspend fun currentCoroutineContext(): CoroutineContext
suspend fun <T> runInterruptible(context: CoroutineContext = EmptyCoroutineContext, block: () -> T): T
