package java.util.stream;

import java.util.*;
import java.util.concurrent.ConcurrentMap;
import java.util.function.*;

interface BaseStream<T, S extends BaseStream<T, S>> extends AutoCloseable {
    Iterator<T> iterator();
    Spliterator<T> spliterator();
    boolean isParallel();
    S sequential();
    S parallel();
    S unordered();
    S onClose(Runnable action);
    void close();
}
interface Stream<T> extends BaseStream<T, Stream<T>> {
    interface Builder<T> extends Consumer<T> { default Builder<T> add(T value) {} Stream<T> build(); }
    Stream<T> filter(Predicate<? super T> condition);
    <R> Stream<R> map(Function<? super T, ? extends R> change);
    IntStream mapToInt(ToIntFunction<? super T> change);
    LongStream mapToLong(ToLongFunction<? super T> change);
    DoubleStream mapToDouble(ToDoubleFunction<? super T> change);
    <R> Stream<R> flatMap(Function<? super T, ? extends Stream<? extends R>> change);
    IntStream flatMapToInt(Function<? super T, ? extends IntStream> change);
    default <R> Stream<R> mapMulti(BiConsumer<? super T, ? super Consumer<R>> change) {}
    Stream<T> distinct();
    Stream<T> sorted();
    Stream<T> sorted(Comparator<? super T> order);
    Stream<T> peek(Consumer<? super T> action);
    Stream<T> limit(long count);
    Stream<T> skip(long count);
    default Stream<T> takeWhile(Predicate<? super T> condition) {}
    default Stream<T> dropWhile(Predicate<? super T> condition) {}
    void forEach(Consumer<? super T> action);
    void forEachOrdered(Consumer<? super T> action);
    Object[] toArray();
    <A> A[] toArray(IntFunction<A[]> make);
    T reduce(T start, BinaryOperator<T> join);
    Optional<T> reduce(BinaryOperator<T> join);
    <U> U reduce(U start, BiFunction<U, ? super T, U> add, BinaryOperator<U> join);
    <R> R collect(Supplier<R> make, BiConsumer<R, ? super T> add, BiConsumer<R, R> join);
    <R, A> R collect(Collector<? super T, A, R> collector);
    default List<T> toList() {}
    Optional<T> min(Comparator<? super T> order);
    Optional<T> max(Comparator<? super T> order);
    long count();
    boolean anyMatch(Predicate<? super T> condition);
    boolean allMatch(Predicate<? super T> condition);
    boolean noneMatch(Predicate<? super T> condition);
    Optional<T> findFirst();
    Optional<T> findAny();
    static <T> Builder<T> builder() {}
    static <T> Stream<T> empty() {}
    static <T> Stream<T> of(T value) {}
    static <T> Stream<T> ofNullable(T value) {}
    static <T> Stream<T> of(T... values) {}
    static <T> Stream<T> iterate(T start, UnaryOperator<T> next) {}
    static <T> Stream<T> iterate(T start, Predicate<? super T> condition, UnaryOperator<T> next) {}
    static <T> Stream<T> generate(Supplier<? extends T> make) {}
    static <T> Stream<T> concat(Stream<? extends T> one, Stream<? extends T> other) {}
}
interface IntStream extends BaseStream<Integer, IntStream> {
    IntStream filter(IntPredicate condition);
    IntStream map(IntUnaryOperator change);
    <U> Stream<U> mapToObj(IntFunction<? extends U> change);
    LongStream mapToLong(IntToLongFunction change);
    DoubleStream mapToDouble(IntToDoubleFunction change);
    IntStream flatMap(IntFunction<? extends IntStream> change);
    IntStream distinct();
    IntStream sorted();
    IntStream peek(IntConsumer action);
    IntStream limit(long count);
    IntStream skip(long count);
    default IntStream takeWhile(IntPredicate condition) {}
    void forEach(IntConsumer action);
    void forEachOrdered(IntConsumer action);
    int[] toArray();
    int reduce(int start, IntBinaryOperator join);
    OptionalInt reduce(IntBinaryOperator join);
    int sum();
    OptionalInt min();
    OptionalInt max();
    long count();
    OptionalDouble average();
    IntSummaryStatistics summaryStatistics();
    boolean anyMatch(IntPredicate condition);
    boolean allMatch(IntPredicate condition);
    boolean noneMatch(IntPredicate condition);
    OptionalInt findFirst();
    OptionalInt findAny();
    LongStream asLongStream();
    DoubleStream asDoubleStream();
    Stream<Integer> boxed();
    PrimitiveIterator.OfInt iterator();
    static IntStream empty() {}
    static IntStream of(int... values) {}
    static IntStream of(int a);
    static IntStream range(int start, int end) {}
    static IntStream rangeClosed(int start, int last) {}
    static IntStream iterate(int start, IntUnaryOperator next) {}
    static IntStream iterate(int start, IntPredicate condition, IntUnaryOperator next) {}
    static IntStream generate(IntSupplier make) {}
    static IntStream concat(IntStream one, IntStream other) {}
}
interface LongStream extends BaseStream<Long, LongStream> {
    LongStream filter(LongPredicate condition);
    LongStream map(LongUnaryOperator change);
    <U> Stream<U> mapToObj(LongFunction<? extends U> change);
    IntStream mapToInt(LongToIntFunction change);
    LongStream distinct();
    LongStream sorted();
    LongStream limit(long count);
    LongStream skip(long count);
    void forEach(LongConsumer action);
    long[] toArray();
    long reduce(long start, LongBinaryOperator join);
    OptionalLong reduce(LongBinaryOperator join);
    long sum();
    OptionalLong min();
    OptionalLong max();
    long count();
    OptionalDouble average();
    LongSummaryStatistics summaryStatistics();
    boolean anyMatch(LongPredicate condition);
    boolean allMatch(LongPredicate condition);
    boolean noneMatch(LongPredicate condition);
    OptionalLong findFirst();
    OptionalLong findAny();
    Stream<Long> boxed();
    static LongStream empty() {}
    static LongStream of(long... values) {}
    static LongStream of(long a);
    static LongStream range(long start, long end) {}
    static LongStream rangeClosed(long start, long last) {}
}
interface DoubleStream extends BaseStream<Double, DoubleStream> {
    DoubleStream filter(DoublePredicate condition);
    DoubleStream map(DoubleUnaryOperator change);
    <U> Stream<U> mapToObj(DoubleFunction<? extends U> change);
    IntStream mapToInt(DoubleToIntFunction change);
    DoubleStream sorted();
    DoubleStream limit(long count);
    void forEach(DoubleConsumer action);
    double[] toArray();
    double reduce(double start, DoubleBinaryOperator join);
    OptionalDouble reduce(DoubleBinaryOperator a);
    double sum();
    OptionalDouble min();
    OptionalDouble max();
    long count();
    OptionalDouble average();
    DoubleSummaryStatistics summaryStatistics();
    Stream<Double> boxed();
    static DoubleStream of(double... values) {}
    static DoubleStream of(double a);
}
class StreamSupport {
    static <T> Stream<T> stream(Spliterator<T> from, boolean isParallel);
    static <T> Stream<T> stream(Supplier<? extends Spliterator<T>> a, int b, boolean c);
}
interface Collector<T, A, R> {
    enum Characteristics { CONCURRENT, UNORDERED, IDENTITY_FINISH }
    Supplier<A> supplier();
    BiConsumer<A, T> accumulator();
    BinaryOperator<A> combiner();
    Function<A, R> finisher();
    Set<Characteristics> characteristics();
    static <T, R> Collector<T, R, R> of(Supplier<R> make, BiConsumer<R, T> add, BinaryOperator<R> join, Characteristics... flags) {}
    static <T, A, R> Collector<T, A, R> of(Supplier<A> make, BiConsumer<A, T> add, BinaryOperator<A> join, Function<A, R> finish, Characteristics... flags) {}
}
class Collectors {
    static <T, C extends Collection<T>> Collector<T, ?, C> toCollection(Supplier<C> make);
    static <T> Collector<T, ?, List<T>> toList();
    static <T> Collector<T, ?, List<T>> toUnmodifiableList();
    static <T> Collector<T, ?, Set<T>> toSet();
    static <T> Collector<T, ?, Set<T>> toUnmodifiableSet();
    static Collector<CharSequence, ?, String> joining();
    static Collector<CharSequence, ?, String> joining(CharSequence between);
    static Collector<CharSequence, ?, String> joining(CharSequence between, CharSequence start, CharSequence end);
    static <T, U, A, R> Collector<T, ?, R> mapping(Function<? super T, ? extends U> change, Collector<? super U, A, R> next);
    static <T, U, A, R> Collector<T, ?, R> flatMapping(Function<? super T, ? extends Stream<? extends U>> change, Collector<? super U, A, R> next);
    static <T, A, R> Collector<T, ?, R> filtering(Predicate<? super T> condition, Collector<? super T, A, R> next);
    static <T, A, R, S> Collector<T, A, S> collectingAndThen(Collector<T, A, R> first, Function<R, S> finish);
    static <T> Collector<T, ?, Long> counting();
    static <T> Collector<T, ?, Optional<T>> minBy(Comparator<? super T> order);
    static <T> Collector<T, ?, Optional<T>> maxBy(Comparator<? super T> order);
    static <T> Collector<T, ?, Integer> summingInt(ToIntFunction<? super T> change);
    static <T> Collector<T, ?, Long> summingLong(ToLongFunction<? super T> change);
    static <T> Collector<T, ?, Double> summingDouble(ToDoubleFunction<? super T> change);
    static <T> Collector<T, ?, Double> averagingInt(ToIntFunction<? super T> change);
    static <T> Collector<T, ?, T> reducing(T start, BinaryOperator<T> join);
    static <T> Collector<T, ?, Optional<T>> reducing(BinaryOperator<T> join);
    static <T, U> Collector<T, ?, U> reducing(U start, Function<? super T, ? extends U> change, BinaryOperator<U> join);
    static <T, K> Collector<T, ?, Map<K, List<T>>> groupingBy(Function<? super T, ? extends K> key);
    static <T, K, A, D> Collector<T, ?, Map<K, D>> groupingBy(Function<? super T, ? extends K> key, Collector<? super T, A, D> next);
    static <T, K, D, A, M extends Map<K, D>> Collector<T, ?, M> groupingBy(Function<? super T, ? extends K> key, Supplier<M> make, Collector<? super T, A, D> next);
    static <T, K> Collector<T, ?, ConcurrentMap<K, List<T>>> groupingByConcurrent(Function<? super T, ? extends K> key);
    static <T, K, A, D> Collector<T, ?, ConcurrentMap<K, D>> groupingByConcurrent(Function<? super T, ? extends K> a, Collector<? super T, A, D> b);
    static <T, K, A, D, M extends ConcurrentMap<K, D>> Collector<T, ?, M> groupingByConcurrent(Function<? super T, ? extends K> a, Supplier<M> b, Collector<? super T, A, D> c);
    static <T> Collector<T, ?, Map<Boolean, List<T>>> partitioningBy(Predicate<? super T> condition);
    static <T, D, A> Collector<T, ?, Map<Boolean, D>> partitioningBy(Predicate<? super T> condition, Collector<? super T, A, D> next);
    static <T, K, U> Collector<T, ?, Map<K, U>> toMap(Function<? super T, ? extends K> key, Function<? super T, ? extends U> value);
    static <T, K, U> Collector<T, ?, Map<K, U>> toMap(Function<? super T, ? extends K> key, Function<? super T, ? extends U> value, BinaryOperator<U> join);
    static <T, K, U, M extends Map<K, U>> Collector<T, ?, M> toMap(Function<? super T, ? extends K> key, Function<? super T, ? extends U> value, BinaryOperator<U> join, Supplier<M> make);
    static <T, K, U> Collector<T, ?, Map<K, U>> toUnmodifiableMap(Function<? super T, ? extends K> key, Function<? super T, ? extends U> value);
    static <T, K, U> Collector<T, ?, Map<K, U>> toUnmodifiableMap(Function<? super T, ? extends K> a, Function<? super T, ? extends U> b, BinaryOperator<U> c);
    static <T, K, U> Collector<T, ?, ConcurrentMap<K, U>> toConcurrentMap(Function<? super T, ? extends K> key, Function<? super T, ? extends U> value);
    static <T, K, U> Collector<T, ?, ConcurrentMap<K, U>> toConcurrentMap(Function<? super T, ? extends K> a, Function<? super T, ? extends U> b, BinaryOperator<U> c);
    static <T, K, U, M extends ConcurrentMap<K, U>> Collector<T, ?, M> toConcurrentMap(Function<? super T, ? extends K> a, Function<? super T, ? extends U> b, BinaryOperator<U> c, Supplier<M> d);
}
