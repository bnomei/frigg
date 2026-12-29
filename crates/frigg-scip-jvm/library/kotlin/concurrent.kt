package kotlin.concurrent

fun thread(start: Boolean = true, isDaemon: Boolean = false, contextClassLoader: ClassLoader? = null, name: String? = null, priority: Int = 0, block: () -> Unit): Thread
fun <T> java.util.concurrent.locks.Lock.withLock(action: () -> T): T
fun <T> java.util.concurrent.locks.ReentrantReadWriteLock.read(action: () -> T): T
fun <T> java.util.concurrent.locks.ReentrantReadWriteLock.write(action: () -> T): T
fun <T : Any> ThreadLocal<T>.getOrSet(default: () -> T): T
