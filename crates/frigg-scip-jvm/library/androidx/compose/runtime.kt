package androidx.compose.runtime

import kotlin.reflect.KProperty

interface State<out T> { val value: T }
operator fun <T> State<T>.getValue(thisObj: Any?, property: KProperty<*>): T

abstract class CompositionLocal<out T> { val current: T }
abstract class ProvidableCompositionLocal<T> : CompositionLocal<T>()
