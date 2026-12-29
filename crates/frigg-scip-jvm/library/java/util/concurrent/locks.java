package java.util.concurrent.locks;

import java.util.concurrent.TimeUnit;

interface Lock { void lock(); void lockInterruptibly(); boolean tryLock(); boolean tryLock(long count, TimeUnit unit); void unlock(); Condition newCondition(); }
interface Condition { void await(); boolean await(long count, TimeUnit unit); long awaitNanos(long count); void awaitUninterruptibly(); void signal(); void signalAll(); }
interface ReadWriteLock { Lock readLock(); Lock writeLock(); }
class ReentrantLock implements Lock, java.io.Serializable { ReentrantLock() {} ReentrantLock(boolean isFair) {} boolean isLocked(); boolean isHeldByCurrentThread(); int getHoldCount(); boolean isFair(); boolean hasQueuedThreads(); boolean hasQueuedThread(Thread thread); int getQueueLength(); }
class ReentrantReadWriteLock implements ReadWriteLock, java.io.Serializable {
    ReentrantReadWriteLock() {}
    ReentrantReadWriteLock(boolean isFair) {}
    class ReadLock implements Lock, java.io.Serializable {}
    class WriteLock implements Lock, java.io.Serializable { boolean isHeldByCurrentThread(); }
    ReadLock readLock();
    WriteLock writeLock();
    boolean isWriteLocked();
    int getReadLockCount();
    boolean isWriteLockedByCurrentThread();
}
class StampedLock implements java.io.Serializable { StampedLock() {} long readLock(); long writeLock(); long tryOptimisticRead(); boolean validate(long stamp); void unlockRead(long stamp); void unlockWrite(long stamp); void unlock(long stamp); }
class LockSupport { static void park(); static void park(Object by); static void parkNanos(long count); static void parkNanos(Object by, long count); static void unpark(Thread thread); }
abstract class AbstractOwnableSynchronizer implements java.io.Serializable {}
abstract class AbstractQueuedSynchronizer extends AbstractOwnableSynchronizer { AbstractQueuedSynchronizer() {} int getState(); void setState(int value); boolean compareAndSetState(int before, int value); void acquire(int value); boolean release(int value); void acquireShared(int value); void acquireSharedInterruptibly(int value); boolean tryAcquireSharedNanos(int value, long count); boolean releaseShared(int value); }
