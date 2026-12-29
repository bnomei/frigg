<?php
// What Laravel declares, as far as it tells which class of a project a value has. Written by hand
// from the documentation of Laravel and compared with its releases by `check-laravel.php`.
//
// No class here has all of its members. The traits stand for what several classes of Laravel say in
// the same way. Types such as `laravel-builder<User>` stand for what a project can say in its
// models, see `laravel.rs`.

namespace Frigg\Laravel {

/** What the builders for models and for tables both answer to. */
trait Queries
{
    /** @return static */ public function select() {}
    /** @return static */ public function selectRaw() {}
    /** @return static */ public function selectSub() {}
    /** @return static */ public function addSelect() {}
    /** @return static */ public function distinct() {}
    /** @return static */ public function from() {}
    /** @return static */ public function fromSub() {}
    /** @return static */ public function fromRaw() {}
    /**
     * @param (callable(\Illuminate\Database\Query\JoinClause): mixed)|string $first
     * @return static
     */
    public function join($table, $first) {}
    /**
     * @param (callable(\Illuminate\Database\Query\JoinClause): mixed)|string $first
     * @return static
     */
    public function leftJoin($table, $first) {}
    /**
     * @param (callable(\Illuminate\Database\Query\JoinClause): mixed)|string $first
     * @return static
     */
    public function rightJoin($table, $first) {}
    /**
     * @param (callable(\Illuminate\Database\Query\JoinClause): mixed)|string $first
     * @return static
     */
    public function crossJoin($table, $first = null) {}
    /**
     * @param (callable(\Illuminate\Database\Query\JoinClause): mixed)|string $first
     * @return static
     */
    public function joinSub($query, $as, $first) {}
    /**
     * @param (callable(\Illuminate\Database\Query\JoinClause): mixed)|string $first
     * @return static
     */
    public function leftJoinSub($query, $as, $first) {}
    /**
     * @param (callable(\Illuminate\Database\Query\JoinClause): mixed)|string $first
     * @return static
     */
    public function rightJoinSub($query, $as, $first) {}
    /** @return static */ public function joinWhere() {}
    /** @return static */ public function leftJoinWhere() {}
    /** @return static */ public function rightJoinWhere() {}
    /** @return static */ public function crossJoinSub() {}
    /**
     * @param (callable(static): mixed)|string|array|null $column
     * @return static
     */
    public function where($column) {}
    /**
     * @param (callable(static): mixed)|string|array|null $column
     * @return static
     */
    public function orWhere($column) {}
    /**
     * @param (callable(static): mixed)|string|array|null $column
     * @return static
     */
    public function whereNot($column) {}
    /**
     * @param (callable(static): mixed)|string|array|null $column
     * @return static
     */
    public function orWhereNot($column) {}
    /** @return static */ public function whereColumn() {}
    /** @return static */ public function orWhereColumn() {}
    /** @return static */ public function whereRaw() {}
    /** @return static */ public function orWhereRaw() {}
    /** @return static */ public function whereIn() {}
    /** @return static */ public function orWhereIn() {}
    /** @return static */ public function whereNotIn() {}
    /** @return static */ public function orWhereNotIn() {}
    /** @return static */ public function whereIntegerInRaw() {}
    /** @return static */ public function orWhereIntegerInRaw() {}
    /** @return static */ public function whereIntegerNotInRaw() {}
    /** @return static */ public function orWhereIntegerNotInRaw() {}
    /** @return static */ public function whereNull() {}
    /** @return static */ public function orWhereNull() {}
    /** @return static */ public function whereNotNull() {}
    /** @return static */ public function orWhereNotNull() {}
    /** @return static */ public function whereBetween() {}
    /** @return static */ public function orWhereBetween() {}
    /** @return static */ public function whereNotBetween() {}
    /** @return static */ public function orWhereNotBetween() {}
    /** @return static */ public function whereBetweenColumns() {}
    /** @return static */ public function whereDate() {}
    /** @return static */ public function orWhereDate() {}
    /** @return static */ public function whereTime() {}
    /** @return static */ public function orWhereTime() {}
    /** @return static */ public function whereDay() {}
    /** @return static */ public function orWhereDay() {}
    /** @return static */ public function whereMonth() {}
    /** @return static */ public function orWhereMonth() {}
    /** @return static */ public function whereYear() {}
    /** @return static */ public function orWhereYear() {}
    /**
     * @param callable(static): mixed $callback
     * @return static
     */
    public function whereNested($callback) {}
    /**
     * @param (callable(\Illuminate\Database\Query\Builder): mixed)|string|array|null $callback
     * @return static
     */
    public function whereExists($callback) {}
    /**
     * @param (callable(\Illuminate\Database\Query\Builder): mixed)|string|array|null $callback
     * @return static
     */
    public function orWhereExists($callback) {}
    /**
     * @param (callable(\Illuminate\Database\Query\Builder): mixed)|string|array|null $callback
     * @return static
     */
    public function whereNotExists($callback) {}
    /**
     * @param (callable(\Illuminate\Database\Query\Builder): mixed)|string|array|null $callback
     * @return static
     */
    public function orWhereNotExists($callback) {}
    /** @return static */ public function whereRowValues() {}
    /** @return static */ public function orWhereRowValues() {}
    /** @return static */ public function whereJsonContains() {}
    /** @return static */ public function orWhereJsonContains() {}
    /** @return static */ public function whereJsonDoesntContain() {}
    /** @return static */ public function orWhereJsonDoesntContain() {}
    /** @return static */ public function whereJsonContainsKey() {}
    /** @return static */ public function whereJsonDoesntContainKey() {}
    /** @return static */ public function whereJsonLength() {}
    /** @return static */ public function whereFullText() {}
    /** @return static */ public function orWhereFullText() {}
    /** @return static */ public function whereAny() {}
    /** @return static */ public function orWhereAny() {}
    /** @return static */ public function whereAll() {}
    /** @return static */ public function whereNone() {}
    /** @return static */ public function whereLike() {}
    /** @return static */ public function orWhereLike() {}
    /** @return static */ public function whereNotLike() {}
    /** @return static */ public function orWhereNotLike() {}
    /** @return static */ public function selectExpression() {}
    /** @return static */ public function selectVectorDistance() {}
    /** @return static */ public function ignoreIndex() {}
    /** @return static */ public function joinLateral() {}
    /** @return static */ public function leftJoinLateral() {}
    /** @return static */ public function straightJoin() {}
    /** @return static */ public function straightJoinWhere() {}
    /** @return static */ public function straightJoinSub() {}
    /** @return static */ public function mergeWheres() {}
    /** @return static */ public function whereVectorSimilarTo() {}
    /** @return static */ public function whereVectorDistanceLessThan() {}
    /** @return static */ public function orWhereVectorDistanceLessThan() {}
    /** @return static */ public function whereBinary() {}
    /** @return static */ public function orWhereBinary() {}
    /** @return static */ public function whereNotBinary() {}
    /** @return static */ public function orWhereNotBinary() {}
    /** @return static */ public function whereNullSafeEquals() {}
    /** @return static */ public function orWhereNullSafeEquals() {}
    /** @return static */ public function orWhereBetweenColumns() {}
    /** @return static */ public function whereNotBetweenColumns() {}
    /** @return static */ public function orWhereNotBetweenColumns() {}
    /** @return static */ public function whereValueBetween() {}
    /** @return static */ public function orWhereValueBetween() {}
    /** @return static */ public function whereValueNotBetween() {}
    /** @return static */ public function orWhereValueNotBetween() {}
    /** @return static */ public function addNestedWhereQuery() {}
    /** @return static */ public function addWhereExistsQuery() {}
    /** @return static */ public function whereJsonOverlaps() {}
    /** @return static */ public function orWhereJsonOverlaps() {}
    /** @return static */ public function whereJsonDoesntOverlap() {}
    /** @return static */ public function orWhereJsonDoesntOverlap() {}
    /** @return static */ public function orWhereJsonContainsKey() {}
    /** @return static */ public function orWhereJsonDoesntContainKey() {}
    /** @return static */ public function orWhereJsonLength() {}
    /** @return static */ public function orWhereAll() {}
    /** @return static */ public function orWhereNone() {}
    /** @return static */ public function havingNested() {}
    /** @return static */ public function addNestedHavingQuery() {}
    /** @return static */ public function orHavingNull() {}
    /** @return static */ public function orHavingNotNull() {}
    /** @return static */ public function havingNotBetween() {}
    /** @return static */ public function orHavingBetween() {}
    /** @return static */ public function orHavingNotBetween() {}
    /** @return static */ public function orderByVectorDistance() {}
    /** @return static */ public function inOrderOf() {}
    /** @return static */ public function groupLimit() {}
    /** @return static */ public function lockForNoKeyUpdate() {}
    /** @return static */ public function timeout() {}
    /** @return static */ public function beforeQuery() {}
    /** @return static */ public function afterQuery() {}
    /** @return static */ public function setBindings() {}
    /** @return static */ public function addBinding() {}
    /** @return static */ public function fetchUsing() {}
    /** @return static */ public function cloneWithout() {}
    /** @return static */ public function cloneWithoutBindings() {}
    /** @return static */ public function dumpRawSql() {}
    /** @return static */ public function wherePast() {}
    /** @return static */ public function whereNowOrPast() {}
    /** @return static */ public function orWherePast() {}
    /** @return static */ public function orWhereNowOrPast() {}
    /** @return static */ public function whereFuture() {}
    /** @return static */ public function whereNowOrFuture() {}
    /** @return static */ public function orWhereFuture() {}
    /** @return static */ public function orWhereNowOrFuture() {}
    /** @return static */ public function whereToday() {}
    /** @return static */ public function whereBeforeToday() {}
    /** @return static */ public function whereTodayOrBefore() {}
    /** @return static */ public function whereAfterToday() {}
    /** @return static */ public function whereTodayOrAfter() {}
    /** @return static */ public function orWhereToday() {}
    /** @return static */ public function orWhereBeforeToday() {}
    /** @return static */ public function orWhereTodayOrBefore() {}
    /** @return static */ public function orWhereAfterToday() {}
    /** @return static */ public function orWhereTodayOrAfter() {}
    /** @return never */ public function dd() {}
    /** @return never */ public function ddRawSql() {}
    /** @return static */ public function groupBy() {}
    /** @return static */ public function groupByRaw() {}
    /** @return static */ public function having() {}
    /** @return static */ public function orHaving() {}
    /** @return static */ public function havingRaw() {}
    /** @return static */ public function orHavingRaw() {}
    /** @return static */ public function havingBetween() {}
    /** @return static */ public function havingNull() {}
    /** @return static */ public function havingNotNull() {}
    /** @return static */ public function orderBy() {}
    /** @return static */ public function orderByDesc() {}
    /** @return static */ public function orderByRaw() {}
    /** @return static */ public function latest() {}
    /** @return static */ public function oldest() {}
    /** @return static */ public function inRandomOrder() {}
    /** @return static */ public function reorder() {}
    /** @return static */ public function reorderDesc() {}
    /** @return static */ public function skip() {}
    /** @return static */ public function offset() {}
    /** @return static */ public function take() {}
    /** @return static */ public function limit() {}
    /** @return static */ public function forPage() {}
    /** @return static */ public function forPageBeforeId() {}
    /** @return static */ public function forPageAfterId() {}
    /** @return static */ public function union() {}
    /** @return static */ public function unionAll() {}
    /** @return static */ public function lock() {}
    /** @return static */ public function lockForUpdate() {}
    /** @return static */ public function sharedLock() {}
    /** @return static */ public function useWritePdo() {}
    /** @return static */ public function useIndex() {}
    /** @return static */ public function forceIndex() {}
    /** @return static */ public function mergeBindings() {}
    /** @return static */ public function clone() {}
    /** @return static */ public function dump() {}
    /**
     * @param callable(static): mixed $callback
     * @return static
     */
    public function tap($callback) {}
    /**
     * @param (callable(static, mixed): mixed)|null $callback
     * @param (callable(static, mixed): mixed)|null $default
     * @return static
     */
    public function when($value = null, $callback = null, $default = null) {}
    /**
     * @param (callable(static, mixed): mixed)|null $callback
     * @param (callable(static, mixed): mixed)|null $default
     * @return static
     */
    public function unless($value = null, $callback = null, $default = null) {}
    public function exists(): bool {}
    public function doesntExist(): bool {}
    public function count(): int {}
    /** @return int|float|string|null */ public function min() {}
    /** @return int|float|string|null */ public function max() {}
    /** @return int|float|string|null */ public function sum() {}
    /** @return int|float|string|null */ public function avg() {}
    /** @return int|float|string|null */ public function average() {}
    public function toSql(): string {}
    public function toRawSql(): string {}
    public function insert(): bool {}
    /** @return int */ public function insertGetId() {}
    public function insertOrIgnore(): int {}
    public function insertUsing(): int {}
    public function update(): int {}
    public function upsert(): int {}
    public function increment(): int {}
    public function decrement(): int {}
    /** @return int|bool|null */ public function delete() {}
    /** @return \Illuminate\Support\Collection<array-key, mixed> */ public function pluck() {}
}

/**
 * What all collections answer to.
 *
 * @template TKey
 * @template TValue
 * @property-read \Illuminate\Support\HigherOrderCollectionProxy<TValue> $average
 * @property-read \Illuminate\Support\HigherOrderCollectionProxy<TValue> $avg
 * @property-read \Illuminate\Support\HigherOrderCollectionProxy<TValue> $contains
 * @property-read \Illuminate\Support\HigherOrderCollectionProxy<TValue> $doesntContain
 * @property-read \Illuminate\Support\HigherOrderCollectionProxy<TValue> $each
 * @property-read \Illuminate\Support\HigherOrderCollectionProxy<TValue> $every
 * @property-read \Illuminate\Support\HigherOrderCollectionProxy<TValue> $filter
 * @property-read \Illuminate\Support\HigherOrderCollectionProxy<TValue> $first
 * @property-read \Illuminate\Support\HigherOrderCollectionProxy<TValue> $flatMap
 * @property-read \Illuminate\Support\HigherOrderCollectionProxy<TValue> $groupBy
 * @property-read \Illuminate\Support\HigherOrderCollectionProxy<TValue> $keyBy
 * @property-read \Illuminate\Support\HigherOrderCollectionProxy<TValue> $last
 * @property-read \Illuminate\Support\HigherOrderCollectionProxy<TValue> $map
 * @property-read \Illuminate\Support\HigherOrderCollectionProxy<TValue> $max
 * @property-read \Illuminate\Support\HigherOrderCollectionProxy<TValue> $min
 * @property-read \Illuminate\Support\HigherOrderCollectionProxy<TValue> $partition
 * @property-read \Illuminate\Support\HigherOrderCollectionProxy<TValue> $reject
 * @property-read \Illuminate\Support\HigherOrderCollectionProxy<TValue> $skipUntil
 * @property-read \Illuminate\Support\HigherOrderCollectionProxy<TValue> $skipWhile
 * @property-read \Illuminate\Support\HigherOrderCollectionProxy<TValue> $some
 * @property-read \Illuminate\Support\HigherOrderCollectionProxy<TValue> $sortBy
 * @property-read \Illuminate\Support\HigherOrderCollectionProxy<TValue> $sortByDesc
 * @property-read \Illuminate\Support\HigherOrderCollectionProxy<TValue> $sum
 * @property-read \Illuminate\Support\HigherOrderCollectionProxy<TValue> $takeUntil
 * @property-read \Illuminate\Support\HigherOrderCollectionProxy<TValue> $takeWhile
 * @property-read \Illuminate\Support\HigherOrderCollectionProxy<TValue> $unique
 * @property-read \Illuminate\Support\HigherOrderCollectionProxy<TValue> $unless
 * @property-read \Illuminate\Support\HigherOrderCollectionProxy<TValue> $when
 */
trait Collects
{
    /** @return array<TKey, TValue> */ public function all() {}
    /**
     * @param (callable(TValue, TKey): mixed)|null $callback
     * @return TValue|null
     */
    public function first($callback = null, $default = null) {}
    /**
     * @param (callable(TValue, TKey): mixed)|null $callback
     * @return TValue|null
     */
    public function last($callback = null, $default = null) {}
    /**
     * @param (callable(TValue, TKey): mixed)|string $key
     * @return TValue
     */
    public function firstOrFail($key = null) {}
    /**
     * @param (callable(TValue, TKey): mixed)|string $key
     * @return TValue|null
     */
    public function firstWhere($key) {}
    /**
     * @param (callable(TValue, TKey): mixed)|string $key
     * @return TValue
     */
    public function sole($key = null) {}
    /** @return TValue|null */ public function get($key, $default = null) {}
    /** @return ($number is null ? TValue : static) */ public function random($number = null) {}
    /** @return ($count is null ? TValue|null : static) */ public function pop($count = null) {}
    /** @return ($count is null ? TValue|null : static) */ public function shift($count = null) {}
    /** @return TValue|null */ public function pull($key, $default = null) {}
    /**
     * @param callable(TValue, TKey): mixed $callback
     * @return static
     */
    public function each($callback) {}
    /**
     * @param (callable(TValue, TKey): mixed)|null $callback
     * @return static
     */
    public function filter($callback = null) {}
    /**
     * @param (callable(TValue, TKey): mixed)|string|array|null $callback
     * @return static
     */
    public function reject($callback = true) {}
    /**
     * @param (callable(TValue, TKey): mixed)|string $key
     * @return static
     */
    public function where($key) {}
    /** @return static */ public function whereStrict() {}
    /** @return static */ public function whereIn() {}
    /** @return static */ public function whereInStrict() {}
    /** @return static */ public function whereNotIn() {}
    /** @return static */ public function whereNotInStrict() {}
    /** @return static */ public function whereNull() {}
    /** @return static */ public function whereNotNull() {}
    /** @return static */ public function whereBetween() {}
    /**
     * @template T
     * @param class-string<T> $type
     * @return static<TKey, T>
     */
    public function whereInstanceOf($type) {}
    /**
     * @param (callable(TValue, TValue): mixed)|int|null $callback
     * @return static
     */
    public function sort($callback = null) {}
    /**
     * @param (callable(TValue, TKey): mixed)|string|array|null $callback
     * @return static
     */
    public function sortBy($callback) {}
    /**
     * @param (callable(TValue, TKey): mixed)|string|array|null $callback
     * @return static
     */
    public function sortByDesc($callback) {}
    /** @return static */ public function sortDesc() {}
    /** @return static */ public function sortKeys() {}
    /** @return static */ public function sortKeysDesc() {}
    /**
     * @param (callable(TValue, TKey): mixed)|string|array|null $key
     * @return static
     */
    public function unique($key = null) {}
    /** @return static */ public function values() {}
    /** @return static */ public function reverse() {}
    /** @return static */ public function shuffle() {}
    /** @return static */ public function take() {}
    /** @return static */ public function skip() {}
    /**
     * @param (callable(TValue, TKey): mixed)|string|array|null $value
     * @return static
     */
    public function takeUntil($value) {}
    /**
     * @param (callable(TValue, TKey): mixed)|string|array|null $value
     * @return static
     */
    public function takeWhile($value) {}
    /**
     * @param (callable(TValue, TKey): mixed)|string|array|null $value
     * @return static
     */
    public function skipUntil($value) {}
    /**
     * @param (callable(TValue, TKey): mixed)|string|array|null $value
     * @return static
     */
    public function skipWhile($value) {}
    /** @return static */ public function slice() {}
    /** @return static */ public function nth() {}
    /** @return static */ public function forPage() {}
    /** @return static */ public function only() {}
    /** @return static */ public function except() {}
    /** @return static */ public function diff() {}
    /** @return static */ public function diffKeys() {}
    /** @return static */ public function intersect() {}
    /** @return static */ public function intersectByKeys() {}
    /** @return static */ public function push() {}
    /** @return static */ public function put() {}
    /** @return static */ public function prepend() {}
    /** @return static */ public function forget() {}
    /** @return static */ public function splice() {}
    /** @return static */ public function diffUsing() {}
    /** @return static */ public function diffAssoc() {}
    /** @return static */ public function diffAssocUsing() {}
    /** @return static */ public function diffKeysUsing() {}
    /** @return static */ public function duplicates() {}
    /** @return static */ public function duplicatesStrict() {}
    /** @return static */ public function intersectUsing() {}
    /** @return static */ public function intersectAssoc() {}
    /** @return static */ public function intersectAssocUsing() {}
    /** @return static */ public function unshift() {}
    /** @return static */ public function replace() {}
    /** @return static */ public function replaceRecursive() {}
    /** @return static */ public function multiply() {}
    /** @return static */ public function sortKeysUsing() {}
    /** @return static */ public function uniqueStrict() {}
    /** @return static */ public function eachSpread() {}
    /** @return static<int, static> */ public function splitIn() {}
    /** @return static<int, static> */ public function sliding() {}
    /** @return static<int, static> */ public function chunkBy() {}
    /**
     * @param callable(TValue, TKey, static): mixed $callback
     * @return static<int, static>
     */
    public function chunkWhile($callback) {}
    /** @return TValue|null */ public function before() {}
    /** @return TValue|null */ public function after() {}
    /**
     * @template T
     * @param class-string<T>|array $type
     * @return static<TKey, T>
     */
    public function ensure($type) {}
    /**
     * @template T
     * @param class-string<T> $class
     * @return T
     */
    public function pipeInto($class) {}
    /**
     * @template T
     * @param callable(TValue, TKey): array<T> $callback
     * @return static<array-key, static<int, T>>
     */
    public function mapToGroups($callback) {}
    /**
     * @template T
     * @param callable(static): T $callback
     * @param (callable(static): T)|null $default
     * @return static|T
     */
    public function whenEmpty($callback, $default = null) {}
    /**
     * @template T
     * @param callable(static): T $callback
     * @param (callable(static): T)|null $default
     * @return static|T
     */
    public function whenNotEmpty($callback, $default = null) {}
    /**
     * @param callable(static): mixed $callback
     * @return static
     */
    public function tap($callback) {}
    /**
     * @template T
     * @param callable(TValue, TKey): T $callback
     * @return static<TKey, T>
     */
    public function map($callback) {}
    /**
     * @template T
     * @param class-string<T> $class
     * @return static<TKey, T>
     */
    public function mapInto($class) {}
    /**
     * @template T
     * @param callable(TValue, TKey): (\Illuminate\Support\Collection<mixed, T>|array<T>) $callback
     * @return static<int, T>
     */
    public function flatMap($callback) {}
    /**
     * @template T
     * @param callable(TValue, TKey): array<T> $callback
     * @return static<array-key, T>
     */
    public function mapWithKeys($callback) {}
    /**
     * @param (callable(TValue, TKey): mixed)|string|array|null $keyBy
     * @return static<array-key, TValue>
     */
    public function keyBy($keyBy) {}
    /**
     * @param (callable(TValue, TKey): mixed)|string|array|null $groupBy
     * @return static<array-key, static>
     */
    public function groupBy($groupBy) {}
    /**
     * @param (callable(TValue, TKey): mixed)|string|array|null $key
     * @return static<int, static>
     */
    public function partition($key) {}
    /** @return static<int, static> */ public function chunk() {}
    /** @return static<int, static> */ public function split() {}
    /** @param (callable(TValue, TKey): mixed)|string|array|null $key */ public function contains($key): bool {}
    /** @param (callable(TValue, TKey): mixed)|string|array|null $key */ public function doesntContain($key): bool {}
    /** @param (callable(TValue, TKey): mixed)|string|array|null $key */ public function some($key): bool {}
    /** @param (callable(TValue, TKey): mixed)|string|array|null $key */ public function every($key): bool {}
    /**
     * @param (callable(TValue, TKey): mixed)|string|array|null $value
     * @return int|string|false
     */
    public function search($value) {}
    /**
     * @param (callable(TValue): mixed)|string|null $callback
     * @return int|float|string|null
     */
    public function sum($callback = null) {}
    /** @param (callable(TValue): mixed)|string|null $callback */ public function max($callback = null) {}
    /** @param (callable(TValue): mixed)|string|null $callback */ public function min($callback = null) {}
    /**
     * @param (callable(TValue): mixed)|string|null $callback
     * @return int|float|string|null
     */
    public function avg($callback = null) {}
    /**
     * @template T
     * @param callable(T, TValue, TKey): T $callback
     * @param T $initial
     * @return T
     */
    public function reduce($callback, $initial = null) {}
    /**
     * @template T
     * @param callable(static): T $callback
     * @return T
     */
    public function pipe($callback) {}
    /**
     * @template T
     * @param (callable(static, mixed): T)|null $callback
     * @param (callable(static, mixed): T)|null $default
     * @return static|T
     */
    public function when($value = null, $callback = null, $default = null) {}
    /**
     * @template T
     * @param (callable(static, mixed): T)|null $callback
     * @param (callable(static, mixed): T)|null $default
     * @return static|T
     */
    public function unless($value = null, $callback = null, $default = null) {}
    /** @return \Illuminate\Support\Collection<array-key, mixed> */ public function pluck() {}
    /** @return \Illuminate\Support\Collection<int, TKey> */ public function keys() {}
    /** @return \Illuminate\Support\Collection<TKey, TValue> */ public function collect() {}
    public function count(): int {}
    public function has(): bool {}
    public function isEmpty(): bool {}
    public function isNotEmpty(): bool {}
    public function implode(): string {}
    /** @return array<TKey, mixed> */ public function toArray() {}
    /** @return string */ public function toJson() {}
}

/** Relations to one model. */
trait Defaults
{
    /** @return static */ public function withDefault($callback = true) {}
}

/**
 * Relations that can make models.
 *
 * @template TRelated
 */
trait Makes
{
    /** @return TRelated */ public function make($attributes = []) {}
    /** @return TRelated */ public function create($attributes = []) {}
    /** @return TRelated */ public function createQuietly($attributes = []) {}
    /** @return TRelated */ public function forceCreate($attributes = []) {}
    /** @return TRelated|false */ public function save($model) {}
    /** @return TRelated|false */ public function saveQuietly($model) {}
    /** @return laravel-collection<TRelated> */ public function createMany($records) {}
    /** @return laravel-collection<TRelated> */ public function createManyQuietly($records) {}
    /** @return laravel-collection<TRelated> */ public function makeMany($records) {}
    /** @return TRelated */ public function firstOrNew() {}
    /** @return TRelated */ public function firstOrCreate() {}
    /** @return TRelated */ public function createOrFirst() {}
    /** @return TRelated */ public function updateOrCreate() {}
    /** @return TRelated */ public function restoreOrCreate() {}
    /** @return TRelated */ public function createOrRestore() {}
    /** @return laravel-collection<TRelated> */ public function forceCreateMany($records) {}
}

}

namespace Illuminate\Database {

class Connection
{
    /** @return \Illuminate\Database\Query\Builder */ public function table($table, $as = null) {}
    /** @return \Illuminate\Database\Query\Builder */ public function query() {}
    /** @return array<int, \stdClass> */ public function select($query) {}
    /** @return \stdClass|null */ public function selectOne($query) {}
    /**
     * @template T
     * @param callable(static): T $callback
     * @return T
     */
    public function transaction($callback, $attempts = 1) {}
}

}

namespace Illuminate\Database\Query {

class Builder implements \Illuminate\Contracts\Database\Query\Builder
{
    use \Frigg\Laravel\Queries;
    /** @return \stdClass|null */ public function first() {}
    /** @return \stdClass|null */ public function find() {}
    /** @return \stdClass */ public function sole() {}
    /** @return \Illuminate\Support\Collection<int, \stdClass> */ public function get() {}
    /** @return \Illuminate\Support\LazyCollection<int, \stdClass> */ public function cursor() {}
    /** @return \Illuminate\Support\LazyCollection<int, \stdClass> */ public function lazy() {}
    /** @return \Illuminate\Support\LazyCollection<int, \stdClass> */ public function lazyById() {}
    /** @return \Illuminate\Support\LazyCollection<int, \stdClass> */ public function lazyByIdDesc() {}
    /** @param callable(\Illuminate\Support\Collection<int, \stdClass>, int): mixed $callback */ public function chunk($count, $callback): bool {}
    /** @param callable(\Illuminate\Support\Collection<int, \stdClass>, int): mixed $callback */ public function chunkById($count, $callback): bool {}
    /** @param callable(\Illuminate\Support\Collection<int, \stdClass>, int): mixed $callback */ public function chunkByIdDesc($count, $callback): bool {}
    /** @param callable(\stdClass, int): mixed $callback */ public function each($callback): bool {}
    /** @param callable(\stdClass, int): mixed $callback */ public function eachById($callback): bool {}
    /** @return static */ public function newQuery() {}
    public function truncate(): void {}
}

class JoinClause extends Builder {}

}

namespace Illuminate\Database\Eloquent {

/**
 * @template TModel
 */
class Builder implements \Illuminate\Contracts\Database\Eloquent\Builder
{
    use \Frigg\Laravel\Queries;
    /** @return static */ public function with() {}
    /** @return static */ public function without() {}
    /** @return static */ public function withOnly() {}
    /** @return static */ public function withCount() {}
    /** @return static */ public function withMax() {}
    /** @return static */ public function withMin() {}
    /** @return static */ public function withSum() {}
    /** @return static */ public function withAvg() {}
    /** @return static */ public function withExists() {}
    /** @return static */ public function withAggregate() {}
    /** @return static */ public function withCasts() {}
    /** @return static */ public function withGlobalScope() {}
    /** @return static */ public function withoutGlobalScope() {}
    /** @return static */ public function withoutGlobalScopes() {}
    /** @return static */ public function withoutEagerLoads() {}
    /** @return static */ public function withTrashed() {}
    /** @return static */ public function withoutTrashed() {}
    /** @return static */ public function onlyTrashed() {}
    /** @return static */ public function scopes() {}
    /** @return static */ public function applyScopes() {}
    /** @return static */ public function whereKey() {}
    /** @return static */ public function whereKeyNot() {}
    /**
     * @param (callable(Builder<mixed>): mixed)|null $callback
     * @return static
     */
    public function has($relation, $operator = null, $count = null, $boolean = null, $callback = null) {}
    /** @return static */ public function orHas() {}
    /** @return static */ public function doesntHave() {}
    /** @return static */ public function orDoesntHave() {}
    /** @return static */ public function hasMorph() {}
    /** @return static */ public function doesntHaveMorph() {}
    /**
     * @param (callable(Builder<mixed>): mixed)|null $callback
     * @return static
     */
    public function whereHas($relation, $callback = null) {}
    /**
     * @param (callable(Builder<mixed>): mixed)|null $callback
     * @return static
     */
    public function withWhereHas($relation, $callback = null) {}
    /**
     * @param (callable(Builder<mixed>): mixed)|null $callback
     * @return static
     */
    public function orWhereHas($relation, $callback = null) {}
    /**
     * @param (callable(Builder<mixed>): mixed)|null $callback
     * @return static
     */
    public function whereDoesntHave($relation, $callback = null) {}
    /**
     * @param (callable(Builder<mixed>): mixed)|null $callback
     * @return static
     */
    public function orWhereDoesntHave($relation, $callback = null) {}
    /**
     * @param (callable(Builder<mixed>, string): mixed)|null $callback
     * @return static
     */
    public function whereHasMorph($relation, $types, $callback = null) {}
    /**
     * @param (callable(Builder<mixed>, string): mixed)|null $callback
     * @return static
     */
    public function orWhereHasMorph($relation, $types, $callback = null) {}
    /**
     * @param (callable(Builder<mixed>, string): mixed)|null $callback
     * @return static
     */
    public function whereDoesntHaveMorph($relation, $types, $callback = null) {}
    /** @return static */ public function whereRelation() {}
    /** @return static */ public function orWhereRelation() {}
    /** @return static */ public function whereDoesntHaveRelation() {}
    /** @return static */ public function whereMorphRelation() {}
    /** @return static */ public function whereMorphedTo() {}
    /** @return static */ public function orWhereMorphedTo() {}
    /** @return static */ public function whereBelongsTo() {}
    /** @return static */ public function orWhereBelongsTo() {}
    /** @return static */ public function whereAttachedTo() {}
    /** @return static */ public function orWhereAttachedTo() {}
    /** @return static */ public function orWhereKey() {}
    /** @return static */ public function orWhereKeyNot() {}
    /** @return static */ public function withoutGlobalScopesExcept() {}
    /** @return static */ public function withAttributes() {}
    /** @return static */ public function setQuery() {}
    /** @return static */ public function setEagerLoads() {}
    /** @return static */ public function withoutEagerLoad() {}
    /** @return static */ public function onClone() {}
    /** @return static */ public function orHasMorph() {}
    /** @return static */ public function orDoesntHaveMorph() {}
    /** @return static */ public function orWhereDoesntHaveMorph() {}
    /** @return static */ public function withWhereRelation() {}
    /** @return static */ public function orWhereDoesntHaveRelation() {}
    /** @return static */ public function orWhereMorphRelation() {}
    /** @return static */ public function whereMorphDoesntHaveRelation() {}
    /** @return static */ public function orWhereMorphDoesntHaveRelation() {}
    /** @return static */ public function whereNotMorphedTo() {}
    /** @return static */ public function orWhereNotMorphedTo() {}
    /** @return static */ public function mergeConstraintsFrom() {}
    /**
     * @template T
     * @param (callable(): T)|null $callback
     * @return TModel|T
     */
    public function firstOr($columns = [], $callback = null) {}
    /** @return ($id is array|\Illuminate\Contracts\Support\Arrayable ? laravel-collection<TModel> : TModel|null) */ public function find($id) {}
    /** @return ($id is array|\Illuminate\Contracts\Support\Arrayable ? laravel-collection<TModel> : TModel) */ public function findOrFail($id) {}
    /** @return ($id is array|\Illuminate\Contracts\Support\Arrayable ? laravel-collection<TModel> : TModel) */ public function findOrNew($id) {}
    /** @return laravel-collection<TModel> */ public function findMany() {}
    /** @return TModel */ public function findSole() {}
    /** @return TModel|null */ public function first() {}
    /** @return TModel */ public function firstOrFail() {}
    /** @return TModel */ public function firstOrNew() {}
    /** @return TModel */ public function firstOrCreate() {}
    /** @return TModel */ public function createOrFirst() {}
    /** @return TModel */ public function updateOrCreate() {}
    /** @return TModel */ public function incrementOrCreate() {}
    /** @return TModel|null */ public function firstWhere() {}
    /** @return TModel */ public function sole() {}
    /** @return laravel-collection<TModel> */ public function get() {}
    /** @return array<int, TModel> */ public function getModels() {}
    /** @return laravel-collection<TModel> */ public function hydrate() {}
    /** @return laravel-collection<TModel> */ public function fromQuery() {}
    /** @return TModel */ public function make() {}
    /** @return TModel */ public function create() {}
    /** @return TModel */ public function createQuietly() {}
    /** @return TModel */ public function forceCreate() {}
    /** @return TModel */ public function forceCreateQuietly() {}
    /** @return TModel */ public function newModelInstance() {}
    /** @return TModel */ public function getModel() {}
    /** @return static */ public function setModel() {}
    /** @return \Illuminate\Support\LazyCollection<int, TModel> */ public function cursor() {}
    /** @return \Illuminate\Support\LazyCollection<int, TModel> */ public function lazy() {}
    /** @return \Illuminate\Support\LazyCollection<int, TModel> */ public function lazyById() {}
    /** @return \Illuminate\Support\LazyCollection<int, TModel> */ public function lazyByIdDesc() {}
    /** @param callable(laravel-collection<TModel>, int): mixed $callback */ public function chunk($count, $callback): bool {}
    /** @param callable(laravel-collection<TModel>, int): mixed $callback */ public function chunkById($count, $callback): bool {}
    /** @param callable(laravel-collection<TModel>, int): mixed $callback */ public function chunkByIdDesc($count, $callback): bool {}
    /**
     * @template T
     * @param callable(TModel): T $callback
     * @return \Illuminate\Support\Collection<int, T>
     */
    public function chunkMap($callback) {}
    /** @param callable(TModel, int): mixed $callback */ public function each($callback): bool {}
    /** @param callable(TModel, int): mixed $callback */ public function eachById($callback): bool {}
    /** @return \Illuminate\Pagination\LengthAwarePaginator<int, TModel> */ public function paginate() {}
    /** @return \Illuminate\Pagination\Paginator<int, TModel> */ public function simplePaginate() {}
    /** @return \Illuminate\Pagination\CursorPaginator<int, TModel> */ public function cursorPaginate() {}
    /** @return \Illuminate\Database\Query\Builder */ public function getQuery() {}
    /** @return \Illuminate\Database\Query\Builder */ public function toBase() {}
    /** @return int|bool|null */ public function forceDelete() {}
    /** @return int|bool|null */ public function restore() {}
    public function __call($method, $parameters) { return $this; }
}

/**
 * @template TKey
 * @template TModel
 * @extends \Illuminate\Support\Collection<TKey, TModel>
 */
class Collection extends \Illuminate\Support\Collection
{
    /** @return ($key is array|\Illuminate\Contracts\Support\Arrayable ? static : TModel|null) */ public function find($key) {}
    /** @return ($key is array|\Illuminate\Contracts\Support\Arrayable ? static : TModel) */ public function findOrFail($key) {}
    /** @return static */ public function load() {}
    /** @return static */ public function loadMissing() {}
    /** @return static */ public function loadCount() {}
    /** @return static */ public function loadMax() {}
    /** @return static */ public function loadMin() {}
    /** @return static */ public function loadSum() {}
    /** @return static */ public function loadAvg() {}
    /** @return static */ public function loadExists() {}
    /** @return static */ public function loadMorph() {}
    /** @return static */ public function loadMorphCount() {}
    /** @return static */ public function fresh() {}
    /** @return static */ public function loadAggregate() {}
    /** @return static */ public function mergeHidden() {}
    /** @return static */ public function mergeVisible() {}
    /** @return static */ public function withoutAppends() {}
    /** @return static */ public function withRelationshipAutoloading() {}
    /** @return array<array-key, TModel> */ public function getDictionary() {}
    /** @return static */ public function append() {}
    /** @return static */ public function makeHidden() {}
    /** @return static */ public function makeVisible() {}
    /** @return static */ public function setVisible() {}
    /** @return static */ public function setHidden() {}
    /** @return array<int, int|string> */ public function modelKeys() {}
    /** @return laravel-builder<TModel> */ public function toQuery() {}
    /** @return \Illuminate\Support\Collection<TKey, TModel> */ public function toBase() {}
}

/**
 * @mixin laravel-builder<static>
 */
abstract class Model implements \ArrayAccess, \JsonSerializable, \Illuminate\Contracts\Broadcasting\HasBroadcastChannel, \Illuminate\Contracts\Queue\QueueableEntity, \Illuminate\Contracts\Routing\UrlRoutable, \Illuminate\Contracts\Support\Arrayable, \Illuminate\Contracts\Support\Jsonable
{
    /** @var bool */ public $exists = false;
    /** @var bool */ public $wasRecentlyCreated = false;
    /** @var bool */ public $timestamps = true;
    /** @return laravel-builder<static> */ public static function query() {}
    /** @return laravel-builder<static> */ public static function on() {}
    /** @return laravel-builder<static> */ public static function onWriteConnection() {}
    /** @return laravel-builder<static> */ public static function with() {}
    /** @return laravel-collection<static> */ public static function all() {}
    /** @return int */ public static function destroy() {}
    /** @return laravel-builder<static> */ public function newQuery() {}
    /** @return laravel-builder<static> */ public function newModelQuery() {}
    /** @return laravel-builder<static> */ public function newQueryWithoutRelationships() {}
    /** @return laravel-builder<static> */ public function newQueryWithoutScopes() {}
    /** @return laravel-builder<static> */ public function newQueryWithoutScope() {}
    /** @return laravel-collection<static> */ public function newCollection() {}
    /** @return static */ public function newInstance() {}
    /** @return static */ public function newFromBuilder() {}
    /** @return static */ public function replicate() {}
    /** @return static */ public function replicateQuietly() {}
    /** @return static|null */ public function fresh() {}
    /** @return static */ public function refresh() {}
    /** @return static */ public function fill() {}
    /** @return static */ public function forceFill() {}
    /** @return static */ public function load() {}
    /** @return static */ public function loadMissing() {}
    /** @return static */ public function loadCount() {}
    /** @return static */ public function loadMax() {}
    /** @return static */ public function loadMin() {}
    /** @return static */ public function loadSum() {}
    /** @return static */ public function loadAvg() {}
    /** @return static */ public function loadExists() {}
    /** @return static */ public function loadMorph() {}
    /** @return static */ public function append() {}
    /** @return static */ public function setAppends() {}
    /** @return static */ public function makeHidden() {}
    /** @return static */ public function makeVisible() {}
    /** @return static */ public function setHidden() {}
    /** @return static */ public function setVisible() {}
    /** @return static */ public function mergeCasts() {}
    /** @return static */ public function setConnection() {}
    /** @return static */ public function setTable() {}
    /** @return static */ public function setKeyName() {}
    /** @return static */ public function setPerPage() {}
    /** @return static */ public function setRelation() {}
    /** @return static */ public function setRelations() {}
    /** @return static */ public function unsetRelation() {}
    /** @return static */ public function withoutRelations() {}
    /** @return static */ public function setRawAttributes() {}
    /** @return static */ public function syncOriginal() {}
    /** @return static */ public function syncChanges() {}
    /** @return static */ public function setTouchedRelations() {}
    /** @return static */ public function loadAggregate() {}
    /** @return static */ public function loadMorphAggregate() {}
    /** @return static */ public function loadMorphCount() {}
    /** @return static */ public function loadMorphMax() {}
    /** @return static */ public function loadMorphMin() {}
    /** @return static */ public function loadMorphSum() {}
    /** @return static */ public function loadMorphAvg() {}
    /** @return static */ public function refreshForUpdate() {}
    /** @return static */ public function setKeyType() {}
    /** @return static */ public function setIncrementing() {}
    /** @return static */ public function setDateFormat() {}
    /** @return static */ public function syncOriginalAttribute() {}
    /** @return static */ public function syncOriginalAttributes() {}
    /** @return static */ public function discardChanges() {}
    /** @return static */ public function mergeAppends() {}
    /** @return static */ public function withoutAppends() {}
    /** @return static */ public function setObservableEvents() {}
    /** @return static */ public function autoloadRelationsUsing() {}
    /** @return static */ public function withRelationshipAutoloading() {}
    /** @return static */ public function withoutRelation() {}
    /** @return static */ public function unsetRelations() {}
    /** @return static */ public function updateTimestamps() {}
    /** @return static */ public function setCreatedAt() {}
    /** @return static */ public function setUpdatedAt() {}
    /** @return static */ public function mergeHidden() {}
    /** @return static */ public function mergeVisible() {}
    /** @return static */ public function makeVisibleIf() {}
    /** @return static */ public function makeHiddenIf() {}
    /** @return static */ public function fillable() {}
    /** @return static */ public function mergeFillable() {}
    /** @return static */ public function mergeGuarded() {}
    public function save(): bool {}
    public function saveQuietly(): bool {}
    public function saveOrFail(): bool {}
    public function push(): bool {}
    public function pushQuietly(): bool {}
    public function update(): bool {}
    public function updateQuietly(): bool {}
    public function updateOrFail(): bool {}
    /** @return bool|null */ public function delete() {}
    /** @return bool|null */ public function deleteQuietly() {}
    /** @return bool|null */ public function deleteOrFail() {}
    /** @return bool|null */ public function forceDelete() {}
    public function touch(): bool {}
    public function touchQuietly(): bool {}
    /** @return int */ public function increment() {}
    /** @return int */ public function decrement() {}
    public function is(): bool {}
    public function isNot(): bool {}
    public function isDirty(): bool {}
    public function isClean(): bool {}
    public function wasChanged(): bool {}
    public function relationLoaded(): bool {}
    public function hasCast(): bool {}
    /** @return array<string, mixed> */ public function getAttributes() {}
    /** @return array<string, mixed> */ public function attributesToArray() {}
    /** @return array<string, mixed> */ public function toArray() {}
    /** @return array<string, mixed> */ public function only() {}
    /** @return array<string, mixed> */ public function getChanges() {}
    /** @return array<string, mixed> */ public function getDirty() {}
    /** @return array<string, mixed> */ public function getRelations() {}
    public function getAttribute($key) {}
    public function getAttributeValue($key) {}
    public function getRawOriginal($key = null) {}
    public function getOriginal($key = null) {}
    public function getRelation($relation) {}
    public function getRelationValue($key) {}
    public function setAttribute($key, $value) {}
    public function getKey() {}
    public function getRouteKey() {}
    /** @return string */ public function getKeyName() {}
    /** @return string */ public function getKeyType() {}
    /** @return string */ public function getTable() {}
    /** @return string */ public function getForeignKey() {}
    /** @return string */ public function getMorphClass() {}
    /** @return string */ public function getRouteKeyName() {}
    /** @return string */ public function qualifyColumn() {}
    /** @return string */ public function toJson() {}
    /** @return static|null */ public function resolveRouteBinding($value, $field = null) {}
    /**
     * @template T
     * @param callable(): T $callback
     * @return T
     */
    public static function withoutEvents($callback) {}
    /**
     * @template T
     * @param callable(): T $callback
     * @return T
     */
    public static function withoutTimestamps($callback) {}
    /**
     * @template T
     * @param callable(): T $callback
     * @return T
     */
    public static function unguarded($callback) {}
    /**
     * @param (callable(laravel-builder<static>): mixed)|string|array|null $scope
     * @param (callable(laravel-builder<static>): mixed)|string|array|null $implementation
     */
    public static function addGlobalScope($scope, $implementation = null) {}
    /** @param callable(static): mixed $callback */ public static function retrieved($callback) {}
    /** @param callable(static): mixed $callback */ public static function creating($callback) {}
    /** @param callable(static): mixed $callback */ public static function created($callback) {}
    /** @param callable(static): mixed $callback */ public static function updating($callback) {}
    /** @param callable(static): mixed $callback */ public static function updated($callback) {}
    /** @param callable(static): mixed $callback */ public static function saving($callback) {}
    /** @param callable(static): mixed $callback */ public static function saved($callback) {}
    /** @param callable(static): mixed $callback */ public static function deleting($callback) {}
    /** @param callable(static): mixed $callback */ public static function deleted($callback) {}
    /** @param callable(static): mixed $callback */ public static function replicating($callback) {}
    /**
     * @template T
     * @param class-string<T> $related
     * @return Relations\HasOne<T, static>
     */
    public function hasOne($related) {}
    /**
     * @template T
     * @param class-string<T> $related
     * @return Relations\HasMany<T, static>
     */
    public function hasMany($related) {}
    /**
     * @template T
     * @param class-string<T> $related
     * @return Relations\BelongsTo<T, static>
     */
    public function belongsTo($related) {}
    /**
     * @template T
     * @param class-string<T> $related
     * @return Relations\BelongsToMany<T, static>
     */
    public function belongsToMany($related) {}
    /**
     * @template T
     * @template TThrough
     * @param class-string<T> $related
     * @param class-string<TThrough> $through
     * @return Relations\HasOneThrough<T, TThrough, static>
     */
    public function hasOneThrough($related, $through) {}
    /**
     * @template T
     * @template TThrough
     * @param class-string<T> $related
     * @param class-string<TThrough> $through
     * @return Relations\HasManyThrough<T, TThrough, static>
     */
    public function hasManyThrough($related, $through) {}
    /**
     * @template T
     * @param class-string<T> $related
     * @return Relations\MorphOne<T, static>
     */
    public function morphOne($related) {}
    /**
     * @template T
     * @param class-string<T> $related
     * @return Relations\MorphMany<T, static>
     */
    public function morphMany($related) {}
    /** @return Relations\MorphTo<mixed, static> */ public function morphTo() {}
    /**
     * @template T
     * @param class-string<T> $related
     * @return Relations\MorphToMany<T, static>
     */
    public function morphToMany($related) {}
    /**
     * @template T
     * @param class-string<T> $related
     * @return Relations\MorphToMany<T, static>
     */
    public function morphedByMany($related) {}
    public function __call($method, $parameters) {}
    public static function __callStatic($method, $parameters) {}
    public function __get($key) {}
    public function __set($key, $value) {}
}

trait SoftDeletes
{
    /** @return bool|null */ public function forceDelete() {}
    /** @return bool|null */ public function forceDeleteQuietly() {}
    public function restore(): bool {}
    public function restoreQuietly(): bool {}
    public function trashed(): bool {}
    public function isForceDeleting(): bool {}
    /** @param callable(static): mixed $callback */ public static function softDeleted($callback) {}
    /** @param callable(static): mixed $callback */ public static function restoring($callback) {}
    /** @param callable(static): mixed $callback */ public static function restored($callback) {}
    /** @param callable(static): mixed $callback */ public static function forceDeleting($callback) {}
    /** @param callable(static): mixed $callback */ public static function forceDeleted($callback) {}
}

/** @template TBuilder */
trait HasBuilder {}

/** @template TCollection */
trait HasCollection {}

}

namespace Illuminate\Database\Eloquent\Casts {

/**
 * @template TGet
 * @template TSet
 */
class Attribute
{
    /**
     * @param (callable(mixed, array<string, mixed>): TGet)|null $get
     * @param (callable(mixed, array<string, mixed>): TSet)|null $set
     */
    public function __construct($get = null, $set = null) {}
    /**
     * @template T
     * @template TOther
     * @param (callable(mixed, array<string, mixed>): T)|null $get
     * @param (callable(mixed, array<string, mixed>): TOther)|null $set
     * @return Attribute<T, TOther>
     */
    public static function make($get = null, $set = null) {}
    /**
     * @template T
     * @param callable(mixed, array<string, mixed>): T $get
     * @return Attribute<T, never>
     */
    public static function get($get) {}
    /**
     * @template T
     * @param callable(mixed, array<string, mixed>): T $set
     * @return Attribute<mixed, T>
     */
    public static function set($set) {}
    /** @return static */ public function withoutObjectCaching() {}
    /** @return static */ public function shouldCache() {}
}

}

namespace Illuminate\Database\Eloquent\Factories {

/** @template TFactory */
trait HasFactory
{
    /** @return ($count is laravel-number ? laravel-many<laravel-factory<static>> : laravel-factory<static>) */ public static function factory($count = null, $state = []) {}
}

/**
 * @template TModel
 * @property \Faker\Generator $faker
 */
abstract class Factory
{
    /** @return laravel-one<static> */ public static function new($attributes = []) {}
    /** @return laravel-many<static> */ public static function times($count) {}
    /** @return laravel-many<static> */ public function count($count) {}
    /** @return laravel-made<static> */ public function create($attributes = [], $parent = null) {}
    /** @return laravel-made<static> */ public function createQuietly($attributes = [], $parent = null) {}
    /** @return laravel-made<static> */ public function make($attributes = [], $parent = null) {}
    /** @return laravel-model<static> */ public function createOne($attributes = []) {}
    /** @return laravel-model<static> */ public function createOneQuietly($attributes = []) {}
    /** @return laravel-model<static> */ public function makeOne($attributes = []) {}
    /** @return laravel-model<static> */ public function newModel($attributes = []) {}
    /** @return laravel-collection<laravel-model<static>> */ public function createMany($records = null) {}
    /** @return laravel-collection<laravel-model<static>> */ public function createManyQuietly($records = null) {}
    /** @return static */ public function configure() {}
    /** @return static */ public function state($state) {}
    /** @return static */ public function set($key, $value) {}
    /** @return static */ public function sequence() {}
    /** @return static */ public function forEachSequence() {}
    /** @return static */ public function crossJoinSequence() {}
    /** @return static */ public function has($factory, $relationship = null) {}
    /** @return static */ public function hasAttached($factory, $pivot = [], $relationship = null) {}
    /** @return static */ public function for($factory, $relationship = null) {}
    /** @return static */ public function recycle($model) {}
    /**
     * @param callable(laravel-model<static>): mixed $callback
     * @return static
     */
    public function afterMaking($callback) {}
    /**
     * @param callable(laravel-model<static>): mixed $callback
     * @return static
     */
    public function afterCreating($callback) {}
    /** @return static */ public function connection($connection) {}
    /** @return static */ public function trashed() {}
    /** @return static */ public function prependState() {}
    /** @return static */ public function withoutAfterMaking() {}
    /** @return static */ public function withoutAfterCreating() {}
    /** @return static */ public function withoutParents() {}
    /**
     * @param (callable(static, mixed): mixed)|null $callback
     * @param (callable(static, mixed): mixed)|null $default
     * @return static
     */
    public function when($value = null, $callback = null, $default = null) {}
    /**
     * @param (callable(static, mixed): mixed)|null $callback
     * @param (callable(static, mixed): mixed)|null $default
     * @return static
     */
    public function unless($value = null, $callback = null, $default = null) {}
    /** @return array<string, mixed> */ public function definition() {}
    /** @return array */ public function raw($attributes = [], $parent = null) {}
}

}

namespace Illuminate\Database\Eloquent\Relations {

/**
 * @template TRelated
 * @template TDeclaring
 * @template TResult
 * @mixin laravel-builder<TRelated>
 */
abstract class Relation implements \Illuminate\Contracts\Database\Eloquent\Builder
{
    /** @return TResult */ public function getResults() {}
    /** @return TRelated */ public function getRelated() {}
    /** @return TDeclaring */ public function getParent() {}
    /** @return laravel-builder<TRelated> */ public function getQuery() {}
    /** @return \Illuminate\Database\Query\Builder */ public function getBaseQuery() {}
    /** @return laravel-collection<TRelated> */ public function getEager() {}
    /** @return laravel-collection<TRelated> */ public function get() {}
    public function __call($method, $parameters) { return $this; }
}

/**
 * @template TRelated
 * @template TDeclaring
 * @template TResult
 * @extends Relation<TRelated, TDeclaring, TResult>
 */
abstract class HasOneOrMany extends Relation
{
    /** @use \Frigg\Laravel\Makes<TRelated> */
    use \Frigg\Laravel\Makes;
    /** @return static */ public function inverse() {}
    /** @return static */ public function chaperone() {}
    /** @return static */ public function withoutInverse() {}
    /** @return static */ public function withoutChaperone() {}
}

/**
 * @template TRelated
 * @template TDeclaring
 * @extends HasOneOrMany<TRelated, TDeclaring, TRelated|null>
 */
class HasOne extends HasOneOrMany implements \Illuminate\Contracts\Database\Eloquent\SupportsPartialRelations
{
    use \Frigg\Laravel\Defaults;
    /** @return static */ public function ofMany() {}
    /** @return static */ public function latestOfMany() {}
    /** @return static */ public function oldestOfMany() {}
}

/**
 * @template TRelated
 * @template TDeclaring
 * @extends HasOneOrMany<TRelated, TDeclaring, laravel-collection<TRelated>>
 */
class HasMany extends HasOneOrMany
{
    /** @return HasOne<TRelated, TDeclaring> */ public function one() {}
}

/**
 * @template TRelated
 * @template TDeclaring
 * @template TResult
 * @extends HasOneOrMany<TRelated, TDeclaring, TResult>
 */
abstract class MorphOneOrMany extends HasOneOrMany {}

/**
 * @template TRelated
 * @template TDeclaring
 * @extends MorphOneOrMany<TRelated, TDeclaring, TRelated|null>
 */
class MorphOne extends MorphOneOrMany implements \Illuminate\Contracts\Database\Eloquent\SupportsPartialRelations
{
    use \Frigg\Laravel\Defaults;
    /** @return static */ public function ofMany() {}
    /** @return static */ public function latestOfMany() {}
    /** @return static */ public function oldestOfMany() {}
}

/**
 * @template TRelated
 * @template TDeclaring
 * @extends MorphOneOrMany<TRelated, TDeclaring, laravel-collection<TRelated>>
 */
class MorphMany extends MorphOneOrMany
{
    /** @return MorphOne<TRelated, TDeclaring> */ public function one() {}
}

/**
 * @template TRelated
 * @template TDeclaring
 * @extends Relation<TRelated, TDeclaring, TRelated|null>
 */
class BelongsTo extends Relation
{
    use \Frigg\Laravel\Defaults;
    /** @return TDeclaring */ public function associate($model) {}
    /** @return TDeclaring */ public function dissociate() {}
    /** @return TDeclaring */ public function disassociate() {}
    /** @return TDeclaring */ public function getChild() {}
}

/**
 * @template TRelated
 * @template TDeclaring
 * @extends BelongsTo<TRelated, TDeclaring>
 */
class MorphTo extends BelongsTo
{
    /** @return static */ public function morphWith($with) {}
    /** @return static */ public function morphWithCount($withCount) {}
    /** @return static */ public function constrain($callbacks) {}
    /** @return static */ public function withTrashed() {}
    /** @return static */ public function withoutTrashed() {}
    /** @return static */ public function onlyTrashed() {}
}

/**
 * @template TRelated
 * @template TDeclaring
 * @extends Relation<TRelated, TDeclaring, laravel-collection<TRelated>>
 */
class BelongsToMany extends Relation
{
    /** @use \Frigg\Laravel\Makes<TRelated> */
    use \Frigg\Laravel\Makes;
    /** @return static */ public function using($class) {}
    /** @return static */ public function as($accessor) {}
    /** @return static */ public function withPivot($columns) {}
    /** @return static */ public function withPivotValue($column, $value = null) {}
    /** @return static */ public function withTimestamps() {}
    /** @return static */ public function wherePivot() {}
    /** @return static */ public function orWherePivot() {}
    /** @return static */ public function wherePivotIn() {}
    /** @return static */ public function orWherePivotIn() {}
    /** @return static */ public function wherePivotNotIn() {}
    /** @return static */ public function wherePivotNull() {}
    /** @return static */ public function wherePivotNotNull() {}
    /** @return static */ public function wherePivotBetween() {}
    /** @return static */ public function orderByPivot() {}
    /** @return static */ public function orderByPivotDesc() {}
    /** @return static */ public function orWherePivotBetween() {}
    /** @return static */ public function wherePivotNotBetween() {}
    /** @return static */ public function orWherePivotNotBetween() {}
    /** @return static */ public function orWherePivotNotIn() {}
    /** @return static */ public function orWherePivotNull() {}
    /** @return static */ public function orWherePivotNotNull() {}
    /** @return static */ public function chaperone() {}
    /** @return static */ public function withoutChaperone() {}
    public function attach($ids, $attributes = [], $touch = true): void {}
    /** @return int */ public function detach($ids = null) {}
    /** @return array */ public function sync($ids) {}
    /** @return array */ public function syncWithoutDetaching($ids) {}
    /** @return array */ public function syncWithPivotValues($ids, $values) {}
    /** @return array */ public function toggle($ids) {}
    /** @return int */ public function updateExistingPivot($id, $attributes) {}
}

/**
 * @template TRelated
 * @template TDeclaring
 * @extends BelongsToMany<TRelated, TDeclaring>
 */
class MorphToMany extends BelongsToMany {}

/**
 * @template TRelated
 * @template TThrough
 * @template TDeclaring
 * @extends Relation<TRelated, TDeclaring, laravel-collection<TRelated>>
 */
class HasManyThrough extends Relation
{
    /** @return static */ public function withTrashedParents() {}
    /** @return HasOneThrough<TRelated, TThrough, TDeclaring> */ public function one() {}
}

/**
 * @template TRelated
 * @template TThrough
 * @template TDeclaring
 * @extends Relation<TRelated, TDeclaring, TRelated|null>
 */
class HasOneThrough extends Relation
{
    use \Frigg\Laravel\Defaults;
}

class Pivot extends \Illuminate\Database\Eloquent\Model {}

class MorphPivot extends Pivot {}

}

namespace Illuminate\Support {

/**
 * @template TKey
 * @template TValue
 * @extends \IteratorAggregate<TKey, TValue>
 */
interface Enumerable extends \IteratorAggregate, \Countable, \JsonSerializable, \Illuminate\Contracts\Support\Arrayable, \Illuminate\Contracts\Support\Jsonable
{}

/**
 * @template TKey
 * @template TValue
 * @implements Enumerable<TKey, TValue>
 * @implements \ArrayAccess<TKey, TValue>
 */
class Collection implements \ArrayAccess, Enumerable
{
    /** @use \Frigg\Laravel\Collects<TKey, TValue> */
    use \Frigg\Laravel\Collects;
    /** @param array<TKey, TValue>|\Illuminate\Support\Enumerable<TKey, TValue>|null $items */ public function __construct($items = []) {}
    /**
     * @template T
     * @param array<T>|\Illuminate\Support\Enumerable<array-key, T>|null $items
     * @return static<array-key, T>
     */
    public static function make($items = []) {}
    /** @return static */ public function add($item) {}
    /**
     * @param callable(TValue, TKey): mixed $callback
     * @return static
     */
    public function transform($callback) {}
    /** @return \Illuminate\Support\LazyCollection<TKey, TValue> */ public function lazy() {}
    /** @return static */ public function merge($items) {}
    /** @return static */ public function concat($source) {}
    /** @return static */ public function union($items) {}
}

/**
 * @template TKey
 * @template TValue
 * @implements Enumerable<TKey, TValue>
 */
class LazyCollection implements Enumerable
{
    /** @use \Frigg\Laravel\Collects<TKey, TValue> */
    use \Frigg\Laravel\Collects;
    /** @return static */ public function remember() {}
}

/**
 * @template TValue
 * @mixin TValue
 */
class Optional
{
    public function __call($method, $parameters) {}
    public function __get($key) {}
}

/**
 * What `$collection->each->name()` goes through.
 *
 * @template TValue
 */
class HigherOrderCollectionProxy
{
    public function __call($method, $parameters) {}
    public function __get($key) {}
}

/** @template TTarget */
class HigherOrderTapProxy
{
    public function __call($method, $parameters) {}
}

abstract class ServiceProvider
{
    /** @var \Illuminate\Contracts\Foundation\Application */ protected $app;
}

}

namespace Illuminate\Pagination {

/**
 * @template TKey
 * @template TValue
 * @mixin \Illuminate\Support\Collection<TKey, TValue>
 */
abstract class AbstractPaginator
{
    /** @return array<TKey, TValue> */ public function items() {}
    /** @return \Illuminate\Support\Collection<TKey, TValue> */ public function getCollection() {}
    /** @return static */ public function setCollection($collection) {}
    /**
     * @param callable(TValue, TKey): mixed $callback
     * @return static
     */
    public function through($callback) {}
    /** @return static */ public function appends($key, $value = null) {}
    /** @return static */ public function withQueryString() {}
    /** @return static */ public function withPath($path) {}
    /** @return ($fragment is null ? string|null : static) */ public function fragment($fragment = null) {}
    /** @return static */ public function onEachSide($count) {}
    /** @return static */ public function setPageName() {}
    /** @return static */ public function setPath() {}
    public function __call($method, $parameters) {}
}

/**
 * @template TKey
 * @template TValue
 * @extends AbstractPaginator<TKey, TValue>
 * @implements \IteratorAggregate<TKey, TValue>
 * @implements \ArrayAccess<TKey, TValue>
 */
class LengthAwarePaginator extends AbstractPaginator implements \ArrayAccess, \IteratorAggregate, \Illuminate\Contracts\Pagination\LengthAwarePaginator {}

/**
 * @template TKey
 * @template TValue
 * @extends AbstractPaginator<TKey, TValue>
 * @implements \IteratorAggregate<TKey, TValue>
 * @implements \ArrayAccess<TKey, TValue>
 */
class Paginator extends AbstractPaginator implements \ArrayAccess, \IteratorAggregate, \Illuminate\Contracts\Pagination\Paginator {}

/**
 * @template TKey
 * @template TValue
 * @implements \IteratorAggregate<TKey, TValue>
 * @implements \ArrayAccess<TKey, TValue>
 * @mixin \Illuminate\Support\Collection<TKey, TValue>
 */
class CursorPaginator implements \IteratorAggregate, \ArrayAccess, \Illuminate\Contracts\Pagination\CursorPaginator
{
    /** @return array<TKey, TValue> */ public function items() {}
    /** @return \Illuminate\Support\Collection<TKey, TValue> */ public function getCollection() {}
    public function __call($method, $parameters) {}
}

}

namespace Illuminate\Foundation\Auth {

class User extends \Illuminate\Database\Eloquent\Model implements \Illuminate\Contracts\Auth\Authenticatable, \Illuminate\Contracts\Auth\Access\Authorizable, \Illuminate\Contracts\Auth\CanResetPassword {}

}

namespace Illuminate\Notifications {

class DatabaseNotification extends \Illuminate\Database\Eloquent\Model {}

}

namespace Illuminate\Contracts\Auth {

interface Guard
{
    /** @return laravel-user|null */ public function user();
    public function check(): bool;
    public function guest(): bool;
    /** @return int|string|null */ public function id();
}

interface StatefulGuard extends Guard {}

interface Factory
{
    /** @return StatefulGuard */ public function guard($name = null);
}

}

namespace Illuminate\Auth {

/** @mixin \Illuminate\Contracts\Auth\StatefulGuard */
class AuthManager implements \Illuminate\Contracts\Auth\Factory
{
    /** @return \Illuminate\Contracts\Auth\StatefulGuard */ public function guard($name = null) {}
    public function __call($method, $parameters) {}
}

}

namespace Illuminate\Http {

class Request extends \Symfony\Component\HttpFoundation\Request
{
    /** @return laravel-user|null */ public function user($guard = null) {}
}

}

namespace Illuminate\Foundation\Http {

class FormRequest extends \Illuminate\Http\Request {}

}

namespace Illuminate\Contracts\Container {

interface Container
{
    /**
     * @template T
     * @param class-string<T>|string $abstract
     * @return ($abstract is class-string<T> ? T : mixed)
     */
    public function make($abstract, $parameters = []);
    /**
     * @param \Closure|string $abstract
     * @param (callable(\Illuminate\Foundation\Application, array): mixed)|string|null $concrete
     */
    public function bind($abstract, $concrete = null, $shared = false);
    /**
     * @param \Closure|string $abstract
     * @param (callable(\Illuminate\Foundation\Application, array): mixed)|string|null $concrete
     */
    public function bindIf($abstract, $concrete = null, $shared = false);
    /**
     * @param \Closure|string $abstract
     * @param (callable(\Illuminate\Foundation\Application, array): mixed)|string|null $concrete
     */
    public function singleton($abstract, $concrete = null);
    /**
     * @param \Closure|string $abstract
     * @param (callable(\Illuminate\Foundation\Application, array): mixed)|string|null $concrete
     */
    public function singletonIf($abstract, $concrete = null);
    /**
     * @param \Closure|string $abstract
     * @param (callable(\Illuminate\Foundation\Application, array): mixed)|string|null $concrete
     */
    public function scoped($abstract, $concrete = null);
    /**
     * @param \Closure|string $abstract
     * @param (callable(\Illuminate\Foundation\Application, array): mixed)|string|null $concrete
     */
    public function scopedIf($abstract, $concrete = null);
    /** @param callable(mixed, \Illuminate\Foundation\Application): mixed $closure */
    public function extend($abstract, $closure);
    /** @return mixed */ public function get($id);
}

}

namespace Illuminate\Contracts\Foundation {

interface Application extends \Illuminate\Contracts\Container\Container {}

}

namespace Illuminate\Container {

class Container implements \Illuminate\Contracts\Container\Container
{
    /** @return static */ public static function getInstance() {}
    /**
     * @template T
     * @param class-string<T>|string $abstract
     * @return ($abstract is class-string<T> ? T : mixed)
     */
    public function makeWith($abstract, $parameters = []) {}
}

}

namespace Illuminate\Foundation {

class Application extends \Illuminate\Container\Container implements \Illuminate\Contracts\Foundation\Application {}

}

namespace Illuminate\Foundation\Testing {

abstract class TestCase extends \PHPUnit\Framework\TestCase
{
    /** @var \Illuminate\Foundation\Application */ protected $app;
    /** @return static */ protected function forgetMock() {}
    /** @return static */ protected function withoutVite() {}
    /** @return static */ protected function withVite() {}
    /** @return static */ protected function withoutMix() {}
    /** @return static */ protected function withMix() {}
    /** @return static */ protected function withoutDefer() {}
    /** @return static */ protected function withDefer() {}
    /** @return static */ protected function withoutMockingConsoleOutput() {}
    /** @return static */ protected function assertDatabaseHas() {}
    /** @return static */ protected function assertDatabaseMissing() {}
    /** @return static */ protected function assertDatabaseCount() {}
    /** @return static */ protected function assertDatabaseEmpty() {}
    /** @return static */ protected function assertSoftDeleted() {}
    /** @return static */ protected function assertNotSoftDeleted() {}
    /** @return static */ protected function assertModelExists() {}
    /** @return static */ protected function assertModelMissing() {}
    /** @return static */ protected function withDeprecationHandling() {}
    /** @return static */ protected function withoutDeprecationHandling() {}
    /** @return static */ protected function withExceptionHandling() {}
    /** @return static */ protected function handleExceptions() {}
    /** @return static */ protected function handleValidationExceptions() {}
    /** @return static */ protected function withoutExceptionHandling() {}
    /** @return static */ protected function assertThrows() {}
    /** @return static */ protected function assertDoesntThrow() {}
    /** @return static */ protected function startSession() {}
    /** @return static */ protected function withViewErrors() {}
    /** @return static */ public function withHeaders() {}
    /** @return static */ public function withHeader() {}
    /** @return static */ public function withoutHeader() {}
    /** @return static */ public function withoutHeaders() {}
    /** @return static */ public function withToken() {}
    /** @return static */ public function withBasicAuth() {}
    /** @return static */ public function withoutToken() {}
    /** @return static */ public function flushHeaders() {}
    /** @return static */ public function withServerVariables() {}
    /** @return static */ public function withoutMiddleware() {}
    /** @return static */ public function withMiddleware() {}
    /** @return static */ public function withCookies() {}
    /** @return static */ public function withCookie() {}
    /** @return static */ public function withUnencryptedCookies() {}
    /** @return static */ public function withUnencryptedCookie() {}
    /** @return static */ public function followingRedirects() {}
    /** @return static */ public function withCredentials() {}
    /** @return static */ public function disableCookieEncryption() {}
    /** @return static */ public function from() {}
    /** @return static */ public function fromRoute() {}
    /** @return static */ public function withPrecognition() {}
    /** @return static */ public function actingAs() {}
    /** @return static */ public function actingAsGuest() {}
    /** @return static */ public function be() {}
    /** @return static */ public function assertAuthenticated() {}
    /** @return static */ public function assertGuest() {}
    /** @return static */ public function assertAuthenticatedAs() {}
    /** @return static */ public function assertCredentials() {}
    /** @return static */ public function assertInvalidCredentials() {}
    /** @return static */ public function expectsDatabaseQueryCount() {}
    /** @return static */ public function seed() {}
    /** @return static */ public function withSession() {}
    /** @return static */ public function session() {}
    /** @return static */ public function flushSession() {}
    /**
     * @template T
     * @param class-string<T>|string $abstract
     * @param (callable(T&\Mockery\MockInterface): mixed)|null $mock
     * @return ($abstract is class-string<T> ? T&\Mockery\MockInterface : \Mockery\MockInterface)
     */
    protected function mock($abstract, $mock = null) {}
    /**
     * @template T
     * @param class-string<T>|string $abstract
     * @param (callable(T&\Mockery\MockInterface): mixed)|null $mock
     * @return ($abstract is class-string<T> ? T&\Mockery\MockInterface : \Mockery\MockInterface)
     */
    protected function partialMock($abstract, $mock = null) {}
    /**
     * @template T
     * @param class-string<T>|string $abstract
     * @param (callable(T&\Mockery\MockInterface): mixed)|null $mock
     * @return ($abstract is class-string<T> ? T&\Mockery\MockInterface : \Mockery\MockInterface)
     */
    protected function spy($abstract, $mock = null) {}
    /**
     * @template T
     * @param T $instance
     * @return T
     */
    protected function instance($abstract, $instance) {}
    /**
     * @template T
     * @param T $instance
     * @return T
     */
    protected function swap($abstract, $instance) {}
}

}

namespace Illuminate\Console {

class Command
{
    /** @var \Illuminate\Foundation\Application */ protected $laravel;
}

}

namespace Illuminate\Support\Facades {

abstract class Facade {}

class App extends Facade
{
    /**
     * @template T
     * @param class-string<T>|string $abstract
     * @return ($abstract is class-string<T> ? T : mixed)
     */
    public static function make($abstract, $parameters = []) {}
    /**
     * @template T
     * @param class-string<T>|string $abstract
     * @return ($abstract is class-string<T> ? T : mixed)
     */
    public static function makeWith($abstract, $parameters = []) {}
}

class Auth extends Facade
{
    /** @return laravel-user|null */ public static function user() {}
    /** @return \Illuminate\Contracts\Auth\StatefulGuard */ public static function guard($name = null) {}
    public static function check(): bool {}
    public static function guest(): bool {}
    /** @return int|string|null */ public static function id() {}
}

class Cache extends Facade
{
    /**
     * @template T
     * @param callable(): T $callback
     * @return T
     */
    public static function remember($key, $ttl, $callback) {}
    /**
     * @template T
     * @param callable(): T $callback
     * @return T
     */
    public static function rememberForever($key, $callback) {}
    /**
     * @template T
     * @param callable(): T $callback
     * @return T
     */
    public static function sear($key, $callback) {}
}

class DB extends Facade
{
    /** @return \Illuminate\Database\Query\Builder */ public static function table($table, $as = null) {}
    /** @return \Illuminate\Database\Query\Builder */ public static function query() {}
    /** @return \Illuminate\Database\Connection */ public static function connection($name = null) {}
    /** @return array<int, \stdClass> */ public static function select($query) {}
    /** @return \stdClass|null */ public static function selectOne($query) {}
    /**
     * @template T
     * @param callable(): T $callback
     * @return T
     */
    public static function transaction($callback, $attempts = 1) {}
}

class Request extends Facade
{
    /** @return laravel-user|null */ public static function user($guard = null) {}
}

}

namespace {

/**
 * @template T
 * @param class-string<T>|string|null $abstract
 * @return ($abstract is null ? \Illuminate\Foundation\Application : ($abstract is class-string<T> ? T : mixed))
 */
function app($abstract = null, $parameters = []) {}
/**
 * @template T
 * @param class-string<T>|string $name
 * @return ($name is class-string<T> ? T : mixed)
 */
function resolve($name, $parameters = []) {}
/** @return ($guard is null ? \Illuminate\Contracts\Auth\Factory&\Illuminate\Contracts\Auth\Guard : \Illuminate\Contracts\Auth\StatefulGuard) */
function auth($guard = null) {}
/** @return ($key is null ? \Illuminate\Http\Request : mixed) */
function request($key = null, $default = null) {}
/**
 * @template TKey
 * @template TValue
 * @param array<TKey, TValue>|\Illuminate\Support\Enumerable<TKey, TValue>|null $value
 * @return \Illuminate\Support\Collection<TKey, TValue>
 */
function collect($value = []) {}
/**
 * @template T
 * @param T $value
 * @param (callable(T): mixed)|null $callback
 * @return ($callback is null ? \Illuminate\Support\HigherOrderTapProxy<T> : T)
 */
function tap($value, $callback = null) {}
/**
 * @template T
 * @param T $value
 * @param (callable(T): mixed)|null $callback
 * @return ($callback is null ? \Illuminate\Support\Optional<T> : mixed)
 */
function optional($value = null, $callback = null) {}
/**
 * @template T
 * @param callable(): T $callback
 * @return T
 */
function once($callback) {}
/**
 * @template T
 * @param callable(int): T $callback
 * @return T
 */
function retry($times, $callback, $sleepMilliseconds = 0, $when = null) {}
/** @return \Illuminate\Support\Carbon */
function now($tz = null) {}
/** @return \Illuminate\Support\Carbon */
function today($tz = null) {}

// The names that `Facade::defaultAliases()` gives out, unless `config/app.php` says something else.
class_alias(\Illuminate\Support\Facades\App::class, 'App');
class_alias(\Illuminate\Support\Arr::class, 'Arr');
class_alias(\Illuminate\Support\Facades\Artisan::class, 'Artisan');
class_alias(\Illuminate\Support\Facades\Auth::class, 'Auth');
class_alias(\Illuminate\Support\Benchmark::class, 'Benchmark');
class_alias(\Illuminate\Support\Facades\Blade::class, 'Blade');
class_alias(\Illuminate\Support\Facades\Broadcast::class, 'Broadcast');
class_alias(\Illuminate\Support\Facades\Bus::class, 'Bus');
class_alias(\Illuminate\Support\Facades\Cache::class, 'Cache');
class_alias(\Illuminate\Support\Facades\Concurrency::class, 'Concurrency');
class_alias(\Illuminate\Support\Facades\Config::class, 'Config');
class_alias(\Illuminate\Support\Facades\Context::class, 'Context');
class_alias(\Illuminate\Support\Facades\Cookie::class, 'Cookie');
class_alias(\Illuminate\Support\Facades\Crypt::class, 'Crypt');
class_alias(\Illuminate\Support\Facades\Date::class, 'Date');
class_alias(\Illuminate\Support\Facades\DB::class, 'DB');
class_alias(\Illuminate\Database\Eloquent\Model::class, 'Eloquent');
class_alias(\Illuminate\Support\Facades\Event::class, 'Event');
class_alias(\Illuminate\Support\Facades\File::class, 'File');
class_alias(\Illuminate\Support\Facades\Gate::class, 'Gate');
class_alias(\Illuminate\Support\Facades\Hash::class, 'Hash');
class_alias(\Illuminate\Support\Facades\Http::class, 'Http');
class_alias(\Illuminate\Support\Facades\Image::class, 'Image');
class_alias(\Illuminate\Support\Js::class, 'Js');
class_alias(\Illuminate\Support\Facades\Lang::class, 'Lang');
class_alias(\Illuminate\Support\Facades\Log::class, 'Log');
class_alias(\Illuminate\Support\Facades\Mail::class, 'Mail');
class_alias(\Illuminate\Support\Facades\Notification::class, 'Notification');
class_alias(\Illuminate\Support\Number::class, 'Number');
class_alias(\Illuminate\Support\Facades\Password::class, 'Password');
class_alias(\Illuminate\Support\Facades\Process::class, 'Process');
class_alias(\Illuminate\Support\Facades\Queue::class, 'Queue');
class_alias(\Illuminate\Support\Facades\RateLimiter::class, 'RateLimiter');
class_alias(\Illuminate\Support\Facades\Redirect::class, 'Redirect');
class_alias(\Illuminate\Support\Facades\Request::class, 'Request');
class_alias(\Illuminate\Support\Facades\Response::class, 'Response');
class_alias(\Illuminate\Support\Facades\Route::class, 'Route');
class_alias(\Illuminate\Support\Facades\Schedule::class, 'Schedule');
class_alias(\Illuminate\Support\Facades\Schema::class, 'Schema');
class_alias(\Illuminate\Support\Facades\Session::class, 'Session');
class_alias(\Illuminate\Support\Facades\Storage::class, 'Storage');
class_alias(\Illuminate\Support\Str::class, 'Str');
class_alias(\Illuminate\Support\Uri::class, 'Uri');
class_alias(\Illuminate\Support\Facades\URL::class, 'URL');
class_alias(\Illuminate\Support\Facades\Validator::class, 'Validator');
class_alias(\Illuminate\Support\Facades\View::class, 'View');
class_alias(\Illuminate\Support\Facades\Vite::class, 'Vite');

}
