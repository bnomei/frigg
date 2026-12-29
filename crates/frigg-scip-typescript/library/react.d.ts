// The part of React's interface that passes on types of the project, written from its
// documentation. Only repositories without React's own source use it.

declare module "react" {
  type Key = string | number;
  type ReactNode = any;
  type ElementType<P = any> = string | ComponentType<P>;
  type JSXElementConstructor<P> = ((props: P) => ReactNode) | (new (props: P) => Component<any, any>);
  interface ReactElement<P = any, T = any> {
    type: T;
    props: P;
    key: string | null;
  }
  interface ReactPortal extends ReactElement {}
  interface Attributes {
    key?: Key | null;
  }
  interface RefAttributes<T> extends Attributes {
    ref?: Ref<T>;
  }
  interface RefObject<T> {
    current: T;
  }
  interface MutableRefObject<T> {
    current: T;
  }
  type RefCallback<T> = (node: T | null) => void;
  type Ref<T> = RefCallback<T> | RefObject<T | null> | null;
  type ForwardedRef<T> = ((node: T | null) => void) | MutableRefObject<T | null> | null;
  type LegacyRef<T> = Ref<T>;

  interface FunctionComponent<P = {}> {
    (props: P): ReactNode;
    displayName?: string;
    defaultProps?: Partial<P>;
    propTypes?: any;
  }
  type FC<P = {}> = FunctionComponent<P>;
  type VFC<P = {}> = FunctionComponent<P>;
  type ComponentType<P = {}> = ComponentClass<P> | FunctionComponent<P>;
  interface ComponentClass<P = {}, S = any> {
    new (props: P, context?: any): Component<P, S>;
    displayName?: string;
    defaultProps?: Partial<P>;
  }
  interface NamedExoticComponent<P = {}> {
    (props: P): ReactNode;
    displayName?: string;
  }
  interface ExoticComponent<P = {}> {
    (props: P): ReactNode;
  }
  interface ForwardRefExoticComponent<P> {
    (props: P): ReactNode;
    displayName?: string;
    defaultProps?: Partial<P>;
  }
  interface MemoExoticComponent<T extends ComponentType<any>> {
    (props: ComponentProps<T>): ReactNode;
    readonly type: T;
    displayName?: string;
  }
  interface LazyExoticComponent<T extends ComponentType<any>> {
    (props: ComponentProps<T>): ReactNode;
  }
  type PropsWithChildren<P = unknown> = P & { children?: ReactNode };
  type PropsWithRef<P> = P;
  type PropsWithoutRef<P> = P;
  type ComponentProps<T> = T extends (props: infer P) => any ? P
    : T extends new (props: infer P, ...all: any[]) => any ? P
    : any;
  type ComponentPropsWithRef<T> = ComponentProps<T>;
  type ComponentPropsWithoutRef<T> = ComponentProps<T>;
  type ComponentRef<T> = any;
  type ElementRef<T> = any;

  class Component<P = {}, S = {}, SS = any> {
    constructor(props: P, context?: any);
    readonly props: Readonly<P>;
    state: Readonly<S>;
    context: unknown;
    refs: any;
    // <https://react.dev/reference/react/Component#setstate>: an object with the parts that change,
    // or a function that gives one.
    setState(
      nextState: Partial<S> | ((state: Readonly<S>, props: Readonly<P>) => Partial<S> | null) | null,
      callback?: () => void,
    ): void;
    forceUpdate(then?: () => void): void;
    render(): ReactNode;
    componentDidMount?(): void;
    componentDidUpdate?(before: Readonly<P>, state: Readonly<S>, snapshot?: SS): void;
    componentWillUnmount?(): void;
    componentDidCatch?(error: Error, info: ErrorInfo): void;
    shouldComponentUpdate?(next: Readonly<P>, state: Readonly<S>, context: any): boolean;
    getSnapshotBeforeUpdate?(before: Readonly<P>, state: Readonly<S>): SS | null;
  }
  class PureComponent<P = {}, S = {}, SS = any> extends Component<P, S, SS> {}
  interface ErrorInfo {}

  interface Context<T> {
    (props: ProviderProps<T>): ReactNode;
    Provider: (props: ProviderProps<T>) => ReactNode;
    Consumer: (props: ConsumerProps<T>) => ReactNode;
    displayName?: string;
  }
  interface ProviderProps<T> {
    value: T;
    children?: ReactNode;
  }
  interface ConsumerProps<T> {
    children: (value: T) => ReactNode;
  }
  type ContextType<C> = C extends Context<infer T> ? T : never;
  function createContext<T>(value: T): Context<T>;
  function useContext<T>(context: Context<T>): T;
  function use<T>(from: Context<T>): T;
  function use<T>(from: PromiseLike<T>): T;

  type SetStateAction<S> = S | ((before: S) => S);
  type Dispatch<A> = (value: A) => void;
  type DispatchWithoutAction = () => void;
  type Reducer<S, A> = (before: S, action: A) => S;
  type ReducerState<R> = R extends Reducer<infer S, any> ? S : never;
  type ReducerAction<R> = R extends Reducer<any, infer A> ? A : never;
  function useState<S>(start: S | (() => S)): [S, Dispatch<SetStateAction<S>>];
  function useState<S = undefined>(): [S | undefined, Dispatch<SetStateAction<S | undefined>>];
  function useReducer<S, A>(reducer: (before: S, action: A) => S, start: S): [S, Dispatch<A>];
  function useReducer<S, I, A>(
    reducer: (before: S, action: A) => S,
    start: I,
    make: (start: I) => S,
  ): [S, Dispatch<A>];
  function useRef<T>(start: T): RefObject<T>;
  function useRef<T>(start: T | null): RefObject<T | null>;
  function useRef<T = undefined>(): RefObject<T | undefined>;
  type DependencyList = readonly unknown[];
  type EffectCallback = () => void | (() => void);
  function useEffect(run: EffectCallback, on?: DependencyList): void;
  function useLayoutEffect(run: EffectCallback, on?: DependencyList): void;
  function useInsertionEffect(run: EffectCallback, on?: DependencyList): void;
  function useCallback<F extends Function>(run: F, on: DependencyList): F;
  function useMemo<T>(make: () => T, on: DependencyList): T;
  function useImperativeHandle<T, R extends T>(ref: Ref<T> | undefined, make: () => R, on?: DependencyList): void;
  function useDebugValue<T>(value: T, format?: (value: T) => any): void;
  function useDeferredValue<T>(value: T, start?: T): T;
  function useTransition(): [boolean, TransitionStartFunction];
  type TransitionStartFunction = (run: () => void) => void;
  function startTransition(run: () => void): void;
  function useId(): string;
  function useSyncExternalStore<T>(
    subscribe: (changed: () => void) => () => void,
    get: () => T,
    getOnServer?: () => T,
  ): T;
  function useOptimistic<S>(state: S): [S, (next: S | ((before: S) => S)) => void];
  function useOptimistic<S, A>(state: S, reducer: (before: S, action: A) => S): [S, (action: A) => void];
  function useActionState<S, P>(
    run: (before: S, given: P) => S | Promise<S>,
    start: S,
    link?: string,
  ): [S, (given: P) => void, boolean];
  function useEffectEvent<F extends Function>(run: F): F;

  function memo<P extends object>(
    component: FunctionComponent<P>,
    isSame?: (before: Readonly<P>, next: Readonly<P>) => boolean,
  ): NamedExoticComponent<P>;
  function memo<T extends ComponentType<any>>(
    component: T,
    isSame?: (before: Readonly<ComponentProps<T>>, next: Readonly<ComponentProps<T>>) => boolean,
  ): MemoExoticComponent<T>;
  type ForwardRefRenderFunction<T, P = {}> = (props: P, ref: ForwardedRef<T>) => ReactNode;
  function forwardRef<T, P = {}>(
    render: ForwardRefRenderFunction<T, P>,
  ): ForwardRefExoticComponent<P & RefAttributes<T>>;
  function lazy<T extends ComponentType<any>>(load: () => Promise<{ default: T }>): LazyExoticComponent<T>;
  function cache<F extends Function>(run: F): F;
  function createRef<T>(): RefObject<T | null>;
  function createElement(type: any, props?: any, ...children: ReactNode[]): ReactElement;
  function cloneElement(element: any, props?: any, ...children: ReactNode[]): ReactElement;
  function isValidElement<P>(value: any): value is ReactElement<P>;
  const Children: {
    map<T, C>(children: C | readonly C[], each: (child: C, index: number) => T): T[];
    forEach<C>(children: C | readonly C[], each: (child: C, index: number) => void): void;
    count(children: any): number;
    only<C>(children: C): C;
    toArray(children: any): ReactNode[];
  };
  const Fragment: ExoticComponent<{ children?: ReactNode }>;
  const StrictMode: ExoticComponent<{ children?: ReactNode }>;
  const Suspense: ExoticComponent<{ children?: ReactNode; fallback?: ReactNode }>;
  const Profiler: ExoticComponent<{ children?: ReactNode; id: string; onRender: (...all: any[]) => void }>;
  const version: string;

  interface SyntheticEvent<T = Element, E = Event> {
    nativeEvent: E;
    currentTarget: T;
  }
  interface CSSProperties {}
  type EventHandler<E extends SyntheticEvent<any>> = (event: E) => void;
  type ReactEventHandler<T = Element> = EventHandler<SyntheticEvent<T>>;

  export namespace JSX {
    interface Element extends ReactElement<any, any> {}
    type ElementType = any;
    interface ElementAttributesProperty { props: {} }
    interface ElementChildrenAttribute { children: {} }
    interface IntrinsicAttributes extends Attributes {}
    interface IntrinsicElements {}
  }

  import * as all from "react";
  export default all;
}

declare module "react/jsx-runtime" {
  export { JSX } from "react";
}
