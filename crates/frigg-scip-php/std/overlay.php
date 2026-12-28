<?php
// Types that PHP cannot write, for functions that hand on what they get. Written by hand from
// the PHP manual.

/** @template TKey @template TValue */
interface Traversable {}
/** @template TKey @template TValue @extends Traversable<TKey, TValue> */
interface Iterator {}
/** @template TKey @template TValue @extends Traversable<TKey, TValue> */
interface IteratorAggregate {}
/** @return Traversable<TKey, TValue> */
function IteratorAggregate::getIterator() {}
/** @return TValue */
function Iterator::current() {}
/** @return TKey */
function Iterator::key() {}
/** @template TKey @template TValue */
interface ArrayAccess {}
/** @return TValue */
function ArrayAccess::offsetGet() {}
/** @template TKey @template TValue @template TSend @template TReturn @implements Iterator<TKey, TValue> */
class Generator {}
/** @return TValue */
function Generator::current() {}
/** @return TReturn */
function Generator::getReturn() {}
/** @template TKey @template TValue @implements IteratorAggregate<TKey, TValue> @implements ArrayAccess<TKey, TValue> */
class ArrayObject {}
/** @param array<TKey, TValue> $array */
function ArrayObject::__construct() {}
/** @return ArrayIterator<TKey, TValue> */
function ArrayObject::getIterator() {}
/** @return TValue */
function ArrayObject::offsetGet() {}
/** @return array<TKey, TValue> */
function ArrayObject::getArrayCopy() {}
/** @template TKey @template TValue @implements Iterator<TKey, TValue> @implements ArrayAccess<TKey, TValue> */
class ArrayIterator {}
/** @param array<TKey, TValue> $array */
function ArrayIterator::__construct() {}
/** @return array<TKey, TValue> */
function ArrayIterator::getArrayCopy() {}
/** @return TValue */
function ArrayIterator::current() {}
/** @return TValue */
function ArrayIterator::offsetGet() {}
/** @template TKey @template TValue @template TIterator @implements Iterator<TKey, TValue> */
class IteratorIterator {}
/** @template TKey @template TValue @template TIterator @extends IteratorIterator<TKey, TValue, TIterator> */
class FilterIterator {}
/** @template TKey @template TValue @template TIterator @extends FilterIterator<TKey, TValue, TIterator> */
class CallbackFilterIterator {}
/** @template TObject of object @template TValue @implements Iterator<int, TObject> @implements ArrayAccess<TObject, TValue> */
class SplObjectStorage {}
/** @return TObject */
function SplObjectStorage::current() {}
/** @return TValue */
function SplObjectStorage::offsetGet() {}
/** @return TValue */
function SplObjectStorage::getInfo() {}
/** @template TValue @implements Iterator<int, TValue> @implements ArrayAccess<int, TValue> */
class SplDoublyLinkedList {}
/** @return TValue */
function SplDoublyLinkedList::current() {}
/** @return TValue */
function SplDoublyLinkedList::pop() {}
/** @return TValue */
function SplDoublyLinkedList::shift() {}
/** @return TValue */
function SplDoublyLinkedList::top() {}
/** @return TValue */
function SplDoublyLinkedList::bottom() {}
/** @return TValue */
function SplDoublyLinkedList::offsetGet() {}
/** @template TValue @extends SplDoublyLinkedList<TValue> */
class SplQueue {}
/** @return TValue */
function SplQueue::dequeue() {}
/** @template TValue @extends SplDoublyLinkedList<TValue> */
class SplStack {}
/** @template TValue @implements IteratorAggregate<int, TValue> @implements ArrayAccess<int, TValue> */
class SplFixedArray {}
/** @return TValue */
function SplFixedArray::offsetGet() {}
/** @template TObject of object @template TValue @implements ArrayAccess<TObject, TValue> @implements IteratorAggregate<TObject, TValue> */
class WeakMap {}
/** @return TValue */
function WeakMap::offsetGet() {}
/** @template TObject of object */
class WeakReference {}
/** @template T of object @param T $object @return WeakReference<T> */
function WeakReference::create() {}
/** @return TObject|null */
function WeakReference::get() {}
/** @template TObject of object */
class ReflectionClass {}
/** @param class-string<TObject>|TObject $objectOrClass */
function ReflectionClass::__construct() {}
/** @return TObject */
function ReflectionClass::newInstance() {}
/** @return TObject */
function ReflectionClass::newInstanceArgs() {}
/** @return TObject */
function ReflectionClass::newInstanceWithoutConstructor() {}
/** @return list<ReflectionMethod> */
function ReflectionClass::getMethods() {}
/** @return list<ReflectionProperty> */
function ReflectionClass::getProperties() {}
/** @return array<string, ReflectionClass> */
function ReflectionClass::getInterfaces() {}
/** @template T of object @param class-string<T>|null $name @return list<ReflectionAttribute<T>> */
function ReflectionClass::getAttributes() {}
/** @template T of object @param class-string<T>|null $name @return list<ReflectionAttribute<T>> */
function ReflectionProperty::getAttributes() {}
/** @template T of object @param class-string<T>|null $name @return list<ReflectionAttribute<T>> */
function ReflectionParameter::getAttributes() {}
/** @template T of object @param class-string<T>|null $name @return list<ReflectionAttribute<T>> */
function ReflectionFunctionAbstract::getAttributes() {}
/** @template T of object @param class-string<T>|null $name @return list<ReflectionAttribute<T>> */
function ReflectionClassConstant::getAttributes() {}
/** @return list<ReflectionParameter> */
function ReflectionFunctionAbstract::getParameters() {}
/** @template TObject of object */
class ReflectionAttribute {}
/** @return TObject */
function ReflectionAttribute::newInstance() {}
/** @template T of UnitEnum */
class ReflectionEnum {}
/** @property-read string $name */
interface UnitEnum {}
/** @property-read int|string $value */
interface BackedEnum {}
/** @return list<static> */
function UnitEnum::cases() {}
/** @template T of callable @param T $callback @return T */
function Closure::fromCallable() {}
/** @template TThis @template T of callable @param T $closure @param TThis $newThis @param-closure-this TThis $closure @return T */
function Closure::bind() {}
/** @template TKey @template TNode of DOMNode @implements IteratorAggregate<TKey, TNode> */
class DOMNodeList {}
/** @return SimpleXMLElement */
function SimpleXMLElement::current() {}

/** @template K @template T @template R @param callable(T, mixed): R $callback @param array<K, T> $array @return array<K, R> */
function array_map() {}
/** @template K @template T @param array<K, T> $array @param callable(T, mixed): bool $callback @return array<K, T> */
function array_filter() {}
/** @template T @template R @param array<T> $array @param callable(R, T): R $callback @param R $initial @return R */
function array_reduce() {}
/** @template T @param array<T> $array @param callable(T, mixed) $callback */
function array_walk() {}
/** @template T @param array<T> $array @param callable(T, T): int $callback */
function usort() {}
/** @template T @param array<T> $array @param callable(T, T): int $callback */
function uasort() {}
/** @template T @param array<T> $array @return list<T> */
function array_values() {}
/** @template K @param array<K, mixed> $array @return list<K> */
function array_keys() {}
/** @template T @param array<T> $array @return T|null */
function array_pop() {}
/** @template T @param array<T> $array @return T|null */
function array_shift() {}
/** @template K @template T @param array<K, T> ...$arrays @return array<K, T> */
function array_merge() {}
/** @template K @template T @param array<K, T> $array @param array<K, T> ...$replacements @return array<K, T> */
function array_replace() {}
/** @template K @template T @param array<K, T> $array @return array<K, T> */
function array_slice() {}
/** @template K @template T @param array<K, T> $array @return array<K, T> */
function array_splice() {}
/** @template K @template T @param array<K, T> $array @return array<K, T> */
function array_reverse() {}
/** @template K @template T @param array<K, T> $array @return array<K, T> */
function array_unique() {}
/** @template K @template T @param array<K, T> $array @return array<K, T> */
function array_diff() {}
/** @template K @template T @param array<K, T> $array @return array<K, T> */
function array_diff_key() {}
/** @template K @template T @param array<K, T> $array @return array<K, T> */
function array_intersect_key() {}
/** @template K @template T @param array<K, T> $array @return array<K, T> */
function array_intersect() {}
/** @template T @param array<T> $array @return list<array<T>> */
function array_chunk() {}
/** @template K @template T @param array<K> $keys @param array<T> $values @return array<K, T> */
function array_combine() {}
/** @template K @template T @param array<K> $keys @param T $value @return array<K, T> */
function array_fill_keys() {}
/** @template T @param T $value @return array<int, T> */
function array_fill() {}
/** @template K @template T @param array<K, T> $array @param T $value @return array<K, T> */
function array_pad() {}
/** @template K @template T @param array<K, T> $array @param callable(T, K): bool $callback @return T|null */
function array_find() {}
/** @template T @param array<T> $array @return T|false */
function current() {}
/** @template T @param array<T> $array @return T|false */
function reset() {}
/** @template T @param array<T> $array @return T|false */
function end() {}
/** @template T @param array<T> $array @return T|false */
function next() {}
/** @template T @param array<T> $array @return T|false */
function prev() {}
/** @template T @param T $value @param T ...$values @return T */
function max() {}
/** @template T @param T $value @param T ...$values @return T */
function min() {}
/** @template K @template T @param Traversable<K, T>|array<K, T> $iterator @return array<K, T> */
function iterator_to_array() {}
/** @template R @param callable(): R $callback @return R */
function call_user_func() {}
/** @template R @param callable(): R $callback @return R */
function call_user_func_array() {}
