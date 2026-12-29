package kotlin.builtin

// Stands for the `?` of Java and the `*` of Kotlin in types.
class Some

// What classes of Kotlin have as members, although the classes of Java that stand for them do not.
// A member comes before every extension of the project.
fun Any?.toString(): String
fun Any?.hashCode(): Int
operator fun String?.plus(other: Any?): String
val CharSequence.length: Int
operator fun CharSequence.get(index: Int): Char
fun Number.toInt(): Int
fun Number.toLong(): Long
fun Number.toShort(): Short
fun Number.toByte(): Byte
fun Number.toFloat(): Float
fun Number.toDouble(): Double
fun Number.toChar(): Char
val <T> Enum<T>.name: String
val <T> Enum<T>.ordinal: Int
val <T> Collection<T>.size: Int
val <K, V> Map<K, V>.size: Int
val <K, V> Map<K, V>.keys: MutableSet<K>
val <K, V> Map<K, V>.values: MutableCollection<V>
val <K, V> Map<K, V>.entries: MutableSet<java.util.Map.Entry<K, V>>
fun <T> MutableList<T>.removeAt(index: Int): T
val <T> Array<T>.size: Int
operator fun <T> Array<T>.get(index: Int): T
operator fun <T> Array<T>.set(index: Int, value: T)
operator fun <T> Array<T>.iterator(): Iterator<T>
