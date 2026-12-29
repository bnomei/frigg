package kotlin.comparisons

fun <T : Comparable<T>> maxOf(a: T, b: T): T
fun <T : Comparable<T>> maxOf(a: T, b: T, c: T): T
fun <T : Comparable<T>> minOf(a: T, b: T): T
fun <T : Comparable<T>> minOf(a: T, b: T, c: T): T
fun <T> compareBy(selector: (T) -> Comparable<*>?): Comparator<T>
fun <T> compareBy(vararg selectors: (T) -> Comparable<*>?): Comparator<T>
fun <T, K> compareBy(comparator: Comparator<in K>, selector: (T) -> K): Comparator<T>
fun <T> compareByDescending(selector: (T) -> Comparable<*>?): Comparator<T>
fun <T, R> compareByDescending(comparator: Comparator<in R>, selector: (T) -> R): Comparator<T>
fun <T> Comparator<T>.thenBy(selector: (T) -> Comparable<*>?): Comparator<T>
fun <T, R> Comparator<T>.thenBy(comparator: Comparator<in R>, selector: (T) -> R): Comparator<T>
fun <T> Comparator<T>.thenByDescending(selector: (T) -> Comparable<*>?): Comparator<T>
fun <T, R> Comparator<T>.thenByDescending(comparator: Comparator<in R>, selector: (T) -> R): Comparator<T>
fun <T> Comparator<T>.then(comparator: Comparator<in T>): Comparator<T>
fun <T> Comparator<T>.reversed(): Comparator<T>
fun <T> Comparator(comparison: (T, T) -> Int): Comparator<T>
fun <T : Comparable<T>> naturalOrder(): Comparator<T>
fun <T : Comparable<T>> reverseOrder(): Comparator<T>
fun <T : Any> nullsFirst(comparator: Comparator<in T>): Comparator<T?>
fun <T : Comparable<T>> nullsFirst(): Comparator<T?>
fun <T : Any> nullsLast(comparator: Comparator<in T>): Comparator<T?>
fun <T : Comparable<T>> nullsLast(): Comparator<T?>
fun <T : Comparable<*>> compareValues(a: T?, b: T?): Int
fun <T> compareValuesBy(a: T, b: T, vararg selectors: (T) -> Comparable<*>?): Int
fun <T> compareValuesBy(a: T, b: T, selector: (T) -> Comparable<*>?): Int
fun <T, R> compareValuesBy(a: T, b: T, comparator: Comparator<in R>, selector: (T) -> R): Int
