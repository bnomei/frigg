// Names that browsers, Node.js and test runners declare for every file. All that matters is that
// they are not something of the project, and what type a few of them pass on.

declare function setTimeout(run: (...all: any[]) => void, after?: number, ...all: any[]): any;
declare function setInterval(run: (...all: any[]) => void, after?: number, ...all: any[]): any;
declare function setImmediate(run: (...all: any[]) => void, ...all: any[]): any;
declare function queueMicrotask(run: () => void): void;
declare function requestAnimationFrame(run: (time: number) => void): number;
declare function requestIdleCallback(run: (deadline: IdleDeadline) => void, options?: any): number;
declare function clearTimeout(timer?: any): void;
declare function clearInterval(timer?: any): void;
declare function clearImmediate(timer?: any): void;
declare function cancelAnimationFrame(frame: number): void;
declare function cancelIdleCallback(call: number): void;
declare function fetch(from: any, how?: RequestInit): Promise<Response>;
declare function atob(text: string): string;
declare function btoa(text: string): string;
declare function alert(message?: any): void;
declare function confirm(message?: string): boolean;
declare function prompt(message?: string, text?: string): string | null;
declare function getComputedStyle(element: Element, part?: string | null): CSSStyleDeclaration;
declare function getSelection(): Selection | null;
declare function matchMedia(query: string): MediaQueryList;
declare function addEventListener(kind: string, run: (event: Event) => void, options?: any): void;
declare function removeEventListener(kind: string, run: (event: Event) => void, options?: any): void;

declare var console: Console;
declare var process: NodeJS.Process;
declare var window: Window;
declare var document: Document;
declare var navigator: Navigator;
declare var location: Location;
declare var history: History;
declare var screen: Screen;
declare var localStorage: Storage;
declare var sessionStorage: Storage;
declare var performance: Performance;
declare var crypto: Crypto;
declare var indexedDB: IDBFactory;
declare var caches: CacheStorage;
declare var customElements: CustomElementRegistry;
declare var __dirname: string;
declare var __filename: string;
declare var require: NodeRequire;
declare var module: NodeModule;
declare var exports: any;
declare var CSS, visualViewport, self, top, frames;
declare var innerWidth: number;
declare var innerHeight: number;
declare var devicePixelRatio: number;
declare var describe, it, test, suite, bench, vi, Deno, Bun;
declare var before, after, beforeEach, afterEach, beforeAll, afterAll;

// Projects add their own checks to these.
declare var expect: import("vitest").ExpectStatic;
declare namespace jest {
  interface Expect {}
  interface Matchers<R, T = {}> {}
}

declare module "vitest" {
  interface Matchers<T = any> {}
  interface AsymmetricMatchersContaining extends jest.Expect {
    readonly not: AsymmetricMatchersContaining;
  }
  interface Assertion<T = any> extends jest.Matchers<void, T>, Matchers<T> {
    readonly not: Assertion<T>;
    readonly resolves: Assertion<any>;
    readonly rejects: Assertion<any>;
  }
  interface ExpectStatic extends AsymmetricMatchersContaining {
    <T>(actual: T, message?: string): Assertion<T>;
    soft<T>(actual: T, message?: string): Assertion<T>;
    poll<T>(actual: () => T, options?: any): Assertion<T>;
  }
  const expect: ExpectStatic;
}

declare namespace NodeJS {
  interface Process {}
  interface Global {}
  interface Timeout {}
  interface Timer {}
  interface Immediate {}
  interface ProcessEnv {}
  interface ErrnoException extends Error {
    code?: string;
    errno?: number;
    path?: string;
    syscall?: string;
  }
  interface ReadableStream {}
  interface WritableStream {}
  interface ReadWriteStream {}
}
interface NodeRequire {}
interface NodeModule {}
declare class Buffer extends Uint8Array {}

interface Console {}
interface IdleDeadline {}
interface Crypto {}
interface ArrayBufferViewLike {}
interface RequestInit {}
interface ResponseInit {}
interface EventListenerObject {}
interface EventInit {}
interface CustomEventInit<T = any> {}
interface AddEventListenerOptions {}
interface EventListenerOptions {}
interface DOMRectInit {}
interface DOMRectReadOnly {}
interface MutationObserverInit {}
interface IntersectionObserverInit {}
interface ResizeObserverOptions {}
interface ScrollToOptions {}
interface ScrollIntoViewOptions {}
interface FocusOptions {}
interface MediaStreamConstraints {}
interface NotificationOptions {}
interface WindowEventMap {}
interface DocumentEventMap {}
interface HTMLElementEventMap {}
interface HTMLElementTagNameMap {}
interface GlobalEventHandlers {}
interface ElementCSSInlineStyle {}
interface ChildNode extends Node {}
interface ParentNode extends Node {}
interface FileSystemHandle {}
interface FileSystemFileHandle {}
interface FileSystemDirectoryHandle {}
type EventListener = (event: Event) => void;
type EventListenerOrEventListenerObject = EventListener | EventListenerObject;
type BodyInit = any;
type HeadersInit = any;
type RequestInfo = any;
type BlobPart = any;
type BufferSource = ArrayBufferView | ArrayBuffer;
type CanvasImageSource = any;
type FrameRequestCallback = (time: number) => void;
type DOMHighResTimeStamp = number;
type RequestCredentials = string;
type RequestMode = string;
type RequestCache = string;
type ScrollBehavior = string;
type KeyframeAnimationOptions = any;

declare class CustomEvent<T = any> extends Event {
  constructor(kind: string, options?: { detail?: T; bubbles?: boolean; cancelable?: boolean; composed?: boolean });
  readonly detail: T;
}
declare class MessageEvent<T = any> extends Event {
  readonly data: T;
}
declare class PromiseRejectionEvent extends Event {
  readonly promise: Promise<any>;
  readonly reason: any;
}
declare class ReadableStream<T = any> implements AsyncIterable<T> {
  constructor(source?: any, how?: any);
  [Symbol.asyncIterator](): AsyncIterableIterator<T>;
}
declare class WritableStream<T = any> { constructor(target?: any, how?: any); }
declare class TransformStream<I = any, O = any> {
  constructor(how?: any, first?: any, second?: any);
  readonly readable: ReadableStream<O>;
  readonly writable: WritableStream<I>;
}

declare class AbortController {}
declare class AbortSignal { readonly reason: any; }
declare class Animation {}
declare class AnimationEvent extends Event {}
declare class Attr {}
declare class Audio {}
declare class AudioBuffer {}
declare class AudioContext {}
declare class BeforeUnloadEvent extends Event {}
declare class Blob {}
declare class BroadcastChannel {}
declare class Cache {}
declare class CacheStorage {}
declare class CanvasGradient {}
declare class CanvasPattern {}
declare class CanvasRenderingContext2D {}
declare class CharacterData extends Node {}
declare class ClipboardEvent extends Event {}
declare class ClipboardItem {}
declare class CloseEvent extends Event {}
declare class Comment extends Node {}
declare class CompositionEvent extends Event {}
declare class CSSRule {}
declare class CSSStyleDeclaration {}
declare class CSSStyleRule {}
declare class CSSStyleSheet {}
declare class CustomElementRegistry {}
declare class DataTransfer {}
declare class DataTransferItem {}
declare class DOMMatrix {}
declare class DOMParser {}
declare class DOMPoint {}
declare class DOMRect {}
declare class DOMTokenList {}
declare class Document extends Node {}
declare class DocumentFragment extends Node {}
declare class DragEvent extends Event {}
declare class Element extends Node {}
declare class ErrorEvent extends Event { readonly error: any; }
declare class Event {}
declare class EventSource {}
declare class EventTarget {}
declare class File extends Blob {}
declare class FileList {}
declare class FileReader {}
declare class FocusEvent extends Event {}
declare class FontFace {}
declare class FormData {}
declare class Gamepad {}
declare class HTMLAnchorElement extends HTMLElement {}
declare class HTMLAudioElement extends HTMLElement {}
declare class HTMLBodyElement extends HTMLElement {}
declare class HTMLButtonElement extends HTMLElement {}
declare class HTMLCanvasElement extends HTMLElement {}
declare class HTMLCollection {}
declare class HTMLDialogElement extends HTMLElement {}
declare class HTMLDivElement extends HTMLElement {}
declare class HTMLElement extends Element {}
declare class HTMLFieldSetElement extends HTMLElement {}
declare class HTMLFormElement extends HTMLElement {}
declare class HTMLHeadElement extends HTMLElement {}
declare class HTMLHeadingElement extends HTMLElement {}
declare class HTMLHtmlElement extends HTMLElement {}
declare class HTMLIFrameElement extends HTMLElement {}
declare class HTMLImageElement extends HTMLElement {}
declare class HTMLInputElement extends HTMLElement {}
declare class HTMLLabelElement extends HTMLElement {}
declare class HTMLLIElement extends HTMLElement {}
declare class HTMLLinkElement extends HTMLElement {}
declare class HTMLMediaElement extends HTMLElement {}
declare class HTMLMetaElement extends HTMLElement {}
declare class HTMLOListElement extends HTMLElement {}
declare class HTMLOptionElement extends HTMLElement {}
declare class HTMLParagraphElement extends HTMLElement {}
declare class HTMLPreElement extends HTMLElement {}
declare class HTMLProgressElement extends HTMLElement {}
declare class HTMLScriptElement extends HTMLElement {}
declare class HTMLSelectElement extends HTMLElement {}
declare class HTMLSlotElement extends HTMLElement {}
declare class HTMLSourceElement extends HTMLElement {}
declare class HTMLSpanElement extends HTMLElement {}
declare class HTMLStyleElement extends HTMLElement {}
declare class HTMLTableCellElement extends HTMLElement {}
declare class HTMLTableElement extends HTMLElement {}
declare class HTMLTableRowElement extends HTMLElement {}
declare class HTMLTableSectionElement extends HTMLElement {}
declare class HTMLTemplateElement extends HTMLElement {}
declare class HTMLTextAreaElement extends HTMLElement {}
declare class HTMLUListElement extends HTMLElement {}
declare class HTMLVideoElement extends HTMLElement {}
declare class HashChangeEvent extends Event {}
declare class Headers {}
declare class History { readonly state: any; }
declare class IDBCursor {}
declare class IDBDatabase {}
declare class IDBFactory {}
declare class IDBIndex {}
declare class IDBKeyRange {}
declare class IDBObjectStore {}
declare class IDBOpenDBRequest extends IDBRequest<IDBDatabase> {}
declare class IDBRequest<T = any> { readonly result: T; }
declare class IDBTransaction {}
declare class IDBVersionChangeEvent extends Event {}
declare class Image extends HTMLImageElement {}
declare class ImageBitmap {}
declare class ImageData {}
declare class InputEvent extends Event {}
declare class IntersectionObserver {}
declare class IntersectionObserverEntry {}
declare class KeyboardEvent extends Event {}
declare class Location {}
declare class MathMLElement extends Element {}
declare class MediaQueryList {}
declare class MediaQueryListEvent extends Event {}
declare class MediaRecorder {}
declare class MediaStream {}
declare class MediaStreamTrack {}
declare class MessageChannel {}
declare class MessagePort {}
declare class MouseEvent extends Event {}
declare class MutationObserver {}
declare class MutationRecord {}
declare class NamedNodeMap {}
declare class Navigator {}
declare class Node extends EventTarget {}
declare class NodeFilter {}
declare class NodeIterator {}
declare class NodeList {}
declare class NodeListOf<T> implements Iterable<T> {
  [index: number]: T;
  [Symbol.iterator](): ArrayIterator<T>;
}
declare class Notification {}
declare class OffscreenCanvas {}
declare class Option extends HTMLOptionElement {}
declare class Path2D {}
declare class Performance {}
declare class PerformanceEntry {}
declare class PerformanceObserver {}
declare class PointerEvent extends MouseEvent {}
declare class PopStateEvent extends Event { readonly state: any; }
declare class ProgressEvent extends Event {}
declare class Range {}
declare class ReadableStreamDefaultReader { read(): Promise<{ done: boolean; value: any }>; }
declare class ReadableStreamDefaultController {}
declare class RTCDataChannel {}
declare class RTCPeerConnection {}
declare class Request { clone(): Request; json(): Promise<any>; }
declare class ResizeObserver {}
declare class ResizeObserverEntry {}
declare class Response { clone(): Response; json(): Promise<any>; }
declare class Screen {}
declare class Selection {}
declare class ServiceWorker {}
declare class ServiceWorkerRegistration {}
declare class ShadowRoot extends DocumentFragment {}
declare class SharedWorker {}
declare class Storage {}
declare class StorageEvent extends Event {}
declare class StyleSheet {}
declare class StyleSheetList {}
declare class SubmitEvent extends Event {}
declare class SVGElement extends Element {}
declare class SVGGElement extends SVGElement {}
declare class SVGPathElement extends SVGElement {}
declare class SVGSVGElement extends SVGElement {}
declare class SVGTextElement extends SVGElement {}
declare class Text extends Node {}
declare class TextDecoder {}
declare class TextEncoder {}
declare class TextMetrics {}
declare class Touch {}
declare class TouchEvent extends Event {}
declare class TouchList {}
declare class TransitionEvent extends Event {}
declare class TreeWalker {}
declare class UIEvent extends Event {}
declare class URL {}
declare class URLSearchParams {}
declare class ValidityState {}
declare class WebGL2RenderingContext {}
declare class WebGLRenderingContext {}
declare class WebSocket {}
declare class WheelEvent extends MouseEvent {}
declare class Window { readonly history: History; }
declare class Worker {}
declare class XMLHttpRequest { readonly response: any; }
declare class XMLSerializer {}
