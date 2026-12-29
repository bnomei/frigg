package kotlin.jvm

annotation class JvmStatic
annotation class JvmField
annotation class JvmName(val name: String)
annotation class JvmOverloads
annotation class JvmSynthetic
annotation class JvmDefault
annotation class JvmInline
annotation class JvmRecord
annotation class JvmMultifileClass
annotation class JvmSuppressWildcards(val suppress: Boolean)
annotation class JvmWildcard
annotation class Throws(vararg val exceptionClasses: kotlin.reflect.KClass<out Throwable>)
annotation class Volatile
annotation class Transient
annotation class Strictfp
annotation class Synchronized

val <T : Any> kotlin.reflect.KClass<T>.java: java.lang.Class<T>
val <T : Any> kotlin.reflect.KClass<T>.javaObjectType: java.lang.Class<T>
val <T : Any> kotlin.reflect.KClass<T>.javaPrimitiveType: java.lang.Class<T>?
val <T : Any> java.lang.Class<T>.kotlin: kotlin.reflect.KClass<T>
val <T : Any> T.javaClass: java.lang.Class<T>
val <T : Annotation> T.annotationClass: kotlin.reflect.KClass<out T>
