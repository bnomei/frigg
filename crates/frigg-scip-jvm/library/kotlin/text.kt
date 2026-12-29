package kotlin.text

import java.math.BigDecimal
import java.math.BigInteger
import java.math.MathContext
import java.nio.charset.Charset
import java.util.Locale
import java.util.regex.Pattern

typealias StringBuilder = java.lang.StringBuilder
typealias Appendable = java.lang.Appendable
typealias CharacterCodingException = java.nio.charset.CharacterCodingException

object Charsets { val UTF_8: Charset; val UTF_16: Charset; val UTF_16BE: Charset; val UTF_16LE: Charset; val US_ASCII: Charset; val ISO_8859_1: Charset; val UTF_32: Charset }
enum class RegexOption { IGNORE_CASE, MULTILINE, LITERAL, UNIX_LINES, COMMENTS, DOT_MATCHES_ALL, CANON_EQ }
class Regex(pattern: String) {
    constructor(pattern: String, option: RegexOption)
    constructor(pattern: String, options: Set<RegexOption>)
    val pattern: String
    val options: Set<RegexOption>
    infix fun matches(input: CharSequence): Boolean
    fun containsMatchIn(input: CharSequence): Boolean
    fun find(input: CharSequence, startIndex: Int = 0): MatchResult?
    fun findAll(input: CharSequence, startIndex: Int = 0): Sequence<MatchResult>
    fun matchEntire(input: CharSequence): MatchResult?
    fun matchAt(input: CharSequence, index: Int): MatchResult?
    fun matchesAt(input: CharSequence, index: Int): Boolean
    fun replace(input: CharSequence, replacement: String): String
    fun replace(input: CharSequence, transform: (MatchResult) -> CharSequence): String
    fun replaceFirst(input: CharSequence, replacement: String): String
    fun split(input: CharSequence, limit: Int = 0): List<String>
    fun toPattern(): java.util.regex.Pattern
    companion object { fun escape(literal: String): String; fun fromLiteral(literal: String): Regex; fun escapeReplacement(literal: String): String }
}
interface MatchResult {
    val range: IntRange
    val groups: MatchGroupCollection
    val value: String
    val groupValues: List<String>
    val destructured: Destructured
    fun next(): MatchResult?
    class Destructured { operator fun component1(): String; operator fun component2(): String; operator fun component3(): String; operator fun component4(): String; operator fun component5(): String; fun toList(): List<String> }
}
data class MatchGroup(val value: String, val range: IntRange)
interface MatchGroupCollection : Collection<MatchGroup?> { operator fun get(index: Int): MatchGroup? }
operator fun MatchGroupCollection.get(name: String): MatchGroup?

fun String.toRegex(): Regex
fun String.toRegex(option: RegexOption): Regex
fun String.toRegex(options: Set<RegexOption>): Regex
fun String.toPattern(flags: Int = 0): java.util.regex.Pattern
fun java.util.regex.Pattern.toRegex(): Regex
infix fun CharSequence.matches(regex: Regex): Boolean
fun buildString(builderAction: StringBuilder.() -> Unit): String
fun buildString(capacity: Int, builderAction: StringBuilder.() -> Unit): String
fun String(chars: CharArray): String
fun String(chars: CharArray, offset: Int, length: Int): String
fun String(bytes: ByteArray): String
fun String(bytes: ByteArray, charset: Charset): String
fun String(bytes: ByteArray, offset: Int, length: Int, charset: Charset): String
fun String(bytes: ByteArray, offset: Int, length: Int): String
fun String(codePoints: IntArray, offset: Int, length: Int): String
fun String(stringBuffer: StringBuffer): String
fun String(stringBuilder: StringBuilder): String

val CharSequence.indices: IntRange
val CharSequence.lastIndex: Int
fun CharSequence?.isNullOrEmpty(): Boolean
fun CharSequence?.isNullOrBlank(): Boolean
fun CharSequence.isEmpty(): Boolean
fun CharSequence.isNotEmpty(): Boolean
fun CharSequence.isBlank(): Boolean
fun CharSequence.isNotBlank(): Boolean
fun String?.orEmpty(): String
fun <R> CharSequence.ifEmpty(defaultValue: () -> R): R
fun String.ifEmpty(defaultValue: () -> String): String
fun <R> CharSequence.ifBlank(defaultValue: () -> R): R
fun String.ifBlank(defaultValue: () -> String): String
fun String.trim(): String
fun String.trim(predicate: (Char) -> Boolean): String
fun String.trim(vararg chars: Char): String
fun CharSequence.trim(): CharSequence
fun CharSequence.trim(predicate: (Char) -> Boolean): CharSequence
fun CharSequence.trim(vararg chars: Char): CharSequence
fun String.trimStart(): String
fun String.trimStart(vararg chars: Char): String
fun String.trimStart(predicate: (Char) -> Boolean): String
fun CharSequence.trimStart(predicate: (Char) -> Boolean): CharSequence
fun CharSequence.trimStart(vararg chars: Char): CharSequence
fun CharSequence.trimStart(): CharSequence
fun String.trimEnd(): String
fun String.trimEnd(vararg chars: Char): String
fun String.trimEnd(predicate: (Char) -> Boolean): String
fun CharSequence.trimEnd(predicate: (Char) -> Boolean): CharSequence
fun CharSequence.trimEnd(vararg chars: Char): CharSequence
fun CharSequence.trimEnd(): CharSequence
fun String.trimIndent(): String
fun String.trimMargin(marginPrefix: String = ""): String
fun String.prependIndent(indent: String = ""): String
fun String.replaceIndent(newIndent: String = ""): String
fun String.padStart(length: Int, padChar: Char = ' '): String
fun CharSequence.padStart(length: Int, padChar: Char = ' '): CharSequence
fun String.padEnd(length: Int, padChar: Char = ' '): String
fun CharSequence.padEnd(length: Int, padChar: Char = ' '): CharSequence
fun CharSequence.startsWith(prefix: CharSequence, ignoreCase: Boolean = false): Boolean
fun CharSequence.startsWith(char: Char, ignoreCase: Boolean = false): Boolean
fun String.startsWith(prefix: String, ignoreCase: Boolean = false): Boolean
fun String.startsWith(prefix: String, startIndex: Int, ignoreCase: Boolean = false): Boolean
fun CharSequence.startsWith(prefix: CharSequence, startIndex: Int, ignoreCase: Boolean = false): Boolean
fun CharSequence.endsWith(suffix: CharSequence, ignoreCase: Boolean = false): Boolean
fun CharSequence.endsWith(char: Char, ignoreCase: Boolean = false): Boolean
fun String.endsWith(suffix: String, ignoreCase: Boolean = false): Boolean
operator fun CharSequence.contains(other: CharSequence, ignoreCase: Boolean = false): Boolean
operator fun CharSequence.contains(char: Char, ignoreCase: Boolean = false): Boolean
operator fun CharSequence.contains(regex: Regex): Boolean
fun String?.equals(other: String?, ignoreCase: Boolean = false): Boolean
fun String.compareTo(other: String, ignoreCase: Boolean = false): Int
fun String?.contentEquals(other: CharSequence?): Boolean
fun String.contentEquals(stringBuilder: StringBuffer): Boolean
infix fun CharSequence?.contentEquals(other: CharSequence?): Boolean
fun CharSequence?.contentEquals(other: CharSequence?, ignoreCase: Boolean): Boolean
fun CharSequence.indexOf(char: Char, startIndex: Int = 0, ignoreCase: Boolean = false): Int
fun CharSequence.indexOf(string: String, startIndex: Int = 0, ignoreCase: Boolean = false): Int
fun CharSequence.lastIndexOf(char: Char, startIndex: Int = 0, ignoreCase: Boolean = false): Int
fun CharSequence.lastIndexOf(string: String, startIndex: Int = 0, ignoreCase: Boolean = false): Int
fun CharSequence.indexOfAny(chars: CharArray, startIndex: Int = 0, ignoreCase: Boolean = false): Int
fun CharSequence.indexOfAny(strings: Collection<String>, startIndex: Int = 0, ignoreCase: Boolean = false): Int
fun CharSequence.indexOfFirst(predicate: (Char) -> Boolean): Int
fun CharSequence.indexOfLast(predicate: (Char) -> Boolean): Int
fun CharSequence.regionMatches(thisOffset: Int, other: CharSequence, otherOffset: Int, length: Int, ignoreCase: Boolean = false): Boolean
fun String.regionMatches(thisOffset: Int, other: String, otherOffset: Int, length: Int, ignoreCase: Boolean = false): Boolean
fun CharSequence.split(vararg delimiters: String, ignoreCase: Boolean = false, limit: Int = 0): List<String>
fun CharSequence.split(vararg delimiters: Char, ignoreCase: Boolean = false, limit: Int = 0): List<String>
fun CharSequence.split(regex: Regex, limit: Int = 0): List<String>
fun CharSequence.split(regex: Pattern, limit: Int = 0): List<String>
fun CharSequence.splitToSequence(vararg delimiters: String, ignoreCase: Boolean = false, limit: Int = 0): Sequence<String>
fun CharSequence.splitToSequence(vararg delimiters: Char, ignoreCase: Boolean = false, limit: Int = 0): Sequence<String>
fun CharSequence.splitToSequence(regex: Regex, limit: Int = 0): Sequence<String>
fun CharSequence.lines(): List<String>
fun CharSequence.lineSequence(): Sequence<String>
fun CharSequence.reversed(): CharSequence
fun String.reversed(): String
fun CharSequence.repeat(n: Int): String
fun CharSequence.first(): Char
fun CharSequence.first(predicate: (Char) -> Boolean): Char
fun CharSequence.firstOrNull(): Char?
fun CharSequence.firstOrNull(predicate: (Char) -> Boolean): Char?
fun CharSequence.last(): Char
fun CharSequence.last(predicate: (Char) -> Boolean): Char
fun CharSequence.lastOrNull(): Char?
fun CharSequence.lastOrNull(predicate: (Char) -> Boolean): Char?
fun CharSequence.single(): Char
fun CharSequence.single(predicate: (Char) -> Boolean): Char
fun CharSequence.getOrNull(index: Int): Char?
fun CharSequence.any(): Boolean
fun CharSequence.any(predicate: (Char) -> Boolean): Boolean
fun CharSequence.all(predicate: (Char) -> Boolean): Boolean
fun CharSequence.none(predicate: (Char) -> Boolean): Boolean
fun CharSequence.none(): Boolean
fun CharSequence.count(): Int
fun CharSequence.count(predicate: (Char) -> Boolean): Int
fun CharSequence.forEach(action: (Char) -> Unit)
fun CharSequence.forEachIndexed(action: (index: Int, Char) -> Unit)
fun <R> CharSequence.map(transform: (Char) -> R): List<R>
fun <R> CharSequence.mapIndexed(transform: (index: Int, Char) -> R): List<R>
fun <R> CharSequence.fold(initial: R, operation: (acc: R, Char) -> R): R
fun <R> CharSequence.zip(other: CharSequence, transform: (Char, Char) -> R): List<R>
infix fun CharSequence.zip(other: CharSequence): List<Pair<Char, Char>>
fun String.filter(predicate: (Char) -> Boolean): String
fun CharSequence.filter(predicate: (Char) -> Boolean): CharSequence
fun String.filterNot(predicate: (Char) -> Boolean): String
fun CharSequence.filterNot(predicate: (Char) -> Boolean): CharSequence
fun String.takeWhile(predicate: (Char) -> Boolean): String
fun CharSequence.takeWhile(predicate: (Char) -> Boolean): CharSequence
fun String.takeLastWhile(predicate: (Char) -> Boolean): String
fun CharSequence.takeLastWhile(predicate: (Char) -> Boolean): CharSequence
fun String.dropWhile(predicate: (Char) -> Boolean): String
fun CharSequence.dropWhile(predicate: (Char) -> Boolean): CharSequence
fun String.dropLastWhile(predicate: (Char) -> Boolean): String
fun CharSequence.dropLastWhile(predicate: (Char) -> Boolean): CharSequence
fun String.take(n: Int): String
fun CharSequence.take(n: Int): CharSequence
fun String.takeLast(n: Int): String
fun CharSequence.takeLast(n: Int): CharSequence
fun String.drop(n: Int): String
fun CharSequence.drop(n: Int): CharSequence
fun String.dropLast(n: Int): String
fun CharSequence.dropLast(n: Int): CharSequence
fun CharSequence.toList(): List<Char>
fun CharSequence.toSet(): Set<Char>
fun CharSequence.asSequence(): Sequence<Char>
fun CharSequence.asIterable(): Iterable<Char>
fun CharSequence.iterator(): CharIterator
abstract class CharIterator : Iterator<Char>
fun CharSequence.chunked(size: Int): List<String>
fun <T> CharSequence.chunked(size: Int, transform: (CharSequence) -> T): List<T>
fun CharSequence.windowed(size: Int, step: Int = 1, partialWindows: Boolean = false): List<String>
fun <T> CharSequence.windowed(size: Int, step: Int = 0, partialWindows: Boolean = false, transform: (CharSequence) -> T): List<T>
fun CharSequence.substring(startIndex: Int, endIndex: Int): String
fun String.substring(startIndex: Int): String
fun String.substring(startIndex: Int, endIndex: Int): String
fun String.substring(range: IntRange): String
fun CharSequence.substring(range: IntRange): String
fun String.slice(indices: IntRange): String
fun CharSequence.slice(indices: IntRange): CharSequence
fun CharSequence.slice(indices: Iterable<Int>): CharSequence
fun String.slice(indices: Iterable<Int>): String
fun String.substringBefore(delimiter: String, missingDelimiterValue: String = ""): String
fun String.substringBefore(delimiter: Char, missingDelimiterValue: String = ""): String
fun String.substringAfter(delimiter: String, missingDelimiterValue: String = ""): String
fun String.substringAfter(delimiter: Char, missingDelimiterValue: String = ""): String
fun String.substringBeforeLast(delimiter: String, missingDelimiterValue: String = ""): String
fun String.substringBeforeLast(delimiter: Char, missingDelimiterValue: String = ""): String
fun String.substringAfterLast(delimiter: String, missingDelimiterValue: String = ""): String
fun String.substringAfterLast(delimiter: Char, missingDelimiterValue: String = ""): String
fun String.removePrefix(prefix: CharSequence): String
fun CharSequence.removePrefix(prefix: CharSequence): CharSequence
fun String.removeSuffix(suffix: CharSequence): String
fun CharSequence.removeSuffix(suffix: CharSequence): CharSequence
fun String.removeSurrounding(delimiter: CharSequence): String
fun String.removeSurrounding(prefix: CharSequence, suffix: CharSequence): String
fun CharSequence.removeSurrounding(prefix: CharSequence, suffix: CharSequence): CharSequence
fun CharSequence.removeSurrounding(delimiter: CharSequence): CharSequence
fun String.removeRange(startIndex: Int, endIndex: Int): String
fun String.removeRange(range: IntRange): String
fun CharSequence.removeRange(startIndex: Int, endIndex: Int): CharSequence
fun CharSequence.removeRange(range: IntRange): CharSequence
fun String.replace(oldChar: Char, newChar: Char, ignoreCase: Boolean = false): String
fun String.replace(oldValue: String, newValue: String, ignoreCase: Boolean = false): String
fun CharSequence.replace(regex: Regex, replacement: String): String
fun CharSequence.replace(regex: Regex, transform: (MatchResult) -> CharSequence): String
fun String.replaceFirst(oldValue: String, newValue: String, ignoreCase: Boolean = false): String
fun CharSequence.replaceFirst(regex: Regex, replacement: String): String
fun String.replaceFirst(oldChar: Char, newChar: Char, ignoreCase: Boolean = false): String
fun String.replaceBefore(delimiter: String, replacement: String, missingDelimiterValue: String = ""): String
fun String.replaceBefore(delimiter: Char, replacement: String, missingDelimiterValue: String = ""): String
fun String.replaceAfter(delimiter: String, replacement: String, missingDelimiterValue: String = ""): String
fun String.replaceAfter(delimiter: Char, replacement: String, missingDelimiterValue: String = ""): String
fun String.replaceRange(startIndex: Int, endIndex: Int, replacement: CharSequence): String
fun CharSequence.replaceRange(startIndex: Int, endIndex: Int, replacement: CharSequence): CharSequence
fun CharSequence.replaceRange(range: IntRange, replacement: CharSequence): CharSequence
fun String.replaceRange(range: IntRange, replacement: CharSequence): String
fun String.replaceFirstChar(transform: (Char) -> Any): String
fun CharSequence.commonPrefixWith(other: CharSequence, ignoreCase: Boolean = false): String
fun String.uppercase(): String
fun String.uppercase(locale: Locale): String
fun String.lowercase(): String
fun String.lowercase(locale: Locale): String
fun String.toUpperCase(): String
fun String.toUpperCase(locale: Locale): String
fun String.toLowerCase(): String
fun String.toLowerCase(locale: Locale): String
fun String.capitalize(): String
fun String.capitalize(locale: Locale): String
fun String.decapitalize(): String
fun String.decapitalize(locale: Locale): String
fun String.toInt(): Int
fun String.toInt(radix: Int): Int
fun String.toIntOrNull(): Int?
fun String.toIntOrNull(radix: Int): Int?
fun String.toLong(): Long
fun String.toLong(radix: Int): Long
fun String.toLongOrNull(): Long?
fun String.toLongOrNull(radix: Int): Long?
fun String.toShort(): Short
fun String.toShort(radix: Int): Short
fun String.toByte(): Byte
fun String.toByte(radix: Int): Byte
fun String.toFloat(): Float
fun String.toFloatOrNull(): Float?
fun String.toDouble(): Double
fun String.toDoubleOrNull(): Double?
fun String?.toBoolean(): Boolean
fun String.toBooleanStrict(): Boolean
fun String.toBooleanStrictOrNull(): Boolean?
fun String.toBigDecimal(): java.math.BigDecimal
fun String.toBigDecimal(mathContext: MathContext): BigDecimal
fun String.toBigInteger(): java.math.BigInteger
fun String.toBigInteger(radix: Int): BigInteger
fun String.toByteArray(charset: Charset = Charsets.UTF_8): ByteArray
fun String.encodeToByteArray(): ByteArray
fun String.encodeToByteArray(startIndex: Int = 0, endIndex: Int = 0, throwOnInvalidSequence: Boolean = false): ByteArray
fun ByteArray.decodeToString(): String
fun ByteArray.toString(charset: Charset): String
fun String.toCharArray(): CharArray
fun StringBuilder.toCharArray(destination: CharArray, destinationOffset: Int = 0, startIndex: Int = 0, endIndex: Int = 0)
fun String.toCharArray(startIndex: Int = 0, endIndex: Int = 0): CharArray
fun String.toCharArray(destination: CharArray, destinationOffset: Int = 0, startIndex: Int = 0, endIndex: Int = 0): CharArray
fun CharArray.concatToString(): String
fun String.format(vararg args: Any?): String
fun String.format(locale: Locale?, vararg args: Any?): String
fun Int.toString(radix: Int): String
fun Long.toString(radix: Int): String
fun Byte.toString(radix: Int): String
fun StringBuilder.appendLine(): StringBuilder
fun StringBuilder.appendLine(value: CharSequence?): StringBuilder
fun StringBuilder.appendLine(value: Any?): StringBuilder
fun StringBuilder.appendLine(value: Char): StringBuilder
fun Appendable.appendLine(): Appendable
fun Appendable.appendLine(value: CharSequence?): Appendable
fun Appendable.appendLine(value: Char): Appendable
fun StringBuilder.appendLine(value: StringBuffer?): StringBuilder
fun StringBuilder.appendLine(value: StringBuilder?): StringBuilder
fun StringBuilder.appendLine(value: Int): StringBuilder
fun StringBuilder.appendLine(value: Short): StringBuilder
fun StringBuilder.appendLine(value: Byte): StringBuilder
fun StringBuilder.appendLine(value: Long): StringBuilder
fun StringBuilder.appendLine(value: Float): StringBuilder
fun StringBuilder.appendLine(value: Double): StringBuilder
fun StringBuilder.appendLine(value: String?): StringBuilder
fun StringBuilder.appendLine(value: CharArray): StringBuilder
fun StringBuilder.appendLine(value: Boolean): StringBuilder
fun StringBuilder.appendln(value: CharSequence?): StringBuilder
fun StringBuilder.append(vararg value: String?): StringBuilder
fun <T : Appendable> T.append(vararg value: CharSequence?): T
fun StringBuilder.append(value: Byte): StringBuilder
fun StringBuilder.append(value: Short): StringBuilder
fun StringBuilder.append(obj: Any?): StringBuilder
fun StringBuilder.append(vararg value: Any?): StringBuilder
fun StringBuilder.clear(): StringBuilder
operator fun StringBuilder.set(index: Int, value: Char)
fun Char.isDigit(): Boolean
fun Char.isLetter(): Boolean
fun Char.isLetterOrDigit(): Boolean
fun Char.isWhitespace(): Boolean
fun Char.isUpperCase(): Boolean
fun Char.isLowerCase(): Boolean
fun Char.isISOControl(): Boolean
fun Char.isSurrogate(): Boolean
fun Char.isHighSurrogate(): Boolean
fun Char.isLowSurrogate(): Boolean
fun Char.uppercase(): String
fun Char.uppercase(locale: Locale): String
fun Char.lowercase(): String
fun Char.lowercase(locale: Locale): String
fun Char.uppercaseChar(): Char
fun Char.lowercaseChar(): Char
fun Char.titlecase(): String
fun Char.titlecase(locale: Locale): String
fun Char.titlecaseChar(): Char
fun Char.toUpperCase(): Char
fun Char.toLowerCase(): Char
fun Char.digitToInt(): Int
fun Char.digitToInt(radix: Int): Int
fun Char.digitToIntOrNull(): Int?
fun Char.digitToIntOrNull(radix: Int): Int?
fun Int.digitToChar(): Char
fun Int.digitToChar(radix: Int): Char
fun Char.equals(other: Char, ignoreCase: Boolean = false): Boolean
