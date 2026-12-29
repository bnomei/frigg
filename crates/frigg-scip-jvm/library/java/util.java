package java.util;

import java.io.*;
import java.nio.ByteBuffer;
import java.nio.LongBuffer;
import java.nio.channels.ReadableByteChannel;
import java.nio.charset.Charset;
import java.nio.file.Path;
import java.util.function.*;
import java.util.random.RandomGenerator;
import java.util.regex.Pattern;
import java.util.stream.*;

interface Iterator<E> {
    boolean hasNext();
    E next();
    default void remove() {}
    default void forEachRemaining(Consumer<? super E> action) {}
}
interface ListIterator<E> extends Iterator<E> {
    boolean hasPrevious();
    E previous();
    int nextIndex();
    int previousIndex();
    void set(E value);
    void add(E value);
}
interface PrimitiveIterator<T, C> extends Iterator<T> {
    interface OfInt extends PrimitiveIterator<Integer, IntConsumer> { int nextInt(); }
    interface OfLong extends PrimitiveIterator<Long, LongConsumer> { long nextLong(); }
    interface OfDouble extends PrimitiveIterator<Double, DoubleConsumer> { double nextDouble(); }
}
interface Enumeration<E> {
    boolean hasMoreElements();
    E nextElement();
    default Iterator<E> asIterator() {}
}
interface Spliterator<T> {
    static int ORDERED, DISTINCT, SORTED, SIZED, NONNULL, IMMUTABLE, CONCURRENT, SUBSIZED;
    boolean tryAdvance(Consumer<? super T> action);
    default void forEachRemaining(Consumer<? super T> action) {}
    Spliterator<T> trySplit();
    long estimateSize();
    int characteristics();
    default long getExactSizeIfKnown() {}
    default boolean hasCharacteristics(int flags) {}
    default Comparator<? super T> getComparator() {}
}
class Spliterators {
    static <T> Spliterator<T> spliterator(Collection<? extends T> from, int flags);
    static <T> Spliterator<T> spliterator(Iterator<? extends T> from, long size, int flags);
    static <T> Spliterator<T> spliterator(Object[] a, int b);
    static <T> Spliterator<T> spliterator(Object[] a, int b, int c, int d);
    static Spliterator.OfDouble spliterator(PrimitiveIterator.OfDouble a, long b, int c);
    static Spliterator.OfInt spliterator(PrimitiveIterator.OfInt a, long b, int c);
    static Spliterator.OfLong spliterator(PrimitiveIterator.OfLong a, long b, int c);
    static Spliterator.OfDouble spliterator(double[] a, int b);
    static Spliterator.OfDouble spliterator(double[] a, int b, int c, int d);
    static Spliterator.OfInt spliterator(int[] a, int b);
    static Spliterator.OfInt spliterator(int[] a, int b, int c, int d);
    static Spliterator.OfLong spliterator(long[] a, int b);
    static Spliterator.OfLong spliterator(long[] a, int b, int c, int d);
    static <T> Spliterator<T> spliteratorUnknownSize(Iterator<? extends T> from, int flags);
    static Spliterator.OfDouble spliteratorUnknownSize(PrimitiveIterator.OfDouble a, int b);
    static Spliterator.OfInt spliteratorUnknownSize(PrimitiveIterator.OfInt a, int b);
    static Spliterator.OfLong spliteratorUnknownSize(PrimitiveIterator.OfLong a, int b);
}

interface Collection<E> extends Iterable<E> {
    int size();
    boolean isEmpty();
    boolean contains(Object value);
    Object[] toArray();
    <T> T[] toArray(T[] to);
    default <T> T[] toArray(IntFunction<T[]> make) {}
    boolean add(E value);
    boolean remove(Object value);
    boolean containsAll(Collection<?> values);
    boolean addAll(Collection<? extends E> values);
    boolean removeAll(Collection<?> values);
    boolean retainAll(Collection<?> values);
    default boolean removeIf(Predicate<? super E> condition) {}
    void clear();
    default Stream<E> stream() {}
    default Stream<E> parallelStream() {}
}
interface SequencedCollection<E> extends Collection<E> {
    SequencedCollection<E> reversed();
    default E getFirst() {}
    default E getLast() {}
    default E removeFirst() {}
    default E removeLast() {}
    default void addFirst(E value) {}
    default void addLast(E value) {}
}
interface List<E> extends SequencedCollection<E> {
    boolean addAll(int index, Collection<? extends E> values);
    boolean addAll(Collection<? extends E> a);
    default void replaceAll(UnaryOperator<E> change) {}
    default void sort(Comparator<? super E> order) {}
    E get(int index);
    E set(int index, E value);
    void add(int index, E value);
    boolean add(E value);
    E remove(int index);
    boolean remove(Object a);
    int indexOf(Object value);
    int lastIndexOf(Object value);
    ListIterator<E> listIterator();
    ListIterator<E> listIterator(int index);
    List<E> subList(int start, int end);
    default List<E> reversed() {}
    static <E> List<E> of() {}
    static <E> List<E> of(E... values) {}
    static <E2> List<E2> of(E2 a);
    static <E2> List<E2> of(E2 a, E2 b);
    static <E2> List<E2> of(E2 a, E2 b, E2 c);
    static <E2> List<E2> of(E2 a, E2 b, E2 c, E2 d);
    static <E2> List<E2> of(E2 a, E2 b, E2 c, E2 d, E2 e);
    static <E2> List<E2> of(E2 a, E2 b, E2 c, E2 d, E2 e, E2 f);
    static <E2> List<E2> of(E2 a, E2 b, E2 c, E2 d, E2 e, E2 f, E2 g);
    static <E2> List<E2> of(E2 a, E2 b, E2 c, E2 d, E2 e, E2 f, E2 g, E2 h);
    static <E2> List<E2> of(E2 a, E2 b, E2 c, E2 d, E2 e, E2 f, E2 g, E2 h, E2 i);
    static <E2> List<E2> of(E2 a, E2 b, E2 c, E2 d, E2 e, E2 f, E2 g, E2 h, E2 i, E2 j);
    static <E> List<E> copyOf(Collection<? extends E> values) {}
}
interface RandomAccess {}
interface Set<E> extends Collection<E> {
    static <E> Set<E> of() {}
    static <E> Set<E> of(E... values) {}
    static <E2> Set<E2> of(E2 a);
    static <E2> Set<E2> of(E2 a, E2 b);
    static <E2> Set<E2> of(E2 a, E2 b, E2 c);
    static <E2> Set<E2> of(E2 a, E2 b, E2 c, E2 d);
    static <E2> Set<E2> of(E2 a, E2 b, E2 c, E2 d, E2 e);
    static <E2> Set<E2> of(E2 a, E2 b, E2 c, E2 d, E2 e, E2 f);
    static <E2> Set<E2> of(E2 a, E2 b, E2 c, E2 d, E2 e, E2 f, E2 g);
    static <E2> Set<E2> of(E2 a, E2 b, E2 c, E2 d, E2 e, E2 f, E2 g, E2 h);
    static <E2> Set<E2> of(E2 a, E2 b, E2 c, E2 d, E2 e, E2 f, E2 g, E2 h, E2 i);
    static <E2> Set<E2> of(E2 a, E2 b, E2 c, E2 d, E2 e, E2 f, E2 g, E2 h, E2 i, E2 j);
    static <E> Set<E> copyOf(Collection<? extends E> values) {}
}
interface SequencedSet<E> extends Set<E>, SequencedCollection<E> { SequencedSet<E> reversed(); }
interface SortedSet<E> extends SequencedSet<E> {
    Comparator<? super E> comparator();
    SortedSet<E> subSet(E start, E end);
    SortedSet<E> headSet(E end);
    SortedSet<E> tailSet(E start);
    E first();
    E last();
    default SortedSet<E> reversed() {}
}
interface NavigableSet<E> extends SortedSet<E> {
    E lower(E value);
    E floor(E value);
    E ceiling(E value);
    E higher(E value);
    E pollFirst();
    E pollLast();
    NavigableSet<E> descendingSet();
    Iterator<E> descendingIterator();
    NavigableSet<E> subSet(E start, boolean hasStart, E end, boolean hasEnd);
    SortedSet<E> subSet(E a, E b);
    NavigableSet<E> headSet(E end, boolean hasEnd);
    SortedSet<E> headSet(E a);
    NavigableSet<E> tailSet(E start, boolean hasStart);
    SortedSet<E> tailSet(E a);
    default NavigableSet<E> reversed() {}
}
interface Queue<E> extends Collection<E> {
    boolean offer(E value);
    E remove();
    E poll();
    E element();
    E peek();
}
interface Deque<E> extends Queue<E>, SequencedCollection<E> {
    void addFirst(E value);
    void addLast(E value);
    boolean offerFirst(E value);
    boolean offerLast(E value);
    E removeFirst();
    E removeLast();
    E pollFirst();
    E pollLast();
    E getFirst();
    E getLast();
    E peekFirst();
    E peekLast();
    boolean removeFirstOccurrence(Object value);
    boolean removeLastOccurrence(Object value);
    void push(E value);
    E pop();
    Iterator<E> descendingIterator();
    default Deque<E> reversed() {}
}

interface Map<K, V> {
    interface Entry<K, V> {
        K getKey();
        V getValue();
        V setValue(V value);
        static <K extends Comparable<? super K>, V> Comparator<Entry<K, V>> comparingByKey() {}
        static <K, V extends Comparable<? super V>> Comparator<Entry<K, V>> comparingByValue() {}
        static <K, V> Comparator<Entry<K, V>> comparingByKey(Comparator<? super K> order) {}
        static <K, V> Comparator<Entry<K, V>> comparingByValue(Comparator<? super V> order) {}
        static <K, V> Entry<K, V> copyOf(Entry<? extends K, ? extends V> entry) {}
    }
    int size();
    boolean isEmpty();
    boolean containsKey(Object key);
    boolean containsValue(Object value);
    V get(Object key);
    V put(K key, V value);
    V remove(Object key);
    void putAll(Map<? extends K, ? extends V> values);
    void clear();
    Set<K> keySet();
    Collection<V> values();
    Set<Entry<K, V>> entrySet();
    default V getOrDefault(Object key, V otherwise) {}
    default void forEach(BiConsumer<? super K, ? super V> action) {}
    default void replaceAll(BiFunction<? super K, ? super V, ? extends V> change) {}
    default V putIfAbsent(K key, V value) {}
    default boolean remove(Object key, Object value) {}
    default boolean replace(K key, V before, V value) {}
    default V replace(K key, V value) {}
    default V computeIfAbsent(K key, Function<? super K, ? extends V> make) {}
    default V computeIfPresent(K key, BiFunction<? super K, ? super V, ? extends V> change) {}
    default V compute(K key, BiFunction<? super K, ? super V, ? extends V> change) {}
    default V merge(K key, V value, BiFunction<? super V, ? super V, ? extends V> join) {}
    static <K, V> Map<K, V> of() {}
    static <K, V> Map<K, V> of(K k1, V v1) {}
    static <K, V> Map<K, V> of(K k1, V v1, K k2, V v2) {}
    static <K, V> Map<K, V> of(K k1, V v1, K k2, V v2, K k3, V v3) {}
    static <K, V> Map<K, V> of(K k1, V v1, K k2, V v2, K k3, V v3, K k4, V v4) {}
    static <K, V> Map<K, V> of(K k1, V v1, K k2, V v2, K k3, V v3, K k4, V v4, K k5, V v5) {}
    static <K, V> Map<K, V> of(K k1, V v1, K k2, V v2, K k3, V v3, K k4, V v4, K k5, V v5, K k6, V v6) {}
    static <K2, V2> Map<K2, V2> of(K2 a, V2 b, K2 c, V2 d, K2 e, V2 f, K2 g, V2 h, K2 i, V2 j, K2 k, V2 l, K2 m, V2 n);
    static <K2, V2> Map<K2, V2> of(K2 a, V2 b, K2 c, V2 d, K2 e, V2 f, K2 g, V2 h, K2 i, V2 j, K2 k, V2 l, K2 m, V2 n, K2 o, V2 p);
    static <K2, V2> Map<K2, V2> of(K2 a, V2 b, K2 c, V2 d, K2 e, V2 f, K2 g, V2 h, K2 i, V2 j, K2 k, V2 l, K2 m, V2 n, K2 o, V2 p, K2 q, V2 r);
    static <K2, V2> Map<K2, V2> of(K2 a, V2 b, K2 c, V2 d, K2 e, V2 f, K2 g, V2 h, K2 i, V2 j, K2 k, V2 l, K2 m, V2 n, K2 o, V2 p, K2 q, V2 r, K2 s, V2 t);
    static <K, V> Map<K, V> ofEntries(Entry<? extends K, ? extends V>... entries) {}
    static <K, V> Entry<K, V> entry(K key, V value) {}
    static <K, V> Map<K, V> copyOf(Map<? extends K, ? extends V> values) {}
}
interface SequencedMap<K, V> extends Map<K, V> {
    default Map.Entry<K, V> firstEntry() {}
    default Map.Entry<K, V> lastEntry() {}
    default Map.Entry<K, V> pollFirstEntry() {}
    default Map.Entry<K, V> pollLastEntry() {}
}
interface SortedMap<K, V> extends SequencedMap<K, V> {
    Comparator<? super K> comparator();
    SortedMap<K, V> subMap(K start, K end);
    SortedMap<K, V> headMap(K end);
    SortedMap<K, V> tailMap(K start);
    K firstKey();
    K lastKey();
}
interface NavigableMap<K, V> extends SortedMap<K, V> {
    Map.Entry<K, V> lowerEntry(K key);
    K lowerKey(K key);
    Map.Entry<K, V> floorEntry(K key);
    K floorKey(K key);
    Map.Entry<K, V> ceilingEntry(K key);
    K ceilingKey(K key);
    Map.Entry<K, V> higherEntry(K key);
    K higherKey(K key);
    NavigableMap<K, V> descendingMap();
    NavigableSet<K> navigableKeySet();
    NavigableSet<K> descendingKeySet();
    NavigableMap<K, V> subMap(K start, boolean hasStart, K end, boolean hasEnd);
    SortedMap<K, V> subMap(K a, K b);
    NavigableMap<K, V> headMap(K end, boolean hasEnd);
    SortedMap<K, V> headMap(K a);
    NavigableMap<K, V> tailMap(K start, boolean hasStart);
    SortedMap<K, V> tailMap(K a);
}

abstract class AbstractCollection<E> implements Collection<E> { AbstractCollection() {} }
abstract class AbstractList<E> extends AbstractCollection<E> implements List<E> {
    AbstractList() {}
    int modCount;
    void removeRange(int start, int end);
}
abstract class AbstractSequentialList<E> extends AbstractList<E> { AbstractSequentialList() {} }
abstract class AbstractSet<E> extends AbstractCollection<E> implements Set<E> { AbstractSet() {} }
abstract class AbstractQueue<E> extends AbstractCollection<E> implements Queue<E> { AbstractQueue() {} }
abstract class AbstractMap<K, V> implements Map<K, V> {
    AbstractMap() {}
    class SimpleEntry<K, V> implements Entry<K, V>, Serializable { SimpleEntry(K key, V value) {} SimpleEntry(Entry<? extends K, ? extends V> entry) {} }
    class SimpleImmutableEntry<K, V> implements Entry<K, V>, Serializable { SimpleImmutableEntry(K key, V value) {} SimpleImmutableEntry(Entry<? extends K, ? extends V> entry) {} }
}
class ArrayList<E> extends AbstractList<E> implements List<E>, RandomAccess, Cloneable, Serializable {
    ArrayList() {}
    ArrayList(int capacity) {}
    ArrayList(Collection<? extends E> values) {}
    void ensureCapacity(int capacity);
    void trimToSize();
}
class LinkedList<E> extends AbstractSequentialList<E> implements List<E>, Deque<E>, Cloneable, Serializable {
    LinkedList() {}
    LinkedList(Collection<? extends E> values) {}
    LinkedList<E> reversed();
}
class Vector<E> extends AbstractList<E> implements List<E>, RandomAccess, Cloneable, Serializable {
    Vector() {}
    Vector(int capacity) {}
    Vector(Collection<? extends E> values) {}
    Vector(int a, int b) {}
    void addElement(E value);
    E elementAt(int index);
    E firstElement();
    E lastElement();
    Enumeration<E> elements();
    boolean removeElement(Object value);
    void removeAllElements();
}
class Stack<E> extends Vector<E> {
    Stack() {}
    E push(E value);
    E pop();
    E peek();
    boolean empty();
    int search(Object value);
}
class ArrayDeque<E> extends AbstractCollection<E> implements Deque<E>, Cloneable, Serializable {
    ArrayDeque() {}
    ArrayDeque(int capacity) {}
    ArrayDeque(Collection<? extends E> values) {}
    ArrayDeque<E> clone();
}
class PriorityQueue<E> extends AbstractQueue<E> implements Serializable {
    PriorityQueue() {}
    PriorityQueue(int capacity) {}
    PriorityQueue(Comparator<? super E> order) {}
    PriorityQueue(int capacity, Comparator<? super E> order) {}
    PriorityQueue(Collection<? extends E> values) {}
    PriorityQueue(PriorityQueue<? extends E> a) {}
    PriorityQueue(SortedSet<? extends E> a) {}
    Comparator<? super E> comparator();
}
class HashSet<E> extends AbstractSet<E> implements Set<E>, Cloneable, Serializable {
    HashSet() {}
    HashSet(int capacity) {}
    HashSet(int capacity, float load) {}
    HashSet(Collection<? extends E> values) {}
    static <T> HashSet<T> newHashSet(int count);
}
class LinkedHashSet<E> extends HashSet<E> implements SequencedSet<E>, Cloneable, Serializable {
    LinkedHashSet() {}
    LinkedHashSet(int capacity) {}
    LinkedHashSet(int capacity, float load) {}
    LinkedHashSet(Collection<? extends E> values) {}
    static <T> LinkedHashSet<T> newLinkedHashSet(int count);
}
class TreeSet<E> extends AbstractSet<E> implements NavigableSet<E>, Cloneable, Serializable {
    TreeSet() {}
    TreeSet(Comparator<? super E> order) {}
    TreeSet(Collection<? extends E> values) {}
    TreeSet(SortedSet<E> values) {}
}
abstract class EnumSet<E extends Enum<E>> extends AbstractSet<E> implements Cloneable, Serializable {
    static <E extends Enum<E>> EnumSet<E> noneOf(Class<E> type);
    static <E extends Enum<E>> EnumSet<E> allOf(Class<E> type);
    static <E extends Enum<E>> EnumSet<E> copyOf(EnumSet<E> values);
    static <E extends Enum<E>> EnumSet<E> copyOf(Collection<E> values);
    static <E extends Enum<E>> EnumSet<E> complementOf(EnumSet<E> values);
    static <E extends Enum<E>> EnumSet<E> of(E value);
    static <E extends Enum<E>> EnumSet<E> of(E first, E... rest);
    static <E2 extends Enum<E2>> EnumSet<E2> of(E2 a, E2 b);
    static <E2 extends Enum<E2>> EnumSet<E2> of(E2 a, E2 b, E2 c);
    static <E2 extends Enum<E2>> EnumSet<E2> of(E2 a, E2 b, E2 c, E2 d);
    static <E2 extends Enum<E2>> EnumSet<E2> of(E2 a, E2 b, E2 c, E2 d, E2 e);
    static <E extends Enum<E>> EnumSet<E> range(E start, E end);
    EnumSet<E> clone();
}
class HashMap<K, V> extends AbstractMap<K, V> implements Map<K, V>, Cloneable, Serializable {
    HashMap() {}
    HashMap(int capacity) {}
    HashMap(int capacity, float load) {}
    HashMap(Map<? extends K, ? extends V> values) {}
    static <K, V> HashMap<K, V> newHashMap(int count);
}
class LinkedHashMap<K, V> extends HashMap<K, V> implements SequencedMap<K, V> {
    LinkedHashMap() {}
    LinkedHashMap(int capacity) {}
    LinkedHashMap(int capacity, float load) {}
    LinkedHashMap(int capacity, float load, boolean byAccess) {}
    LinkedHashMap(Map<? extends K, ? extends V> values) {}
    boolean removeEldestEntry(Map.Entry<K, V> eldest);
    static <K, V> LinkedHashMap<K, V> newLinkedHashMap(int count);
}
class TreeMap<K, V> extends AbstractMap<K, V> implements NavigableMap<K, V>, Cloneable, Serializable {
    TreeMap() {}
    TreeMap(Comparator<? super K> order) {}
    TreeMap(Map<? extends K, ? extends V> values) {}
    TreeMap(SortedMap<K, ? extends V> values) {}
}
class IdentityHashMap<K, V> extends AbstractMap<K, V> implements Map<K, V>, Serializable, Cloneable {
    IdentityHashMap() {}
    IdentityHashMap(int count) {}
    IdentityHashMap(Map<? extends K, ? extends V> values) {}
}
class WeakHashMap<K, V> extends AbstractMap<K, V> implements Map<K, V> {
    WeakHashMap() {}
    WeakHashMap(int capacity) {}
    WeakHashMap(Map<? extends K, ? extends V> values) {}
    WeakHashMap(int a, float b) {}
}
class EnumMap<K extends Enum<K>, V> extends AbstractMap<K, V> implements Serializable, Cloneable {
    EnumMap(Class<K> type) {}
    EnumMap(EnumMap<K, ? extends V> values) {}
    EnumMap(Map<K, ? extends V> values) {}
    EnumMap<K, V> clone();
}
abstract class Dictionary<K, V> { Dictionary() {} }
class Hashtable<K, V> extends Dictionary<K, V> implements Map<K, V>, Cloneable, Serializable {
    Hashtable() {}
    Hashtable(int capacity) {}
    Hashtable(Map<? extends K, ? extends V> values) {}
    Hashtable(int a, float b) {}
    Enumeration<K> keys();
    Enumeration<V> elements();
    boolean contains(Object value);
}
class Properties extends Hashtable<Object, Object> {
    Properties() {}
    Properties(Properties defaults) {}
    Properties(int a) {}
    Object setProperty(String key, String value);
    String getProperty(String key);
    String getProperty(String key, String otherwise);
    void load(Reader reader);
    void load(InputStream stream);
    void loadFromXML(InputStream stream);
    void store(Writer writer, String comments);
    void store(OutputStream stream, String comments);
    Enumeration<?> propertyNames();
    Set<String> stringPropertyNames();
}
class BitSet implements Cloneable, Serializable {
    BitSet() {}
    BitSet(int count) {}
    static BitSet valueOf(long[] bits);
    static BitSet valueOf(byte[] bits);
    static BitSet valueOf(ByteBuffer a);
    static BitSet valueOf(LongBuffer a);
    boolean get(int index);
    BitSet get(int start, int end);
    void set(int index);
    void set(int index, boolean value);
    void set(int start, int end);
    void set(int start, int end, boolean value);
    void clear();
    void clear(int index);
    void clear(int start, int end);
    void flip(int index);
    void flip(int start, int end);
    int nextSetBit(int start);
    int nextClearBit(int start);
    int previousSetBit(int start);
    int cardinality();
    int length();
    int size();
    boolean isEmpty();
    boolean intersects(BitSet other);
    void and(BitSet other);
    void or(BitSet other);
    void xor(BitSet other);
    void andNot(BitSet other);
    long[] toLongArray();
    byte[] toByteArray();
    IntStream stream();
}

interface Comparator<T> {
    int compare(T one, T other);
    boolean equals(Object other);
    default Comparator<T> reversed() {}
    default Comparator<T> thenComparing(Comparator<? super T> other) {}
    default <U> Comparator<T> thenComparing(Function<? super T, ? extends U> key, Comparator<? super U> order) {}
    default <U extends Comparable<? super U>> Comparator<T> thenComparing(Function<? super T, ? extends U> key) {}
    default Comparator<T> thenComparingInt(ToIntFunction<? super T> key) {}
    default Comparator<T> thenComparingLong(ToLongFunction<? super T> key) {}
    default Comparator<T> thenComparingDouble(ToDoubleFunction<? super T> key) {}
    static <T extends Comparable<? super T>> Comparator<T> reverseOrder() {}
    static <T extends Comparable<? super T>> Comparator<T> naturalOrder() {}
    static <T> Comparator<T> nullsFirst(Comparator<? super T> order) {}
    static <T> Comparator<T> nullsLast(Comparator<? super T> order) {}
    static <T, U> Comparator<T> comparing(Function<? super T, ? extends U> key, Comparator<? super U> order) {}
    static <T, U extends Comparable<? super U>> Comparator<T> comparing(Function<? super T, ? extends U> key) {}
    static <T> Comparator<T> comparingInt(ToIntFunction<? super T> key) {}
    static <T> Comparator<T> comparingLong(ToLongFunction<? super T> key) {}
    static <T> Comparator<T> comparingDouble(ToDoubleFunction<? super T> key) {}
}

class Collections {
    static List EMPTY_LIST;
    static Set EMPTY_SET;
    static Map EMPTY_MAP;
    static <T extends Comparable<? super T>> void sort(List<T> list);
    static <T> void sort(List<T> list, Comparator<? super T> order);
    static <T> int binarySearch(List<? extends Comparable<? super T>> list, T key);
    static <T> int binarySearch(List<? extends T> list, T key, Comparator<? super T> order);
    static void reverse(List<?> list);
    static void shuffle(List<?> list);
    static void shuffle(List<?> list, Random random);
    static void shuffle(List<?> a, RandomGenerator b);
    static void swap(List<?> list, int one, int other);
    static <T> void fill(List<? super T> list, T value);
    static <T> void copy(List<? super T> to, List<? extends T> from);
    static <T extends Object & Comparable<? super T>> T min(Collection<? extends T> values);
    static <T> T min(Collection<? extends T> values, Comparator<? super T> order);
    static <T extends Object & Comparable<? super T>> T max(Collection<? extends T> values);
    static <T> T max(Collection<? extends T> values, Comparator<? super T> order);
    static void rotate(List<?> list, int count);
    static <T> boolean replaceAll(List<T> list, T before, T value);
    static <T> Collection<T> unmodifiableCollection(Collection<? extends T> values);
    static <T> Set<T> unmodifiableSet(Set<? extends T> values);
    static <T> SortedSet<T> unmodifiableSortedSet(SortedSet<T> values);
    static <T> NavigableSet<T> unmodifiableNavigableSet(NavigableSet<T> values);
    static <T> List<T> unmodifiableList(List<? extends T> values);
    static <K, V> Map<K, V> unmodifiableMap(Map<? extends K, ? extends V> values);
    static <K, V> SortedMap<K, V> unmodifiableSortedMap(SortedMap<K, ? extends V> values);
    static <K, V> NavigableMap<K, V> unmodifiableNavigableMap(NavigableMap<K, ? extends V> values);
    static <T> Collection<T> synchronizedCollection(Collection<T> values);
    static <T> Set<T> synchronizedSet(Set<T> values);
    static <T> List<T> synchronizedList(List<T> values);
    static <K, V> Map<K, V> synchronizedMap(Map<K, V> values);
    static <K, V> SortedMap<K, V> synchronizedSortedMap(SortedMap<K, V> values);
    static <T> Iterator<T> emptyIterator();
    static <T> ListIterator<T> emptyListIterator();
    static <T> Enumeration<T> emptyEnumeration();
    static <T> Set<T> emptySet();
    static <T> SortedSet<T> emptySortedSet();
    static <T> NavigableSet<T> emptyNavigableSet();
    static <T> List<T> emptyList();
    static <K, V> Map<K, V> emptyMap();
    static <K, V> SortedMap<K, V> emptySortedMap();
    static <K, V> NavigableMap<K, V> emptyNavigableMap();
    static <T> Set<T> singleton(T value);
    static <T> List<T> singletonList(T value);
    static <K, V> Map<K, V> singletonMap(K key, V value);
    static <T> List<T> nCopies(int count, T value);
    static <T> Comparator<T> reverseOrder();
    static <T> Comparator<T> reverseOrder(Comparator<T> order);
    static <T> Enumeration<T> enumeration(Collection<T> values);
    static <T> ArrayList<T> list(Enumeration<T> values);
    static int frequency(Collection<?> values, Object value);
    static boolean disjoint(Collection<?> one, Collection<?> other);
    static <T> boolean addAll(Collection<? super T> to, T... values);
    static <E> Set<E> newSetFromMap(Map<E, Boolean> map);
    static <T> Queue<T> asLifoQueue(Deque<T> values);
}

class Arrays {
    static void sort(int[] values);
    static void sort(int[] values, int start, int end);
    static void sort(long[] values);
    static void sort(char[] values);
    static void sort(byte[] values);
    static void sort(double[] values);
    static void sort(float[] values);
    static void sort(Object[] values);
    static void sort(Object[] values, int start, int end);
    static <T> void sort(T[] values, Comparator<? super T> order);
    static <T> void sort(T[] values, int start, int end, Comparator<? super T> order);
    static void sort(byte[] a, int b, int c);
    static void sort(char[] a, int b, int c);
    static void sort(double[] a, int b, int c);
    static void sort(float[] a, int b, int c);
    static void sort(long[] a, int b, int c);
    static void sort(short[] a);
    static void sort(short[] a, int b, int c);
    static int binarySearch(int[] values, int value);
    static int binarySearch(int[] values, int start, int end, int value);
    static int binarySearch(long[] values, long value);
    static int binarySearch(char[] values, char value);
    static int binarySearch(Object[] values, Object value);
    static <T> int binarySearch(T[] values, T value, Comparator<? super T> order);
    static <T> int binarySearch(T[] a, int b, int c, T d, Comparator<? super T> e);
    static int binarySearch(Object[] a, int b, int c, Object d);
    static int binarySearch(byte[] a, byte b);
    static int binarySearch(byte[] a, int b, int c, byte d);
    static int binarySearch(char[] a, int b, int c, char d);
    static int binarySearch(double[] a, double b);
    static int binarySearch(double[] a, int b, int c, double d);
    static int binarySearch(float[] a, float b);
    static int binarySearch(float[] a, int b, int c, float d);
    static int binarySearch(long[] a, int b, int c, long d);
    static int binarySearch(short[] a, int b, int c, short d);
    static int binarySearch(short[] a, short b);
    static boolean equals(int[] one, int[] other);
    static boolean equals(long[] one, long[] other);
    static boolean equals(char[] one, char[] other);
    static boolean equals(byte[] one, byte[] other);
    static boolean equals(boolean[] one, boolean[] other);
    static boolean equals(double[] one, double[] other);
    static boolean equals(float[] one, float[] other);
    static boolean equals(Object[] one, Object[] other);
    static <T> boolean equals(T[] a, T[] b, Comparator<? super T> c);
    static <T> boolean equals(T[] a, int b, int c, T[] d, int e, int f, Comparator<? super T> g);
    static boolean equals(Object[] a, int b, int c, Object[] d, int e, int f);
    static boolean equals(boolean[] a, int b, int c, boolean[] d, int e, int f);
    static boolean equals(byte[] a, int b, int c, byte[] d, int e, int f);
    static boolean equals(char[] a, int b, int c, char[] d, int e, int f);
    static boolean equals(double[] a, int b, int c, double[] d, int e, int f);
    static boolean equals(float[] a, int b, int c, float[] d, int e, int f);
    static boolean equals(int[] a, int b, int c, int[] d, int e, int f);
    static boolean equals(long[] a, int b, int c, long[] d, int e, int f);
    static boolean equals(short[] a, int b, int c, short[] d, int e, int f);
    static boolean equals(short[] a, short[] b);
    static boolean deepEquals(Object[] one, Object[] other);
    static void fill(int[] values, int value);
    static void fill(int[] values, int start, int end, int value);
    static void fill(long[] values, long value);
    static void fill(char[] values, char value);
    static void fill(char[] values, int start, int end, char value);
    static void fill(byte[] values, byte value);
    static void fill(byte[] values, int start, int end, byte value);
    static void fill(boolean[] values, boolean value);
    static void fill(double[] values, double value);
    static void fill(Object[] values, Object value);
    static void fill(Object[] values, int start, int end, Object value);
    static void fill(boolean[] a, int b, int c, boolean d);
    static void fill(double[] a, int b, int c, double d);
    static void fill(float[] a, float b);
    static void fill(float[] a, int b, int c, float d);
    static void fill(long[] a, int b, int c, long d);
    static void fill(short[] a, int b, int c, short d);
    static void fill(short[] a, short b);
    static <T> T[] copyOf(T[] values, int length);
    static int[] copyOf(int[] values, int length);
    static long[] copyOf(long[] values, int length);
    static char[] copyOf(char[] values, int length);
    static byte[] copyOf(byte[] values, int length);
    static boolean[] copyOf(boolean[] values, int length);
    static double[] copyOf(double[] values, int length);
    static float[] copyOf(float[] values, int length);
    static short[] copyOf(short[] values, int length);
    static <T, U> T[] copyOf(U[] a, int b, Class<? extends T[]> c);
    static <T> T[] copyOfRange(T[] values, int start, int end);
    static int[] copyOfRange(int[] values, int start, int end);
    static long[] copyOfRange(long[] values, int start, int end);
    static char[] copyOfRange(char[] values, int start, int end);
    static byte[] copyOfRange(byte[] values, int start, int end);
    static <T, U> T[] copyOfRange(U[] a, int b, int c, Class<? extends T[]> d);
    static boolean[] copyOfRange(boolean[] a, int b, int c);
    static double[] copyOfRange(double[] a, int b, int c);
    static float[] copyOfRange(float[] a, int b, int c);
    static short[] copyOfRange(short[] a, int b, int c);
    static <T> List<T> asList(T... values);
    static int hashCode(int[] values);
    static int hashCode(long[] values);
    static int hashCode(char[] values);
    static int hashCode(byte[] values);
    static int hashCode(boolean[] values);
    static int hashCode(double[] values);
    static int hashCode(float[] values);
    static int hashCode(Object[] values);
    static int hashCode(short[] a);
    static int deepHashCode(Object[] values);
    static String toString(int[] values);
    static String toString(long[] values);
    static String toString(char[] values);
    static String toString(byte[] values);
    static String toString(boolean[] values);
    static String toString(double[] values);
    static String toString(float[] values);
    static String toString(Object[] values);
    static String toString(short[] a);
    static String deepToString(Object[] values);
    static <T> void setAll(T[] values, IntFunction<? extends T> make);
    static void setAll(double[] a, IntToDoubleFunction b);
    static void setAll(int[] a, IntUnaryOperator b);
    static void setAll(long[] a, IntToLongFunction b);
    static <T> Stream<T> stream(T[] values);
    static <T> Stream<T> stream(T[] values, int start, int end);
    static IntStream stream(int[] values);
    static IntStream stream(int[] values, int start, int end);
    static LongStream stream(long[] values);
    static DoubleStream stream(double[] values);
    static DoubleStream stream(double[] a, int b, int c);
    static LongStream stream(long[] a, int b, int c);
}

class Objects {
    static boolean equals(Object one, Object other);
    static boolean deepEquals(Object one, Object other);
    static int hashCode(Object value);
    static int hash(Object... values);
    static String toString(Object value);
    static String toString(Object value, String otherwise);
    static String toIdentityString(Object value);
    static <T> int compare(T one, T other, Comparator<? super T> order);
    static <T> T requireNonNull(T value);
    static <T> T requireNonNull(T value, String message);
    static <T> T requireNonNull(T value, Supplier<String> message);
    static <T> T requireNonNullElse(T value, T otherwise);
    static <T> T requireNonNullElseGet(T value, Supplier<? extends T> otherwise);
    static boolean isNull(Object value);
    static boolean nonNull(Object value);
    static int checkIndex(int index, int length);
    static long checkIndex(long a, long b);
    static int checkFromToIndex(int start, int end, int length);
    static long checkFromToIndex(long a, long b, long c);
    static int checkFromIndexSize(int start, int count, int length);
    static long checkFromIndexSize(long a, long b, long c);
}

class Optional<T> {
    static <T> Optional<T> empty();
    static <T> Optional<T> of(T value);
    static <T> Optional<T> ofNullable(T value);
    T get();
    boolean isPresent();
    boolean isEmpty();
    void ifPresent(Consumer<? super T> action);
    void ifPresentOrElse(Consumer<? super T> action, Runnable otherwise);
    Optional<T> filter(Predicate<? super T> condition);
    <U> Optional<U> map(Function<? super T, ? extends U> change);
    <U> Optional<U> flatMap(Function<? super T, ? extends Optional<? extends U>> change);
    Optional<T> or(Supplier<? extends Optional<? extends T>> otherwise);
    Stream<T> stream();
    T orElse(T otherwise);
    T orElseGet(Supplier<? extends T> otherwise);
    T orElseThrow();
    <X extends Throwable> T orElseThrow(Supplier<? extends X> error);
}
class OptionalInt {
    static OptionalInt empty();
    static OptionalInt of(int value);
    int getAsInt();
    boolean isPresent();
    boolean isEmpty();
    void ifPresent(IntConsumer action);
    int orElse(int otherwise);
    int orElseGet(IntSupplier otherwise);
    int orElseThrow();
    <X extends Throwable> int orElseThrow(Supplier<? extends X> error);
}
class OptionalLong {
    static OptionalLong empty();
    static OptionalLong of(long value);
    long getAsLong();
    boolean isPresent();
    boolean isEmpty();
    void ifPresent(LongConsumer action);
    long orElse(long otherwise);
    long orElseGet(LongSupplier otherwise);
    long orElseThrow();
    <X extends Throwable> long orElseThrow(Supplier<? extends X> error);
}
class OptionalDouble {
    static OptionalDouble empty();
    static OptionalDouble of(double value);
    double getAsDouble();
    boolean isPresent();
    boolean isEmpty();
    void ifPresent(DoubleConsumer action);
    double orElse(double otherwise);
    double orElseThrow();
    <X extends Throwable> double orElseThrow(Supplier<? extends X> a);
}

class Random implements Serializable {
    Random() {}
    Random(long seed) {}
    void setSeed(long seed);
    int nextInt();
    int nextInt(int limit);
    int nextInt(int start, int end);
    long nextLong();
    boolean nextBoolean();
    float nextFloat();
    double nextDouble();
    double nextGaussian();
    void nextBytes(byte[] bytes);
    int next(int bits);
    IntStream ints();
    IntStream ints(long count);
    IntStream ints(int start, int end);
    IntStream ints(long count, int start, int end);
    LongStream longs(long count);
    LongStream longs();
    LongStream longs(long a, long b);
    LongStream longs(long a, long b, long c);
    DoubleStream doubles(long count);
    DoubleStream doubles();
    DoubleStream doubles(double a, double b);
    DoubleStream doubles(long a, double b, double c);
}
class SplittableRandom { SplittableRandom() {} SplittableRandom(long seed) {} int nextInt(); int nextInt(int limit); long nextLong(); double nextDouble(); }
class UUID implements Serializable, Comparable<UUID> {
    UUID(long high, long low) {}
    static UUID randomUUID();
    static UUID nameUUIDFromBytes(byte[] bytes);
    static UUID fromString(String text);
    long getLeastSignificantBits();
    long getMostSignificantBits();
    int version();
    int compareTo(UUID other);
}
class Locale implements Cloneable, Serializable {
    static Locale ENGLISH, FRENCH, GERMAN, ITALIAN, JAPANESE, KOREAN, CHINESE, US, UK, FRANCE, GERMANY, ITALY, JAPAN, KOREA, CHINA, CANADA, ROOT;
    Locale(String language) {}
    Locale(String language, String country) {}
    Locale(String language, String country, String variant) {}
    static Locale of(String language);
    static Locale of(String language, String country);
    static Locale of(String a, String b, String c);
    static Locale getDefault();
    static Locale getDefault(Locale.Category a);
    static void setDefault(Locale locale);
    static void setDefault(Locale.Category a, Locale b);
    static Locale[] getAvailableLocales();
    static Locale forLanguageTag(String tag);
    String getLanguage();
    String getCountry();
    String getVariant();
    String getScript();
    String toLanguageTag();
    String getDisplayName();
    String getDisplayName(Locale a);
    String getDisplayLanguage();
    String getDisplayLanguage(Locale a);
    String getDisplayCountry();
    String getDisplayCountry(Locale a);
}
class Date implements Serializable, Cloneable, Comparable<Date> {
    Date() {}
    Date(long time) {}
    Date(int year, int month, int day) {}
    Date(int year, int month, int day, int hour, int minute) {}
    Date(int year, int month, int day, int hour, int minute, int second) {}
    Date(String a) {}
    long getTime();
    void setTime(long time);
    boolean before(Date other);
    boolean after(Date other);
    int compareTo(Date other);
    java.time.Instant toInstant();
    static Date from(java.time.Instant instant);
}
abstract class Calendar implements Serializable, Cloneable, Comparable<Calendar> {
    static int ERA, YEAR, MONTH, WEEK_OF_YEAR, DATE, DAY_OF_MONTH, DAY_OF_YEAR, DAY_OF_WEEK, AM_PM, HOUR, HOUR_OF_DAY, MINUTE, SECOND, MILLISECOND, ZONE_OFFSET, DST_OFFSET, JANUARY, FEBRUARY, MARCH, APRIL, MAY, JUNE, JULY, AUGUST, SEPTEMBER, OCTOBER, NOVEMBER, DECEMBER, SUNDAY, MONDAY, TUESDAY, WEDNESDAY, THURSDAY, FRIDAY, SATURDAY, AM, PM;
    static Calendar getInstance();
    static Calendar getInstance(TimeZone zone);
    static Calendar getInstance(Locale locale);
    static Calendar getInstance(TimeZone zone, Locale locale);
    Date getTime();
    void setTime(Date time);
    long getTimeInMillis();
    void setTimeInMillis(long time);
    int get(int field);
    void set(int field, int value);
    void set(int year, int month, int day);
    void set(int year, int month, int day, int hour, int minute);
    void set(int year, int month, int day, int hour, int minute, int second);
    void add(int field, int count);
    void roll(int field, int count);
    void roll(int field, boolean up);
    void clear();
    void clear(int field);
    boolean before(Object other);
    boolean after(Object other);
    int compareTo(Calendar other);
    TimeZone getTimeZone();
    void setTimeZone(TimeZone zone);
    int getActualMaximum(int field);
    int getActualMinimum(int field);
    int getMaximum(int field);
    int getMinimum(int field);
    int getFirstDayOfWeek();
    void setFirstDayOfWeek(int day);
    void setLenient(boolean value);
    boolean isLenient();
}
class GregorianCalendar extends Calendar {
    GregorianCalendar() {}
    GregorianCalendar(TimeZone zone) {}
    GregorianCalendar(Locale locale) {}
    GregorianCalendar(TimeZone zone, Locale locale) {}
    GregorianCalendar(int year, int month, int day) {}
    GregorianCalendar(int year, int month, int day, int hour, int minute) {}
    GregorianCalendar(int year, int month, int day, int hour, int minute, int second) {}
    boolean isLeapYear(int year);
}
abstract class TimeZone implements Serializable, Cloneable {
    static TimeZone getTimeZone(String id);
    static TimeZone getTimeZone(java.time.ZoneId id);
    static TimeZone getDefault();
    static void setDefault(TimeZone zone);
    static String[] getAvailableIDs();
    static String[] getAvailableIDs(int a);
    String getID();
    void setID(String id);
    int getRawOffset();
    int getOffset(long time);
    int getOffset(int a, int b, int c, int d, int e, int f);
    boolean useDaylightTime();
    boolean inDaylightTime(Date date);
    int getDSTSavings();
    String getDisplayName();
    String getDisplayName(Locale a);
    String getDisplayName(boolean a, int b);
    String getDisplayName(boolean a, int b, Locale c);
    java.time.ZoneId toZoneId();
}
class SimpleTimeZone extends TimeZone { SimpleTimeZone(int offset, String id) {} SimpleTimeZone(int a, String b, int c, int d, int e, int f, int g, int h, int i, int j) {} SimpleTimeZone(int a, String b, int c, int d, int e, int f, int g, int h, int i, int j, int k) {} SimpleTimeZone(int a, String b, int c, int d, int e, int f, int g, int h, int i, int j, int k, int l, int m) {} }
class Currency implements Serializable {
    static Currency getInstance(String code);
    static Currency getInstance(Locale locale);
    String getCurrencyCode();
    String getSymbol();
    String getSymbol(Locale a);
    int getDefaultFractionDigits();
}
class Scanner implements Iterator<String>, Closeable {
    Scanner(InputStream stream) {}
    Scanner(InputStream stream, String charset) {}
    Scanner(File file) {}
    Scanner(String text) {}
    Scanner(Readable from) {}
    Scanner(File a, Charset b) {}
    Scanner(File a, String b) {}
    Scanner(InputStream a, Charset b) {}
    Scanner(Path a) {}
    Scanner(Path a, Charset b) {}
    Scanner(Path a, String b) {}
    Scanner(ReadableByteChannel a) {}
    Scanner(ReadableByteChannel a, Charset b) {}
    Scanner(ReadableByteChannel a, String b) {}
    boolean hasNext();
    boolean hasNext(Pattern a);
    boolean hasNext(String a);
    String next();
    String next(Pattern a);
    String next(String a);
    boolean hasNextLine();
    String nextLine();
    boolean hasNextInt();
    boolean hasNextInt(int a);
    int nextInt();
    int nextInt(int a);
    long nextLong();
    long nextLong(int a);
    double nextDouble();
    boolean nextBoolean();
    Scanner useDelimiter(String pattern);
    Scanner useDelimiter(Pattern a);
    void close();
}
class StringTokenizer implements Enumeration<Object> {
    StringTokenizer(String text) {}
    StringTokenizer(String text, String between) {}
    StringTokenizer(String text, String between, boolean returnsThem) {}
    boolean hasMoreTokens();
    String nextToken();
    String nextToken(String between);
    int countTokens();
}
class StringJoiner {
    StringJoiner(CharSequence between) {}
    StringJoiner(CharSequence between, CharSequence start, CharSequence end) {}
    StringJoiner add(CharSequence part);
    StringJoiner setEmptyValue(CharSequence value);
    int length();
}
class Formatter implements Closeable, Flushable {
    Formatter() {}
    Formatter(Appendable to) {}
    Formatter(Appendable a, Locale b) {}
    Formatter(File a) {}
    Formatter(File a, Charset b, Locale c) {}
    Formatter(File a, String b) {}
    Formatter(File a, String b, Locale c) {}
    Formatter(Locale a) {}
    Formatter(OutputStream a) {}
    Formatter(OutputStream a, Charset b, Locale c) {}
    Formatter(OutputStream a, String b) {}
    Formatter(OutputStream a, String b, Locale c) {}
    Formatter(PrintStream a) {}
    Formatter(String a) {}
    Formatter(String a, Charset b, Locale c) {}
    Formatter(String a, String b) {}
    Formatter(String a, String b, Locale c) {}
    Formatter format(String format, Object... values);
    Formatter format(Locale a, String b, Object... c);
    void close();
    void flush();
}
class Base64 {
    class Encoder { String encodeToString(byte[] bytes); byte[] encode(byte[] bytes); ByteBuffer encode(ByteBuffer a); int encode(byte[] a, byte[] b); Encoder withoutPadding(); }
    class Decoder { byte[] decode(String text); byte[] decode(byte[] bytes); ByteBuffer decode(ByteBuffer a); int decode(byte[] a, byte[] b); }
    static Encoder getEncoder();
    static Encoder getUrlEncoder();
    static Encoder getMimeEncoder();
    static Base64.Encoder getMimeEncoder(int a, byte[] b);
    static Decoder getDecoder();
    static Decoder getUrlDecoder();
    static Decoder getMimeDecoder();
}
class HexFormat { static HexFormat of(); String formatHex(byte[] bytes); <A extends Appendable> A formatHex(A a, byte[] b); <A extends Appendable> A formatHex(A a, byte[] b, int c, int d); String formatHex(byte[] a, int b, int c); byte[] parseHex(CharSequence text); byte[] parseHex(CharSequence a, int b, int c); byte[] parseHex(char[] a, int b, int c); }
class ServiceLoader<S> implements Iterable<S> {
    static <S> ServiceLoader<S> load(Class<S> type);
    static <S> ServiceLoader<S> load(Class<S> type, ClassLoader loader);
    static <S2> ServiceLoader<S2> load(ModuleLayer a, Class<S2> b);
    Optional<S> findFirst();
    Iterator<S> iterator();
    void reload();
}
abstract class ResourceBundle {
    static ResourceBundle getBundle(String name);
    static ResourceBundle getBundle(String name, Locale locale);
    static ResourceBundle getBundle(String a, ResourceBundle.Control b);
    static ResourceBundle getBundle(String a, Locale b, ClassLoader c);
    static ResourceBundle getBundle(String a, Locale b, ClassLoader c, ResourceBundle.Control d);
    static ResourceBundle getBundle(String a, Locale b, ResourceBundle.Control c);
    static ResourceBundle getBundle(String a, Locale b, Module c);
    static ResourceBundle getBundle(String a, Module b);
    String getString(String key);
    Object getObject(String key);
    boolean containsKey(String key);
    Enumeration<String> getKeys();
    Set<String> keySet();
    Locale getLocale();
}
class Timer { Timer() {} Timer(boolean isDaemon) {} Timer(String name) {} Timer(String name, boolean isDaemon) {} void schedule(TimerTask task, long delay); void schedule(TimerTask task, long delay, long period); void schedule(TimerTask a, Date b); void schedule(TimerTask a, Date b, long c); void cancel(); }
abstract class TimerTask implements Runnable { TimerTask() {} boolean cancel(); }
interface EventListener {}
class EventObject implements Serializable { EventObject(Object source) {} Object getSource(); }
class LongSummaryStatistics implements LongConsumer, IntConsumer { LongSummaryStatistics() {} LongSummaryStatistics(long a, long b, long c, long d) {} void accept(int value); void accept(long value); long getCount(); long getSum(); long getMin(); long getMax(); double getAverage(); }
class IntSummaryStatistics implements IntConsumer { IntSummaryStatistics() {} IntSummaryStatistics(long a, int b, int c, long d) {} void accept(int value); long getCount(); long getSum(); int getMin(); int getMax(); double getAverage(); }
class DoubleSummaryStatistics implements DoubleConsumer { DoubleSummaryStatistics() {} DoubleSummaryStatistics(long a, double b, double c, double d) {} void accept(double value); long getCount(); double getSum(); double getMin(); double getMax(); double getAverage(); }

class NoSuchElementException extends RuntimeException { NoSuchElementException() {} NoSuchElementException(String message) {} NoSuchElementException(String message, Throwable cause) {} NoSuchElementException(Throwable a) {} }
class InputMismatchException extends NoSuchElementException {}
class ConcurrentModificationException extends RuntimeException { ConcurrentModificationException() {} ConcurrentModificationException(String message) {} ConcurrentModificationException(String a, Throwable b) {} ConcurrentModificationException(Throwable a) {} }
class EmptyStackException extends RuntimeException { EmptyStackException() {} }
class MissingResourceException extends RuntimeException {}
class ServiceConfigurationError extends Error {}
class IllegalFormatException extends IllegalArgumentException {}
