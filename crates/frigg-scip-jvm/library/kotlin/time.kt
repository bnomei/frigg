package kotlin.time

class Duration : Comparable<Duration> {
    val inWholeDays: Long
    val inWholeHours: Long
    val inWholeMinutes: Long
    val inWholeSeconds: Long
    val inWholeMilliseconds: Long
    val inWholeMicroseconds: Long
    val inWholeNanoseconds: Long
    val absoluteValue: Duration
    operator fun plus(other: Duration): Duration
    operator fun minus(other: Duration): Duration
    operator fun times(scale: Int): Duration
    operator fun times(scale: Double): Duration
    operator fun div(scale: Int): Duration
    operator fun div(scale: Double): Duration
    operator fun div(other: Duration): Double
    operator fun unaryMinus(): Duration
    fun isNegative(): Boolean
    fun isPositive(): Boolean
    fun isInfinite(): Boolean
    fun toLong(unit: DurationUnit): Long
    fun toInt(unit: DurationUnit): Int
    fun toDouble(unit: DurationUnit): Double
    fun toIsoString(): String
    companion object {
        val ZERO: Duration
        val INFINITE: Duration
        val Double.nanoseconds: Duration
        val Double.microseconds: Duration
        val Double.milliseconds: Duration
        val Double.seconds: Duration
        val Double.minutes: Duration
        val Double.hours: Duration
        val Double.days: Duration
        val Int.nanoseconds: Duration
        val Int.microseconds: Duration
        val Int.milliseconds: Duration
        val Int.seconds: Duration
        val Int.minutes: Duration
        val Int.hours: Duration
        val Int.days: Duration
        val Long.nanoseconds: Duration
        val Long.microseconds: Duration
        val Long.milliseconds: Duration
        val Long.seconds: Duration
        val Long.minutes: Duration
        val Long.hours: Duration
        val Long.days: Duration
        fun parse(value: String): Duration
    }
}
enum class DurationUnit { NANOSECONDS, MICROSECONDS, MILLISECONDS, SECONDS, MINUTES, HOURS, DAYS }
fun DurationUnit.toTimeUnit(): java.util.concurrent.TimeUnit
fun java.util.concurrent.TimeUnit.toDurationUnit(): DurationUnit
fun Int.toDuration(unit: DurationUnit): Duration
fun Long.toDuration(unit: DurationUnit): Duration
fun Double.toDuration(unit: DurationUnit): Duration
fun Duration.toJavaDuration(): java.time.Duration
fun java.time.Duration.toKotlinDuration(): Duration
data class TimedValue<T>(val value: T, val duration: Duration)
fun measureTime(block: () -> Unit): Duration
fun <T> measureTimedValue(block: () -> T): TimedValue<T>
