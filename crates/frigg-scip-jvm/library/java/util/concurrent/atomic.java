package java.util.concurrent.atomic;

import java.util.function.*;

class AtomicInteger extends Number {
    AtomicInteger() {}
    AtomicInteger(int value) {}
    int get();
    void set(int value);
    void lazySet(int value);
    int getAndSet(int value);
    boolean compareAndSet(int before, int value);
    boolean weakCompareAndSet(int before, int value);
    int getAndIncrement();
    int getAndDecrement();
    int getAndAdd(int count);
    int incrementAndGet();
    int decrementAndGet();
    int addAndGet(int count);
    int getAndUpdate(IntUnaryOperator change);
    int updateAndGet(IntUnaryOperator change);
    int getAndAccumulate(int value, IntBinaryOperator join);
    int accumulateAndGet(int value, IntBinaryOperator join);
}
class AtomicLong extends Number {
    AtomicLong() {}
    AtomicLong(long value) {}
    long get();
    void set(long value);
    void lazySet(long value);
    long getAndSet(long value);
    boolean compareAndSet(long before, long value);
    long getAndIncrement();
    long getAndDecrement();
    long getAndAdd(long count);
    long incrementAndGet();
    long decrementAndGet();
    long addAndGet(long count);
    long getAndUpdate(LongUnaryOperator change);
    long updateAndGet(LongUnaryOperator change);
    long accumulateAndGet(long value, LongBinaryOperator join);
}
class AtomicBoolean implements java.io.Serializable {
    AtomicBoolean() {}
    AtomicBoolean(boolean value) {}
    boolean get();
    void set(boolean value);
    void lazySet(boolean value);
    boolean getAndSet(boolean value);
    boolean compareAndSet(boolean before, boolean value);
}
class AtomicReference<V> implements java.io.Serializable {
    AtomicReference() {}
    AtomicReference(V value) {}
    V get();
    V getPlain();
    V getAcquire();
    void set(V value);
    void lazySet(V value);
    void setRelease(V value);
    V getAndSet(V value);
    boolean compareAndSet(V before, V value);
    boolean weakCompareAndSet(V before, V value);
    V getAndUpdate(UnaryOperator<V> change);
    V updateAndGet(UnaryOperator<V> change);
    V getAndAccumulate(V value, BinaryOperator<V> join);
    V accumulateAndGet(V value, BinaryOperator<V> join);
}
class AtomicIntegerArray implements java.io.Serializable { AtomicIntegerArray(int length) {} AtomicIntegerArray(int[] values) {} int length(); int get(int index); void set(int index, int value); int incrementAndGet(int index); int getAndIncrement(int index); int addAndGet(int index, int count); boolean compareAndSet(int index, int before, int value); }
class AtomicLongArray implements java.io.Serializable { AtomicLongArray(int length) {} AtomicLongArray(long[] values) {} int length(); long get(int index); void set(int index, long value); long incrementAndGet(int index); long getAndIncrement(int index); long addAndGet(int index, long count); long getAndAdd(int index, long count); boolean compareAndSet(int index, long before, long value); }
class AtomicReferenceArray<E> implements java.io.Serializable { AtomicReferenceArray(int length) {} AtomicReferenceArray(E[] values) {} int length(); E get(int index); void set(int index, E value); void lazySet(int index, E value); E getAndSet(int index, E value); boolean compareAndSet(int index, E before, E value); }
abstract class AtomicIntegerFieldUpdater<T> { static <U> AtomicIntegerFieldUpdater<U> newUpdater(Class<U> type, String name); boolean compareAndSet(T on, int before, int value); int getAndIncrement(T on); int incrementAndGet(T on); int decrementAndGet(T on); int get(T on); void set(T on, int value); int addAndGet(T on, int count); int getAndSet(T on, int value); }
abstract class AtomicLongFieldUpdater<T> { static <U> AtomicLongFieldUpdater<U> newUpdater(Class<U> type, String name); boolean compareAndSet(T on, long before, long value); long get(T on); void set(T on, long value); long addAndGet(T on, long count); }
abstract class AtomicReferenceFieldUpdater<T, V> { static <U, W> AtomicReferenceFieldUpdater<U, W> newUpdater(Class<U> type, Class<W> of, String name); boolean compareAndSet(T on, V before, V value); V get(T on); void set(T on, V value); void lazySet(T on, V value); V getAndSet(T on, V value); }
class AtomicStampedReference<V> { AtomicStampedReference(V value, int stamp) {} V getReference(); int getStamp(); }
class LongAdder extends Number { LongAdder() {} void add(long count); void increment(); void decrement(); long sum(); void reset(); long sumThenReset(); }
class DoubleAdder extends Number { DoubleAdder() {} void add(double count); double sum(); void reset(); }
class LongAccumulator extends Number { LongAccumulator(LongBinaryOperator join, long start) {} void accumulate(long value); long get(); void reset(); }
