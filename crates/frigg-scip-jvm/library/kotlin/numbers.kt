package kotlin

import kotlin.ranges.*

class Byte : Comparable<Byte> {
    operator fun plus(other: Byte): Int; operator fun plus(other: Short): Int; operator fun plus(other: Int): Int; operator fun plus(other: Long): Long; operator fun plus(other: Float): Float; operator fun plus(other: Double): Double
    operator fun minus(other: Byte): Int; operator fun minus(other: Short): Int; operator fun minus(other: Int): Int; operator fun minus(other: Long): Long; operator fun minus(other: Float): Float; operator fun minus(other: Double): Double
    operator fun times(other: Byte): Int; operator fun times(other: Short): Int; operator fun times(other: Int): Int; operator fun times(other: Long): Long; operator fun times(other: Float): Float; operator fun times(other: Double): Double
    operator fun div(other: Byte): Int; operator fun div(other: Short): Int; operator fun div(other: Int): Int; operator fun div(other: Long): Long; operator fun div(other: Float): Float; operator fun div(other: Double): Double
    operator fun rem(other: Byte): Int; operator fun rem(other: Short): Int; operator fun rem(other: Int): Int; operator fun rem(other: Long): Long; operator fun rem(other: Float): Float; operator fun rem(other: Double): Double
    operator fun compareTo(other: Byte): Int; operator fun compareTo(other: Short): Int; operator fun compareTo(other: Int): Int; operator fun compareTo(other: Long): Int; operator fun compareTo(other: Float): Int; operator fun compareTo(other: Double): Int
    operator fun rangeTo(other: Byte): IntRange; operator fun rangeTo(other: Short): IntRange; operator fun rangeTo(other: Int): IntRange; operator fun rangeTo(other: Long): LongRange
    operator fun rangeUntil(other: Byte): IntRange; operator fun rangeUntil(other: Short): IntRange; operator fun rangeUntil(other: Int): IntRange; operator fun rangeUntil(other: Long): LongRange
    operator fun inc(): Byte; operator fun dec(): Byte; operator fun unaryMinus(): Int; operator fun unaryPlus(): Int
    fun toByte(): Byte; fun toShort(): Short; fun toInt(): Int; fun toLong(): Long; fun toFloat(): Float; fun toDouble(): Double; fun toChar(): Char
    companion object { const val MIN_VALUE: Byte; const val MAX_VALUE: Byte; const val SIZE_BITS: Int; const val SIZE_BYTES: Int }
}
class Short : Comparable<Short> {
    operator fun plus(other: Byte): Int; operator fun plus(other: Short): Int; operator fun plus(other: Int): Int; operator fun plus(other: Long): Long; operator fun plus(other: Float): Float; operator fun plus(other: Double): Double
    operator fun minus(other: Byte): Int; operator fun minus(other: Short): Int; operator fun minus(other: Int): Int; operator fun minus(other: Long): Long; operator fun minus(other: Float): Float; operator fun minus(other: Double): Double
    operator fun times(other: Byte): Int; operator fun times(other: Short): Int; operator fun times(other: Int): Int; operator fun times(other: Long): Long; operator fun times(other: Float): Float; operator fun times(other: Double): Double
    operator fun div(other: Byte): Int; operator fun div(other: Short): Int; operator fun div(other: Int): Int; operator fun div(other: Long): Long; operator fun div(other: Float): Float; operator fun div(other: Double): Double
    operator fun rem(other: Byte): Int; operator fun rem(other: Short): Int; operator fun rem(other: Int): Int; operator fun rem(other: Long): Long; operator fun rem(other: Float): Float; operator fun rem(other: Double): Double
    operator fun compareTo(other: Byte): Int; operator fun compareTo(other: Short): Int; operator fun compareTo(other: Int): Int; operator fun compareTo(other: Long): Int; operator fun compareTo(other: Float): Int; operator fun compareTo(other: Double): Int
    operator fun rangeTo(other: Byte): IntRange; operator fun rangeTo(other: Short): IntRange; operator fun rangeTo(other: Int): IntRange; operator fun rangeTo(other: Long): LongRange
    operator fun rangeUntil(other: Byte): IntRange; operator fun rangeUntil(other: Short): IntRange; operator fun rangeUntil(other: Int): IntRange; operator fun rangeUntil(other: Long): LongRange
    operator fun inc(): Short; operator fun dec(): Short; operator fun unaryMinus(): Int; operator fun unaryPlus(): Int
    fun toByte(): Byte; fun toShort(): Short; fun toInt(): Int; fun toLong(): Long; fun toFloat(): Float; fun toDouble(): Double; fun toChar(): Char
    companion object { const val MIN_VALUE: Short; const val MAX_VALUE: Short; const val SIZE_BITS: Int; const val SIZE_BYTES: Int }
}
class Int : Comparable<Int> {
    operator fun plus(other: Byte): Int; operator fun plus(other: Short): Int; operator fun plus(other: Int): Int; operator fun plus(other: Long): Long; operator fun plus(other: Float): Float; operator fun plus(other: Double): Double
    operator fun minus(other: Byte): Int; operator fun minus(other: Short): Int; operator fun minus(other: Int): Int; operator fun minus(other: Long): Long; operator fun minus(other: Float): Float; operator fun minus(other: Double): Double
    operator fun times(other: Byte): Int; operator fun times(other: Short): Int; operator fun times(other: Int): Int; operator fun times(other: Long): Long; operator fun times(other: Float): Float; operator fun times(other: Double): Double
    operator fun div(other: Byte): Int; operator fun div(other: Short): Int; operator fun div(other: Int): Int; operator fun div(other: Long): Long; operator fun div(other: Float): Float; operator fun div(other: Double): Double
    operator fun rem(other: Byte): Int; operator fun rem(other: Short): Int; operator fun rem(other: Int): Int; operator fun rem(other: Long): Long; operator fun rem(other: Float): Float; operator fun rem(other: Double): Double
    operator fun compareTo(other: Byte): Int; operator fun compareTo(other: Short): Int; operator fun compareTo(other: Int): Int; operator fun compareTo(other: Long): Int; operator fun compareTo(other: Float): Int; operator fun compareTo(other: Double): Int
    operator fun rangeTo(other: Byte): IntRange; operator fun rangeTo(other: Short): IntRange; operator fun rangeTo(other: Int): IntRange; operator fun rangeTo(other: Long): LongRange
    operator fun rangeUntil(other: Byte): IntRange; operator fun rangeUntil(other: Short): IntRange; operator fun rangeUntil(other: Int): IntRange; operator fun rangeUntil(other: Long): LongRange
    operator fun inc(): Int; operator fun dec(): Int; operator fun unaryMinus(): Int; operator fun unaryPlus(): Int
    infix fun shl(bitCount: Int): Int; infix fun shr(bitCount: Int): Int; infix fun ushr(bitCount: Int): Int
    infix fun and(other: Int): Int; infix fun or(other: Int): Int; infix fun xor(other: Int): Int; fun inv(): Int
    fun toByte(): Byte; fun toShort(): Short; fun toInt(): Int; fun toLong(): Long; fun toFloat(): Float; fun toDouble(): Double; fun toChar(): Char
    companion object { const val MIN_VALUE: Int; const val MAX_VALUE: Int; const val SIZE_BITS: Int; const val SIZE_BYTES: Int }
}
class Long : Comparable<Long> {
    operator fun plus(other: Byte): Long; operator fun plus(other: Short): Long; operator fun plus(other: Int): Long; operator fun plus(other: Long): Long; operator fun plus(other: Float): Float; operator fun plus(other: Double): Double
    operator fun minus(other: Byte): Long; operator fun minus(other: Short): Long; operator fun minus(other: Int): Long; operator fun minus(other: Long): Long; operator fun minus(other: Float): Float; operator fun minus(other: Double): Double
    operator fun times(other: Byte): Long; operator fun times(other: Short): Long; operator fun times(other: Int): Long; operator fun times(other: Long): Long; operator fun times(other: Float): Float; operator fun times(other: Double): Double
    operator fun div(other: Byte): Long; operator fun div(other: Short): Long; operator fun div(other: Int): Long; operator fun div(other: Long): Long; operator fun div(other: Float): Float; operator fun div(other: Double): Double
    operator fun rem(other: Byte): Long; operator fun rem(other: Short): Long; operator fun rem(other: Int): Long; operator fun rem(other: Long): Long; operator fun rem(other: Float): Float; operator fun rem(other: Double): Double
    operator fun compareTo(other: Byte): Int; operator fun compareTo(other: Short): Int; operator fun compareTo(other: Int): Int; operator fun compareTo(other: Long): Int; operator fun compareTo(other: Float): Int; operator fun compareTo(other: Double): Int
    operator fun rangeTo(other: Byte): LongRange; operator fun rangeTo(other: Short): LongRange; operator fun rangeTo(other: Int): LongRange; operator fun rangeTo(other: Long): LongRange
    operator fun rangeUntil(other: Byte): LongRange; operator fun rangeUntil(other: Short): LongRange; operator fun rangeUntil(other: Int): LongRange; operator fun rangeUntil(other: Long): LongRange
    operator fun inc(): Long; operator fun dec(): Long; operator fun unaryMinus(): Long; operator fun unaryPlus(): Long
    infix fun shl(bitCount: Int): Long; infix fun shr(bitCount: Int): Long; infix fun ushr(bitCount: Int): Long
    infix fun and(other: Long): Long; infix fun or(other: Long): Long; infix fun xor(other: Long): Long; fun inv(): Long
    fun toByte(): Byte; fun toShort(): Short; fun toInt(): Int; fun toLong(): Long; fun toFloat(): Float; fun toDouble(): Double; fun toChar(): Char
    companion object { const val MIN_VALUE: Long; const val MAX_VALUE: Long; const val SIZE_BITS: Int; const val SIZE_BYTES: Int }
}
class Float : Comparable<Float> {
    operator fun plus(other: Byte): Float; operator fun plus(other: Short): Float; operator fun plus(other: Int): Float; operator fun plus(other: Long): Float; operator fun plus(other: Float): Float; operator fun plus(other: Double): Double
    operator fun minus(other: Byte): Float; operator fun minus(other: Short): Float; operator fun minus(other: Int): Float; operator fun minus(other: Long): Float; operator fun minus(other: Float): Float; operator fun minus(other: Double): Double
    operator fun times(other: Byte): Float; operator fun times(other: Short): Float; operator fun times(other: Int): Float; operator fun times(other: Long): Float; operator fun times(other: Float): Float; operator fun times(other: Double): Double
    operator fun div(other: Byte): Float; operator fun div(other: Short): Float; operator fun div(other: Int): Float; operator fun div(other: Long): Float; operator fun div(other: Float): Float; operator fun div(other: Double): Double
    operator fun rem(other: Byte): Float; operator fun rem(other: Short): Float; operator fun rem(other: Int): Float; operator fun rem(other: Long): Float; operator fun rem(other: Float): Float; operator fun rem(other: Double): Double
    operator fun compareTo(other: Byte): Int; operator fun compareTo(other: Short): Int; operator fun compareTo(other: Int): Int; operator fun compareTo(other: Long): Int; operator fun compareTo(other: Float): Int; operator fun compareTo(other: Double): Int
    operator fun inc(): Float; operator fun dec(): Float; operator fun unaryMinus(): Float; operator fun unaryPlus(): Float
    fun toByte(): Byte; fun toShort(): Short; fun toInt(): Int; fun toLong(): Long; fun toFloat(): Float; fun toDouble(): Double; fun toChar(): Char
    companion object { const val MIN_VALUE: Float; const val MAX_VALUE: Float; const val SIZE_BITS: Int; const val SIZE_BYTES: Int; const val NaN: Float; const val POSITIVE_INFINITY: Float; const val NEGATIVE_INFINITY: Float }
}
class Double : Comparable<Double> {
    operator fun plus(other: Byte): Double; operator fun plus(other: Short): Double; operator fun plus(other: Int): Double; operator fun plus(other: Long): Double; operator fun plus(other: Float): Double; operator fun plus(other: Double): Double
    operator fun minus(other: Byte): Double; operator fun minus(other: Short): Double; operator fun minus(other: Int): Double; operator fun minus(other: Long): Double; operator fun minus(other: Float): Double; operator fun minus(other: Double): Double
    operator fun times(other: Byte): Double; operator fun times(other: Short): Double; operator fun times(other: Int): Double; operator fun times(other: Long): Double; operator fun times(other: Float): Double; operator fun times(other: Double): Double
    operator fun div(other: Byte): Double; operator fun div(other: Short): Double; operator fun div(other: Int): Double; operator fun div(other: Long): Double; operator fun div(other: Float): Double; operator fun div(other: Double): Double
    operator fun rem(other: Byte): Double; operator fun rem(other: Short): Double; operator fun rem(other: Int): Double; operator fun rem(other: Long): Double; operator fun rem(other: Float): Double; operator fun rem(other: Double): Double
    operator fun compareTo(other: Byte): Int; operator fun compareTo(other: Short): Int; operator fun compareTo(other: Int): Int; operator fun compareTo(other: Long): Int; operator fun compareTo(other: Float): Int; operator fun compareTo(other: Double): Int
    operator fun inc(): Double; operator fun dec(): Double; operator fun unaryMinus(): Double; operator fun unaryPlus(): Double
    fun toByte(): Byte; fun toShort(): Short; fun toInt(): Int; fun toLong(): Long; fun toFloat(): Float; fun toDouble(): Double; fun toChar(): Char
    companion object { const val MIN_VALUE: Double; const val MAX_VALUE: Double; const val SIZE_BITS: Int; const val SIZE_BYTES: Int; const val NaN: Double; const val POSITIVE_INFINITY: Double; const val NEGATIVE_INFINITY: Double }
}
class Char : Comparable<Char> {
    operator fun plus(other: Int): Char; operator fun minus(other: Char): Int; operator fun minus(other: Int): Char
    operator fun inc(): Char; operator fun dec(): Char; operator fun compareTo(other: Char): Int; operator fun rangeTo(other: Char): CharRange; operator fun rangeUntil(other: Char): CharRange
    fun toByte(): Byte; fun toShort(): Short; fun toInt(): Int; fun toLong(): Long; fun toFloat(): Float; fun toDouble(): Double; fun toChar(): Char
    companion object { const val MIN_VALUE: Char; const val MAX_VALUE: Char; const val MIN_HIGH_SURROGATE: Char; const val MAX_HIGH_SURROGATE: Char; const val MIN_LOW_SURROGATE: Char; const val MAX_LOW_SURROGATE: Char; const val MIN_SURROGATE: Char; const val MAX_SURROGATE: Char }
}
class Boolean : Comparable<Boolean> {
    operator fun not(): Boolean; infix fun and(other: Boolean): Boolean; infix fun or(other: Boolean): Boolean; infix fun xor(other: Boolean): Boolean; operator fun compareTo(other: Boolean): Int
}
class Array<T>(size: Int, init: (Int) -> T) {
    val size: Int
    operator fun get(index: Int): T; operator fun set(index: Int, value: T); operator fun iterator(): Iterator<T>; fun clone(): Array<T>
}
class UByte : Comparable<UByte> {
    operator fun plus(other: UByte): UInt; operator fun plus(other: UShort): UInt; operator fun plus(other: UInt): UInt; operator fun plus(other: ULong): ULong
    operator fun minus(other: UByte): UInt; operator fun minus(other: UShort): UInt; operator fun minus(other: UInt): UInt; operator fun minus(other: ULong): ULong
    operator fun times(other: UByte): UInt; operator fun times(other: UShort): UInt; operator fun times(other: UInt): UInt; operator fun times(other: ULong): ULong
    operator fun div(other: UByte): UInt; operator fun div(other: UShort): UInt; operator fun div(other: UInt): UInt; operator fun div(other: ULong): ULong
    operator fun rem(other: UByte): UInt; operator fun rem(other: UShort): UInt; operator fun rem(other: UInt): UInt; operator fun rem(other: ULong): ULong
    operator fun compareTo(other: UByte): Int; operator fun compareTo(other: UShort): Int; operator fun compareTo(other: UInt): Int; operator fun compareTo(other: ULong): Int
    infix fun and(other: UByte): UByte; infix fun or(other: UByte): UByte; infix fun xor(other: UByte): UByte; fun inv(): UByte; operator fun inc(): UByte; operator fun dec(): UByte
    fun toByte(): Byte; fun toShort(): Short; fun toInt(): Int; fun toLong(): Long; fun toFloat(): Float; fun toDouble(): Double; fun toUByte(): UByte; fun toUShort(): UShort; fun toUInt(): UInt; fun toULong(): ULong
    companion object { const val MIN_VALUE: UByte; const val MAX_VALUE: UByte }
}
class UShort : Comparable<UShort> {
    operator fun plus(other: UByte): UInt; operator fun plus(other: UShort): UInt; operator fun plus(other: UInt): UInt; operator fun plus(other: ULong): ULong
    operator fun minus(other: UByte): UInt; operator fun minus(other: UShort): UInt; operator fun minus(other: UInt): UInt; operator fun minus(other: ULong): ULong
    operator fun times(other: UByte): UInt; operator fun times(other: UShort): UInt; operator fun times(other: UInt): UInt; operator fun times(other: ULong): ULong
    operator fun div(other: UByte): UInt; operator fun div(other: UShort): UInt; operator fun div(other: UInt): UInt; operator fun div(other: ULong): ULong
    operator fun rem(other: UByte): UInt; operator fun rem(other: UShort): UInt; operator fun rem(other: UInt): UInt; operator fun rem(other: ULong): ULong
    operator fun compareTo(other: UByte): Int; operator fun compareTo(other: UShort): Int; operator fun compareTo(other: UInt): Int; operator fun compareTo(other: ULong): Int
    infix fun and(other: UShort): UShort; infix fun or(other: UShort): UShort; infix fun xor(other: UShort): UShort; fun inv(): UShort; operator fun inc(): UShort; operator fun dec(): UShort
    fun toByte(): Byte; fun toShort(): Short; fun toInt(): Int; fun toLong(): Long; fun toFloat(): Float; fun toDouble(): Double; fun toUByte(): UByte; fun toUShort(): UShort; fun toUInt(): UInt; fun toULong(): ULong
    companion object { const val MIN_VALUE: UShort; const val MAX_VALUE: UShort }
}
class UInt : Comparable<UInt> {
    operator fun plus(other: UByte): UInt; operator fun plus(other: UShort): UInt; operator fun plus(other: UInt): UInt; operator fun plus(other: ULong): ULong
    operator fun minus(other: UByte): UInt; operator fun minus(other: UShort): UInt; operator fun minus(other: UInt): UInt; operator fun minus(other: ULong): ULong
    operator fun times(other: UByte): UInt; operator fun times(other: UShort): UInt; operator fun times(other: UInt): UInt; operator fun times(other: ULong): ULong
    operator fun div(other: UByte): UInt; operator fun div(other: UShort): UInt; operator fun div(other: UInt): UInt; operator fun div(other: ULong): ULong
    operator fun rem(other: UByte): UInt; operator fun rem(other: UShort): UInt; operator fun rem(other: UInt): UInt; operator fun rem(other: ULong): ULong
    operator fun compareTo(other: UByte): Int; operator fun compareTo(other: UShort): Int; operator fun compareTo(other: UInt): Int; operator fun compareTo(other: ULong): Int
    infix fun and(other: UInt): UInt; infix fun or(other: UInt): UInt; infix fun xor(other: UInt): UInt; fun inv(): UInt; operator fun inc(): UInt; operator fun dec(): UInt
    infix fun shl(bitCount: Int): UInt; infix fun shr(bitCount: Int): UInt
    fun toByte(): Byte; fun toShort(): Short; fun toInt(): Int; fun toLong(): Long; fun toFloat(): Float; fun toDouble(): Double; fun toUByte(): UByte; fun toUShort(): UShort; fun toUInt(): UInt; fun toULong(): ULong
    companion object { const val MIN_VALUE: UInt; const val MAX_VALUE: UInt }
}
class ULong : Comparable<ULong> {
    operator fun plus(other: UByte): ULong; operator fun plus(other: UShort): ULong; operator fun plus(other: UInt): ULong; operator fun plus(other: ULong): ULong
    operator fun minus(other: UByte): ULong; operator fun minus(other: UShort): ULong; operator fun minus(other: UInt): ULong; operator fun minus(other: ULong): ULong
    operator fun times(other: UByte): ULong; operator fun times(other: UShort): ULong; operator fun times(other: UInt): ULong; operator fun times(other: ULong): ULong
    operator fun div(other: UByte): ULong; operator fun div(other: UShort): ULong; operator fun div(other: UInt): ULong; operator fun div(other: ULong): ULong
    operator fun rem(other: UByte): ULong; operator fun rem(other: UShort): ULong; operator fun rem(other: UInt): ULong; operator fun rem(other: ULong): ULong
    operator fun compareTo(other: UByte): Int; operator fun compareTo(other: UShort): Int; operator fun compareTo(other: UInt): Int; operator fun compareTo(other: ULong): Int
    infix fun and(other: ULong): ULong; infix fun or(other: ULong): ULong; infix fun xor(other: ULong): ULong; fun inv(): ULong; operator fun inc(): ULong; operator fun dec(): ULong
    infix fun shl(bitCount: Int): ULong; infix fun shr(bitCount: Int): ULong
    fun toByte(): Byte; fun toShort(): Short; fun toInt(): Int; fun toLong(): Long; fun toFloat(): Float; fun toDouble(): Double; fun toUByte(): UByte; fun toUShort(): UShort; fun toUInt(): UInt; fun toULong(): ULong
    companion object { const val MIN_VALUE: ULong; const val MAX_VALUE: ULong }
}
fun Byte.toUByte(): UByte; fun Byte.toUShort(): UShort; fun Byte.toUInt(): UInt; fun Byte.toULong(): ULong
fun Short.toUByte(): UByte; fun Short.toUShort(): UShort; fun Short.toUInt(): UInt; fun Short.toULong(): ULong
fun Int.toUByte(): UByte; fun Int.toUShort(): UShort; fun Int.toUInt(): UInt; fun Int.toULong(): ULong
fun Long.toUByte(): UByte; fun Long.toUShort(): UShort; fun Long.toUInt(): UInt; fun Long.toULong(): ULong
