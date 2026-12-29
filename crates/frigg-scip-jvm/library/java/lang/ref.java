package java.lang.ref;

class Reference<T> {
    T get();
    void clear();
    boolean enqueue();
    boolean refersTo(T value);
    static void reachabilityFence(Object value);
}
class WeakReference<T> extends Reference<T> { WeakReference(T value) {} WeakReference(T value, ReferenceQueue<? super T> queue) {} }
class SoftReference<T> extends Reference<T> { SoftReference(T value) {} SoftReference(T value, ReferenceQueue<? super T> queue) {} }
class PhantomReference<T> extends Reference<T> { PhantomReference(T value, ReferenceQueue<? super T> queue) {} }
class ReferenceQueue<T> {
    ReferenceQueue() {}
    Reference<? extends T> poll();
    Reference<? extends T> remove();
    Reference<? extends T> remove(long millis);
}
