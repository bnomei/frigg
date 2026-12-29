package javax.security.auth;

interface Destroyable { default void destroy() {} default boolean isDestroyed() {} }
class DestroyFailedException extends Exception { DestroyFailedException() {} DestroyFailedException(String a) {} }
