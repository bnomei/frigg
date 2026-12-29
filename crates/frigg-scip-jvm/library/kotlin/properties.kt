package kotlin.properties

import kotlin.reflect.KProperty

fun interface ReadOnlyProperty<in T, out V> { operator fun getValue(thisRef: T, property: KProperty<*>): V }
interface ReadWriteProperty<in T, V> : ReadOnlyProperty<T, V> { operator fun setValue(thisRef: T, property: KProperty<*>, value: V) }
object Delegates {
    fun <T : Any> notNull(): ReadWriteProperty<Any?, T>
    fun <T> observable(initialValue: T, onChange: (property: KProperty<*>, oldValue: T, newValue: T) -> Unit): ReadWriteProperty<Any?, T>
    fun <T> vetoable(initialValue: T, onChange: (property: KProperty<*>, oldValue: T, newValue: T) -> Boolean): ReadWriteProperty<Any?, T>
}
