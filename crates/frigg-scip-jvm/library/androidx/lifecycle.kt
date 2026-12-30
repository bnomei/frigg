package androidx.lifecycle

abstract class ViewModel {
    protected open fun onCleared()
    open fun addCloseable(closeable: AutoCloseable)
    fun addCloseable(key: String, closeable: AutoCloseable)
    fun <T : AutoCloseable> getCloseable(key: String): T?
}
