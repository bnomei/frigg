package java.lang.reflect;

import java.lang.annotation.Annotation;

interface Type { default String getTypeName() {} }
interface GenericDeclaration extends AnnotatedElement { TypeVariable<?>[] getTypeParameters(); }
interface ParameterizedType extends Type {
    Type[] getActualTypeArguments();
    Type getRawType();
    Type getOwnerType();
}
interface GenericArrayType extends Type { Type getGenericComponentType(); }
interface WildcardType extends Type { Type[] getUpperBounds(); Type[] getLowerBounds(); }
interface TypeVariable<D extends GenericDeclaration> extends Type, AnnotatedElement {
    Type[] getBounds();
    D getGenericDeclaration();
    String getName();
}
interface AnnotatedElement {
    <A extends Annotation> A getAnnotation(Class<A> type);
    Annotation[] getAnnotations();
    Annotation[] getDeclaredAnnotations();
    default boolean isAnnotationPresent(Class<? extends Annotation> type) {}
    default <A extends Annotation> A[] getAnnotationsByType(Class<A> type) {}
    default <A extends Annotation> A getDeclaredAnnotation(Class<A> type) {}
}
interface AnnotatedType extends AnnotatedElement { Type getType(); }
interface Member {
    static int PUBLIC, DECLARED;
    Class<?> getDeclaringClass();
    String getName();
    int getModifiers();
    boolean isSynthetic();
}
class AccessibleObject implements AnnotatedElement {
    void setAccessible(boolean value);
    boolean trySetAccessible();
    boolean isAccessible();
    boolean canAccess(Object on);
    static void setAccessible(AccessibleObject[] all, boolean value);
}
class Executable extends AccessibleObject implements Member, GenericDeclaration {
    Class<?>[] getParameterTypes();
    int getParameterCount();
    Type[] getGenericParameterTypes();
    Class<?>[] getExceptionTypes();
    Type[] getGenericExceptionTypes();
    Annotation[][] getParameterAnnotations();
    Parameter[] getParameters();
    boolean isVarArgs();
    String toGenericString();
}
class Method extends Executable {
    Class<?> getReturnType();
    Type getGenericReturnType();
    AnnotatedType getAnnotatedReturnType();
    Object invoke(Object on, Object... values);
    boolean isBridge();
    boolean isDefault();
    Object getDefaultValue();
}
class Constructor<T> extends Executable {
    Class<T> getDeclaringClass();
    T newInstance(Object... values);
}
class Field extends AccessibleObject implements Member {
    Class<?> getType();
    Type getGenericType();
    boolean isEnumConstant();
    Object get(Object on);
    void set(Object on, Object value);
    int getInt(Object on);
    void setInt(Object on, int value);
    long getLong(Object on);
    void setLong(Object on, long value);
    boolean getBoolean(Object on);
    void setBoolean(Object on, boolean value);
    String toGenericString();
}
class Parameter implements AnnotatedElement {
    String getName();
    Class<?> getType();
    Type getParameterizedType();
    Executable getDeclaringExecutable();
    boolean isNamePresent();
}
class RecordComponent implements AnnotatedElement {
    String getName();
    Class<?> getType();
    Type getGenericType();
    Method getAccessor();
}
class Modifier {
    static boolean isPublic(int flags);
    static boolean isPrivate(int flags);
    static boolean isProtected(int flags);
    static boolean isStatic(int flags);
    static boolean isFinal(int flags);
    static boolean isAbstract(int flags);
    static boolean isInterface(int flags);
    static boolean isTransient(int flags);
    static boolean isVolatile(int flags);
    static boolean isSynchronized(int flags);
    static String toString(int flags);
    static int PUBLIC, PRIVATE, PROTECTED, STATIC, FINAL, TRANSIENT, VOLATILE, ABSTRACT, INTERFACE;
}
class Array {
    static Object newInstance(Class<?> type, int length);
    static Object newInstance(Class<?> type, int... lengths);
    static int getLength(Object array);
    static Object get(Object array, int index);
    static void set(Object array, int index, Object value);
}
interface InvocationHandler { Object invoke(Object proxy, Method method, Object[] values); }
class Proxy implements java.io.Serializable {
    static Object newProxyInstance(ClassLoader loader, Class<?>[] interfaces, InvocationHandler handler);
    static boolean isProxyClass(Class<?> type);
    static InvocationHandler getInvocationHandler(Object proxy);
}
class InvocationTargetException extends ReflectiveOperationException { Throwable getTargetException(); }
class UndeclaredThrowableException extends RuntimeException { Throwable getUndeclaredThrowable(); }
class InaccessibleObjectException extends RuntimeException {}
class MalformedParameterizedTypeException extends RuntimeException {}
