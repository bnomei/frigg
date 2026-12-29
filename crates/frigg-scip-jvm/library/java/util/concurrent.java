package java.util.concurrent;

import java.security.PrivilegedAction;
import java.security.PrivilegedExceptionAction;
import java.util.*;
import java.util.function.*;

interface Callable<V> { V call(); }
interface Executor { void execute(Runnable work); }
interface Future<V> {
    enum State { RUNNING, SUCCESS, FAILED, CANCELLED }
    boolean cancel(boolean interrupts);
    boolean isCancelled();
    boolean isDone();
    V get();
    V get(long count, TimeUnit unit);
    default V resultNow() {}
}
interface RunnableFuture<V> extends Runnable, Future<V> {}
interface Delayed extends Comparable<Delayed> { long getDelay(TimeUnit unit); }
interface ScheduledFuture<V> extends Delayed, Future<V> {}
interface ExecutorService extends Executor, AutoCloseable {
    void shutdown();
    List<Runnable> shutdownNow();
    boolean isShutdown();
    boolean isTerminated();
    boolean awaitTermination(long count, TimeUnit unit);
    <T> Future<T> submit(Callable<T> work);
    <T> Future<T> submit(Runnable work, T result);
    Future<?> submit(Runnable work);
    <T> List<Future<T>> invokeAll(Collection<? extends Callable<T>> work);
    <T> List<Future<T>> invokeAll(Collection<? extends Callable<T>> work, long count, TimeUnit unit);
    <T> T invokeAny(Collection<? extends Callable<T>> work);
    <T> T invokeAny(Collection<? extends Callable<T>> work, long count, TimeUnit unit);
    default void close() {}
}
interface ScheduledExecutorService extends ExecutorService {
    ScheduledFuture<?> schedule(Runnable work, long delay, TimeUnit unit);
    <V> ScheduledFuture<V> schedule(Callable<V> work, long delay, TimeUnit unit);
    ScheduledFuture<?> scheduleAtFixedRate(Runnable work, long delay, long period, TimeUnit unit);
    ScheduledFuture<?> scheduleWithFixedDelay(Runnable work, long delay, long period, TimeUnit unit);
}
interface ThreadFactory { Thread newThread(Runnable work); }
interface RejectedExecutionHandler { void rejectedExecution(Runnable work, ThreadPoolExecutor executor); }
interface CompletionService<V> { Future<V> submit(Callable<V> work); Future<V> submit(Runnable work, V result); Future<V> take(); Future<V> poll(); Future<V> poll(long count, TimeUnit unit); }
class ExecutorCompletionService<V> implements CompletionService<V> { ExecutorCompletionService(Executor executor) {} ExecutorCompletionService(Executor a, BlockingQueue<Future<V>> b) {} }
abstract class AbstractExecutorService implements ExecutorService { AbstractExecutorService() {} }
class ThreadPoolExecutor extends AbstractExecutorService {
    class CallerRunsPolicy implements RejectedExecutionHandler { CallerRunsPolicy() {} }
    class AbortPolicy implements RejectedExecutionHandler { AbortPolicy() {} }
    class DiscardPolicy implements RejectedExecutionHandler { DiscardPolicy() {} }
    ThreadPoolExecutor(int core, int maximum, long count, TimeUnit unit, BlockingQueue<Runnable> queue) {}
    ThreadPoolExecutor(int core, int maximum, long count, TimeUnit unit, BlockingQueue<Runnable> queue, ThreadFactory factory) {}
    ThreadPoolExecutor(int core, int maximum, long count, TimeUnit unit, BlockingQueue<Runnable> queue, RejectedExecutionHandler handler) {}
    ThreadPoolExecutor(int core, int maximum, long count, TimeUnit unit, BlockingQueue<Runnable> queue, ThreadFactory factory, RejectedExecutionHandler handler) {}
    BlockingQueue<Runnable> getQueue();
    int getPoolSize();
    int getCorePoolSize();
    void setCorePoolSize(int value);
    int getMaximumPoolSize();
    void setMaximumPoolSize(int value);
    int getActiveCount();
    long getTaskCount();
    long getCompletedTaskCount();
    void allowCoreThreadTimeOut(boolean value);
    void setKeepAliveTime(long count, TimeUnit unit);
    ThreadFactory getThreadFactory();
    void setThreadFactory(ThreadFactory factory);
    boolean remove(Runnable work);
    void purge();
}
class ScheduledThreadPoolExecutor extends ThreadPoolExecutor implements ScheduledExecutorService {
    ScheduledThreadPoolExecutor(int core) {}
    ScheduledThreadPoolExecutor(int core, ThreadFactory factory) {}
    ScheduledThreadPoolExecutor(int a, RejectedExecutionHandler b) {}
    ScheduledThreadPoolExecutor(int a, ThreadFactory b, RejectedExecutionHandler c) {}
    void setRemoveOnCancelPolicy(boolean value);
}
class ForkJoinPool extends AbstractExecutorService { ForkJoinPool() {} ForkJoinPool(int count) {} ForkJoinPool(int a, ForkJoinPool.ForkJoinWorkerThreadFactory b, Thread.UncaughtExceptionHandler c, boolean d) {} ForkJoinPool(int a, ForkJoinPool.ForkJoinWorkerThreadFactory b, Thread.UncaughtExceptionHandler c, boolean d, int e, int f, int g, Predicate<? super ForkJoinPool> h, long i, TimeUnit j) {} static ForkJoinPool commonPool(); <T> T invoke(ForkJoinTask<T> task); }
abstract class ForkJoinTask<V> implements Future<V>, java.io.Serializable { ForkJoinTask<V> fork(); V join(); V invoke(); }
abstract class RecursiveTask<V> extends ForkJoinTask<V> { RecursiveTask() {} }
abstract class RecursiveAction extends ForkJoinTask<Void> { RecursiveAction() {} }
class Executors {
    static ExecutorService newFixedThreadPool(int count);
    static ExecutorService newFixedThreadPool(int count, ThreadFactory factory);
    static ExecutorService newCachedThreadPool();
    static ExecutorService newCachedThreadPool(ThreadFactory factory);
    static ExecutorService newSingleThreadExecutor();
    static ExecutorService newSingleThreadExecutor(ThreadFactory factory);
    static ExecutorService newWorkStealingPool();
    static ExecutorService newWorkStealingPool(int count);
    static ExecutorService newVirtualThreadPerTaskExecutor();
    static ScheduledExecutorService newScheduledThreadPool(int count);
    static ScheduledExecutorService newScheduledThreadPool(int count, ThreadFactory factory);
    static ScheduledExecutorService newSingleThreadScheduledExecutor();
    static ScheduledExecutorService newSingleThreadScheduledExecutor(ThreadFactory factory);
    static ExecutorService unconfigurableExecutorService(ExecutorService executor);
    static ThreadFactory defaultThreadFactory();
    static Callable<Object> callable(Runnable work);
    static <T> Callable<T> callable(Runnable work, T result);
    static Callable<Object> callable(PrivilegedAction<?> a);
    static Callable<Object> callable(PrivilegedExceptionAction<?> a);
}
class FutureTask<V> implements RunnableFuture<V> {
    FutureTask(Callable<V> work) {}
    FutureTask(Runnable work, V result) {}
    void run();
    void done();
    void set(V value);
    void setException(Throwable error);
}
interface CompletionStage<T> {
    <U> CompletionStage<U> thenApply(Function<? super T, ? extends U> next);
    <U> CompletionStage<U> thenApplyAsync(Function<? super T, ? extends U> next);
    <U> CompletionStage<U> thenApplyAsync(Function<? super T, ? extends U> a, Executor b);
    CompletionStage<Void> thenAccept(Consumer<? super T> action);
    CompletionStage<Void> thenRun(Runnable action);
    <U> CompletionStage<U> thenCompose(Function<? super T, ? extends CompletionStage<U>> next);
    CompletionStage<T> whenComplete(BiConsumer<? super T, ? super Throwable> action);
    <U> CompletionStage<U> handle(BiFunction<? super T, Throwable, ? extends U> next);
    CompletionStage<T> exceptionally(Function<Throwable, ? extends T> next);
    CompletableFuture<T> toCompletableFuture();
}
class CompletableFuture<T> implements Future<T>, CompletionStage<T> {
    CompletableFuture() {}
    static <U> CompletableFuture<U> supplyAsync(Supplier<U> work);
    static <U> CompletableFuture<U> supplyAsync(Supplier<U> work, Executor executor);
    static CompletableFuture<Void> runAsync(Runnable work);
    static CompletableFuture<Void> runAsync(Runnable work, Executor executor);
    static <U> CompletableFuture<U> completedFuture(U value);
    static <U> CompletableFuture<U> failedFuture(Throwable error);
    static CompletableFuture<Void> allOf(CompletableFuture<?>... all);
    static CompletableFuture<Object> anyOf(CompletableFuture<?>... all);
    T join();
    T getNow(T otherwise);
    boolean complete(T value);
    boolean completeExceptionally(Throwable error);
    boolean isCompletedExceptionally();
    <U> CompletableFuture<U> thenApply(Function<? super T, ? extends U> next);
    <U> CompletableFuture<U> thenApplyAsync(Function<? super T, ? extends U> next);
    <U> CompletableFuture<U> thenApplyAsync(Function<? super T, ? extends U> next, Executor executor);
    CompletableFuture<Void> thenAccept(Consumer<? super T> action);
    CompletableFuture<Void> thenAcceptAsync(Consumer<? super T> action);
    CompletableFuture<Void> thenAcceptAsync(Consumer<? super T> a, Executor b);
    CompletableFuture<Void> thenRun(Runnable action);
    <U, V> CompletableFuture<V> thenCombine(CompletionStage<? extends U> other, BiFunction<? super T, ? super U, ? extends V> join);
    <U> CompletableFuture<U> thenCompose(Function<? super T, ? extends CompletionStage<U>> next);
    CompletableFuture<T> whenComplete(BiConsumer<? super T, ? super Throwable> action);
    CompletableFuture<T> whenCompleteAsync(BiConsumer<? super T, ? super Throwable> action);
    CompletableFuture<T> whenCompleteAsync(BiConsumer<? super T, ? super Throwable> a, Executor b);
    <U> CompletableFuture<U> handle(BiFunction<? super T, Throwable, ? extends U> next);
    CompletableFuture<T> exceptionally(Function<Throwable, ? extends T> next);
    CompletableFuture<T> orTimeout(long count, TimeUnit unit);
    CompletableFuture<T> completeOnTimeout(T value, long count, TimeUnit unit);
}
interface ConcurrentMap<K, V> extends Map<K, V> {}
interface ConcurrentNavigableMap<K, V> extends ConcurrentMap<K, V>, NavigableMap<K, V> {}
class ConcurrentHashMap<K, V> extends AbstractMap<K, V> implements ConcurrentMap<K, V>, java.io.Serializable {
    class KeySetView<K, V> implements Set<K>, java.io.Serializable {}
    ConcurrentHashMap() {}
    ConcurrentHashMap(int capacity) {}
    ConcurrentHashMap(int capacity, float load) {}
    ConcurrentHashMap(int capacity, float load, int threads) {}
    ConcurrentHashMap(Map<? extends K, ? extends V> values) {}
    static <T> KeySetView<T, Boolean> newKeySet();
    static <T> KeySetView<T, Boolean> newKeySet(int capacity);
    long mappingCount();
    Enumeration<K> keys();
    Enumeration<V> elements();
}
class ConcurrentSkipListMap<K, V> extends AbstractMap<K, V> implements ConcurrentNavigableMap<K, V>, Cloneable, java.io.Serializable { ConcurrentSkipListMap() {} ConcurrentSkipListMap(Comparator<? super K> order) {} ConcurrentSkipListMap(Map<? extends K, ? extends V> values) {} ConcurrentSkipListMap(SortedMap<K, ? extends V> a) {} }
class ConcurrentSkipListSet<E> extends AbstractSet<E> implements NavigableSet<E>, Cloneable, java.io.Serializable { ConcurrentSkipListSet() {} ConcurrentSkipListSet(Comparator<? super E> order) {} ConcurrentSkipListSet(Collection<? extends E> values) {} ConcurrentSkipListSet(SortedSet<E> a) {} }
class CopyOnWriteArrayList<E> implements List<E>, RandomAccess, Cloneable, java.io.Serializable { CopyOnWriteArrayList() {} CopyOnWriteArrayList(Collection<? extends E> values) {} CopyOnWriteArrayList(E[] values) {} boolean addIfAbsent(E value); }
class CopyOnWriteArraySet<E> extends AbstractSet<E> implements java.io.Serializable { CopyOnWriteArraySet() {} CopyOnWriteArraySet(Collection<? extends E> values) {} }
class ConcurrentLinkedQueue<E> extends AbstractQueue<E> implements Queue<E>, java.io.Serializable { ConcurrentLinkedQueue() {} ConcurrentLinkedQueue(Collection<? extends E> values) {} }
class ConcurrentLinkedDeque<E> extends AbstractCollection<E> implements Deque<E>, java.io.Serializable { ConcurrentLinkedDeque() {} ConcurrentLinkedDeque(Collection<? extends E> values) {} }
interface BlockingQueue<E> extends Queue<E> {
    void put(E value);
    boolean offer(E value, long count, TimeUnit unit);
    boolean offer(E a);
    E take();
    E poll(long count, TimeUnit unit);
    int remainingCapacity();
    int drainTo(Collection<? super E> to);
    int drainTo(Collection<? super E> to, int limit);
}
interface BlockingDeque<E> extends BlockingQueue<E>, Deque<E> { E takeFirst(); E takeLast(); void putFirst(E value); void putLast(E value); E pollFirst(long count, TimeUnit unit); E pollLast(long count, TimeUnit unit); }
interface TransferQueue<E> extends BlockingQueue<E> { void transfer(E value); boolean tryTransfer(E value); boolean tryTransfer(E a, long b, TimeUnit c); }
class LinkedBlockingQueue<E> extends AbstractQueue<E> implements BlockingQueue<E>, java.io.Serializable { LinkedBlockingQueue() {} LinkedBlockingQueue(int capacity) {} LinkedBlockingQueue(Collection<? extends E> values) {} }
class LinkedBlockingDeque<E> extends AbstractQueue<E> implements BlockingDeque<E>, java.io.Serializable { LinkedBlockingDeque() {} LinkedBlockingDeque(int capacity) {} LinkedBlockingDeque(Collection<? extends E> values) {} }
class ArrayBlockingQueue<E> extends AbstractQueue<E> implements BlockingQueue<E>, java.io.Serializable { ArrayBlockingQueue(int capacity) {} ArrayBlockingQueue(int capacity, boolean isFair) {} ArrayBlockingQueue(int a, boolean b, Collection<? extends E> c) {} }
class PriorityBlockingQueue<E> extends AbstractQueue<E> implements BlockingQueue<E>, java.io.Serializable { PriorityBlockingQueue() {} PriorityBlockingQueue(int capacity) {} PriorityBlockingQueue(int capacity, Comparator<? super E> order) {} PriorityBlockingQueue(Collection<? extends E> a) {} }
class SynchronousQueue<E> extends AbstractQueue<E> implements BlockingQueue<E>, java.io.Serializable { SynchronousQueue() {} SynchronousQueue(boolean isFair) {} }
class DelayQueue<E extends Delayed> extends AbstractQueue<E> implements BlockingQueue<E> { DelayQueue() {} DelayQueue(Collection<? extends E> a) {} }
class CountDownLatch { CountDownLatch(int count) {} void await(); boolean await(long count, TimeUnit unit); void countDown(); long getCount(); }
class CyclicBarrier { CyclicBarrier(int count) {} CyclicBarrier(int count, Runnable action) {} int await(); int await(long count, TimeUnit unit); void reset(); }
class Phaser { Phaser() {} Phaser(int count) {} Phaser(Phaser a) {} Phaser(Phaser a, int b) {} int register(); int arrive(); int arriveAndAwaitAdvance(); int arriveAndDeregister(); }
class Semaphore implements java.io.Serializable { Semaphore(int count) {} Semaphore(int count, boolean isFair) {} void acquire(); void acquire(int count); void acquireUninterruptibly(); void acquireUninterruptibly(int a); boolean tryAcquire(); boolean tryAcquire(int count); boolean tryAcquire(long count, TimeUnit unit); boolean tryAcquire(int a, long b, TimeUnit c); void release(); void release(int count); int availablePermits(); int drainPermits(); }
class Exchanger<V> { Exchanger() {} V exchange(V value); V exchange(V a, long b, TimeUnit c); }
enum TimeUnit {
    NANOSECONDS, MICROSECONDS, MILLISECONDS, SECONDS, MINUTES, HOURS, DAYS;
    long convert(long count, TimeUnit unit);
    long convert(java.time.Duration duration);
    long toNanos(long count);
    long toMicros(long count);
    long toMillis(long count);
    long toSeconds(long count);
    long toMinutes(long count);
    long toHours(long count);
    long toDays(long count);
    void sleep(long count);
    java.time.temporal.ChronoUnit toChronoUnit();
}
class ThreadLocalRandom extends Random { static ThreadLocalRandom current(); long nextLong(long limit); long nextLong(long start, long end); long nextLong(); double nextDouble(double limit); double nextDouble(double start, double end); double nextDouble(); }
class ExecutionException extends Exception { ExecutionException(String message) {} ExecutionException(String message, Throwable cause) {} ExecutionException(Throwable cause) {} ExecutionException() {} }
class TimeoutException extends Exception { TimeoutException() {} TimeoutException(String message) {} }
class CancellationException extends IllegalStateException { CancellationException() {} CancellationException(String message) {} }
class CompletionException extends RuntimeException { CompletionException(String message) {} CompletionException(String message, Throwable cause) {} CompletionException(Throwable cause) {} CompletionException() {} }
class RejectedExecutionException extends RuntimeException { RejectedExecutionException() {} RejectedExecutionException(String message) {} RejectedExecutionException(String message, Throwable cause) {} RejectedExecutionException(Throwable a) {} }
class BrokenBarrierException extends Exception {}
class Flow { static int defaultBufferSize(); interface Processor<T, R> extends Subscriber<T>, Publisher<R> { } interface Publisher<T> { void subscribe(Subscriber<? super T> a); } interface Subscriber<T> { void onComplete(); void onError(Throwable a); void onNext(T a); void onSubscribe(Subscription a); } interface Subscription { void cancel(); void request(long a); } }
class SubmissionPublisher<T> implements Flow.Publisher<T>, AutoCloseable { SubmissionPublisher() {} SubmissionPublisher(Executor a, int b) {} SubmissionPublisher(Executor a, int b, java.util.function.BiConsumer<? super Flow.Subscriber<? super T>, ? super Throwable> c) {} void close(); void closeExceptionally(Throwable a); CompletableFuture<Void> consume(java.util.function.Consumer<? super T> a); int estimateMaximumLag(); long estimateMinimumDemand(); Throwable getClosedException(); Executor getExecutor(); int getMaxBufferCapacity(); int getNumberOfSubscribers(); java.util.List<Flow.Subscriber<? super T>> getSubscribers(); boolean hasSubscribers(); boolean isClosed(); boolean isSubscribed(Flow.Subscriber<? super T> a); int offer(T a, java.util.function.BiPredicate<Flow.Subscriber<? super T>, ? super T> b); int offer(T a, long b, TimeUnit c, java.util.function.BiPredicate<Flow.Subscriber<? super T>, ? super T> d); int submit(T a); void subscribe(Flow.Subscriber<? super T> a); }
