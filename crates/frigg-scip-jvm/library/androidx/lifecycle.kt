package androidx.lifecycle

import kotlinx.coroutines.CoroutineScope

fun interface Observer<T> { fun onChanged(value: T) }

abstract class ViewModel {
    protected open fun onCleared()
    open fun addCloseable(closeable: AutoCloseable)
    fun addCloseable(key: String, closeable: AutoCloseable)
    fun <T : AutoCloseable> getCloseable(key: String): T?
}

val ViewModel.viewModelScope: CoroutineScope
