package kotlin.collections

import java.util.Enumeration
import java.util.SortedMap
import java.util.TreeSet
import java.util.concurrent.ConcurrentMap
import kotlin.random.Random
import kotlin.reflect.KProperty

typealias Iterable<T> = java.lang.Iterable<out T>
typealias MutableIterable<T> = java.lang.Iterable<T>
typealias Collection<T> = java.util.Collection<out T>
typealias MutableCollection<T> = java.util.Collection<T>
typealias List<T> = java.util.List<out T>
typealias MutableList<T> = java.util.List<T>
typealias Set<T> = java.util.Set<out T>
typealias MutableSet<T> = java.util.Set<T>
typealias Map<K, V> = java.util.Map<K, out V>
typealias MutableMap<K, V> = java.util.Map<K, V>
typealias Iterator<T> = java.util.Iterator<out T>
typealias MutableIterator<T> = java.util.Iterator<T>
typealias ListIterator<T> = java.util.ListIterator<out T>
typealias MutableListIterator<T> = java.util.ListIterator<T>
typealias RandomAccess = java.util.RandomAccess
typealias ArrayList<T> = java.util.ArrayList<T>
typealias HashMap<K, V> = java.util.HashMap<K, V>
typealias LinkedHashMap<K, V> = java.util.LinkedHashMap<K, V>
typealias HashSet<T> = java.util.HashSet<T>
typealias LinkedHashSet<T> = java.util.LinkedHashSet<T>

abstract class AbstractCollection<T> : Collection<T>
abstract class AbstractMutableCollection<T> : java.util.AbstractCollection<T>()
abstract class AbstractList<T> : AbstractCollection<T>(), List<T>
abstract class AbstractMutableList<T> : java.util.AbstractList<T>()
abstract class AbstractSet<T> : AbstractCollection<T>(), Set<T>
abstract class AbstractMutableSet<T> : java.util.AbstractSet<T>()
abstract class AbstractMap<K, V> : Map<K, V>
abstract class AbstractMutableMap<K, V> : java.util.AbstractMap<K, V>()
abstract class AbstractIterator<T> : Iterator<T> { fun computeNext(); fun setNext(value: T); fun done() }
class ArrayDeque<E>() : AbstractMutableList<E>() {
    constructor(initialCapacity: Int)
    constructor(elements: Collection<E>)
    fun first(): E
    fun firstOrNull(): E?
    fun last(): E
    fun lastOrNull(): E?
    fun addFirst(element: E)
    fun addLast(element: E)
    fun removeFirst(): E
    fun removeFirstOrNull(): E?
    fun removeLast(): E
    fun removeLastOrNull(): E?
}
data class IndexedValue<out T>(val index: Int, val value: T)
interface Grouping<T, out K>
fun <T, K> Grouping<T, K>.eachCount(): Map<K, Int>
fun <T, K, R> Grouping<T, K>.fold(initialValue: R, operation: (accumulator: R, element: T) -> R): Map<K, R>

fun <T> listOf(): List<T>
fun <T> listOf(element: T): List<T>
fun <T> listOf(vararg elements: T): List<T>
fun <T : Any> listOfNotNull(element: T?): List<T>
fun <T : Any> listOfNotNull(vararg elements: T?): List<T>
fun <T> emptyList(): List<T>
fun <T> mutableListOf(): MutableList<T>
fun <T> mutableListOf(vararg elements: T): MutableList<T>
fun <T> arrayListOf(): ArrayList<T>
fun <T> arrayListOf(vararg elements: T): ArrayList<T>
fun <E> buildList(builderAction: MutableList<E>.() -> Unit): List<E>
fun <E> buildList(capacity: Int, builderAction: MutableList<E>.() -> Unit): List<E>
fun <T> List(size: Int, init: (index: Int) -> T): List<T>
fun <T> MutableList(size: Int, init: (index: Int) -> T): MutableList<T>
fun <T> setOf(): Set<T>
fun <T> setOf(element: T): Set<T>
fun <T> setOf(vararg elements: T): Set<T>
fun <T : Any> setOfNotNull(vararg elements: T?): Set<T>
fun <T : Any> setOfNotNull(element: T?): Set<T>
fun <T> emptySet(): Set<T>
fun <T> mutableSetOf(): MutableSet<T>
fun <T> mutableSetOf(vararg elements: T): MutableSet<T>
fun <T> hashSetOf(vararg elements: T): HashSet<T>
fun <T> hashSetOf(): HashSet<T>
fun <T> linkedSetOf(vararg elements: T): LinkedHashSet<T>
fun <T> linkedSetOf(): LinkedHashSet<T>
fun <T> sortedSetOf(vararg elements: T): java.util.TreeSet<T>
fun <T> sortedSetOf(comparator: Comparator<in T>, vararg elements: T): TreeSet<T>
fun <E> buildSet(builderAction: MutableSet<E>.() -> Unit): Set<E>
fun <T> buildSet(capacity: Int, builderAction: MutableSet<T>.() -> Unit): Set<T>
fun <K, V> mapOf(): Map<K, V>
fun <K, V> mapOf(pair: Pair<K, V>): Map<K, V>
fun <K, V> mapOf(vararg pairs: Pair<K, V>): Map<K, V>
fun <K, V> emptyMap(): Map<K, V>
fun <K, V> mutableMapOf(): MutableMap<K, V>
fun <K, V> mutableMapOf(vararg pairs: Pair<K, V>): MutableMap<K, V>
fun <K, V> hashMapOf(vararg pairs: Pair<K, V>): HashMap<K, V>
fun <T, R> hashMapOf(): HashMap<T, R>
fun <K, V> linkedMapOf(vararg pairs: Pair<K, V>): LinkedHashMap<K, V>
fun <T, R> linkedMapOf(): LinkedHashMap<T, R>
fun <K, V> sortedMapOf(vararg pairs: Pair<K, V>): java.util.SortedMap<K, V>
fun <T, R> sortedMapOf(comparator: Comparator<in T>, vararg pairs: Pair<T, R>): SortedMap<T, R>
fun <K, V> buildMap(builderAction: MutableMap<K, V>.() -> Unit): Map<K, V>
fun <K, V> buildMap(capacity: Int, builderAction: MutableMap<K, V>.() -> Unit): Map<K, V>

val <T> Collection<T>.indices: IntRange
val <T> List<T>.lastIndex: Int
fun <T> Collection<T>.isNotEmpty(): Boolean
fun <T> Collection<T>?.isNullOrEmpty(): Boolean
fun <T> Collection<T>?.orEmpty(): Collection<T>
fun <T> List<T>?.orEmpty(): List<T>
fun <T> Set<T>?.orEmpty(): Set<T>
// Both have the same type in nearly all code.
fun <T> Collection<T>.ifEmpty(defaultValue: () -> Collection<T>): Collection<T>
fun <T> List<T>.ifEmpty(defaultValue: () -> List<T>): List<T>
fun <T> Set<T>.ifEmpty(defaultValue: () -> Set<T>): Set<T>
fun <K, V> Map<K, V>.ifEmpty(defaultValue: () -> Map<K, V>): Map<K, V>
fun <T> Array<T>.ifEmpty(defaultValue: () -> Array<T>): Array<T>
fun <T> Collection<T>.containsAll(elements: Collection<T>): Boolean
fun <T> Collection<T>.random(): T
fun <T> Collection<T>.random(random: kotlin.random.Random): T
fun <T> Collection<T>.randomOrNull(): T?
fun <T> Array<out T>.randomOrNull(): T?
fun <T> Array<out T>.randomOrNull(random: Random): T?
fun <T> Collection<T>.randomOrNull(random: Random): T?
fun <T> List<T>.getOrNull(index: Int): T?
fun <T> List<T>.getOrElse(index: Int, defaultValue: (Int) -> T): T
operator fun <T> List<T>.component1(): T
operator fun <T> List<T>.component2(): T
operator fun <T> List<T>.component3(): T
operator fun <T> List<T>.component4(): T
operator fun <T> Array<out T>.component4(): T
operator fun <T> List<T>.component5(): T
operator fun <T> Array<out T>.component5(): T
fun <T> List<T>.takeLast(n: Int): List<T>
fun <T> List<T>.takeLastWhile(predicate: (T) -> Boolean): List<T>
fun <T> Array<out T>.takeLastWhile(predicate: (T) -> Boolean): List<T>
fun <T> List<T>.dropLast(n: Int): List<T>
fun <T> List<T>.dropLastWhile(predicate: (T) -> Boolean): List<T>
fun <T> Array<out T>.dropLastWhile(predicate: (T) -> Boolean): List<T>
fun <T> List<T>.slice(indices: IntRange): List<T>
fun <T> List<T>.slice(indices: Iterable<Int>): List<T>
fun <T> List<T>.asReversed(): List<T>
fun <T> MutableList<T>.asReversed(): MutableList<T>
fun <T, R> List<T>.foldRight(initial: R, operation: (T, acc: R) -> R): R
fun <T, R> Array<out T>.foldRight(initial: R, operation: (T, R) -> R): R
fun <S, T : S> List<T>.reduceRight(operation: (T, acc: S) -> S): S
fun <T, R : T> Array<out R>.reduceRight(operation: (R, T) -> T): T
fun <T> List<T>.binarySearch(element: T?, comparator: Comparator<in T>, fromIndex: Int = 0, toIndex: Int = 0): Int
fun <T> List<T>.binarySearch(fromIndex: Int = 0, toIndex: Int = 0, comparison: (T) -> Int): Int
fun <T> Array<out T>.binarySearch(element: T, comparator: Comparator<in T>, fromIndex: Int = 0, toIndex: Int = 0): Int
fun <T> Array<out T>.binarySearch(element: T, fromIndex: Int = 0, toIndex: Int = 0): Int
fun <T : Comparable<T>> List<T?>.binarySearch(element: T?, fromIndex: Int = 0, toIndex: Int = 0): Int
fun <T> Iterable<T>.reversed(): List<T>
fun <T> Iterable<T>.shuffled(): List<T>
fun <T> Iterable<T>.shuffled(random: kotlin.random.Random): List<T>
fun <T> Iterable<T>.asSequence(): Sequence<T>
fun <T> Iterable<T>.asIterable(): Iterable<T>
fun <T, C : Iterable<T>> C.onEach(action: (T) -> Unit): C
fun <T> Array<out T>.onEach(action: (T) -> Unit): Array<out T>
fun <T, R, K : Map<out T, R>> K.onEach(action: (java.util.Map.Entry<T, R>) -> Unit): K
fun <T, C : Iterable<T>> C.onEachIndexed(action: (index: Int, T) -> Unit): C
fun <T> Array<out T>.onEachIndexed(action: (Int, T) -> Unit): Array<out T>
fun <T, R, K : Map<out T, R>> K.onEachIndexed(action: (Int, java.util.Map.Entry<T, R>) -> Unit): K
infix fun <T> Iterable<T>.intersect(other: Iterable<T>): Set<T>
infix fun <T> Array<out T>.intersect(other: Iterable<T>): Set<T>
infix fun <T> Iterable<T>.union(other: Iterable<T>): Set<T>
infix fun <T> Array<out T>.union(other: Iterable<T>): Set<T>
infix fun <T> Iterable<T>.subtract(other: Iterable<T>): Set<T>
infix fun <T> Array<out T>.subtract(other: Iterable<T>): Set<T>
fun <T> Collection<T>.toTypedArray(): Array<T>
fun Collection<Int>.toIntArray(): IntArray
fun Collection<Long>.toLongArray(): LongArray
fun Array<out Long>.toLongArray(): LongArray
fun Collection<Byte>.toByteArray(): ByteArray
fun Collection<Char>.toCharArray(): CharArray
fun Array<out Char>.toCharArray(): CharArray
fun Collection<Float>.toFloatArray(): FloatArray
fun Array<out Float>.toFloatArray(): FloatArray
fun Collection<Double>.toDoubleArray(): DoubleArray
fun Array<out Double>.toDoubleArray(): DoubleArray
fun Collection<Boolean>.toBooleanArray(): BooleanArray
fun Array<out Boolean>.toBooleanArray(): BooleanArray
operator fun <T> Set<T>.plus(element: T): Set<T>
operator fun <T> Set<T>.plus(elements: Iterable<T>): Set<T>
operator fun <T> Set<T>.minus(element: T): Set<T>
operator fun <T> Set<T>.minus(elements: Iterable<T>): Set<T>
operator fun <T> MutableCollection<in T>.plusAssign(element: T)
operator fun <T> MutableCollection<in T>.plusAssign(elements: Iterable<T>)
operator fun <T> MutableCollection<in T>.minusAssign(element: T)
operator fun <T> MutableCollection<in T>.minusAssign(elements: Iterable<T>)
fun <T> MutableCollection<in T>.addAll(elements: Iterable<T>): Boolean
fun <T> MutableCollection<in T>.addAll(elements: Array<out T>): Boolean
fun <T> MutableCollection<in T>.addAll(elements: Sequence<T>): Boolean
fun <T> MutableCollection<in T>.removeAll(elements: Iterable<T>): Boolean
fun <T> MutableIterable<T>.removeAll(predicate: (T) -> Boolean): Boolean
fun <T> MutableCollection<out T>.removeAll(elements: Collection<T>): Boolean
fun <T> MutableCollection<in T>.removeAll(elements: Sequence<T>): Boolean
fun <T> MutableCollection<in T>.removeAll(elements: Array<out T>): Boolean
fun <T> MutableList<T>.removeAll(predicate: (T) -> Boolean): Boolean
fun <T> MutableIterable<T>.retainAll(predicate: (T) -> Boolean): Boolean
fun <T> MutableCollection<out T>.retainAll(elements: Collection<T>): Boolean
fun <T> MutableCollection<in T>.retainAll(elements: Iterable<T>): Boolean
fun <T> MutableCollection<in T>.retainAll(elements: Array<out T>): Boolean
fun <T> MutableCollection<in T>.retainAll(elements: Sequence<T>): Boolean
fun <T> MutableList<T>.retainAll(predicate: (T) -> Boolean): Boolean
fun <T> MutableList<T>.removeFirst(): T
fun <T> MutableList<T>.removeFirstOrNull(): T?
fun <T> MutableList<T>.removeLast(): T
fun <T> MutableList<T>.removeLastOrNull(): T?
fun <T : Comparable<T>> MutableList<T>.sort()
fun <T, R : Comparable<R>> MutableList<T>.sortBy(selector: (T) -> R?)
fun <T, R : Comparable<R>> Array<out T>.sortBy(selector: (T) -> R?)
fun <T, R : Comparable<R>> MutableList<T>.sortByDescending(selector: (T) -> R?)
fun <T, R : Comparable<R>> Array<out T>.sortByDescending(selector: (T) -> R?)
fun <T> MutableList<T>.sortWith(comparator: Comparator<in T>)
fun <T : Comparable<T>> MutableList<T>.sortDescending()
fun <T : Comparable<T>> Array<out T>.sortDescending()
fun <T : Comparable<T>> Array<out T>.sortDescending(fromIndex: Int, toIndex: Int)
fun <T> MutableList<T>.reverse()
fun <T> MutableList<T>.shuffle()
fun <T> MutableList<T>.fill(value: T)
fun <T> MutableList<T>.replaceAll(transformation: (T) -> T)
operator fun <T> Iterator<T>.iterator(): Iterator<T>
fun <T> Iterator<T>.forEach(operation: (T) -> Unit)
fun <T> Iterator<T>.asSequence(): Sequence<T>
fun <T> Iterator<T>.withIndex(): Iterator<IndexedValue<T>>

operator fun <K, V> Map<K, V>.contains(key: K): Boolean
operator fun <K, V> Map<K, V>.iterator(): Iterator<java.util.Map.Entry<K, V>>
operator fun <K, V> MutableMap<K, V>.set(key: K, value: V)
operator fun <K, V> java.util.Map.Entry<K, V>.component1(): K
operator fun <K, V> java.util.Map.Entry<K, V>.component2(): V
fun <K, V> java.util.Map.Entry<K, V>.toPair(): Pair<K, V>
fun <K, V> Map<K, V>.isNotEmpty(): Boolean
fun <K, V> Map<K, V>?.isNullOrEmpty(): Boolean
fun <K, V> Map<K, V>?.orEmpty(): Map<K, V>
fun <K, V> Map<K, V>.getValue(key: K): V
operator fun <T, R : T> Map<in String, T>.getValue(thisRef: Any?, property: KProperty<*>): R
operator fun <T, R : T> MutableMap<in String, out T>.getValue(thisRef: Any?, property: KProperty<*>): R
fun <K, V> Map<K, V>.getOrElse(key: K, defaultValue: () -> V): V
fun <K, V> MutableMap<K, V>.getOrPut(key: K, defaultValue: () -> V): V
fun <T, R> ConcurrentMap<T, R>.getOrPut(key: T, defaultValue: () -> R): R
fun <K, V> Map<K, V>.toList(): List<Pair<K, V>>
fun <K, V> Map<K, V>.toMap(): Map<K, V>
fun <K, V> Map<K, V>.toMutableMap(): MutableMap<K, V>
fun <K : Comparable<K>, V> Map<K, V>.toSortedMap(): java.util.SortedMap<K, V>
fun <K, V> Map<K, V>.toSortedMap(comparator: Comparator<in K>): java.util.SortedMap<K, V>
fun <K, V> Map<K, V>.asSequence(): Sequence<java.util.Map.Entry<K, V>>
fun <K, V> Map<K, V>.asIterable(): Iterable<java.util.Map.Entry<K, V>>
fun <K, V> Map<K, V>.forEach(action: (java.util.Map.Entry<K, V>) -> Unit)
fun <K, V, R> Map<K, V>.map(transform: (java.util.Map.Entry<K, V>) -> R): List<R>
fun <K, V, R : Any> Map<K, V>.mapNotNull(transform: (java.util.Map.Entry<K, V>) -> R?): List<R>
fun <K, V, R> Map<K, V>.flatMap(transform: (java.util.Map.Entry<K, V>) -> Iterable<R>): List<R>
fun <K, V, R> Map<K, V>.mapKeys(transform: (java.util.Map.Entry<K, V>) -> R): Map<R, V>
fun <K, V, R> Map<K, V>.mapValues(transform: (java.util.Map.Entry<K, V>) -> R): Map<K, R>
fun <K, V> Map<K, V>.filter(predicate: (java.util.Map.Entry<K, V>) -> Boolean): Map<K, V>
fun <K, V> Map<K, V>.filterNot(predicate: (java.util.Map.Entry<K, V>) -> Boolean): Map<K, V>
fun <K, V> Map<K, V>.filterKeys(predicate: (K) -> Boolean): Map<K, V>
fun <K, V> Map<K, V>.filterValues(predicate: (V) -> Boolean): Map<K, V>
fun <K, V> Map<K, V>.any(predicate: (java.util.Map.Entry<K, V>) -> Boolean): Boolean
fun <K, V> Map<K, V>.all(predicate: (java.util.Map.Entry<K, V>) -> Boolean): Boolean
fun <K, V> Map<K, V>.none(predicate: (java.util.Map.Entry<K, V>) -> Boolean): Boolean
fun <K, V> Map<K, V>.count(): Int
fun <K, V> Map<K, V>.count(predicate: (java.util.Map.Entry<K, V>) -> Boolean): Int
fun <K, V, R : Comparable<R>> Map<K, V>.maxByOrNull(selector: (java.util.Map.Entry<K, V>) -> R): java.util.Map.Entry<K, V>?
fun <K, V, R : Comparable<R>> Map<K, V>.minByOrNull(selector: (java.util.Map.Entry<K, V>) -> R): java.util.Map.Entry<K, V>?
operator fun <K, V> Map<K, V>.plus(pair: Pair<K, V>): Map<K, V>
operator fun <K, V> Map<K, V>.plus(pairs: Iterable<Pair<K, V>>): Map<K, V>
operator fun <K, V> Map<K, V>.plus(map: Map<K, V>): Map<K, V>
operator fun <K, V> Map<K, V>.minus(key: K): Map<K, V>
operator fun <K, V> Map<K, V>.minus(keys: Iterable<K>): Map<K, V>
operator fun <K, V> MutableMap<in K, in V>.plusAssign(pair: Pair<K, V>)
operator fun <K, V> MutableMap<in K, in V>.plusAssign(map: Map<K, V>)
operator fun <T> MutableCollection<in T>.plusAssign(elements: Array<T>)
operator fun <T> MutableCollection<in T>.plusAssign(elements: Sequence<T>)
operator fun <T, R> MutableMap<in T, in R>.plusAssign(pairs: Iterable<Pair<T, R>>)
operator fun <T, R> MutableMap<in T, in R>.plusAssign(pairs: Array<out Pair<T, R>>)
operator fun <T, R> MutableMap<in T, in R>.plusAssign(pairs: Sequence<Pair<T, R>>)
operator fun <K, V> MutableMap<K, V>.minusAssign(key: K)
fun <K, V> MutableMap<in K, in V>.putAll(pairs: Iterable<Pair<K, V>>)
fun <T, R> MutableMap<in T, in R>.putAll(pairs: Array<out Pair<T, R>>)
fun <T, R> MutableMap<in T, in R>.putAll(pairs: Sequence<Pair<T, R>>)
fun <K, V> Map<K, V>.withDefault(defaultValue: (key: K) -> V): Map<K, V>
fun <T, R> MutableMap<T, R>.withDefault(defaultValue: (T) -> R): MutableMap<T, R>

val <T> Array<T>.indices: IntRange
val <T> Array<T>.lastIndex: Int
operator fun <T> Enumeration<T>.iterator(): Iterator<T>
operator fun <T, R> MutableMap<T, R>.iterator(): MutableIterator<java.util.Map.Entry<T, R>>
operator fun <T> Array<T>.component1(): T
operator fun <T> Array<T>.component2(): T
operator fun <T> Array<T>.component3(): T
fun <T> Array<T>.clone(): Array<T>
fun <T> Array<T>.isEmpty(): Boolean
fun <T> Array<T>.isNotEmpty(): Boolean
fun <T> Array<T>?.isNullOrEmpty(): Boolean
fun <T> Array<T>?.orEmpty(): Array<T>
fun <T> Array<T>.getOrNull(index: Int): T?
fun <T> Array<T>.getOrElse(index: Int, defaultValue: (Int) -> T): T
fun <T> Array<T>.reversed(): List<T>
fun <T> Array<T>.reversedArray(): Array<T>
fun <T> Array<T>.takeLast(n: Int): List<T>
fun <T> Array<T>.dropLast(n: Int): List<T>
fun <T> Array<T>.slice(indices: IntRange): List<T>
fun <T> Array<out T>.slice(indices: Iterable<Int>): List<T>
fun <T> Array<T>.sliceArray(indices: IntRange): Array<T>
fun <T> Array<T>.sliceArray(indices: Collection<Int>): Array<T>
fun <T> Array<T>.asList(): List<T>
fun <T> Array<T>.asSequence(): Sequence<T>
fun <T> Array<T>.asIterable(): Iterable<T>
fun <T> Array<T>.copyOf(): Array<T>
fun <T> Array<T>.copyOf(newSize: Int): Array<T>
fun <T> Array<T>.copyOf(newSize: Int, init: (Int) -> T): Array<T>
fun <T> Array<T>.copyOfRange(fromIndex: Int, toIndex: Int): Array<T>
fun <T> Array<T>.copyInto(destination: Array<T>, destinationOffset: Int = 0, startIndex: Int = 0, endIndex: Int = 0): Array<T>
fun <T> Array<T>.contentEquals(other: Array<T>): Boolean
fun <T> Array<T>.contentHashCode(): Int
fun <T> Array<T>.contentToString(): String
fun <T> Array<T>.contentDeepEquals(other: Array<T>): Boolean
fun <T> Array<T>.contentDeepToString(): String
fun <T> Array<T>.contentDeepHashCode(): Int
fun <T> Array<T>.fill(element: T, fromIndex: Int = 0, toIndex: Int = 0)
fun <T> Array<T>.sort()
fun <T : Comparable<T>> Array<out T>.sort(fromIndex: Int = 0, toIndex: Int = 0)
fun <T> Array<T>.sortWith(comparator: Comparator<in T>)
fun <T> Array<out T>.sortWith(comparator: Comparator<in T>, fromIndex: Int = 0, toIndex: Int = 0)
fun <T> Array<T>.sortedArray(): Array<T>
fun <T> Array<T>.sortedArrayWith(comparator: Comparator<in T>): Array<T>
fun <T> Array<T>.reverse()
fun <T> Array<T>.reverse(fromIndex: Int, toIndex: Int)
fun <T> Array<T>.shuffle()
fun <T> Array<T>.shuffle(random: Random)
fun <T> MutableList<T>.shuffle(random: Random)
fun <T> Array<T>.random(): T
fun <T> Array<out T>.random(random: Random): T
fun Array<Int>.toIntArray(): IntArray
fun Array<Byte>.toByteArray(): ByteArray
operator fun <T> Array<T>.plus(element: T): Array<T>
operator fun <T> Array<T>.plus(elements: Array<T>): Array<T>
operator fun <T> Array<T>.plus(elements: Collection<T>): Array<T>

fun <T> Iterable<T>.any(): Boolean
fun <T> Iterable<T>.any(predicate: (T) -> Boolean): Boolean
fun <T> Iterable<T>.all(predicate: (T) -> Boolean): Boolean
fun <T> Iterable<T>.none(): Boolean
fun <T> Iterable<T>.none(predicate: (T) -> Boolean): Boolean
fun <T> Iterable<T>.count(): Int
fun <T> Iterable<T>.count(predicate: (T) -> Boolean): Int
operator fun <T> Iterable<T>.contains(element: T): Boolean
fun <T> Iterable<T>.indexOf(element: T): Int
fun <T> Iterable<T>.indexOfFirst(predicate: (T) -> Boolean): Int
fun <T> Iterable<T>.indexOfLast(predicate: (T) -> Boolean): Int
fun <T> Iterable<T>.elementAt(index: Int): T
fun <T> Iterable<T>.elementAtOrNull(index: Int): T?
fun <T> Iterable<T>.elementAtOrElse(index: Int, defaultValue: (Int) -> T): T
fun <T> Iterable<T>.first(): T
fun <T> Iterable<T>.first(predicate: (T) -> Boolean): T
fun <T> Iterable<T>.firstOrNull(): T?
fun <T> Iterable<T>.firstOrNull(predicate: (T) -> Boolean): T?
fun <T, R : Any> Iterable<T>.firstNotNullOf(transform: (T) -> R?): R
fun <T, R : Any> Iterable<T>.firstNotNullOfOrNull(transform: (T) -> R?): R?
fun <T> Iterable<T>.last(): T
fun <T> Iterable<T>.last(predicate: (T) -> Boolean): T
fun <T> Iterable<T>.lastOrNull(): T?
fun <T> Iterable<T>.lastOrNull(predicate: (T) -> Boolean): T?
fun <T> Iterable<T>.single(): T
fun <T> Iterable<T>.single(predicate: (T) -> Boolean): T
fun <T> Iterable<T>.singleOrNull(): T?
fun <T> Iterable<T>.singleOrNull(predicate: (T) -> Boolean): T?
fun <T> Iterable<T>.find(predicate: (T) -> Boolean): T?
fun <T> Iterable<T>.findLast(predicate: (T) -> Boolean): T?
fun <T> Iterable<T>.filter(predicate: (T) -> Boolean): List<T>
fun <T> Iterable<T>.filterNot(predicate: (T) -> Boolean): List<T>
fun <T> Iterable<T>.filterIndexed(predicate: (index: Int, T) -> Boolean): List<T>
fun <T : Any> Iterable<T?>.filterNotNull(): List<T>
fun <R> Iterable<*>.filterIsInstance(): List<R>
fun <R> Iterable<*>.filterIsInstance(klass: java.lang.Class<R>): List<R>
fun <T, C : MutableCollection<in T>> Iterable<T>.filterTo(destination: C, predicate: (T) -> Boolean): C
fun <T, R> Iterable<T>.map(transform: (T) -> R): List<R>
fun <T, R> Iterable<T>.mapIndexed(transform: (index: Int, T) -> R): List<R>
fun <T, R : Any> Iterable<T>.mapNotNull(transform: (T) -> R?): List<R>
fun <T, R : Any> Iterable<T>.mapIndexedNotNull(transform: (index: Int, T) -> R?): List<R>
fun <T, R, C : MutableCollection<in R>> Iterable<T>.mapTo(destination: C, transform: (T) -> R): C
fun <T, R : Any, C : MutableCollection<in R>> Iterable<T>.mapNotNullTo(destination: C, transform: (T) -> R?): C
fun <T, R> Iterable<T>.flatMap(transform: (T) -> Iterable<R>): List<R>
fun <T> Iterable<out Iterable<T>>.flatten(): List<T>
fun <T> Iterable<T>.take(n: Int): List<T>
fun <T> Iterable<T>.takeWhile(predicate: (T) -> Boolean): List<T>
fun <T> Iterable<T>.drop(n: Int): List<T>
fun <T> Iterable<T>.dropWhile(predicate: (T) -> Boolean): List<T>
fun <T> Iterable<T>.distinct(): List<T>
fun <T, K> Iterable<T>.distinctBy(selector: (T) -> K): List<T>
fun <T : Comparable<T>> Iterable<T>.sorted(): List<T>
fun <T : Comparable<T>> Iterable<T>.sortedDescending(): List<T>
fun <T, R : Comparable<R>> Iterable<T>.sortedBy(selector: (T) -> R?): List<T>
fun <T, R : Comparable<R>> Iterable<T>.sortedByDescending(selector: (T) -> R?): List<T>
fun <T> Iterable<T>.sortedWith(comparator: Comparator<in T>): List<T>
fun <T> Iterable<T>.withIndex(): Iterable<IndexedValue<T>>
fun <T, R> Iterable<T>.zip(other: Iterable<R>): List<Pair<T, R>>
fun <T, R, V> Iterable<T>.zip(other: Iterable<R>, transform: (a: T, b: R) -> V): List<V>
fun <T> Iterable<T>.zipWithNext(): List<Pair<T, T>>
fun <T, R> Iterable<T>.zipWithNext(transform: (a: T, b: T) -> R): List<R>
fun <T> Iterable<T>.chunked(size: Int): List<List<T>>
fun <T, R> Iterable<T>.chunked(size: Int, transform: (List<T>) -> R): List<R>
fun <T> Iterable<T>.windowed(size: Int, step: Int = 1, partialWindows: Boolean = false): List<List<T>>
fun <T, R> Iterable<T>.windowed(size: Int, step: Int = 0, partialWindows: Boolean = false, transform: (List<T>) -> R): List<R>
operator fun <T> Iterable<T>.plus(element: T): List<T>
operator fun <T> Iterable<T>.plus(elements: Iterable<T>): List<T>
operator fun <T> Iterable<T>.plus(elements: Array<out T>): List<T>
operator fun <T> Collection<T>.plus(elements: Array<out T>): List<T>
operator fun <T> Iterable<T>.plus(elements: Sequence<T>): List<T>
operator fun <T> Collection<T>.plus(elements: Sequence<T>): List<T>
operator fun <T, R> Map<out T, R>.plus(pairs: Array<out Pair<T, R>>): Map<T, R>
operator fun <T, R> Map<out T, R>.plus(pairs: Sequence<Pair<T, R>>): Map<T, R>
operator fun <T> Set<T>.plus(elements: Array<out T>): Set<T>
operator fun <T> Set<T>.plus(elements: Sequence<T>): Set<T>
operator fun <T> Iterable<T>.minus(element: T): List<T>
operator fun <T> Iterable<T>.minus(elements: Iterable<T>): List<T>
fun <T> Iterable<T>.forEach(action: (T) -> Unit)
fun <T> Iterable<T>.forEachIndexed(action: (index: Int, T) -> Unit)
fun <T, R> Iterable<T>.fold(initial: R, operation: (acc: R, T) -> R): R
fun <T, R> Iterable<T>.foldIndexed(initial: R, operation: (index: Int, acc: R, T) -> R): R
fun <S, T : S> Iterable<T>.reduce(operation: (acc: S, T) -> S): S
fun <S, T : S> Iterable<T>.reduceOrNull(operation: (acc: S, T) -> S): S?
fun <T, R> Iterable<T>.scan(initial: R, operation: (acc: R, T) -> R): List<R>
fun <T, R> Iterable<T>.runningFold(initial: R, operation: (acc: R, T) -> R): List<R>
fun <T, K> Iterable<T>.groupBy(keySelector: (T) -> K): Map<K, List<T>>
fun <T, K, V> Iterable<T>.groupBy(keySelector: (T) -> K, valueTransform: (T) -> V): Map<K, List<V>>
fun <T, K> Iterable<T>.groupingBy(keySelector: (T) -> K): Grouping<T, K>
fun <T, K, V> Iterable<T>.associate(transform: (T) -> Pair<K, V>): Map<K, V>
fun <T, K> Iterable<T>.associateBy(keySelector: (T) -> K): Map<K, T>
fun <T, K, V> Iterable<T>.associateBy(keySelector: (T) -> K, valueTransform: (T) -> V): Map<K, V>
fun <K, V> Iterable<K>.associateWith(valueSelector: (K) -> V): Map<K, V>
fun <T> Iterable<T>.partition(predicate: (T) -> Boolean): Pair<List<T>, List<T>>
fun <T, R> Iterable<Pair<T, R>>.unzip(): Pair<List<T>, List<R>>
fun <T> Iterable<T>.joinToString(separator: CharSequence = "", prefix: CharSequence = "", postfix: CharSequence = "", limit: Int = 0, truncated: CharSequence = "", transform: ((T) -> CharSequence)? = null): String
fun <T, A : Appendable> Iterable<T>.joinTo(buffer: A, separator: CharSequence = "", prefix: CharSequence = "", postfix: CharSequence = "", limit: Int = 0, truncated: CharSequence = "", transform: ((T) -> CharSequence)? = null): A
fun <T, N> Iterable<T>.sumOf(selector: (T) -> N): N
fun <T> Iterable<T>.sumBy(selector: (T) -> Int): Int
fun <T : Number> Iterable<T>.sum(): T
fun Iterable<Byte>.sum(): Int
fun Iterable<Short>.sum(): Int
fun Iterable<Number>.average(): Double
fun <T : Comparable<T>> Iterable<T>.max(): T
fun <T : Comparable<T>> Iterable<T>.min(): T
fun <T : Comparable<T>> Iterable<T>.maxOrNull(): T?
fun <T : Comparable<T>> Iterable<T>.minOrNull(): T?
fun <T, R : Comparable<R>> Iterable<T>.maxBy(selector: (T) -> R): T
fun <T, R : Comparable<R>> Iterable<T>.minBy(selector: (T) -> R): T
fun <T, R : Comparable<R>> Iterable<T>.maxByOrNull(selector: (T) -> R): T?
fun <T, R : Comparable<R>> Iterable<T>.minByOrNull(selector: (T) -> R): T?
fun <T, R : Comparable<R>> Iterable<T>.maxOf(selector: (T) -> R): R
fun <T, R : Comparable<R>> Iterable<T>.minOf(selector: (T) -> R): R
fun <T, R : Comparable<R>> Iterable<T>.maxOfOrNull(selector: (T) -> R): R?
fun <T, R : Comparable<R>> Iterable<T>.minOfOrNull(selector: (T) -> R): R?
fun <T> Iterable<T>.maxWith(comparator: Comparator<in T>): T
fun <T> Iterable<T>.maxWithOrNull(comparator: Comparator<in T>): T?
fun <T> Iterable<T>.minWithOrNull(comparator: Comparator<in T>): T?
fun <T> Iterable<T>.toList(): List<T>
fun <T> Iterable<T>.toMutableList(): MutableList<T>
fun <T> Iterable<T>.toSet(): Set<T>
fun <T> Iterable<T>.toMutableSet(): MutableSet<T>
fun <T> Iterable<T>.toHashSet(): HashSet<T>
fun <T : Comparable<T>> Iterable<T>.toSortedSet(): java.util.SortedSet<T>
fun <T> Iterable<T>.toSortedSet(comparator: Comparator<in T>): java.util.SortedSet<T>
fun <T, C : MutableCollection<in T>> Iterable<T>.toCollection(destination: C): C
fun <K, V> Iterable<Pair<K, V>>.toMap(): Map<K, V>
fun <K, V, M : MutableMap<in K, in V>> Iterable<Pair<K, V>>.toMap(destination: M): M

fun <T> Array<T>.any(): Boolean
fun <T> Array<T>.any(predicate: (T) -> Boolean): Boolean
fun <T, R> Map<out T, R>.any(): Boolean
fun <T> Array<T>.all(predicate: (T) -> Boolean): Boolean
fun <T> Array<T>.none(): Boolean
fun <T> Array<T>.none(predicate: (T) -> Boolean): Boolean
fun <T, R> Map<out T, R>.none(): Boolean
fun <T> Array<T>.count(): Int
fun <T> Array<T>.count(predicate: (T) -> Boolean): Int
operator fun <T> Array<T>.contains(element: T): Boolean
fun <T> Array<T>.indexOf(element: T): Int
fun <T> Array<T>.indexOfFirst(predicate: (T) -> Boolean): Int
fun <T> Array<T>.indexOfLast(predicate: (T) -> Boolean): Int
fun <T> Array<T>.elementAt(index: Int): T
fun <T> Array<T>.elementAtOrNull(index: Int): T?
fun <T> Array<T>.elementAtOrElse(index: Int, defaultValue: (Int) -> T): T
fun <T> Array<T>.first(): T
fun <T> Array<T>.first(predicate: (T) -> Boolean): T
fun <T> Array<T>.firstOrNull(): T?
fun <T> Array<T>.firstOrNull(predicate: (T) -> Boolean): T?
fun <T, R : Any> Array<T>.firstNotNullOf(transform: (T) -> R?): R
fun <T, R, K : Any> Map<out T, R>.firstNotNullOf(transform: (java.util.Map.Entry<T, R>) -> K?): K
fun <T, R : Any> Array<T>.firstNotNullOfOrNull(transform: (T) -> R?): R?
fun <T, R, K : Any> Map<out T, R>.firstNotNullOfOrNull(transform: (java.util.Map.Entry<T, R>) -> K?): K?
fun <T> Array<T>.last(): T
fun <T> Array<T>.last(predicate: (T) -> Boolean): T
fun <T> Array<T>.lastOrNull(): T?
fun <T> Array<T>.lastOrNull(predicate: (T) -> Boolean): T?
fun <T> Array<T>.single(): T
fun <T> Array<T>.single(predicate: (T) -> Boolean): T
fun <T> Array<T>.singleOrNull(): T?
fun <T> Array<T>.singleOrNull(predicate: (T) -> Boolean): T?
fun <T> Array<T>.find(predicate: (T) -> Boolean): T?
fun <T> Array<T>.findLast(predicate: (T) -> Boolean): T?
fun <T> Array<T>.filter(predicate: (T) -> Boolean): List<T>
fun <T> Array<T>.filterNot(predicate: (T) -> Boolean): List<T>
fun <T> Array<T>.filterIndexed(predicate: (index: Int, T) -> Boolean): List<T>
fun <T : Any> Array<T?>.filterNotNull(): List<T>
fun <R> Array<*>.filterIsInstance(): List<R>
fun <R> Array<*>.filterIsInstance(klass: java.lang.Class<R>): List<R>
fun <T, C : MutableCollection<in T>> Array<T>.filterTo(destination: C, predicate: (T) -> Boolean): C
fun <T, R, K : MutableMap<in T, in R>> Map<out T, R>.filterTo(destination: K, predicate: (java.util.Map.Entry<T, R>) -> Boolean): K
fun <T, R> Array<T>.map(transform: (T) -> R): List<R>
fun <T, R> Array<T>.mapIndexed(transform: (index: Int, T) -> R): List<R>
fun <T, R : Any> Array<T>.mapNotNull(transform: (T) -> R?): List<R>
fun <T, R : Any> Array<T>.mapIndexedNotNull(transform: (index: Int, T) -> R?): List<R>
fun <T, R, C : MutableCollection<in R>> Array<T>.mapTo(destination: C, transform: (T) -> R): C
fun <T, R, K, V : MutableCollection<in K>> Map<out T, R>.mapTo(destination: V, transform: (java.util.Map.Entry<T, R>) -> K): V
fun <T, R : Any, C : MutableCollection<in R>> Array<T>.mapNotNullTo(destination: C, transform: (T) -> R?): C
fun <T, R, K : Any, V : MutableCollection<in K>> Map<out T, R>.mapNotNullTo(destination: V, transform: (java.util.Map.Entry<T, R>) -> K?): V
fun <T, R> Array<T>.flatMap(transform: (T) -> Iterable<R>): List<R>
fun <T> Array<out Iterable<T>>.flatten(): List<T>
fun <T> Array<out Array<out T>>.flatten(): List<T>
fun <T> Array<T>.take(n: Int): List<T>
fun <T> Array<T>.takeWhile(predicate: (T) -> Boolean): List<T>
fun <T> Array<T>.drop(n: Int): List<T>
fun <T> Array<T>.dropWhile(predicate: (T) -> Boolean): List<T>
fun <T> Array<T>.distinct(): List<T>
fun <T, K> Array<T>.distinctBy(selector: (T) -> K): List<T>
fun <T : Comparable<T>> Array<T>.sorted(): List<T>
fun <T : Comparable<T>> Array<T>.sortedDescending(): List<T>
fun <T, R : Comparable<R>> Array<T>.sortedBy(selector: (T) -> R?): List<T>
fun <T, R : Comparable<R>> Array<T>.sortedByDescending(selector: (T) -> R?): List<T>
fun <T> Array<T>.sortedWith(comparator: Comparator<in T>): List<T>
fun <T> Array<T>.withIndex(): Iterable<IndexedValue<T>>
fun <T, R> Array<T>.zip(other: Iterable<R>): List<Pair<T, R>>
fun <T, R, V> Array<T>.zip(other: Iterable<R>, transform: (a: T, b: R) -> V): List<V>
infix fun <T, R> Array<out T>.zip(other: Array<out R>): List<Pair<T, R>>
fun <T, R, K> Array<out T>.zip(other: Array<out R>, transform: (T, R) -> K): List<K>
infix fun <T, R> Iterable<T>.zip(other: Array<out R>): List<Pair<T, R>>
fun <T, R, K> Iterable<T>.zip(other: Array<out R>, transform: (T, R) -> K): List<K>
fun <T> Array<T>.forEach(action: (T) -> Unit)
fun <T> Array<T>.forEachIndexed(action: (index: Int, T) -> Unit)
fun <T, R> Array<T>.fold(initial: R, operation: (acc: R, T) -> R): R
fun <T, R, K> Grouping<T, R>.fold(initialValueSelector: (R, T) -> K, operation: (R, K, T) -> K): Map<R, K>
fun <T, R> Array<T>.foldIndexed(initial: R, operation: (index: Int, acc: R, T) -> R): R
fun <S, T : S> Array<T>.reduce(operation: (acc: S, T) -> S): S
fun <T, R : T, K> Grouping<R, K>.reduce(operation: (K, T, R) -> T): Map<K, T>
fun <S, T : S> Array<T>.reduceOrNull(operation: (acc: S, T) -> S): S?
fun <T, R> Array<T>.scan(initial: R, operation: (acc: R, T) -> R): List<R>
fun <T, R> Array<T>.runningFold(initial: R, operation: (acc: R, T) -> R): List<R>
fun <T, K> Array<T>.groupBy(keySelector: (T) -> K): Map<K, List<T>>
fun <T, K, V> Array<T>.groupBy(keySelector: (T) -> K, valueTransform: (T) -> V): Map<K, List<V>>
fun <T, K> Array<T>.groupingBy(keySelector: (T) -> K): Grouping<T, K>
fun <T, K, V> Array<T>.associate(transform: (T) -> Pair<K, V>): Map<K, V>
fun <T, K> Array<T>.associateBy(keySelector: (T) -> K): Map<K, T>
fun <T, K, V> Array<T>.associateBy(keySelector: (T) -> K, valueTransform: (T) -> V): Map<K, V>
fun <K, V> Array<K>.associateWith(valueSelector: (K) -> V): Map<K, V>
fun <T> Array<T>.partition(predicate: (T) -> Boolean): Pair<List<T>, List<T>>
fun <T, R> Array<Pair<T, R>>.unzip(): Pair<List<T>, List<R>>
fun <T> Array<T>.joinToString(separator: CharSequence = "", prefix: CharSequence = "", postfix: CharSequence = "", limit: Int = 0, truncated: CharSequence = "", transform: ((T) -> CharSequence)? = null): String
fun <T, A : Appendable> Array<T>.joinTo(buffer: A, separator: CharSequence = "", prefix: CharSequence = "", postfix: CharSequence = "", limit: Int = 0, truncated: CharSequence = "", transform: ((T) -> CharSequence)? = null): A
fun <T, N> Array<T>.sumOf(selector: (T) -> N): N
fun <T> Array<T>.sumBy(selector: (T) -> Int): Int
fun <T : Number> Array<T>.sum(): T
fun Array<Byte>.sum(): Int
fun Array<Short>.sum(): Int
fun Array<Number>.average(): Double
fun <T : Comparable<T>> Array<T>.max(): T
fun <T : Comparable<T>> Array<T>.min(): T
fun <T : Comparable<T>> Array<T>.maxOrNull(): T?
fun <T : Comparable<T>> Array<T>.minOrNull(): T?
fun <T, R : Comparable<R>> Array<T>.maxBy(selector: (T) -> R): T
fun <T, R : Comparable<R>> Array<T>.minBy(selector: (T) -> R): T
fun <T, R : Comparable<R>> Array<T>.maxByOrNull(selector: (T) -> R): T?
fun <T, R : Comparable<R>> Array<T>.minByOrNull(selector: (T) -> R): T?
fun <T, R : Comparable<R>> Array<T>.maxOf(selector: (T) -> R): R
fun <T, R : Comparable<R>> Array<T>.minOf(selector: (T) -> R): R
fun <T, R : Comparable<R>> Array<T>.maxOfOrNull(selector: (T) -> R): R?
fun <T, R : Comparable<R>> Array<T>.minOfOrNull(selector: (T) -> R): R?
fun <T> Array<T>.maxWith(comparator: Comparator<in T>): T
fun <T> Array<T>.maxWithOrNull(comparator: Comparator<in T>): T?
fun <T> Array<T>.minWithOrNull(comparator: Comparator<in T>): T?
fun <T> Array<T>.toList(): List<T>
fun <T> Enumeration<T>.toList(): List<T>
fun <T> Array<T>.toMutableList(): MutableList<T>
fun <T> Array<T>.toSet(): Set<T>
fun <T> Array<T>.toMutableSet(): MutableSet<T>
fun <T> Array<T>.toHashSet(): HashSet<T>
fun <T : Comparable<T>> Array<T>.toSortedSet(): java.util.SortedSet<T>
fun <T> Array<T>.toSortedSet(comparator: Comparator<in T>): java.util.SortedSet<T>
fun <T, C : MutableCollection<in T>> Array<T>.toCollection(destination: C): C
fun <K, V> Array<Pair<K, V>>.toMap(): Map<K, V>
fun <K, V, M : MutableMap<in K, in V>> Array<Pair<K, V>>.toMap(destination: M): M
fun <T, R> Sequence<Pair<T, R>>.toMap(): Map<T, R>
fun <T, R, K : MutableMap<in T, in R>> Sequence<Pair<T, R>>.toMap(destination: K): K
fun <T, R, K : MutableMap<in T, in R>> Map<out T, R>.toMap(destination: K): K
