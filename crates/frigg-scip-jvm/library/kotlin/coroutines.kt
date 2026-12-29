package kotlin.coroutines

interface Continuation<in T> { val context: CoroutineContext; fun resumeWith(result: Result<T>) }
interface CoroutineContext {
    operator fun <E : Element> get(key: Key<E>): E?
    operator fun plus(context: CoroutineContext): CoroutineContext { return context }
    fun minusKey(key: Key<*>): CoroutineContext
    fun <R> fold(initial: R, operation: (R, Element) -> R): R
    interface Key<E : Element>
    interface Element : CoroutineContext { val key: Key<*> }
}
object EmptyCoroutineContext : CoroutineContext
abstract class AbstractCoroutineContextElement(override val key: CoroutineContext.Key<*>) : CoroutineContext.Element
interface ContinuationInterceptor : CoroutineContext.Element { companion object Key : CoroutineContext.Key<ContinuationInterceptor> }
suspend fun <T> suspendCoroutine(block: (Continuation<T>) -> Unit): T
fun <T> Continuation<T>.resume(value: T)
fun <T> Continuation<T>.resumeWithException(exception: Throwable)
