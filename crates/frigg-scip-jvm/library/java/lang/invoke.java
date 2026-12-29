package java.lang.invoke;

import java.lang.reflect.Method;
import java.util.List;

class MethodHandle {
    Object invoke(Object... values);
    Object invokeExact(Object... values);
    Object invokeWithArguments(Object... values);
    Object invokeWithArguments(List<?> values);
    MethodHandle bindTo(Object value);
    MethodType type();
    MethodHandle asType(MethodType type);
}
class MethodHandles {
    class Lookup {
        MethodHandle findVirtual(Class<?> on, String name, MethodType type);
        MethodHandle findStatic(Class<?> on, String name, MethodType type);
        MethodHandle findConstructor(Class<?> on, MethodType type);
        MethodHandle unreflect(Method method);
        MethodHandle unreflectSpecial(Method method, Class<?> caller);
        VarHandle findVarHandle(Class<?> on, String name, Class<?> type);
        Lookup in(Class<?> on);
    }
    static Lookup lookup();
    static Lookup publicLookup();
    static Lookup privateLookupIn(Class<?> on, Lookup lookup);
}
class MethodType implements java.io.Serializable {
    static MethodType methodType(Class<?> result);
    static MethodType methodType(Class<?> result, Class<?> first, Class<?>... rest);
    static MethodType methodType(Class<?> a, Class<?> b);
    static MethodType methodType(Class<?> a, Class<?>[] b);
    static MethodType methodType(Class<?> a, List<Class<?>> b);
    static MethodType methodType(Class<?> a, MethodType b);
}
class VarHandle {}
