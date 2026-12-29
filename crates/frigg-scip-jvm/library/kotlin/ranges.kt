package kotlin.ranges

import kotlin.random.Random

interface ClosedRange<T : Comparable<T>> {
    val start: T
    val endInclusive: T
    operator fun contains(value: T): Boolean { return true }
    fun isEmpty(): Boolean { return true }
}
interface OpenEndRange<T : Comparable<T>> {
    val start: T
    val endExclusive: T
    operator fun contains(value: T): Boolean { return true }
    fun isEmpty(): Boolean { return true }
}
open class IntProgression : Iterable<Int> { val first: Int; val last: Int; val step: Int; fun isEmpty(): Boolean }
open class LongProgression : Iterable<Long> { val first: Long; val last: Long; val step: Long; fun isEmpty(): Boolean }
open class CharProgression : Iterable<Char> { val first: Char; val last: Char; val step: Int; fun isEmpty(): Boolean }
class IntRange(start: Int, endInclusive: Int) : IntProgression(), ClosedRange<Int>, OpenEndRange<Int> { companion object { val EMPTY: IntRange } }
class LongRange(start: Long, endInclusive: Long) : LongProgression(), ClosedRange<Long>, OpenEndRange<Long> { companion object { val EMPTY: LongRange } }
class CharRange(start: Char, endInclusive: Char) : CharProgression(), ClosedRange<Char>, OpenEndRange<Char> { companion object { val EMPTY: CharRange } }
interface ClosedFloatingPointRange<T : Comparable<T>> : ClosedRange<T>

operator fun <T : Comparable<T>> T.rangeTo(that: T): ClosedRange<T>
operator fun Double.rangeTo(that: Double): ClosedFloatingPointRange<Double>
operator fun Float.rangeTo(that: Float): ClosedFloatingPointRange<Float>
infix fun Int.until(to: Int): IntRange
infix fun Int.until(to: Long): LongRange
infix fun Int.until(to: Byte): IntRange
infix fun Int.until(to: Short): IntRange
infix fun Long.until(to: Int): LongRange
infix fun Long.until(to: Long): LongRange
infix fun Long.until(to: Byte): LongRange
infix fun Long.until(to: Short): LongRange
infix fun Byte.until(to: Int): IntRange
infix fun Byte.until(to: Long): LongRange
infix fun Byte.until(to: Byte): IntRange
infix fun Byte.until(to: Short): IntRange
infix fun Short.until(to: Int): IntRange
infix fun Short.until(to: Long): LongRange
infix fun Short.until(to: Byte): IntRange
infix fun Short.until(to: Short): IntRange
infix fun Char.until(to: Char): CharRange
infix fun Int.downTo(to: Int): IntProgression
infix fun Int.downTo(to: Long): LongProgression
infix fun Int.downTo(to: Byte): IntProgression
infix fun Int.downTo(to: Short): IntProgression
infix fun Long.downTo(to: Int): LongProgression
infix fun Long.downTo(to: Long): LongProgression
infix fun Long.downTo(to: Byte): LongProgression
infix fun Long.downTo(to: Short): LongProgression
infix fun Byte.downTo(to: Int): IntProgression
infix fun Byte.downTo(to: Long): LongProgression
infix fun Byte.downTo(to: Byte): IntProgression
infix fun Byte.downTo(to: Short): IntProgression
infix fun Short.downTo(to: Int): IntProgression
infix fun Short.downTo(to: Long): LongProgression
infix fun Short.downTo(to: Byte): IntProgression
infix fun Short.downTo(to: Short): IntProgression
infix fun Char.downTo(to: Char): CharProgression
infix fun IntProgression.step(step: Int): IntProgression
infix fun LongProgression.step(step: Long): LongProgression
infix fun CharProgression.step(step: Int): CharProgression
fun IntProgression.reversed(): IntProgression
fun LongProgression.reversed(): LongProgression
fun CharProgression.reversed(): CharProgression
fun IntRange.random(): Int
fun LongRange.random(): Long
fun CharRange.random(): Char
fun IntRange.random(random: Random): Int
fun LongRange.random(random: Random): Long
fun CharRange.random(random: Random): Char
fun IntProgression.first(): Int
fun LongProgression.first(): Long
fun CharProgression.first(): Char
fun IntProgression.last(): Int
fun LongProgression.last(): Long
fun CharProgression.last(): Char
fun <T : Comparable<T>> T.coerceAtLeast(minimumValue: T): T
fun <T : Comparable<T>> T.coerceAtMost(maximumValue: T): T
fun <T : Comparable<T>> T.coerceIn(minimumValue: T?, maximumValue: T?): T
fun <T : Comparable<T>> T.coerceIn(range: ClosedRange<T>): T
