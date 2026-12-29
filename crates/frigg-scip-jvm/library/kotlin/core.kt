package kotlin

import java.io.PrintStream
import java.io.PrintWriter
import java.math.BigDecimal
import java.math.BigInteger
import kotlin.reflect.KProperty
import kotlin.reflect.KProperty0
import kotlin.reflect.KProperty1

typealias Any = java.lang.Object
typealias String = java.lang.String
typealias CharSequence = java.lang.CharSequence
typealias Number = java.lang.Number
typealias Comparable<T> = java.lang.Comparable<in T>
typealias Comparator<T> = java.util.Comparator<T>
typealias Enum<E> = java.lang.Enum<E>
typealias Annotation = java.lang.annotation.Annotation
typealias Cloneable = java.lang.Cloneable
typealias AutoCloseable = java.lang.AutoCloseable
typealias Throwable = java.lang.Throwable
typealias Exception = java.lang.Exception
typealias RuntimeException = java.lang.RuntimeException
typealias Error = java.lang.Error
typealias AssertionError = java.lang.AssertionError
typealias IllegalArgumentException = java.lang.IllegalArgumentException
typealias IllegalStateException = java.lang.IllegalStateException
typealias IndexOutOfBoundsException = java.lang.IndexOutOfBoundsException
typealias UnsupportedOperationException = java.lang.UnsupportedOperationException
typealias ArithmeticException = java.lang.ArithmeticException
typealias NumberFormatException = java.lang.NumberFormatException
typealias NullPointerException = java.lang.NullPointerException
typealias ClassCastException = java.lang.ClassCastException
typealias NoSuchElementException = java.util.NoSuchElementException
typealias ConcurrentModificationException = java.util.ConcurrentModificationException

class UninitializedPropertyAccessException : RuntimeException()
class NoWhenBranchMatchedException : RuntimeException()
class NotImplementedError(message: String) : Error()
class KotlinVersion(val major: Int, val minor: Int, val patch: Int) : Comparable<KotlinVersion> {
    companion object { val CURRENT: KotlinVersion }
}

interface Function<out R>
data class Pair<out A, out B>(val first: A, val second: B)
data class Triple<out A, out B, out C>(val first: A, val second: B, val third: C)
infix fun <A, B> A.to(that: B): Pair<A, B>
fun <T> Pair<T, T>.toList(): List<T>
fun <T> Triple<T, T, T>.toList(): List<T>

interface Lazy<out T> {
    val value: T
    fun isInitialized(): Boolean
}
enum class LazyThreadSafetyMode { SYNCHRONIZED, PUBLICATION, NONE }
fun <T> lazy(initializer: () -> T): Lazy<T>
fun <T> lazy(mode: LazyThreadSafetyMode, initializer: () -> T): Lazy<T>
fun <T> lazy(lock: Any?, initializer: () -> T): Lazy<T>
fun <T> lazyOf(value: T): Lazy<T>
operator fun <T> Lazy<T>.getValue(thisRef: Any?, property: kotlin.reflect.KProperty<*>): T
operator fun <T> KProperty0<T>.getValue(thisRef: Any?, property: KProperty<*>): T
operator fun <T, R> KProperty1<T, R>.getValue(thisRef: T, property: KProperty<*>): R

class Result<out T> {
    val isSuccess: Boolean
    val isFailure: Boolean
    fun getOrNull(): T?
    fun exceptionOrNull(): Throwable?
    companion object {
        fun <T> success(value: T): Result<T>
        fun <T> failure(exception: Throwable): Result<T>
    }
}
fun <R> runCatching(block: () -> R): Result<R>
fun <T, R> T.runCatching(block: T.() -> R): Result<R>
fun <T> Result<T>.getOrThrow(): T
fun <R, T : R> Result<T>.getOrElse(onFailure: (Throwable) -> R): R
fun <R, T : R> Result<T>.getOrDefault(defaultValue: R): R
fun <R, T> Result<T>.fold(onSuccess: (T) -> R, onFailure: (Throwable) -> R): R
fun <R, T> Result<T>.map(transform: (T) -> R): Result<R>
fun <R, T> Result<T>.mapCatching(transform: (T) -> R): Result<R>
fun <R, T : R> Result<T>.recover(transform: (Throwable) -> R): Result<R>
fun <T> Result<T>.onSuccess(action: (T) -> Unit): Result<T>
fun <T> Result<T>.onFailure(action: (Throwable) -> Unit): Result<T>

fun <R> run(block: () -> R): R
fun <T, R> T.run(block: T.() -> R): R
fun <T, R> with(receiver: T, block: T.() -> R): R
fun <T> T.apply(block: T.() -> Unit): T
fun <T> T.also(block: (T) -> Unit): T
fun <T, R> T.let(block: (T) -> R): R
fun <T> T.takeIf(predicate: (T) -> Boolean): T?
fun <T> T.takeUnless(predicate: (T) -> Boolean): T?
fun repeat(times: Int, action: (Int) -> Unit)
fun <T : AutoCloseable?, R> T.use(block: (T) -> R): R
fun <R> synchronized(lock: Any, block: () -> R): R

fun require(value: Boolean)
fun require(value: Boolean, lazyMessage: () -> Any)
fun <T> requireNotNull(value: T?): T
fun <T> requireNotNull(value: T?, lazyMessage: () -> Any): T
fun check(value: Boolean)
fun check(value: Boolean, lazyMessage: () -> Any)
fun <T> checkNotNull(value: T?): T
fun <T> checkNotNull(value: T?, lazyMessage: () -> Any): T
fun assert(value: Boolean)
fun assert(value: Boolean, lazyMessage: () -> Any)
fun error(message: Any): Nothing
fun TODO(): Nothing
fun TODO(reason: String): Nothing

fun <T> arrayOf(vararg elements: T): Array<T>
fun <T> arrayOfNulls(size: Int): Array<T?>
fun <T> emptyArray(): Array<T>
fun intArrayOf(vararg elements: Int): IntArray
fun longArrayOf(vararg elements: Long): LongArray
fun shortArrayOf(vararg elements: Short): ShortArray
fun byteArrayOf(vararg elements: Byte): ByteArray
fun charArrayOf(vararg elements: Char): CharArray
fun booleanArrayOf(vararg elements: Boolean): BooleanArray
fun floatArrayOf(vararg elements: Float): FloatArray
fun doubleArrayOf(vararg elements: Double): DoubleArray
// These are constructors.
fun IntArray(size: Int): IntArray
fun IntArray(size: Int, init: (Int) -> Int): IntArray
fun LongArray(size: Int): LongArray
fun LongArray(size: Int, init: (Int) -> Long): LongArray
fun ShortArray(size: Int): ShortArray
fun ShortArray(size: Int, init: (Int) -> Short): ShortArray
fun ByteArray(size: Int): ByteArray
fun ByteArray(size: Int, init: (Int) -> Byte): ByteArray
fun CharArray(size: Int): CharArray
fun CharArray(size: Int, init: (Int) -> Char): CharArray
fun BooleanArray(size: Int): BooleanArray
fun BooleanArray(size: Int, init: (Int) -> Boolean): BooleanArray
fun FloatArray(size: Int): FloatArray
fun FloatArray(size: Int, init: (Int) -> Float): FloatArray
fun DoubleArray(size: Int): DoubleArray
fun DoubleArray(size: Int, init: (Int) -> Double): DoubleArray

// What the languages build in.
operator fun BigDecimal.plus(other: BigDecimal): BigDecimal
operator fun BigInteger.plus(other: BigInteger): BigInteger
val Char.code: Int
fun Char.toInt(): Int
fun Char.toByte(): Byte
fun Char.toChar(): Char
fun Char.toLong(): Long
fun Char.toShort(): Short
fun Int.inc(): Int
operator fun BigDecimal.inc(): BigDecimal
operator fun BigInteger.inc(): BigInteger
fun Int.dec(): Int
operator fun BigDecimal.dec(): BigDecimal
operator fun BigInteger.dec(): BigInteger
fun Int.inv(): Int
fun Long.inv(): Long
fun BigInteger.inv(): BigInteger
fun Boolean.not(): Boolean
infix fun Boolean.and(other: Boolean): Boolean
infix fun Boolean.or(other: Boolean): Boolean
infix fun Boolean.xor(other: Boolean): Boolean
infix fun Int.and(other: Int): Int
infix fun Int.or(other: Int): Int
infix fun Int.xor(other: Int): Int
infix fun Int.shl(count: Int): Int
infix fun Int.shr(count: Int): Int
infix fun Int.ushr(count: Int): Int
infix fun Long.and(other: Long): Long
infix fun BigInteger.and(other: BigInteger): BigInteger
infix fun Long.or(other: Long): Long
infix fun BigInteger.or(other: BigInteger): BigInteger
infix fun Long.xor(other: Long): Long
infix fun BigInteger.xor(other: BigInteger): BigInteger
infix fun Long.shl(count: Int): Long
infix fun BigInteger.shl(n: Int): BigInteger
infix fun Long.shr(count: Int): Long
infix fun BigInteger.shr(n: Int): BigInteger
infix fun Long.ushr(count: Int): Long
fun Throwable.stackTraceToString(): String
fun Throwable.printStackTrace()
fun Throwable.printStackTrace(writer: PrintWriter)
fun Throwable.printStackTrace(stream: PrintStream)
fun Throwable.addSuppressed(exception: Throwable)
val Throwable.suppressedExceptions: List<Throwable>
fun <T : Enum<T>> enumValues(): Array<T>
fun <T : Enum<T>> enumValueOf(name: String): T
fun Float.isNaN(): Boolean
fun Float.isInfinite(): Boolean
fun Float.isFinite(): Boolean
fun Double.isNaN(): Boolean
fun Double.isInfinite(): Boolean
fun Double.isFinite(): Boolean
fun Int.countOneBits(): Int
fun Int.countLeadingZeroBits(): Int
fun Long.countLeadingZeroBits(): Int
fun Byte.countLeadingZeroBits(): Int
fun Short.countLeadingZeroBits(): Int
fun Int.countTrailingZeroBits(): Int
fun Long.countTrailingZeroBits(): Int
fun Byte.countTrailingZeroBits(): Int
fun Short.countTrailingZeroBits(): Int
fun Int.rotateLeft(count: Int): Int
fun Long.rotateLeft(bitCount: Int): Long
fun Byte.rotateLeft(bitCount: Int): Byte
fun Short.rotateLeft(bitCount: Int): Short
fun Long.countOneBits(): Int
fun Byte.countOneBits(): Int
fun Short.countOneBits(): Int
fun <T> Comparator<T>.compare(one: T, other: T): Int

annotation class Suppress(vararg val names: String)
annotation class Deprecated(val message: String, val replaceWith: ReplaceWith, val level: DeprecationLevel)
annotation class ReplaceWith(val expression: String, vararg val imports: String)
enum class DeprecationLevel { WARNING, ERROR, HIDDEN }
annotation class PublishedApi
annotation class DslMarker
annotation class SinceKotlin(val version: String)
annotation class UnsafeVariance
annotation class ExtensionFunctionType
annotation class ParameterName(val name: String)
annotation class OptIn(vararg val markerClass: kotlin.reflect.KClass<out Annotation>)
annotation class RequiresOptIn(val message: String, val level: Level) { enum class Level { WARNING, ERROR } }
annotation class ExperimentalStdlibApi
annotation class ExperimentalUnsignedTypes
annotation class ExperimentalMultiplatform
annotation class OverloadResolutionByLambdaReturnType
