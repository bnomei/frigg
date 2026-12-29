package kotlin.reflect

interface KAnnotatedElement { val annotations: List<Annotation> }
interface KDeclarationContainer { val members: Collection<KCallable<*>> }
interface KClassifier
interface KClass<T : Any> : KDeclarationContainer, KAnnotatedElement, KClassifier {
    val simpleName: String?
    val qualifiedName: String?
    val constructors: Collection<KFunction<T>>
    val nestedClasses: Collection<KClass<*>>
    val objectInstance: T?
    val typeParameters: List<KTypeParameter>
    val supertypes: List<KType>
    val sealedSubclasses: List<KClass<out T>>
    val isAbstract: Boolean
    val isSealed: Boolean
    val isData: Boolean
    val isValue: Boolean
    val isInner: Boolean
    fun isInstance(value: Any?): Boolean
}
interface KCallable<out R> : KAnnotatedElement {
    val name: String
    val parameters: List<KParameter>
    val returnType: KType
    fun call(vararg args: Any?): R
}
interface KFunction<out R> : KCallable<R>
interface KProperty<out V> : KCallable<V>
interface KMutableProperty<V> : KProperty<V>
interface KProperty0<out V> : KProperty<V> { fun get(): V; operator fun invoke(): V }
interface KMutableProperty0<V> : KProperty0<V>, KMutableProperty<V> { fun set(value: V) }
interface KProperty1<T, out V> : KProperty<V> { fun get(receiver: T): V; operator fun invoke(receiver: T): V }
interface KMutableProperty1<T, V> : KProperty1<T, V>, KMutableProperty<V> { fun set(receiver: T, value: V) }
interface KParameter : KAnnotatedElement { val index: Int; val name: String?; val type: KType; val isOptional: Boolean }
interface KType : KAnnotatedElement { val classifier: KClassifier?; val arguments: List<KTypeProjection>; val isMarkedNullable: Boolean }
interface KTypeParameter : KClassifier { val name: String; val upperBounds: List<KType> }
class KTypeProjection { val type: KType?; val variance: KVariance? }
enum class KVariance { INVARIANT, IN, OUT }
fun <T> typeOf(): KType
fun <T : Any> KClass<T>.cast(value: Any?): T
fun <T : Any> KClass<T>.safeCast(value: Any?): T?
