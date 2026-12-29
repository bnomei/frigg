package java.util.function;

interface Function<T, R> {
    R apply(T value);
    default <V> Function<V, R> compose(Function<? super V, ? extends T> before) {}
    default <V> Function<T, V> andThen(Function<? super R, ? extends V> after) {}
    static <T> Function<T, T> identity() {}
}
interface BiFunction<T, U, R> {
    R apply(T one, U other);
    default <V> BiFunction<T, U, V> andThen(Function<? super R, ? extends V> after) {}
}
interface UnaryOperator<T> extends Function<T, T> { static <T> UnaryOperator<T> identity() {} }
interface BinaryOperator<T> extends BiFunction<T, T, T> {
    static <T> BinaryOperator<T> minBy(java.util.Comparator<? super T> order) {}
    static <T> BinaryOperator<T> maxBy(java.util.Comparator<? super T> order) {}
}
interface Supplier<T> { T get(); }
interface Consumer<T> {
    void accept(T value);
    default Consumer<T> andThen(Consumer<? super T> after) {}
}
interface BiConsumer<T, U> {
    void accept(T one, U other);
    default BiConsumer<T, U> andThen(BiConsumer<? super T, ? super U> after) {}
}
interface Predicate<T> {
    boolean test(T value);
    default Predicate<T> and(Predicate<? super T> other) {}
    default Predicate<T> or(Predicate<? super T> other) {}
    default Predicate<T> negate() {}
    static <T> Predicate<T> isEqual(Object value) {}
    static <T> Predicate<T> not(Predicate<? super T> other) {}
}
interface BiPredicate<T, U> {
    boolean test(T one, U other);
    default BiPredicate<T, U> and(BiPredicate<? super T, ? super U> other) {}
    default BiPredicate<T, U> or(BiPredicate<? super T, ? super U> other) {}
    default BiPredicate<T, U> negate() {}
}
interface BooleanSupplier { boolean getAsBoolean(); }
interface IntSupplier { int getAsInt(); }
interface LongSupplier { long getAsLong(); }
interface DoubleSupplier { double getAsDouble(); }
interface IntConsumer { void accept(int value); default IntConsumer andThen(IntConsumer after) {} }
interface LongConsumer { void accept(long value); default LongConsumer andThen(LongConsumer after) {} }
interface DoubleConsumer { void accept(double value); default DoubleConsumer andThen(DoubleConsumer after) {} }
interface ObjIntConsumer<T> { void accept(T one, int other); }
interface ObjLongConsumer<T> { void accept(T one, long other); }
interface ObjDoubleConsumer<T> { void accept(T one, double other); }
interface IntPredicate { boolean test(int value); default IntPredicate and(IntPredicate other) {} default IntPredicate or(IntPredicate other) {} default IntPredicate negate() {} }
interface LongPredicate { boolean test(long value); default LongPredicate and(LongPredicate other) {} default LongPredicate or(LongPredicate other) {} default LongPredicate negate() {} }
interface DoublePredicate { boolean test(double value); default DoublePredicate and(DoublePredicate other) {} default DoublePredicate or(DoublePredicate other) {} default DoublePredicate negate() {} }
interface IntFunction<R> { R apply(int value); }
interface LongFunction<R> { R apply(long value); }
interface DoubleFunction<R> { R apply(double value); }
interface ToIntFunction<T> { int applyAsInt(T value); }
interface ToLongFunction<T> { long applyAsLong(T value); }
interface ToDoubleFunction<T> { double applyAsDouble(T value); }
interface ToIntBiFunction<T, U> { int applyAsInt(T one, U other); }
interface ToLongBiFunction<T, U> { long applyAsLong(T one, U other); }
interface ToDoubleBiFunction<T, U> { double applyAsDouble(T one, U other); }
interface IntUnaryOperator { int applyAsInt(int value); default IntUnaryOperator compose(IntUnaryOperator before) {} default IntUnaryOperator andThen(IntUnaryOperator after) {} static IntUnaryOperator identity() {} }
interface LongUnaryOperator { long applyAsLong(long value); default LongUnaryOperator compose(LongUnaryOperator before) {} default LongUnaryOperator andThen(LongUnaryOperator after) {} static LongUnaryOperator identity() {} }
interface DoubleUnaryOperator { double applyAsDouble(double value); default DoubleUnaryOperator compose(DoubleUnaryOperator before) {} default DoubleUnaryOperator andThen(DoubleUnaryOperator after) {} static DoubleUnaryOperator identity() {} }
interface IntBinaryOperator { int applyAsInt(int one, int other); }
interface LongBinaryOperator { long applyAsLong(long one, long other); }
interface DoubleBinaryOperator { double applyAsDouble(double one, double other); }
interface IntToLongFunction { long applyAsLong(int value); }
interface IntToDoubleFunction { double applyAsDouble(int value); }
interface LongToIntFunction { int applyAsInt(long value); }
interface LongToDoubleFunction { double applyAsDouble(long value); }
interface DoubleToIntFunction { int applyAsInt(double value); }
interface DoubleToLongFunction { long applyAsLong(double value); }
