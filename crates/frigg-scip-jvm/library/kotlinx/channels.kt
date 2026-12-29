package kotlinx.coroutines.channels

import kotlinx.coroutines.CoroutineScope

enum class BufferOverflow { SUSPEND, DROP_OLDEST, DROP_LATEST }
class ChannelResult<out T> { val isSuccess: Boolean; val isFailure: Boolean; val isClosed: Boolean; fun getOrNull(): T?; fun getOrThrow(): T }
interface SendChannel<in E> { suspend fun send(element: E); fun trySend(element: E): ChannelResult<Unit>; fun close(cause: Throwable? = null): Boolean; val isClosedForSend: Boolean; fun invokeOnClose(handler: (cause: Throwable?) -> Unit) }
interface ReceiveChannel<out E> { suspend fun receive(): E; fun tryReceive(): ChannelResult<E>; suspend fun receiveCatching(): ChannelResult<E>; operator fun iterator(): ChannelIterator<E>; fun cancel(cause: java.util.concurrent.CancellationException? = null); val isEmpty: Boolean }
interface ChannelIterator<out E> { operator fun hasNext(): Boolean; operator fun next(): E }
interface Channel<E> : SendChannel<E>, ReceiveChannel<E> { companion object { val UNLIMITED: Int; val RENDEZVOUS: Int; val CONFLATED: Int; val BUFFERED: Int } }
interface ProducerScope<in E> : CoroutineScope, SendChannel<E> { val channel: SendChannel<E> }
fun <E> Channel(capacity: Int = 0, onBufferOverflow: BufferOverflow = BufferOverflow.SUSPEND, onUndeliveredElement: ((E) -> Unit)? = null): Channel<E>
suspend fun ProducerScope<*>.awaitClose(block: () -> Unit = {})
suspend fun <E> ReceiveChannel<E>.consumeEach(action: (E) -> Unit)
