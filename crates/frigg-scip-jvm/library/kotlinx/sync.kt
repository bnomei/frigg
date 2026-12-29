package kotlinx.coroutines.sync

interface Mutex { val isLocked: Boolean; fun tryLock(owner: Any? = null): Boolean; suspend fun lock(owner: Any? = null); fun holdsLock(owner: Any): Boolean; fun unlock(owner: Any? = null) }
interface Semaphore { val availablePermits: Int; suspend fun acquire(); fun tryAcquire(): Boolean; fun release() }
fun Mutex(locked: Boolean = false): Mutex
fun Semaphore(permits: Int, acquiredPermits: Int = 0): Semaphore
suspend fun <T> Mutex.withLock(owner: Any? = null, action: () -> T): T
suspend fun <T> Semaphore.withPermit(action: () -> T): T
