// What the types of a project go through in the standard library of JavaScript, written from its
// documentation. Members that lead nowhere in the project are left out, because everything that is
// missing here counts as something from outside.

// Types about types: <https://www.typescriptlang.org/docs/handbook/utility-types.html>

// Objects with other keys.
type Record<Key extends PropertyKey, Value> = { [K in Key]: Value };
type Pick<Whole, Key extends keyof Whole> = { [K in Key]: Whole[K] };
type Omit<Whole, Key extends PropertyKey> = Pick<Whole, Exclude<keyof Whole, Key>>;

// Objects with the same keys.
type Readonly<Whole> = { readonly [K in keyof Whole]: Whole[K] };
type Required<Whole> = { [K in keyof Whole]-?: Whole[K] };
type Partial<Whole> = { [K in keyof Whole]?: Whole[K] };

// Parts of a union.
type Extract<All, Wanted> = All extends Wanted ? All : never;
type Exclude<All, Unwanted> = All extends Unwanted ? never : All;
type NonNullable<All> = All & {};

// What functions and classes take and give.
type ReturnType<Call extends (...given: any) => any> =
  Call extends (...given: any) => infer Result ? Result : any;
type InstanceType<Class extends abstract new (...given: any) => any> =
  Class extends abstract new (...given: any) => infer Made ? Made : any;
type Parameters<Call extends (...given: any) => any> =
  Call extends (...given: infer Given) => any ? Given : never;
type ConstructorParameters<Class extends abstract new (...given: any) => any> =
  Class extends abstract new (...given: infer Given) => any ? Given : never;
type ThisParameterType<F> = F extends (this: infer U, ...all: never) => any ? U : unknown;
type OmitThisParameter<F> =
  unknown extends ThisParameterType<F> ? F : F extends (...all: infer A) => infer R ? (...all: A) => R : F;
type Awaited<T> = T extends PromiseLike<infer V> ? Awaited<V> : T;
type NoInfer<T> = T;
type Uppercase<S extends string> = string;
type Lowercase<S extends string> = string;
type Capitalize<S extends string> = string;
type Uncapitalize<S extends string> = string;
type PropertyKey = string | number | symbol;
interface ThisType<T> {}

// Values that every program has.

interface Object {
  hasOwnProperty(key: PropertyKey): boolean;
  isPrototypeOf(value: object): boolean;
  propertyIsEnumerable(key: PropertyKey): boolean;
  toString(): string;
  toLocaleString(): string;
  valueOf(): Object;
}

// What a property is made of:
// <https://developer.mozilla.org/en-US/docs/Web/JavaScript/Reference/Global_Objects/Object/defineProperty>
interface TypedPropertyDescriptor<T> {
  // With functions.
  get?: () => T;
  set?: (to: T) => void;
  // With a value.
  value?: T;
  writable?: boolean;
  // In both cases.
  enumerable?: boolean;
  configurable?: boolean;
}
interface PropertyDescriptor extends TypedPropertyDescriptor<any> {}
interface PropertyDescriptorMap {
  [key: PropertyKey]: PropertyDescriptor;
}

interface ObjectConstructor {
  new (value?: any): Object;
  (value?: any): any;
  assign<T extends {}, U>(target: T, source: U): T & U;
  assign<T extends {}, U, V>(target: T, first: U, second: V): T & U & V;
  assign<T extends {}, U, V, W>(target: T, first: U, second: V, third: W): T & U & V & W;
  assign(target: object, ...sources: any[]): any;
  create(prototype: object | null, properties?: PropertyDescriptorMap & ThisType<any>): any;
  defineProperty<T>(target: T, key: PropertyKey, how: PropertyDescriptor & ThisType<any>): T;
  defineProperties<T>(target: T, how: PropertyDescriptorMap & ThisType<any>): T;
  entries<T>(from: { [key: string]: T } | ArrayLike<T>): [string, T][];
  entries(from: {}): [string, any][];
  freeze<T>(value: T): Readonly<T>;
  fromEntries<T = any>(entries: Iterable<readonly [PropertyKey, T]>): { [key: string]: T };
  fromEntries(entries: Iterable<readonly any[]>): any;
  getOwnPropertyDescriptor(from: any, key: PropertyKey): PropertyDescriptor | undefined;
  getOwnPropertyDescriptors<T>(from: T): { [K in keyof T]: TypedPropertyDescriptor<T[K]> };
  getOwnPropertyNames(from: any): string[];
  getOwnPropertySymbols(from: any): symbol[];
  getPrototypeOf(from: any): any;
  groupBy<T, K extends PropertyKey>(
    from: Iterable<T>,
    by: (value: T, index: number) => K,
  ): Partial<Record<K, T[]>>;
  hasOwn(from: object, key: PropertyKey): boolean;
  is(one: any, other: any): boolean;
  isExtensible(value: any): boolean;
  isFrozen(value: any): boolean;
  isSealed(value: any): boolean;
  keys(from: {}): string[];
  preventExtensions<T>(value: T): T;
  seal<T>(value: T): T;
  setPrototypeOf(target: any, prototype: object | null): any;
  values<T>(from: { [key: string]: T } | ArrayLike<T>): T[];
  values(from: {}): any[];
  readonly prototype: Object;
}
declare var Object: ObjectConstructor;

interface Function {
  apply(this: Function, self: any, all?: any): any;
  bind(this: Function, self: any, ...first: any[]): any;
  call(this: Function, self: any, ...all: any[]): any;
  toString(): string;
  prototype: any;
  readonly length: number;
  readonly name: string;
}
declare var Function: { new (...all: string[]): Function; (...all: string[]): Function };

interface String {
  readonly length: number;
  readonly [index: number]: string;
  at(index: number): string | undefined;
  charAt(index: number): string;
  charCodeAt(index: number): number;
  codePointAt(index: number): number | undefined;
  concat(...others: string[]): string;
  endsWith(end: string, at?: number): boolean;
  includes(part: string, from?: number): boolean;
  indexOf(part: string, from?: number): number;
  isWellFormed(): boolean;
  lastIndexOf(part: string, from?: number): number;
  localeCompare(other: string, locales?: any, options?: any): number;
  match(by: RegExp | string): RegExpMatchArray | null;
  matchAll(by: RegExp): IterableIterator<RegExpExecArray>;
  normalize(form?: string): string;
  padEnd(length: number, by?: string): string;
  padStart(length: number, by?: string): string;
  repeat(count: number): string;
  replace(part: string | RegExp, by: string): string;
  replace(part: string | RegExp, by: (part: string, ...all: any[]) => string): string;
  replaceAll(part: string | RegExp, by: string): string;
  replaceAll(part: string | RegExp, by: (part: string, ...all: any[]) => string): string;
  search(by: string | RegExp): number;
  slice(start?: number, end?: number): string;
  split(by: string | RegExp, limit?: number): string[];
  startsWith(start: string, at?: number): boolean;
  substr(start: number, length?: number): string;
  substring(start: number, end?: number): string;
  toLocaleLowerCase(locales?: any): string;
  toLocaleUpperCase(locales?: any): string;
  toLowerCase(): string;
  toUpperCase(): string;
  trim(): string;
  trimEnd(): string;
  trimLeft(): string;
  trimRight(): string;
  trimStart(): string;
  toString(): string;
  toWellFormed(): string;
  valueOf(): string;
  [Symbol.iterator](): IterableIterator<string>;
}
interface StringConstructor {
  new (value?: any): String;
  (value?: any): string;
  fromCharCode(...codes: number[]): string;
  fromCodePoint(...codes: number[]): string;
  raw(parts: any, ...all: any[]): string;
  readonly prototype: String;
}
declare var String: StringConstructor;
interface TemplateStringsArray extends ReadonlyArray<string> {
  readonly raw: readonly string[];
}

interface Number {
  toExponential(digits?: number): string;
  toFixed(digits?: number): string;
  toLocaleString(locales?: any, options?: any): string;
  toPrecision(precision?: number): string;
  toString(radix?: number): string;
  valueOf(): number;
}
interface NumberConstructor {
  new (value?: any): Number;
  (value?: any): number;
  readonly EPSILON: number;
  readonly MAX_SAFE_INTEGER: number;
  readonly MAX_VALUE: number;
  readonly MIN_SAFE_INTEGER: number;
  readonly MIN_VALUE: number;
  readonly NaN: number;
  readonly NEGATIVE_INFINITY: number;
  readonly POSITIVE_INFINITY: number;
  isFinite(value: unknown): boolean;
  isInteger(value: unknown): boolean;
  isNaN(value: unknown): boolean;
  isSafeInteger(value: unknown): boolean;
  parseFloat(text: string): number;
  parseInt(text: string, radix?: number): number;
  readonly prototype: Number;
}
declare var Number: NumberConstructor;

interface Boolean {
  valueOf(): boolean;
}
declare var Boolean: {
  new (value?: any): Boolean;
  <T>(value?: T): boolean;
  readonly prototype: Boolean;
};

interface BigInt {
  toLocaleString(locales?: any, options?: any): string;
  toString(radix?: number): string;
  valueOf(): bigint;
}
declare var BigInt: {
  (value: any): bigint;
  asIntN(bits: number, value: bigint): bigint;
  asUintN(bits: number, value: bigint): bigint;
};

interface Symbol {
  readonly description: string | undefined;
  toString(): string;
  valueOf(): symbol;
}
declare var Symbol: {
  (description?: string | number): symbol;
  for(key: string): symbol;
  keyFor(of: symbol): string | undefined;
  readonly asyncDispose: symbol;
  readonly asyncIterator: symbol;
  readonly dispose: symbol;
  readonly hasInstance: symbol;
  readonly isConcatSpreadable: symbol;
  readonly iterator: symbol;
  readonly match: symbol;
  readonly species: symbol;
  readonly toPrimitive: symbol;
  readonly toStringTag: symbol;
  readonly unscopables: symbol;
};

// Going through something.

interface IteratorYieldResult<T> {
  done?: false;
  value: T;
}
interface IteratorReturnResult<R> {
  done: true;
  value: R;
}
type IteratorResult<T, R = any> = IteratorYieldResult<T> | IteratorReturnResult<R>;
interface Iterator<T, R = any, N = any> {
  next(...all: [] | [N]): IteratorResult<T, R>;
  return?(value?: R): IteratorResult<T, R>;
  throw?(reason?: any): IteratorResult<T, R>;
}
interface Iterable<T, R = any, N = any> {
  [Symbol.iterator](): Iterator<T, R, N>;
}
interface IterableIterator<T, R = any, N = any> extends Iterator<T, R, N>, Iterable<T, R, N> {
  [Symbol.iterator](): IterableIterator<T, R, N>;
}
interface IteratorObject<T, R = unknown, N = unknown> extends Iterator<T, R, N>, Iterable<T, R, N> {
  [Symbol.iterator](): IteratorObject<T, R, N>;
  drop(count: number): IteratorObject<T>;
  every(test: (value: T, index: number) => unknown): boolean;
  filter<S extends T>(test: (value: T, index: number) => value is S): IteratorObject<S>;
  filter(test: (value: T, index: number) => unknown): IteratorObject<T>;
  find<S extends T>(test: (value: T, index: number) => value is S): S | undefined;
  find(test: (value: T, index: number) => unknown): T | undefined;
  flatMap<U>(each: (value: T, index: number) => Iterable<U>): IteratorObject<U>;
  forEach(each: (value: T, index: number) => void): void;
  map<U>(each: (value: T, index: number) => U): IteratorObject<U>;
  reduce<U = T>(each: (sum: U, value: T, index: number) => U, start?: U): U;
  some(test: (value: T, index: number) => unknown): boolean;
  take(count: number): IteratorObject<T>;
  toArray(): T[];
}
interface ArrayIterator<T> extends IteratorObject<T, undefined> {
  [Symbol.iterator](): ArrayIterator<T>;
}
interface MapIterator<T> extends IteratorObject<T, undefined> {
  [Symbol.iterator](): MapIterator<T>;
}
interface SetIterator<T> extends IteratorObject<T, undefined> {
  [Symbol.iterator](): SetIterator<T>;
}
interface Generator<T = unknown, R = any, N = any> extends IteratorObject<T, R, N> {
  next(...all: [] | [N]): IteratorResult<T, R>;
  return(value: R): IteratorResult<T, R>;
  throw(reason: any): IteratorResult<T, R>;
  [Symbol.iterator](): Generator<T, R, N>;
}
interface GeneratorFunction extends Function {
  new (...all: any[]): Generator;
  (...all: any[]): Generator;
}
interface AsyncIterator<T, R = any, N = any> {
  next(...all: [] | [N]): Promise<IteratorResult<T, R>>;
  return?(value?: R | PromiseLike<R>): Promise<IteratorResult<T, R>>;
  throw?(reason?: any): Promise<IteratorResult<T, R>>;
}
interface AsyncIterable<T, R = any, N = any> {
  [Symbol.asyncIterator](): AsyncIterator<T, R, N>;
}
interface AsyncIterableIterator<T, R = any, N = any>
  extends AsyncIterator<T, R, N>, AsyncIterable<T, R, N> {
  [Symbol.asyncIterator](): AsyncIterableIterator<T, R, N>;
}
interface AsyncIteratorObject<T, R = unknown, N = unknown>
  extends AsyncIterator<T, R, N>, AsyncIterable<T, R, N> {
  [Symbol.asyncIterator](): AsyncIteratorObject<T, R, N>;
}
interface AsyncGenerator<T = unknown, R = any, N = any> extends AsyncIteratorObject<T, R, N> {
  next(...all: [] | [N]): Promise<IteratorResult<T, R>>;
  return(value: R | PromiseLike<R>): Promise<IteratorResult<T, R>>;
  throw(reason: any): Promise<IteratorResult<T, R>>;
  [Symbol.asyncIterator](): AsyncGenerator<T, R, N>;
}

// Lists.

interface ArrayLike<T> {
  readonly length: number;
  readonly [index: number]: T;
}
interface ConcatArray<T> extends ArrayLike<T> {
  join(by?: string): string;
  slice(start?: number, end?: number): T[];
}
interface ReadonlyArray<T> {
  readonly length: number;
  readonly [index: number]: T;
  at(index: number): T | undefined;
  concat(...others: (T | ConcatArray<T>)[]): T[];
  entries(): ArrayIterator<[number, T]>;
  every<S extends T>(test: (value: T, index: number, all: readonly T[]) => value is S, self?: any): this is readonly S[];
  every(test: (value: T, index: number, all: readonly T[]) => unknown, self?: any): boolean;
  filter<S extends T>(test: (value: T, index: number, all: readonly T[]) => value is S, self?: any): S[];
  filter(test: (value: T, index: number, all: readonly T[]) => unknown, self?: any): T[];
  find<S extends T>(test: (value: T, index: number, all: readonly T[]) => value is S, self?: any): S | undefined;
  find(test: (value: T, index: number, all: readonly T[]) => unknown, self?: any): T | undefined;
  findIndex(test: (value: T, index: number, all: readonly T[]) => unknown, self?: any): number;
  findLast<S extends T>(test: (value: T, index: number, all: readonly T[]) => value is S, self?: any): S | undefined;
  findLast(test: (value: T, index: number, all: readonly T[]) => unknown, self?: any): T | undefined;
  findLastIndex(test: (value: T, index: number, all: readonly T[]) => unknown, self?: any): number;
  flat<U>(this: readonly (U | readonly U[])[], depth?: number): U[];
  flatMap<U>(each: (value: T, index: number, all: T[]) => U | readonly U[], self?: any): U[];
  forEach(each: (value: T, index: number, all: readonly T[]) => void, self?: any): void;
  includes(value: T, from?: number): boolean;
  indexOf(value: T, from?: number): number;
  join(by?: string): string;
  keys(): ArrayIterator<number>;
  lastIndexOf(value: T, from?: number): number;
  map<U>(each: (value: T, index: number, all: readonly T[]) => U, self?: any): U[];
  reduce(each: (sum: T, value: T, index: number, all: readonly T[]) => T): T;
  reduce(each: (sum: T, value: T, index: number, all: readonly T[]) => T, start: T): T;
  reduce<U>(each: (sum: U, value: T, index: number, all: readonly T[]) => U, start: U): U;
  reduceRight(each: (sum: T, value: T, index: number, all: readonly T[]) => T): T;
  reduceRight(each: (sum: T, value: T, index: number, all: readonly T[]) => T, start: T): T;
  reduceRight<U>(each: (sum: U, value: T, index: number, all: readonly T[]) => U, start: U): U;
  slice(start?: number, end?: number): T[];
  some(test: (value: T, index: number, all: readonly T[]) => unknown, self?: any): boolean;
  toReversed(): T[];
  toSorted(compare?: (one: T, other: T) => number): T[];
  toSpliced(start: number, count?: number, ...added: T[]): T[];
  toString(): string;
  values(): ArrayIterator<T>;
  with(index: number, value: T): T[];
  [Symbol.iterator](): ArrayIterator<T>;
}
interface Array<T> {
  length: number;
  [index: number]: T;
  at(index: number): T | undefined;
  concat(...others: (T | ConcatArray<T>)[]): T[];
  copyWithin(target: number, start: number, end?: number): this;
  entries(): ArrayIterator<[number, T]>;
  every<S extends T>(test: (value: T, index: number, all: T[]) => value is S, self?: any): this is S[];
  every(test: (value: T, index: number, all: T[]) => unknown, self?: any): boolean;
  fill(value: T, start?: number, end?: number): this;
  filter<S extends T>(test: (value: T, index: number, all: T[]) => value is S, self?: any): S[];
  filter(test: (value: T, index: number, all: T[]) => unknown, self?: any): T[];
  find<S extends T>(test: (value: T, index: number, all: T[]) => value is S, self?: any): S | undefined;
  find(test: (value: T, index: number, all: T[]) => unknown, self?: any): T | undefined;
  findIndex(test: (value: T, index: number, all: T[]) => unknown, self?: any): number;
  findLast<S extends T>(test: (value: T, index: number, all: T[]) => value is S, self?: any): S | undefined;
  findLast(test: (value: T, index: number, all: T[]) => unknown, self?: any): T | undefined;
  findLastIndex(test: (value: T, index: number, all: T[]) => unknown, self?: any): number;
  flat<U>(this: readonly (U | readonly U[])[], depth?: number): U[];
  flatMap<U>(each: (value: T, index: number, all: T[]) => U | readonly U[], self?: any): U[];
  forEach(each: (value: T, index: number, all: T[]) => void, self?: any): void;
  includes(value: T, from?: number): boolean;
  indexOf(value: T, from?: number): number;
  join(by?: string): string;
  keys(): ArrayIterator<number>;
  lastIndexOf(value: T, from?: number): number;
  map<U>(each: (value: T, index: number, all: T[]) => U, self?: any): U[];
  pop(): T | undefined;
  push(...added: T[]): number;
  reduce(each: (sum: T, value: T, index: number, all: T[]) => T): T;
  reduce(each: (sum: T, value: T, index: number, all: T[]) => T, start: T): T;
  reduce<U>(each: (sum: U, value: T, index: number, all: T[]) => U, start: U): U;
  reduceRight(each: (sum: T, value: T, index: number, all: T[]) => T): T;
  reduceRight(each: (sum: T, value: T, index: number, all: T[]) => T, start: T): T;
  reduceRight<U>(each: (sum: U, value: T, index: number, all: T[]) => U, start: U): U;
  reverse(): T[];
  shift(): T | undefined;
  slice(start?: number, end?: number): T[];
  some(test: (value: T, index: number, all: T[]) => unknown, self?: any): boolean;
  sort(compare?: (one: T, other: T) => number): this;
  splice(start: number, count?: number, ...added: T[]): T[];
  toReversed(): T[];
  toSorted(compare?: (one: T, other: T) => number): T[];
  toSpliced(start: number, count?: number, ...added: T[]): T[];
  toString(): string;
  unshift(...added: T[]): number;
  values(): ArrayIterator<T>;
  with(index: number, value: T): T[];
  [Symbol.iterator](): ArrayIterator<T>;
}
interface ArrayConstructor {
  new <T = any>(count?: number): T[];
  new <T>(...all: T[]): T[];
  <T = any>(count?: number): T[];
  <T>(...all: T[]): T[];
  from<T>(all: Iterable<T> | ArrayLike<T>): T[];
  from<T, U>(all: Iterable<T> | ArrayLike<T>, each: (value: T, index: number) => U, self?: any): U[];
  fromAsync<T>(all: AsyncIterable<T> | Iterable<T | PromiseLike<T>> | ArrayLike<T | PromiseLike<T>>): Promise<T[]>;
  isArray(value: any): value is any[];
  of<T>(...all: T[]): T[];
  readonly prototype: any[];
}
declare var Array: ArrayConstructor;

interface Map<K, V> {
  readonly size: number;
  clear(): void;
  delete(key: K): boolean;
  entries(): MapIterator<[K, V]>;
  forEach(each: (value: V, key: K, all: Map<K, V>) => void, self?: any): void;
  get(key: K): V | undefined;
  getOrInsert(key: K, value: V): V;
  getOrInsertComputed(key: K, make: (key: K) => V): V;
  has(key: K): boolean;
  keys(): MapIterator<K>;
  set(key: K, value: V): this;
  values(): MapIterator<V>;
  [Symbol.iterator](): MapIterator<[K, V]>;
}
interface ReadonlyMap<K, V> {
  readonly size: number;
  entries(): MapIterator<[K, V]>;
  forEach(each: (value: V, key: K, all: ReadonlyMap<K, V>) => void, self?: any): void;
  get(key: K): V | undefined;
  has(key: K): boolean;
  keys(): MapIterator<K>;
  values(): MapIterator<V>;
  [Symbol.iterator](): MapIterator<[K, V]>;
}
interface MapConstructor {
  new (): Map<any, any>;
  new <K, V>(entries?: readonly (readonly [K, V])[] | null): Map<K, V>;
  new <K, V>(entries?: Iterable<readonly [K, V]> | null): Map<K, V>;
  groupBy<K, T>(from: Iterable<T>, by: (value: T, index: number) => K): Map<K, T[]>;
  readonly prototype: Map<any, any>;
}
declare var Map: MapConstructor;
interface WeakMap<K, V> {
  delete(key: K): boolean;
  get(key: K): V | undefined;
  getOrInsert(key: K, value: V): V;
  getOrInsertComputed(key: K, make: (key: K) => V): V;
  has(key: K): boolean;
  set(key: K, value: V): this;
}
declare var WeakMap: {
  new <K, V>(entries?: readonly (readonly [K, V])[] | null): WeakMap<K, V>;
  readonly prototype: WeakMap<any, any>;
};
interface Set<T> {
  readonly size: number;
  add(value: T): this;
  clear(): void;
  delete(value: T): boolean;
  difference<U>(other: ReadonlySet<U>): Set<T>;
  entries(): SetIterator<[T, T]>;
  forEach(each: (value: T, again: T, all: Set<T>) => void, self?: any): void;
  has(value: T): boolean;
  intersection<U>(other: ReadonlySet<U>): Set<T & U>;
  isDisjointFrom(other: ReadonlySet<unknown>): boolean;
  isSubsetOf(other: ReadonlySet<unknown>): boolean;
  isSupersetOf(other: ReadonlySet<unknown>): boolean;
  keys(): SetIterator<T>;
  symmetricDifference<U>(other: ReadonlySet<U>): Set<T | U>;
  union<U>(other: ReadonlySet<U>): Set<T | U>;
  values(): SetIterator<T>;
  [Symbol.iterator](): SetIterator<T>;
}
interface ReadonlySet<T> {
  readonly size: number;
  entries(): SetIterator<[T, T]>;
  forEach(each: (value: T, again: T, all: ReadonlySet<T>) => void, self?: any): void;
  has(value: T): boolean;
  keys(): SetIterator<T>;
  values(): SetIterator<T>;
  [Symbol.iterator](): SetIterator<T>;
}
interface SetConstructor {
  new <T = any>(values?: readonly T[] | null): Set<T>;
  new <T>(values?: Iterable<T> | null): Set<T>;
  readonly prototype: Set<any>;
}
declare var Set: SetConstructor;
interface WeakSet<T> {
  add(value: T): this;
  delete(value: T): boolean;
  has(value: T): boolean;
}
declare var WeakSet: {
  new <T extends object = object>(values?: readonly T[] | null): WeakSet<T>;
  readonly prototype: WeakSet<any>;
};
interface WeakRef<T> {
  deref(): T | undefined;
}
declare var WeakRef: { new <T>(target: T): WeakRef<T>; readonly prototype: WeakRef<any> };
interface FinalizationRegistry<T> {
  register(target: any, held: T, token?: any): void;
  unregister(token: any): boolean;
}
declare var FinalizationRegistry: { new <T>(clean: (held: T) => void): FinalizationRegistry<T> };

// Results that come later.

interface PromiseLike<T> {
  then<A = T, B = never>(
    onValue?: ((value: T) => A | PromiseLike<A>) | null,
    onError?: ((reason: any) => B | PromiseLike<B>) | null,
  ): PromiseLike<A | B>;
}
interface Promise<T> {
  then<A = T, B = never>(
    onValue?: ((value: T) => A | PromiseLike<A>) | null,
    onError?: ((reason: any) => B | PromiseLike<B>) | null,
  ): Promise<A | B>;
  catch<B = never>(onError?: ((reason: any) => B | PromiseLike<B>) | null): Promise<T | B>;
  finally(onEnd?: (() => void) | null): Promise<T>;
}
interface PromiseFulfilledResult<T> {
  status: "fulfilled";
  value: T;
}
interface PromiseRejectedResult {
  status: "rejected";
  reason: any;
}
type PromiseSettledResult<T> = PromiseFulfilledResult<T> | PromiseRejectedResult;
interface PromiseWithResolvers<T> {
  promise: Promise<T>;
  resolve: (value: T | PromiseLike<T>) => void;
  reject: (reason?: any) => void;
}
interface PromiseConstructor {
  new <T>(
    run: (resolve: (value: T | PromiseLike<T>) => void, reject: (reason?: any) => void) => void,
  ): Promise<T>;
  all<T extends readonly unknown[] | []>(all: T): Promise<{ [K in keyof T]: Awaited<T[K]> }>;
  all<T>(all: Iterable<T | PromiseLike<T>>): Promise<Awaited<T>[]>;
  allSettled<T extends readonly unknown[] | []>(
    all: T,
  ): Promise<{ [K in keyof T]: PromiseSettledResult<Awaited<T[K]>> }>;
  allSettled<T>(all: Iterable<T | PromiseLike<T>>): Promise<PromiseSettledResult<Awaited<T>>[]>;
  any<T extends readonly unknown[] | []>(all: T): Promise<Awaited<T[number]>>;
  any<T>(all: Iterable<T | PromiseLike<T>>): Promise<Awaited<T>>;
  race<T extends readonly unknown[] | []>(all: T): Promise<Awaited<T[number]>>;
  race<T>(all: Iterable<T | PromiseLike<T>>): Promise<Awaited<T>>;
  reject<T = never>(reason?: any): Promise<T>;
  resolve(): Promise<void>;
  resolve<T>(value: T | PromiseLike<T>): Promise<Awaited<T>>;
  try<T, U extends unknown[]>(run: (...all: U) => T | PromiseLike<T>, ...all: U): Promise<Awaited<T>>;
  withResolvers<T>(): PromiseWithResolvers<T>;
  readonly prototype: Promise<any>;
}
declare var Promise: PromiseConstructor;

// Errors, dates, patterns and more.

interface ErrorOptions {
  cause?: unknown;
}
interface Error {
  name: string;
  message: string;
  stack?: string;
  cause?: unknown;
}
interface ErrorConstructor {
  new (message?: string, options?: ErrorOptions): Error;
  (message?: string, options?: ErrorOptions): Error;
  captureStackTrace(target: object, from?: Function): void;
  stackTraceLimit: number;
  readonly prototype: Error;
}
declare var Error: ErrorConstructor;
declare class EvalError extends Error {}
declare class RangeError extends Error {}
declare class ReferenceError extends Error {}
declare class SyntaxError extends Error {}
declare class TypeError extends Error {}
declare class URIError extends Error {}
declare class AggregateError extends Error {
  constructor(errors: Iterable<any>, message?: string);
  errors: any[];
}
declare class DOMException extends Error {
  constructor(message?: string, name?: string);
}

declare class Date {
  constructor(...all: any[]);
  static UTC(...all: number[]): number;
  static now(): number;
  static parse(text: string): number;
  getTime(): number;
  toISOString(): string;
}
interface RegExpMatchArray extends Array<string> {
  index?: number;
  input?: string;
  groups?: { [key: string]: string };
}
interface RegExpExecArray extends Array<string> {
  index: number;
  input: string;
  groups?: { [key: string]: string };
}
declare class RegExp {
  constructor(pattern: RegExp | string, flags?: string);
  exec(text: string): RegExpExecArray | null;
  test(text: string): boolean;
  readonly source: string;
  readonly flags: string;
  readonly global: boolean;
  lastIndex: number;
}
declare var JSON: {
  parse(text: string, each?: (this: any, key: string, value: any) => any): any;
  stringify(value: any, how?: any, space?: string | number): string;
};
interface Math {
  readonly PI: number;
  readonly E: number;
}
declare var Math: Math;
declare var Reflect: {
  apply(run: Function, self: any, all: ArrayLike<any>): any;
  construct(target: Function, all: ArrayLike<any>, from?: Function): any;
  defineProperty(target: object, key: PropertyKey, how: PropertyDescriptor & ThisType<any>): boolean;
  deleteProperty(target: object, key: PropertyKey): boolean;
  get(target: object, key: PropertyKey, self?: any): any;
  getOwnPropertyDescriptor(target: object, key: PropertyKey): PropertyDescriptor | undefined;
  getPrototypeOf(target: object): object | null;
  has(target: object, key: PropertyKey): boolean;
  isExtensible(target: object): boolean;
  ownKeys(target: object): (string | symbol)[];
  preventExtensions(target: object): boolean;
  set(target: object, key: PropertyKey, value: any, self?: any): boolean;
  setPrototypeOf(target: object, prototype: object | null): boolean;
};
interface ProxyHandler<T extends object> {
  apply?(target: T, self: any, all: any[]): any;
  construct?(target: T, all: any[], from: Function): object;
  defineProperty?(target: T, key: string | symbol, how: PropertyDescriptor): boolean;
  deleteProperty?(target: T, key: string | symbol): boolean;
  get?(target: T, key: string | symbol, self: any): any;
  getOwnPropertyDescriptor?(target: T, key: string | symbol): PropertyDescriptor | undefined;
  getPrototypeOf?(target: T): object | null;
  has?(target: T, key: string | symbol): boolean;
  isExtensible?(target: T): boolean;
  ownKeys?(target: T): ArrayLike<string | symbol>;
  preventExtensions?(target: T): boolean;
  set?(target: T, key: string | symbol, value: any, self: any): boolean;
  setPrototypeOf?(target: T, prototype: object | null): boolean;
}
declare var Proxy: { new <T extends object>(target: T, how: ProxyHandler<T>): T };
declare function structuredClone<T>(value: T, options?: any): T;
declare function parseInt(text: string, radix?: number): number;
declare function parseFloat(text: string): number;
declare function isNaN(value: number): boolean;
declare function isFinite(value: number): boolean;
declare function encodeURIComponent(part: any): string;
declare function decodeURIComponent(part: string): string;
declare function encodeURI(part: string): string;
declare function decodeURI(part: string): string;
declare function escape(text: string): string;
declare function unescape(text: string): string;
declare var NaN: number;
declare var Infinity: number;
declare var eval, arguments;
declare namespace Intl {}
declare namespace Atomics {}
declare namespace WebAssembly {}

// Bytes.

declare class ArrayBuffer {}
declare class SharedArrayBuffer {}
declare class DataView {}
interface ArrayBufferView {}
type ArrayBufferLike = ArrayBuffer | SharedArrayBuffer;
declare class Int8Array implements Iterable<number> { constructor(...all: any[]); [index: number]: number; [Symbol.iterator](): ArrayIterator<number>; }
declare class Uint8Array implements Iterable<number> { constructor(...all: any[]); [index: number]: number; [Symbol.iterator](): ArrayIterator<number>; }
declare class Uint8ClampedArray implements Iterable<number> { constructor(...all: any[]); [index: number]: number; [Symbol.iterator](): ArrayIterator<number>; }
declare class Int16Array implements Iterable<number> { constructor(...all: any[]); [index: number]: number; [Symbol.iterator](): ArrayIterator<number>; }
declare class Uint16Array implements Iterable<number> { constructor(...all: any[]); [index: number]: number; [Symbol.iterator](): ArrayIterator<number>; }
declare class Int32Array implements Iterable<number> { constructor(...all: any[]); [index: number]: number; [Symbol.iterator](): ArrayIterator<number>; }
declare class Uint32Array implements Iterable<number> { constructor(...all: any[]); [index: number]: number; [Symbol.iterator](): ArrayIterator<number>; }
declare class Float32Array implements Iterable<number> { constructor(...all: any[]); [index: number]: number; [Symbol.iterator](): ArrayIterator<number>; }
declare class Float64Array implements Iterable<number> { constructor(...all: any[]); [index: number]: number; [Symbol.iterator](): ArrayIterator<number>; }
declare class BigInt64Array implements Iterable<bigint> { constructor(...all: any[]); [index: number]: bigint; [Symbol.iterator](): ArrayIterator<bigint>; }
declare class BigUint64Array implements Iterable<bigint> { constructor(...all: any[]); [index: number]: bigint; [Symbol.iterator](): ArrayIterator<bigint>; }

// Decorators and disposal.

type ClassDecorator = <F extends Function>(target: F) => F | void;
type PropertyDecorator = (target: Object, key: string | symbol) => void;
type MethodDecorator = <T>(
  target: Object,
  key: string | symbol,
  how: TypedPropertyDescriptor<T>,
) => TypedPropertyDescriptor<T> | void;
type ParameterDecorator = (target: Object, key: string | symbol | undefined, index: number) => void;
interface Disposable {
  [Symbol.dispose](): void;
}
interface AsyncDisposable {
  [Symbol.asyncDispose](): PromiseLike<void>;
}
interface ClassDecoratorContext {}
interface ClassMethodDecoratorContext {}
interface ClassFieldDecoratorContext {}
interface ClassGetterDecoratorContext {}
interface ClassSetterDecoratorContext {}
interface ClassAccessorDecoratorContext {}
interface ImportMeta {}
