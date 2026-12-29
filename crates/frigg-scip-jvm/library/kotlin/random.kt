package kotlin.random

abstract class Random {
    fun nextInt(): Int
    fun nextInt(until: Int): Int
    fun nextInt(from: Int, until: Int): Int
    fun nextLong(): Long
    fun nextLong(until: Long): Long
    fun nextLong(from: Long, until: Long): Long
    fun nextBoolean(): Boolean
    fun nextDouble(): Double
    fun nextDouble(until: Double): Double
    fun nextDouble(from: Double, until: Double): Double
    fun nextFloat(): Float
    fun nextBytes(size: Int): ByteArray
    fun nextBytes(array: ByteArray): ByteArray
    fun nextBytes(array: ByteArray, fromIndex: Int, toIndex: Int): ByteArray
    companion object : Random()
}
fun Random(seed: Int): Random
fun Random(seed: Long): Random
