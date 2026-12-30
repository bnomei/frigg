package rikka.core.ktx

fun <T> unsafeLazy(initializer: () -> T): Lazy<T>
