# What the standard library of Nim declares, made by examples/library.rs.
# Copyright (C) 2006-2026 Andreas Rumpf and other contributors. Used under the MIT license, see LICENSES/nim.txt.
#module $std/algorithm.nim
type SortOrder* = enum
    Descending, Ascending
proc `*`*(x: int, order: SortOrder): int
proc fill*[T](a: var openArray[T], first, last: Natural, value: T)
proc fill*[T](a: var openArray[T], value: T)
proc reverse*[T](a: var openArray[T], first, last: Natural)
proc reverse*[T](a: var openArray[T])
proc reversed*[T](a: openArray[T]): seq[T]
proc reversed*[T](a: openArray[T], first: Natural, last: int): seq[T]
proc binarySearch*[T, K](a: openArray[T], key: K, cmp: proc(x: T, y: K): int): int
proc binarySearch*[T](a: openArray[T], key: T): int
proc lowerBound*[T, K](a: openArray[T], key: K, cmp: proc(x: T, k: K): int): int
proc lowerBound*[T](a: openArray[T], key: T): int
proc upperBound*[T, K](a: openArray[T], key: K, cmp: proc(x: T, k: K): int): int
proc upperBound*[T](a: openArray[T], key: T): int
func sort*[T](a: var openArray[T], cmp: proc(x, y: T): int, order = SortOrder.Ascending)
proc sort*[T](a: var openArray[T], order = SortOrder.Ascending)
proc sorted*[T](a: openArray[T], cmp: proc(x, y: T): int, order = SortOrder.Ascending): seq[T]
proc sorted*[T](a: openArray[T], order = SortOrder.Ascending): seq[T]
template sortedByIt*(seq1, op: untyped): untyped =
  var it {.inject.}: auto
func isSorted*[T](a: openArray[T], cmp: proc(x, y: T): int, order = SortOrder.Ascending): bool
proc isSorted*[T](a: openArray[T], order = SortOrder.Ascending): bool
proc merge*[T](result: var seq[T], x, y: openArray[T], cmp: proc(x, y: T): int)
proc merge*[T](result: var seq[T], x, y: openArray[T])
proc product*[T](x: openArray[seq[T]]): seq[seq[T]]
proc nextPermutation*[T](x: var openArray[T]): bool
proc prevPermutation*[T](x: var openArray[T]): bool
proc rotateLeft*[T](arg: var openArray[T]; slice: HSlice[int, int]; dist: int): int
proc rotateLeft*[T](arg: var openArray[T]; dist: int): int
proc rotatedLeft*[T](arg: openArray[T]; slice: HSlice[int, int], dist: int): seq[T]
proc rotatedLeft*[T](arg: openArray[T]; dist: int): seq[T]
#module $std/appdirs.nim
import std/paths
proc getHomeDir*(): Path
proc getDataDir*(): Path
proc getConfigDir*(): Path
proc getCacheDir*(): Path
proc getCacheDir*(app: Path): Path
proc getTempDir*(): Path
#module $std/assertions.nim
proc raiseAssert*(msg: string)
proc failedAssertImpl*(msg: string)
template assert*(cond: untyped, msg = "")
template doAssert*(cond: untyped, msg = "")
template onFailedAssert*(msg, code: untyped): untyped
template doAssertRaises*(exception: typedesc, code: untyped)
#module $std/async.nim
import std/asyncmacro
import std/asyncfutures
export asyncmacro, asyncfutures
#module $std/asyncdispatch.nim
import std/os
import std/heapqueue
import std/asyncstreams
import std/monotimes
import std/asyncfutures except callSoon
import std/nativesockets
import std/net
import std/deques
export Port, SocketFlag
export asyncfutures except callSoon
export asyncstreams
proc callSoon*(cbproc: proc())
import std/sets
type CompletionData* = object
    fd*: AsyncFD
    cb*: owned(proc(fd: AsyncFD, bytesTransferred: DWORD, errcode: OSErrorCode))
    cell*: ForeignCell
type PDispatcher* = ref object of PDispatcherBase
    handles*: HashSet[AsyncFD]
type CustomRef* = ref CustomObj
type AsyncFD* = distinct int
type AsyncEvent* = ptr AsyncEventImpl
type Callback* = proc(fd: AsyncFD): bool
proc `==`*(x: AsyncFD, y: AsyncFD): bool
proc newDispatcher*(): owned PDispatcher
proc setGlobalDispatcher*(disp: sink PDispatcher)
proc getGlobalDispatcher*(): PDispatcher
proc getIoHandler*(disp: PDispatcher): Handle
proc register*(fd: AsyncFD)
proc hasPendingOperations*(): bool
proc newCustom*(): CustomRef
proc recv*(socket: AsyncFD, size: int, flags = { SocketFlag.SafeDisconn }): owned(Future[string])
proc recvInto*(socket: AsyncFD, buf: pointer, size: int, flags = { SocketFlag.SafeDisconn }): owned(Future[int])
proc send*(socket: AsyncFD, buf: pointer, size: int, flags = { SocketFlag.SafeDisconn }): owned(Future[void])
proc sendTo*(socket: AsyncFD, data: pointer, size: int, saddr: ptr SockAddr, saddrLen: SockLen, flags = { SocketFlag.SafeDisconn }): owned(Future[void])
proc recvFromInto*(socket: AsyncFD, data: pointer, size: int, saddr: ptr SockAddr, saddrLen: ptr SockLen, flags = { SocketFlag.SafeDisconn }): owned(Future[int])
proc acceptAddr*(socket: AsyncFD, flags = { SocketFlag.SafeDisconn }, inheritable = defined(nimInheritHandles)): owned(Future[tuple[address: string, client: AsyncFD]])
proc closeSocket*(socket: AsyncFD)
proc unregister*(fd: AsyncFD)
proc contains*(disp: PDispatcher, fd: AsyncFD): bool
proc addRead*(fd: AsyncFD, cb: Callback)
proc addWrite*(fd: AsyncFD, cb: Callback)
proc addTimer*(timeout: int, oneshot: bool, cb: Callback)
proc addProcess*(pid: int, cb: Callback)
proc newAsyncEvent*(): AsyncEvent
proc trigger*(ev: AsyncEvent)
proc unregister*(ev: AsyncEvent)
proc close*(ev: AsyncEvent)
proc addEvent*(ev: AsyncEvent, cb: Callback)
from std / posix import EINTR, EAGAIN, EINPROGRESS, EWOULDBLOCK, MSG_PEEK, MSG_NOSIGNAL
from std / posix import accept4, SOCK_CLOEXEC
proc `==`*(x, y: AsyncFD): bool
proc `==`*(x, y: AsyncEvent): bool
proc setGlobalDispatcher*(disp: owned PDispatcher)
proc closeSocket*(sock: AsyncFD)
proc addSignal*(signal: int, cb: Callback)
proc drain*(timeout = 500)
proc poll*(timeout = 500)
proc createAsyncNativeSocket*(domain: cint, sockType: cint, protocol: cint, inheritable = defined(nimInheritHandles)): AsyncFD
proc createAsyncNativeSocket*(domain: Domain = Domain.AF_INET, sockType: SockType = SOCK_STREAM, protocol: Protocol = IPPROTO_TCP, inheritable = defined(nimInheritHandles)): AsyncFD
proc dial*(address: string, port: Port, protocol: Protocol = IPPROTO_TCP): owned(Future[AsyncFD])
proc connect*(socket: AsyncFD, address: string, port: Port, domain = Domain.AF_INET): owned(Future[void])
proc sleepAsync*(ms: int | float): owned(Future[void])
proc withTimeout*[T](fut: Future[T], timeout: int): owned(Future[bool])
proc accept*(socket: AsyncFD, flags = { SocketFlag.SafeDisconn }, inheritable = defined(nimInheritHandles)): owned(Future[AsyncFD])
proc send*(socket: AsyncFD, data: string, flags = { SocketFlag.SafeDisconn }): owned(Future[void])
import std/asyncmacro
export asyncmacro
proc readAll*(future: FutureStream[string]): owned(Future[string])
proc runForever*()
proc waitFor*[T](fut: Future[T]): T
proc activeDescriptors*(): int
import std/posix
proc maxDescriptors*(): int
proc scheduleCallbacks*(): bool
type PDispatcherBase = ref object of RootRef
    timers*: HeapQueue[tuple[finishAt: MonoTime, fut: Future[void]]]
    callbacks*: Deque[proc()]
type CustomObj = object of OVERLAPPED
    data*: CompletionData
type AsyncEventImpl = object
#module $std/asyncfile.nim
import std/asyncdispatch
type AsyncFile* = ref object
proc getFileSize*(f: AsyncFile): int64
proc newAsyncFile*(fd: AsyncFD): AsyncFile
proc openAsync*(filename: string, mode = fmRead): AsyncFile
proc readBuffer*(f: AsyncFile, buf: pointer, size: int): Future[int]
proc read*(f: AsyncFile, size: int): Future[string]
proc readLine*(f: AsyncFile): Future[string]
proc getFilePos*(f: AsyncFile): int64
proc setFilePos*(f: AsyncFile, pos: int64)
proc readAll*(f: AsyncFile): Future[string]
proc writeBuffer*(f: AsyncFile, buf: pointer, size: int): Future[void]
proc write*(f: AsyncFile, data: string): Future[void]
proc setFileSize*(f: AsyncFile, length: int64)
proc close*(f: AsyncFile)
proc writeFromStream*(f: AsyncFile, fs: FutureStream[string])
proc readToStream*(f: AsyncFile, fs: FutureStream[string])
#module $std/asyncfutures.nim
import std/tables
type FutureBase* = ref object of RootObj
    error*: ref Exception
    errorStackTrace*: string
type Future*[T] = ref object of FutureBase
type FutureVar*[T] = distinct Future[T]
type FutureError* = object of Defect
    cause*: FutureBase
const isFutureLoggingEnabled* = defined(futureLogging)
const NimAsyncContinueSuffix* = "NimAsyncContinue"
type FutureInfo* = object
    stackTrace*: seq[StackTraceEntry]
    fromProc*: string
proc getFuturesInProgress*(): var Table[FutureInfo, int]
proc getCallSoonProc*(): (proc(cbproc: proc()))
proc setCallSoonProc*(p:(proc(cbproc: proc())))
proc callSoon*(cbproc: proc())
proc newFuture*[T](fromProc: string = "unspecified"): owned(Future[T])
proc newFutureVar*[T](fromProc = "unspecified"): owned(FutureVar[T])
proc clean*[T](future: FutureVar[T])
proc complete*[T](future: Future[T], val: sink T)
proc complete*(future: Future[void], val = Future[void].default)
proc complete*[T](future: FutureVar[T])
proc complete*[T](future: FutureVar[T], val: sink T)
proc fail*[T](future: Future[T], error: ref Exception)
proc clearCallbacks*(future: FutureBase)
proc addCallback*(future: FutureBase, cb: proc())
proc addCallback*[T](future: Future[T], cb: proc(future: Future[T]))
proc `callback=`*(future: FutureBase, cb: proc())
proc `callback=`*[T](future: Future[T], cb: proc(future: Future[T]))
proc `$`*(stackTraceEntries: seq[StackTraceEntry]): string
proc read*[T](future: Future[T] | FutureVar[T]): lent T
proc read*(future: Future[void] | FutureVar[void])
proc readError*[T](future: Future[T]): ref Exception
proc mget*[T](future: FutureVar[T]): var T
proc finished*(future: FutureBase | FutureVar): bool
proc failed*(future: FutureBase): bool
proc asyncCheck*[T](future: Future[T])
proc `and`*[T, Y](fut1: Future[T], fut2: Future[Y]): Future[void]
proc `or`*[T, Y](fut1: Future[T], fut2: Future[Y]): Future[void]
proc all*[T](futs: varargs[Future[T]]): auto
#module $std/asynchttpserver.nim
import std/asyncdispatch
import std/asyncnet
import std/uri
import std/httpcore
from std / nativesockets import getLocalAddr, Domain, AF_INET, AF_INET6
export httpcore except parseHeader
type Request* = object
    client*: AsyncSocket
    reqMethod*: HttpMethod
    headers*: HttpHeaders
    protocol*: tuple[orig: string, major, minor: int]
    url*: Uri
    hostname*: string
    body*: string
type AsyncHttpServer* = ref object
proc getPort*(self: AsyncHttpServer): Port
proc newAsyncHttpServer*(reuseAddr = true, reusePort = false, maxBody = 8388608, readTimeout = 0): AsyncHttpServer
proc sendHeaders*(req: Request, headers: HttpHeaders): Future[void]
proc respond*(req: Request, code: HttpCode, content: string, headers: HttpHeaders = nil): Future[void]
const nimMaxDescriptorsFallback* = 16_000
proc listen*(server: AsyncHttpServer; port: Port; address = ""; domain = AF_INET)
proc shouldAcceptRequest*(server: AsyncHttpServer; assumedDescriptorsPerRequest = 5): bool
proc acceptRequest*(server: AsyncHttpServer, callback: proc(request: Request): Future[void])
proc serve*(server: AsyncHttpServer, port: Port, callback: proc(request: Request): Future[void], address = ""; assumedDescriptorsPerRequest = -1; domain = AF_INET)
proc close*(server: AsyncHttpServer)
#module $std/asyncjs.nim
type Future*[T] = ref object
    future*: T
type PromiseJs* = ref object
macro async*(arg: untyped): untyped
proc newPromise*[T](handler: proc(resolve: proc(response: T))): Future[T]
proc newPromise*(handler: proc(resolve: proc())): Future[void]
type Error* = ref object of JsRoot
    message*: cstring
    name*: cstring
type OnReject* = proc(reason: Error)
proc then*[T](future: Future[T], onSuccess: proc, onReject: OnReject = nil): auto
proc catch*[T](future: Future[T], onReject: OnReject): Future[void]
#module $std/asyncmacro.nim
import std/asyncfutures
template await*(f: typed): untyped
template await*[T](f: Future[T]): auto
macro async*(prc: untyped): untyped
macro multisync*(prc: untyped): untyped
#module $std/asyncnet.nim
import std/asyncdispatch
import std/nativesockets
import std/net
export SOBool
type AsyncSocket* = ref AsyncSocketDesc
proc newAsyncSocket*(fd: AsyncFD, domain: Domain = AF_INET, sockType: SockType = SOCK_STREAM, protocol: Protocol = IPPROTO_TCP, buffered = true, inheritable = defined(nimInheritHandles)): owned(AsyncSocket)
proc newAsyncSocket*(domain: Domain = AF_INET, sockType: SockType = SOCK_STREAM, protocol: Protocol = IPPROTO_TCP, buffered = true, inheritable = defined(nimInheritHandles)): owned(AsyncSocket)
proc getLocalAddr*(socket: AsyncSocket): (string, Port)
proc getPeerAddr*(socket: AsyncSocket): (string, Port)
proc newAsyncSocket*(domain, sockType, protocol: cint, buffered = true, inheritable = defined(nimInheritHandles)): owned(AsyncSocket)
proc dial*(address: string, port: Port, protocol = IPPROTO_TCP, buffered = true): owned(Future[AsyncSocket])
proc connect*(socket: AsyncSocket, address: string, port: Port)
proc recvInto*(socket: AsyncSocket, buf: pointer, size: int, flags = { SocketFlag.SafeDisconn }): owned(Future[int])
proc recv*(socket: AsyncSocket, size: int, flags = { SocketFlag.SafeDisconn }): owned(Future[string])
proc send*(socket: AsyncSocket, buf: pointer, size: int, flags = { SocketFlag.SafeDisconn })
proc send*(socket: AsyncSocket, data: string, flags = { SocketFlag.SafeDisconn })
proc acceptAddr*(socket: AsyncSocket, flags = { SocketFlag.SafeDisconn }, inheritable = defined(nimInheritHandles)): owned(Future[tuple[address: string, client: AsyncSocket]])
proc accept*(socket: AsyncSocket, flags = { SocketFlag.SafeDisconn }): owned(Future[AsyncSocket])
proc recvLineInto*(socket: AsyncSocket, resString: FutureVar[string], flags = { SocketFlag.SafeDisconn }, maxLength = MaxLineLength)
proc recvLine*(socket: AsyncSocket, flags = { SocketFlag.SafeDisconn }, maxLength = MaxLineLength): owned(Future[string])
proc listen*(socket: AsyncSocket, backlog = SOMAXCONN)
proc bindAddr*(socket: AsyncSocket, port = Port(0), address = "")
proc hasDataBuffered*(s: AsyncSocket): bool
proc connectUnix*(socket: AsyncSocket, path: string): owned(Future[void])
proc bindUnix*(socket: AsyncSocket, path: string)
proc close*(socket: AsyncSocket)
proc sslHandle*(self: AsyncSocket): SslPtr
proc wrapSocket*(ctx: SslContext, socket: AsyncSocket)
proc wrapConnectedSocket*(ctx: SslContext, socket: AsyncSocket, handshake: SslHandshakeType, hostname: string = "")
proc getPeerCertificates*(socket: AsyncSocket): seq[Certificate]
proc getSockOpt*(socket: AsyncSocket, opt: SOBool, level = SOL_SOCKET): bool
proc setSockOpt*(socket: AsyncSocket, opt: SOBool, value: bool, level = SOL_SOCKET)
proc isSsl*(socket: AsyncSocket): bool
proc getFd*(socket: AsyncSocket): SocketHandle
proc isClosed*(socket: AsyncSocket): bool
proc sendTo*(socket: AsyncSocket, address: string, port: Port, data: string, flags = { SocketFlag.SafeDisconn }): owned(Future[void])
proc recvFrom*(socket: AsyncSocket, data: FutureVar[string], size: int, address: FutureVar[string], port: FutureVar[Port], flags = { SocketFlag.SafeDisconn }): owned(Future[int])
proc recvFrom*(socket: AsyncSocket, size: int, flags = { SocketFlag.SafeDisconn }): owned(Future[tuple[data: string, address: string, port: Port]])
type AsyncSocketDesc = object
#module $std/asyncstreams.nim
import std/asyncfutures
type FutureStream*[T] = ref object
    error*: ref Exception
proc newFutureStream*[T](fromProc = "unspecified"): FutureStream[T]
proc complete*[T](future: FutureStream[T])
proc fail*[T](future: FutureStream[T], error: ref Exception)
proc `callback=`*[T](future: FutureStream[T], cb: proc(future: FutureStream[T]))
proc finished*[T](future: FutureStream[T]): bool
proc failed*[T](future: FutureStream[T]): bool
proc write*[T](future: FutureStream[T], value: T): Future[void]
proc read*[T](future: FutureStream[T]): owned(Future[(bool, T)])
proc len*[T](future: FutureStream[T]): int
#module $std/atomics.nim
type MemoryOrder* = enum
    moRelaxed, moConsume, moAcquire, moRelease, moAcquireRelease, moSequentiallyConsistent
type Atomic*[T] = object
type AtomicFlag* = object
proc load*[T](location: var Atomic[T]; order: MemoryOrder = moSequentiallyConsistent): T
proc store*[T](location: var Atomic[T]; desired: T; order: MemoryOrder = moSequentiallyConsistent)
proc exchange*[T](location: var Atomic[T]; desired: T; order: MemoryOrder = moSequentiallyConsistent): T
proc compareExchange*[T](location: var Atomic[T]; expected: var T; desired: T; order: MemoryOrder = moSequentiallyConsistent): bool
proc compareExchange*[T](location: var Atomic[T]; expected: var T; desired: T; success, failure: MemoryOrder): bool
proc compareExchangeWeak*[T](location: var Atomic[T]; expected: var T; desired: T; order: MemoryOrder = moSequentiallyConsistent): bool
proc compareExchangeWeak*[T](location: var Atomic[T]; expected: var T; desired: T; success, failure: MemoryOrder): bool
proc fetchAdd*[T: SomeInteger](location: var Atomic[T]; value: T; order: MemoryOrder = moSequentiallyConsistent): T
proc fetchSub*[T: SomeInteger](location: var Atomic[T]; value: T; order: MemoryOrder = moSequentiallyConsistent): T
proc fetchAnd*[T: SomeInteger](location: var Atomic[T]; value: T; order: MemoryOrder = moSequentiallyConsistent): T
proc fetchOr*[T: SomeInteger](location: var Atomic[T]; value: T; order: MemoryOrder = moSequentiallyConsistent): T
proc fetchXor*[T: SomeInteger](location: var Atomic[T]; value: T; order: MemoryOrder = moSequentiallyConsistent): T
proc testAndSet*(location: var AtomicFlag; order: MemoryOrder = moSequentiallyConsistent): bool
proc clear*(location: var AtomicFlag; order: MemoryOrder = moSequentiallyConsistent)
proc fence*(order: MemoryOrder)
proc signalFence*(order: MemoryOrder)
template nonAtomicType*(T: typedesc[Trivial]): untyped
proc load*[T: Trivial](location: var Atomic[T]; order: MemoryOrder = moSequentiallyConsistent): T
proc store*[T: Trivial](location: var Atomic[T]; desired: T; order: MemoryOrder = moSequentiallyConsistent)
proc exchange*[T: Trivial](location: var Atomic[T]; desired: T; order: MemoryOrder = moSequentiallyConsistent): T
proc compareExchange*[T: Trivial](location: var Atomic[T]; expected: var T; desired: T; success, failure: MemoryOrder): bool
proc compareExchangeWeak*[T: Trivial](location: var Atomic[T]; expected: var T; desired: T; success, failure: MemoryOrder): bool
proc compareExchange*[T: Trivial](location: var Atomic[T]; expected: var T; desired: T; order: MemoryOrder = moSequentiallyConsistent): bool
proc compareExchangeWeak*[T: Trivial](location: var Atomic[T]; expected: var T; desired: T; order: MemoryOrder = moSequentiallyConsistent): bool
proc load*[T: not Trivial](location: var Atomic[T]; order: MemoryOrder = moSequentiallyConsistent): T
proc store*[T: not Trivial](location: var Atomic[T]; desired: T; order: MemoryOrder = moSequentiallyConsistent)
proc exchange*[T: not Trivial](location: var Atomic[T]; desired: T; order: MemoryOrder = moSequentiallyConsistent): T
proc compareExchange*[T: not Trivial](location: var Atomic[T]; expected: var T; desired: T; success, failure: MemoryOrder): bool
proc compareExchangeWeak*[T: not Trivial](location: var Atomic[T]; expected: var T; desired: T; success, failure: MemoryOrder): bool
proc compareExchange*[T: not Trivial](location: var Atomic[T]; expected: var T; desired: T; order: MemoryOrder = moSequentiallyConsistent): bool
proc compareExchangeWeak*[T: not Trivial](location: var Atomic[T]; expected: var T; desired: T; order: MemoryOrder = moSequentiallyConsistent): bool
proc atomicInc*[T: SomeInteger](location: var Atomic[T]; value: T = 1)
proc atomicDec*[T: SomeInteger](location: var Atomic[T]; value: T = 1)
proc `+=`*[T: SomeInteger](location: var Atomic[T]; value: T)
proc `-=`*[T: SomeInteger](location: var Atomic[T]; value: T)
type Trivial = SomeNumber | bool | enum | ptr | pointer
#module $std/base64.nim
proc encode*[T: byte | char](s: openArray[T], safe = false): string
proc encode*[T: SomeInteger and not byte](s: openArray[T], safe = false): string
proc encodeMime*(s: string, lineLen = 75.Positive, newLine = "\r\n", safe = false): string
proc initDecodeTable*(): array[256, char]
proc decode*(s: string): string
#module $std/bitops.nim
func bitnot*[T: SomeInteger](x: T): T
macro bitand*[T: SomeInteger](x, y: T; z: varargs[T]): T
macro bitor*[T: SomeInteger](x, y: T; z: varargs[T]): T
macro bitxor*[T: SomeInteger](x, y: T; z: varargs[T]): T
type BitsRange*[T] = range[0..sizeof(T)* 8 -1]
func bitsliced*[T: SomeInteger](v: T; slice: Slice[int]): T
proc bitslice*[T: SomeInteger](v: var T; slice: Slice[int])
func toMask*[T: SomeInteger](slice: Slice[int]): T
proc masked*[T: SomeInteger](v, mask: T): T
func masked*[T: SomeInteger](v: T; slice: Slice[int]): T
proc mask*[T: SomeInteger](v: var T; mask: T)
proc mask*[T: SomeInteger](v: var T; slice: Slice[int])
func setMasked*[T: SomeInteger](v, mask: T): T
func setMasked*[T: SomeInteger](v: T; slice: Slice[int]): T
proc setMask*[T: SomeInteger](v: var T; mask: T)
proc setMask*[T: SomeInteger](v: var T; slice: Slice[int])
func clearMasked*[T: SomeInteger](v, mask: T): T
func clearMasked*[T: SomeInteger](v: T; slice: Slice[int]): T
proc clearMask*[T: SomeInteger](v: var T; mask: T)
proc clearMask*[T: SomeInteger](v: var T; slice: Slice[int])
func flipMasked*[T: SomeInteger](v, mask: T): T
func flipMasked*[T: SomeInteger](v: T; slice: Slice[int]): T
proc flipMask*[T: SomeInteger](v: var T; mask: T)
proc flipMask*[T: SomeInteger](v: var T; slice: Slice[int])
proc setBit*[T: SomeInteger](v: var T; bit: BitsRange[T])
proc clearBit*[T: SomeInteger](v: var T; bit: BitsRange[T])
proc flipBit*[T: SomeInteger](v: var T; bit: BitsRange[T])
macro setBits*(v: typed; bits: varargs[typed]): untyped
macro clearBits*(v: typed; bits: varargs[typed]): untyped
macro flipBits*(v: typed; bits: varargs[typed]): untyped
proc testBit*[T: SomeInteger](v: T; bit: BitsRange[T]): bool
func countSetBits*(x: SomeInteger): int
func popcount*(x: SomeInteger): int
func parityBits*(x: SomeInteger): int
func firstSetBit*(x: SomeInteger): int
func fastLog2*(x: SomeInteger): int
func countLeadingZeroBits*(x: SomeInteger): int
func countTrailingZeroBits*(x: SomeInteger): int
func rotateLeftBits*[T: SomeUnsignedInt](value: T, shift: range[0..(sizeof(T)* 8)]): T
func rotateRightBits*[T: SomeUnsignedInt](value: T, shift: range[0..(sizeof(T)* 8)]): T
func reverseBits*[T: SomeUnsignedInt](x: T): T
#module $std/browsers.nim
const osOpenCmd*: auto
proc openDefaultBrowser*(url: string)
proc openDefaultBrowser*()
#module $std/cgi.nim
import std/strtabs
import std/uri
export uri.encodeUrl, uri.decodeUrl
proc xmlEncode*(s: string): string
type CgiError* = object of IOError
type RequestMethod* = enum
    methodNone, methodPost, methodGet
proc cgiError*(msg: string)
iterator decodeData*(data: string): tuple[key, value: string]
iterator decodeData*(allowedMethods: set[RequestMethod] = { methodNone, methodPost, methodGet }): tuple[key, value: string]
proc readData*(allowedMethods: set[RequestMethod] = { methodNone, methodPost, methodGet }): StringTableRef
proc readData*(data: string): StringTableRef
proc validateData*(data: StringTableRef, validKeys: varargs[string])
proc getContentLength*(): string
proc getContentType*(): string
proc getDocumentRoot*(): string
proc getGatewayInterface*(): string
proc getHttpAccept*(): string
proc getHttpAcceptCharset*(): string
proc getHttpAcceptEncoding*(): string
proc getHttpAcceptLanguage*(): string
proc getHttpConnection*(): string
proc getHttpCookie*(): string
proc getHttpHost*(): string
proc getHttpReferer*(): string
proc getHttpUserAgent*(): string
proc getPathInfo*(): string
proc getPathTranslated*(): string
proc getQueryString*(): string
proc getRemoteAddr*(): string
proc getRemoteHost*(): string
proc getRemoteIdent*(): string
proc getRemotePort*(): string
proc getRemoteUser*(): string
proc getRequestMethod*(): string
proc getRequestURI*(): string
proc getScriptFilename*(): string
proc getScriptName*(): string
proc getServerAddr*(): string
proc getServerAdmin*(): string
proc getServerName*(): string
proc getServerPort*(): string
proc getServerProtocol*(): string
proc getServerSignature*(): string
proc getServerSoftware*(): string
proc setTestData*(keysvalues: varargs[string])
proc writeContentType*()
proc writeErrorMessage*(data: string)
proc setStackTraceStdout*()
proc setCookie*(name, value: string)
proc getCookie*(name: string): string
proc existsCookie*(name: string): bool
#module $std/chains.nim
template prepend*(header, node)
template append*(header, node)
template unlink*(header, node)
#module $std/cmdline.nim
const nimrtl*: auto
template getCommandLine*(): untyped
proc parseCmdLine*(c: string): seq[string]
proc paramCount*(): int
proc paramStr*(i: int): string
proc commandLineParams*(): seq[string]
#module $std/colors.nim
type Color* = distinct int
proc `==`*(a, b: Color): bool
proc `+`*(a, b: Color): Color
proc `-`*(a, b: Color): Color
proc extractRGB*(a: Color): tuple[r, g, b: range[0..255]]
proc intensity*(a: Color, f: float): Color
template mix*(a, b: Color, fn: untyped): untyped
const colAliceBlue* = Color(0xF0F8FF)
const colAntiqueWhite* = Color(0xFAEBD7)
const colAqua* = Color(0x00FFFF)
const colAquamarine* = Color(0x7FFFD4)
const colAzure* = Color(0xF0FFFF)
const colBeige* = Color(0xF5F5DC)
const colBisque* = Color(0xFFE4C4)
const colBlack* = Color(0x000000)
const colBlanchedAlmond* = Color(0xFFEBCD)
const colBlue* = Color(0x0000FF)
const colBlueViolet* = Color(0x8A2BE2)
const colBrown* = Color(0xA52A2A)
const colBurlyWood* = Color(0xDEB887)
const colCadetBlue* = Color(0x5F9EA0)
const colChartreuse* = Color(0x7FFF00)
const colChocolate* = Color(0xD2691E)
const colCoral* = Color(0xFF7F50)
const colCornflowerBlue* = Color(0x6495ED)
const colCornsilk* = Color(0xFFF8DC)
const colCrimson* = Color(0xDC143C)
const colCyan* = Color(0x00FFFF)
const colDarkBlue* = Color(0x00008B)
const colDarkCyan* = Color(0x008B8B)
const colDarkGoldenRod* = Color(0xB8860B)
const colDarkGray* = Color(0xA9A9A9)
const colDarkGreen* = Color(0x006400)
const colDarkGrey* = Color(0xA9A9A9)
const colDarkKhaki* = Color(0xBDB76B)
const colDarkMagenta* = Color(0x8B008B)
const colDarkOliveGreen* = Color(0x556B2F)
const colDarkorange* = Color(0xFF8C00)
const colDarkOrchid* = Color(0x9932CC)
const colDarkRed* = Color(0x8B0000)
const colDarkSalmon* = Color(0xE9967A)
const colDarkSeaGreen* = Color(0x8FBC8F)
const colDarkSlateBlue* = Color(0x483D8B)
const colDarkSlateGray* = Color(0x2F4F4F)
const colDarkSlateGrey* = Color(0x2F4F4F)
const colDarkTurquoise* = Color(0x00CED1)
const colDarkViolet* = Color(0x9400D3)
const colDeepPink* = Color(0xFF1493)
const colDeepSkyBlue* = Color(0x00BFFF)
const colDimGray* = Color(0x696969)
const colDimGrey* = Color(0x696969)
const colDodgerBlue* = Color(0x1E90FF)
const colFireBrick* = Color(0xB22222)
const colFloralWhite* = Color(0xFFFAF0)
const colForestGreen* = Color(0x228B22)
const colFuchsia* = Color(0xFF00FF)
const colGainsboro* = Color(0xDCDCDC)
const colGhostWhite* = Color(0xF8F8FF)
const colGold* = Color(0xFFD700)
const colGoldenRod* = Color(0xDAA520)
const colGray* = Color(0x808080)
const colGreen* = Color(0x008000)
const colGreenYellow* = Color(0xADFF2F)
const colGrey* = Color(0x808080)
const colHoneyDew* = Color(0xF0FFF0)
const colHotPink* = Color(0xFF69B4)
const colIndianRed* = Color(0xCD5C5C)
const colIndigo* = Color(0x4B0082)
const colIvory* = Color(0xFFFFF0)
const colKhaki* = Color(0xF0E68C)
const colLavender* = Color(0xE6E6FA)
const colLavenderBlush* = Color(0xFFF0F5)
const colLawnGreen* = Color(0x7CFC00)
const colLemonChiffon* = Color(0xFFFACD)
const colLightBlue* = Color(0xADD8E6)
const colLightCoral* = Color(0xF08080)
const colLightCyan* = Color(0xE0FFFF)
const colLightGoldenRodYellow* = Color(0xFAFAD2)
const colLightGray* = Color(0xD3D3D3)
const colLightGreen* = Color(0x90EE90)
const colLightGrey* = Color(0xD3D3D3)
const colLightPink* = Color(0xFFB6C1)
const colLightSalmon* = Color(0xFFA07A)
const colLightSeaGreen* = Color(0x20B2AA)
const colLightSkyBlue* = Color(0x87CEFA)
const colLightSlateGray* = Color(0x778899)
const colLightSlateGrey* = Color(0x778899)
const colLightSteelBlue* = Color(0xB0C4DE)
const colLightYellow* = Color(0xFFFFE0)
const colLime* = Color(0x00FF00)
const colLimeGreen* = Color(0x32CD32)
const colLinen* = Color(0xFAF0E6)
const colMagenta* = Color(0xFF00FF)
const colMaroon* = Color(0x800000)
const colMediumAquaMarine* = Color(0x66CDAA)
const colMediumBlue* = Color(0x0000CD)
const colMediumOrchid* = Color(0xBA55D3)
const colMediumPurple* = Color(0x9370DB)
const colMediumSeaGreen* = Color(0x3CB371)
const colMediumSlateBlue* = Color(0x7B68EE)
const colMediumSpringGreen* = Color(0x00FA9A)
const colMediumTurquoise* = Color(0x48D1CC)
const colMediumVioletRed* = Color(0xC71585)
const colMidnightBlue* = Color(0x191970)
const colMintCream* = Color(0xF5FFFA)
const colMistyRose* = Color(0xFFE4E1)
const colMoccasin* = Color(0xFFE4B5)
const colNavajoWhite* = Color(0xFFDEAD)
const colNavy* = Color(0x000080)
const colOldLace* = Color(0xFDF5E6)
const colOlive* = Color(0x808000)
const colOliveDrab* = Color(0x6B8E23)
const colOrange* = Color(0xFFA500)
const colOrangeRed* = Color(0xFF4500)
const colOrchid* = Color(0xDA70D6)
const colPaleGoldenRod* = Color(0xEEE8AA)
const colPaleGreen* = Color(0x98FB98)
const colPaleTurquoise* = Color(0xAFEEEE)
const colPaleVioletRed* = Color(0xDB7093)
const colPapayaWhip* = Color(0xFFEFD5)
const colPeachPuff* = Color(0xFFDAB9)
const colPeru* = Color(0xCD853F)
const colPink* = Color(0xFFC0CB)
const colPlum* = Color(0xDDA0DD)
const colPowderBlue* = Color(0xB0E0E6)
const colPurple* = Color(0x800080)
const colRebeccaPurple* = Color(0x663399)
const colRed* = Color(0xFF0000)
const colRosyBrown* = Color(0xBC8F8F)
const colRoyalBlue* = Color(0x4169E1)
const colSaddleBrown* = Color(0x8B4513)
const colSalmon* = Color(0xFA8072)
const colSandyBrown* = Color(0xF4A460)
const colSeaGreen* = Color(0x2E8B57)
const colSeaShell* = Color(0xFFF5EE)
const colSienna* = Color(0xA0522D)
const colSilver* = Color(0xC0C0C0)
const colSkyBlue* = Color(0x87CEEB)
const colSlateBlue* = Color(0x6A5ACD)
const colSlateGray* = Color(0x708090)
const colSlateGrey* = Color(0x708090)
const colSnow* = Color(0xFFFAFA)
const colSpringGreen* = Color(0x00FF7F)
const colSteelBlue* = Color(0x4682B4)
const colTan* = Color(0xD2B48C)
const colTeal* = Color(0x008080)
const colThistle* = Color(0xD8BFD8)
const colTomato* = Color(0xFF6347)
const colTurquoise* = Color(0x40E0D0)
const colViolet* = Color(0xEE82EE)
const colWheat* = Color(0xF5DEB3)
const colWhite* = Color(0xFFFFFF)
const colWhiteSmoke* = Color(0xF5F5F5)
const colYellow* = Color(0xFFFF00)
const colYellowGreen* = Color(0x9ACD32)
proc `$`*(c: Color): string
proc parseColor*(name: string): Color
proc isColor*(name: string): bool
proc rgb*(r, g, b: range[0..255]): Color
#module $std/compilesettings.nim
type SingleValueSetting* {.pure.} = enum
    arguments, outFile, outDir, nimcacheDir, projectName, projectPath, projectFull, command, commandLine, linkOptions, compileOptions, ccompilerPath, backend, libPath, gc, mm
type MultipleValueSetting* {.pure.} = enum
    nimblePaths, searchPaths, lazyPaths, commandArgs, cincludes, clibs
proc querySetting*(setting: SingleValueSetting): string
proc querySettingSeq*(setting: MultipleValueSetting): seq[string]
#module $std/complex.nim
type Complex*[T: SomeFloat] = object
    re*, im*: T
type Complex64* = Complex[float64]
type Complex32* = Complex[float32]
func complex*[T: SomeFloat](re: T; im: T = 0.0): Complex[T]
func complex32*(re: float32; im: float32 = 0.0): Complex32
func complex64*(re: float64; im: float64 = 0.0): Complex64
template im*(arg: typedesc[float32]): Complex32
template im*(arg: typedesc[float64]): Complex64
template im*(arg: float32): Complex32
template im*(arg: float64): Complex64
func abs*[T](z: Complex[T]): T
func abs2*[T](z: Complex[T]): T
func sgn*[T](z: Complex[T]): Complex[T]
func conjugate*[T](z: Complex[T]): Complex[T]
func inv*[T](z: Complex[T]): Complex[T]
func `==`*[T](x, y: Complex[T]): bool
func `+`*[T](x: T; y: Complex[T]): Complex[T]
func `+`*[T](x: Complex[T]; y: T): Complex[T]
func `+`*[T](x, y: Complex[T]): Complex[T]
func `-`*[T](z: Complex[T]): Complex[T]
func `-`*[T](x: T; y: Complex[T]): Complex[T]
func `-`*[T](x: Complex[T]; y: T): Complex[T]
func `-`*[T](x, y: Complex[T]): Complex[T]
func `*`*[T](x: T; y: Complex[T]): Complex[T]
func `*`*[T](x: Complex[T]; y: T): Complex[T]
func `*`*[T](x, y: Complex[T]): Complex[T]
func `/`*[T](x: Complex[T]; y: T): Complex[T]
func `/`*[T](x: T; y: Complex[T]): Complex[T]
func `/`*[T](x, y: Complex[T]): Complex[T]
func `+=`*[T](x: var Complex[T]; y: Complex[T])
func `-=`*[T](x: var Complex[T]; y: Complex[T])
func `*=`*[T](x: var Complex[T]; y: Complex[T])
func `/=`*[T](x: var Complex[T]; y: Complex[T])
func sqrt*[T](z: Complex[T]): Complex[T]
func exp*[T](z: Complex[T]): Complex[T]
func ln*[T](z: Complex[T]): Complex[T]
func log10*[T](z: Complex[T]): Complex[T]
func log2*[T](z: Complex[T]): Complex[T]
func pow*[T](x, y: Complex[T]): Complex[T]
func pow*[T](x: Complex[T]; y: T): Complex[T]
func sin*[T](z: Complex[T]): Complex[T]
func arcsin*[T](z: Complex[T]): Complex[T]
func cos*[T](z: Complex[T]): Complex[T]
func arccos*[T](z: Complex[T]): Complex[T]
func tan*[T](z: Complex[T]): Complex[T]
func arctan*[T](z: Complex[T]): Complex[T]
func cot*[T](z: Complex[T]): Complex[T]
func arccot*[T](z: Complex[T]): Complex[T]
func sec*[T](z: Complex[T]): Complex[T]
func arcsec*[T](z: Complex[T]): Complex[T]
func csc*[T](z: Complex[T]): Complex[T]
func arccsc*[T](z: Complex[T]): Complex[T]
func sinh*[T](z: Complex[T]): Complex[T]
func arcsinh*[T](z: Complex[T]): Complex[T]
func cosh*[T](z: Complex[T]): Complex[T]
func arccosh*[T](z: Complex[T]): Complex[T]
func tanh*[T](z: Complex[T]): Complex[T]
func arctanh*[T](z: Complex[T]): Complex[T]
func coth*[T](z: Complex[T]): Complex[T]
func arccoth*[T](z: Complex[T]): Complex[T]
func sech*[T](z: Complex[T]): Complex[T]
func arcsech*[T](z: Complex[T]): Complex[T]
func csch*[T](z: Complex[T]): Complex[T]
func arccsch*[T](z: Complex[T]): Complex[T]
func phase*[T](z: Complex[T]): T
func polar*[T](z: Complex[T]): tuple[r, phi: T]
func rect*[T](r, phi: T): Complex[T]
func almostEqual*[T: SomeFloat](x, y: Complex[T]; unitsInLastPlace: Natural = 4): bool
func `$`*(z: Complex): string
proc formatValue*(result: var string; value: Complex; specifier: string)
#module $std/cookies.nim
import std/strtabs
import std/times
type SameSite* {.pure.} = enum
    Default, None, Lax, Strict
proc parseCookies*(s: string): StringTableRef
proc setCookie*(key, value: string, domain = "", path = "", expires = "", noName = false, secure = false, httpOnly = false, maxAge = none(int), sameSite = SameSite.Default): string
proc setCookie*(key, value: string, expires: DateTime | Time, domain = "", path = "", noName = false, secure = false, httpOnly = false, maxAge = none(int), sameSite = SameSite.Default): string
#module $std/coro.nim
proc nimGC_setStackBottom*(theStackBottom: pointer)
proc coroExecWithStack*(fn: pointer, stack: pointer)
type CoroutineRef* = ref object
proc suspend*(sleepTime: float = 0)
proc start*(c: proc(), stacksize: int = defaultStackSize): CoroutineRef
proc run*()
proc alive*(c: CoroutineRef): bool
proc wait*(c: CoroutineRef, interval = 0.01)
#module $std/cpuinfo.nim
const nimrtl*: auto
proc countProcessors*(): int
#module $std/cpuload.nim
type ThreadPoolAdvice* = enum
    doNothing, doCreateThread, doShutdownThread
type ThreadPoolState* = object
    calls*: int
proc advice*(s: var ThreadPoolState): ThreadPoolAdvice
#module $std/critbits.nim
type CritBitTree*[T] = object
func len*[T](c: CritBitTree[T]): int
func contains*[T](c: CritBitTree[T], key: string): bool
func hasKey*[T](c: CritBitTree[T], key: string): bool
proc excl*[T](c: var CritBitTree[T], key: string)
proc missingOrExcl*[T](c: var CritBitTree[T], key: string): bool
proc containsOrIncl*[T](c: var CritBitTree[T], key: string, val: sink T): bool
proc containsOrIncl*(c: var CritBitTree[void], key: string): bool
proc inc*(c: var CritBitTree[int]; key: string, val: int = 1)
proc incl*(c: var CritBitTree[void], key: string)
proc incl*[T](c: var CritBitTree[T], key: string, val: sink T)
proc `[]=`*[T](c: var CritBitTree[T], key: string, val: sink T)
func `[]`*[T](c: CritBitTree[T], key: string): lent T
func `[]`*[T](c: var CritBitTree[T], key: string): var T
iterator keys*[T](c: CritBitTree[T]): string
iterator values*[T](c: CritBitTree[T]): lent T
iterator mvalues*[T](c: var CritBitTree[T]): var T
iterator items*[T](c: CritBitTree[T]): string
iterator pairs*[T](c: CritBitTree[T]): tuple[key: string, val: T]
iterator mpairs*[T](c: var CritBitTree[T]): tuple[key: string, val: var T]
iterator keysWithPrefix*[T](c: CritBitTree[T], prefix: string): string
iterator valuesWithPrefix*[T](c: CritBitTree[T], prefix: string): lent T
iterator mvaluesWithPrefix*[T](c: var CritBitTree[T], prefix: string): var T
iterator itemsWithPrefix*[T](c: CritBitTree[T], prefix: string): string
iterator pairsWithPrefix*[T](c: CritBitTree[T], prefix: string): tuple[key: string, val: T]
iterator mpairsWithPrefix*[T](c: var CritBitTree[T], prefix: string): tuple[key: string, val: var T]
func `$`*[T](c: CritBitTree[T]): string
func commonPrefixLen*[T](c: CritBitTree[T]): int
proc toCritBitTree*[T](pairs: sink openArray[(string, T)]): CritBitTree[T]
proc toCritBitTree*(items: sink openArray[string]): CritBitTree[void]
#module $std/cstrutils.nim
const nimrtl*: auto
func startsWith*(s, prefix: cstring): bool
func endsWith*(s, suffix: cstring): bool
func cmpIgnoreStyle*(a, b: cstring): int
func cmpIgnoreCase*(a, b: cstring): int
#module $std/decls.nim
macro byaddr*(sect)
#module $std/deques.nim
import std/hashes
type Deque*[T] = object
const defaultInitialSize* = 4
func len*(deq: Deque): int
func low*(deq: Deque): int
func high*(deq: Deque): int
proc `=destroy`*[T](deq: var Deque[T])
func initDeque*[T](initialSize: int = defaultInitialSize): Deque[T]
func `[]`*[T](deq: Deque[T], i: Natural): lent T
func `[]`*[T](deq: var Deque[T], i: Natural): var T
proc `[]=`*[T](deq: var Deque[T], i: Natural, val: sink T)
func `[]`*[T](deq: Deque[T], i: BackwardsIndex): lent T
func `[]`*[T](deq: var Deque[T], i: BackwardsIndex): var T
proc `[]=`*[T](deq: var Deque[T], i: BackwardsIndex, x: sink T)
iterator items*[T](deq: Deque[T]): lent T
iterator mitems*[T](deq: var Deque[T]): var T
iterator pairs*[T](deq: Deque[T]): tuple[key: int, val: T]
func contains*[T](deq: Deque[T], item: T): bool
proc addFirst*[T](deq: var Deque[T], item: sink T)
proc addLast*[T](deq: var Deque[T], item: sink T)
func toDeque*[T](x: openArray[T]): Deque[T]
proc toDequeSink*[T](x: sink seq[T]): Deque[T]
func peekFirst*[T](deq: Deque[T]): lent T
func peekLast*[T](deq: Deque[T]): lent T
func peekFirst*[T](deq: var Deque[T]): var T
func peekLast*[T](deq: var Deque[T]): var T
proc popFirst*[T](deq: var Deque[T]): T
proc popLast*[T](deq: var Deque[T]): T
proc clear*[T](deq: var Deque[T])
proc shrink*[T](deq: var Deque[T], fromFirst = 0, fromLast = 0)
proc `$`*[T](deq: Deque[T]): string
func `==`*[T](deq1, deq2: Deque[T]): bool
func hash*[T](deq: Deque[T]): Hash
#module $std/dirs.nim
from std / paths import Path, ReadDirEffect, WriteDirEffect
export PathComponent
proc dirExists*(dir: Path): bool
proc createDir*(dir: Path)
proc existsOrCreateDir*(dir: Path): bool
proc removeDir*(dir: Path, checkDir = false)
proc moveDir*(source, dest: Path)
iterator walkDir*(dir: Path; relative = false, checkDir = false, skipSpecial = false): tuple[kind: PathComponent, path: Path]
iterator walkDirRec*(dir: Path, yieldFilter = { pcFile }, followFilter = { pcDir }, relative = false, checkDir = false, skipSpecial = false): Path
proc setCurrentDir*(newDir: Path)
proc copyDir*(source, dest: Path; skipSpecial = false)
proc copyDirWithPermissions*(source, dest: Path; ignorePermissionErrors = true, skipSpecial = false)
#module $std/distros.nim
type Distribution* {.pure.} = enum
    Windows, Posix, MacOSX, Linux, Ubuntu, Debian, Gentoo, Fedora, RedHat, OpenSUSE, Manjaro, Elementary, Zorin, CentOS, Deepin, ArchLinux, Artix, Antergos, PCLinuxOS, Mageia, LXLE, Solus, Lite, Slackware, Androidx86, Puppy, Peppermint, Tails, AntiX, Kali, SparkyLinux, Apricity, BlackLab, Bodhi, TrueOS, ArchBang, KaOS, WattOS, Korora, Simplicity, RemixOS, OpenMandriva, Netrunner, Alpine, BlackArch, Ultimate, Gecko, Parrot, KNOPPIX, GhostBSD, Sabayon, Salix, Q4OS, ClearOS, Container, ROSA, Zenwalk, Parabola, ChaletOS, BackBox, MXLinux, Vector, Maui, Qubes, RancherOS, Oracle, TinyCore, Robolinux, Trisquel, Voyager, Clonezilla, SteamOS, Absolute, NixOS, AUSTRUMI, Arya, Porteus, AVLinux, Elive, Bluestar, SliTaz, Solaris, Chakra, Wifislax, Scientific, ExTiX, Rockstor, GoboLinux, Void, BSD, FreeBSD, NetBSD, OpenBSD, DragonFlyBSD, Haiku, Illumos, OpenIndiana, OmniOS, SmartOS, Tribblix
const LacksDevPackages*: auto
template detectOs*(d: untyped): bool
var foreignDeps*: seq[string]
proc foreignCmd*(cmd: string; requiresSudo = false)
proc foreignDepInstallCmd*(foreignPackageName: string): (string, bool)
proc foreignDep*(foreignPackageName: string)
proc echoForeignDeps*()
#module $std/dom.nim
const DomApiVersion* = 3
type EventTarget* = ref object of RootObj
    onabort*: proc(event: Event)
    onblur*: proc(event: Event)
    onchange*: proc(event: Event)
    onclick*: proc(event: Event)
    ondblclick*: proc(event: Event)
    onerror*: proc(event: Event)
    onfocus*: proc(event: Event)
    onkeydown*: proc(event: Event)
    onkeypress*: proc(event: Event)
    onkeyup*: proc(event: Event)
    onload*: proc(event: Event)
    onmousedown*: proc(event: Event)
    onmousemove*: proc(event: Event)
    onmouseout*: proc(event: Event)
    onmouseover*: proc(event: Event)
    onmouseup*: proc(event: Event)
    onreset*: proc(event: Event)
    onselect*: proc(event: Event)
    onstorage*: proc(event: Event)
    onsubmit*: proc(event: Event)
    onunload*: proc(event: Event)
    onloadstart*: proc(event: Event)
    onprogress*: proc(event: Event)
    onloadend*: proc(event: Event)
type DomEvent* {.pure.} = enum
    Abort, BeforeInput, Blur, Click, CompositionEnd, CompositionStart, CompositionUpdate, DblClick, Error, Focus, FocusIn, FocusOut, Input, KeyDown, KeyPress, KeyUp, Load, MouseDown, MouseEnter, MouseLeave, MouseMove, MouseOut, MouseOver, MouseUp, Resize, Scroll, Select, Storage, Unload, Wheel
type PerformanceMemory* = ref object
    jsHeapSizeLimit*: float
    totalJSHeapSize*: float
    usedJSHeapSize*: float
type PerformanceTiming* = ref object
    connectStart*: float
    domComplete*: float
    domContentLoadedEventEnd*: float
    domContentLoadedEventStart*: float
    domInteractive*: float
    domLoading*: float
    domainLookupEnd*: float
    domainLookupStart*: float
    fetchStart*: float
    loadEventEnd*: float
    loadEventStart*: float
    navigationStart*: float
    redirectEnd*: float
    redirectStart*: float
    requestStart*: float
    responseEnd*: float
    responseStart*: float
    secureConnectionStart*: float
    unloadEventEnd*: float
    unloadEventStart*: float
type Performance* = ref object
    memory*: PerformanceMemory
    timing*: PerformanceTiming
type Range* = ref object
    collapsed*: bool
    commonAncestorContainer*: Node
    endContainer*: Node
    endOffset*: int
    startContainer*: Node
    startOffset*: int
type Selection* = ref object
    anchorNode*: Node
    anchorOffset*: int
    focusNode*: Node
    focusOffset*: int
    isCollapsed*: bool
    rangeCount*: int
    `type`*: cstring
type Storage* = ref object
type Window* = ref object of EventTarget
    document*: Document
    event*: Event
    history*: History
    location*: Location
    closed*: bool
    defaultStatus*: cstring
    devicePixelRatio*: float
    innerHeight*, innerWidth*: int
    locationbar*: ref LocationBar
    menubar*: ref MenuBar
    name*: cstring
    outerHeight*, outerWidth*: int
    pageXOffset*, pageYOffset*: int
    scrollX*: float
    scrollY*: float
    personalbar*: ref PersonalBar
    scrollbars*: ref ScrollBars
    statusbar*: ref StatusBar
    status*: cstring
    toolbar*: ref ToolBar
    frames*: seq[Frame]
    screen*: Screen
    performance*: Performance
    onpopstate*: proc(event: Event)
    localStorage*: Storage
    sessionStorage*: Storage
    parent*: Window
type Frame* = ref object of Window
type ClassList* = ref object of RootObj
type NodeType* = enum
    ElementNode, AttributeNode, TextNode, CDATANode, EntityRefNode, EntityNode, ProcessingInstructionNode, CommentNode, DocumentNode, DocumentTypeNode, DocumentFragmentNode, NotationNode
type Node* = ref object of EventTarget
    attributes*: seq[Node]
    childNodes*: seq[Node]
    children*: seq[Node]
    data*: cstring
    firstChild*: Node
    lastChild*: Node
    nextSibling*: Node
    nodeName*: cstring
    nodeType*: NodeType
    nodeValue*: cstring
    parentNode*: Node
    content*: Node
    previousSibling*: Node
    ownerDocument*: Document
    innerHTML*: cstring
    outerHTML*: cstring
    innerText*: cstring
    textContent*: cstring
    style*: Style
    baseURI*: cstring
    parentElement*: Element
    isConnected*: bool
type Document* = ref object of Node
    activeElement*: Element
    documentElement*: Element
    alinkColor*: cstring
    bgColor*: cstring
    body*: Element
    charset*: cstring
    cookie*: cstring
    defaultCharset*: cstring
    fgColor*: cstring
    head*: Element
    hidden*: bool
    lastModified*: cstring
    linkColor*: cstring
    referrer*: cstring
    title*: cstring
    URL*: cstring
    visibilityState*: cstring
    vlinkColor*: cstring
    anchors*: seq[AnchorElement]
    forms*: seq[FormElement]
    images*: seq[ImageElement]
    applets*: seq[Element]
    embeds*: seq[EmbedElement]
    links*: seq[LinkElement]
    fonts*: FontFaceSet
type Element* = ref object of Node
    className*: cstring
    classList*: ClassList
    checked*: bool
    defaultChecked*: bool
    defaultValue*: cstring
    disabled*: bool
    form*: FormElement
    name*: cstring
    readOnly*: bool
    options*: seq[OptionElement]
    selectedOptions*: seq[OptionElement]
    clientWidth*, clientHeight*: int
    contentEditable*: cstring
    isContentEditable*: bool
    dir*: cstring
    offsetHeight*: int
    offsetWidth*: int
    offsetLeft*: int
    offsetTop*: int
type ValidityState* = ref object
    badInput*: bool
    customError*: bool
    patternMismatch*: bool
    rangeOverflow*: bool
    rangeUnderflow*: bool
    stepMismatch*: bool
    tooLong*: bool
    tooShort*: bool
    typeMismatch*: bool
    valid*: bool
    valueMissing*: bool
type Blob* = ref object of RootObj
    size*: int
    `type`*: cstring
type File* = ref object of Blob
    lastModified*: int
    name*: cstring
type TextAreaElement* = ref object of Element
    value*: cstring
    selectionStart*, selectionEnd*: int
    selectionDirection*: cstring
    rows*, cols*: int
type InputElement* = ref object of Element
    formAction*: cstring
    formEncType*: cstring
    formMethod*: cstring
    formNoValidate*: bool
    formTarget*: cstring
    `type`*: cstring
    autofocus*: bool
    required*: bool
    value*: cstring
    validity*: ValidityState
    validationMessage*: cstring
    willValidate*: bool
    indeterminate*: bool
    alt*: cstring
    height*: cstring
    src*: cstring
    width*: cstring
    accept*: cstring
    files*: seq[Blob]
    autocomplete*: cstring
    maxLength*: int
    size*: int
    pattern*: cstring
    placeholder*: cstring
    min*: cstring
    max*: cstring
    selectionStart*: int
    selectionEnd*: int
    selectionDirection*: cstring
    dirName*: cstring
    accessKey*: cstring
    list*: Element
    multiple*: bool
    labels*: seq[Element]
    step*: cstring
    valueAsDate*: cstring
    valueAsNumber*: float
type LinkElement* = ref object of Element
    target*: cstring
    text*: cstring
    x*: int
    y*: int
type EmbedElement* = ref object of Element
    height*: int
    hspace*: int
    src*: cstring
    width*: int
    `type`*: cstring
    vspace*: int
type AnchorElement* = ref object of Element
    text*: cstring
    x*, y*: int
type OptionElement* = ref object of Element
    defaultSelected*: bool
    selected*: bool
    selectedIndex*: int
    text*: cstring
    value*: cstring
type FormElement* = ref object of Element
    acceptCharset*: cstring
    action*: cstring
    autocomplete*: cstring
    elements*: seq[Element]
    encoding*: cstring
    enctype*: cstring
    length*: int
    `method`*: cstring
    noValidate*: bool
    target*: cstring
type ImageElement* = ref object of Element
    border*: int
    complete*: bool
    height*: int
    hspace*: int
    lowsrc*: cstring
    src*: cstring
    vspace*: int
    width*: int
type Style* = ref object of RootObj
    alignContent*: cstring
    alignItems*: cstring
    alignSelf*: cstring
    all*: cstring
    animation*: cstring
    animationDelay*: cstring
    animationDirection*: cstring
    animationDuration*: cstring
    animationFillMode*: cstring
    animationIterationCount*: cstring
    animationName*: cstring
    animationPlayState*: cstring
    animationTimingFunction*: cstring
    backdropFilter*: cstring
    backfaceVisibility*: cstring
    background*: cstring
    backgroundAttachment*: cstring
    backgroundBlendMode*: cstring
    backgroundClip*: cstring
    backgroundColor*: cstring
    backgroundImage*: cstring
    backgroundOrigin*: cstring
    backgroundPosition*: cstring
    backgroundRepeat*: cstring
    backgroundSize*: cstring
    blockSize*: cstring
    border*: cstring
    borderBlock*: cstring
    borderBlockColor*: cstring
    borderBlockEnd*: cstring
    borderBlockEndColor*: cstring
    borderBlockEndStyle*: cstring
    borderBlockEndWidth*: cstring
    borderBlockStart*: cstring
    borderBlockStartColor*: cstring
    borderBlockStartStyle*: cstring
    borderBlockStartWidth*: cstring
    borderBlockStyle*: cstring
    borderBlockWidth*: cstring
    borderBottom*: cstring
    borderBottomColor*: cstring
    borderBottomLeftRadius*: cstring
    borderBottomRightRadius*: cstring
    borderBottomStyle*: cstring
    borderBottomWidth*: cstring
    borderCollapse*: cstring
    borderColor*: cstring
    borderEndEndRadius*: cstring
    borderEndStartRadius*: cstring
    borderImage*: cstring
    borderImageOutset*: cstring
    borderImageRepeat*: cstring
    borderImageSlice*: cstring
    borderImageSource*: cstring
    borderImageWidth*: cstring
    borderInline*: cstring
    borderInlineColor*: cstring
    borderInlineEnd*: cstring
    borderInlineEndColor*: cstring
    borderInlineEndStyle*: cstring
    borderInlineEndWidth*: cstring
    borderInlineStart*: cstring
    borderInlineStartColor*: cstring
    borderInlineStartStyle*: cstring
    borderInlineStartWidth*: cstring
    borderInlineStyle*: cstring
    borderInlineWidth*: cstring
    borderLeft*: cstring
    borderLeftColor*: cstring
    borderLeftStyle*: cstring
    borderLeftWidth*: cstring
    borderRadius*: cstring
    borderRight*: cstring
    borderRightColor*: cstring
    borderRightStyle*: cstring
    borderRightWidth*: cstring
    borderSpacing*: cstring
    borderStartEndRadius*: cstring
    borderStartStartRadius*: cstring
    borderStyle*: cstring
    borderTop*: cstring
    borderTopColor*: cstring
    borderTopLeftRadius*: cstring
    borderTopRightRadius*: cstring
    borderTopStyle*: cstring
    borderTopWidth*: cstring
    borderWidth*: cstring
    bottom*: cstring
    boxDecorationBreak*: cstring
    boxShadow*: cstring
    boxSizing*: cstring
    breakAfter*: cstring
    breakBefore*: cstring
    breakInside*: cstring
    captionSide*: cstring
    caretColor*: cstring
    clear*: cstring
    clip*: cstring
    clipPath*: cstring
    color*: cstring
    colorAdjust*: cstring
    columnCount*: cstring
    columnFill*: cstring
    columnGap*: cstring
    columnRule*: cstring
    columnRuleColor*: cstring
    columnRuleStyle*: cstring
    columnRuleWidth*: cstring
    columnSpan*: cstring
    columnWidth*: cstring
    columns*: cstring
    contain*: cstring
    content*: cstring
    counterIncrement*: cstring
    counterReset*: cstring
    counterSet*: cstring
    cursor*: cstring
    direction*: cstring
    display*: cstring
    emptyCells*: cstring
    filter*: cstring
    flex*: cstring
    flexBasis*: cstring
    flexDirection*: cstring
    flexFlow*: cstring
    flexGrow*: cstring
    flexShrink*: cstring
    flexWrap*: cstring
    cssFloat*: cstring
    font*: cstring
    fontFamily*: cstring
    fontFeatureSettings*: cstring
    fontKerning*: cstring
    fontLanguageOverride*: cstring
    fontOpticalSizing*: cstring
    fontSize*: cstring
    fontSizeAdjust*: cstring
    fontStretch*: cstring
    fontStyle*: cstring
    fontSynthesis*: cstring
    fontVariant*: cstring
    fontVariantAlternates*: cstring
    fontVariantCaps*: cstring
    fontVariantEastAsian*: cstring
    fontVariantLigatures*: cstring
    fontVariantNumeric*: cstring
    fontVariantPosition*: cstring
    fontVariationSettings*: cstring
    fontWeight*: cstring
    gap*: cstring
    grid*: cstring
    gridArea*: cstring
    gridAutoColumns*: cstring
    gridAutoFlow*: cstring
    gridAutoRows*: cstring
    gridColumn*: cstring
    gridColumnEnd*: cstring
    gridColumnStart*: cstring
    gridRow*: cstring
    gridRowEnd*: cstring
    gridRowStart*: cstring
    gridTemplate*: cstring
    gridTemplateAreas*: cstring
    gridTemplateColumns*: cstring
    gridTemplateRows*: cstring
    hangingPunctuation*: cstring
    height*: cstring
    hyphens*: cstring
    imageOrientation*: cstring
    imageRendering*: cstring
    inlineSize*: cstring
    inset*: cstring
    insetBlock*: cstring
    insetBlockEnd*: cstring
    insetBlockStart*: cstring
    insetInline*: cstring
    insetInlineEnd*: cstring
    insetInlineStart*: cstring
    isolation*: cstring
    justifyContent*: cstring
    justifyItems*: cstring
    justifySelf*: cstring
    left*: cstring
    letterSpacing*: cstring
    lineBreak*: cstring
    lineHeight*: cstring
    listStyle*: cstring
    listStyleImage*: cstring
    listStylePosition*: cstring
    listStyleType*: cstring
    margin*: cstring
    marginBlock*: cstring
    marginBlockEnd*: cstring
    marginBlockStart*: cstring
    marginBottom*: cstring
    marginInline*: cstring
    marginInlineEnd*: cstring
    marginInlineStart*: cstring
    marginLeft*: cstring
    marginRight*: cstring
    marginTop*: cstring
    mask*: cstring
    maskBorder*: cstring
    maskBorderMode*: cstring
    maskBorderOutset*: cstring
    maskBorderRepeat*: cstring
    maskBorderSlice*: cstring
    maskBorderSource*: cstring
    maskBorderWidth*: cstring
    maskClip*: cstring
    maskComposite*: cstring
    maskImage*: cstring
    maskMode*: cstring
    maskOrigin*: cstring
    maskPosition*: cstring
    maskRepeat*: cstring
    maskSize*: cstring
    maskType*: cstring
    maxBlockSize*: cstring
    maxHeight*: cstring
    maxInlineSize*: cstring
    maxWidth*: cstring
    minBlockSize*: cstring
    minHeight*: cstring
    minInlineSize*: cstring
    minWidth*: cstring
    mixBlendMode*: cstring
    objectFit*: cstring
    objectPosition*: cstring
    offset*: cstring
    offsetAnchor*: cstring
    offsetDistance*: cstring
    offsetPath*: cstring
    offsetRotate*: cstring
    opacity*: cstring
    order*: cstring
    orphans*: cstring
    outline*: cstring
    outlineColor*: cstring
    outlineOffset*: cstring
    outlineStyle*: cstring
    outlineWidth*: cstring
    overflow*: cstring
    overflowAnchor*: cstring
    overflowBlock*: cstring
    overflowInline*: cstring
    overflowWrap*: cstring
    overflowX*: cstring
    overflowY*: cstring
    overscrollBehavior*: cstring
    overscrollBehaviorBlock*: cstring
    overscrollBehaviorInline*: cstring
    overscrollBehaviorX*: cstring
    overscrollBehaviorY*: cstring
    padding*: cstring
    paddingBlock*: cstring
    paddingBlockEnd*: cstring
    paddingBlockStart*: cstring
    paddingBottom*: cstring
    paddingInline*: cstring
    paddingInlineEnd*: cstring
    paddingInlineStart*: cstring
    paddingLeft*: cstring
    paddingRight*: cstring
    paddingTop*: cstring
    pageBreakAfter*: cstring
    pageBreakBefore*: cstring
    pageBreakInside*: cstring
    paintOrder*: cstring
    perspective*: cstring
    perspectiveOrigin*: cstring
    placeContent*: cstring
    placeItems*: cstring
    placeSelf*: cstring
    pointerEvents*: cstring
    position*: cstring
    quotes*: cstring
    resize*: cstring
    right*: cstring
    rotate*: cstring
    rowGap*: cstring
    scale*: cstring
    scrollBehavior*: cstring
    scrollMargin*: cstring
    scrollMarginBlock*: cstring
    scrollMarginBlockEnd*: cstring
    scrollMarginBlockStart*: cstring
    scrollMarginBottom*: cstring
    scrollMarginInline*: cstring
    scrollMarginInlineEnd*: cstring
    scrollMarginInlineStart*: cstring
    scrollMarginLeft*: cstring
    scrollMarginRight*: cstring
    scrollMarginTop*: cstring
    scrollPadding*: cstring
    scrollPaddingBlock*: cstring
    scrollPaddingBlockEnd*: cstring
    scrollPaddingBlockStart*: cstring
    scrollPaddingBottom*: cstring
    scrollPaddingInline*: cstring
    scrollPaddingInlineEnd*: cstring
    scrollPaddingInlineStart*: cstring
    scrollPaddingLeft*: cstring
    scrollPaddingRight*: cstring
    scrollPaddingTop*: cstring
    scrollSnapAlign*: cstring
    scrollSnapStop*: cstring
    scrollSnapType*: cstring
    scrollbar3dLightColor*: cstring
    scrollbarArrowColor*: cstring
    scrollbarBaseColor*: cstring
    scrollbarColor*: cstring
    scrollbarDarkshadowColor*: cstring
    scrollbarFaceColor*: cstring
    scrollbarHighlightColor*: cstring
    scrollbarShadowColor*: cstring
    scrollbarTrackColor*: cstring
    scrollbarWidth*: cstring
    shapeImageThreshold*: cstring
    shapeMargin*: cstring
    shapeOutside*: cstring
    tabSize*: cstring
    tableLayout*: cstring
    textAlign*: cstring
    textAlignLast*: cstring
    textCombineUpright*: cstring
    textDecoration*: cstring
    textDecorationColor*: cstring
    textDecorationLine*: cstring
    textDecorationSkipInk*: cstring
    textDecorationStyle*: cstring
    textDecorationThickness*: cstring
    textEmphasis*: cstring
    textEmphasisColor*: cstring
    textEmphasisPosition*: cstring
    textEmphasisStyle*: cstring
    textIndent*: cstring
    textJustify*: cstring
    textOrientation*: cstring
    textOverflow*: cstring
    textRendering*: cstring
    textShadow*: cstring
    textTransform*: cstring
    textUnderlineOffset*: cstring
    textUnderlinePosition*: cstring
    top*: cstring
    touchAction*: cstring
    transform*: cstring
    transformBox*: cstring
    transformOrigin*: cstring
    transformStyle*: cstring
    transition*: cstring
    transitionDelay*: cstring
    transitionDuration*: cstring
    transitionProperty*: cstring
    transitionTimingFunction*: cstring
    translate*: cstring
    unicodeBidi*: cstring
    verticalAlign*: cstring
    visibility*: cstring
    whiteSpace*: cstring
    widows*: cstring
    width*: cstring
    willChange*: cstring
    wordBreak*: cstring
    wordSpacing*: cstring
    writingMode*: cstring
    zIndex*: cstring
type EventPhase* = enum
    None, CapturingPhase, AtTarget, BubblingPhase
type Event* = ref object of RootObj
    bubbles*: bool
    cancelBubble*: bool
    cancelable*: bool
    composed*: bool
    currentTarget*: Node
    defaultPrevented*: bool
    eventPhase*: int
    target*: Node
    `type`*: cstring
    isTrusted*: bool
type UIEvent* = ref object of Event
    detail*: int64
    view*: Window
type KeyboardEvent* = ref object of UIEvent
    altKey*, ctrlKey*, metaKey*, shiftKey*: bool
    code*: cstring
    isComposing*: bool
    key*: cstring
    keyCode*: int
    location*: int
type KeyboardEventKey* {.pure.} = enum
    Alt, AltGraph, CapsLock, Control, Fn, FnLock, Hyper, Meta, NumLock, ScrollLock, Shift, Super, Symbol, SymbolLock, ArrowDown, ArrowLeft, ArrowRight, ArrowUp, End, Home, PageDown, PageUp, Backspace, Clear, Copy, CrSel, Cut, Delete, EraseEof, ExSel, Insert, Paste, Redo, Undo, Accept, Again, Attn, Cancel, ContextMenu, Escape, Execute, Find, Finish, Help, Pause, Play, Props, Select, ZoomIn, ZoomOut, BrigtnessDown, BrigtnessUp, Eject, LogOff, Power, PowerOff, PrintScreen, Hibernate, Standby, WakeUp, AllCandidates, Alphanumeric, CodeInput, Compose, Convert, Dead, FinalMode, GroupFirst, GroupLast, GroupNext, GroupPrevious, ModeChange, NextCandidate, NonConvert, PreviousCandidate, Process, SingleCandidate, HangulMode, HanjaMode, JunjaMode, Eisu, Hankaku, Hiragana, HiraganaKatakana, KanaMode, KanjiMode, Katakana, Romaji, Zenkaku, ZenkakuHanaku, F1, F2, F3, F4, F5, F6, F7, F8, F9, F10, F11, F12, F13, F14, F15, F16, F17, F18, F19, F20, Soft1, Soft2, Soft3, Soft4, AppSwitch, Call, Camera, CameraFocus, EndCall, GoBack, GoHome, HeadsetHook, LastNumberRedial, Notification, MannerMode, VoiceDial, ChannelDown, ChannelUp, MediaFastForward, MediaPause, MediaPlay, MediaPlayPause, MediaRecord, MediaRewind, MediaStop, MediaTrackNext, MediaTrackPrevious, AudioBalanceLeft, AudioBalanceRight, AudioBassDown, AudioBassBoostDown, AudioBassBoostToggle, AudioBassBoostUp, AudioBassUp, AudioFaderFront, AudioFaderRear, AudioSurroundModeNext, AudioTrebleDown, AudioTrebleUp, AudioVolumeDown, AUdioVolumeMute, AudioVolumeUp, MicrophoneToggle, MicrophoneVolumeDown, MicrophoneVolumeMute, MicrophoneVolumeUp, TV, TV3DMode, TVAntennaCable, TVAudioDescription, TVAudioDescriptionMixDown, TVAudioDescriptionMixUp, TVContentsMenu, TVDataService, TVInput, TVInputComponent1, TVInputComponent2, TVInputComposite1, TVInputComposite2, TVInputHDMI1, TVInputHDMI2, TVInputHDMI3, TVInputHDMI4, TVInputVGA1, TVMediaContext, TVNetwork, TVNumberEntry, TVPower, TVRadioService, TVSatellite, TVSatelliteBS, TVSatelliteCS, TVSatelliteToggle, TVTerrestrialAnalog, TVTerrestrialDigital, TVTimer, AVRInput, AVRPower, ColorF0Red, ColorF1Green, ColorF2Yellow, ColorF3Blue, ColorF4Grey, ColorF5Brown, ClosedCaptionToggle, Dimmer, DisplaySwap, DVR, Exit, FavoriteClear0, FavoriteClear1, FavoriteClear2, FavoriteClear3, FavoriteRecall0, FavoriteRecall1, FavoriteRecall2, FavoriteRecall3, FavoriteStore0, FavoriteStore1, FavoriteStore2, FavoriteStore3, Guide, GuideNextDay, GuidePreviousDay, Info, InstantReplay, Link, ListProgram, LiveContent, Lock, MediaApps, MediaAudioTrack, MediaLast, MediaSkipBackward, MediaSkipForward, MediaStepBackward, MediaStepForward, MediaTopMenu, NavigateIn, NavigateNext, NavigateOut, NavigatePrevious, NextFavoriteChannel, NextUserProfile, OnDemand, Pairing, PinPDown, PinPMove, PinPUp, PlaySpeedDown, PlaySpeedReset, PlaySpeedUp, RandomToggle, RcLowBattery, RecordSpeedNext, RfBypass, ScanChannelsToggle, ScreenModeNext, Settings, SplitScreenToggle, STBInput, STBPower, Subtitle, Teletext, VideoModeNext, Wink, ZoomToggle, SpeechCorrectionList, SpeechInputToggle, Close, New, Open, Print, Save, SpellCheck, MailForward, MailReply, MailSend, LaunchCalculator, LaunchCalendar, LaunchContacts, LaunchMail, LaunchMediaPlayer, LaunchMusicPlayer, LaunchMyComputer, LaunchPhone, LaunchScreenSaver, LaunchSpreadsheet, LaunchWebBrowser, LaunchWebCam, LaunchWordProcessor, LaunchApplication1, LaunchApplication2, LaunchApplication3, LaunchApplication4, LaunchApplication5, LaunchApplication6, LaunchApplication7, LaunchApplication8, LaunchApplication9, LaunchApplication10, LaunchApplication11, LaunchApplication12, LaunchApplication13, LaunchApplication14, LaunchApplication15, LaunchApplication16, BrowserBack, BrowserFavorites, BrowserForward, BrowserHome, BrowserRefresh, BrowserSearch, BrowserStop, Key11, Key12, Separator
type MouseButtons* = enum
    NoButton, PrimaryButton, SecondaryButton, AuxilaryButton, FourthButton, FifthButton
type MouseEvent* = ref object of UIEvent
    altKey*, ctrlKey*, metaKey*, shiftKey*: bool
    button*: int
    buttons*: int
    clientX*, clientY*: int
    movementX*, movementY*: int
    offsetX*, offsetY*: int
    pageX*, pageY*: int
    relatedTarget*: EventTarget
    screenX*, screenY*: int
    x*, y*: int
type DataTransferItemKind* {.pure.} = enum
    File, String
type DataTransferItem* = ref object of RootObj
    kind*: cstring
    `type`*: cstring
type DataTransfer* = ref object of RootObj
    dropEffect*: cstring
    effectAllowed*: cstring
    files*: seq[Element]
    items*: seq[DataTransferItem]
    types*: seq[cstring]
type DataTransferDropEffect* {.pure.} = enum
    None, Copy, Link, Move
type DataTransferEffectAllowed* {.pure.} = enum
    None, Copy, CopyLink, CopyMove, Link, LinkMove, Move, All, Uninitialized
type DragEventTypes* = enum
    Drag, DragEnd, DragEnter, DragExit, DragLeave, DragOver, DragStart, Drop
type DragEvent* = object of MouseEvent
    dataTransfer*: DataTransfer
type ClipboardEvent* = object of Event
    clipboardData*: DataTransfer
type StorageEvent* = ref object of Event
    key*: cstring
    newValue*, oldValue*: cstring
    storageArea*: Storage
    url*: cstring
type TouchList* = ref object of RootObj
    length*: int
type Touch* = ref object of RootObj
    identifier*: int
    screenX*, screenY*, clientX*, clientY*, pageX*, pageY*: int
    target*: Element
    radiusX*, radiusY*: int
    rotationAngle*: int
    force*: float
type TouchEvent* = ref object of UIEvent
    changedTouches*, targetTouches*, touches*: seq[Touch]
type Location* = ref object of RootObj
    hash*: cstring
    host*: cstring
    hostname*: cstring
    href*: cstring
    pathname*: cstring
    port*: cstring
    protocol*: cstring
    search*: cstring
    origin*: cstring
type History* = ref object of RootObj
    length*: int
type Navigator* = ref object of RootObj
    appCodeName*: cstring
    appName*: cstring
    appVersion*: cstring
    buildID*: cstring
    cookieEnabled*: bool
    deviceMemory*: float
    doNotTrack*: cstring
    language*: cstring
    languages*: seq[cstring]
    maxTouchPoints*: cint
    onLine*: bool
    oscpu*: cstring
    platform*: cstring
    userAgent*: cstring
    vendor*: cstring
    webdriver*: bool
    mimeTypes*: seq[ref MimeType]
type Plugin* = object of RootObj
    description*: cstring
    filename*: cstring
    name*: cstring
type MimeType* = object of RootObj
    description*: cstring
    enabledPlugin*: ref Plugin
    suffixes*: seq[cstring]
    `type`*: cstring
type LocationBar* = object of RootObj
    visible*: bool
type MenuBar* = LocationBar
type PersonalBar* = LocationBar
type ScrollBars* = LocationBar
type ToolBar* = LocationBar
type StatusBar* = LocationBar
type Screen* = ref object of RootObj
    availHeight*: int
    availWidth*: int
    colorDepth*: int
    height*: int
    pixelDepth*: int
    width*: int
type TimeOut* = ref object of RootObj
type Interval* = ref object of RootObj
type AddEventListenerOptions* = object
    capture*: bool
    once*: bool
    passive*: bool
type FontFaceSetReady* = ref object
    then*: proc(cb: proc())
type FontFaceSet* = ref object
    ready*: FontFaceSetReady
    onloadingdone*: proc(event: Event)
type ScrollIntoViewOptions* = object
    behavior*: cstring
    `block`*: cstring
    inline*: cstring
type MediaQueryList* = ref object of EventTarget
    matches*: bool
    media*: cstring
type DomParser* = ref object
type DomException* = ref object
type FileReader* = ref object of EventTarget
type FileReaderState* = distinct range[0'u16..2'u16]
type RootNodeOptions* = object of RootObj
    composed*: bool
type DocumentOrShadowRoot* = object of RootObj
    activeElement*: Element
type ShadowRoot* = ref object of DocumentOrShadowRoot
    delegatesFocus*: bool
    host*: Element
    innerHTML*: cstring
    mode*: cstring
type ShadowRootInit* = object of RootObj
    mode*: cstring
    delegatesFocus*: bool
type HTMLSlotElement* = ref object of RootObj
    name*: cstring
type SlotOptions* = object of RootObj
    flatten*: bool
const fileReaderEmpty* = 0.FileReaderState
const fileReaderLoading* = 1.FileReaderState
const fileReaderDone* = 2.FileReaderState
proc id*(n: Node): cstring
proc `id=`*(n: Node; x: cstring)
proc class*(n: Node): cstring
proc `class=`*(n: Node; v: cstring)
proc value*(n: Node): cstring
proc `value=`*(n: Node; v: cstring)
proc checked*(n: Node): bool
proc `checked=`*(n: Node; v: bool)
proc `disabled=`*(n: Node; v: bool)
proc len*(x: Node): int
proc `[]`*(x: Node; idx: int): Element
var document* = Document(nodeType: DocumentNode)
proc getElementById*(doc: Document; id: cstring): Element
proc getElementById*(id: cstring): Element
proc appendChild*(parent, n: Node)
proc replaceChild*(parent, newNode, oldNode: Node)
proc removeChild*(parent, child: Node)
proc insertBefore*(parent, newNode, before: Node)
proc createElement*(d: Document, identifier: cstring): Element
proc createTextNode*(d: Document, identifier: cstring): Node
proc createComment*(d: Document, data: cstring): Node
proc appendChild*(n, child: Node)
proc removeChild*(n, child: Node)
proc remove*(child: Node)
proc replaceChild*(n, newNode, oldNode: Node)
proc insertBefore*(n, newNode, before: Node)
proc getElementById*(d: Document, id: cstring): Element
proc createElementNS*(d: Document, namespaceURI, qualifiedIdentifier: cstring): Element
proc setTimeout*(action: proc(); ms: int): TimeOut
proc clearTimeout*(t: TimeOut)
proc setInterval*(action: proc(); ms: int): Interval
proc clearInterval*(i: Interval)
proc addEventListener*(et: EventTarget, ev: cstring, cb: proc(ev: Event), useCapture: bool = false)
proc addEventListener*(et: EventTarget, ev: cstring, cb: proc(ev: Event), options: AddEventListenerOptions)
proc dispatchEvent*(et: EventTarget, ev: Event)
proc removeEventListener*(et: EventTarget, ev: cstring, cb: proc(ev: Event), useCapture: bool = false)
proc removeEventListener*(et: EventTarget, ev: cstring, cb: proc(ev: Event), options: AddEventListenerOptions)
proc alert*(w: Window, msg: cstring)
proc back*(w: Window)
proc blur*(w: Window)
proc clearInterval*(w: Window, interval: Interval)
proc clearTimeout*(w: Window, timeout: TimeOut)
proc close*(w: Window)
proc confirm*(w: Window, msg: cstring): bool
proc disableExternalCapture*(w: Window)
proc enableExternalCapture*(w: Window)
proc find*(w: Window, text: cstring, caseSensitive = false, backwards = false): bool
proc focus*(w: Window)
proc forward*(w: Window)
proc getComputedStyle*(w: Window, e: Node, pe: Node = nil): Style
proc handleEvent*(w: Window, e: Event)
proc home*(w: Window)
proc moveBy*(w: Window, x, y: int)
proc moveTo*(w: Window, x, y: int)
proc open*(w: Window, uri, windowname: cstring, properties: cstring = nil): Window
proc print*(w: Window)
proc prompt*(w: Window, text, default: cstring): cstring
proc resizeBy*(w: Window, x, y: int)
proc resizeTo*(w: Window, x, y: int)
proc routeEvent*(w: Window, event: Event)
proc scrollBy*(w: Window, x, y: int)
proc scrollTo*(w: Window, x, y: int)
proc setInterval*(w: Window, code: cstring, pause: int): Interval
proc setInterval*(w: Window, function: proc(), pause: int): Interval
proc setTimeout*(w: Window, code: cstring, pause: int): TimeOut
proc setTimeout*(w: Window, function: proc(), pause: int): Interval
proc stop*(w: Window)
proc requestAnimationFrame*(w: Window, function: proc(time: float)): int
proc cancelAnimationFrame*(w: Window, id: int)
proc matchMedia*(w: Window, mediaQueryString: cstring): MediaQueryList
proc appendData*(n: Node, data: cstring)
proc cloneNode*(n: Node, copyContent: bool): Node
proc deleteData*(n: Node, start, len: int)
proc focus*(e: Node)
proc getAttribute*(n: Node, attr: cstring): cstring
proc getAttributeNode*(n: Node, attr: cstring): Node
proc hasAttribute*(n: Node, attr: cstring): bool
proc hasChildNodes*(n: Node): bool
proc normalize*(n: Node)
proc insertData*(n: Node, position: int, data: cstring)
proc removeAttribute*(n: Node, attr: cstring)
proc removeAttributeNode*(n, attr: Node)
proc replaceData*(n: Node, start, len: int, text: cstring)
proc scrollIntoView*(n: Node)
proc scrollIntoView*(n: Node, options: ScrollIntoViewOptions)
proc setAttribute*(n: Node, name, value: cstring)
proc setAttributeNode*(n: Node, attr: Node)
proc querySelector*(n: Node, selectors: cstring): Element
proc querySelectorAll*(n: Node, selectors: cstring): seq[Element]
proc compareDocumentPosition*(n: Node, otherNode: Node): int
proc lookupPrefix*(n: Node): cstring
proc lookupNamespaceURI*(n: Node): cstring
proc isDefaultNamespace*(n: Node): bool
proc contains*(n: Node): bool
proc isEqualNode*(n: Node): bool
proc isSameNode*(n: Node): bool
proc getRootNode*(n: Node, options: RootNodeOptions): Node
proc getSelection*(n: DocumentOrShadowRoot): Selection
proc elementFromPoint*(n: DocumentOrShadowRoot; x, y: float): Element
proc attachShadow*(n: Element): ShadowRoot
proc assignedNodes*(n: HTMLSlotElement; options: SlotOptions): seq[Node]
proc assignedElements*(n: HTMLSlotElement; options: SlotOptions): seq[Element]
proc createAttribute*(d: Document, identifier: cstring): Node
proc getElementsByName*(d: Document, name: cstring): seq[Element]
proc getElementsByTagName*(d: Document, name: cstring): seq[Element]
proc getElementsByClassName*(d: Document, name: cstring): seq[Element]
proc insertNode*(range: Range, node: Node)
proc getSelection*(d: Document): Selection
proc handleEvent*(d: Document, event: Event)
proc open*(d: Document)
proc routeEvent*(d: Document, event: Event)
proc write*(d: Document, text: cstring)
proc writeln*(d: Document, text: cstring)
proc querySelector*(d: Document, selectors: cstring): Element
proc querySelectorAll*(d: Document, selectors: cstring): seq[Element]
proc blur*(e: Element)
proc click*(e: Element)
proc focus*(e: Element)
proc handleEvent*(e: Element, event: Event)
proc select*(e: Element)
proc getElementsByTagName*(e: Element, name: cstring): seq[Element]
proc getElementsByClassName*(e: Element, name: cstring): seq[Element]
proc reset*(f: FormElement)
proc submit*(f: FormElement)
proc checkValidity*(e: FormElement): bool
proc reportValidity*(e: FormElement): bool
proc play*(e: EmbedElement)
proc stop*(e: EmbedElement)
proc reload*(loc: Location)
proc replace*(loc: Location, s: cstring)
proc back*(h: History)
proc forward*(h: History)
proc go*(h: History, pagesToJump: int)
proc pushState*[T](h: History, stateObject: T, title, url: cstring)
proc javaEnabled*(h: Navigator): bool
proc canShare*(self: Navigator; data: cstring): bool
proc sendBeacon*(self: Navigator; url, data: cstring): bool
proc vibrate*(self: Navigator; pattern: cint): bool
proc vibrate*(self: Navigator; pattern: openArray[cint]): bool
proc registerProtocolHandler*(self: Navigator; scheme, url, title: cstring)
proc add*(c: ClassList, class: cstring)
proc remove*(c: ClassList, class: cstring)
proc contains*(c: ClassList, class: cstring): bool
proc toggle*(c: ClassList, class: cstring)
proc getPropertyValue*(s: Style, property: cstring): cstring
proc removeProperty*(s: Style, property: cstring)
proc setProperty*(s: Style, property, value: cstring, priority = "")
proc getPropertyPriority*(s: Style, property: cstring): cstring
proc preventDefault*(ev: Event)
proc stopImmediatePropagation*(ev: Event)
proc stopPropagation*(ev: Event)
proc getModifierState*(ev: KeyboardEvent, keyArg: cstring): bool
proc getModifierState*(ev: MouseEvent, keyArg: cstring): bool
proc identifiedTouch*(list: TouchList): Touch
proc item*(list: TouchList, i: int): Touch
proc clearData*(dt: DataTransfer, format: cstring)
proc getData*(dt: DataTransfer, format: cstring): cstring
proc setData*(dt: DataTransfer, format: cstring, data: cstring)
proc setDragImage*(dt: DataTransfer, img: Element, xOffset: int, yOffset: int)
proc getAsFile*(dti: DataTransferItem): File
proc setSelectionRange*(e: InputElement, selectionStart: int, selectionEnd: int, selectionDirection: cstring = "none")
proc setRangeText*(e: InputElement, replacement: cstring, startindex: int = 0, endindex: int = 0, selectionMode: cstring = "preserve")
proc setCustomValidity*(e: InputElement, error: cstring)
proc checkValidity*(e: InputElement): bool
proc slice*(e: Blob, startindex: int = 0, endindex: int = e.size, contentType: cstring = "")
proc now*(p: Performance): float
proc removeAllRanges*(s: Selection)
proc deleteFromDocument*(s: Selection)
proc getRangeAt*(s: Selection, index: int): Range
converter toString*(s: Selection): cstring
proc `$`*(s: Selection): string
proc getItem*(s: Storage, key: cstring): cstring
proc setItem*(s: Storage, key, value: cstring)
proc clear*(s: Storage)
proc removeItem*(s: Storage, key: cstring)
proc setAttr*(n: Node; key, val: cstring)
var window*: Window
var navigator*: Navigator
var screen*: Screen
var document*: Document
proc decodeURI*(uri: cstring): cstring
proc encodeURI*(uri: cstring): cstring
proc escape*(uri: cstring): cstring
proc unescape*(uri: cstring): cstring
proc decodeURIComponent*(uri: cstring): cstring
proc encodeURIComponent*(uri: cstring): cstring
proc isFinite*(x: BiggestFloat): bool
proc isNaN*(x: BiggestFloat): bool
proc newEvent*(name: cstring): Event
proc getElementsByClass*(n: Node; name: cstring): seq[Node]
type BoundingRect* = object
    top*, bottom*, left*, right*, x*, y*, width*, height*: float
proc getBoundingClientRect*(e: Node): BoundingRect
proc clientHeight*(): int
proc clientWidth*(): int
proc inViewport*(el: Node): bool
proc scrollTop*(e: Node): int
proc `scrollTop=`*(e: Node, value: int)
proc scrollLeft*(e: Node): int
proc scrollHeight*(e: Node): int
proc scrollWidth*(e: Node): int
proc offsetHeight*(e: Node): int
proc offsetWidth*(e: Node): int
proc offsetTop*(e: Node): int
proc offsetLeft*(e: Node): int
func newDomParser*(): DomParser
func parseFromString*(this: DomParser; str: cstring; mimeType: cstring): Document
proc newDomException*(): DomException
proc message*(ex: DomException): cstring
proc name*(ex: DomException): cstring
proc newFileReader*(): FileReader
proc error*(f: FileReader): DomException
proc readyState*(f: FileReader): FileReaderState
proc resultAsString*(f: FileReader): cstring
proc abort*(f: FileReader)
proc readAsBinaryString*(f: FileReader, b: Blob)
proc readAsDataURL*(f: FileReader, b: Blob)
proc readAsText*(f: FileReader, b: Blob | File, encoding = cstring " UTF-8 ")
proc elementsFromPoint*(n: DocumentOrShadowRoot; x, y: float): seq[Element]
proc insertAdjacentText*(self: Node; position, data: cstring)
proc insertAdjacentElement*(self: Node; position: cstring; element: Node)
proc insertAdjacentHTML*(self: Node; position, html: cstring)
proc after*(self: Node; element: Node): Node
proc before*(self: Node; element: Node): Node
proc append*(self: Node; element: Node): Node
proc closest*(self: Node; cssSelector: cstring): Node
proc hasAttributeNS*(self: Node; namespace, localName: cstring): bool
proc removeAttributeNS*(self: Node; namespace, attributeName: cstring)
proc hasPointerCapture*(self: Node; pointerId: SomeNumber): bool
proc releasePointerCapture*(self: Node; pointerId: SomeNumber)
proc requestPointerLock*(self: Node)
proc replaceChildren*(self: Node; replacements: Node)
proc replaceWith*(self: Node; replacements: Node)
proc scrollIntoViewIfNeeded*(self: Node; centerIfNeeded: bool)
proc setHTML*(self: Node; html: cstring)
proc toggleAttribute*(self: Node; name: cstring; force = false): bool
proc matches*(self: Node; cssSelector: cstring): bool
type VisualViewport* = ref object of EventTarget
    offsetLeft*, offsetTop*, pageLeft*, pageTop*, width*, height*, scale*: float
    onResize*, onScroll*: proc(event: Event)
func visualViewport*(self: Window): VisualViewport
#module $std/dynlib.nim
type LibHandle* = pointer
proc loadLib*(path: string, globalSymbols = false): LibHandle
proc loadLib*(): LibHandle
proc unloadLib*(lib: LibHandle)
proc raiseInvalidLibrary*(name: cstring)
proc symAddr*(lib: LibHandle, name: cstring): pointer
proc checkedSymAddr*(lib: LibHandle, name: cstring): pointer
proc libCandidates*(s: string, dest: var seq[string])
proc loadLibPattern*(pattern: string, globalSymbols = false): LibHandle
#module $std/editdistance.nim
proc editDistance*(a, b: string): int
proc editDistanceAscii*(a, b: string): int
#module $std/effecttraits.nim
proc getRaisesList*(fn: NimNode): NimNode
proc getTagsList*(fn: NimNode): NimNode
proc getForbidsList*(fn: NimNode): NimNode
proc isGcSafe*(fn: NimNode): bool
proc hasNoSideEffects*(fn: NimNode): bool
#module $std/encodings.nim
type EncodingConverter* = pointer
type EncodingError* = object of ValueError
proc nameToCodePage*(name: string): CodePage
proc codePageToName*(c: CodePage): string
proc getCurrentEncoding*(uiApp = false): string
proc open*(destEncoding = "UTF-8", srcEncoding = "CP1252"): EncodingConverter
proc close*(c: EncodingConverter)
proc convert*(c: EncodingConverter, s: string): string
proc convert*(s: string, destEncoding = "UTF-8", srcEncoding = "CP1252"): string
type CodePage = distinct int32
#module $std/endians.nim
proc swapEndian64*(outp, inp: pointer)
proc swapEndian32*(outp, inp: pointer)
proc swapEndian16*(outp, inp: pointer)
proc littleEndian64*(outp, inp: pointer)
proc littleEndian32*(outp, inp: pointer)
proc littleEndian16*(outp, inp: pointer)
proc bigEndian64*(outp, inp: pointer)
proc bigEndian32*(outp, inp: pointer)
proc bigEndian16*(outp, inp: pointer)
#module $std/enumerate.nim
macro enumerate*(x: ForLoopStmt): untyped
#module $std/enumutils.nim
from std / typetraits import OrdinalEnum, HoleyEnum
macro genEnumCaseStmt*(typ: typedesc, argSym: typed, default: typed, userMin, userMax: static[int], normalizer: static[proc(s: string): string]): untyped
iterator items*[T: HoleyEnum](E: typedesc[T]): T
template symbolRank*[T: enum](a: T): int
func symbolName*[T: enum](a: T): string
#module $std/envvars.nim
type ReadEnvEffect* = object of ReadIOEffect
type WriteEnvEffect* = object of WriteIOEffect
proc getEnv*(key: string, default = ""): string
proc existsEnv*(key: string): bool
proc putEnv*(key, val: string)
proc delEnv*(key: string)
iterator envPairs*(): tuple[key, value: string]
#module $std/epoll.nim
from std / posix import SocketHandle
var EPOLL_CLOEXEC*: cint
const EPOLLIN* = 0x00000001
const EPOLLPRI* = 0x00000002
const EPOLLOUT* = 0x00000004
const EPOLLERR* = 0x00000008
const EPOLLHUP* = 0x00000010
const EPOLLRDNORM* = 0x00000040
const EPOLLRDBAND* = 0x00000080
const EPOLLWRNORM* = 0x00000100
const EPOLLWRBAND* = 0x00000200
const EPOLLMSG* = 0x00000400
const EPOLLRDHUP* = 0x00002000
const EPOLLEXCLUSIVE* = 1 shl 28
const EPOLLWAKEUP* = 1 shl 29
const EPOLLONESHOT* = 1 shl 30
const EPOLLET* = 1 shl 31
const EPOLL_CTL_ADD* = 1
const EPOLL_CTL_DEL* = 2
const EPOLL_CTL_MOD* = 3
type EpollData* {.pure.} = object
    `ptr`*: pointer
    fd*: cint
    u32*: uint32
    u64*: uint64
type EpollEvent* {.pure.} = object
    events*: uint32
    data*: EpollData
proc epoll_create*(size: cint): cint
proc epoll_create1*(flags: cint): cint
proc epoll_ctl*(epfd: cint; op: cint; fd: cint | SocketHandle; event: ptr EpollEvent): cint
proc epoll_wait*(epfd: cint; events: ptr EpollEvent; maxevents: cint; timeout: cint): cint
#module $std/exitprocs.nim
proc addExitProc*(cl: proc())
proc getProgramResult*(): int
proc setProgramResult*(a: int)
#module $std/fenv.nim
var FE_DIVBYZERO*: cint
var FE_INEXACT*: cint
var FE_INVALID*: cint
var FE_OVERFLOW*: cint
var FE_UNDERFLOW*: cint
var FE_ALL_EXCEPT*: cint
var FE_DOWNWARD*: cint
var FE_TONEAREST*: cint
var FE_TOWARDZERO*: cint
var FE_UPWARD*: cint
var FE_DFL_ENV*: cint
type Tfenv* {.pure.} = object
type Tfexcept* {.pure.} = object
proc feclearexcept*(excepts: cint): cint
proc fegetexceptflag*(flagp: ptr Tfexcept, excepts: cint): cint
proc feraiseexcept*(excepts: cint): cint
proc fesetexceptflag*(flagp: ptr Tfexcept, excepts: cint): cint
proc fetestexcept*(excepts: cint): cint
proc fegetround*(): cint
proc fesetround*(roundingDirection: cint): cint
proc fegetenv*(envp: ptr Tfenv): cint
proc feholdexcept*(envp: ptr Tfenv): cint
proc fesetenv*(a1: ptr Tfenv): cint
proc feupdateenv*(envp: ptr Tfenv): cint
template fpRadix*: int
template mantissaDigits*(T: typedesc[float32]): int
template digits*(T: typedesc[float32]): int
template minExponent*(T: typedesc[float32]): int
template maxExponent*(T: typedesc[float32]): int
template min10Exponent*(T: typedesc[float32]): int
template max10Exponent*(T: typedesc[float32]): int
template minimumPositiveValue*(T: typedesc[float32]): float32
template maximumPositiveValue*(T: typedesc[float32]): float32
template epsilon*(T: typedesc[float32]): float32
template mantissaDigits*(T: typedesc[float64]): int
template digits*(T: typedesc[float64]): int
template minExponent*(T: typedesc[float64]): int
template maxExponent*(T: typedesc[float64]): int
template min10Exponent*(T: typedesc[float64]): int
template max10Exponent*(T: typedesc[float64]): int
template minimumPositiveValue*(T: typedesc[float64]): float64
template maximumPositiveValue*(T: typedesc[float64]): float64
template epsilon*(T: typedesc[float64]): float64
#module $std/files.nim
from std / paths import Path, ReadDirEffect, WriteDirEffect
from std / private / osfiles import fileExists, removeFile, moveFile, copyFile, copyFileWithPermissions, copyFileToDir, tryRemoveFile, getFilePermissions, setFilePermissions, CopyFlag, FilePermission
export CopyFlag, FilePermission
proc getFilePermissions*(filename: Path): set[FilePermission]
proc setFilePermissions*(filename: Path, permissions: set[FilePermission], followSymlinks = true)
proc fileExists*(filename: Path): bool
proc tryRemoveFile*(file: Path): bool
proc removeFile*(file: Path)
proc moveFile*(source, dest: Path)
proc copyFile*(source, dest: Path; options = cfSymlinkFollow; bufferSize = 16_384)
proc copyFileWithPermissions*(source, dest: Path; ignorePermissionErrors = true, options = cfSymlinkFollow)
proc copyFileToDir*(source, dir: Path, options = cfSymlinkFollow; bufferSize = 16_384)
#module $std/formatfloat.nim
proc writeFloatToBufferRoundtrip*(buf: var array[65, char]; value: BiggestFloat): int
proc writeFloatToBufferRoundtrip*(buf: var array[65, char]; value: float32): int
proc writeFloatToBufferSprintf*(buf: var array[65, char]; value: BiggestFloat): int
proc writeFloatToBuffer*(buf: var array[65, char]; value: BiggestFloat | float32): int
proc addFloatRoundtrip*(result: var string; x: float | float32)
proc addFloatSprintf*(result: var string; x: float)
proc addFloat*(result: var string; x: float | float32)
func `$`*(x: float | float32): string
#module $std/genasts.nim
type GenAstOpt* = enum
    kDirtyTemplate, kNoNewLit
macro genAstOpt*(options: static set[GenAstOpt], args: varargs[untyped]): untyped
template genAst*(args: varargs[untyped]): untyped
#module $std/hashcommon.nim
#module $std/hashes.nim
type Hash* = int
proc `!&`*(h: Hash, val: int): Hash
proc `!$`*(h: Hash): Hash
proc hashWangYi1*(x: int64 | uint64 | Hash): Hash
proc hashData*(data: pointer, size: int): Hash
proc hashIdentity*[T: Ordinal | enum](x: T): Hash
proc hash*[T: Ordinal | enum](x: T): Hash
proc hash*(x: pointer): Hash
proc hash*[T](x: ptr[T]): Hash
proc hash*[T](x: ref[T]): Hash
proc hash*(x: float): Hash
proc hash*[A](x: openArray[A]): Hash
proc hash*[A](x: set[A]): Hash
proc hash*(x: string): Hash
proc hash*(x: cstring): Hash
proc hash*(sBuf: string, sPos, ePos: int): Hash
proc hashIgnoreStyle*(x: string): Hash
proc hashIgnoreStyle*(sBuf: string, sPos, ePos: int): Hash
proc hashIgnoreCase*(x: string): Hash
proc hashIgnoreCase*(sBuf: string, sPos, ePos: int): Hash
proc hash*[T: tuple | object | proc | iterator](x: T): Hash
proc hash*[A](aBuf: openArray[A], sPos, ePos: int): Hash
#module $std/heapqueue.nim
type HeapQueue*[T] = object
proc initHeapQueue*[T](): HeapQueue[T]
proc len*[T](heap: HeapQueue[T]): int
proc `[]`*[T](heap: HeapQueue[T], i: Natural): lent T
iterator items*[T](heap: HeapQueue[T]): lent T
proc push*[T](heap: var HeapQueue[T], item: sink T)
proc toHeapQueue*[T](x: openArray[T]): HeapQueue[T]
proc pop*[T](heap: var HeapQueue[T]): T
proc find*[T](heap: HeapQueue[T], x: T): int
proc contains*[T](heap: HeapQueue[T], x: T): bool
proc del*[T](heap: var HeapQueue[T], index: Natural)
proc replace*[T](heap: var HeapQueue[T], item: sink T): T
proc pushpop*[T](heap: var HeapQueue[T], item: sink T): T
proc clear*[T](heap: var HeapQueue[T])
proc `$`*[T](heap: HeapQueue[T]): string
#module $std/hotcodereloading.nim
template beforeCodeReload*(body: untyped)
template afterCodeReload*(body: untyped)
macro hasModuleChanged*(module: typed): untyped
proc hasAnyModuleChanged*(): bool
template performCodeReload*
template hasModuleChanged*(module: typed): bool
template performCodeReload*()
#module $std/htmlgen.nim
const coreAttr*: auto
const eventAttr*: auto
const ariaAttr*: auto
const commonAttr* = coreAttr & eventAttr & ariaAttr
proc xmlCheckedTag*(argsList: NimNode, tag: string, optAttr = "", reqAttr = "", isLeaf = false): NimNode
macro a*(e: varargs[untyped]): untyped
macro abbr*(e: varargs[untyped]): untyped
macro address*(e: varargs[untyped]): untyped
macro area*(e: varargs[untyped]): untyped
macro article*(e: varargs[untyped]): untyped
macro aside*(e: varargs[untyped]): untyped
macro audio*(e: varargs[untyped]): untyped
macro b*(e: varargs[untyped]): untyped
macro base*(e: varargs[untyped]): untyped
macro bdi*(e: varargs[untyped]): untyped
macro bdo*(e: varargs[untyped]): untyped
macro big*(e: varargs[untyped]): untyped
macro blockquote*(e: varargs[untyped]): untyped
macro body*(e: varargs[untyped]): untyped
macro br*(e: varargs[untyped]): untyped
macro button*(e: varargs[untyped]): untyped
macro canvas*(e: varargs[untyped]): untyped
macro caption*(e: varargs[untyped]): untyped
macro center*(e: varargs[untyped]): untyped
macro cite*(e: varargs[untyped]): untyped
macro code*(e: varargs[untyped]): untyped
macro col*(e: varargs[untyped]): untyped
macro colgroup*(e: varargs[untyped]): untyped
macro data*(e: varargs[untyped]): untyped
macro datalist*(e: varargs[untyped]): untyped
macro dd*(e: varargs[untyped]): untyped
macro del*(e: varargs[untyped]): untyped
macro details*(e: varargs[untyped]): untyped
macro dfn*(e: varargs[untyped]): untyped
macro dialog*(e: varargs[untyped]): untyped
macro `div`*(e: varargs[untyped]): untyped
macro dl*(e: varargs[untyped]): untyped
macro dt*(e: varargs[untyped]): untyped
macro em*(e: varargs[untyped]): untyped
macro embed*(e: varargs[untyped]): untyped
macro fieldset*(e: varargs[untyped]): untyped
macro figure*(e: varargs[untyped]): untyped
macro figcaption*(e: varargs[untyped]): untyped
macro footer*(e: varargs[untyped]): untyped
macro form*(e: varargs[untyped]): untyped
macro h1*(e: varargs[untyped]): untyped
macro h2*(e: varargs[untyped]): untyped
macro h3*(e: varargs[untyped]): untyped
macro h4*(e: varargs[untyped]): untyped
macro h5*(e: varargs[untyped]): untyped
macro h6*(e: varargs[untyped]): untyped
macro head*(e: varargs[untyped]): untyped
macro header*(e: varargs[untyped]): untyped
macro html*(e: varargs[untyped]): untyped
macro hr*(): untyped
macro i*(e: varargs[untyped]): untyped
macro iframe*(e: varargs[untyped]): untyped
macro img*(e: varargs[untyped]): untyped
macro input*(e: varargs[untyped]): untyped
macro ins*(e: varargs[untyped]): untyped
macro kbd*(e: varargs[untyped]): untyped
macro keygen*(e: varargs[untyped]): untyped
macro label*(e: varargs[untyped]): untyped
macro legend*(e: varargs[untyped]): untyped
macro li*(e: varargs[untyped]): untyped
macro link*(e: varargs[untyped]): untyped
macro main*(e: varargs[untyped]): untyped
macro map*(e: varargs[untyped]): untyped
macro mark*(e: varargs[untyped]): untyped
macro marquee*(e: varargs[untyped]): untyped
macro meta*(e: varargs[untyped]): untyped
macro meter*(e: varargs[untyped]): untyped
macro nav*(e: varargs[untyped]): untyped
macro noscript*(e: varargs[untyped]): untyped
macro `object`*(e: varargs[untyped]): untyped
macro ol*(e: varargs[untyped]): untyped
macro optgroup*(e: varargs[untyped]): untyped
macro option*(e: varargs[untyped]): untyped
macro output*(e: varargs[untyped]): untyped
macro p*(e: varargs[untyped]): untyped
macro param*(e: varargs[untyped]): untyped
macro picture*(e: varargs[untyped]): untyped
macro pre*(e: varargs[untyped]): untyped
macro progress*(e: varargs[untyped]): untyped
macro q*(e: varargs[untyped]): untyped
macro rb*(e: varargs[untyped]): untyped
macro rp*(e: varargs[untyped]): untyped
macro rt*(e: varargs[untyped]): untyped
macro rtc*(e: varargs[untyped]): untyped
macro ruby*(e: varargs[untyped]): untyped
macro s*(e: varargs[untyped]): untyped
macro samp*(e: varargs[untyped]): untyped
macro script*(e: varargs[untyped]): untyped
macro section*(e: varargs[untyped]): untyped
macro select*(e: varargs[untyped]): untyped
macro slot*(e: varargs[untyped]): untyped
macro small*(e: varargs[untyped]): untyped
macro source*(e: varargs[untyped]): untyped
macro span*(e: varargs[untyped]): untyped
macro strong*(e: varargs[untyped]): untyped
macro style*(e: varargs[untyped]): untyped
macro sub*(e: varargs[untyped]): untyped
macro summary*(e: varargs[untyped]): untyped
macro sup*(e: varargs[untyped]): untyped
macro table*(e: varargs[untyped]): untyped
macro tbody*(e: varargs[untyped]): untyped
macro td*(e: varargs[untyped]): untyped
macro `template`*(e: varargs[untyped]): untyped
macro textarea*(e: varargs[untyped]): untyped
macro tfoot*(e: varargs[untyped]): untyped
macro th*(e: varargs[untyped]): untyped
macro thead*(e: varargs[untyped]): untyped
macro time*(e: varargs[untyped]): untyped
macro title*(e: varargs[untyped]): untyped
macro tr*(e: varargs[untyped]): untyped
macro track*(e: varargs[untyped]): untyped
macro tt*(e: varargs[untyped]): untyped
macro u*(e: varargs[untyped]): untyped
macro ul*(e: varargs[untyped]): untyped
macro `var`*(e: varargs[untyped]): untyped
macro video*(e: varargs[untyped]): untyped
macro wbr*(e: varargs[untyped]): untyped
macro portal*(e: varargs[untyped]): untyped
macro math*(e: varargs[untyped]): untyped
macro maction*(e: varargs[untyped]): untyped
macro menclose*(e: varargs[untyped]): untyped
macro merror*(e: varargs[untyped]): untyped
macro mfenced*(e: varargs[untyped]): untyped
macro mfrac*(e: varargs[untyped]): untyped
macro mglyph*(e: varargs[untyped]): untyped
macro mi*(e: varargs[untyped]): untyped
macro mlabeledtr*(e: varargs[untyped]): untyped
macro mmultiscripts*(e: varargs[untyped]): untyped
macro mn*(e: varargs[untyped]): untyped
macro mo*(e: varargs[untyped]): untyped
macro mover*(e: varargs[untyped]): untyped
macro mpadded*(e: varargs[untyped]): untyped
macro mphantom*(e: varargs[untyped]): untyped
macro mroot*(e: varargs[untyped]): untyped
macro mrow*(e: varargs[untyped]): untyped
macro ms*(e: varargs[untyped]): untyped
macro mspace*(e: varargs[untyped]): untyped
macro msqrt*(e: varargs[untyped]): untyped
macro mstyle*(e: varargs[untyped]): untyped
macro msub*(e: varargs[untyped]): untyped
macro msubsup*(e: varargs[untyped]): untyped
macro msup*(e: varargs[untyped]): untyped
macro mtable*(e: varargs[untyped]): untyped
macro mtd*(e: varargs[untyped]): untyped
macro mtext*(e: varargs[untyped]): untyped
macro munder*(e: varargs[untyped]): untyped
macro munderover*(e: varargs[untyped]): untyped
macro semantics*(e: varargs[untyped]): untyped
macro annotation*(e: varargs[untyped]): untyped
macro `annotation-xml`*(e: varargs[untyped]): untyped
#module $std/htmlparser.nim
import std/streams
import std/xmltree
import std/unicode
type HtmlTag* = enum
    tagUnknown, tagA, tagAbbr, tagAcronym, tagAddress, tagApplet, tagArea, tagArticle, tagAside, tagAudio, tagB, tagBase, tagBdi, tagBdo, tagBasefont, tagBig, tagBlockquote, tagBody, tagBr, tagButton, tagCanvas, tagCaption, tagCenter, tagCite, tagCode, tagCol, tagColgroup, tagCommand, tagDatalist, tagDd, tagDel, tagDetails, tagDfn, tagDialog, tagDiv, tagDir, tagDl, tagDt, tagEm, tagEmbed, tagFieldset, tagFigcaption, tagFigure, tagFont, tagFooter, tagForm, tagFrame, tagFrameset, tagH1, tagH2, tagH3, tagH4, tagH5, tagH6, tagHead, tagHeader, tagHgroup, tagHtml, tagHr, tagI, tagIframe, tagImg, tagInput, tagIns, tagIsindex, tagKbd, tagKeygen, tagLabel, tagLegend, tagLi, tagLink, tagMap, tagMark, tagMenu, tagMeta, tagMeter, tagNav, tagNobr, tagNoframes, tagNoscript, tagObject, tagOl, tagOptgroup, tagOption, tagOutput, tagP, tagParam, tagPre, tagProgress, tagQ, tagRp, tagRt, tagRuby, tagS, tagSamp, tagScript, tagSection, tagSelect, tagSmall, tagSource, tagSpan, tagStrike, tagStrong, tagStyle, tagSub, tagSummary, tagSup, tagTable, tagTbody, tagTd, tagTextarea, tagTfoot, tagTh, tagThead, tagTime, tagTitle, tagTr, tagTrack, tagTt, tagU, tagUl, tagVar, tagVideo, tagWbr
const tagToStr*: auto
const InlineTags*: auto
const BlockTags*: auto
const SingleTags*: auto
proc htmlTag*(n: XmlNode): HtmlTag
proc htmlTag*(s: string): HtmlTag
proc runeToEntity*(rune: Rune): string
proc entityToRune*(entity: string): Rune
proc entityToUtf8*(entity: string): string
const htmlMaxDepth* = 512
proc parseHtml*(s: Stream, filename: string, errors: var seq[string]): XmlNode
proc parseHtml*(s: Stream): XmlNode
proc parseHtml*(html: string): XmlNode
proc loadHtml*(path: string, errors: var seq[string]): XmlNode
proc loadHtml*(path: string): XmlNode
#module $std/httpclient.nim
import std/net
import std/uri
import std/httpcore
import std/times
import std/streams
import std/asyncnet
import std/asyncdispatch
export httpcore except parseHeader
type Response* = ref object
    version*: string
    status*: string
    headers*: HttpHeaders
    bodyStream*: Stream
type AsyncResponse* = ref object
    version*: string
    status*: string
    headers*: HttpHeaders
    bodyStream*: FutureStream[string]
proc code*(response: Response | AsyncResponse): HttpCode
proc contentType*(response: Response | AsyncResponse): string
proc contentLength*(response: Response | AsyncResponse): int
proc lastModified*(response: Response | AsyncResponse): DateTime
proc body*(response: Response): string
proc body*(response: AsyncResponse): Future[string]
type Proxy* = ref object
    url*: Uri
type MultipartEntries* = openArray[tuple[name, content: string]]
type MultipartData* = ref object
type ProtocolError* = object of IOError
type HttpRequestError* = object of IOError
const defUserAgent* = "Nim-httpclient/" & NimVersion
proc newProxy*(url: Uri): Proxy
proc newProxy*(url: string): Proxy
proc newProxy*(url: Uri; auth: string): Proxy
proc newProxy*(url: string; auth: string): Proxy
proc auth*(p: Proxy): string
proc newMultipartData*: MultipartData
proc `$`*(data: MultipartData): string
proc add*(p: MultipartData, name, content: string, filename: string = "", contentType: string = "", useStream = true)
proc add*(p: MultipartData, xs: MultipartEntries): MultipartData
proc newMultipartData*(xs: MultipartEntries): MultipartData
proc addFiles*(p: MultipartData, xs: openArray[tuple[name, file: string]], mimeDb = newMimetypes(), useStream = true): MultipartData
proc `[]=`*(p: MultipartData, name, content: string)
proc `[]=`*(p: MultipartData, name: string, file: tuple[name, contentType, content: string])
type ProgressChangedProc*[ReturnType] = proc(total, progress, speed: BiggestInt): ReturnType
type HttpClientBase*[SocketType] = ref object
    headers*: HttpHeaders
    timeout*: int
    onProgressChanged*: ProgressChangedProc[void]
    onProgressChanged*: ProgressChangedProc[Future[void]]
    maxBodySize*: int
type HttpClient* = HttpClientBase[Socket]
proc newHttpClient*(userAgent = defUserAgent, maxRedirects = 5, sslContext = getDefaultSSL(), proxy: Proxy = nil, timeout = -1, headers = newHttpHeaders(), maxBodySize = -1): HttpClient
type AsyncHttpClient* = HttpClientBase[AsyncSocket]
proc newAsyncHttpClient*(userAgent = defUserAgent, maxRedirects = 5, sslContext = getDefaultSSL(), proxy: Proxy = nil, headers = newHttpHeaders(), maxBodySize = -1): AsyncHttpClient
proc close*(client: HttpClient | AsyncHttpClient)
proc getSocket*(client: HttpClient): Socket
proc getSocket*(client: AsyncHttpClient): AsyncSocket
proc request*(client: HttpClient | AsyncHttpClient, url: Uri | string, httpMethod: HttpMethod | string = HttpGet, body = "", headers: HttpHeaders = nil, multipart: MultipartData = nil): Future[Response | AsyncResponse]
proc head*(client: HttpClient | AsyncHttpClient, url: Uri | string): Future[Response | AsyncResponse]
proc get*(client: HttpClient | AsyncHttpClient, url: Uri | string): Future[Response | AsyncResponse]
proc getContent*(client: HttpClient | AsyncHttpClient, url: Uri | string): Future[string]
proc delete*(client: HttpClient | AsyncHttpClient, url: Uri | string): Future[Response | AsyncResponse]
proc deleteContent*(client: HttpClient | AsyncHttpClient, url: Uri | string): Future[string]
proc post*(client: HttpClient | AsyncHttpClient, url: Uri | string, body = "", multipart: MultipartData = nil): Future[Response | AsyncResponse]
proc postContent*(client: HttpClient | AsyncHttpClient, url: Uri | string, body = "", multipart: MultipartData = nil): Future[string]
proc put*(client: HttpClient | AsyncHttpClient, url: Uri | string, body = "", multipart: MultipartData = nil): Future[Response | AsyncResponse]
proc putContent*(client: HttpClient | AsyncHttpClient, url: Uri | string, body = "", multipart: MultipartData = nil): Future[string]
proc patch*(client: HttpClient | AsyncHttpClient, url: Uri | string, body = "", multipart: MultipartData = nil): Future[Response | AsyncResponse]
proc patchContent*(client: HttpClient | AsyncHttpClient, url: Uri | string, body = "", multipart: MultipartData = nil): Future[string]
proc downloadFile*(client: HttpClient, url: Uri | string, filename: string)
proc downloadFile*(client: AsyncHttpClient, url: Uri | string, filename: string): Future[void]
#module $std/httpcore.nim
import std/tables
type HttpHeaders* = ref object
    table*: TableRef[string, seq[string]]
type HttpHeaderValues* = distinct seq[string]
type HttpCode* = distinct range[0..599]
type HttpVersion* = enum
    HttpVer11, HttpVer10
type HttpMethod* = enum
    HttpHead, HttpGet, HttpPost, HttpPut, HttpDelete, HttpTrace, HttpOptions, HttpConnect, HttpPatch
const Http100* = HttpCode(100)
const Http101* = HttpCode(101)
const Http102* = HttpCode(102)
const Http103* = HttpCode(103)
const Http200* = HttpCode(200)
const Http201* = HttpCode(201)
const Http202* = HttpCode(202)
const Http203* = HttpCode(203)
const Http204* = HttpCode(204)
const Http205* = HttpCode(205)
const Http206* = HttpCode(206)
const Http207* = HttpCode(207)
const Http208* = HttpCode(208)
const Http226* = HttpCode(226)
const Http300* = HttpCode(300)
const Http301* = HttpCode(301)
const Http302* = HttpCode(302)
const Http303* = HttpCode(303)
const Http304* = HttpCode(304)
const Http305* = HttpCode(305)
const Http307* = HttpCode(307)
const Http308* = HttpCode(308)
const Http400* = HttpCode(400)
const Http401* = HttpCode(401)
const Http402* = HttpCode(402)
const Http403* = HttpCode(403)
const Http404* = HttpCode(404)
const Http405* = HttpCode(405)
const Http406* = HttpCode(406)
const Http407* = HttpCode(407)
const Http408* = HttpCode(408)
const Http409* = HttpCode(409)
const Http410* = HttpCode(410)
const Http411* = HttpCode(411)
const Http412* = HttpCode(412)
const Http413* = HttpCode(413)
const Http414* = HttpCode(414)
const Http415* = HttpCode(415)
const Http416* = HttpCode(416)
const Http417* = HttpCode(417)
const Http418* = HttpCode(418)
const Http421* = HttpCode(421)
const Http422* = HttpCode(422)
const Http423* = HttpCode(423)
const Http424* = HttpCode(424)
const Http425* = HttpCode(425)
const Http426* = HttpCode(426)
const Http428* = HttpCode(428)
const Http429* = HttpCode(429)
const Http431* = HttpCode(431)
const Http451* = HttpCode(451)
const Http500* = HttpCode(500)
const Http501* = HttpCode(501)
const Http502* = HttpCode(502)
const Http503* = HttpCode(503)
const Http504* = HttpCode(504)
const Http505* = HttpCode(505)
const Http506* = HttpCode(506)
const Http507* = HttpCode(507)
const Http508* = HttpCode(508)
const Http510* = HttpCode(510)
const Http511* = HttpCode(511)
const httpNewLine* = "\c\L"
const headerLimit* = 10_000
func toCaseInsensitive*(headers: HttpHeaders, s: string): string
func newHttpHeaders*(titleCase = false): HttpHeaders
func newHttpHeaders*(keyValuePairs: openArray[tuple[key: string, val: string]], titleCase = false): HttpHeaders
func `$`*(headers: HttpHeaders): string
proc clear*(headers: HttpHeaders)
func `[]`*(headers: HttpHeaders, key: string): HttpHeaderValues
converter toString*(values: HttpHeaderValues): string
func `[]`*(headers: HttpHeaders, key: string, i: int): string
proc `[]=`*(headers: HttpHeaders, key, value: string)
proc `[]=`*(headers: HttpHeaders, key: string, value: seq[string])
proc add*(headers: HttpHeaders, key, value: string)
proc del*(headers: HttpHeaders, key: string)
iterator pairs*(headers: HttpHeaders): tuple[key, value: string]
func contains*(values: HttpHeaderValues, value: string): bool
func hasKey*(headers: HttpHeaders, key: string): bool
func getOrDefault*(headers: HttpHeaders, key: string, default = @[""].HttpHeaderValues): HttpHeaderValues
func len*(headers: HttpHeaders): int
func parseHeader*(line: string): tuple[key: string, value: seq[string]]
func `==`*(protocol: tuple[orig: string, major, minor: int], ver: HttpVersion): bool
func contains*(methods: set[HttpMethod], x: string): bool
func `$`*(code: HttpCode): string
func `==`*(a, b: HttpCode): bool
func is1xx*(code: HttpCode): bool
func is2xx*(code: HttpCode): bool
func is3xx*(code: HttpCode): bool
func is4xx*(code: HttpCode): bool
func is5xx*(code: HttpCode): bool
#module $std/importutils.nim
type Goo*[T] = object
proc initFoo*(): auto
proc privateAccess*(t: typedesc)
#module $std/inotify.nim
import std/syncio
type InotifyEvent* {.pure.} = object
    wd*: FileHandle
    mask*: uint32
    cookie*: uint32
    len*: uint32
    name*: UncheckedArray[char]
const IN_ACCESS* = 0x00000001
const IN_MODIFY* = 0x00000002
const IN_ATTRIB* = 0x00000004
const IN_CLOSE_WRITE* = 0x00000008
const IN_CLOSE_NOWRITE* = 0x00000010
const IN_CLOSE* = (IN_CLOSE_WRITE or IN_CLOSE_NOWRITE)
const IN_OPEN* = 0x00000020
const IN_MOVED_FROM* = 0x00000040
const IN_MOVED_TO* = 0x00000080
const IN_MOVE* = (IN_MOVED_FROM or IN_MOVED_TO)
const IN_CREATE* = 0x00000100
const IN_DELETE* = 0x00000200
const IN_DELETE_SELF* = 0x00000400
const IN_MOVE_SELF* = 0x00000800
const IN_UNMOUNT* = 0x00002000
const IN_Q_OVERFLOW* = 0x00004000
const IN_IGNORED* = 0x00008000
const IN_ONLYDIR* = 0x01000000
const IN_DONT_FOLLOW* = 0x02000000
const IN_EXCL_UNLINK* = 0x04000000
const IN_MASK_ADD* = 0x20000000
const IN_ISDIR* = 0x40000000
const IN_ONESHOT* = 0x80000000
const IN_ALL_EVENTS*: auto
proc inotify_init*(): FileHandle
proc inotify_init1*(flags: cint): FileHandle
proc inotify_add_watch*(fd: cint; name: cstring; mask: uint32): cint
proc inotify_rm_watch*(fd: cint; wd: cint): cint
iterator inotify_events*(evs: pointer, n: int): ptr InotifyEvent
#module $std/intsets.nim
import std/packedsets
export packedsets
type IntSet* = PackedSet[int]
proc toIntSet*(x: openArray[int]): IntSet
proc initIntSet*(): IntSet
#module $std/isolation.nim
type Isolated*[T] = object
proc `=copy`*[T](dest: var Isolated[T]; src: Isolated[T])
proc `=sink`*[T](dest: var Isolated[T]; src: Isolated[T])
proc `=destroy`*[T](dest: var Isolated[T])
func isolate*[T](value: sink T): Isolated[T]
func unsafeIsolate*[T](value: sink T): Isolated[T]
func extract*[T](src: var Isolated[T]): T
#module $std/jsbigints.nim
type JsBigInt* = distinct JsBigIntImpl
func big*(integer: SomeInteger): JsBigInt
func `'big`*(num: cstring): JsBigInt
func big*(integer: cstring): JsBigInt
func toCstring*(this: JsBigInt; radix: 2..36): cstring
func toCstring*(this: JsBigInt): cstring
func `$`*(this: JsBigInt): string
func wrapToInt*(this: JsBigInt; bits: Natural): JsBigInt
func wrapToUint*(this: JsBigInt; bits: Natural): JsBigInt
func toNumber*(this: JsBigInt): int
func `+`*(x, y: JsBigInt): JsBigInt
func `-`*(x, y: JsBigInt): JsBigInt
func `*`*(x, y: JsBigInt): JsBigInt
func `div`*(x, y: JsBigInt): JsBigInt
func `mod`*(x, y: JsBigInt): JsBigInt
func `<`*(x, y: JsBigInt): bool
func `<=`*(x, y: JsBigInt): bool
func `==`*(x, y: JsBigInt): bool
func `**`*(x, y: JsBigInt): JsBigInt
func `and`*(x, y: JsBigInt): JsBigInt
func `or`*(x, y: JsBigInt): JsBigInt
func `xor`*(x, y: JsBigInt): JsBigInt
func `shl`*(a, b: JsBigInt): JsBigInt
func `shr`*(a, b: JsBigInt): JsBigInt
func `-`*(this: JsBigInt): JsBigInt
func inc*(this: var JsBigInt)
func dec*(this: var JsBigInt)
func inc*(this: var JsBigInt; amount: JsBigInt)
func dec*(this: var JsBigInt; amount: JsBigInt)
func `+=`*(x: var JsBigInt; y: JsBigInt)
func `-=`*(x: var JsBigInt; y: JsBigInt)
func `*=`*(x: var JsBigInt; y: JsBigInt)
func `/=`*(x: var JsBigInt; y: JsBigInt)
proc `+`*(_: JsBigInt): JsBigInt
proc low*(_: typedesc[JsBigInt]): JsBigInt
proc high*(_: typedesc[JsBigInt]): JsBigInt
type JsBigIntImpl = int
#module $std/jsconsole.nim
type Console* = ref object of JsRoot
proc log*(console: Console)
proc debug*(console: Console)
proc info*(console: Console)
proc error*(console: Console)
template exception*(console: Console, args: varargs[untyped])
proc trace*(console: Console)
proc warn*(console: Console)
proc clear*(console: Console)
proc count*(console: Console, label = "".cstring)
proc countReset*(console: Console, label = "".cstring)
proc group*(console: Console, label = "".cstring)
proc groupCollapsed*(console: Console, label = "".cstring)
proc groupEnd*(console: Console)
proc time*(console: Console, label = "".cstring)
proc timeEnd*(console: Console, label = "".cstring)
proc timeLog*(console: Console, label = "".cstring)
proc table*(console: Console)
template jsAssert*(console: Console; assertion)
func dir*(console: Console; obj: auto)
func dirxml*(console: Console; obj: auto)
func timeStamp*(console: Console; label: cstring)
var console*: Console
#module $std/jscore.nim
type MathLib* = ref object
type JsonLib* = ref object
type DateLib* = ref object
type DateTime* = ref object
var Math*: MathLib
var Date*: DateLib
var JSON*: JsonLib
proc abs*(m: MathLib, a: SomeNumber): SomeNumber
proc acos*(m: MathLib, a: SomeNumber): float
proc acosh*(m: MathLib, a: SomeNumber): float
proc asin*(m: MathLib, a: SomeNumber): float
proc asinh*(m: MathLib, a: SomeNumber): float
proc atan*(m: MathLib, a: SomeNumber): float
proc atan2*(m: MathLib, a: SomeNumber): float
proc atanh*(m: MathLib, a: SomeNumber): float
proc cbrt*(m: MathLib, f: SomeFloat): SomeFloat
proc ceil*(m: MathLib, f: SomeFloat): SomeFloat
proc clz32*(m: MathLib, f: SomeInteger): int
proc cos*(m: MathLib, a: SomeNumber): float
proc cosh*(m: MathLib, a: SomeNumber): float
proc exp*(m: MathLib, a: SomeNumber): float
proc expm1*(m: MathLib, a: SomeNumber): float
proc floor*(m: MathLib, f: SomeFloat): int
proc fround*(m: MathLib, f: SomeFloat): float32
proc hypot*(m: MathLib, args: varargs[distinct SomeNumber]): float
proc imul*(m: MathLib, a, b: int32): int32
proc log*(m: MathLib, a: SomeNumber): float
proc log10*(m: MathLib, a: SomeNumber): float
proc log1p*(m: MathLib, a: SomeNumber): float
proc log2*(m: MathLib, a: SomeNumber): float
proc max*(m: MathLib, a, b: SomeNumber): SomeNumber
proc min*[T: SomeNumber | JsRoot](m: MathLib, a, b: T): T
proc pow*(m: MathLib, a, b: distinct SomeNumber): float
proc random*(m: MathLib): float
proc round*(m: MathLib, f: SomeFloat): int
proc sign*(m: MathLib, f: SomeNumber): int
proc sin*(m: MathLib, a: SomeNumber): float
proc sinh*(m: MathLib, a: SomeNumber): float
proc sqrt*(m: MathLib, f: SomeFloat): SomeFloat
proc tan*(m: MathLib, a: SomeNumber): float
proc tanh*(m: MathLib, a: SomeNumber): float
proc trunc*(m: MathLib, f: SomeFloat): int
proc now*(d: DateLib): int
proc UTC*(d: DateLib): int
proc parse*(d: DateLib, s: cstring): int
proc newDate*(): DateTime
proc newDate*(date: int | string): DateTime
proc newDate*(date: int64): DateTime
proc newDate*(year, month, day, hours, minutes, seconds, milliseconds: int): DateTime
proc getDay*(d: DateTime): int
proc getFullYear*(d: DateTime): int
proc getHours*(d: DateTime): int
proc getMilliseconds*(d: DateTime): int
proc getMinutes*(d: DateTime): int
proc getMonth*(d: DateTime): int
proc getSeconds*(d: DateTime): int
proc getTime*(d: DateTime): int
proc getTimezoneOffset*(d: DateTime): int
proc getUTCDate*(d: DateTime): int
proc getUTCDay*(d: DateTime): int
proc getUTCFullYear*(d: DateTime): int
proc getUTCHours*(d: DateTime): int
proc getUTCMilliseconds*(d: DateTime): int
proc getUTCMinutes*(d: DateTime): int
proc getUTCMonth*(d: DateTime): int
proc getUTCSeconds*(d: DateTime): int
proc getYear*(d: DateTime): int
proc setFullYear*(d: DateTime, year: int)
func toDateString*(d: DateTime): cstring
func toISOString*(d: DateTime): cstring
func toJSON*(d: DateTime): cstring
proc toString*(d: DateTime): cstring
func toTimeString*(d: DateTime): cstring
func toUTCString*(d: DateTime): cstring
proc stringify*(l: JsonLib, s: JsRoot): cstring
proc parse*(l: JsonLib, s: cstring): JsRoot
func debugger*()
func copyWithin*[T](self: openArray[T]; target: int): seq[T]
func copyWithin*[T](self: openArray[T]; target, start: int): seq[T]
func copyWithin*[T](self: openArray[T]; target, start, ends: int): seq[T]
func shift*[T](self: seq[T]): T
func queueMicrotask*(function: proc)
#module $std/jsfetch.nim
import std/asyncjs
import std/jsformdata
import std/jsheaders
export jsformdata, jsheaders
from std / jsffi import JsObject
type FetchOptions* = ref object of JsRoot
    keepalive*: bool
    metod*: cstring
    body*, integrity*, referrer*, mode*, credentials*, cache*, redirect*, referrerPolicy*: cstring
    headers*: Headers
type FetchModes* = enum
    fmCors, fmNoCors, fmSameOrigin
type FetchCredentials* = enum
    fcInclude, fcSameOrigin, fcOmit
type FetchCaches* = enum
    fchDefault, fchNoStore, fchReload, fchNoCache, fchForceCache
type FetchRedirects* = enum
    frFollow, frError, frManual
type FetchReferrerPolicies* = enum
    frpNoReferrer, frpNoReferrerWhenDowngrade, frpOrigin, frpOriginWhenCrossOrigin, frpUnsafeUrl
type Response* = ref object of JsRoot
    bodyUsed*, ok*, redirected*: bool
    typ*: cstring
    url*, statusText*: cstring
    status*: cint
    headers*: Headers
    body*: cstring
type Request* = ref object of JsRoot
    bodyUsed*, ok*, redirected*: bool
    typ*: cstring
    url*, statusText*: cstring
    status*: cint
    headers*: Headers
    body*: cstring
func newResponse*(body: cstring | FormData): Response
func newRequest*(url: cstring): Request
func newRequest*(url: cstring; fetchOptions: FetchOptions): Request
func clone*(self: Response | Request): Response
proc text*(self: Response): Future[cstring]
proc json*(self: Response): Future[JsObject]
proc formData*(self: Response): Future[FormData]
proc unsafeNewFetchOptions*(metod, body, mode, credentials, cache, referrerPolicy: cstring; keepalive: bool; redirect = "follow".cstring; referrer = "client".cstring; integrity = "".cstring; headers: Headers = newHeaders()): FetchOptions
func newfetchOptions*(metod = HttpGet; body: cstring = nil; mode = fmCors; credentials = fcSameOrigin; cache = fchDefault; referrerPolicy = frpNoReferrerWhenDowngrade; keepalive = false; redirect = frFollow; referrer = "client".cstring; integrity = "".cstring, headers: Headers = newHeaders()): FetchOptions
proc fetch*(url: cstring | Request): Future[Response]
proc fetch*(url: cstring | Request; options: FetchOptions): Future[Response]
func toCstring*(self: Request | Response | FetchOptions): cstring
func `$`*(self: Request | Response | FetchOptions): string
#module $std/jsffi.nim
proc toJsKey*[T: SomeInteger](text: cstring, t: type T): T
proc toJsKey*[T: enum](text: cstring, t: type T): T
proc toJsKey*(text: cstring, t: type cstring): cstring
proc toJsKey*[T: SomeFloat](text: cstring, t: type T): T
type JsKey* = any
type JsObject* = ref object of JsRoot
type JsAssoc*[K: JsKey, V] = ref object of JsRoot
type js* = JsObject
var jsArguments*: JsObject
var jsNull*: JsObject
var jsUndefined*: JsObject
var jsDirname*: cstring
var jsFilename*: cstring
proc isNull*[T](x: T): bool
proc isUndefined*[T](x: T): bool
type JsError* = object of JsRoot
    message*: cstring
type JsEvalError* = object of JsError
type JsRangeError* = object of JsError
type JsReferenceError* = object of JsError
type JsSyntaxError* = object of JsError
type JsTypeError* = object of JsError
type JsURIError* = object of JsError
proc newJsObject*: JsObject
proc newJsAssoc*[K: JsKey, V]: JsAssoc[K, V]
proc hasOwnProperty*(x: JsObject, prop: cstring): bool
proc jsTypeOf*(x: JsObject): cstring
proc jsNew*(x: auto): JsObject
proc jsDelete*(x: auto): JsObject
proc require*(module: cstring): JsObject
proc to*(x: JsObject, T: typedesc): T
proc toJs*[T](val: T): JsObject
template toJs*(s: string): JsObject
macro jsFromAst*(n: untyped): untyped
proc `&`*(a, b: cstring): cstring
proc `+`*(x, y: JsObject): JsObject
proc `-`*(x, y: JsObject): JsObject
proc `*`*(x, y: JsObject): JsObject
proc `/`*(x, y: JsObject): JsObject
proc `%`*(x, y: JsObject): JsObject
proc `+=`*(x, y: JsObject): JsObject
proc `-=`*(x, y: JsObject): JsObject
proc `*=`*(x, y: JsObject): JsObject
proc `/=`*(x, y: JsObject): JsObject
proc `%=`*(x, y: JsObject): JsObject
proc `++`*(x: JsObject): JsObject
proc `--`*(x: JsObject): JsObject
proc `>`*(x, y: JsObject): JsObject
proc `<`*(x, y: JsObject): JsObject
proc `>=`*(x, y: JsObject): JsObject
proc `<=`*(x, y: JsObject): JsObject
proc `**`*(x, y: JsObject): JsObject
proc `and`*(x, y: JsObject): JsObject
proc `or`*(x, y: JsObject): JsObject
proc `not`*(x: JsObject): JsObject
proc `in`*(x, y: JsObject): JsObject
proc `[]`*(obj: JsObject, field: cstring): JsObject
proc `[]`*(obj: JsObject, field: int): JsObject
proc `[]=`*[T](obj: JsObject, field: cstring, val: T)
proc `[]=`*[T](obj: JsObject, field: int, val: T)
proc `[]`*[K: JsKey, V](obj: JsAssoc[K, V], field: K): V
proc `[]=`*[K: JsKey, V](obj: JsAssoc[K, V], field: K, val: V)
proc `[]`*[V](obj: JsAssoc[cstring, V], field: string): V
proc `[]=`*[V](obj: JsAssoc[cstring, V], field: string, val: V)
proc `==`*(x, y: JsRoot): bool
macro `.`*(obj: JsObject, field: untyped): JsObject
macro `.=`*(obj: JsObject, field, value: untyped): untyped
macro `.()`*(obj: JsObject, field: untyped, args: varargs[JsObject, jsFromAst]): JsObject
macro `.`*[K: cstring, V](obj: JsAssoc[K, V], field: untyped): V
macro `.=`*[K: cstring, V](obj: JsAssoc[K, V], field: untyped, value: V): untyped
macro `.()`*[K: cstring, V: proc](obj: JsAssoc[K, V], field: untyped, args: varargs[untyped]): auto
iterator pairs*(obj: JsObject): (cstring, JsObject)
iterator items*(obj: JsObject): JsObject
iterator keys*(obj: JsObject): cstring
iterator pairs*[K: JsKey, V](assoc: JsAssoc[K, V]): (K, V)
iterator items*[K, V](assoc: JsAssoc[K, V]): V
iterator keys*[K: JsKey, V](assoc: JsAssoc[K, V]): K
macro `{}`*(typ: typedesc, xs: varargs[untyped]): auto
macro bindMethod*(procedure: typed): auto
#module $std/jsformdata.nim
from std / dom import Blob
type FormData* = ref object of JsRoot
func newFormData*(): FormData
func add*(self: FormData; name: cstring; value: SomeNumber | bool | cstring | Blob)
func add*(self: FormData; name: cstring; value: SomeNumber | bool | cstring | Blob; filename: cstring)
func delete*(self: FormData; name: cstring)
func getAll*(self: FormData; name: cstring): seq[cstring]
func hasKey*(self: FormData; name: cstring): bool
func keys*(self: FormData): seq[cstring]
func values*(self: FormData): seq[cstring]
func pairs*(self: FormData): seq[tuple[key, val: cstring]]
func put*(self: FormData; name: cstring; value: SomeNumber | bool | cstring | Blob; filename: cstring)
func `[]=`*(self: FormData; name: cstring; value: SomeNumber | bool | cstring | Blob)
func `[]`*(self: FormData; name: cstring): cstring
func clear*(self: FormData)
func toCstring*(self: FormData): cstring
func `$`*(self: FormData): string
func len*(self: FormData): int
#module $std/jsheaders.nim
type Headers* = ref object of JsRoot
func newHeaders*(): Headers
func add*(self: Headers; key: cstring; value: cstring)
func delete*(self: Headers; key: cstring)
func hasKey*(self: Headers; key: cstring): bool
func keys*(self: Headers): seq[cstring]
func values*(self: Headers): seq[cstring]
func entries*(self: Headers): seq[tuple[key, value: cstring]]
func `[]`*(self: Headers; key: cstring): cstring
func `[]=`*(self: Headers; key: cstring; value: cstring)
func clear*(self: Headers)
func toCstring*(self: Headers): cstring
func `$`*(self: Headers): string
func len*(self: Headers): int
#module $std/json.nim
import std/hashes
import std/tables
import std/strutils
import std/lexbase
import std/streams
import std/macros
import std/parsejson
import std/options
import std/syncio
export tables.`$`
export parsejson.JsonEventKind, parsejson.JsonError, JsonParser, JsonKindError, open, close, str, getInt, getFloat, kind, getColumn, getLine, getFilename, errorMsg, errorMsgExpected, next, JsonParsingError, raiseParseErr, nimIdentNormalize
type JsonNodeKind* = enum
    JNull, JBool, JInt, JFloat, JString, JObject, JArray
type JsonNode* = ref JsonNodeObj
type JsonNodeObj* = object
    kind*: JsonNodeKind
    str*: string
    num*: BiggestInt
    fnum*: float
    bval*: bool
    fields*: OrderedTable[string, JsonNode]
    elems*: seq[JsonNode]
proc newJString*(s: string): JsonNode
proc newJInt*(n: BiggestInt): JsonNode
proc newJFloat*(n: float): JsonNode
proc newJBool*(b: bool): JsonNode
proc newJNull*(): JsonNode
proc newJObject*(): JsonNode
proc newJArray*(): JsonNode
proc getStr*(n: JsonNode, default: string = ""): string
proc getInt*(n: JsonNode, default: int = 0): int
proc getBiggestInt*(n: JsonNode, default: BiggestInt = 0): BiggestInt
proc getFloat*(n: JsonNode, default: float = 0.0): float
proc getBool*(n: JsonNode, default: bool = false): bool
proc getFields*(n: JsonNode, default = initOrderedTable[string, JsonNode](2)): OrderedTable[string, JsonNode]
proc getElems*(n: JsonNode, default: seq[JsonNode] = @[]): seq[JsonNode]
proc add*(father, child: JsonNode)
proc add*(obj: JsonNode, key: string, val: JsonNode)
proc `%`*(s: string): JsonNode
proc `%`*(n: uint): JsonNode
proc `%`*(n: int): JsonNode
proc `%`*(n: BiggestUInt): JsonNode
proc `%`*(n: BiggestInt): JsonNode
proc `%`*(n: float): JsonNode
proc `%`*(b: bool): JsonNode
proc `%`*(keyVals: openArray[tuple[key: string, val: JsonNode]]): JsonNode
template `%`*(j: JsonNode): JsonNode
proc `%`*[T](elements: openArray[T]): JsonNode
proc `%`*[T](table: Table[string, T] | OrderedTable[string, T]): JsonNode
proc `%`*[T](opt: Option[T]): JsonNode
proc `%`*(elements: set[bool]): JsonNode
proc `[]=`*(obj: JsonNode, key: string, val: JsonNode)
proc `%`*[T: object](o: T): JsonNode
proc `%`*(o: ref object): JsonNode
proc `%`*(o: enum): JsonNode
macro `%*`*(x: untyped): untyped
proc `==`*(a, b: JsonNode): bool
proc hash*(n: OrderedTable[string, JsonNode]): Hash
proc hash*(n: JsonNode): Hash
proc len*(n: JsonNode): int
proc `[]`*(node: JsonNode, name: string): JsonNode
proc `[]`*(node: JsonNode, index: int): JsonNode
proc `[]`*(node: JsonNode, index: BackwardsIndex): JsonNode
proc `[]`*[U, V](a: JsonNode, x: HSlice[U, V]): JsonNode
proc hasKey*(node: JsonNode, key: string): bool
proc contains*(node: JsonNode, key: string): bool
proc contains*(node: JsonNode, val: JsonNode): bool
proc `{}`*(node: JsonNode, keys: varargs[string]): JsonNode
proc `{}`*(node: JsonNode, index: varargs[int]): JsonNode
proc getOrDefault*(node: JsonNode, key: string): JsonNode
proc `{}`*(node: JsonNode, key: string): JsonNode
proc `{}=`*(node: JsonNode, keys: varargs[string], value: JsonNode)
proc delete*(obj: JsonNode, key: string)
proc copy*(p: JsonNode): JsonNode
proc escapeJsonUnquoted*(s: string; result: var string)
proc escapeJsonUnquoted*(s: string): string
proc escapeJson*(s: string; result: var string)
proc escapeJson*(s: string): string
proc toUgly*(result: var string, node: JsonNode)
proc pretty*(node: JsonNode, indent = 2): string
proc `$`*(node: JsonNode): string
iterator items*(node: JsonNode): JsonNode
iterator mitems*(node: var JsonNode): var JsonNode
iterator pairs*(node: JsonNode): tuple[key: string, val: JsonNode]
iterator keys*(node: JsonNode): string
iterator mpairs*(node: var JsonNode): tuple[key: string, val: var JsonNode]
iterator parseJsonFragments*(s: Stream, filename: string = ""; rawIntegers = false, rawFloats = false): JsonNode
proc parseJson*(s: Stream, filename: string = ""; rawIntegers = false, rawFloats = false): JsonNode
proc parseJson*(buffer: string; rawIntegers = false, rawFloats = false): JsonNode
proc parseFile*(filename: string): JsonNode
macro isRefSkipDistinct*(arg: typed): untyped
proc to*[T](node: JsonNode, t: typedesc[T]): T
#module $std/jsonutils.nim
import std/strtabs
import std/json
import std/tables
import std/sets
import std/options
type Joptions* = object
    allowExtraKeys*: bool
    allowMissingKeys*: bool
type EnumMode* = enum
    joptEnumOrd, joptEnumSymbol, joptEnumString
type JsonNodeMode* = enum
    joptJsonNodeAsRef, joptJsonNodeAsCopy, joptJsonNodeAsObject
type ToJsonOptions* = object
    enumMode*: EnumMode
    jsonNodeMode*: JsonNodeMode
proc initToJsonOptions*(): ToJsonOptions
proc fromJson*[T](a: var T, b: JsonNode, opt = Joptions())
proc jsonTo*(b: JsonNode, T: typedesc, opt = Joptions()): T
proc toJson*[T](a: T, opt = initToJsonOptions()): JsonNode
proc fromJsonHook*[K: string | cstring, V](t: var(Table[K, V] | OrderedTable[K, V]), jsonNode: JsonNode, opt = Joptions())
proc toJsonHook*[K: string | cstring, V](t:(Table[K, V] | OrderedTable[K, V]), opt = initToJsonOptions()): JsonNode
proc fromJsonHook*[A](s: var SomeSet[A], jsonNode: JsonNode, opt = Joptions())
proc toJsonHook*[A](s: SomeSet[A], opt = initToJsonOptions()): JsonNode
proc fromJsonHook*[T](self: var Option[T], jsonNode: JsonNode, opt = Joptions())
proc toJsonHook*[T](self: Option[T], opt = initToJsonOptions()): JsonNode
proc fromJsonHook*(a: var StringTableRef, b: JsonNode)
proc toJsonHook*(a: StringTableRef): JsonNode
#module $std/jsre.nim
type RegExp* = ref object of JsRoot
    flags*: cstring
    dotAll*: bool
    global*: bool
    ignoreCase*: bool
    multiline*: bool
    source*: cstring
    sticky*: bool
    unicode*: bool
    lastIndex*: cint
    input*: cstring
    lastMatch*: cstring
    lastParen*: cstring
    leftContext*: cstring
    rightContext*: cstring
    hasIndices*: bool
func newRegExp*(pattern: cstring; flags: cstring): RegExp
func newRegExp*(pattern: cstring): RegExp
func compile*(self: RegExp; pattern: cstring; flags: cstring)
func replace*(pattern: cstring; self: RegExp; replacement: cstring): cstring
func replace*(pattern: cstring, self: RegExp, cb: proc(args: varargs[cstring]): cstring): cstring
func split*(pattern: cstring; self: RegExp): seq[cstring]
func match*(pattern: cstring; self: RegExp): seq[cstring]
func exec*(self: RegExp; pattern: cstring): seq[cstring]
func toCstring*(self: RegExp): cstring
func `$`*(self: RegExp): string
func contains*(pattern: cstring; self: RegExp): bool
func startsWith*(pattern: cstring; self: RegExp): bool
func endsWith*(pattern: cstring; self: RegExp): bool
#module $std/kqueue.nim
from std / posix import Timespec
const EVFILT_READ* = -1
const EVFILT_WRITE* = -2
const EVFILT_AIO* = -3
const EVFILT_VNODE* = -4
const EVFILT_PROC* = -5
const EVFILT_SIGNAL* = -6
const EVFILT_TIMER* = -7
const EVFILT_READ* = 0
const EVFILT_WRITE* = 1
const EVFILT_AIO* = 2
const EVFILT_VNODE* = 3
const EVFILT_PROC* = 4
const EVFILT_SIGNAL* = 5
const EVFILT_TIMER* = 6
const EVFILT_MACHPORT* = -8
const EVFILT_FS* = -9
const EVFILT_USER* = -10
const EVFILT_LIO* = -10
const EVFILT_USER* = -11
const EVFILT_EXCEPT* = -8
const EVFILT_USER* = -9
const EVFILT_FS* = -10
const EV_ADD* = 0x0001
const EV_DELETE* = 0x0002
const EV_ENABLE* = 0x0004
const EV_DISABLE* = 0x0008
const EV_ONESHOT* = 0x0010
const EV_CLEAR* = 0x0020
const EV_RECEIPT* = 0x0040
const EV_DISPATCH* = 0x0080
const EV_SYSFLAGS* = 0xF000
const EV_DROP* = 0x1000
const EV_FLAG1* = 0x2000
const EV_EOF* = 0x8000
const EV_ERROR* = 0x4000
const EV_NODATA* = 0x1000
const NOTE_FFNOP* = 0x00000000'u32
const NOTE_FFAND* = 0x40000000'u32
const NOTE_FFOR* = 0x80000000'u32
const NOTE_FFCOPY* = 0xc0000000'u32
const NOTE_FFCTRLMASK* = 0xc0000000'u32
const NOTE_FFLAGSMASK* = 0x00ffffff'u32
const NOTE_TRIGGER* = 0x01000000'u32
const NOTE_LOWAT* = 0x0001
const NOTE_DELETE* = 0x0001
const NOTE_WRITE* = 0x0002
const NOTE_EXTEND* = 0x0004
const NOTE_ATTRIB* = 0x0008
const NOTE_LINK* = 0x0010
const NOTE_RENAME* = 0x0020
const NOTE_REVOKE* = 0x0040
const NOTE_EXIT* = 0x80000000'u32
const NOTE_FORK* = 0x40000000'u32
const NOTE_EXEC* = 0x20000000'u32
const NOTE_PCTRLMASK* = 0xf0000000'u32
const NOTE_PDATAMASK* = 0x000fffff'u32
const NOTE_TRACK* = 0x00000001'u32
const NOTE_TRACKERR* = 0x00000002'u32
const NOTE_CHILD* = 0x00000004'u32
const NOTE_SECONDS* = 0x00000001'u32
const NOTE_MSECONDS* = 0x00000002'u32
const NOTE_USECONDS* = 0x00000004'u32
const NOTE_NSECONDS* = 0x00000008'u32
const NOTE_MSECONDS* = 0x00000000'u32
type KEvent* {.pure.} = object
    ident*: uint
    filter*: cshort
    flags*: cushort
    fflags*: cuint
    data*: int
    udata*: pointer
proc kqueue*(): cint
proc kevent*(kqFD: cint, changelist: ptr KEvent, nchanges: cint, eventlist: ptr KEvent, nevents: cint, timeout: ptr Timespec): cint
proc EV_SET*(event: ptr KEvent, ident: uint, filter: cshort, flags: cushort, fflags: cuint, data: int, udata: pointer)
#module $std/lenientops.nim
func `+`*[I: SomeInteger, F: SomeFloat](i: I, f: F): F
func `+`*[I: SomeInteger, F: SomeFloat](f: F, i: I): F
func `-`*[I: SomeInteger, F: SomeFloat](i: I, f: F): F
func `-`*[I: SomeInteger, F: SomeFloat](f: F, i: I): F
func `*`*[I: SomeInteger, F: SomeFloat](i: I, f: F): F
func `*`*[I: SomeInteger, F: SomeFloat](f: F, i: I): F
func `/`*[I: SomeInteger, F: SomeFloat](i: I, f: F): F
func `/`*[I: SomeInteger, F: SomeFloat](f: F, i: I): F
func `<`*[I: SomeInteger, F: SomeFloat](i: I, f: F): bool
func `<`*[I: SomeInteger, F: SomeFloat](f: F, i: I): bool
func `<=`*[I: SomeInteger, F: SomeFloat](i: I, f: F): bool
func `<=`*[I: SomeInteger, F: SomeFloat](f: F, i: I): bool
#module $std/lexbase.nim
import std/streams
const EndOfFile* = '\0'
const NewLines* = { '\c', '\L' }
type BaseLexer* = object of RootObj
    bufpos*: int
    buf*: string
    lineNumber*: int
    offsetBase*: int
proc close*(L: var BaseLexer)
proc handleCR*(L: var BaseLexer, pos: int): int
proc handleLF*(L: var BaseLexer, pos: int): int
proc handleRefillChar*(L: var BaseLexer, pos: int): int
proc open*(L: var BaseLexer, input: Stream, bufLen: int = 8192; refillChars: set[char] = NewLines)
proc getColNumber*(L: BaseLexer, pos: int): int
proc getCurrentLine*(L: BaseLexer, marker: bool = true): string
#module $std/linux.nim
import std/posix
const CSIGNAL* = 0x000000FF'i32
const CLONE_VM* = 0x00000100'i32
const CLONE_FS* = 0x00000200'i32
const CLONE_FILES* = 0x00000400'i32
const CLONE_SIGHAND* = 0x00000800'i32
const CLONE_PIDFD* = 0x00001000'i32
const CLONE_PTRACE* = 0x00002000'i32
const CLONE_VFORK* = 0x00004000'i32
const CLONE_PARENT* = 0x00008000'i32
const CLONE_THREAD* = 0x00010000'i32
const CLONE_NEWNS* = 0x00020000'i32
const CLONE_SYSVSEM* = 0x00040000'i32
const CLONE_SETTLS* = 0x00080000'i32
const CLONE_PARENT_SETTID* = 0x00100000'i32
const CLONE_CHILD_CLEARTID* = 0x00200000'i32
const CLONE_DETACHED* = 0x00400000'i32
const CLONE_UNTRACED* = 0x00800000'i32
const CLONE_CHILD_SETTID* = 0x01000000'i32
const CLONE_NEWCGROUP* = 0x02000000'i32
const CLONE_NEWUTS* = 0x04000000'i32
const CLONE_NEWIPC* = 0x08000000'i32
const CLONE_NEWUSER* = 0x10000000'i32
const CLONE_NEWPID* = 0x20000000'i32
const CLONE_NEWNET* = 0x40000000'i32
const CLONE_IO* = 0x80000000'i32
proc clone*(fn: pointer; child_stack: pointer; flags: cint; arg: pointer; ptid: ptr Pid; tls: pointer; ctid: ptr Pid): cint
proc pipe2*(a: array[0..1, cint], flags: cint): cint
#module $std/lists.nim
type DoublyLinkedNodeObj*[T] = object
    next*: DoublyLinkedNode[T]
    prev*: DoublyLinkedNode[T]
    value*: T
type DoublyLinkedNode*[T] = ref DoublyLinkedNodeObj[T]
type SinglyLinkedNodeObj*[T] = object
    next*: SinglyLinkedNode[T]
    value*: T
type SinglyLinkedNode*[T] = ref SinglyLinkedNodeObj[T]
type SinglyLinkedList*[T] = object
    head*: SinglyLinkedNode[T]
    tail*: SinglyLinkedNode[T]
type DoublyLinkedList*[T] = object
    head*: DoublyLinkedNode[T]
    tail*: DoublyLinkedNode[T]
type SinglyLinkedRing*[T] = object
    head*: SinglyLinkedNode[T]
    tail*: SinglyLinkedNode[T]
type DoublyLinkedRing*[T] = object
    head*: DoublyLinkedNode[T]
type SomeLinkedList*[T] = SinglyLinkedList[T] | DoublyLinkedList[T]
type SomeLinkedRing*[T] = SinglyLinkedRing[T] | DoublyLinkedRing[T]
type SomeLinkedCollection*[T] = SomeLinkedList[T] | SomeLinkedRing[T]
type SomeLinkedNode*[T] = SinglyLinkedNode[T] | DoublyLinkedNode[T]
proc initSinglyLinkedList*[T](): SinglyLinkedList[T]
proc initDoublyLinkedList*[T](): DoublyLinkedList[T]
proc initSinglyLinkedRing*[T](): SinglyLinkedRing[T]
proc initDoublyLinkedRing*[T](): DoublyLinkedRing[T]
proc newDoublyLinkedNode*[T](value: T): DoublyLinkedNode[T]
proc newSinglyLinkedNode*[T](value: T): SinglyLinkedNode[T]
iterator items*[T](L: SomeLinkedList[T]): T
iterator items*[T](L: SomeLinkedRing[T]): T
iterator mitems*[T](L: var SomeLinkedList[T]): var T
iterator mitems*[T](L: var SomeLinkedRing[T]): var T
iterator nodes*[T](L: SomeLinkedList[T]): SomeLinkedNode[T]
iterator nodes*[T](L: SomeLinkedRing[T]): SomeLinkedNode[T]
proc `$`*[T](L: SomeLinkedCollection[T]): string
proc find*[T](L: SomeLinkedCollection[T], value: T): SomeLinkedNode[T]
proc contains*[T](L: SomeLinkedCollection[T], value: T): bool
proc prepend*[T: SomeLinkedList](a: var T, b: T)
proc prependMoved*[T: SomeLinkedList](a, b: var T)
proc add*[T](L: var SinglyLinkedList[T], n: SinglyLinkedNode[T])
proc add*[T](L: var SinglyLinkedList[T], value: T)
proc prepend*[T](L: var SinglyLinkedList[T], n: SinglyLinkedNode[T])
proc prepend*[T](L: var SinglyLinkedList[T], value: T)
func copy*[T](a: SinglyLinkedList[T]): SinglyLinkedList[T]
proc addMoved*[T](a, b: var SinglyLinkedList[T])
proc add*[T](L: var DoublyLinkedList[T], n: DoublyLinkedNode[T])
proc add*[T](L: var DoublyLinkedList[T], value: T)
proc prepend*[T](L: var DoublyLinkedList[T], n: DoublyLinkedNode[T])
proc prepend*[T](L: var DoublyLinkedList[T], value: T)
func copy*[T](a: DoublyLinkedList[T]): DoublyLinkedList[T]
proc addMoved*[T](a, b: var DoublyLinkedList[T])
proc add*[T: SomeLinkedList](a: var T, b: T)
proc remove*[T](L: var SinglyLinkedList[T], n: SinglyLinkedNode[T]): bool
proc remove*[T](L: var DoublyLinkedList[T], n: DoublyLinkedNode[T])
proc add*[T](L: var SinglyLinkedRing[T], n: SinglyLinkedNode[T])
proc add*[T](L: var SinglyLinkedRing[T], value: T)
proc prepend*[T](L: var SinglyLinkedRing[T], n: SinglyLinkedNode[T])
proc prepend*[T](L: var SinglyLinkedRing[T], value: T)
proc add*[T](L: var DoublyLinkedRing[T], n: DoublyLinkedNode[T])
proc add*[T](L: var DoublyLinkedRing[T], value: T)
proc prepend*[T](L: var DoublyLinkedRing[T], n: DoublyLinkedNode[T])
proc prepend*[T](L: var DoublyLinkedRing[T], value: T)
proc remove*[T](L: var DoublyLinkedRing[T], n: DoublyLinkedNode[T])
proc append*[T](a: var(SinglyLinkedList[T] | SinglyLinkedRing[T]), b: SinglyLinkedList[T] | SinglyLinkedNode[T] | T)
proc append*[T](a: var(DoublyLinkedList[T] | DoublyLinkedRing[T]), b: DoublyLinkedList[T] | DoublyLinkedNode[T] | T)
proc appendMoved*[T: SomeLinkedList](a, b: var T)
func toSinglyLinkedList*[T](elems: openArray[T]): SinglyLinkedList[T]
func toSinglyLinkedRing*[T](elems: openArray[T]): SinglyLinkedRing[T]
func toDoublyLinkedList*[T](elems: openArray[T]): DoublyLinkedList[T]
func toDoublyLinkedRing*[T](elems: openArray[T]): DoublyLinkedRing[T]
#module $std/locks.nim
import std/private/syslocks
type Lock* = SysLock
type Cond* = SysCond
proc `$`*(lock: Lock): string
proc initLock*(lock: var Lock)
proc deinitLock*(lock: Lock)
proc tryAcquire*(lock: var Lock): bool
proc acquire*(lock: var Lock)
proc release*(lock: var Lock)
proc initCond*(cond: var Cond)
proc deinitCond*(cond: Cond)
proc wait*(cond: var Cond, lock: var Lock)
proc signal*(cond: var Cond)
proc broadcast*(cond: var Cond)
template withLock*(a: Lock, body: untyped)
#module $std/logging.nim
import std/syncio
type Level* = enum
    lvlAll, lvlDebug, lvlInfo, lvlNotice, lvlWarn, lvlError, lvlFatal, lvlNone
const LevelNames*: array[Level, string]
const defaultFmtStr* = "$levelname "
const verboseFmtStr* = "$levelid, [$datetime] -- $appname: "
type Logger* = ref object of RootObj
    levelThreshold*: Level
    fmtStr*: string
type ConsoleLogger* = ref object of Logger
    useStderr*: bool
    flushThreshold*: Level
type FileLogger* = ref object of Logger
    file*: File
    flushThreshold*: Level
type RollingFileLogger* = ref object of FileLogger
proc substituteLog*(frmt: string, level: Level, args: varargs[string,`$`]): string
method log*(logger: Logger, level: Level, args: varargs[string,`$`])
method log*(logger: ConsoleLogger, level: Level, args: varargs[string,`$`])
proc newConsoleLogger*(levelThreshold = lvlAll, fmtStr = defaultFmtStr, useStderr = false, flushThreshold = defaultFlushThreshold): ConsoleLogger
method log*(logger: FileLogger, level: Level, args: varargs[string,`$`])
proc defaultFilename*(): string
proc newFileLogger*(file: File, levelThreshold = lvlAll, fmtStr = defaultFmtStr, flushThreshold = defaultFlushThreshold): FileLogger
proc newFileLogger*(filename = defaultFilename(), mode: FileMode = fmAppend, levelThreshold = lvlAll, fmtStr = defaultFmtStr, bufSize: int = -1, flushThreshold = defaultFlushThreshold): FileLogger
proc newRollingFileLogger*(filename = defaultFilename(), mode: FileMode = fmReadWrite, levelThreshold = lvlAll, fmtStr = defaultFmtStr, maxLines: Positive = 1000, bufSize: int = -1, flushThreshold = defaultFlushThreshold): RollingFileLogger
method log*(logger: RollingFileLogger, level: Level, args: varargs[string,`$`])
template log*(level: Level, args: varargs[string,`$`])
template debug*(args: varargs[string,`$`])
template info*(args: varargs[string,`$`])
template notice*(args: varargs[string,`$`])
template warn*(args: varargs[string,`$`])
template error*(args: varargs[string,`$`])
template fatal*(args: varargs[string,`$`])
proc addHandler*(handler: Logger)
proc removeHandler*(handler: Logger)
proc getHandlers*(): seq[Logger]
proc setLogFilter*(lvl: Level)
proc getLogFilter*(): Level
#module $std/logic.nim
proc `->`*(a, b: bool): bool
proc `<->`*(a, b: bool): bool
proc forall*(args: varargs[untyped]): bool
proc exists*(args: varargs[untyped]): bool
proc old*[T](x: T): T
#module $std/macrocache.nim
type CacheSeq* = distinct string
type CacheTable* = distinct string
type CacheCounter* = distinct string
proc value*(c: CacheCounter): int
proc inc*(c: CacheCounter; by = 1)
proc add*(s: CacheSeq; value: NimNode)
proc incl*(s: CacheSeq; value: NimNode)
proc len*(s: CacheSeq): int
proc `[]`*(s: CacheSeq; i: int): NimNode
proc `[]`*(s: CacheSeq; i: BackwardsIndex): NimNode
iterator items*(s: CacheSeq): NimNode
proc `[]=`*(t: CacheTable; key: string, value: NimNode)
proc len*(t: CacheTable): int
proc `[]`*(t: CacheTable; key: string): NimNode
proc hasKey*(t: CacheTable; key: string): bool
proc contains*(t: CacheTable; key: string): bool
iterator pairs*(t: CacheTable): (string, NimNode)
#module $std/macros.nim
const nimrtl*: auto
type NimNodeKind* = enum
    nnkNone, nnkEmpty, nnkIdent, nnkSym, nnkType, nnkCharLit, nnkIntLit, nnkInt8Lit, nnkInt16Lit, nnkInt32Lit, nnkInt64Lit, nnkUIntLit, nnkUInt8Lit, nnkUInt16Lit, nnkUInt32Lit, nnkUInt64Lit, nnkFloatLit, nnkFloat32Lit, nnkFloat64Lit, nnkFloat128Lit, nnkStrLit, nnkRStrLit, nnkTripleStrLit, nnkNilLit, nnkComesFrom, nnkDotCall, nnkCommand, nnkCall, nnkCallStrLit, nnkInfix, nnkPrefix, nnkPostfix, nnkHiddenCallConv, nnkExprEqExpr, nnkExprColonExpr, nnkIdentDefs, nnkVarTuple, nnkPar, nnkObjConstr, nnkCurly, nnkCurlyExpr, nnkBracket, nnkBracketExpr, nnkPragmaExpr, nnkRange, nnkDotExpr, nnkCheckedFieldExpr, nnkDerefExpr, nnkIfExpr, nnkElifExpr, nnkElseExpr, nnkLambda, nnkDo, nnkAccQuoted, nnkTableConstr, nnkBind, nnkClosedSymChoice, nnkOpenSymChoice, nnkHiddenStdConv, nnkHiddenSubConv, nnkConv, nnkCast, nnkStaticExpr, nnkAddr, nnkHiddenAddr, nnkHiddenDeref, nnkObjDownConv, nnkObjUpConv, nnkChckRangeF, nnkChckRange64, nnkChckRange, nnkStringToCString, nnkCStringToString, nnkAsgn, nnkFastAsgn, nnkGenericParams, nnkFormalParams, nnkOfInherit, nnkImportAs, nnkProcDef, nnkMethodDef, nnkConverterDef, nnkMacroDef, nnkTemplateDef, nnkIteratorDef, nnkOfBranch, nnkElifBranch, nnkExceptBranch, nnkElse, nnkAsmStmt, nnkPragma, nnkPragmaBlock, nnkIfStmt, nnkWhenStmt, nnkForStmt, nnkParForStmt, nnkWhileStmt, nnkCaseStmt, nnkTypeSection, nnkVarSection, nnkLetSection, nnkConstSection, nnkConstDef, nnkTypeDef, nnkYieldStmt, nnkDefer, nnkTryStmt, nnkFinally, nnkRaiseStmt, nnkReturnStmt, nnkBreakStmt, nnkContinueStmt, nnkBlockStmt, nnkStaticStmt, nnkDiscardStmt, nnkStmtList, nnkImportStmt, nnkImportExceptStmt, nnkExportStmt, nnkExportExceptStmt, nnkFromStmt, nnkIncludeStmt, nnkBindStmt, nnkMixinStmt, nnkUsingStmt, nnkCommentStmt, nnkStmtListExpr, nnkBlockExpr, nnkStmtListType, nnkBlockType, nnkWith, nnkWithout, nnkTypeOfExpr, nnkObjectTy, nnkTupleTy, nnkTupleClassTy, nnkTypeClassTy, nnkStaticTy, nnkRecList, nnkRecCase, nnkRecWhen, nnkRefTy, nnkPtrTy, nnkVarTy, nnkConstTy, nnkOutTy, nnkDistinctTy, nnkProcTy, nnkIteratorTy, nnkSinkAsgn, nnkEnumTy, nnkEnumFieldDef, nnkArgList, nnkPattern, nnkHiddenTryStmt, nnkClosure, nnkGotoState, nnkState, nnkBreakState, nnkFuncDef, nnkTupleConstr, nnkError, nnkModuleRef, nnkReplayAction, nnkNilRodNode, nnkOpenSym
type NimNodeKinds* = set[NimNodeKind]
type NimTypeKind* = enum
    ntyNone, ntyBool, ntyChar, ntyEmpty, ntyAlias, ntyNil, ntyExpr, ntyStmt, ntyTypeDesc, ntyGenericInvocation, ntyGenericBody, ntyGenericInst, ntyGenericParam, ntyDistinct, ntyEnum, ntyOrdinal, ntyArray, ntyObject, ntyTuple, ntySet, ntyRange, ntyPtr, ntyRef, ntyVar, ntySequence, ntyProc, ntyPointer, ntyOpenArray, ntyString, ntyCString, ntyForward, ntyInt, ntyInt8, ntyInt16, ntyInt32, ntyInt64, ntyFloat, ntyFloat32, ntyFloat64, ntyFloat128, ntyUInt, ntyUInt8, ntyUInt16, ntyUInt32, ntyUInt64, ntyUnused0, ntyUnused1, ntyUnused2, ntyVarargs, ntyUncheckedArray, ntyError, ntyBuiltinTypeClass, ntyUserTypeClass, ntyUserTypeClassInst, ntyCompositeTypeClass, ntyInferred, ntyAnd, ntyOr, ntyNot, ntyAnything, ntyStatic, ntyFromExpr, ntyOptDeprecated, ntyVoid
type TNimTypeKinds* = set[NimTypeKind]
type NimSymKind* = enum
    nskUnknown, nskConditional, nskDynLib, nskParam, nskGenericParam, nskTemp, nskModule, nskType, nskVar, nskLet, nskConst, nskResult, nskProc, nskFunc, nskMethod, nskIterator, nskConverter, nskMacro, nskTemplate, nskField, nskEnumField, nskForVar, nskLabel, nskStub
type TNimSymKinds* = set[NimSymKind]
const nnkMutableTy* = nnkOutTy
const nnkSharedTy* = nnkSinkAsgn
type NimIdent* {.magic.} = object of RootObj
type NimSym* {.magic.} = ref NimSymObj
const nnkLiterals* = { nnkCharLit..nnkNilLit }
const nnkCallKinds*: auto
proc toNimIdent*(s: string): NimIdent
proc `==`*(a, b: NimIdent): bool
proc `==`*(a, b: NimNode): bool
proc `==`*(a, b: NimSym): bool
proc sameType*(a, b: NimNode): bool
proc len*(n: NimNode): int
proc `[]`*(n: NimNode, i: int): NimNode
proc `[]`*(n: NimNode, i: BackwardsIndex): NimNode
proc `[]`*[T, U: Ordinal](n: NimNode, x: HSlice[T, U]): seq[NimNode]
proc `[]=`*(n: NimNode, i: int, child: NimNode)
proc `[]=`*(n: NimNode, i: BackwardsIndex, child: NimNode)
template `or`*(x, y: NimNode): NimNode
proc add*(father, child: NimNode): NimNode
proc add*(father: NimNode, children: varargs[NimNode]): NimNode
proc del*(father: NimNode, idx = 0, n = 1)
proc kind*(n: NimNode): NimNodeKind
proc intVal*(n: NimNode): BiggestInt
proc floatVal*(n: NimNode): BiggestFloat
proc symKind*(symbol: NimNode): NimSymKind
proc getImpl*(symbol: NimNode): NimNode
proc strVal*(n: NimNode): string
proc ident*(n: NimNode): NimIdent
proc symbol*(n: NimNode): NimSym
proc getImpl*(s: NimSym): NimNode
proc `$`*(i: NimIdent): string
proc `$`*(s: NimSym): string
proc getImplTransformed*(symbol: NimNode): NimNode
proc owner*(sym: NimNode): NimNode
proc isInstantiationOf*(instanceProcSym, genProcSym: NimNode): bool
proc getType*(n: NimNode): NimNode
proc getType*(n: typedesc): NimNode
proc typeKind*(n: NimNode): NimTypeKind
proc getTypeInst*(n: NimNode): NimNode
proc getTypeInst*(n: typedesc): NimNode
proc getTypeImpl*(n: NimNode): NimNode
proc signatureHash*(n: NimNode): string
proc symBodyHash*(s: NimNode): string
proc getTypeImpl*(n: typedesc): NimNode
proc `intVal=`*(n: NimNode, val: BiggestInt)
proc `floatVal=`*(n: NimNode, val: BiggestFloat)
proc `symbol=`*(n: NimNode, val: NimSym)
proc `ident=`*(n: NimNode, val: NimIdent)
proc `strVal=`*(n: NimNode, val: string)
proc newNimNode*(kind: NimNodeKind, lineInfoFrom: NimNode = nil): NimNode
proc copyNimNode*(n: NimNode): NimNode
proc copyNimTree*(n: NimNode): NimNode
proc error*(msg: string, n: NimNode = nil)
proc warning*(msg: string, n: NimNode = nil)
proc hint*(msg: string, n: NimNode = nil)
proc newStrLitNode*(s: string): NimNode
proc newCommentStmtNode*(s: string): NimNode
proc newIntLitNode*(i: BiggestInt): NimNode
proc newFloatLitNode*(f: BiggestFloat): NimNode
proc newIdentNode*(i: NimIdent): NimNode
proc newIdentNode*(i: string): NimNode
proc ident*(name: string): NimNode
type BindSymRule* = enum
    brClosed, brOpen, brForceOpen
proc bindSym*(ident: string | NimNode, rule: BindSymRule = brClosed): NimNode
proc genSym*(kind: NimSymKind = nskLet; ident = ""): NimNode
proc callsite*(): NimNode
proc toStrLit*(n: NimNode): NimNode
type LineInfo* = object
    filename*: string
    line*, column*: int
proc `$`*(arg: LineInfo): string
proc copyLineInfo*(arg: NimNode, info: NimNode)
proc setLineInfo*(arg: NimNode, file: string, line: int, column: int)
proc setLineInfo*(arg: NimNode, lineInfo: LineInfo)
proc lineInfoObj*(n: NimNode): LineInfo
proc lineInfo*(arg: NimNode): string
proc internalErrorFlag*(): string
proc parseExpr*(s: string; filename: string = ""): NimNode
proc parseStmt*(s: string; filename: string = ""): NimNode
proc getAst*(macroOrTemplate: untyped): NimNode
proc quote*(bl: typed, op = "``"): NimNode
proc expectKind*(n: NimNode, k: NimNodeKind)
proc expectMinLen*(n: NimNode, min: int)
proc expectLen*(n: NimNode, len: int)
proc expectLen*(n: NimNode, min, max: int)
proc newTree*(kind: NimNodeKind, children: varargs[NimNode]): NimNode
proc newCall*(theProc: NimNode, args: varargs[NimNode]): NimNode
proc newCall*(theProc: NimIdent, args: varargs[NimNode]): NimNode
proc newCall*(theProc: string, args: varargs[NimNode]): NimNode
proc newLit*(c: char): NimNode
proc newLit*(i: int): NimNode
proc newLit*(i: int8): NimNode
proc newLit*(i: int16): NimNode
proc newLit*(i: int32): NimNode
proc newLit*(i: int64): NimNode
proc newLit*(i: uint): NimNode
proc newLit*(i: uint8): NimNode
proc newLit*(i: uint16): NimNode
proc newLit*(i: uint32): NimNode
proc newLit*(i: uint64): NimNode
proc newLit*(b: bool): NimNode
proc newLit*(s: string): NimNode
proc newLit*(f: float): NimNode
proc newLit*(f: float32): NimNode
proc newLit*(f: float64): NimNode
proc newLit*(f: float128): NimNode
proc newLit*(arg: enum): NimNode
proc newLit*[N, T](arg: array[N, T]): NimNode
proc newLit*[T](arg: seq[T]): NimNode
proc newLit*[T](s: set[T]): NimNode
proc newLit*[T: tuple](arg: T): NimNode
proc newLit*(arg: object): NimNode
proc newLit*(arg: ref object): NimNode
proc nestList*(op: NimNode; pack: NimNode): NimNode
proc nestList*(op: NimNode; pack: NimNode; init: NimNode): NimNode
proc eqIdent*(a: string; b: string): bool
proc eqIdent*(a: NimNode; b: string): bool
proc eqIdent*(a: string; b: NimNode): bool
proc eqIdent*(a: NimNode; b: NimNode): bool
proc treeRepr*(n: NimNode): string
proc lispRepr*(n: NimNode; indented = false): string
proc astGenRepr*(n: NimNode): string
macro dumpTree*(s: untyped): untyped
macro dumpLisp*(s: untyped): untyped
macro dumpAstGen*(s: untyped): untyped
proc newEmptyNode*(): NimNode
proc newStmtList*(stmts: varargs[NimNode]): NimNode
proc newPar*(exprs: NimNode): NimNode
proc newPar*(exprs: varargs[NimNode]): NimNode
proc newBlockStmt*(label, body: NimNode): NimNode
proc newBlockStmt*(body: NimNode): NimNode
proc newVarStmt*(name, value: NimNode): NimNode
proc newLetStmt*(name, value: NimNode): NimNode
proc newConstStmt*(name, value: NimNode): NimNode
proc newAssignment*(lhs, rhs: NimNode): NimNode
proc newDotExpr*(a, b: NimNode): NimNode
proc newColonExpr*(a, b: NimNode): NimNode
proc newIdentDefs*(name, kind: NimNode; default = newEmptyNode()): NimNode
proc newNilLit*(): NimNode
proc last*(node: NimNode): NimNode
const RoutineNodes*: auto
const AtomicNodes* = { nnkNone..nnkNilLit }
const CallNodes* = nnkCallKinds
proc expectKind*(n: NimNode; k: set[NimNodeKind])
proc newProc*(name = newEmptyNode(); params: openArray[NimNode] =[newEmptyNode()]; body: NimNode = newStmtList(); procType = nnkProcDef; pragmas: NimNode = newEmptyNode()): NimNode
proc newIfStmt*(branches: varargs[tuple[cond, body: NimNode]]): NimNode
proc newEnum*(name: NimNode, fields: openArray[NimNode], public, pure: bool): NimNode
proc copyChildrenTo*(src, dest: NimNode)
proc name*(someProc: NimNode): NimNode
proc `name=`*(someProc: NimNode; val: NimNode)
proc params*(someProc: NimNode): NimNode
proc `params=`*(someProc: NimNode; params: NimNode)
proc pragma*(someProc: NimNode): NimNode
proc `pragma=`*(someProc: NimNode; val: NimNode)
proc addPragma*(someProc, pragma: NimNode)
proc body*(someProc: NimNode): NimNode
proc `body=`*(someProc: NimNode, val: NimNode)
proc basename*(a: NimNode): NimNode
proc `$`*(node: NimNode): string
iterator items*(n: NimNode): NimNode
iterator pairs*(n: NimNode): (int, NimNode)
iterator children*(n: NimNode): NimNode
template findChild*(n: NimNode; cond: untyped): NimNode
proc insert*(a: NimNode; pos: int; b: NimNode)
proc `basename=`*(a: NimNode; val: string)
proc postfix*(node: NimNode; op: string): NimNode
proc prefix*(node: NimNode; op: string): NimNode
proc infix*(a: NimNode; op: string; b: NimNode): NimNode
proc unpackPostfix*(node: NimNode): tuple[node: NimNode; op: string]
proc unpackPrefix*(node: NimNode): tuple[node: NimNode; op: string]
proc unpackInfix*(node: NimNode): tuple[left: NimNode; op: string; right: NimNode]
proc copy*(node: NimNode): NimNode
proc expectIdent*(n: NimNode, name: string)
proc hasArgOfName*(params: NimNode; name: string): bool
proc addIdentIfAbsent*(dest: NimNode, ident: string)
proc boolVal*(n: NimNode): bool
proc nodeID*(n: NimNode): int
macro expandMacros*(body: typed): untyped
macro hasCustomPragma*(n: typed, cp: typed): untyped
macro getCustomPragmaVal*(n: typed, cp: typed): untyped
macro unpackVarargs*(callee: untyped; args: varargs[untyped]): untyped
proc getProjectPath*(): string
proc getSize*(arg: NimNode): int
proc getAlign*(arg: NimNode): int
proc getOffset*(arg: NimNode): int
proc isExported*(n: NimNode): bool
proc extractDocCommentsAndRunnables*(n: NimNode): NimNode
type NimSymObj = object
#module $std/marshal.nim
import std/streams
proc load*[T](s: Stream, data: var T)
proc store*[T](s: Stream, data: sink T)
proc `$$`*[T](x: sink T): string
proc to*[T](data: string): T
#module $std/math.nim
func divmod*[T: SomeInteger](x, y: T): (T, T)
func binom*(n, k: int): int
func fac*(n: int): int
const PI* = 3.1415926535897932384626433
const TAU* = 2.0* PI
const E* = 2.71828182845904523536028747
const MaxFloat64Precision* = 16
const MaxFloat32Precision* = 8
const MaxFloatPrecision* = MaxFloat64Precision
const MinFloatNormal* = 2.225073858507201e-308
type FloatClass* = enum
    fcNormal, fcSubnormal, fcZero, fcNegZero, fcNan, fcInf, fcNegInf
func isNaN*(x: SomeFloat): bool
proc signbit*(x: SomeFloat): bool
func copySign*[T: SomeFloat](x, y: T): T
func classify*(x: float): FloatClass
func almostEqual*[T: SomeFloat](x, y: T; unitsInLastPlace: Natural = 4): bool
func isPowerOfTwo*(x: int): bool
func nextPowerOfTwo*(x: int): int
func sqrt*(x: float32): float32
func sqrt*(x: float64): float64
func cbrt*(x: float32): float32
func cbrt*(x: float64): float64
func ln*(x: float32): float32
func ln*(x: float64): float64
func log*[T: SomeFloat](x, base: T): T
func log10*(x: float32): float32
func log10*(x: float64): float64
func exp*(x: float32): float32
func exp*(x: float64): float64
func sin*(x: float32): float32
func sin*(x: float64): float64
func cos*(x: float32): float32
func cos*(x: float64): float64
func tan*(x: float32): float32
func tan*(x: float64): float64
func sinh*(x: float32): float32
func sinh*(x: float64): float64
func cosh*(x: float32): float32
func cosh*(x: float64): float64
func tanh*(x: float32): float32
func tanh*(x: float64): float64
func arcsin*(x: float32): float32
func arcsin*(x: float64): float64
func arccos*(x: float32): float32
func arccos*(x: float64): float64
func arctan*(x: float32): float32
func arctan*(x: float64): float64
func arctan2*(y, x: float32): float32
func arctan2*(y, x: float64): float64
func arcsinh*(x: float32): float32
func arcsinh*(x: float64): float64
func arccosh*(x: float32): float32
func arccosh*(x: float64): float64
func arctanh*(x: float32): float32
func arctanh*(x: float64): float64
func log2*(x: float32): float32
func log2*(x: float64): float64
func sin*[T: float32 | float64](x: T): T
func cos*[T: float32 | float64](x: T): T
func tan*[T: float32 | float64](x: T): T
func sinh*[T: float32 | float64](x: T): T
func cosh*[T: float32 | float64](x: T): T
func tanh*[T: float32 | float64](x: T): T
func arcsin*[T: float32 | float64](x: T): T
func arccos*[T: float32 | float64](x: T): T
func arctan*[T: float32 | float64](x: T): T
func arctan2*[T: float32 | float64](y, x: T): T
func arcsinh*[T: float32 | float64](x: T): T
func arccosh*[T: float32 | float64](x: T): T
func arctanh*[T: float32 | float64](x: T): T
func cot*[T: float32 | float64](x: T): T
func sec*[T: float32 | float64](x: T): T
func csc*[T: float32 | float64](x: T): T
func coth*[T: float32 | float64](x: T): T
func sech*[T: float32 | float64](x: T): T
func csch*[T: float32 | float64](x: T): T
func arccot*[T: float32 | float64](x: T): T
func arcsec*[T: float32 | float64](x: T): T
func arccsc*[T: float32 | float64](x: T): T
func arccoth*[T: float32 | float64](x: T): T
func arcsech*[T: float32 | float64](x: T): T
func arccsch*[T: float32 | float64](x: T): T
func hypot*(x, y: float32): float32
func hypot*(x, y: float64): float64
func pow*(x, y: float32): float32
func pow*(x, y: float64): float64
func erf*(x: float32): float32
func erf*(x: float64): float64
func erfc*(x: float32): float32
func erfc*(x: float64): float64
func gamma*(x: float32): float32
func gamma*(x: float64): float64
func lgamma*(x: float32): float32
func lgamma*(x: float64): float64
func floor*(x: float32): float32
func floor*(x: float64): float64
func ceil*(x: float32): float32
func ceil*(x: float64): float64
func trunc*(x: float64): float64
func trunc*(x: float32): float32
func round*[T: float32 | float64](x: T): T
func round*(x: float32): float32
func round*(x: float64): float64
func `mod`*(x, y: float32): float32
func `mod`*(x, y: float64): float64
func round*(x: float): float
func round*[T: float64 | float32](x: T): T
func divmod*[T: SomeInteger](num, denom: T): (T, T)
func round*[T: float32 | float64](x: T, places: int): T
func floorDiv*[T: SomeInteger](x, y: T): T
func floorMod*[T: SomeNumber](x, y: T): T
func euclDiv*[T: SomeInteger](x, y: T): T
func euclMod*[T: SomeNumber](x, y: T): T
func ceilDiv*[T: SomeInteger](x, y: T): T
func frexp*[T: float32 | float64](x: T): tuple[frac: T, exp: int]
func frexp*[T: float32 | float64](x: T, exponent: var int): T
func splitDecimal*[T: float32 | float64](x: T): tuple[intpart: T, floatpart: T]
func degToRad*[T: float32 | float64](d: T): T
func radToDeg*[T: float32 | float64](d: T): T
func sgn*[T: SomeNumber](x: T): int
func sum*[T](x: openArray[T]): T
func prod*[T](x: openArray[T]): T
func cumprod*[T](x: var openArray[T])
func cumproded*[T](x: openArray[T]): seq[T]
func cumsummed*[T](x: openArray[T]): seq[T]
func cumsum*[T](x: var openArray[T])
func `^`*[T: SomeNumber](x: T, y: Natural): T
func `^`*[T: SomeNumber, U: SomeFloat](x: T, y: U): float
func gcd*[T](x, y: T): T
func gcd*(x, y: SomeInteger): SomeInteger
func gcd*[T](x: openArray[T]): T
func lcm*[T](x, y: T): T
func clamp*[T](val: T, bounds: Slice[T]): T
func lcm*[T](x: openArray[T]): T
#module $std/md5.nim
type MD5Digest* = array[0..15, uint8]
type MD5Context* = object
proc md5Init*(c: var MD5Context)
proc md5Update*(c: var MD5Context, input: openArray[uint8])
proc md5Final*(c: var MD5Context, digest: var MD5Digest)
proc md5Update*(c: var MD5Context, input: cstring, len: int)
proc toMD5*(s: string): MD5Digest
proc `$`*(d: MD5Digest): string
proc getMD5*(s: string): string
proc `==`*(D1, D2: MD5Digest): bool
#module $std/memfiles.nim
import std/streams
import std/syncio
type MemFile* = object
    mem*: pointer
    size*: int
    fHandle*: Handle
    mapHandle*: Handle
    wasOpened*: bool
    handle*: cint
proc mapMem*(m: var MemFile, mode: FileMode = fmRead, mappedSize = -1, offset = 0, mapFlags = cint(-1)): pointer
proc unmapMem*(f: var MemFile, p: pointer, size: int)
proc open*(filename: string, mode: FileMode = fmRead, mappedSize = -1, offset = 0, newFileSize = -1, allowRemap = false, mapFlags = cint(-1)): MemFile
proc flush*(f: var MemFile; attempts: Natural = 3)
proc resize*(f: var MemFile, newFileSize: int)
proc close*(f: var MemFile)
type MemSlice* = object
    data*: pointer
    size*: int
proc `==`*(x, y: MemSlice): bool
proc `$`*(ms: MemSlice): string
iterator memSlices*(mfile: MemFile, delim = '\l', eat = '\r'): MemSlice
iterator lines*(mfile: MemFile, buf: var string, delim = '\l', eat = '\r'): string
iterator lines*(mfile: MemFile, delim = '\l', eat = '\r'): string
type MemMapFileStream* = ref MemMapFileStreamObj
type MemMapFileStreamObj* = object of Stream
proc newMemMapFileStream*(filename: string, mode: FileMode = fmRead, fileSize: int = -1): MemMapFileStream
#module $std/mimetypes.nim
type MimeDB* = object
const mimes*: auto
func newMimetypes*(): MimeDB
func getMimetype*(mimedb: MimeDB, ext: string, default = "text/plain"): string
func getExt*(mimedb: MimeDB, mimetype: string, default = "txt"): string
func register*(mimedb: var MimeDB, ext: string, mimetype: string)
#module $std/monotimes.nim
import std/times
type MonoTime* = object
proc getMonoTime*(): MonoTime
proc ticks*(t: MonoTime): int64
proc `$`*(t: MonoTime): string
proc `-`*(a, b: MonoTime): Duration
proc `+`*(a: MonoTime, b: Duration): MonoTime
proc `-`*(a: MonoTime, b: Duration): MonoTime
proc `<`*(a, b: MonoTime): bool
proc `<=`*(a, b: MonoTime): bool
proc `==`*(a, b: MonoTime): bool
proc high*(typ: typedesc[MonoTime]): MonoTime
proc low*(typ: typedesc[MonoTime]): MonoTime
#module $std/nativesockets.nim
import std/options
export WSAEWOULDBLOCK, WSAECONNRESET, WSAECONNABORTED, WSAENETRESET, WSANOTINITIALISED, WSAENOTSOCK, WSAEINPROGRESS, WSAEINTR, WSAEDISCON, ERROR_NETNAME_DELETED
import std/posix
export fcntl, F_GETFL, O_NONBLOCK, F_SETFL, EAGAIN, EWOULDBLOCK, MSG_NOSIGNAL, EINTR, EINPROGRESS, ECONNRESET, EPIPE, ENETRESET, EBADF
export Sockaddr_storage, Sockaddr_un, Sockaddr_un_path_length
export SocketHandle, Sockaddr_in, Addrinfo, INADDR_ANY, SockAddr, SockLen, Sockaddr_in6, Sockaddr_storage, recv,`==`, connect, send, accept, recvfrom, sendto, freeAddrInfo
export inet_ntoa
export SO_ERROR, SOL_SOCKET, SOMAXCONN, SO_ACCEPTCONN, SO_BROADCAST, SO_DEBUG, SO_DONTROUTE, SO_KEEPALIVE, SO_OOBINLINE, SO_REUSEADDR, SO_REUSEPORT, MSG_PEEK
export SO_NOSIGPIPE
type Port* = distinct uint16
type Domain* = enum
    AF_UNSPEC, AF_UNIX, AF_INET, AF_INET6
type SockType* = enum
    SOCK_STREAM, SOCK_DGRAM, SOCK_RAW, SOCK_SEQPACKET
type Protocol* = enum
    IPPROTO_TCP, IPPROTO_UDP, IPPROTO_IP, IPPROTO_IPV6, IPPROTO_RAW, IPPROTO_ICMP, IPPROTO_ICMPV6
type Servent* = object
    name*: string
    aliases*: seq[string]
    port*: Port
    proto*: string
type Hostent* = object
    name*: string
    aliases*: seq[string]
    addrtype*: Domain
    length*: int
    addrList*: seq[string]
const IPPROTO_NONE* = IPPROTO_IP
let osInvalidSocket* = winlean.INVALID_SOCKET
const IOCPARM_MASK* = 127
const IOC_IN* = int(-2147483648)
const FIONBIO*: auto
proc ioctlsocket*(s: SocketHandle, cmd: clong, argptr: ptr clong): cint
let osInvalidSocket* = posix.INVALID_SOCKET
proc `==`*(a, b: Port): bool
proc `$`*(p: Port): string
proc toInt*(domain: Domain): cint
proc toInt*(typ: SockType): cint
proc toInt*(p: Protocol): cint
proc toKnownDomain*(family: cint): Option[Domain]
proc toSockType*(protocol: Protocol): SockType
proc getProtoByName*(name: string): int
proc close*(socket: SocketHandle)
proc setInheritable*(s: SocketHandle, inheritable: bool): bool
proc createNativeSocket*(domain: cint, sockType: cint, protocol: cint, inheritable: bool = defined(nimInheritHandles)): SocketHandle
proc createNativeSocket*(domain: Domain = AF_INET, sockType: SockType = SOCK_STREAM, protocol: Protocol = IPPROTO_TCP, inheritable: bool = defined(nimInheritHandles)): SocketHandle
proc bindAddr*(socket: SocketHandle, name: ptr SockAddr, namelen: SockLen): cint
proc listen*(socket: SocketHandle, backlog = SOMAXCONN): cint
proc getAddrInfo*(address: string, port: Port, hints: AddrInfo): ptr AddrInfo
proc getAddrInfo*(address: string, port: Port, domain: Domain = AF_INET, sockType: SockType = SOCK_STREAM, protocol: Protocol = IPPROTO_TCP): ptr AddrInfo
proc ntohl*(x: uint32): uint32
proc ntohs*(x: uint16): uint16
template htonl*(x: uint32): untyped
template htons*(x: uint16): untyped
proc getSockDomain*(socket: SocketHandle): Domain
proc getServByName*(name, proto: string): Servent
proc getServByPort*(port: Port, proto: string): Servent
proc getHostByAddr*(ip: string): Hostent
proc getHostByName*(name: string): Hostent
proc getHostname*(): string
proc getAddrString*(sockAddr: ptr SockAddr): string
proc getAddrString*(sockAddr: ptr SockAddr, strAddress: var string)
proc makeUnixAddr*(path: string): Sockaddr_un
proc getSockName*(socket: SocketHandle): Port
proc getLocalAddr*(socket: SocketHandle, domain: Domain): (string, Port)
proc getPeerAddr*(socket: SocketHandle, domain: Domain): (string, Port)
proc getSockOptInt*(socket: SocketHandle, level, optname: int): int
proc setSockOptInt*(socket: SocketHandle, level, optname, optval: int)
proc setBlocking*(s: SocketHandle, blocking: bool)
proc selectRead*(readfds: var seq[SocketHandle], timeout = 500): int
proc selectWrite*(writefds: var seq[SocketHandle], timeout = 500): int
proc accept*(fd: SocketHandle, inheritable = defined(nimInheritHandles)): (SocketHandle, string)
#module $std/net.nim
import std/nativesockets
import std/os
export nativesockets.Port, nativesockets.`$`, nativesockets.`==`
export Domain, SockType, Protocol, IPPROTO_NONE
type Certificate* = string
type SslError* = object of CatchableError
type SslCVerifyMode* = enum
    CVerifyNone, CVerifyPeer, CVerifyPeerUseEnvVars
type SslProtVersion* = enum
    protSSLv2, protSSLv3, protTLSv1, protSSLv23
type SslContext* = ref object
    context*: SslCtx
type SslAcceptResult* = enum
    AcceptNoClient, AcceptNoHandshake, AcceptSuccess
type SslHandshakeType* = enum
    handshakeAsClient, handshakeAsServer
type SslClientGetPskFunc* = proc(hint: string): tuple[identity: string, psk: string]
type SslServerGetPskFunc* = proc(identity: string): string
const BufferSize*: int
const MaxLineLength* = 1_000_000
type SocketImpl* = object
type Socket* = ref SocketImpl
type SOBool* = enum
    OptAcceptConn, OptBroadcast, OptDebug, OptDontRoute, OptKeepAlive, OptOOBInline, OptReuseAddr, OptReusePort, OptNoDelay
type ReadLineResult* = enum
    ReadFullLine, ReadPartialLine, ReadDisconnected, ReadNone
type TimeoutError* = object of CatchableError
type SocketFlag* {.pure.} = enum
    Peek, SafeDisconn
type IpAddressFamily* {.pure.} = enum
    IPv6, IPv4
type IpAddress* = object
    family*: IpAddressFamily
    address_v6*: array[0..15, uint8]
    address_v4*: array[0..3, uint8]
from std / posix import TPollfd, POLLIN, POLLPRI, POLLOUT, POLLWRBAND, Tnfds
proc socketError*(socket: Socket, err: int = -1, async = false, lastError =(-1).OSErrorCode, flags: set[SocketFlag] = { })
proc isDisconnectionError*(flags: set[SocketFlag], lastError: OSErrorCode): bool
proc toOSFlags*(socketFlags: set[SocketFlag]): cint
proc newSocket*(fd: SocketHandle, domain: Domain = AF_INET, sockType: SockType = SOCK_STREAM, protocol: Protocol = IPPROTO_TCP, buffered = true): owned(Socket)
proc newSocket*(domain, sockType, protocol: cint, buffered = true, inheritable = defined(nimInheritHandles)): owned(Socket)
proc newSocket*(domain: Domain = AF_INET, sockType: SockType = SOCK_STREAM, protocol: Protocol = IPPROTO_TCP, buffered = true, inheritable = defined(nimInheritHandles)): owned(Socket)
proc parseIpAddress*(addressStr: string): IpAddress
proc isIpAddress*(addressStr: string): bool
proc toSockAddr*(address: IpAddress, port: Port, sa: var Sockaddr_storage, sl: var SockLen)
proc fromSockAddr*(sa: Sockaddr_storage | SockAddr | Sockaddr_in | Sockaddr_in6, sl: SockLen, address: var IpAddress, port: var Port)
proc sslHandle*(self: Socket): SslPtr
proc raiseSSLError*(s = "")
proc getExtraData*(ctx: SslContext, index: int): RootRef
proc setExtraData*(ctx: SslContext, index: int, data: RootRef)
proc newContext*(protVersion = protSSLv23, verifyMode = CVerifyPeer, certFile = "", keyFile = "", cipherList = CiphersIntermediate, caDir = "", caFile = "", ciphersuites = CiphersModern): SslContext
proc destroyContext*(ctx: SslContext)
proc `pskIdentityHint=`*(ctx: SslContext, hint: string)
proc clientGetPskFunc*(ctx: SslContext): SslClientGetPskFunc
proc `clientGetPskFunc=`*(ctx: SslContext, fun: SslClientGetPskFunc)
proc serverGetPskFunc*(ctx: SslContext): SslServerGetPskFunc
proc `serverGetPskFunc=`*(ctx: SslContext, fun: SslServerGetPskFunc)
proc getPskIdentity*(socket: Socket): string
proc wrapSocket*(ctx: SslContext, socket: Socket)
proc wrapConnectedSocket*(ctx: SslContext, socket: Socket, handshake: SslHandshakeType, hostname: string = "")
proc getPeerCertificates*(sslHandle: SslPtr): seq[Certificate]
proc getPeerCertificates*(socket: Socket): seq[Certificate]
proc `sessionIdContext=`*(ctx: SslContext, sidCtx: string)
proc getSocketError*(socket: Socket): OSErrorCode
proc listen*(socket: Socket, backlog = SOMAXCONN)
proc bindAddr*(socket: Socket, port = Port(0), address = "")
proc acceptAddr*(server: Socket, client: var owned(Socket), address: var string, flags = { SocketFlag.SafeDisconn }, inheritable = defined(nimInheritHandles))
proc acceptAddrSSL*(server: Socket, client: var Socket, address: var string): SSL_acceptResult
proc accept*(server: Socket, client: var owned(Socket), flags = { SocketFlag.SafeDisconn }, inheritable = defined(nimInheritHandles))
from std / posix import Sigset, sigwait, sigismember, sigemptyset, sigaddset, sigprocmask, pthread_sigmask, SIGPIPE, SIG_BLOCK, SIG_UNBLOCK
proc close*(socket: Socket, flags = { SocketFlag.SafeDisconn })
from std / posix import TCP_NODELAY
proc toCInt*(opt: SOBool): cint
proc getSockOpt*(socket: Socket, opt: SOBool, level = SOL_SOCKET): bool
proc getLocalAddr*(socket: Socket): (string, Port)
proc getPeerAddr*(socket: Socket): (string, Port)
proc setSockOpt*(socket: Socket, opt: SOBool, value: bool, level = SOL_SOCKET)
proc connectUnix*(socket: Socket, path: string)
proc bindUnix*(socket: Socket, path: string)
proc gotHandshake*(socket: Socket): bool
proc hasDataBuffered*(s: Socket): bool
proc recv*(socket: Socket, data: pointer, size: int): int
proc recv*(socket: Socket, data: pointer, size: int, timeout: int): int
proc recv*(socket: Socket, data: var string, size: int, timeout = -1, flags = { SocketFlag.SafeDisconn }): int
proc recv*(socket: Socket, size: int, timeout = -1, flags = { SocketFlag.SafeDisconn }): string
proc readLine*(socket: Socket, line: var string, timeout = -1, flags = { SocketFlag.SafeDisconn }, maxLength = MaxLineLength)
proc recvLine*(socket: Socket, timeout = -1, flags = { SocketFlag.SafeDisconn }, maxLength = MaxLineLength): string
proc recvFrom*[T: string | IpAddress](socket: Socket, data: var string, length: int, address: var T, port: var Port, flags = 0'i32): int
proc skip*(socket: Socket, size: int, timeout = -1)
proc send*(socket: Socket, data: pointer, size: int): int
proc send*(socket: Socket, data: string, flags = { SocketFlag.SafeDisconn }, maxRetries = 100)
template `&=`*(socket: Socket; data: typed)
proc trySend*(socket: Socket, data: string): bool
proc sendTo*(socket: Socket, address: string, port: Port, data: pointer, size: int, af: Domain = AF_INET, flags = 0'i32)
proc sendTo*(socket: Socket, address: string, port: Port, data: string)
proc sendTo*(socket: Socket, address: IpAddress, port: Port, data: string, flags = 0'i32): int
proc isSsl*(socket: Socket): bool
proc getFd*(socket: Socket): SocketHandle
proc getDomain*(socket: Socket): Domain
proc getType*(socket: Socket): SockType
proc getProtocol*(socket: Socket): Protocol
proc IPv4_any*(): IpAddress
proc IPv4_loopback*(): IpAddress
proc IPv4_broadcast*(): IpAddress
proc IPv6_any*(): IpAddress
proc IPv6_loopback*(): IpAddress
proc `==`*(lhs, rhs: IpAddress): bool
proc `$`*(address: IpAddress): string
proc dial*(address: string, port: Port, protocol = IPPROTO_TCP, buffered = true): owned(Socket)
proc connect*(socket: Socket, address: string, port = Port(0))
proc connect*(socket: Socket, address: string, port = Port(0), timeout: int)
proc getPrimaryIPAddr*(dest = parseIpAddress("8.8.8.8")): IpAddress
#module $std/nimprof.nim
proc `[]`*(st: StackTrace, i: int): cstring
proc setSamplingFrequency*(intervalInUs: int)
proc disableProfiling*()
proc enableProfiling*()
type StackTrace = object
#module $std/nre.nim
import std/tables
import std/options
export options
type RegexDesc* = object
    pattern*: string
type Regex* = ref RegexDesc
type RegexMatch* = object
    pattern*: Regex
    str*: string
type Captures* = distinct RegexMatch
type CaptureBounds* = distinct RegexMatch
type RegexError* = ref object of CatchableError
type RegexInternalError* = ref object of RegexError
type InvalidUnicodeError* = ref object of RegexError
    pos*: int
type SyntaxError* = ref object of RegexError
    pos*: int
    pattern*: string
type StudyError* = ref object of RegexError
proc captureCount*(pattern: Regex): int
proc captureNameId*(pattern: Regex): Table[string, int]
func captureBounds*(pattern: RegexMatch): CaptureBounds
func captures*(pattern: RegexMatch): Captures
func contains*(pattern: CaptureBounds, i: int): bool
func contains*(pattern: Captures, i: int): bool
func `[]`*(pattern: CaptureBounds, i: int): HSlice[int, int]
func `[]`*(pattern: Captures, i: int): string
func match*(pattern: RegexMatch): string
func matchBounds*(pattern: RegexMatch): HSlice[int, int]
func contains*(pattern: CaptureBounds, name: string): bool
func contains*(pattern: Captures, name: string): bool
func `[]`*(pattern: CaptureBounds, name: string): HSlice[int, int]
func `[]`*(pattern: Captures, name: string): string
func toTable*(pattern: Captures): Table[string, string]
func toTable*(pattern: CaptureBounds): Table[string, HSlice[int, int]]
iterator items*(pattern: CaptureBounds, default = none(HSlice[int, int])): Option[HSlice[int, int]]
iterator items*(pattern: Captures, default: Option[string] = none(string)): Option[string]
proc toSeq*(pattern: CaptureBounds, default = none(HSlice[int, int])): seq[Option[HSlice[int, int]]]
proc toSeq*(pattern: Captures, default: Option[string] = none(string)): seq[Option[string]]
proc `$`*(pattern: RegexMatch): string
proc `==`*(a, b: Regex): bool
proc `==`*(a, b: RegexMatch): bool
proc re*(pattern: string): Regex
proc match*(str: string, pattern: Regex, start = 0, endpos = int.high): Option[RegexMatch]
iterator findIter*(str: string, pattern: Regex, start = 0, endpos = int.high): RegexMatch
proc find*(str: string, pattern: Regex, start = 0, endpos = int.high): Option[RegexMatch]
proc findAll*(str: string, pattern: Regex, start = 0, endpos = int.high): seq[string]
proc contains*(str: string, pattern: Regex, start = 0, endpos = int.high): bool
proc split*(str: string, pattern: Regex, maxSplit = -1, start = 0): seq[string]
proc replace*(str: string, pattern: Regex, subproc: proc(match: RegexMatch): string): string
proc replace*(str: string, pattern: Regex, subproc: proc(match: string): string): string
proc replace*(str: string, pattern: Regex, sub: string): string
proc escapeRe*(str: string): string
#module $std/nre2.nim
import std/options
import std/tables
export options
export regex.RegexFlags, regex.RegexError
type Regex* = regex.Regex2
type RegexMatch* = object
    str*: string
type Captures* = distinct RegexMatch
type CaptureBounds* = distinct RegexMatch
func captureCount*(pattern: Regex): int
func captureNameId*(pattern: Regex): Table[string, int]
func captureBounds*(match: RegexMatch): CaptureBounds
func captures*(match: RegexMatch): Captures
func contains*(match: Captures or CaptureBounds, i: int): bool
func len*(match: Captures or CaptureBounds): int
func `[]`*(match: CaptureBounds; i: int): HSlice[int, int]
func `[]`*(match: CaptureBounds; name: string): HSlice[int, int]
func `[]`*(match: Captures; i: int): string
func `[]`*(match: Captures, name: string): string
func match*(match: RegexMatch): string
func matchBounds*(match: RegexMatch): HSlice[int, int]
func contains*(match: CaptureBounds or Captures, name: string): bool
func toTable*(match: Captures): Table[string, string]
func toTable*(match: CaptureBounds): Table[string, HSlice[int, int]]
iterator items*(match: CaptureBounds; default = none(HSlice[int, int])): Option[HSlice[int, int]]
iterator items*(match: Captures; default = none(string)): Option[string]
func toSeq*(match: CaptureBounds; default = none(HSlice[int, int])): seq[Option[HSlice[int, int]]]
func toSeq*(match: Captures; default: Option[string] = none(string)): seq[Option[string]]
func `$`*(match: RegexMatch): string
func re*(pattern: static string; flags: static RegexFlags = { }): static[Regex2]
func re*(pattern: string; flags: RegexFlags = { }): Regex
func match*(str: string, pattern: Regex, start = 0, endpos = int.high): Option[RegexMatch]
iterator findIter*(str: string; pattern: Regex; start = 0, endpos = int.high): RegexMatch
proc find*(str: string; pattern: Regex; start = 0; endpos = int.high): Option[RegexMatch]
proc findAll*(str: string; pattern: Regex; start = 0; endpos = int.high): seq[string]
proc contains*(str: string; pattern: Regex; start = 0; endpos = int.high): bool
proc split*(str: string; pattern: Regex; maxSplit = -1; start = 0): seq[string]
proc replace*(str: string; pattern: Regex; subproc: proc(match: RegexMatch): string): string
proc replace*(str: string; pattern: Regex; subproc: proc(match: string): string): string
proc replace*(str: string; pattern: Regex; sub: string): string
func escapeRe*(str: string): string
#module $std/objectdollar.nim
proc `$`*[T: object](x: T): string
#module $std/oids.nim
import std/hashes
import std/times
type Oid* = object
proc `==`*(oid1: Oid, oid2: Oid): bool
proc hash*(oid: Oid): Hash
proc hexbyte*(hex: char): int
proc parseOid*(str: cstring): Oid
proc `$`*(oid: Oid): string
proc genOid*(): Oid
proc generatedTime*(oid: Oid): Time
#module $std/options.nim
type Option*[T] = object
type UnpackDefect* = object of Defect
type UnpackError* = UnpackDefect
proc option*[T](val: sink T): Option[T]
proc some*[T](val: sink T): Option[T]
proc none*(T: typedesc): Option[T]
proc none*[T]: Option[T]
proc isSome*[T](self: Option[T]): bool
proc isNone*[T](self: Option[T]): bool
proc get*[T](self: Option[T]): lent T
proc get*[T](self: Option[T], otherwise: T): T
proc get*[T](self: var Option[T]): var T
proc map*[T](self: Option[T], callback: proc(input: T))
proc map*[T, R](self: Option[T], callback: proc(input: T): R): Option[R]
proc flatten*[T](self: Option[Option[T]]): Option[T]
proc flatMap*[T, R](self: Option[T], callback: proc(input: T): Option[R]): Option[R]
proc filter*[T](self: Option[T], callback: proc(input: T): bool): Option[T]
proc `==`*[T](a, b: Option[T]): bool
proc `$`*[T](self: Option[T]): string
proc unsafeGet*[T](self: Option[T]): lent T
#module $std/os.nim
import std/private/ospaths2
export ospaths2
import std/private/osfiles
export osfiles
import std/private/osdirs
export osdirs
import std/private/ossymlinks
export ossymlinks
import std/private/osappdirs
export osappdirs
const nimrtl*: auto
import std/cmdline
export cmdline
import std/syncio
const invalidFilenameChars* = { '/', '\\', ':', '*', '?', '"', '<', '>', '|', '^', '\0' }
const invalidFilenames*: auto
import std/times
import std/posix
import std/oserrors
export oserrors
import std/envvars
export envvars
import std/private/osseps
export osseps
proc expandTilde*(path: string): string
proc quoteShellWindows*(s: string): string
proc quoteShellPosix*(s: string): string
proc quoteShell*(s: string): string
proc quoteShellCommand*(args: openArray[string]): string
const ExeExts* = when defined(windows):["exe", "cmd", "bat"] else:[""]
proc findExe*(exe: string, followSymlinks: bool = true; extensions: openArray[string] = ExeExts): string
proc getLastModificationTime*(file: string): times.Time
proc getLastAccessTime*(file: string): times.Time
proc getCreationTime*(file: string): times.Time
proc fileNewer*(a, b: string): bool
proc isAdmin*: bool
proc expandFilename*(filename: string): string
proc createHardlink*(src, dest: string)
proc sleep*(milsecs: int)
proc getFileSize*(file: string): BiggestInt
proc exitStatusLikeShell*(status: cint): cint
proc execShellCmd*(command: string): int
proc inclFilePermissions*(filename: string, permissions: set[FilePermission])
proc exclFilePermissions*(filename: string, permissions: set[FilePermission])
proc getAppFilename*(): string
proc getAppDir*(): string
proc getCurrentCompilerExe*(): string
type DeviceId* = int32
type FileId* = int64
type FileInfo* = object
    id*: tuple[device: DeviceId, file: FileId]
    kind*: PathComponent
    size*: BiggestInt
    permissions*: set[FilePermission]
    linkCount*: BiggestInt
    lastAccessTime*: times.Time
    lastWriteTime*: times.Time
    creationTime*: times.Time
    blockSize*: int
    isSpecial*: bool
proc getFileInfo*(handle: FileHandle): FileInfo
proc getFileInfo*(file: File): FileInfo
proc getFileInfo*(path: string, followSymlink = true): FileInfo
proc sameFileContent*(path1, path2: string): bool
proc getCurrentProcessId*(): int
proc setLastModificationTime*(file: string, t: times.Time)
proc isHidden*(path: string): bool
func isValidFilename*(filename: string, maxLen = 259.Positive): bool
template existsFile*(args: varargs[untyped]): untyped
template existsDir*(args: varargs[untyped]): untyped
#module $std/oserrors.nim
type OSErrorCode* = distinct int32
proc `==`*(err1, err2: OSErrorCode): bool
proc `$`*(err: OSErrorCode): string
proc osErrorMsg*(errorCode: OSErrorCode): string
proc newOSError*(errorCode: OSErrorCode, additionalInfo = ""): owned(ref OSError)
proc raiseOSError*(errorCode: OSErrorCode, additionalInfo = "")
proc osLastError*(): OSErrorCode
#module $std/osproc.nim
const nimrtl*: auto
import std/os
import std/strtabs
import std/streams
export quoteShell, quoteShellWindows, quoteShellPosix
import std/syncio
type ProcessOption* = enum
    poEchoCmd, poUsePath, poEvalCommand, poStdErrToStdOut, poParentStreams, poInteractive, poDaemon
type Process* = ref ProcessObj
proc execProcess*(command: string, workingDir: string = "", args: openArray[string] =[], env: StringTableRef = nil, options: set[ProcessOption] = { poStdErrToStdOut, poUsePath, poEvalCommand }): string
proc execCmd*(command: string): int
proc startProcess*(command: string, workingDir: string = "", args: openArray[string] =[], env: StringTableRef = nil, options: set[ProcessOption] = { poStdErrToStdOut }): owned(Process)
proc close*(p: Process)
proc suspend*(p: Process)
proc resume*(p: Process)
proc terminate*(p: Process)
proc kill*(p: Process)
proc running*(p: Process): bool
proc processID*(p: Process): int
proc waitForExit*(p: Process, timeout: int = -1): int
proc peekExitCode*(p: Process): int
proc inputStream*(p: Process): Stream
proc outputStream*(p: Process): Stream
proc errorStream*(p: Process): Stream
proc peekableOutputStream*(p: Process): Stream
proc peekableErrorStream*(p: Process): Stream
proc inputHandle*(p: Process): FileHandle
proc outputHandle*(p: Process): FileHandle
proc errorHandle*(p: Process): FileHandle
proc countProcessors*(): int
proc execProcesses*(cmds: openArray[string], options = { poStdErrToStdOut, poParentStreams }, n = countProcessors(), beforeRunEvent: proc(idx: int) = nil, afterRunEvent: proc(idx: int, p: Process) = nil): int
iterator lines*(p: Process, keepNewLines = false): string
proc readLines*(p: Process): (seq[string], int)
proc hasData*(p: Process): bool
proc execCmdEx*(command: string, options: set[ProcessOption] = { poStdErrToStdOut, poUsePath }, env: StringTableRef = nil, workingDir = "", input = ""): tuple[output: string, exitCode: int]
type ProcessObj = object of RootObj
#module $std/outparams.nim
macro outParamsAt*(positions: static openArray[int]; n: untyped): untyped
#module $std/packedsets.nim
type PackedSet*[A: Ordinal] = object
iterator items*[A](s: PackedSet[A]): A
proc initPackedSet*[A]: PackedSet[A]
proc contains*[A](s: PackedSet[A], key: A): bool
proc incl*[A](s: var PackedSet[A], key: A)
proc incl*[A](s: var PackedSet[A], other: PackedSet[A])
proc toPackedSet*[A](x: openArray[A]): PackedSet[A]
proc containsOrIncl*[A](s: var PackedSet[A], key: A): bool
proc excl*[A](s: var PackedSet[A], key: A)
proc excl*[A](s: var PackedSet[A], other: PackedSet[A])
proc len*[A](s: PackedSet[A]): int
proc missingOrExcl*[A](s: var PackedSet[A], key: A): bool
proc clear*[A](result: var PackedSet[A])
proc isNil*[A](x: PackedSet[A]): bool
proc `=copy`*[A](dest: var PackedSet[A], src: PackedSet[A])
proc assign*[A](dest: var PackedSet[A], src: PackedSet[A])
proc union*[A](s1, s2: PackedSet[A]): PackedSet[A]
proc intersection*[A](s1, s2: PackedSet[A]): PackedSet[A]
proc difference*[A](s1, s2: PackedSet[A]): PackedSet[A]
proc symmetricDifference*[A](s1, s2: PackedSet[A]): PackedSet[A]
proc `+`*[A](s1, s2: PackedSet[A]): PackedSet[A]
proc `*`*[A](s1, s2: PackedSet[A]): PackedSet[A]
proc `-`*[A](s1, s2: PackedSet[A]): PackedSet[A]
proc disjoint*[A](s1, s2: PackedSet[A]): bool
proc card*[A](s: PackedSet[A]): int
proc `<=`*[A](s1, s2: PackedSet[A]): bool
proc `<`*[A](s1, s2: PackedSet[A]): bool
proc `==`*[A](s1, s2: PackedSet[A]): bool
proc `$`*[A](s: PackedSet[A]): string
#module $std/parsecfg.nim
import std/streams
import std/lexbase
import std/tables
const nimrtl*: auto
type CfgEventKind* = enum
    cfgEof, cfgSectionStart, cfgKeyValuePair, cfgOption, cfgError
type CfgEvent* = object of RootObj
    kind*: CfgEventKind
    section*: string
    key*, value*: string
    msg*: string
type CfgParser* = object of BaseLexer
proc open*(c: var CfgParser, input: Stream, filename: string, lineOffset = 0)
proc close*(c: var CfgParser)
proc getColumn*(c: CfgParser): int
proc getLine*(c: CfgParser): int
proc getFilename*(c: CfgParser): string
proc errorStr*(c: CfgParser, msg: string): string
proc warningStr*(c: CfgParser, msg: string): string
proc ignoreMsg*(c: CfgParser, e: CfgEvent): string
proc next*(c: var CfgParser): CfgEvent
type Config* = OrderedTableRef[string, OrderedTableRef[string, string]]
proc newConfig*(): Config
proc loadConfig*(stream: Stream, filename: string = "[stream]"): Config
proc loadConfig*(filename: string): Config
proc writeConfig*(dict: Config, stream: Stream)
proc `$`*(dict: Config): string
proc writeConfig*(dict: Config, filename: string)
proc getSectionValue*(dict: Config, section, key: string, defaultVal = ""): string
proc setSectionKey*(dict: var Config, section, key, value: string)
proc delSection*(dict: var Config, section: string)
proc delSectionKey*(dict: var Config, section, key: string)
iterator sections*(dict: Config): lent string
#module $std/parsecsv.nim
import std/lexbase
import std/streams
type CsvRow* = seq[string]
type CsvParser* = object of BaseLexer
    row*: CsvRow
    headers*: seq[string]
type CsvError* = object of IOError
proc open*(self: var CsvParser, input: Stream, filename: string, separator = ',', quote = '"', escape = '\0', skipInitialSpace = false)
proc open*(self: var CsvParser, filename: string, separator = ',', quote = '"', escape = '\0', skipInitialSpace = false)
proc processedRows*(self: var CsvParser): int
proc readRow*(self: var CsvParser, columns = 0): bool
proc close*(self: var CsvParser)
proc readHeaderRow*(self: var CsvParser)
proc rowEntry*(self: var CsvParser, entry: string): var string
#module $std/parsejson.nim
import std/lexbase
import std/streams
type JsonEventKind* = enum
    jsonError, jsonEof, jsonString, jsonInt, jsonFloat, jsonTrue, jsonFalse, jsonNull, jsonObjectStart, jsonObjectEnd, jsonArrayStart, jsonArrayEnd
type TokKind* = enum
    tkError, tkEof, tkString, tkInt, tkFloat, tkTrue, tkFalse, tkNull, tkCurlyLe, tkCurlyRi, tkBracketLe, tkBracketRi, tkColon, tkComma
type JsonError* = enum
    errNone, errInvalidToken, errStringExpected, errColonExpected, errCommaExpected, errBracketRiExpected, errCurlyRiExpected, errQuoteExpected, errEOC_Expected, errEofExpected, errExprExpected
type JsonParser* = object of BaseLexer
    a*: string
    tok*: TokKind
type JsonKindError* = object of ValueError
type JsonParsingError* = object of ValueError
const errorMessages*: array[JsonError, string]
proc open*(my: var JsonParser, input: Stream, filename: string; rawStringLiterals = false)
proc close*(my: var JsonParser)
proc str*(my: JsonParser): string
proc getInt*(my: JsonParser): BiggestInt
proc getFloat*(my: JsonParser): float
proc kind*(my: JsonParser): JsonEventKind
proc getColumn*(my: JsonParser): int
proc getLine*(my: JsonParser): int
proc getFilename*(my: JsonParser): string
proc errorMsg*(my: JsonParser): string
proc errorMsgExpected*(my: JsonParser, e: string): string
proc parseEscapedUTF16*(buf: cstring, pos: var int): int
proc getTok*(my: var JsonParser): TokKind
proc next*(my: var JsonParser)
proc raiseParseErr*(p: JsonParser, msg: string)
proc eat*(p: var JsonParser, tok: TokKind)
#module $std/parseopt.nim
const nimrtl*: auto
type CliMode* = enum
    LaxMode, NimMode, GnuMode
type CmdLineKind* = enum
    cmdEnd, cmdArgument, cmdLongOption, cmdShortOption
type OptParser* = object of RootObj
    kind*: CmdLineKind
    key*, val*: string
proc initOptParser*(cmdline: seq[string]; shortNoVal: set[char] = { }; longNoVal: seq[string] = @[]; mode: CliMode = NimMode): OptParser
proc initOptParser*(cmdline: seq[string], shortNoVal: set[char] = { }, longNoVal: seq[string] = @[]; allowWhitespaceAfterColon: bool): OptParser
proc initOptParser*(cmdline = ""; shortNoVal: set[char] = { }; longNoVal: seq[string] = @[]; mode: CliMode = NimMode): OptParser
proc initOptParser*(cmdline = ""; shortNoVal: set[char] = { }; longNoVal: seq[string] = @[]; allowWhitespaceAfterColon: bool): OptParser
proc next*(p: var OptParser)
proc cmdLineRest*(p: OptParser): string
proc remainingArgs*(p: OptParser): seq[string]
iterator getopt*(p: var OptParser): tuple[kind: CmdLineKind, key, val: string]
iterator getopt*(cmdline: seq[string] = @[]; shortNoVal: set[char] = { }; longNoVal: seq[string] = @[]; mode: CliMode = NimMode): tuple[kind: CmdLineKind, key, val: string]
#module $std/parsesql.nim
import std/lexbase
type SqlLexer* = object of BaseLexer
type SqlNodeKind* = enum
    nkNone, nkIdent, nkQuotedIdent, nkStringLit, nkBitStringLit, nkHexStringLit, nkIntegerLit, nkNumericLit, nkPrimaryKey, nkForeignKey, nkNotNull, nkNull, nkStmtList, nkDot, nkDotDot, nkPrefix, nkInfix, nkCall, nkPrGroup, nkColumnReference, nkReferences, nkDefault, nkCheck, nkConstraint, nkUnique, nkIdentity, nkColumnDef, nkInsert, nkUpdate, nkDelete, nkSelect, nkSelectDistinct, nkSelectColumns, nkSelectPair, nkAsgn, nkFrom, nkFromItemPair, nkJoin, nkNaturalJoin, nkUsing, nkGroup, nkLimit, nkOffset, nkHaving, nkOrder, nkDesc, nkUnion, nkIntersect, nkExcept, nkColumnList, nkValueList, nkWhere, nkCreateTable, nkCreateTableIfNotExists, nkCreateType, nkCreateTypeIfNotExists, nkCreateIndex, nkCreateIndexIfNotExists, nkEnumDef
type SqlParseError* = object of ValueError
type SqlNode* = ref SqlNodeObj
type SqlNodeObj* = object
    kind*: SqlNodeKind
    strVal*: string
    sons*: seq[SqlNode]
type SqlParser* = object of SqlLexer
proc newNode*(k: SqlNodeKind): SqlNode
proc newNode*(k: SqlNodeKind, s: string): SqlNode
proc newNode*(k: SqlNodeKind, sons: seq[SqlNode]): SqlNode
proc len*(n: SqlNode): int
proc `[]`*(n: SqlNode; i: int): SqlNode
proc `[]`*(n: SqlNode; i: BackwardsIndex): SqlNode
proc add*(father, n: SqlNode)
proc renderSql*(n: SqlNode, upperCase = false): string
proc `$`*(n: SqlNode): string
proc treeRepr*(s: SqlNode): string
import std/streams
proc parseSql*(input: Stream, filename: string, considerTypeParams = false): SqlNode
proc parseSql*(input: string, filename = "", considerTypeParams = false): SqlNode
#module $std/parseutils.nim
const nimrtl*: auto
proc parseBin*[T: SomeInteger](s: openArray[char], number: var T, maxLen = 0): int
proc parseOct*[T: SomeInteger](s: openArray[char], number: var T, maxLen = 0): int
proc parseHex*[T: SomeInteger](s: openArray[char], number: var T, maxLen = 0): int
proc parseIdent*(s: openArray[char], ident: var string): int
proc parseIdent*(s: openArray[char]): string
proc parseChar*(s: openArray[char], c: var char): int
proc skipWhitespace*(s: openArray[char]): int
proc skip*(s, token: openArray[char]): int
proc skipIgnoreCase*(s, token: openArray[char]): int
proc skipUntil*(s: openArray[char], until: set[char]): int
proc skipUntil*(s: openArray[char], until: char): int
proc skipWhile*(s: openArray[char], toSkip: set[char]): int
proc parseUntil*(s: openArray[char], token: var string, until: set[char]): int
proc parseUntil*(s: openArray[char], token: var string, until: char): int
proc parseUntil*(s: openArray[char], token: var string, until: string): int
proc parseWhile*(s: openArray[char], token: var string, validChars: set[char]): int
proc captureBetween*(s: openArray[char], first: char, second = '\0'): string
proc parseBiggestInt*(s: openArray[char], number: var BiggestInt): int
proc parseInt*(s: openArray[char], number: var int): int
proc parseSaturatedNatural*(s: openArray[char], b: var int): int
proc parseBiggestUInt*(s: openArray[char], number: var BiggestUInt): int
proc parseUInt*(s: openArray[char], number: var uint): int
proc parseBiggestFloat*(s: openArray[char], number: var BiggestFloat): int
proc parseFloat*(s: openArray[char], number: var float): int
func parseSize*(s: openArray[char], size: var int64, alwaysBin = false): int
type InterpolatedKind* = enum
    ikStr, ikDollar, ikVar, ikExpr
iterator interpolatedFragments*(s: openArray[char]): tuple[kind: InterpolatedKind, value: string]
proc parseBin*[T: SomeInteger](s: string, number: var T, start = 0, maxLen = 0): int
proc parseOct*[T: SomeInteger](s: string, number: var T, start = 0, maxLen = 0): int
proc parseHex*[T: SomeInteger](s: string, number: var T, start = 0, maxLen = 0): int
proc parseIdent*(s: string, ident: var string, start = 0): int
proc parseIdent*(s: string, start = 0): string
proc parseChar*(s: string, c: var char, start = 0): int
proc skipWhitespace*(s: string, start = 0): int
proc skip*(s, token: string, start = 0): int
proc skipIgnoreCase*(s, token: string, start = 0): int
proc skipUntil*(s: string, until: set[char], start = 0): int
proc skipUntil*(s: string, until: char, start = 0): int
proc skipWhile*(s: string, toSkip: set[char], start = 0): int
proc parseUntil*(s: string, token: var string, until: set[char], start = 0): int
proc parseUntil*(s: string, token: var string, until: char, start = 0): int
proc parseUntil*(s: string, token: var string, until: string, start = 0): int
proc parseWhile*(s: string, token: var string, validChars: set[char], start = 0): int
proc captureBetween*(s: string, first: char, second = '\0', start = 0): string
proc parseBiggestInt*(s: string, number: var BiggestInt, start = 0): int
proc parseInt*(s: string, number: var int, start = 0): int
proc parseSaturatedNatural*(s: string, b: var int, start = 0): int
proc parseBiggestUInt*(s: string, number: var BiggestUInt, start = 0): int
proc parseUInt*(s: string, number: var uint, start = 0): int
proc parseBiggestFloat*(s: string, number: var BiggestFloat, start = 0): int
proc parseFloat*(s: string, number: var float, start = 0): int
iterator interpolatedFragments*(s: string): tuple[kind: InterpolatedKind, value: string]
#module $std/parsexml.nim
import std/lexbase
import std/streams
type XmlEventKind* = enum
    xmlError, xmlEof, xmlCharData, xmlWhitespace, xmlComment, xmlPI, xmlElementStart, xmlElementEnd, xmlElementOpen, xmlAttribute, xmlElementClose, xmlCData, xmlEntity, xmlSpecial
type XmlErrorKind* = enum
    errNone, errEndOfCDataExpected, errNameExpected, errSemicolonExpected, errQmGtExpected, errGtExpected, errEqExpected, errQuoteExpected, errEndOfCommentExpected, errAttributeValueExpected
type XmlParseOption* = enum
    reportWhitespace, reportComments, allowUnquotedAttribs, allowEmptyAttribs
type XmlParser* = object of BaseLexer
proc open*(my: var XmlParser, input: Stream, filename: string, options: set[XmlParseOption] = { })
proc close*(my: var XmlParser)
proc kind*(my: XmlParser): XmlEventKind
template charData*(my: XmlParser): string
template elementName*(my: XmlParser): string
template entityName*(my: XmlParser): string
template attrKey*(my: XmlParser): string
template attrValue*(my: XmlParser): string
template piName*(my: XmlParser): string
template piRest*(my: XmlParser): string
proc rawData*(my: var XmlParser): lent string
proc rawData2*(my: var XmlParser): lent string
proc getColumn*(my: XmlParser): int
proc getLine*(my: XmlParser): int
proc getFilename*(my: XmlParser): string
proc errorMsg*(my: XmlParser): string
proc errorMsgExpected*(my: XmlParser, tag: string): string
proc errorMsg*(my: XmlParser, msg: string): string
proc next*(my: var XmlParser)
#module $std/pathnorm.nim
type PathIter* = object
proc hasNext*(it: PathIter; x: string): bool
proc next*(it: var PathIter; x: string): (int, int)
proc addNormalizePath*(x: string; result: var string; state: var int; dirSep = DirSep)
proc normalizePath*(path: string; dirSep = DirSep): string
#module $std/paths.nim
import std/private/osseps
export osseps
import std/hashes
from std / private / ospaths2 import joinPath, splitPath, ReadDirEffect, WriteDirEffect, isAbsolute, relativePath, normalizePathEnd, isRelativeTo, parentDir, tailDir, isRootDir, parentDirs,`/../`, extractFilename, lastPathPart, changeFileExt, addFileExt, cmpPaths, splitFile, unixToNativePath, absolutePath, normalizeExe, normalizePath
export ReadDirEffect, WriteDirEffect
type Path* = distinct string
func hash*(x: Path): Hash
template `$`*(x: Path): string
func `==`*(x, y: Path): bool
func add*(x: var Path, y: Path)
func `/`*(head, tail: Path): Path
func splitPath*(path: Path): tuple[head, tail: Path]
func splitFile*(path: Path): tuple[dir, name: Path, ext: string]
func isAbsolute*(path: Path): bool
proc relativePath*(path, base: Path, sep = DirSep): Path
proc isRelativeTo*(path: Path, base: Path): bool
func parentDir*(path: Path): Path
func tailDir*(path: Path): Path
func isRootDir*(path: Path): bool
iterator parentDirs*(path: Path, fromRoot = false, inclusive = true): Path
func `/../`*(head, tail: Path): Path
func extractFilename*(path: Path): Path
func lastPathPart*(path: Path): Path
func changeFileExt*(filename: Path, ext: string): Path
func addFileExt*(filename: Path, ext: string): Path
func unixToNativePath*(path: Path, drive = Path("")): Path
proc getCurrentDir*(): Path
proc normalizeExe*(file: var Path)
proc normalizePath*(path: var Path)
proc normalizePathEnd*(path: var Path, trailingSep = false)
proc absolutePath*(path: Path, root = getCurrentDir()): Path
proc expandTilde*(path: Path): Path
#module $std/pegs.nim
const nimrtl*: auto
import std/unicode
export unicode.`==`
const MaxSubpatterns* = 20
type PegKind* = enum
    pkEmpty, pkAny, pkAnyRune, pkNewLine, pkLetter, pkLower, pkUpper, pkTitle, pkWhitespace, pkTerminal, pkTerminalIgnoreCase, pkTerminalIgnoreStyle, pkChar, pkCharChoice, pkNonTerminal, pkSequence, pkOrderedChoice, pkGreedyRep, pkGreedyRepChar, pkGreedyRepSet, pkGreedyAny, pkOption, pkAndPredicate, pkNotPredicate, pkCapture, pkBackRef, pkBackRefIgnoreCase, pkBackRefIgnoreStyle, pkSearch, pkCapturedSearch, pkRule, pkList, pkStartAnchor
type NonTerminalFlag* = enum
    ntDeclared, ntUsed
type Peg* = object
type NonTerminal* = ref NonTerminalObj
func kind*(p: Peg): PegKind
func term*(p: Peg): string
func ch*(p: Peg): char
func charChoice*(p: Peg): ref set[char]
func nt*(p: Peg): NonTerminal
func index*(p: Peg): range[- MaxSubpatterns..MaxSubpatterns -1]
iterator items*(p: Peg): Peg
iterator pairs*(p: Peg): (int, Peg)
func name*(nt: NonTerminal): string
func line*(nt: NonTerminal): int
func col*(nt: NonTerminal): int
func flags*(nt: NonTerminal): set[NonTerminalFlag]
func rule*(nt: NonTerminal): Peg
func term*(t: string): Peg
func termIgnoreCase*(t: string): Peg
func termIgnoreStyle*(t: string): Peg
func term*(t: char): Peg
func charSet*(s: set[char]): Peg
func `/`*(a: varargs[Peg]): Peg
func sequence*(a: varargs[Peg]): Peg
func `?`*(a: Peg): Peg
func `*`*(a: Peg): Peg
func `!*`*(a: Peg): Peg
func `!*\`*(a: Peg): Peg
func `+`*(a: Peg): Peg
func `&`*(a: Peg): Peg
func `!`*(a: Peg): Peg
func any*: Peg
func anyRune*: Peg
func newLine*: Peg
func unicodeLetter*: Peg
func unicodeLower*: Peg
func unicodeUpper*: Peg
func unicodeTitle*: Peg
func unicodeWhitespace*: Peg
func startAnchor*: Peg
func endAnchor*: Peg
func capture*(a: Peg = Peg(kind: pkEmpty)): Peg
func backref*(index: range[1..MaxSubpatterns], reverse: bool = false): Peg
func backrefIgnoreCase*(index: range[1..MaxSubpatterns], reverse: bool = false): Peg
func backrefIgnoreStyle*(index: range[1..MaxSubpatterns], reverse: bool = false): Peg
func nonterminal*(n: NonTerminal): Peg
func newNonTerminal*(name: string, line, column: int): NonTerminal
template letters*: Peg
template digits*: Peg
template whitespace*: Peg
template identChars*: Peg
template identStartChars*: Peg
template ident*: Peg
template natural*: Peg
func `$`*(r: Peg): string
type Captures* = object
func bounds*(c: Captures, i: range[0..MaxSubpatterns -1]): tuple[first, last: int]
func rawMatch*(s: string, p: Peg, start: int, c: var Captures): int
template eventParser*(pegAst, handlers: untyped): (proc(s: string): int)
func matchLen*(s: string, pattern: Peg, matches: var openArray[string], start = 0): int
func matchLen*(s: string, pattern: Peg, start = 0): int
func match*(s: string, pattern: Peg, matches: var openArray[string], start = 0): bool
func match*(s: string, pattern: Peg, start = 0): bool
func find*(s: string, pattern: Peg, matches: var openArray[string], start = 0): int
func findBounds*(s: string, pattern: Peg, matches: var openArray[string], start = 0): tuple[first, last: int]
func find*(s: string, pattern: Peg, start = 0): int
iterator findAll*(s: string, pattern: Peg, start = 0): string
func findAll*(s: string, pattern: Peg, start = 0): seq[string]
template `=~`*(s: string, pattern: Peg): bool =
  var matches {.inject.}: auto
func contains*(s: string, pattern: Peg, start = 0): bool
func contains*(s: string, pattern: Peg, matches: var openArray[string], start = 0): bool
func startsWith*(s: string, prefix: Peg, start = 0): bool
func endsWith*(s: string, suffix: Peg, start = 0): bool
func replacef*(s: string, sub: Peg, by: string): string
func replace*(s: string, sub: Peg, by = ""): string
func parallelReplace*(s: string, subs: varargs[tuple[pattern: Peg, repl: string]]): string
func replace*(s: string, sub: Peg, cb: proc(match: int, cnt: int, caps: openArray[string]): string): string
proc transformFile*(infile, outfile: string, subs: varargs[tuple[pattern: Peg, repl: string]])
iterator split*(s: string, sep: Peg): string
func split*(s: string, sep: Peg): seq[string]
type EInvalidPeg* = object of ValueError
func parsePeg*(pattern: string, filename = "pattern", line = 1, col = 0): Peg
func peg*(pattern: string): Peg
func escapePeg*(s: string): string
type NonTerminalObj = object
#module $std/posix.nim
from system / ansi_c import CFilePtr
const MM_NULLLBL* = nil
const MM_NULLSEV* = 0
const MM_NULLMC* = 0
const MM_NULLTXT* = nil
const MM_NULLACT* = nil
const MM_NULLTAG* = nil
const STDERR_FILENO* = 2
const STDIN_FILENO* = 0
const STDOUT_FILENO* = 1
const DT_UNKNOWN* = 0
const DT_FIFO* = 1
const DT_CHR* = 2
const DT_DIR* = 4
const DT_BLK* = 6
const DT_REG* = 8
const DT_LNK* = 10
const DT_SOCK* = 12
const DT_WHT* = 14
const StatHasNanoseconds*: auto
type DIR* = object
type SocketHandle* = distinct cint
type Time* = distinct clong
type Timespec* {.pure.} = object
    tv_sec*: Time
    tv_nsec*: clong
type Dirent* {.pure.} = object
    d_ino*: Ino
    d_off*: Off
    d_reclen*: cushort
    d_type*: int8
    d_name*: array[256, cchar]
type Tflock* {.pure.} = object
    l_type*: cshort
    l_whence*: cshort
    l_start*: Off
    l_len*: Off
    l_pid*: Pid
type Glob* {.pure.} = object
    gl_pathc*: csize_t
    gl_pathv*: cstringArray
    gl_offs*: csize_t
    gl_flags*: cint
    gl_closedir*: pointer
    gl_readdir*: pointer
    gl_opendir*: pointer
    gl_lstat*: pointer
    gl_stat*: pointer
type Group* {.pure.} = object
    gr_name*: cstring
    gr_passwd*: cstring
    gr_gid*: Gid
    gr_mem*: cstringArray
type Iconv* = pointer
type Lconv* {.pure.} = object
    decimal_point*: cstring
    thousands_sep*: cstring
    grouping*: cstring
    int_curr_symbol*: cstring
    currency_symbol*: cstring
    mon_decimal_point*: cstring
    mon_thousands_sep*: cstring
    mon_grouping*: cstring
    positive_sign*: cstring
    negative_sign*: cstring
    int_frac_digits*: char
    frac_digits*: char
    p_cs_precedes*: char
    p_sep_by_space*: char
    n_cs_precedes*: char
    n_sep_by_space*: char
    p_sign_posn*: char
    n_sign_posn*: char
    int_p_cs_precedes*: char
    int_p_sep_by_space*: char
    int_n_cs_precedes*: char
    int_n_sep_by_space*: char
    int_p_sign_posn*: char
    int_n_sign_posn*: char
type Mqd* = cint
type MqAttr* {.pure.} = object
    mq_flags*: clong
    mq_maxmsg*: clong
    mq_msgsize*: clong
    mq_curmsgs*: clong
type Passwd* {.pure.} = object
    pw_name*: cstring
    pw_passwd*: cstring
    pw_uid*: Uid
    pw_gid*: Gid
    pw_gecos*: cstring
    pw_dir*: cstring
    pw_shell*: cstring
type Blkcnt* = clong
type Blksize* = clong
type Clock* = clong
type ClockId* = cint
type Dev* = culong
type Fsblkcnt* = culong
type Fsfilcnt* = culong
type Gid* = cuint
type Id* = cuint
type Ino* = culong
type Key* = cint
type Mode* = uint32
type Nlink* = culong
type Off* = clong
type Pid* = cint
type Pthread_attr* {.pure.} = object
type Pthread_barrier* {.pure.} = object
type Pthread_barrierattr* {.pure.} = object
type Pthread_cond* {.pure.} = object
type Pthread_condattr* {.pure.} = object
type Pthread_key* = cuint
type Pthread_mutex* {.pure.} = object
type Pthread_mutexattr* {.pure.} = object
type Pthread_once* = cint
type Pthread_rwlock* {.pure.} = object
type Pthread_rwlockattr* = object
type Pthread_spinlock* = cint
type Pthread* = culong
type Suseconds* = clong
type Timer* = pointer
type Uid* = cuint
type Useconds* = cuint
type Utsname* {.pure.} = object
    sysname*, nodename*, release*, version*, machine*, domainname*: array[65, char]
type Sem* {.pure.} = object
type Ipc_perm* {.pure.} = object
    uid*: Uid
    gid*: Gid
    cuid*: Uid
    cgid*: Gid
    mode*: cshort
type Stat* {.pure.} = object
    st_dev*: Dev
    st_ino*: Ino
    st_nlink*: Nlink
    st_mode*: Mode
    st_uid*: Uid
    st_gid*: Gid
    st_rdev*: Dev
    st_size*: Off
    st_blksize*: Blksize
    st_blocks*: Blkcnt
    st_atim*: Timespec
    st_mtim*: Timespec
    st_ctim*: Timespec
type Statvfs* {.pure.} = object
    f_bsize*: culong
    f_frsize*: culong
    f_blocks*: Fsblkcnt
    f_bfree*: Fsblkcnt
    f_bavail*: Fsblkcnt
    f_files*: Fsfilcnt
    f_ffree*: Fsfilcnt
    f_favail*: Fsfilcnt
    f_fsid*: culong
    f_flag*: culong
    f_namemax*: culong
type Tm* {.pure.} = object
    tm_sec*: cint
    tm_min*: cint
    tm_hour*: cint
    tm_mday*: cint
    tm_mon*: cint
    tm_year*: cint
    tm_wday*: cint
    tm_yday*: cint
    tm_isdst*: cint
    tm_gmtoff*: clong
    tm_zone*: cstring
type Itimerspec* {.pure.} = object
    it_interval*: Timespec
    it_value*: Timespec
type Sig_atomic* = cint
type Sigset* {.pure.} = object
type SigEvent* {.pure.} = object
    sigev_value*: SigVal
    sigev_signo*: cint
    sigev_notify*: cint
    sigev_notify_function*: proc(x: SigVal)
    sigev_notify_attributes*: ptr Pthread_attr
type SigVal* {.pure.} = object
    sival_ptr*: pointer
type Sigaction* {.pure.} = object
    sa_handler*: proc(x: cint)
    sa_mask*: Sigset
    sa_flags*: cint
type Stack* {.pure.} = object
    ss_sp*: pointer
    ss_size*: int
    ss_flags*: cint
type SigStack* {.pure.} = object
    ss_onstack*: cint
    ss_sp*: pointer
type SigInfo* {.pure.} = object
    si_signo*: cint
    si_errno*: cint
    si_code*: cint
    si_pid*: Pid
    si_uid*: Uid
    si_addr*: pointer
    si_status*: cint
    si_band*: int
    si_value*: SigVal
template sa_sigaction*(v: Sigaction): proc(x: cint, y: ptr SigInfo, z: pointer)
proc `sa_sigaction=`*(v: var Sigaction, x: proc(x: cint, y: ptr SigInfo, z: pointer))
type Nl_item* = cint
type Nl_catd* = pointer
type Sched_param* {.pure.} = object
    sched_priority*: cint
type Timeval* {.pure.} = object
    tv_sec*: Time
    tv_usec*: Suseconds
type TFdSet* {.pure.} = object
type Mcontext* {.pure.} = object
type Ucontext* {.pure.} = object
    uc_link*: ptr Ucontext
    uc_stack*: Stack
    uc_mcontext*: Mcontext
    uc_sigmask*: Sigset
type Taiocb* {.pure.} = object
    aio_fildes*: cint
    aio_lio_opcode*: cint
    aio_reqprio*: cint
    aio_buf*: pointer
    aio_nbytes*: csize_t
    aio_sigevent*: SigEvent
    aio_offset*: Off
type Tposix_spawnattr* {.pure.} = object
type Tposix_spawn_file_actions* {.pure.} = object
const Sockaddr_un_path_length* = 108
type SockLen* = cuint
type TSa_Family* = cushort
type SockAddr* {.pure.} = object
    sa_family*: TSa_Family
    sa_data*: array[14, char]
type Sockaddr_un* {.pure.} = object
    sun_family*: TSa_Family
    sun_path*: array[108, char]
type Sockaddr_storage* {.pure.} = object
    ss_family*: TSa_Family
type Tif_nameindex* {.pure.} = object
    if_index*: cuint
    if_name*: cstring
type IOVec* {.pure.} = object
    iov_base*: pointer
    iov_len*: csize_t
type Tmsghdr* {.pure.} = object
    msg_name*: pointer
    msg_namelen*: SockLen
    msg_iov*: ptr IOVec
    msg_iovlen*: csize_t
    msg_control*: pointer
    msg_controllen*: csize_t
    msg_flags*: cint
type Tcmsghdr* {.pure.} = object
    cmsg_len*: csize_t
    cmsg_level*: cint
    cmsg_type*: cint
type TLinger* {.pure.} = object
    l_onoff*: cint
    l_linger*: cint
type InPort* = uint16
type InAddrScalar* = uint32
type InAddrT* {.pure.} = uint32
type InAddr* {.pure.} = object
    s_addr*: InAddrScalar
type Sockaddr_in* {.pure.} = object
    sin_family*: TSa_Family
    sin_port*: InPort
    sin_addr*: InAddr
type In6Addr* {.pure.} = object
    s6_addr*: array[0..15, char]
type Sockaddr_in6* {.pure.} = object
    sin6_family*: TSa_Family
    sin6_port*: InPort
    sin6_flowinfo*: uint32
    sin6_addr*: In6Addr
    sin6_scope_id*: uint32
type Tipv6_mreq* {.pure.} = object
    ipv6mr_multiaddr*: In6Addr
    ipv6mr_interface*: cuint
type Hostent* {.pure.} = object
    h_name*: cstring
    h_aliases*: cstringArray
    h_addrtype*: cint
    h_length*: cint
    h_addr_list*: cstringArray
type Tnetent* {.pure.} = object
    n_name*: cstring
    n_aliases*: cstringArray
    n_addrtype*: cint
    n_net*: uint32
type Protoent* {.pure.} = object
    p_name*: cstring
    p_aliases*: cstringArray
    p_proto*: cint
type Servent* {.pure.} = object
    s_name*: cstring
    s_aliases*: cstringArray
    s_port*: cint
    s_proto*: cstring
type AddrInfo* {.pure.} = object
    ai_flags*: cint
    ai_family*: cint
    ai_socktype*: cint
    ai_protocol*: cint
    ai_addrlen*: SockLen
    ai_addr*: ptr SockAddr
    ai_canonname*: cstring
    ai_next*: ptr AddrInfo
type TPollfd* {.pure.} = object
    fd*: cint
    events*: cshort
    revents*: cshort
var errno*: cint
var h_errno*: cint
var daylight*: cint
var timezone*: clong
const AIO_ALLDONE* = cint(2)
const AIO_CANCELED* = cint(0)
const AIO_NOTCANCELED* = cint(1)
const LIO_NOP* = cint(2)
const LIO_NOWAIT* = cint(1)
const LIO_READ* = cint(0)
const LIO_WAIT* = cint(0)
const LIO_WRITE* = cint(1)
const RTLD_LAZY* = cint(1)
const RTLD_NOW* = cint(2)
const RTLD_GLOBAL* = cint(256)
const RTLD_LOCAL* = cint(0)
const E2BIG* = cint(7)
const EACCES* = cint(13)
const EADDRINUSE* = cint(98)
const EADDRNOTAVAIL* = cint(99)
const EAFNOSUPPORT* = cint(97)
const EAGAIN* = cint(11)
const EALREADY* = cint(114)
const EBADF* = cint(9)
const EBADMSG* = cint(74)
const EBUSY* = cint(16)
const ECANCELED* = cint(125)
const ECHILD* = cint(10)
const ECONNABORTED* = cint(103)
const ECONNREFUSED* = cint(111)
const ECONNRESET* = cint(104)
const EDEADLK* = cint(35)
const EDESTADDRREQ* = cint(89)
const EDOM* = cint(33)
const EDQUOT* = cint(122)
const EEXIST* = cint(17)
const EFAULT* = cint(14)
const EFBIG* = cint(27)
const EHOSTUNREACH* = cint(113)
const EIDRM* = cint(43)
const EILSEQ* = cint(84)
const EINPROGRESS* = cint(115)
const EINTR* = cint(4)
const EINVAL* = cint(22)
const EIO* = cint(5)
const EISCONN* = cint(106)
const EISDIR* = cint(21)
const ELOOP* = cint(40)
const EMFILE* = cint(24)
const EMLINK* = cint(31)
const EMSGSIZE* = cint(90)
const EMULTIHOP* = cint(72)
const ENAMETOOLONG* = cint(36)
const ENETDOWN* = cint(100)
const ENETRESET* = cint(102)
const ENETUNREACH* = cint(101)
const ENFILE* = cint(23)
const ENOBUFS* = cint(105)
const ENODATA* = cint(61)
const ENODEV* = cint(19)
const ENOENT* = cint(2)
const ENOEXEC* = cint(8)
const ENOLCK* = cint(37)
const ENOLINK* = cint(67)
const ENOMEM* = cint(12)
const ENOMSG* = cint(42)
const ENOPROTOOPT* = cint(92)
const ENOSPC* = cint(28)
const ENOSR* = cint(63)
const ENOSTR* = cint(60)
const ENOSYS* = cint(38)
const ENOTCONN* = cint(107)
const ENOTDIR* = cint(20)
const ENOTEMPTY* = cint(39)
const ENOTSOCK* = cint(88)
const ENOTSUP* = cint(95)
const ENOTTY* = cint(25)
const ENXIO* = cint(6)
const EOPNOTSUPP* = cint(95)
const EOVERFLOW* = cint(75)
const EPERM* = cint(1)
const EPIPE* = cint(32)
const EPROTO* = cint(71)
const EPROTONOSUPPORT* = cint(93)
const EPROTOTYPE* = cint(91)
const ERANGE* = cint(34)
const EROFS* = cint(30)
const ESPIPE* = cint(29)
const ESRCH* = cint(3)
const ESTALE* = cint(116)
const ETIME* = cint(62)
const ETIMEDOUT* = cint(110)
const ETXTBSY* = cint(26)
const EWOULDBLOCK* = cint(11)
const EXDEV* = cint(18)
const F_DUPFD* = cint(0)
const F_DUPFD_CLOEXEC* = cint(1030)
const F_GETFD* = cint(1)
const F_SETFD* = cint(2)
const F_GETFL* = cint(3)
const F_SETFL* = cint(4)
const F_GETLK* = cint(5)
const F_SETLK* = cint(6)
const F_SETLKW* = cint(7)
const F_GETOWN* = cint(9)
const F_SETOWN* = cint(8)
const FD_CLOEXEC* = cint(1)
const F_RDLCK* = cint(0)
const F_UNLCK* = cint(2)
const F_WRLCK* = cint(1)
const O_CREAT* = cint(64)
const O_EXCL* = cint(128)
const O_NOCTTY* = cint(256)
const O_TRUNC* = cint(512)
const O_APPEND* = cint(1024)
const O_DSYNC* = cint(4096)
const O_NONBLOCK* = cint(2048)
const O_RSYNC* = cint(1052672)
const O_SYNC* = cint(1052672)
const O_ACCMODE* = cint(3)
const O_RDONLY* = cint(0)
const O_RDWR* = cint(2)
const O_WRONLY* = cint(1)
const O_CLOEXEC* = cint(524288)
const O_DIRECT* = cint(16384)
const O_PATH* = cint(2097152)
const O_NOATIME* = cint(262144)
const O_TMPFILE* = cint(4259840)
const POSIX_FADV_NORMAL* = cint(0)
const POSIX_FADV_SEQUENTIAL* = cint(2)
const POSIX_FADV_RANDOM* = cint(1)
const POSIX_FADV_WILLNEED* = cint(3)
const POSIX_FADV_DONTNEED* = cint(4)
const POSIX_FADV_NOREUSE* = cint(5)
const FE_DIVBYZERO* = cint(4)
const FE_INEXACT* = cint(32)
const FE_INVALID* = cint(1)
const FE_OVERFLOW* = cint(8)
const FE_UNDERFLOW* = cint(16)
const FE_ALL_EXCEPT* = cint(61)
const FE_DOWNWARD* = cint(1024)
const FE_TONEAREST* = cint(0)
const FE_TOWARDZERO* = cint(3072)
const FE_UPWARD* = cint(2048)
const FE_DFL_ENV* = cint(-1)
const MM_HARD* = cint(1)
const MM_SOFT* = cint(2)
const MM_FIRM* = cint(4)
const MM_APPL* = cint(8)
const MM_UTIL* = cint(16)
const MM_OPSYS* = cint(32)
const MM_RECOVER* = cint(64)
const MM_NRECOV* = cint(128)
const MM_HALT* = cint(1)
const MM_ERROR* = cint(2)
const MM_WARNING* = cint(3)
const MM_INFO* = cint(4)
const MM_NOSEV* = cint(0)
const MM_PRINT* = cint(256)
const MM_CONSOLE* = cint(512)
const MM_OK* = cint(0)
const MM_NOTOK* = cint(-1)
const MM_NOMSG* = cint(1)
const MM_NOCON* = cint(4)
const FNM_NOMATCH* = cint(1)
const FNM_PATHNAME* = cint(1)
const FNM_PERIOD* = cint(4)
const FNM_NOESCAPE* = cint(2)
const FNM_NOSYS* = cint(-1)
const FTW_F* = cint(0)
const FTW_D* = cint(1)
const FTW_DNR* = cint(2)
const FTW_DP* = cint(5)
const FTW_NS* = cint(3)
const FTW_SL* = cint(4)
const FTW_SLN* = cint(6)
const FTW_PHYS* = cint(1)
const FTW_MOUNT* = cint(2)
const FTW_DEPTH* = cint(8)
const FTW_CHDIR* = cint(4)
const GLOB_APPEND* = cint(32)
const GLOB_DOOFFS* = cint(8)
const GLOB_ERR* = cint(1)
const GLOB_MARK* = cint(2)
const GLOB_NOCHECK* = cint(16)
const GLOB_NOESCAPE* = cint(64)
const GLOB_NOSORT* = cint(4)
const GLOB_ABORTED* = cint(2)
const GLOB_NOMATCH* = cint(3)
const GLOB_NOSPACE* = cint(1)
const GLOB_NOSYS* = cint(4)
const CODESET* = cint(14)
const D_T_FMT* = cint(131112)
const D_FMT* = cint(131113)
const T_FMT* = cint(131114)
const T_FMT_AMPM* = cint(131115)
const AM_STR* = cint(131110)
const PM_STR* = cint(131111)
const DAY_1* = cint(131079)
const DAY_2* = cint(131080)
const DAY_3* = cint(131081)
const DAY_4* = cint(131082)
const DAY_5* = cint(131083)
const DAY_6* = cint(131084)
const DAY_7* = cint(131085)
const ABDAY_1* = cint(131072)
const ABDAY_2* = cint(131073)
const ABDAY_3* = cint(131074)
const ABDAY_4* = cint(131075)
const ABDAY_5* = cint(131076)
const ABDAY_6* = cint(131077)
const ABDAY_7* = cint(131078)
const MON_1* = cint(131098)
const MON_2* = cint(131099)
const MON_3* = cint(131100)
const MON_4* = cint(131101)
const MON_5* = cint(131102)
const MON_6* = cint(131103)
const MON_7* = cint(131104)
const MON_8* = cint(131105)
const MON_9* = cint(131106)
const MON_10* = cint(131107)
const MON_11* = cint(131108)
const MON_12* = cint(131109)
const ABMON_1* = cint(131086)
const ABMON_2* = cint(131087)
const ABMON_3* = cint(131088)
const ABMON_4* = cint(131089)
const ABMON_5* = cint(131090)
const ABMON_6* = cint(131091)
const ABMON_7* = cint(131092)
const ABMON_8* = cint(131093)
const ABMON_9* = cint(131094)
const ABMON_10* = cint(131095)
const ABMON_11* = cint(131096)
const ABMON_12* = cint(131097)
const ERA* = cint(131116)
const ERA_D_FMT* = cint(131118)
const ERA_D_T_FMT* = cint(131120)
const ERA_T_FMT* = cint(131121)
const ALT_DIGITS* = cint(131119)
const RADIXCHAR* = cint(65536)
const THOUSEP* = cint(65537)
const YESEXPR* = cint(327680)
const NOEXPR* = cint(327681)
const CRNCYSTR* = cint(262159)
const LC_ALL* = cint(6)
const LC_COLLATE* = cint(3)
const LC_CTYPE* = cint(0)
const LC_MESSAGES* = cint(5)
const LC_MONETARY* = cint(4)
const LC_NUMERIC* = cint(1)
const LC_TIME* = cint(2)
const IPPORT_RESERVED* = cint(1024)
const HOST_NOT_FOUND* = cint(1)
const NO_DATA* = cint(4)
const NO_RECOVERY* = cint(3)
const TRY_AGAIN* = cint(2)
const AI_PASSIVE* = cint(1)
const AI_CANONNAME* = cint(2)
const AI_NUMERICHOST* = cint(4)
const AI_NUMERICSERV* = cint(1024)
const AI_V4MAPPED* = cint(8)
const AI_ALL* = cint(16)
const AI_ADDRCONFIG* = cint(32)
const NI_NOFQDN* = cint(4)
const NI_NUMERICHOST* = cint(1)
const NI_NAMEREQD* = cint(8)
const NI_NUMERICSERV* = cint(2)
const NI_DGRAM* = cint(16)
const EAI_AGAIN* = cint(-3)
const EAI_BADFLAGS* = cint(-1)
const EAI_FAIL* = cint(-4)
const EAI_FAMILY* = cint(-6)
const EAI_MEMORY* = cint(-10)
const EAI_NONAME* = cint(-2)
const EAI_SERVICE* = cint(-8)
const EAI_SOCKTYPE* = cint(-7)
const EAI_SYSTEM* = cint(-11)
const EAI_OVERFLOW* = cint(-12)
const IF_NAMESIZE* = cint(16)
const IPPROTO_IP* = cint(0)
const IPPROTO_IPV6* = cint(41)
const IPPROTO_ICMP* = cint(1)
const IPPROTO_ICMPV6* = cint(58)
const IPPROTO_RAW* = cint(255)
const IPPROTO_TCP* = cint(6)
const IPPROTO_UDP* = cint(17)
const INADDR_ANY* = InAddrScalar(0)
const INADDR_LOOPBACK* = InAddrScalar(2130706433)
const INADDR_BROADCAST* = InAddrScalar(4294967295)
const INET_ADDRSTRLEN* = cint(16)
const INET6_ADDRSTRLEN* = cint(46)
const IPV6_JOIN_GROUP* = cint(20)
const IPV6_LEAVE_GROUP* = cint(21)
const IPV6_MULTICAST_HOPS* = cint(18)
const IPV6_MULTICAST_IF* = cint(17)
const IPV6_MULTICAST_LOOP* = cint(19)
const IPV6_UNICAST_HOPS* = cint(16)
const IPV6_V6ONLY* = cint(26)
const TCP_NODELAY* = cint(1)
const NL_SETD* = cint(1)
const NL_CAT_LOCALE* = cint(1)
const POLLIN* = cshort(1)
const POLLRDNORM* = cshort(64)
const POLLRDBAND* = cshort(128)
const POLLPRI* = cshort(2)
const POLLOUT* = cshort(4)
const POLLWRNORM* = cshort(256)
const POLLWRBAND* = cshort(512)
const POLLERR* = cshort(8)
const POLLHUP* = cshort(16)
const POLLNVAL* = cshort(32)
const PTHREAD_BARRIER_SERIAL_THREAD* = cint(-1)
const PTHREAD_CANCEL_ASYNCHRONOUS* = cint(1)
const PTHREAD_CANCEL_ENABLE* = cint(0)
const PTHREAD_CANCEL_DEFERRED* = cint(0)
const PTHREAD_CANCEL_DISABLE* = cint(1)
const PTHREAD_CREATE_DETACHED* = cint(1)
const PTHREAD_CREATE_JOINABLE* = cint(0)
const PTHREAD_EXPLICIT_SCHED* = cint(1)
const PTHREAD_INHERIT_SCHED* = cint(0)
const PTHREAD_PROCESS_SHARED* = cint(1)
const PTHREAD_PROCESS_PRIVATE* = cint(0)
const PTHREAD_SCOPE_PROCESS* = cint(1)
const PTHREAD_SCOPE_SYSTEM* = cint(0)
const SCHED_FIFO* = cint(1)
const SCHED_RR* = cint(2)
const SCHED_OTHER* = cint(0)
const SEM_FAILED* = cast[pointer]((nil))
const SIGEV_NONE* = cint(1)
const SIGEV_SIGNAL* = cint(0)
const SIGEV_THREAD* = cint(2)
const SIGABRT* = cint(6)
const SIGALRM* = cint(14)
const SIGBUS* = cint(7)
const SIGCHLD* = cint(17)
const SIGCONT* = cint(18)
const SIGFPE* = cint(8)
const SIGHUP* = cint(1)
const SIGILL* = cint(4)
const SIGINT* = cint(2)
const SIGKILL* = cint(9)
const SIGPIPE* = cint(13)
const SIGQUIT* = cint(3)
const SIGSEGV* = cint(11)
const SIGSTOP* = cint(19)
const SIGTERM* = cint(15)
const SIGTSTP* = cint(20)
const SIGTTIN* = cint(21)
const SIGTTOU* = cint(22)
const SIGUSR1* = cint(10)
const SIGUSR2* = cint(12)
const SIGPOLL* = cint(29)
const SIGPROF* = cint(27)
const SIGSYS* = cint(31)
const SIGTRAP* = cint(5)
const SIGURG* = cint(23)
const SIGVTALRM* = cint(26)
const SIGXCPU* = cint(24)
const SIGXFSZ* = cint(25)
const SA_NOCLDSTOP* = cint(1)
const SIG_BLOCK* = cint(0)
const SIG_UNBLOCK* = cint(1)
const SIG_SETMASK* = cint(2)
const SA_ONSTACK* = cint(134217728)
const SA_RESETHAND* = cint(-2147483648)
const SA_RESTART* = cint(268435456)
const SA_SIGINFO* = cint(4)
const SA_NOCLDWAIT* = cint(2)
const SA_NODEFER* = cint(1073741824)
const SS_ONSTACK* = cint(1)
const SS_DISABLE* = cint(2)
const MINSIGSTKSZ* = cint(2048)
const SIGSTKSZ* = cint(8192)
const SIG_HOLD* = cast[Sighandler](2)
const SIG_DFL* = cast[Sighandler](0)
const SIG_ERR* = cast[Sighandler](-1)
const SIG_IGN* = cast[Sighandler](1)
const IPC_CREAT* = cint(512)
const IPC_EXCL* = cint(1024)
const IPC_NOWAIT* = cint(2048)
const IPC_PRIVATE* = cint(0)
const IPC_RMID* = cint(0)
const IPC_SET* = cint(1)
const IPC_STAT* = cint(2)
const PROT_READ* = cint(1)
const PROT_WRITE* = cint(2)
const PROT_EXEC* = cint(4)
const PROT_NONE* = cint(0)
const MAP_ANONYMOUS* = cint(32)
const MAP_FIXED_NOREPLACE* = cint(1048576)
const MAP_NORESERVE* = cint(16384)
const MAP_SHARED* = cint(1)
const MAP_PRIVATE* = cint(2)
const MAP_FIXED* = cint(16)
const MS_ASYNC* = cint(1)
const MS_SYNC* = cint(4)
const MS_INVALIDATE* = cint(2)
const MCL_CURRENT* = cint(1)
const MCL_FUTURE* = cint(2)
const MAP_FAILED* = cast[pointer](0xffffffffffffffff)
const POSIX_MADV_NORMAL* = cint(0)
const POSIX_MADV_SEQUENTIAL* = cint(2)
const POSIX_MADV_RANDOM* = cint(1)
const POSIX_MADV_WILLNEED* = cint(3)
const POSIX_MADV_DONTNEED* = cint(4)
const MAP_POPULATE* = cint(32768)
const RLIMIT_NOFILE* = cint(7)
const RLIMIT_STACK* = cint(3)
const FD_SETSIZE* = cint(1024)
const MSG_CTRUNC* = cint(8)
const MSG_DONTROUTE* = cint(4)
const MSG_EOR* = cint(128)
const MSG_OOB* = cint(1)
const SCM_RIGHTS* = cint(1)
const SO_ACCEPTCONN* = cint(30)
const SO_BINDTODEVICE* = cint(25)
const SO_BROADCAST* = cint(6)
const SO_DEBUG* = cint(1)
const SO_DONTROUTE* = cint(5)
const SO_ERROR* = cint(4)
const SO_KEEPALIVE* = cint(9)
const SO_LINGER* = cint(13)
const SO_OOBINLINE* = cint(10)
const SO_RCVBUF* = cint(8)
const SO_RCVLOWAT* = cint(18)
const SO_RCVTIMEO* = cint(20)
const SO_REUSEADDR* = cint(2)
const SO_SNDBUF* = cint(7)
const SO_SNDLOWAT* = cint(19)
const SO_SNDTIMEO* = cint(21)
const SO_TYPE* = cint(3)
const SOCK_DGRAM* = cint(2)
const SOCK_RAW* = cint(3)
const SOCK_SEQPACKET* = cint(5)
const SOCK_STREAM* = cint(1)
const SOCK_CLOEXEC* = cint(524288)
const SOL_SOCKET* = cint(1)
const SOMAXCONN* = cint(4096)
const SO_REUSEPORT* = cint(15)
const MSG_NOSIGNAL* = cint(16384)
const MSG_PEEK* = cint(2)
const MSG_TRUNC* = cint(32)
const MSG_WAITALL* = cint(256)
const AF_INET* = cint(2)
const AF_INET6* = cint(10)
const AF_UNIX* = cint(1)
const AF_UNSPEC* = cint(0)
const SHUT_RD* = cint(0)
const SHUT_RDWR* = cint(2)
const SHUT_WR* = cint(1)
const S_IFBLK* = cint(24576)
const S_IFCHR* = cint(8192)
const S_IFDIR* = cint(16384)
const S_IFIFO* = cint(4096)
const S_IFLNK* = cint(40960)
const S_IFMT* = cint(61440)
const S_IFREG* = cint(32768)
const S_IFSOCK* = cint(49152)
const S_IRGRP* = cint(32)
const S_IROTH* = cint(4)
const S_IRUSR* = cint(256)
const S_IRWXG* = cint(56)
const S_IRWXO* = cint(7)
const S_IRWXU* = cint(448)
const S_ISGID* = cint(1024)
const S_ISUID* = cint(2048)
const S_ISVTX* = cint(512)
const S_IWGRP* = cint(16)
const S_IWOTH* = cint(2)
const S_IWUSR* = cint(128)
const S_IXGRP* = cint(8)
const S_IXOTH* = cint(1)
const S_IXUSR* = cint(64)
const ST_RDONLY* = cint(1)
const ST_NOSUID* = cint(2)
const WNOHANG* = cint(1)
const WUNTRACED* = cint(2)
const WEXITED* = cint(4)
const WSTOPPED* = cint(2)
const WCONTINUED* = cint(8)
const WNOWAIT* = cint(16777216)
const POSIX_SPAWN_RESETIDS* = cint(1)
const POSIX_SPAWN_SETPGROUP* = cint(2)
const POSIX_SPAWN_SETSCHEDPARAM* = cint(16)
const POSIX_SPAWN_SETSCHEDULER* = cint(32)
const POSIX_SPAWN_SETSIGDEF* = cint(4)
const POSIX_SPAWN_SETSIGMASK* = cint(8)
const POSIX_SPAWN_USEVFORK* = cint(64)
const IOFBF* = cint(0)
const IONBF* = cint(2)
const CLOCKS_PER_SEC* = clong(1000000)
const CLOCK_PROCESS_CPUTIME_ID* = cint(2)
const CLOCK_THREAD_CPUTIME_ID* = cint(3)
const CLOCK_REALTIME* = cint(0)
const TIMER_ABSTIME* = cint(1)
const CLOCK_MONOTONIC* = cint(1)
const POSIX_ASYNC_IO* = cint(1)
const F_OK* = cint(0)
const R_OK* = cint(4)
const W_OK* = cint(2)
const X_OK* = cint(1)
const CS_PATH* = cint(0)
const CS_POSIX_V6_ILP32_OFF32_CFLAGS* = cint(1116)
const CS_POSIX_V6_ILP32_OFF32_LDFLAGS* = cint(1117)
const CS_POSIX_V6_ILP32_OFF32_LIBS* = cint(1118)
const CS_POSIX_V6_ILP32_OFFBIG_CFLAGS* = cint(1120)
const CS_POSIX_V6_ILP32_OFFBIG_LDFLAGS* = cint(1121)
const CS_POSIX_V6_ILP32_OFFBIG_LIBS* = cint(1122)
const CS_POSIX_V6_LP64_OFF64_CFLAGS* = cint(1124)
const CS_POSIX_V6_LP64_OFF64_LDFLAGS* = cint(1125)
const CS_POSIX_V6_LP64_OFF64_LIBS* = cint(1126)
const CS_POSIX_V6_LPBIG_OFFBIG_CFLAGS* = cint(1128)
const CS_POSIX_V6_LPBIG_OFFBIG_LDFLAGS* = cint(1129)
const CS_POSIX_V6_LPBIG_OFFBIG_LIBS* = cint(1130)
const CS_POSIX_V6_WIDTH_RESTRICTED_ENVS* = cint(1)
const F_LOCK* = cint(1)
const F_TEST* = cint(3)
const F_TLOCK* = cint(2)
const F_ULOCK* = cint(0)
const PC_2_SYMLINKS* = cint(20)
const PC_ALLOC_SIZE_MIN* = cint(18)
const PC_ASYNC_IO* = cint(10)
const PC_CHOWN_RESTRICTED* = cint(6)
const PC_FILESIZEBITS* = cint(13)
const PC_LINK_MAX* = cint(0)
const PC_MAX_CANON* = cint(1)
const PC_MAX_INPUT* = cint(2)
const PC_NAME_MAX* = cint(3)
const PC_NO_TRUNC* = cint(7)
const PC_PATH_MAX* = cint(4)
const PC_PIPE_BUF* = cint(5)
const PC_PRIO_IO* = cint(11)
const PC_REC_INCR_XFER_SIZE* = cint(14)
const PC_REC_MIN_XFER_SIZE* = cint(16)
const PC_REC_XFER_ALIGN* = cint(17)
const PC_SYMLINK_MAX* = cint(19)
const PC_SYNC_IO* = cint(9)
const PC_VDISABLE* = cint(8)
const SC_2_C_BIND* = cint(47)
const SC_2_C_DEV* = cint(48)
const SC_2_CHAR_TERM* = cint(95)
const SC_2_FORT_DEV* = cint(49)
const SC_2_FORT_RUN* = cint(50)
const SC_2_LOCALEDEF* = cint(52)
const SC_2_PBS* = cint(168)
const SC_2_PBS_ACCOUNTING* = cint(169)
const SC_2_PBS_CHECKPOINT* = cint(175)
const SC_2_PBS_LOCATE* = cint(170)
const SC_2_PBS_MESSAGE* = cint(171)
const SC_2_PBS_TRACK* = cint(172)
const SC_2_SW_DEV* = cint(51)
const SC_2_UPE* = cint(97)
const SC_2_VERSION* = cint(46)
const SC_ADVISORY_INFO* = cint(132)
const SC_AIO_LISTIO_MAX* = cint(23)
const SC_AIO_MAX* = cint(24)
const SC_AIO_PRIO_DELTA_MAX* = cint(25)
const SC_ARG_MAX* = cint(0)
const SC_ASYNCHRONOUS_IO* = cint(12)
const SC_ATEXIT_MAX* = cint(87)
const SC_BARRIERS* = cint(133)
const SC_BC_BASE_MAX* = cint(36)
const SC_BC_DIM_MAX* = cint(37)
const SC_BC_SCALE_MAX* = cint(38)
const SC_BC_STRING_MAX* = cint(39)
const SC_CHILD_MAX* = cint(1)
const SC_CLK_TCK* = cint(2)
const SC_CLOCK_SELECTION* = cint(137)
const SC_COLL_WEIGHTS_MAX* = cint(40)
const SC_CPUTIME* = cint(138)
const SC_DELAYTIMER_MAX* = cint(26)
const SC_EXPR_NEST_MAX* = cint(42)
const SC_FSYNC* = cint(15)
const SC_GETGR_R_SIZE_MAX* = cint(69)
const SC_GETPW_R_SIZE_MAX* = cint(70)
const SC_HOST_NAME_MAX* = cint(180)
const SC_IOV_MAX* = cint(60)
const SC_IPV6* = cint(235)
const SC_JOB_CONTROL* = cint(7)
const SC_LINE_MAX* = cint(43)
const SC_LOGIN_NAME_MAX* = cint(71)
const SC_MAPPED_FILES* = cint(16)
const SC_MEMLOCK* = cint(17)
const SC_MEMLOCK_RANGE* = cint(18)
const SC_MEMORY_PROTECTION* = cint(19)
const SC_MESSAGE_PASSING* = cint(20)
const SC_MONOTONIC_CLOCK* = cint(149)
const SC_MQ_OPEN_MAX* = cint(27)
const SC_MQ_PRIO_MAX* = cint(28)
const SC_NGROUPS_MAX* = cint(3)
const SC_OPEN_MAX* = cint(4)
const SC_PAGESIZE* = cint(30)
const SC_PRIORITIZED_IO* = cint(13)
const SC_PRIORITY_SCHEDULING* = cint(10)
const SC_RAW_SOCKETS* = cint(236)
const SC_RE_DUP_MAX* = cint(44)
const SC_READER_WRITER_LOCKS* = cint(153)
const SC_REALTIME_SIGNALS* = cint(9)
const SC_REGEXP* = cint(155)
const SC_RTSIG_MAX* = cint(31)
const SC_SAVED_IDS* = cint(8)
const SC_SEM_NSEMS_MAX* = cint(32)
const SC_SEM_VALUE_MAX* = cint(33)
const SC_SEMAPHORES* = cint(21)
const SC_SHARED_MEMORY_OBJECTS* = cint(22)
const SC_SHELL* = cint(157)
const SC_SIGQUEUE_MAX* = cint(34)
const SC_SPAWN* = cint(159)
const SC_SPIN_LOCKS* = cint(154)
const SC_SPORADIC_SERVER* = cint(160)
const SC_SS_REPL_MAX* = cint(241)
const SC_STREAM_MAX* = cint(5)
const SC_SYMLOOP_MAX* = cint(173)
const SC_SYNCHRONIZED_IO* = cint(14)
const SC_THREAD_ATTR_STACKADDR* = cint(77)
const SC_THREAD_ATTR_STACKSIZE* = cint(78)
const SC_THREAD_CPUTIME* = cint(139)
const SC_THREAD_DESTRUCTOR_ITERATIONS* = cint(73)
const SC_THREAD_KEYS_MAX* = cint(74)
const SC_THREAD_PRIO_INHERIT* = cint(80)
const SC_THREAD_PRIO_PROTECT* = cint(81)
const SC_THREAD_PRIORITY_SCHEDULING* = cint(79)
const SC_THREAD_PROCESS_SHARED* = cint(82)
const SC_THREAD_SAFE_FUNCTIONS* = cint(68)
const SC_THREAD_SPORADIC_SERVER* = cint(161)
const SC_THREAD_STACK_MIN* = cint(75)
const SC_THREAD_THREADS_MAX* = cint(76)
const SC_THREADS* = cint(67)
const SC_TIMEOUTS* = cint(164)
const SC_TIMER_MAX* = cint(35)
const SC_TIMERS* = cint(11)
const SC_TRACE* = cint(181)
const SC_TRACE_EVENT_FILTER* = cint(182)
const SC_TRACE_EVENT_NAME_MAX* = cint(242)
const SC_TRACE_INHERIT* = cint(183)
const SC_TRACE_LOG* = cint(184)
const SC_TRACE_NAME_MAX* = cint(243)
const SC_TRACE_SYS_MAX* = cint(244)
const SC_TRACE_USER_EVENT_MAX* = cint(245)
const SC_TTY_NAME_MAX* = cint(72)
const SC_TYPED_MEMORY_OBJECTS* = cint(165)
const SC_TZNAME_MAX* = cint(6)
const SC_V6_ILP32_OFF32* = cint(176)
const SC_V6_ILP32_OFFBIG* = cint(177)
const SC_V6_LP64_OFF64* = cint(178)
const SC_V6_LPBIG_OFFBIG* = cint(179)
const SC_VERSION* = cint(29)
const SC_XBS5_ILP32_OFF32* = cint(125)
const SC_XBS5_ILP32_OFFBIG* = cint(126)
const SC_XBS5_LP64_OFF64* = cint(127)
const SC_XBS5_LPBIG_OFFBIG* = cint(128)
const SC_XOPEN_CRYPT* = cint(92)
const SC_XOPEN_ENH_I18N* = cint(93)
const SC_XOPEN_LEGACY* = cint(129)
const SC_XOPEN_REALTIME* = cint(130)
const SC_XOPEN_REALTIME_THREADS* = cint(131)
const SC_XOPEN_SHM* = cint(94)
const SC_XOPEN_STREAMS* = cint(246)
const SC_XOPEN_UNIX* = cint(91)
const SC_XOPEN_VERSION* = cint(89)
const SC_NPROCESSORS_ONLN* = cint(84)
const SEEK_SET* = cint(0)
const SEEK_CUR* = cint(1)
const SEEK_END* = cint(2)
proc WEXITSTATUS*(s: cint): cint
proc WTERMSIG*(s: cint): cint
proc WSTOPSIG*(s: cint): cint
proc WIFEXITED*(s: cint): bool
proc WIFSIGNALED*(s: cint): bool
proc WIFSTOPPED*(s: cint): bool
proc WIFCONTINUED*(s: cint): bool
type FTW* {.pure.} = object
    base*: cint
    level*: cint
type Trace_attr* = int
type Trace_event_id* = int
type Trace_event_set* = int
type Trace_id* = int
type Posix_typed_mem_info* {.pure.} = object
    posix_tmi_length*: int
const Sockaddr_un_path_length* = 92
var timezone*: int
var AIO_ALLDONE*: cint
var AIO_CANCELED*: cint
var AIO_NOTCANCELED*: cint
var LIO_NOP*: cint
var LIO_NOWAIT*: cint
var LIO_READ*: cint
var LIO_WAIT*: cint
var LIO_WRITE*: cint
var RTLD_LAZY*: cint
var RTLD_NOW*: cint
var RTLD_GLOBAL*: cint
var RTLD_LOCAL*: cint
var E2BIG*: cint
var EACCES*: cint
var EADDRINUSE*: cint
var EADDRNOTAVAIL*: cint
var EAFNOSUPPORT*: cint
var EAGAIN*: cint
var EALREADY*: cint
var EBADF*: cint
var EBADMSG*: cint
var EBUSY*: cint
var ECANCELED*: cint
var ECHILD*: cint
var ECONNABORTED*: cint
var ECONNREFUSED*: cint
var ECONNRESET*: cint
var EDEADLK*: cint
var EDESTADDRREQ*: cint
var EDOM*: cint
var EDQUOT*: cint
var EEXIST*: cint
var EFAULT*: cint
var EFBIG*: cint
var EHOSTUNREACH*: cint
var EIDRM*: cint
var EILSEQ*: cint
var EINPROGRESS*: cint
var EINTR*: cint
var EINVAL*: cint
var EIO*: cint
var EISCONN*: cint
var EISDIR*: cint
var ELOOP*: cint
var EMFILE*: cint
var EMLINK*: cint
var EMSGSIZE*: cint
var EMULTIHOP*: cint
var ENAMETOOLONG*: cint
var ENETDOWN*: cint
var ENETRESET*: cint
var ENETUNREACH*: cint
var ENFILE*: cint
var ENOBUFS*: cint
var ENODATA*: cint
var ENODEV*: cint
var ENOENT*: cint
var ENOEXEC*: cint
var ENOLCK*: cint
var ENOLINK*: cint
var ENOMEM*: cint
var ENOMSG*: cint
var ENOPROTOOPT*: cint
var ENOSPC*: cint
var ENOSR*: cint
var ENOSTR*: cint
var ENOSYS*: cint
var ENOTCONN*: cint
var ENOTDIR*: cint
var ENOTEMPTY*: cint
var ENOTSOCK*: cint
var ENOTSUP*: cint
var ENOTTY*: cint
var ENXIO*: cint
var EOPNOTSUPP*: cint
var EOVERFLOW*: cint
var EPERM*: cint
var EPIPE*: cint
var EPROTO*: cint
var EPROTONOSUPPORT*: cint
var EPROTOTYPE*: cint
var ERANGE*: cint
var EROFS*: cint
var ESPIPE*: cint
var ESRCH*: cint
var ESTALE*: cint
var ETIME*: cint
var ETIMEDOUT*: cint
var ETXTBSY*: cint
var EWOULDBLOCK*: cint
var EXDEV*: cint
var F_DUPFD*: cint
var F_DUPFD_CLOEXEC*: cint
var F_GETFD*: cint
var F_SETFD*: cint
var F_GETFL*: cint
var F_SETFL*: cint
var F_GETLK*: cint
var F_SETLK*: cint
var F_SETLKW*: cint
var F_GETOWN*: cint
var F_SETOWN*: cint
var FD_CLOEXEC*: cint
var F_RDLCK*: cint
var F_UNLCK*: cint
var F_WRLCK*: cint
var O_CREAT*: cint
var O_EXCL*: cint
var O_NOCTTY*: cint
var O_TRUNC*: cint
var O_APPEND*: cint
var O_DSYNC*: cint
var O_NONBLOCK*: cint
var O_RSYNC*: cint
var O_SYNC*: cint
var O_ACCMODE*: cint
var O_RDONLY*: cint
var O_RDWR*: cint
var O_WRONLY*: cint
var O_CLOEXEC*: cint
var O_DIRECT*: cint
var O_PATH*: cint
var O_NOATIME*: cint
var O_TMPFILE*: cint
var POSIX_FADV_NORMAL*: cint
var POSIX_FADV_SEQUENTIAL*: cint
var POSIX_FADV_RANDOM*: cint
var POSIX_FADV_WILLNEED*: cint
var POSIX_FADV_DONTNEED*: cint
var POSIX_FADV_NOREUSE*: cint
var FE_DIVBYZERO*: cint
var FE_INEXACT*: cint
var FE_INVALID*: cint
var FE_OVERFLOW*: cint
var FE_UNDERFLOW*: cint
var FE_ALL_EXCEPT*: cint
var FE_DOWNWARD*: cint
var FE_TONEAREST*: cint
var FE_TOWARDZERO*: cint
var FE_UPWARD*: cint
var FE_DFL_ENV*: cint
var MM_HARD*: cint
var MM_SOFT*: cint
var MM_FIRM*: cint
var MM_APPL*: cint
var MM_UTIL*: cint
var MM_OPSYS*: cint
var MM_RECOVER*: cint
var MM_NRECOV*: cint
var MM_HALT*: cint
var MM_ERROR*: cint
var MM_WARNING*: cint
var MM_INFO*: cint
var MM_NOSEV*: cint
var MM_PRINT*: cint
var MM_CONSOLE*: cint
var MM_OK*: cint
var MM_NOTOK*: cint
var MM_NOMSG*: cint
var MM_NOCON*: cint
var FNM_NOMATCH*: cint
var FNM_PATHNAME*: cint
var FNM_PERIOD*: cint
var FNM_NOESCAPE*: cint
var FNM_NOSYS*: cint
var FTW_F*: cint
var FTW_D*: cint
var FTW_DNR*: cint
var FTW_DP*: cint
var FTW_NS*: cint
var FTW_SL*: cint
var FTW_SLN*: cint
var FTW_PHYS*: cint
var FTW_MOUNT*: cint
var FTW_DEPTH*: cint
var FTW_CHDIR*: cint
var GLOB_APPEND*: cint
var GLOB_DOOFFS*: cint
var GLOB_ERR*: cint
var GLOB_MARK*: cint
var GLOB_NOCHECK*: cint
var GLOB_NOESCAPE*: cint
var GLOB_NOSORT*: cint
var GLOB_ABORTED*: cint
var GLOB_NOMATCH*: cint
var GLOB_NOSPACE*: cint
var GLOB_NOSYS*: cint
var CODESET*: cint
var D_T_FMT*: cint
var D_FMT*: cint
var T_FMT*: cint
var T_FMT_AMPM*: cint
var AM_STR*: cint
var PM_STR*: cint
var DAY_1*: cint
var DAY_2*: cint
var DAY_3*: cint
var DAY_4*: cint
var DAY_5*: cint
var DAY_6*: cint
var DAY_7*: cint
var ABDAY_1*: cint
var ABDAY_2*: cint
var ABDAY_3*: cint
var ABDAY_4*: cint
var ABDAY_5*: cint
var ABDAY_6*: cint
var ABDAY_7*: cint
var MON_1*: cint
var MON_2*: cint
var MON_3*: cint
var MON_4*: cint
var MON_5*: cint
var MON_6*: cint
var MON_7*: cint
var MON_8*: cint
var MON_9*: cint
var MON_10*: cint
var MON_11*: cint
var MON_12*: cint
var ABMON_1*: cint
var ABMON_2*: cint
var ABMON_3*: cint
var ABMON_4*: cint
var ABMON_5*: cint
var ABMON_6*: cint
var ABMON_7*: cint
var ABMON_8*: cint
var ABMON_9*: cint
var ABMON_10*: cint
var ABMON_11*: cint
var ABMON_12*: cint
var ERA*: cint
var ERA_D_FMT*: cint
var ERA_D_T_FMT*: cint
var ERA_T_FMT*: cint
var ALT_DIGITS*: cint
var RADIXCHAR*: cint
var THOUSEP*: cint
var YESEXPR*: cint
var NOEXPR*: cint
var CRNCYSTR*: cint
var LC_ALL*: cint
var LC_COLLATE*: cint
var LC_CTYPE*: cint
var LC_MESSAGES*: cint
var LC_MONETARY*: cint
var LC_NUMERIC*: cint
var LC_TIME*: cint
var IPPORT_RESERVED*: cint
var HOST_NOT_FOUND*: cint
var NO_DATA*: cint
var NO_RECOVERY*: cint
var TRY_AGAIN*: cint
var AI_PASSIVE*: cint
var AI_CANONNAME*: cint
var AI_NUMERICHOST*: cint
var AI_NUMERICSERV*: cint
var AI_V4MAPPED*: cint
var AI_ALL*: cint
var AI_ADDRCONFIG*: cint
var NI_NOFQDN*: cint
var NI_NUMERICHOST*: cint
var NI_NAMEREQD*: cint
var NI_NUMERICSERV*: cint
var NI_NUMERICSCOPE*: cint
var NI_DGRAM*: cint
var EAI_AGAIN*: cint
var EAI_BADFLAGS*: cint
var EAI_FAIL*: cint
var EAI_FAMILY*: cint
var EAI_MEMORY*: cint
var EAI_NONAME*: cint
var EAI_SERVICE*: cint
var EAI_SOCKTYPE*: cint
var EAI_SYSTEM*: cint
var EAI_OVERFLOW*: cint
var IF_NAMESIZE*: cint
var IPPROTO_IP*: cint
var IPPROTO_IPV6*: cint
var IPPROTO_ICMP*: cint
var IPPROTO_ICMPV6*: cint
var IPPROTO_RAW*: cint
var IPPROTO_TCP*: cint
var IPPROTO_UDP*: cint
var INADDR_ANY*: InAddrScalar
var INADDR_LOOPBACK*: InAddrScalar
var INADDR_BROADCAST*: InAddrScalar
var INET_ADDRSTRLEN*: cint
var INET6_ADDRSTRLEN*: cint
var IPV6_JOIN_GROUP*: cint
var IPV6_LEAVE_GROUP*: cint
var IPV6_MULTICAST_HOPS*: cint
var IPV6_MULTICAST_IF*: cint
var IPV6_MULTICAST_LOOP*: cint
var IPV6_UNICAST_HOPS*: cint
var IPV6_V6ONLY*: cint
var TCP_NODELAY*: cint
var NL_SETD*: cint
var NL_CAT_LOCALE*: cint
var POLLIN*: cshort
var POLLRDNORM*: cshort
var POLLRDBAND*: cshort
var POLLPRI*: cshort
var POLLOUT*: cshort
var POLLWRNORM*: cshort
var POLLWRBAND*: cshort
var POLLERR*: cshort
var POLLHUP*: cshort
var POLLNVAL*: cshort
var PTHREAD_BARRIER_SERIAL_THREAD*: cint
var PTHREAD_CANCEL_ASYNCHRONOUS*: cint
var PTHREAD_CANCEL_ENABLE*: cint
var PTHREAD_CANCEL_DEFERRED*: cint
var PTHREAD_CANCEL_DISABLE*: cint
var PTHREAD_CREATE_DETACHED*: cint
var PTHREAD_CREATE_JOINABLE*: cint
var PTHREAD_EXPLICIT_SCHED*: cint
var PTHREAD_INHERIT_SCHED*: cint
var PTHREAD_MUTEX_DEFAULT*: cint
var PTHREAD_MUTEX_ERRORCHECK*: cint
var PTHREAD_MUTEX_NORMAL*: cint
var PTHREAD_MUTEX_RECURSIVE*: cint
var PTHREAD_PRIO_INHERIT*: cint
var PTHREAD_PRIO_NONE*: cint
var PTHREAD_PRIO_PROTECT*: cint
var PTHREAD_PROCESS_SHARED*: cint
var PTHREAD_PROCESS_PRIVATE*: cint
var PTHREAD_SCOPE_PROCESS*: cint
var PTHREAD_SCOPE_SYSTEM*: cint
var SCHED_FIFO*: cint
var SCHED_RR*: cint
var SCHED_SPORADIC*: cint
var SCHED_OTHER*: cint
var SEM_FAILED*: pointer
var SIGEV_NONE*: cint
var SIGEV_SIGNAL*: cint
var SIGEV_THREAD*: cint
var SIGABRT*: cint
var SIGALRM*: cint
var SIGBUS*: cint
var SIGCHLD*: cint
var SIGCONT*: cint
var SIGFPE*: cint
var SIGHUP*: cint
var SIGILL*: cint
var SIGINT*: cint
var SIGKILL*: cint
var SIGPIPE*: cint
var SIGQUIT*: cint
var SIGSEGV*: cint
var SIGSTOP*: cint
var SIGTERM*: cint
var SIGTSTP*: cint
var SIGTTIN*: cint
var SIGTTOU*: cint
var SIGUSR1*: cint
var SIGUSR2*: cint
var SIGPOLL*: cint
var SIGPROF*: cint
var SIGSYS*: cint
var SIGTRAP*: cint
var SIGURG*: cint
var SIGVTALRM*: cint
var SIGXCPU*: cint
var SIGXFSZ*: cint
var SA_NOCLDSTOP*: cint
var SIG_BLOCK*: cint
var SIG_UNBLOCK*: cint
var SIG_SETMASK*: cint
var SA_ONSTACK*: cint
var SA_RESETHAND*: cint
var SA_RESTART*: cint
var SA_SIGINFO*: cint
var SA_NOCLDWAIT*: cint
var SA_NODEFER*: cint
var SS_ONSTACK*: cint
var SS_DISABLE*: cint
var MINSIGSTKSZ*: cint
var SIGSTKSZ*: cint
var SIG_HOLD*: Sighandler
var SIG_DFL*: Sighandler
var SIG_ERR*: Sighandler
var SIG_IGN*: Sighandler
var IPC_CREAT*: cint
var IPC_EXCL*: cint
var IPC_NOWAIT*: cint
var IPC_PRIVATE*: cint
var IPC_RMID*: cint
var IPC_SET*: cint
var IPC_STAT*: cint
var PROT_READ*: cint
var PROT_WRITE*: cint
var PROT_EXEC*: cint
var PROT_NONE*: cint
var MAP_ANONYMOUS*: cint
var MAP_FIXED_NOREPLACE*: cint
var MAP_NORESERVE*: cint
var MAP_SHARED*: cint
var MAP_PRIVATE*: cint
var MAP_FIXED*: cint
var MS_ASYNC*: cint
var MS_SYNC*: cint
var MS_INVALIDATE*: cint
var MCL_CURRENT*: cint
var MCL_FUTURE*: cint
var MAP_FAILED*: pointer
var POSIX_MADV_NORMAL*: cint
var POSIX_MADV_SEQUENTIAL*: cint
var POSIX_MADV_RANDOM*: cint
var POSIX_MADV_WILLNEED*: cint
var POSIX_MADV_DONTNEED*: cint
var POSIX_TYPED_MEM_ALLOCATE*: cint
var POSIX_TYPED_MEM_ALLOCATE_CONTIG*: cint
var POSIX_TYPED_MEM_MAP_ALLOCATABLE*: cint
var RLIMIT_NOFILE*: cint
var RLIMIT_STACK*: cint
var FD_SETSIZE*: cint
var FD_MAX*: cint
var MSG_CTRUNC*: cint
var MSG_DONTROUTE*: cint
var MSG_EOR*: cint
var MSG_OOB*: cint
var SCM_RIGHTS*: cint
var SO_ACCEPTCONN*: cint
var SO_BINDTODEVICE*: cint
var SO_BROADCAST*: cint
var SO_DEBUG*: cint
var SO_DONTROUTE*: cint
var SO_ERROR*: cint
var SO_KEEPALIVE*: cint
var SO_LINGER*: cint
var SO_OOBINLINE*: cint
var SO_RCVBUF*: cint
var SO_RCVLOWAT*: cint
var SO_RCVTIMEO*: cint
var SO_REUSEADDR*: cint
var SO_SNDBUF*: cint
var SO_SNDLOWAT*: cint
var SO_SNDTIMEO*: cint
var SO_TYPE*: cint
var SOCK_DGRAM*: cint
var SOCK_RAW*: cint
var SOMAXCONN*: cint
var SOCK_SEQPACKET*: cint
var SOCK_STREAM*: cint
var SOL_SOCKET*: cint
var MSG_PEEK*: cint
var MSG_TRUNC*: cint
var MSG_WAITALL*: cint
var AF_INET*: cint
var AF_INET6*: cint
var AF_UNIX*: cint
var AF_UNSPEC*: cint
var SHUT_RD*: cint
var SHUT_RDWR*: cint
var SHUT_WR*: cint
var S_IFBLK*: cint
var S_IFCHR*: cint
var S_IFDIR*: cint
var S_IFIFO*: cint
var S_IFLNK*: cint
var S_IFMT*: cint
var S_IFREG*: cint
var S_IFSOCK*: cint
var S_IRGRP*: cint
var S_IROTH*: cint
var S_IRUSR*: cint
var S_IRWXG*: cint
var S_IRWXO*: cint
var S_IRWXU*: cint
var S_ISGID*: cint
var S_ISUID*: cint
var S_ISVTX*: cint
var S_IWGRP*: cint
var S_IWOTH*: cint
var S_IWUSR*: cint
var S_IXGRP*: cint
var S_IXOTH*: cint
var S_IXUSR*: cint
var ST_RDONLY*: cint
var ST_NOSUID*: cint
var WNOHANG*: cint
var WUNTRACED*: cint
var WEXITED*: cint
var WSTOPPED*: cint
var WCONTINUED*: cint
var WNOWAIT*: cint
var P_ALL*: cint
var P_PID*: cint
var P_PGID*: cint
var POSIX_SPAWN_RESETIDS*: cint
var POSIX_SPAWN_SETPGROUP*: cint
var POSIX_SPAWN_SETSCHEDPARAM*: cint
var POSIX_SPAWN_SETSCHEDULER*: cint
var POSIX_SPAWN_SETSIGDEF*: cint
var POSIX_SPAWN_SETSIGMASK*: cint
var IOFBF*: cint
var IONBF*: cint
var CLOCKS_PER_SEC*: clong
var CLOCK_PROCESS_CPUTIME_ID*: cint
var CLOCK_THREAD_CPUTIME_ID*: cint
var CLOCK_REALTIME*: cint
var TIMER_ABSTIME*: cint
var CLOCK_MONOTONIC*: cint
var POSIX_ASYNC_IO*: cint
var POSIX_PRIO_IO*: cint
var POSIX_SYNC_IO*: cint
var F_OK*: cint
var R_OK*: cint
var W_OK*: cint
var X_OK*: cint
var CS_PATH*: cint
var CS_POSIX_V6_ILP32_OFF32_CFLAGS*: cint
var CS_POSIX_V6_ILP32_OFF32_LDFLAGS*: cint
var CS_POSIX_V6_ILP32_OFF32_LIBS*: cint
var CS_POSIX_V6_ILP32_OFFBIG_CFLAGS*: cint
var CS_POSIX_V6_ILP32_OFFBIG_LDFLAGS*: cint
var CS_POSIX_V6_ILP32_OFFBIG_LIBS*: cint
var CS_POSIX_V6_LP64_OFF64_CFLAGS*: cint
var CS_POSIX_V6_LP64_OFF64_LDFLAGS*: cint
var CS_POSIX_V6_LP64_OFF64_LIBS*: cint
var CS_POSIX_V6_LPBIG_OFFBIG_CFLAGS*: cint
var CS_POSIX_V6_LPBIG_OFFBIG_LDFLAGS*: cint
var CS_POSIX_V6_LPBIG_OFFBIG_LIBS*: cint
var CS_POSIX_V6_WIDTH_RESTRICTED_ENVS*: cint
var F_LOCK*: cint
var F_TEST*: cint
var F_TLOCK*: cint
var F_ULOCK*: cint
var PC_2_SYMLINKS*: cint
var PC_ALLOC_SIZE_MIN*: cint
var PC_ASYNC_IO*: cint
var PC_CHOWN_RESTRICTED*: cint
var PC_FILESIZEBITS*: cint
var PC_LINK_MAX*: cint
var PC_MAX_CANON*: cint
var PC_MAX_INPUT*: cint
var PC_NAME_MAX*: cint
var PC_NO_TRUNC*: cint
var PC_PATH_MAX*: cint
var PC_PIPE_BUF*: cint
var PC_PRIO_IO*: cint
var PC_REC_INCR_XFER_SIZE*: cint
var PC_REC_MIN_XFER_SIZE*: cint
var PC_REC_XFER_ALIGN*: cint
var PC_SYMLINK_MAX*: cint
var PC_SYNC_IO*: cint
var PC_VDISABLE*: cint
var SC_2_C_BIND*: cint
var SC_2_C_DEV*: cint
var SC_2_CHAR_TERM*: cint
var SC_2_FORT_DEV*: cint
var SC_2_FORT_RUN*: cint
var SC_2_LOCALEDEF*: cint
var SC_2_PBS*: cint
var SC_2_PBS_ACCOUNTING*: cint
var SC_2_PBS_CHECKPOINT*: cint
var SC_2_PBS_LOCATE*: cint
var SC_2_PBS_MESSAGE*: cint
var SC_2_PBS_TRACK*: cint
var SC_2_SW_DEV*: cint
var SC_2_UPE*: cint
var SC_2_VERSION*: cint
var SC_ADVISORY_INFO*: cint
var SC_AIO_LISTIO_MAX*: cint
var SC_AIO_MAX*: cint
var SC_AIO_PRIO_DELTA_MAX*: cint
var SC_ARG_MAX*: cint
var SC_ASYNCHRONOUS_IO*: cint
var SC_ATEXIT_MAX*: cint
var SC_BARRIERS*: cint
var SC_BC_BASE_MAX*: cint
var SC_BC_DIM_MAX*: cint
var SC_BC_SCALE_MAX*: cint
var SC_BC_STRING_MAX*: cint
var SC_CHILD_MAX*: cint
var SC_CLK_TCK*: cint
var SC_CLOCK_SELECTION*: cint
var SC_COLL_WEIGHTS_MAX*: cint
var SC_CPUTIME*: cint
var SC_DELAYTIMER_MAX*: cint
var SC_EXPR_NEST_MAX*: cint
var SC_FSYNC*: cint
var SC_GETGR_R_SIZE_MAX*: cint
var SC_GETPW_R_SIZE_MAX*: cint
var SC_HOST_NAME_MAX*: cint
var SC_IOV_MAX*: cint
var SC_IPV6*: cint
var SC_JOB_CONTROL*: cint
var SC_LINE_MAX*: cint
var SC_LOGIN_NAME_MAX*: cint
var SC_MAPPED_FILES*: cint
var SC_MEMLOCK*: cint
var SC_MEMLOCK_RANGE*: cint
var SC_MEMORY_PROTECTION*: cint
var SC_MESSAGE_PASSING*: cint
var SC_MONOTONIC_CLOCK*: cint
var SC_MQ_OPEN_MAX*: cint
var SC_MQ_PRIO_MAX*: cint
var SC_NGROUPS_MAX*: cint
var SC_OPEN_MAX*: cint
var SC_PAGESIZE*: cint
var SC_PRIORITIZED_IO*: cint
var SC_PRIORITY_SCHEDULING*: cint
var SC_RAW_SOCKETS*: cint
var SC_RE_DUP_MAX*: cint
var SC_READER_WRITER_LOCKS*: cint
var SC_REALTIME_SIGNALS*: cint
var SC_REGEXP*: cint
var SC_RTSIG_MAX*: cint
var SC_SAVED_IDS*: cint
var SC_SEM_NSEMS_MAX*: cint
var SC_SEM_VALUE_MAX*: cint
var SC_SEMAPHORES*: cint
var SC_SHARED_MEMORY_OBJECTS*: cint
var SC_SHELL*: cint
var SC_SIGQUEUE_MAX*: cint
var SC_SPAWN*: cint
var SC_SPIN_LOCKS*: cint
var SC_SPORADIC_SERVER*: cint
var SC_SS_REPL_MAX*: cint
var SC_STREAM_MAX*: cint
var SC_SYMLOOP_MAX*: cint
var SC_SYNCHRONIZED_IO*: cint
var SC_THREAD_ATTR_STACKADDR*: cint
var SC_THREAD_ATTR_STACKSIZE*: cint
var SC_THREAD_CPUTIME*: cint
var SC_THREAD_DESTRUCTOR_ITERATIONS*: cint
var SC_THREAD_KEYS_MAX*: cint
var SC_THREAD_PRIO_INHERIT*: cint
var SC_THREAD_PRIO_PROTECT*: cint
var SC_THREAD_PRIORITY_SCHEDULING*: cint
var SC_THREAD_PROCESS_SHARED*: cint
var SC_THREAD_SAFE_FUNCTIONS*: cint
var SC_THREAD_SPORADIC_SERVER*: cint
var SC_THREAD_STACK_MIN*: cint
var SC_THREAD_THREADS_MAX*: cint
var SC_THREADS*: cint
var SC_TIMEOUTS*: cint
var SC_TIMER_MAX*: cint
var SC_TIMERS*: cint
var SC_TRACE*: cint
var SC_TRACE_EVENT_FILTER*: cint
var SC_TRACE_EVENT_NAME_MAX*: cint
var SC_TRACE_INHERIT*: cint
var SC_TRACE_LOG*: cint
var SC_TRACE_NAME_MAX*: cint
var SC_TRACE_SYS_MAX*: cint
var SC_TRACE_USER_EVENT_MAX*: cint
var SC_TTY_NAME_MAX*: cint
var SC_TYPED_MEMORY_OBJECTS*: cint
var SC_TZNAME_MAX*: cint
var SC_V6_ILP32_OFF32*: cint
var SC_V6_ILP32_OFFBIG*: cint
var SC_V6_LP64_OFF64*: cint
var SC_V6_LPBIG_OFFBIG*: cint
var SC_VERSION*: cint
var SC_XBS5_ILP32_OFF32*: cint
var SC_XBS5_ILP32_OFFBIG*: cint
var SC_XBS5_LP64_OFF64*: cint
var SC_XBS5_LPBIG_OFFBIG*: cint
var SC_XOPEN_CRYPT*: cint
var SC_XOPEN_ENH_I18N*: cint
var SC_XOPEN_LEGACY*: cint
var SC_XOPEN_REALTIME*: cint
var SC_XOPEN_REALTIME_THREADS*: cint
var SC_XOPEN_SHM*: cint
var SC_XOPEN_STREAMS*: cint
var SC_XOPEN_UNIX*: cint
var SC_XOPEN_VERSION*: cint
var SC_NPROCESSORS_ONLN*: cint
var SEEK_SET*: cint
var SEEK_CUR*: cint
var SEEK_END*: cint
var NEPOLL_MAX*: cint
var MAP_POPULATE*: cint
const SO_REUSEPORT* = cint(0x0200)
var SO_REUSEPORT*: cint
var SOCK_CLOEXEC*: cint
var MSG_NOSIGNAL*: cint
const POSIX_SPAWN_USEVFORK* = cint(0)
const MSG_NOSIGNAL* = 0'i32
var SO_NOSIGPIPE*: cint
const SIGKILLTHR* = 21
const POSIX_SPAWN_USEVFORK* = cint(0x40)
proc si_pid*(info: SigInfo): Pid
const EADDRINUSE* = cint(112)
const EADDRNOTAVAIL* = cint(125)
const EAFNOSUPPORT* = cint(106)
const EALREADY* = cint(120)
const EBADMSG* = cint(77)
const ECANCELED* = cint(140)
const ECONNABORTED* = cint(113)
const EDEADLK* = cint(45)
const EDESTADDRREQ* = cint(121)
const EDQUOT* = cint(132)
const EHOSTUNREACH* = cint(118)
const EIDRM* = cint(36)
const EILSEQ* = cint(138)
const EINPROGRESS* = cint(119)
const EISCONN* = cint(127)
const ELOOP* = cint(92)
const EMSGSIZE* = cint(122)
const EMULTIHOP* = cint(74)
const ENAMETOOLONG* = cint(91)
const ENETDOWN* = cint(115)
const ENETRESET* = cint(126)
const ENETUNREACH* = cint(114)
const ENOLCK* = cint(46)
const ENOMSG* = cint(35)
const ENOPROTOOPT* = cint(109)
const ENOSYS* = cint(88)
const ENOTCONN* = cint(128)
const ENOTEMPTY* = cint(90)
const ENOTSOCK* = cint(108)
const ENOTSUP* = cint(134)
const EOVERFLOW* = cint(139)
const EPROTONOSUPPORT* = cint(123)
const EPROTOTYPE* = cint(107)
const ESTALE* = cint(133)
const ETIMEDOUT* = cint(116)
const F_GETLK* = cint(7)
const F_SETLK* = cint(8)
const F_SETLKW* = cint(9)
const F_GETOWN* = cint(5)
const F_SETOWN* = cint(6)
const F_RDLCK* = cint(1)
const F_UNLCK* = cint(3)
const F_WRLCK* = cint(2)
const O_CREAT* = cint(512)
const O_EXCL* = cint(2048)
const O_NOCTTY* = cint(32768)
const O_TRUNC* = cint(1024)
const O_APPEND* = cint(8)
const O_NONBLOCK* = cint(16384)
const O_SYNC* = cint(8192)
const FNM_PATHNAME* = cint(2)
const FNM_NOESCAPE* = cint(1)
const GLOB_APPEND* = cint(1)
const GLOB_DOOFFS* = cint(2)
const GLOB_ERR* = cint(4)
const GLOB_MARK* = cint(8)
const GLOB_NOSORT* = cint(32)
const GLOB_NOSPACE* = cint(-1)
const CODESET* = cint(0)
const D_T_FMT* = cint(1)
const D_FMT* = cint(2)
const T_FMT* = cint(3)
const T_FMT_AMPM* = cint(4)
const AM_STR* = cint(5)
const PM_STR* = cint(6)
const DAY_1* = cint(7)
const DAY_2* = cint(8)
const DAY_3* = cint(9)
const DAY_4* = cint(10)
const DAY_5* = cint(11)
const DAY_6* = cint(12)
const DAY_7* = cint(13)
const ABDAY_1* = cint(14)
const ABDAY_2* = cint(15)
const ABDAY_3* = cint(16)
const ABDAY_4* = cint(17)
const ABDAY_5* = cint(18)
const ABDAY_6* = cint(19)
const ABDAY_7* = cint(20)
const MON_1* = cint(21)
const MON_2* = cint(22)
const MON_3* = cint(23)
const MON_4* = cint(24)
const MON_5* = cint(25)
const MON_6* = cint(26)
const MON_7* = cint(27)
const MON_8* = cint(28)
const MON_9* = cint(29)
const MON_10* = cint(30)
const MON_11* = cint(31)
const MON_12* = cint(32)
const ABMON_1* = cint(33)
const ABMON_2* = cint(34)
const ABMON_3* = cint(35)
const ABMON_4* = cint(36)
const ABMON_5* = cint(37)
const ABMON_6* = cint(38)
const ABMON_7* = cint(39)
const ABMON_8* = cint(40)
const ABMON_9* = cint(41)
const ABMON_10* = cint(42)
const ABMON_11* = cint(43)
const ABMON_12* = cint(44)
const ERA* = cint(45)
const ERA_D_FMT* = cint(46)
const ERA_D_T_FMT* = cint(47)
const ERA_T_FMT* = cint(48)
const ALT_DIGITS* = cint(49)
const RADIXCHAR* = cint(50)
const THOUSEP* = cint(51)
const YESEXPR* = cint(52)
const NOEXPR* = cint(53)
const CRNCYSTR* = cint(56)
const LC_ALL* = cint(0)
const LC_COLLATE* = cint(1)
const LC_CTYPE* = cint(2)
const LC_MESSAGES* = cint(6)
const LC_MONETARY* = cint(3)
const LC_NUMERIC* = cint(4)
const LC_TIME* = cint(5)
const AI_NUMERICSERV* = cint(8)
const AI_V4MAPPED* = cint(2048)
const AI_ALL* = cint(256)
const AI_ADDRCONFIG* = cint(1024)
const NI_NOFQDN* = cint(1)
const NI_NUMERICHOST* = cint(2)
const NI_NAMEREQD* = cint(4)
const NI_NUMERICSERV* = cint(8)
const NI_NUMERICSCOPE* = cint(32)
const EAI_AGAIN* = cint(2)
const EAI_BADFLAGS* = cint(3)
const EAI_FAIL* = cint(4)
const EAI_FAMILY* = cint(5)
const EAI_MEMORY* = cint(6)
const EAI_NONAME* = cint(8)
const EAI_SERVICE* = cint(9)
const EAI_SOCKTYPE* = cint(10)
const EAI_SYSTEM* = cint(11)
const EAI_OVERFLOW* = cint(14)
const IPV6_JOIN_GROUP* = cint(12)
const IPV6_LEAVE_GROUP* = cint(13)
const IPV6_MULTICAST_HOPS* = cint(10)
const IPV6_MULTICAST_IF* = cint(9)
const IPV6_MULTICAST_LOOP* = cint(11)
const IPV6_UNICAST_HOPS* = cint(4)
const IPV6_V6ONLY* = cint(27)
const POLLWRNORM* = cshort(4)
const POLLWRBAND* = cshort(256)
const PTHREAD_CREATE_DETACHED* = cint(0)
const PTHREAD_CREATE_JOINABLE* = cint(1)
const PTHREAD_EXPLICIT_SCHED* = cint(2)
const PTHREAD_INHERIT_SCHED* = cint(1)
const PTHREAD_SCOPE_PROCESS* = cint(0)
const PTHREAD_SCOPE_SYSTEM* = cint(1)
const SIGEV_SIGNAL* = cint(2)
const SIGEV_THREAD* = cint(3)
const SIGBUS* = cint(10)
const SIGCHLD* = cint(20)
const SIGCONT* = cint(19)
const SIGSTOP* = cint(17)
const SIGTSTP* = cint(18)
const SIGUSR1* = cint(30)
const SIGUSR2* = cint(31)
const SIGPOLL* = cint(23)
const SIGSYS* = cint(12)
const SIGURG* = cint(16)
const SIG_BLOCK* = cint(1)
const SIG_UNBLOCK* = cint(2)
const SIG_SETMASK* = cint(0)
const FD_SETSIZE* = cint(64)
const MSG_CTRUNC* = cint(32)
const MSG_EOR* = cint(8)
const SO_ACCEPTCONN* = cint(2)
const SO_BROADCAST* = cint(32)
const SO_DONTROUTE* = cint(16)
const SO_ERROR* = cint(4103)
const SO_KEEPALIVE* = cint(8)
const SO_LINGER* = cint(128)
const SO_OOBINLINE* = cint(256)
const SO_RCVBUF* = cint(4098)
const SO_RCVLOWAT* = cint(4100)
const SO_RCVTIMEO* = cint(4102)
const SO_REUSEADDR* = cint(4)
const SO_SNDBUF* = cint(4097)
const SO_SNDLOWAT* = cint(4099)
const SO_SNDTIMEO* = cint(4101)
const SO_TYPE* = cint(4104)
const SOL_SOCKET* = cint(65535)
const SOMAXCONN* = cint(128)
const SO_REUSEPORT* = cint(512)
const MSG_NOSIGNAL* = cint(131072)
const MSG_TRUNC* = cint(16)
const MSG_WAITALL* = cint(64)
const AF_INET6* = cint(28)
const POSIX_SPAWN_SETSCHEDPARAM* = cint(4)
const POSIX_SPAWN_SETSCHEDULER* = cint(8)
const POSIX_SPAWN_SETSIGDEF* = cint(16)
const POSIX_SPAWN_SETSIGMASK* = cint(32)
const CLOCKS_PER_SEC* = clong(100)
const CLOCK_REALTIME* = cint(1)
const TIMER_ABSTIME* = cint(4)
const CLOCK_MONOTONIC* = cint(4)
const PC_2_SYMLINKS* = cint(13)
const PC_ALLOC_SIZE_MIN* = cint(15)
const PC_ASYNC_IO* = cint(9)
const PC_FILESIZEBITS* = cint(12)
const PC_PRIO_IO* = cint(10)
const PC_REC_INCR_XFER_SIZE* = cint(16)
const PC_REC_MIN_XFER_SIZE* = cint(18)
const PC_REC_XFER_ALIGN* = cint(19)
const PC_SYMLINK_MAX* = cint(14)
const PC_SYNC_IO* = cint(11)
const SC_2_C_BIND* = cint(108)
const SC_2_C_DEV* = cint(109)
const SC_2_CHAR_TERM* = cint(107)
const SC_2_FORT_DEV* = cint(110)
const SC_2_FORT_RUN* = cint(111)
const SC_2_LOCALEDEF* = cint(112)
const SC_2_PBS* = cint(113)
const SC_2_PBS_ACCOUNTING* = cint(114)
const SC_2_PBS_CHECKPOINT* = cint(115)
const SC_2_PBS_LOCATE* = cint(116)
const SC_2_PBS_MESSAGE* = cint(117)
const SC_2_PBS_TRACK* = cint(118)
const SC_2_SW_DEV* = cint(119)
const SC_2_UPE* = cint(120)
const SC_2_VERSION* = cint(121)
const SC_ADVISORY_INFO* = cint(54)
const SC_AIO_LISTIO_MAX* = cint(34)
const SC_AIO_MAX* = cint(35)
const SC_AIO_PRIO_DELTA_MAX* = cint(36)
const SC_ASYNCHRONOUS_IO* = cint(21)
const SC_ATEXIT_MAX* = cint(55)
const SC_BARRIERS* = cint(56)
const SC_BC_BASE_MAX* = cint(57)
const SC_BC_DIM_MAX* = cint(58)
const SC_BC_SCALE_MAX* = cint(59)
const SC_BC_STRING_MAX* = cint(60)
const SC_CLOCK_SELECTION* = cint(61)
const SC_COLL_WEIGHTS_MAX* = cint(62)
const SC_CPUTIME* = cint(63)
const SC_DELAYTIMER_MAX* = cint(37)
const SC_EXPR_NEST_MAX* = cint(64)
const SC_FSYNC* = cint(22)
const SC_GETGR_R_SIZE_MAX* = cint(50)
const SC_GETPW_R_SIZE_MAX* = cint(51)
const SC_HOST_NAME_MAX* = cint(65)
const SC_IOV_MAX* = cint(66)
const SC_IPV6* = cint(67)
const SC_JOB_CONTROL* = cint(5)
const SC_LINE_MAX* = cint(68)
const SC_LOGIN_NAME_MAX* = cint(52)
const SC_MAPPED_FILES* = cint(23)
const SC_MEMLOCK* = cint(24)
const SC_MEMLOCK_RANGE* = cint(25)
const SC_MEMORY_PROTECTION* = cint(26)
const SC_MESSAGE_PASSING* = cint(27)
const SC_MONOTONIC_CLOCK* = cint(69)
const SC_MQ_OPEN_MAX* = cint(13)
const SC_MQ_PRIO_MAX* = cint(14)
const SC_PAGE_SIZE* = cint(8)
const SC_PRIORITIZED_IO* = cint(28)
const SC_PRIORITY_SCHEDULING* = cint(101)
const SC_RAW_SOCKETS* = cint(70)
const SC_RE_DUP_MAX* = cint(73)
const SC_READER_WRITER_LOCKS* = cint(71)
const SC_REALTIME_SIGNALS* = cint(29)
const SC_REGEXP* = cint(72)
const SC_RTSIG_MAX* = cint(15)
const SC_SAVED_IDS* = cint(6)
const SC_SEM_NSEMS_MAX* = cint(16)
const SC_SEM_VALUE_MAX* = cint(17)
const SC_SEMAPHORES* = cint(30)
const SC_SHARED_MEMORY_OBJECTS* = cint(31)
const SC_SHELL* = cint(74)
const SC_SIGQUEUE_MAX* = cint(18)
const SC_SPAWN* = cint(75)
const SC_SPIN_LOCKS* = cint(76)
const SC_SPORADIC_SERVER* = cint(77)
const SC_SS_REPL_MAX* = cint(78)
const SC_STREAM_MAX* = cint(100)
const SC_SYMLOOP_MAX* = cint(79)
const SC_SYNCHRONIZED_IO* = cint(32)
const SC_THREAD_ATTR_STACKADDR* = cint(43)
const SC_THREAD_ATTR_STACKSIZE* = cint(44)
const SC_THREAD_CPUTIME* = cint(80)
const SC_THREAD_DESTRUCTOR_ITERATIONS* = cint(53)
const SC_THREAD_KEYS_MAX* = cint(38)
const SC_THREAD_PRIO_INHERIT* = cint(46)
const SC_THREAD_PRIO_PROTECT* = cint(47)
const SC_THREAD_PRIORITY_SCHEDULING* = cint(45)
const SC_THREAD_PROCESS_SHARED* = cint(48)
const SC_THREAD_SAFE_FUNCTIONS* = cint(49)
const SC_THREAD_SPORADIC_SERVER* = cint(81)
const SC_THREAD_STACK_MIN* = cint(39)
const SC_THREAD_THREADS_MAX* = cint(40)
const SC_THREADS* = cint(42)
const SC_TIMEOUTS* = cint(82)
const SC_TIMER_MAX* = cint(19)
const SC_TIMERS* = cint(33)
const SC_TRACE* = cint(83)
const SC_TRACE_EVENT_FILTER* = cint(84)
const SC_TRACE_EVENT_NAME_MAX* = cint(85)
const SC_TRACE_INHERIT* = cint(86)
const SC_TRACE_LOG* = cint(87)
const SC_TRACE_NAME_MAX* = cint(88)
const SC_TRACE_SYS_MAX* = cint(89)
const SC_TRACE_USER_EVENT_MAX* = cint(90)
const SC_TTY_NAME_MAX* = cint(41)
const SC_TYPED_MEMORY_OBJECTS* = cint(91)
const SC_TZNAME_MAX* = cint(20)
const SC_V6_ILP32_OFF32* = cint(92)
const SC_V6_ILP32_OFFBIG* = cint(93)
const SC_V6_LP64_OFF64* = cint(94)
const SC_V6_LPBIG_OFFBIG* = cint(95)
const SC_VERSION* = cint(7)
const SC_XBS5_ILP32_OFF32* = cint(92)
const SC_XBS5_ILP32_OFFBIG* = cint(93)
const SC_XBS5_LP64_OFF64* = cint(94)
const SC_XBS5_LPBIG_OFFBIG* = cint(95)
const SC_XOPEN_CRYPT* = cint(96)
const SC_XOPEN_ENH_I18N* = cint(97)
const SC_XOPEN_LEGACY* = cint(98)
const SC_XOPEN_REALTIME* = cint(99)
const SC_XOPEN_REALTIME_THREADS* = cint(102)
const SC_XOPEN_SHM* = cint(103)
const SC_XOPEN_STREAMS* = cint(104)
const SC_XOPEN_UNIX* = cint(105)
const SC_XOPEN_VERSION* = cint(106)
const SC_NPROCESSORS_ONLN* = cint(10)
const Sockaddr_un_path_length* = 126
const Sockaddr_max_length* = 255
const Sockaddr_max_length* = 24
const Sockaddr_max_length* = 20
const Sockaddr_max_length* = 8
const Sockaddr_un_path_length* = Sockaddr_max_length
const Sockaddr_max_length* = 14
var LWIP_DNS_API_DECLARE_H_ERRNO*: cint
var LWIP_DNS_API_DEFINE_ERRORS*: cint
var LWIP_DNS_API_DEFINE_FLAGS*: cint
var LWIP_DNS_API_DECLARE_STRUCTS*: cint
var NETDB_ELEM_SIZE*: cint
var ENABLE_LOOPBACK*: cint
var NETIF_MAX_HWADDR_LEN*: cint
var NETIF_NAMESIZE*: cint
var NETIF_FLAG_UP*: cint
var NETIF_FLAG_BROADCAST*: cint
var NETIF_FLAG_LINK_UP*: cint
var NETIF_FLAG_ETHARP*: cint
var NETIF_FLAG_ETHERNET*: cint
var NETIF_FLAG_IGMP*: cint
var NETIF_FLAG_MLD6*: cint
var NETIF_FLAG_GARP*: cint
var NETIF_CHECKSUM_GEN_IP*: cint
var NETIF_CHECKSUM_GEN_UDP*: cint
var NETIF_CHECKSUM_GEN_TCP*: cint
var NETIF_CHECKSUM_GEN_ICMP*: cint
var NETIF_CHECKSUM_GEN_ICMP6*: cint
var NETIF_CHECKSUM_CHECK_IP*: cint
var NETIF_CHECKSUM_CHECK_UDP*: cint
var NETIF_CHECKSUM_CHECK_TCP*: cint
var NETIF_CHECKSUM_CHECK_ICMP*: cint
var NETIF_CHECKSUM_CHECK_ICMP6*: cint
var NETIF_CHECKSUM_ENABLE_ALL*: cint
var NETIF_CHECKSUM_DISABLE_ALL*: cint
var NETIF_ADDR_IDX_MAX*: cint
var LWIP_NETIF_USE_HINTS*: cint
var NETIF_NO_INDEX*: cint
var LWIP_NSC_NONE*: cint
var LWIP_NSC_NETIF_ADDED*: cint
var LWIP_NSC_NETIF_REMOVED*: cint
var LWIP_NSC_LINK_CHANGED*: cint
var LWIP_NSC_STATUS_CHANGED*: cint
var LWIP_NSC_IPV4_ADDRESS_CHANGED*: cint
var LWIP_NSC_IPV4_GATEWAY_CHANGED*: cint
var LWIP_NSC_IPV4_NETMASK_CHANGED*: cint
var LWIP_NSC_IPV4_SETTINGS_CHANGED*: cint
var LWIP_NSC_IPV6_SET*: cint
var LWIP_NSC_IPV6_ADDR_STATE_CHANGED*: cint
const TCP_NODELAY* = 0x01
const TCP_KEEPALIVE* = 0x02
const TCP_KEEPIDLE* = 0x03
const TCP_KEEPINTVL* = 0x04
const TCP_KEEPCNT* = 0x05
var PTHREAD_STACK_MIN*: cint
const MSG_TRUNC* = 0x04
const MSG_CTRUNC* = 0x08
const MSG_PEEK* = 0x01
const MSG_WAITALL* = 0x02
const MSG_OOB* = 0x04
const MSG_DONTWAIT* = 0x08
const MSG_MORE* = 0x10
const AF_UNIX*: cint
const MSG_NOSIGNAL* = 0x20'i32
proc st_atime*(s: Stat): Time
proc st_mtime*(s: Stat): Time
proc st_ctime*(s: Stat): Time
proc st_atim*(s: Stat): Timespec
proc st_mtim*(s: Stat): Timespec
proc st_ctim*(s: Stat): Timespec
proc aio_cancel*(a1: cint, a2: ptr Taiocb): cint
proc aio_error*(a1: ptr Taiocb): cint
proc aio_fsync*(a1: cint, a2: ptr Taiocb): cint
proc aio_read*(a1: ptr Taiocb): cint
proc aio_return*(a1: ptr Taiocb): int
proc aio_suspend*(a1: ptr ptr Taiocb, a2: cint, a3: ptr Timespec): cint
proc aio_write*(a1: ptr Taiocb): cint
proc lio_listio*(a1: cint, a2: ptr ptr Taiocb, a3: cint, a4: ptr SigEvent): cint
proc htonl*(a1: uint32): uint32
proc htons*(a1: uint16): uint16
proc ntohl*(a1: uint32): uint32
proc ntohs*(a1: uint16): uint16
proc inet_addr*(a1: cstring): InAddrT
proc inet_ntoa*(a1: InAddr): cstring
proc inet_ntop*(a1: cint, a2: pointer | ptr InAddr | ptr In6Addr, a3: cstring, a4: int32): cstring
proc inet_pton*(a1: cint, a2: cstring, a3: pointer | ptr InAddr | ptr In6Addr): cint
var in6addr_any*: In6Addr
var in6addr_loopback*: In6Addr
proc IN6ADDR_ANY_INIT*(): In6Addr
proc IN6ADDR_LOOPBACK_INIT*(): In6Addr
proc closedir*(a1: ptr DIR): cint
proc opendir*(a1: cstring): ptr DIR
proc readdir*(a1: ptr DIR): ptr Dirent
proc readdir_r*(a1: ptr DIR, a2: ptr Dirent, a3: ptr ptr Dirent): cint
proc rewinddir*(a1: ptr DIR)
proc seekdir*(a1: ptr DIR, a2: int)
proc telldir*(a1: ptr DIR): int
proc dlclose*(a1: pointer): cint
proc dlerror*(): cstring
proc dlopen*(a1: cstring, a2: cint): pointer
proc dlsym*(a1: pointer, a2: cstring): pointer
proc creat*(a1: cstring, a2: Mode): cint
proc fcntl*(a1: cint | SocketHandle, a2: cint): cint
proc open*(a1: cstring, a2: cint, mode: Mode | cint = 0.Mode): cint
proc posix_fadvise*(a1: cint, a2, a3: Off, a4: cint): cint
proc ftruncate*(a1: cint, a2: Off): cint
proc posix_fallocate*(a1: cint, a2, a3: Off): cint
proc fmtmsg*(a1: int, a2: cstring, a3: cint, a4, a5, a6: cstring): cint
proc fnmatch*(a1, a2: cstring, a3: cint): cint
proc ftw*(a1: cstring, a2: proc(x1: cstring, x2: ptr Stat, x3: cint): cint, a3: cint): cint
proc nftw*(a1: cstring, a2: proc(x1: cstring, x2: ptr Stat, x3: cint, x4: ptr FTW): cint, a3: cint, a4: cint): cint
proc glob*(a1: cstring, a2: cint, a3: proc(x1: cstring, x2: cint): cint, a4: ptr Glob): cint
proc globfree*(a1: ptr Glob)
proc getgrgid*(a1: Gid): ptr Group
proc getgrnam*(a1: cstring): ptr Group
proc getgrgid_r*(a1: Gid, a2: ptr Group, a3: cstring, a4: int, a5: ptr ptr Group): cint
proc getgrnam_r*(a1: cstring, a2: ptr Group, a3: cstring, a4: int, a5: ptr ptr Group): cint
proc getgrent*(): ptr Group
proc endgrent*()
proc setgrent*()
proc iconv_open*(a1, a2: cstring): Iconv
proc iconv*(a1: Iconv, a2: var cstring, a3: var int, a4: var cstring, a5: var int): int
proc iconv_close*(a1: Iconv): cint
proc nl_langinfo*(a1: Nl_item): cstring
proc basename*(a1: cstring): cstring
proc dirname*(a1: cstring): cstring
proc localeconv*(): ptr Lconv
proc setlocale*(a1: cint, a2: cstring): cstring
proc strfmon*(a1: cstring, a2: int, a3: cstring): int
proc mq_notify*(mqdes: Mqd, event: ptr SigEvent): cint
proc mq_open*(name: cstring, flags: cint): Mqd
proc mq_close*(mqdes: Mqd): cint
proc mq_receive*(mqdes: Mqd, buffer: cstring, length: csize_t, priority: var cuint): int
proc mq_timedreceive*(mqdes: Mqd, buffer: cstring, length: csize_t, priority: cuint, timeout: ptr Timespec): int
proc mq_send*(mqdes: Mqd, buffer: cstring, length: csize_t, priority: cuint): cint
proc mq_timedsend*(mqdes: Mqd, buffer: cstring, length: csize_t, priority: cuint, timeout: ptr Timespec): cint
proc mq_getattr*(mqdes: Mqd, attribute: ptr MqAttr): cint
proc mq_setattr*(mqdes: Mqd, newAttribute, oldAttribute: ptr MqAttr): cint
proc mq_unlink*(mqdes: cstring): cint
proc getpwnam*(a1: cstring): ptr Passwd
proc getpwuid*(a1: Uid): ptr Passwd
proc getpwnam_r*(a1: cstring, a2: ptr Passwd, a3: cstring, a4: int, a5: ptr ptr Passwd): cint
proc getpwuid_r*(a1: Uid, a2: ptr Passwd, a3: cstring, a4: int, a5: ptr ptr Passwd): cint
proc endpwent*()
proc getpwent*(): ptr Passwd
proc setpwent*()
proc uname*(a1: var Utsname): cint
proc strerror*(errnum: cint): cstring
proc pthread_atfork*(a1, a2, a3: proc()): cint
proc pthread_attr_destroy*(a1: ptr Pthread_attr): cint
proc pthread_attr_getdetachstate*(a1: ptr Pthread_attr, a2: var cint): cint
proc pthread_attr_getguardsize*(a1: ptr Pthread_attr, a2: var csize_t): cint
proc pthread_attr_getinheritsched*(a1: ptr Pthread_attr, a2: var cint): cint
proc pthread_attr_getschedparam*(a1: ptr Pthread_attr, a2: ptr Sched_param): cint
proc pthread_attr_getschedpolicy*(a1: ptr Pthread_attr, a2: var cint): cint
proc pthread_attr_getscope*(a1: ptr Pthread_attr, a2: var cint): cint
proc pthread_attr_getstack*(a1: ptr Pthread_attr, a2: var pointer, a3: var csize_t): cint
proc pthread_attr_getstackaddr*(a1: ptr Pthread_attr, a2: var pointer): cint
proc pthread_attr_getstacksize*(a1: ptr Pthread_attr, a2: var csize_t): cint
proc pthread_attr_init*(a1: ptr Pthread_attr): cint
proc pthread_attr_setdetachstate*(a1: ptr Pthread_attr, a2: cint): cint
proc pthread_attr_setguardsize*(a1: ptr Pthread_attr, a2: int): cint
proc pthread_attr_setinheritsched*(a1: ptr Pthread_attr, a2: cint): cint
proc pthread_attr_setschedparam*(a1: ptr Pthread_attr, a2: ptr Sched_param): cint
proc pthread_attr_setschedpolicy*(a1: ptr Pthread_attr, a2: cint): cint
proc pthread_attr_setscope*(a1: ptr Pthread_attr, a2: cint): cint
proc pthread_attr_setstack*(a1: ptr Pthread_attr, a2: pointer, a3: int): cint
proc pthread_attr_setstackaddr*(a1: ptr Pthread_attr, a2: pointer): cint
proc pthread_attr_setstacksize*(a1: ptr Pthread_attr, a2: int): cint
proc pthread_barrier_destroy*(a1: ptr Pthread_barrier): cint
proc pthread_barrier_init*(a1: ptr Pthread_barrier, a2: ptr Pthread_barrierattr, a3: cint): cint
proc pthread_barrier_wait*(a1: ptr Pthread_barrier): cint
proc pthread_barrierattr_destroy*(a1: ptr Pthread_barrierattr): cint
proc pthread_barrierattr_getpshared*(a1: ptr Pthread_barrierattr, a2: var cint): cint
proc pthread_barrierattr_init*(a1: ptr Pthread_barrierattr): cint
proc pthread_barrierattr_setpshared*(a1: ptr Pthread_barrierattr, a2: cint): cint
proc pthread_cancel*(a1: Pthread): cint
proc pthread_cleanup_push*(a1: proc(x: pointer), a2: pointer)
proc pthread_cleanup_pop*(a1: cint)
proc pthread_cond_broadcast*(a1: ptr Pthread_cond): cint
proc pthread_cond_destroy*(a1: ptr Pthread_cond): cint
proc pthread_cond_init*(a1: ptr Pthread_cond, a2: ptr Pthread_condattr): cint
proc pthread_cond_signal*(a1: ptr Pthread_cond): cint
proc pthread_cond_timedwait*(a1: ptr Pthread_cond, a2: ptr Pthread_mutex, a3: ptr Timespec): cint
proc pthread_cond_wait*(a1: ptr Pthread_cond, a2: ptr Pthread_mutex): cint
proc pthread_condattr_destroy*(a1: ptr Pthread_condattr): cint
proc pthread_condattr_getclock*(a1: ptr Pthread_condattr, a2: var ClockId): cint
proc pthread_condattr_getpshared*(a1: ptr Pthread_condattr, a2: var cint): cint
proc pthread_condattr_init*(a1: ptr Pthread_condattr): cint
proc pthread_condattr_setclock*(a1: ptr Pthread_condattr, a2: ClockId): cint
proc pthread_condattr_setpshared*(a1: ptr Pthread_condattr, a2: cint): cint
proc pthread_create*(a1: ptr Pthread, a2: ptr Pthread_attr, a3: proc(x: pointer): pointer, a4: pointer): cint
proc pthread_detach*(a1: Pthread): cint
proc pthread_equal*(a1, a2: Pthread): cint
proc pthread_exit*(a1: pointer)
proc pthread_getconcurrency*(): cint
proc pthread_getcpuclockid*(a1: Pthread, a2: var ClockId): cint
proc pthread_getschedparam*(a1: Pthread, a2: var cint, a3: ptr Sched_param): cint
proc pthread_getspecific*(a1: Pthread_key): pointer
proc pthread_join*(a1: Pthread, a2: ptr pointer): cint
proc pthread_key_create*(a1: ptr Pthread_key, a2: proc(x: pointer)): cint
proc pthread_key_delete*(a1: Pthread_key): cint
proc pthread_mutex_destroy*(a1: ptr Pthread_mutex): cint
proc pthread_mutex_getprioceiling*(a1: ptr Pthread_mutex, a2: var cint): cint
proc pthread_mutex_init*(a1: ptr Pthread_mutex, a2: ptr Pthread_mutexattr): cint
proc pthread_mutex_lock*(a1: ptr Pthread_mutex): cint
proc pthread_mutex_setprioceiling*(a1: ptr Pthread_mutex, a2: cint, a3: var cint): cint
proc pthread_mutex_timedlock*(a1: ptr Pthread_mutex, a2: ptr Timespec): cint
proc pthread_mutex_trylock*(a1: ptr Pthread_mutex): cint
proc pthread_mutex_unlock*(a1: ptr Pthread_mutex): cint
proc pthread_mutexattr_destroy*(a1: ptr Pthread_mutexattr): cint
proc pthread_mutexattr_getprioceiling*(a1: ptr Pthread_mutexattr, a2: var cint): cint
proc pthread_mutexattr_getprotocol*(a1: ptr Pthread_mutexattr, a2: var cint): cint
proc pthread_mutexattr_getpshared*(a1: ptr Pthread_mutexattr, a2: var cint): cint
proc pthread_mutexattr_gettype*(a1: ptr Pthread_mutexattr, a2: var cint): cint
proc pthread_mutexattr_init*(a1: ptr Pthread_mutexattr): cint
proc pthread_mutexattr_setprioceiling*(a1: ptr Pthread_mutexattr, a2: cint): cint
proc pthread_mutexattr_setprotocol*(a1: ptr Pthread_mutexattr, a2: cint): cint
proc pthread_mutexattr_setpshared*(a1: ptr Pthread_mutexattr, a2: cint): cint
proc pthread_mutexattr_settype*(a1: ptr Pthread_mutexattr, a2: cint): cint
proc pthread_once*(a1: ptr Pthread_once, a2: proc()): cint
proc pthread_rwlock_destroy*(a1: ptr Pthread_rwlock): cint
proc pthread_rwlock_init*(a1: ptr Pthread_rwlock, a2: ptr Pthread_rwlockattr): cint
proc pthread_rwlock_rdlock*(a1: ptr Pthread_rwlock): cint
proc pthread_rwlock_timedrdlock*(a1: ptr Pthread_rwlock, a2: ptr Timespec): cint
proc pthread_rwlock_timedwrlock*(a1: ptr Pthread_rwlock, a2: ptr Timespec): cint
proc pthread_rwlock_tryrdlock*(a1: ptr Pthread_rwlock): cint
proc pthread_rwlock_trywrlock*(a1: ptr Pthread_rwlock): cint
proc pthread_rwlock_unlock*(a1: ptr Pthread_rwlock): cint
proc pthread_rwlock_wrlock*(a1: ptr Pthread_rwlock): cint
proc pthread_rwlockattr_destroy*(a1: ptr Pthread_rwlockattr): cint
proc pthread_rwlockattr_getpshared*(a1: ptr Pthread_rwlockattr, a2: var cint): cint
proc pthread_rwlockattr_init*(a1: ptr Pthread_rwlockattr): cint
proc pthread_rwlockattr_setpshared*(a1: ptr Pthread_rwlockattr, a2: cint): cint
proc pthread_self*(): Pthread
proc pthread_setcancelstate*(a1: cint, a2: var cint): cint
proc pthread_setcanceltype*(a1: cint, a2: var cint): cint
proc pthread_setconcurrency*(a1: cint): cint
proc pthread_setschedparam*(a1: Pthread, a2: cint, a3: ptr Sched_param): cint
proc pthread_setschedprio*(a1: Pthread, a2: cint): cint
proc pthread_setspecific*(a1: Pthread_key, a2: pointer): cint
proc pthread_spin_destroy*(a1: ptr Pthread_spinlock): cint
proc pthread_spin_init*(a1: ptr Pthread_spinlock, a2: cint): cint
proc pthread_spin_lock*(a1: ptr Pthread_spinlock): cint
proc pthread_spin_trylock*(a1: ptr Pthread_spinlock): cint
proc pthread_spin_unlock*(a1: ptr Pthread_spinlock): cint
proc pthread_testcancel*()
proc exitnow*(code: cint)
proc access*(a1: cstring, a2: cint): cint
proc alarm*(a1: cint): cint
proc chdir*(a1: cstring): cint
proc chown*(a1: cstring, a2: Uid, a3: Gid): cint
proc close*(a1: cint | SocketHandle): cint
proc confstr*(a1: cint, a2: cstring, a3: int): int
proc crypt*(a1, a2: cstring): cstring
proc ctermid*(a1: cstring): cstring
proc dup*(a1: cint): cint
proc dup2*(a1, a2: cint): cint
proc encrypt*(a1: array[0..63, char], a2: cint)
proc execl*(a1, a2: cstring): cint
proc execle*(a1, a2: cstring): cint
proc execlp*(a1, a2: cstring): cint
proc execv*(a1: cstring, a2: cstringArray): cint
proc execve*(a1: cstring, a2, a3: cstringArray): cint
proc execvp*(a1: cstring, a2: cstringArray): cint
proc execvpe*(a1: cstring, a2: cstringArray, a3: cstringArray): cint
proc fchown*(a1: cint, a2: Uid, a3: Gid): cint
proc fchdir*(a1: cint): cint
proc fdatasync*(a1: cint): cint
proc fork*(): Pid
proc fpathconf*(a1, a2: cint): int
proc fsync*(a1: cint): cint
proc getcwd*(a1: cstring, a2: int): cstring
proc getuid*(): Uid
proc geteuid*(): Uid
proc getgid*(): Gid
proc getegid*(): Gid
proc getgroups*(a1: cint, a2: ptr array[0..255, Gid]): cint
proc gethostid*(): int
proc gethostname*(a1: cstring, a2: int): cint
proc getlogin*(): cstring
proc getlogin_r*(a1: cstring, a2: int): cint
proc getopt*(a1: cint, a2: cstringArray, a3: cstring): cint
proc getpgid*(a1: Pid): Pid
proc getpgrp*(): Pid
proc getpid*(): Pid
proc getppid*(): Pid
proc getsid*(a1: Pid): Pid
proc getwd*(a1: cstring): cstring
proc isatty*(a1: cint): cint
proc lchown*(a1: cstring, a2: Uid, a3: Gid): cint
proc link*(a1, a2: cstring): cint
proc lockf*(a1, a2: cint, a3: Off): cint
proc lseek*(a1: cint, a2: Off, a3: cint): Off
proc nice*(a1: cint): cint
proc pathconf*(a1: cstring, a2: cint): int
proc pause*(): cint
proc pclose*(a: CFilePtr): cint
proc pipe*(a: array[0..1, cint]): cint
proc popen*(a1, a2: cstring): CFilePtr
proc pread*(a1: cint, a2: pointer, a3: int, a4: Off): int
proc pwrite*(a1: cint, a2: pointer, a3: int, a4: Off): int
proc read*(a1: cint, a2: pointer, a3: int): int
proc readlink*(a1, a2: cstring, a3: int): int
proc ioctl*(f: cint, device: uint): int
proc rmdir*(a1: cstring): cint
proc setegid*(a1: Gid): cint
proc seteuid*(a1: Uid): cint
proc setgid*(a1: Gid): cint
proc setpgid*(a1, a2: Pid): cint
proc setpgrp*(): Pid
proc setregid*(a1, a2: Gid): cint
proc setreuid*(a1, a2: Uid): cint
proc setsid*(): Pid
proc setuid*(a1: Uid): cint
proc sleep*(a1: cint): cint
proc swab*(a1, a2: pointer, a3: int)
proc symlink*(a1, a2: cstring): cint
proc sync*()
proc sysconf*(a1: cint): int
proc tcgetpgrp*(a1: cint): Pid
proc tcsetpgrp*(a1: cint, a2: Pid): cint
proc truncate*(a1: cstring, a2: Off): cint
proc ttyname*(a1: cint): cstring
proc ttyname_r*(a1: cint, a2: cstring, a3: int): cint
proc ualarm*(a1, a2: Useconds): Useconds
proc unlink*(a1: cstring): cint
proc usleep*(a1: Useconds): cint
proc vfork*(): Pid
proc write*(a1: cint, a2: pointer, a3: int): int
proc sem_close*(a1: ptr Sem): cint
proc sem_destroy*(a1: ptr Sem): cint
proc sem_getvalue*(a1: ptr Sem, a2: var cint): cint
proc sem_init*(a1: ptr Sem, a2: cint, a3: cint): cint
proc sem_open*(a1: cstring, a2: cint): ptr Sem
proc sem_post*(a1: ptr Sem): cint
proc sem_timedwait*(a1: ptr Sem, a2: ptr Timespec): cint
proc sem_trywait*(a1: ptr Sem): cint
proc sem_unlink*(a1: cstring): cint
proc sem_wait*(a1: ptr Sem): cint
proc ftok*(a1: cstring, a2: cint): Key
proc statvfs*(a1: cstring, a2: var Statvfs): cint
proc fstatvfs*(a1: cint, a2: var Statvfs): cint
proc chmod*(a1: cstring, a2: Mode): cint
proc lchmod*(a1: cstring, a2: Mode): cint
proc fchmod*(a1: cint, a2: Mode): cint
proc fstat*(a1: cint, a2: var Stat): cint
proc lstat*(a1: cstring, a2: var Stat): cint
proc mkdir*(a1: cstring, a2: Mode): cint
proc mkfifo*(a1: cstring, a2: Mode): cint
proc mknod*(a1: cstring, a2: Mode, a3: Dev): cint
proc stat*(a1: cstring, a2: var Stat): cint
proc umask*(a1: Mode): Mode
proc S_ISBLK*(m: Mode): bool
proc S_ISCHR*(m: Mode): bool
proc S_ISDIR*(m: Mode): bool
proc S_ISFIFO*(m: Mode): bool
proc S_ISREG*(m: Mode): bool
proc S_ISLNK*(m: Mode): bool
proc S_ISSOCK*(m: Mode): bool
proc S_TYPEISMQ*(buf: var Stat): bool
proc S_TYPEISSEM*(buf: var Stat): bool
proc S_TYPEISSHM*(buf: var Stat): bool
proc S_TYPEISTMO*(buf: var Stat): bool
proc mlock*(a1: pointer, a2: int): cint
proc mlockall*(a1: cint): cint
proc mmap*(a1: pointer, a2: int, a3, a4, a5: cint, a6: Off): pointer
proc mprotect*(a1: pointer, a2: int, a3: cint): cint
proc msync*(a1: pointer, a2: int, a3: cint): cint
proc munlock*(a1: pointer, a2: int): cint
proc munlockall*(): cint
proc munmap*(a1: pointer, a2: int): cint
proc posix_madvise*(a1: pointer, a2: int, a3: cint): cint
proc posix_mem_offset*(a1: pointer, a2: int, a3: var Off, a4: var int, a5: var cint): cint
proc posix_typed_mem_get_info*(a1: cint, a2: var Posix_typed_mem_info): cint
proc posix_typed_mem_open*(a1: cstring, a2, a3: cint): cint
proc shm_open*(a1: cstring, a2: cint, a3: Mode): cint
proc shm_unlink*(a1: cstring): cint
proc asctime*(a1: var Tm): cstring
proc asctime_r*(a1: var Tm, a2: cstring): cstring
proc clock*(): Clock
proc clock_getcpuclockid*(a1: Pid, a2: var ClockId): cint
proc clock_getres*(a1: ClockId, a2: var Timespec): cint
proc clock_gettime*(a1: ClockId, a2: var Timespec): cint
proc clock_nanosleep*(a1: ClockId, a2: cint, a3: var Timespec, a4: var Timespec): cint
proc clock_settime*(a1: ClockId, a2: var Timespec): cint
proc `==`*(a, b: Time): bool
proc `-`*(a, b: Time): Time
proc ctime*(a1: var Time): cstring
proc ctime_r*(a1: var Time, a2: cstring): cstring
proc difftime*(a1, a2: Time): cdouble
proc getdate*(a1: cstring): ptr Tm
proc gmtime*(a1: var Time): ptr Tm
proc gmtime_r*(a1: var Time, a2: var Tm): ptr Tm
proc localtime*(a1: var Time): ptr Tm
proc localtime_r*(a1: var Time, a2: var Tm): ptr Tm
proc mktime*(a1: var Tm): Time
proc timegm*(a1: var Tm): Time
proc nanosleep*(a1, a2: var Timespec): cint
proc strftime*(a1: cstring, a2: int, a3: cstring, a4: var Tm): int
proc strptime*(a1, a2: cstring, a3: var Tm): cstring
proc time*(a1: var Time): Time
proc timer_create*(a1: ClockId, a2: var SigEvent, a3: var Timer): cint
proc timer_delete*(a1: Timer): cint
proc timer_gettime*(a1: Timer, a2: var Itimerspec): cint
proc timer_getoverrun*(a1: Timer): cint
proc timer_settime*(a1: Timer, a2: cint, a3: var Itimerspec, a4: var Itimerspec): cint
proc tzset*()
proc wait*(a1: ptr cint): Pid
proc waitid*(a1: cint, a2: Id, a3: var SigInfo, a4: cint): cint
proc waitpid*(a1: Pid, a2: var cint, a3: cint): Pid
type Rusage* = object
    ru_utime*, ru_stime*: Timeval
    ru_maxrss*, ru_ixrss*, ru_idrss*, ru_isrss*, ru_minflt*, ru_majflt*, ru_nswap*, ru_inblock*, ru_oublock*, ru_msgsnd*, ru_msgrcv*, ru_nsignals*, ru_nvcsw*, ru_nivcsw*: clong
proc wait4*(pid: Pid, status: ptr cint, options: cint, rusage: ptr Rusage): Pid
const RUSAGE_SELF* = cint(0)
const RUSAGE_CHILDREN* = cint(-1)
const RUSAGE_THREAD* = cint(1)
proc getrusage*(who: cint, rusage: ptr Rusage): cint
proc kill*(a1: Pid, a2: cint): cint
proc killpg*(a1: Pid, a2: cint): cint
proc pthread_kill*(a1: Pthread, a2: cint): cint
proc pthread_sigmask*(a1: cint, a2, a3: var Sigset): cint
proc `raise`*(a1: cint): cint
proc sigaction*(a1: cint, a2, a3: var Sigaction): cint
proc sigaction*(a1: cint, a2: var Sigaction; a3: ptr Sigaction = nil): cint
proc sigaddset*(a1: var Sigset, a2: cint): cint
proc sigaltstack*(a1, a2: var Stack): cint
proc sigdelset*(a1: var Sigset, a2: cint): cint
proc sigemptyset*(a1: var Sigset): cint
proc sigfillset*(a1: var Sigset): cint
proc sighold*(a1: cint): cint
proc sigignore*(a1: cint): cint
proc siginterrupt*(a1, a2: cint): cint
proc sigismember*(a1: var Sigset, a2: cint): cint
proc signal*(a1: cint, a2: Sighandler): Sighandler
proc sigpause*(a1: cint): cint
proc sigpending*(a1: var Sigset): cint
proc sigprocmask*(a1: cint, a2, a3: var Sigset): cint
proc sigqueue*(a1: Pid, a2: cint, a3: SigVal): cint
proc sigrelse*(a1: cint): cint
proc sigset*(a1: int, a2: proc(x: cint))
proc sigsuspend*(a1: var Sigset): cint
proc sigtimedwait*(a1: var Sigset, a2: var SigInfo, a3: var Timespec): cint
proc sigwait*(a1: var Sigset, a2: var cint): cint
proc sigwaitinfo*(a1: var Sigset, a2: var SigInfo): cint
proc catclose*(a1: Nl_catd): cint
proc catgets*(a1: Nl_catd, a2, a3: cint, a4: cstring): cstring
proc catopen*(a1: cstring, a2: cint): Nl_catd
proc sched_get_priority_max*(a1: cint): cint
proc sched_get_priority_min*(a1: cint): cint
proc sched_getparam*(a1: Pid, a2: var Sched_param): cint
proc sched_getscheduler*(a1: Pid): cint
proc sched_rr_get_interval*(a1: Pid, a2: var Timespec): cint
proc sched_setparam*(a1: Pid, a2: var Sched_param): cint
proc sched_setscheduler*(a1: Pid, a2: cint, a3: var Sched_param): cint
proc sched_yield*(): cint
proc hstrerror*(herrnum: cint): cstring
proc FD_CLR*(a1: cint, a2: var TFdSet)
proc FD_ISSET*(a1: cint | SocketHandle, a2: var TFdSet): cint
proc FD_SET*(a1: cint | SocketHandle, a2: var TFdSet)
proc FD_ZERO*(a1: var TFdSet)
proc pselect*(a1: cint, a2, a3, a4: ptr TFdSet, a5: ptr Timespec, a6: var Sigset): cint
proc select*(a1: cint | SocketHandle, a2, a3, a4: ptr TFdSet, a5: ptr Timeval): cint
proc posix_spawn*(a1: var Pid, a2: cstring, a3: var Tposix_spawn_file_actions, a4: var Tposix_spawnattr, a5, a6: cstringArray): cint
proc posix_spawn_file_actions_addclose*(a1: var Tposix_spawn_file_actions, a2: cint): cint
proc posix_spawn_file_actions_adddup2*(a1: var Tposix_spawn_file_actions, a2, a3: cint): cint
proc posix_spawn_file_actions_addopen*(a1: var Tposix_spawn_file_actions, a2: cint, a3: cstring, a4: cint, a5: Mode): cint
proc posix_spawn_file_actions_destroy*(a1: var Tposix_spawn_file_actions): cint
proc posix_spawn_file_actions_init*(a1: var Tposix_spawn_file_actions): cint
proc posix_spawnattr_destroy*(a1: var Tposix_spawnattr): cint
proc posix_spawnattr_getsigdefault*(a1: var Tposix_spawnattr, a2: var Sigset): cint
proc posix_spawnattr_getflags*(a1: var Tposix_spawnattr, a2: var cshort): cint
proc posix_spawnattr_getpgroup*(a1: var Tposix_spawnattr, a2: var Pid): cint
proc posix_spawnattr_getschedparam*(a1: var Tposix_spawnattr, a2: var Sched_param): cint
proc posix_spawnattr_getschedpolicy*(a1: var Tposix_spawnattr, a2: var cint): cint
proc posix_spawnattr_getsigmask*(a1: var Tposix_spawnattr, a2: var Sigset): cint
proc posix_spawnattr_init*(a1: var Tposix_spawnattr): cint
proc posix_spawnattr_setsigdefault*(a1: var Tposix_spawnattr, a2: var Sigset): cint
proc posix_spawnattr_setflags*(a1: var Tposix_spawnattr, a2: cint): cint
proc posix_spawnattr_setpgroup*(a1: var Tposix_spawnattr, a2: Pid): cint
proc posix_spawnattr_setschedparam*(a1: var Tposix_spawnattr, a2: var Sched_param): cint
proc posix_spawnattr_setschedpolicy*(a1: var Tposix_spawnattr, a2: cint): cint
proc posix_spawnattr_setsigmask*(a1: var Tposix_spawnattr, a2: var Sigset): cint
proc posix_spawnp*(a1: var Pid, a2: cstring, a3: var Tposix_spawn_file_actions, a4: var Tposix_spawnattr, a5, a6: cstringArray): cint
proc getcontext*(a1: var Ucontext): cint
proc makecontext*(a1: var Ucontext, a4: proc(), a3: cint)
proc setcontext*(a1: var Ucontext): cint
proc swapcontext*(a1, a2: var Ucontext): cint
proc readv*(a1: cint, a2: ptr IOVec, a3: cint): int
proc writev*(a1: cint, a2: ptr IOVec, a3: cint): int
proc CMSG_DATA*(cmsg: ptr Tcmsghdr): cstring
proc CMSG_NXTHDR*(mhdr: ptr Tmsghdr, cmsg: ptr Tcmsghdr): ptr Tcmsghdr
proc CMSG_FIRSTHDR*(mhdr: ptr Tmsghdr): ptr Tcmsghdr
proc CMSG_SPACE*(len: csize_t): csize_t
proc CMSG_LEN*(len: csize_t): csize_t
const INVALID_SOCKET* = SocketHandle(-1)
proc `==`*(x, y: SocketHandle): bool
proc accept*(a1: SocketHandle, a2: ptr SockAddr, a3: ptr SockLen): SocketHandle
proc accept4*(a1: SocketHandle, a2: ptr SockAddr, a3: ptr SockLen, flags: cint): SocketHandle
proc bindSocket*(a1: SocketHandle, a2: ptr SockAddr, a3: SockLen): cint
proc connect*(a1: SocketHandle, a2: ptr SockAddr, a3: SockLen): cint
proc getpeername*(a1: SocketHandle, a2: ptr SockAddr, a3: ptr SockLen): cint
proc getsockname*(a1: SocketHandle, a2: ptr SockAddr, a3: ptr SockLen): cint
proc getsockopt*(a1: SocketHandle, a2, a3: cint, a4: pointer, a5: ptr SockLen): cint
proc listen*(a1: SocketHandle, a2: cint): cint
proc recv*(a1: SocketHandle, a2: pointer, a3: int, a4: cint): int
proc recvfrom*(a1: SocketHandle, a2: pointer, a3: int, a4: cint, a5: ptr SockAddr, a6: ptr SockLen): int
proc recvmsg*(a1: SocketHandle, a2: ptr Tmsghdr, a3: cint): int
proc send*(a1: SocketHandle, a2: pointer, a3: int, a4: cint): int
proc sendmsg*(a1: SocketHandle, a2: ptr Tmsghdr, a3: cint): int
proc sendto*(a1: SocketHandle, a2: pointer, a3: int, a4: cint, a5: ptr SockAddr, a6: SockLen): int
proc setsockopt*(a1: SocketHandle, a2, a3: cint, a4: pointer, a5: SockLen): cint
proc shutdown*(a1: SocketHandle, a2: cint): cint
proc socket*(a1, a2, a3: cint): SocketHandle
proc sockatmark*(a1: cint): cint
proc socketpair*(a1, a2, a3: cint, a4: var array[0..1, cint]): cint
proc if_nametoindex*(a1: cstring): cint
proc if_indextoname*(a1: cint, a2: cstring): cstring
proc if_nameindex*(): ptr Tif_nameindex
proc if_freenameindex*(a1: ptr Tif_nameindex)
proc IN6_IS_ADDR_UNSPECIFIED*(a1: ptr In6Addr): cint
proc IN6_IS_ADDR_LOOPBACK*(a1: ptr In6Addr): cint
proc IN6_IS_ADDR_MULTICAST*(a1: ptr In6Addr): cint
proc IN6_IS_ADDR_LINKLOCAL*(a1: ptr In6Addr): cint
proc IN6_IS_ADDR_SITELOCAL*(a1: ptr In6Addr): cint
proc IN6_IS_ADDR_V4MAPPED*(ipv6_address: ptr In6Addr): cint
proc IN6_IS_ADDR_V4MAPPED*(a1: ptr In6Addr): cint
proc IN6_IS_ADDR_V4COMPAT*(a1: ptr In6Addr): cint
proc IN6_IS_ADDR_MC_NODELOCAL*(a1: ptr In6Addr): cint
proc IN6_IS_ADDR_MC_LINKLOCAL*(a1: ptr In6Addr): cint
proc IN6_IS_ADDR_MC_SITELOCAL*(a1: ptr In6Addr): cint
proc IN6_IS_ADDR_MC_ORGLOCAL*(a1: ptr In6Addr): cint
proc IN6_IS_ADDR_MC_GLOBAL*(a1: ptr In6Addr): cint
proc endhostent*()
proc endnetent*()
proc endprotoent*()
proc endservent*()
proc freeAddrInfo*(a1: ptr AddrInfo)
proc gai_strerror*(a1: cint): cstring
proc getaddrinfo*(a1, a2: cstring, a3: ptr AddrInfo, a4: var ptr AddrInfo): cint
proc gethostbyaddr*(a1: pointer, a2: SockLen, a3: cint): ptr Hostent
proc gethostbyaddr*(a1: cstring, a2: cint, a3: cint): ptr Hostent
proc gethostbyname*(a1: cstring): ptr Hostent
proc gethostent*(): ptr Hostent
proc getnameinfo*(a1: ptr SockAddr, a2: SockLen, a3: cstring, a4: SockLen, a5: cstring, a6: SockLen, a7: cint): cint
proc getnetbyaddr*(a1: int32, a2: cint): ptr Tnetent
proc getnetbyname*(a1: cstring): ptr Tnetent
proc getnetent*(): ptr Tnetent
proc getprotobyname*(a1: cstring): ptr Protoent
proc getprotobynumber*(a1: cint): ptr Protoent
proc getprotoent*(): ptr Protoent
proc getservbyname*(a1, a2: cstring): ptr Servent
proc getservbyport*(a1: cint, a2: cstring): ptr Servent
proc getservent*(): ptr Servent
proc sethostent*(a1: cint)
proc setnetent*(a1: cint)
proc setprotoent*(a1: cint)
proc setservent*(a1: cint)
type Tnfds* = culong
proc poll*(a1: ptr TPollfd, a2: Tnfds, a3: cint): cint
proc realpath*(name, resolved: cstring): cstring
proc mkstemp*(tmpl: cstring): cint
proc mkstemps*(tmpl: cstring, suffixlen: int): cint
proc mkdtemp*(tmpl: cstring): pointer
proc mkostemp*(tmpl: cstring, oflags: cint): cint
proc mkostemps*(tmpl: cstring, suffixlen: cint, oflags: cint): cint
proc posix_memalign*(memptr: pointer, alignment: csize_t, size: csize_t): cint
proc utimes*(path: cstring, times: ptr array[2, Timeval]): int
template onSignal*(signals: varargs[cint], body: untyped) =
  var sig {.inject.}: auto
type RLimit* {.pure.} = object
    rlim_cur*: int
    rlim_max*: int
proc setrlimit*(resource: cint, rlp: var RLimit): cint
proc getrlimit*(resource: cint, rlp: var RLimit): cint
type Sighandler = proc(a: cint)
#module $std/prelude.nim
#module $std/private/asciitables.nim
type Cell* = object
    text*: string
    width*, row*, col*, ncols*, nrows*: int
iterator parseTableCells*(s: string, delim = '\t'): Cell
proc alignTable*(s: string, delim = '\t', fill = ' ', sep = " "): string
#module $std/private/bitops_utils.nim
template forwardImpl*(impl, arg)
template castToUnsigned*(x: int8): uint8
template castToUnsigned*(x: int16): uint16
template castToUnsigned*(x: int32): uint32
template castToUnsigned*(x: int64): uint64
template castToUnsigned*(x: int): uint
template castToUnsigned*[T: SomeUnsignedInt](x: T): T
#module $std/private/decode_helpers.nim
proc handleHexChar*(c: char, x: var int): bool
proc handleHexChar*(c: char): int
proc decodePercent*(s: openArray[char], i: var int): char
#module $std/private/digitsutils.nim
proc utoa2Digits*(buf: var openArray[char]; pos: int; digits: uint32)
proc trailingZeros2Digits*(digits: uint32): int
func addInt*(result: var string, x: uint64)
proc addInt*(result: var string; x: int64)
proc addInt*(result: var string; x: int)
#module $std/private/dragonbox.nim
const dtoaMinBufferLength*: cint
template dragonbox_Assert*(x: untyped): untyped
type ValueType* = float
type BitsType* = uint64
type Double* = object
    bits*: BitsType
const significandSize*: int32
const exponentBias*: int32
const maxIeeeExponent*: BitsType
const hiddenBit*: BitsType
const significandMask*: BitsType
const exponentMask*: BitsType
const signMask*: BitsType
proc constructDouble*(bits: BitsType): Double
proc constructDouble*(value: ValueType): Double
proc physicalSignificand*(this: Double): BitsType
proc physicalExponent*(this: Double): BitsType
proc isFinite*(this: Double): bool
proc isInf*(this: Double): bool
proc isNaN*(this: Double): bool
proc isZero*(this: Double): bool
proc signBit*(this: Double): int
proc floorDivPow2*(x: int32; n: int32): int32
proc floorLog2Pow10*(e: int32): int32
proc floorLog10Pow2*(e: int32): int32
proc floorLog10ThreeQuartersPow2*(e: int32): int32
type uint64x2* = object
    hi*: uint64
    lo*: uint64
proc computePow10*(k: int32): uint64x2
proc multipleOfPow2*(value: uint64; e2: int32): bool
proc multipleOfPow5*(value: uint64; e5: int32): bool
type FloatingDecimal64* = object
    significand*: uint64
    exponent*: int32
proc toDecimal64AsymmetricInterval*(e2: int32): FloatingDecimal64
proc computeDelta*(pow10: uint64x2; betaMinus1: int32): uint32
proc mul128*(x: uint64; y: uint64): uint64x2
proc lo32*(x: uint64): uint32
proc hi32*(x: uint64): uint32
proc mul128*(a: uint64; b: uint64): uint64x2
proc mulShift*(x: uint64; y: uint64x2): uint64
proc mulParity*(twoF: uint64; pow10: uint64x2; betaMinus1: int32): bool
proc isIntegralEndpoint*(twoF: uint64; e2: int32; minusK: int32): bool
proc isIntegralMidpoint*(twoF: uint64; e2: int32; minusK: int32): bool
proc toDecimal64*(ieeeSignificand: uint64; ieeeExponent: uint64): FloatingDecimal64
proc utoa8DigitsSkipTrailingZeros*(buf: var openArray[char]; pos: int; digits: uint32): int
proc printDecimalDigitsBackwards*(buf: var openArray[char]; pos: int; output64: uint64): int
proc decimalLength*(v: uint64): int
proc formatDigits*[T: Ordinal](buffer: var openArray[char]; pos: T; digits: uint64; decimalExponent: int; forceTrailingDotZero = false): int
proc toChars*(buffer: var openArray[char]; v: float; forceTrailingDotZero = false): int
proc toString*(value: float): string
#module $std/private/gitutils.nim
const commitHead* = "HEAD"
template retryCall*(maxRetry = 3, backoffDuration = 1.0, call: untyped): bool
proc isGitRepo*(dir: string): bool
proc diffFiles*(path1, path2: string): tuple[output: string, same: bool]
proc diffStrings*(a, b: string): tuple[output: string, same: bool]
#module $std/private/globs.nim
type PathEntry* = object
    kind*: PathComponent
    path*: string
iterator walkDirRecFilter*(dir: string, follow: proc(entry: PathEntry): bool = nil, relative = false, checkDir = true): PathEntry
proc nativeToUnixPath*(path: string): string
#module $std/private/jsutils.nim
const jsNoBigInt64*: auto
const hasWorkingInt64*: auto
#module $std/private/miscdollars.nim
template toLocation*(result: var string, file: string | cstring, line: int, col: int)
template tupleObjectDollar*[T: tuple | object](result: var string, x: T)
#module $std/private/ntpath.nim
func splitDrive*(p: string): tuple[drive, path: string]
#module $std/private/osappdirs.nim
const nimrtl*: auto
proc getHomeDir*(): string
proc getDataDir*(): string
proc getConfigDir*(): string
proc getCacheDir*(): string
proc getCacheDir*(app: string): string
proc getTempDir*(): string
#module $std/private/oscommon.nim
const nimrtl*: auto
from std / staticos import PathComponent
const weirdTarget* = defined(nimscript) or defined(js)
const supportedSystem* = weirdTarget or defined(windows) or defined(posix)
type ReadDirEffect* = object of ReadIOEffect
type WriteDirEffect* = object of WriteIOEffect
template wrapUnary*(varname, winApiProc, arg: untyped)
template wrapBinary*(varname, winApiProc, arg, arg2: untyped)
proc findFirstFile*(a: string, b: var WIN32_FIND_DATA): Handle
template findNextFile*(a, b: untyped): untyped
template getFilename*(f: untyped): untyped
proc skipFindData*(f: WIN32_FIND_DATA): bool
proc getSymlinkFileKind*(path: string): tuple[pc: PathComponent, isSpecial: bool]
proc tryMoveFSObject*(source, dest: string, isDir: bool): bool
const maxSymlinkLen* = 1024
proc fileExists*(filename: string): bool
proc dirExists*(dir: string): bool
proc symlinkExists*(link: string): bool
proc openHandle*(path: string, followSymlink = true, writeAccess = false): Handle
#module $std/private/osdirs.nim
const nimrtl*: auto
import oscommon
import std/staticos
export dirExists, PathComponent
iterator walkPattern*(pattern: string): string
iterator walkFiles*(pattern: string): string
iterator walkDirs*(pattern: string): string
iterator walkDir*(dir: string; relative = false, checkDir = false, skipSpecial = false): tuple[kind: PathComponent, path: string]
iterator walkDirRec*(dir: string, yieldFilter = { pcFile }, followFilter = { pcDir }, relative = false, checkDir = false, skipSpecial = false): string
proc removeDir*(dir: string, checkDir = false)
proc existsOrCreateDir*(dir: string): bool
proc createDir*(dir: string)
proc copyDir*(source, dest: string, skipSpecial = false)
proc copyDirWithPermissions*(source, dest: string, ignorePermissionErrors = true, skipSpecial = false)
proc moveDir*(source, dest: string)
proc setCurrentDir*(newDir: string)
#module $std/private/osfiles.nim
const nimrtl*: auto
import oscommon
export fileExists
type FilePermission* = enum
    fpUserExec, fpUserWrite, fpUserRead, fpGroupExec, fpGroupWrite, fpGroupRead, fpOthersExec, fpOthersWrite, fpOthersRead
proc getFilePermissions*(filename: string): set[FilePermission]
proc setFilePermissions*(filename: string, permissions: set[FilePermission], followSymlinks = true)
type CopyFlag* = enum
    cfSymlinkAsIs, cfSymlinkFollow, cfSymlinkIgnore
proc copyFile*(source, dest: string, options = { cfSymlinkFollow }; bufferSize = 16_384)
proc copyFileToDir*(source, dir: string, options = { cfSymlinkFollow }; bufferSize = 16_384)
proc copyFileWithPermissions*(source, dest: string, ignorePermissionErrors = true, options = { cfSymlinkFollow })
proc tryRemoveFile*(file: string): bool
proc removeFile*(file: string)
proc moveFile*(source, dest: string)
#module $std/private/ospaths2.nim
const nimrtl*: auto
import oscommon
export ReadDirEffect, WriteDirEffect
import std/private/osseps
export osseps
proc normalizePathEnd*(path: var string, trailingSep = false)
proc normalizePathEnd*(path: string, trailingSep = false): string
proc joinPath*(head, tail: string): string
proc joinPath*(parts: varargs[string]): string
proc `/`*(head, tail: string): string
proc splitPath*(path: string): tuple[head, tail: string]
proc isAbsolute*(path: string): bool
proc relativePath*(path, base: string, sep = DirSep): string
proc isRelativeTo*(path: string, base: string): bool
proc parentDir*(path: string): string
proc tailDir*(path: string): string
proc isRootDir*(path: string): bool
iterator parentDirs*(path: string, fromRoot = false, inclusive = true): string
proc `/../`*(head, tail: string): string
proc searchExtPos*(path: string): int
proc splitFile*(path: string): tuple[dir, name, ext: string]
proc extractFilename*(path: string): string
proc lastPathPart*(path: string): string
proc changeFileExt*(filename, ext: string): string
proc addFileExt*(filename, ext: string): string
proc cmpPaths*(pathA, pathB: string): int
proc unixToNativePath*(path: string, drive = ""): string
proc getCurrentDir*(): string
proc absolutePath*(path: string, root = when supportedSystem: getCurrentDir() else: ""): string
proc normalizePath*(path: var string)
proc normalizedPath*(path: string): string
proc normalizeExe*(file: var string)
proc sameFile*(path1, path2: string): bool
#module $std/private/osseps.nim
const doslikeFileSystem* = defined(windows) or defined(OS2) or defined(DOS)
const CurDir* = when defined(macos): ':' elif defined(genode): '/' else: '.'
const ParDir* = when defined(macos): "::" else: ".."
const DirSep*: auto
const AltSep* = when doslikeFileSystem: '/' else: DirSep
const PathSep*: auto
const FileSystemCaseSensitive*: auto
const ExeExt*: auto
const ScriptExt* = when doslikeFileSystem: "bat" else: ""
const DynlibFormat*: auto
const ExtSep* = '.'
#module $std/private/ossymlinks.nim
const nimrtl*: auto
import oscommon
export symlinkExists
proc createSymlink*(src, dest: string)
proc expandSymlink*(symlinkPath: string): string
#module $std/private/schubfach.nim
proc float32ToChars*(buffer: var openArray[char]; v: float32; forceTrailingDotZero = false): int
#module $std/private/since.nim
template since*(version:(int, int), body: untyped)
template since*(version:(int, int, int), body: untyped)
#module $std/private/strimpl.nim
func toLowerAscii*(c: char): char
template cmpIgnoreStyleImpl*[T: string | cstring](a, b: T, firstCharCaseSensitive: static bool = false)
template cmpIgnoreCaseImpl*[T: string | cstring](a, b: T, firstCharCaseSensitive: static bool = false)
template startsWithImpl*[T: string | cstring](s, prefix: T)
template endsWithImpl*[T: string | cstring](s, suffix: T)
func cmpNimIdentifier*[T: string | cstring](a, b: T): int
func find*(s: cstring, sub: char, start: Natural = 0, last = 0): int
func find*(s, sub: cstring, start: Natural = 0, last = 0): int
#module $std/private/syslocks.nim
type SysLock* {.pure.} = object
type SysCond* = object
proc initSysLock*(L: var SysLock)
proc tryAcquireSys*(L: var SysLock): bool
proc acquireSys*(L: var SysLock)
proc releaseSys*(L: var SysLock)
proc deinitSys*(L: SysLock)
proc signalSysCond*(hEvent: var SysCond)
proc broadcastSysCond*(hEvent: var SysCond)
proc initSysCond*(cond: var SysCond)
proc deinitSysCond*(cond: SysCond)
proc waitSysCond*(cond: var SysCond, lock: var SysLock)
proc initSysCond*(L: var SysCond)
proc deinitSysCond*(L: SysCond)
proc signalSysCond*(cond: var SysCond)
proc broadcastSysCond*(cond: var SysCond)
type SysLockAttr* {.pure.} = object
proc initSysLock*(L: var SysLock, attr: ptr SysLockAttr = nil)
template acquireSys*(L: var SysLock)
template tryAcquireSys*(L: var SysLock): bool
template releaseSys*(L: var SysLock)
template initSysLock*(L: var SysLock, attr: ptr SysLockAttr = nil)
template deinitSys*(L: SysLock)
var SysLockType_Reentrant*: SysLockType
proc initSysLockAttr*(a: var SysLockAttr)
proc setSysLockType*(a: var SysLockAttr, t: SysLockType)
proc initSysCond*(cond: var SysCond, cond_attr: ptr SysCondAttr = nil)
template waitSysCond*(cond: var SysCond, lock: var SysLock)
template signalSysCond*(cond: var SysCond)
template broadcastSysCond*(cond: var SysCond)
template initSysCond*(cond: var SysCond, cond_attr: ptr SysCondAttr = nil)
template deinitSysCond*(cond: SysCond)
type SysLockType = distinct cint
type SysCondAttr {.pure.} = object
#module $std/private/threadtypes.nim
const nimrtl*: auto
const hasSharedHeap* = defined(boehmgc) or defined(gogc)
type Handle* = int
type SysThread* = Handle
type WinThreadProc* = proc(x: pointer): int32
proc createThread*(lpThreadAttributes: pointer, dwStackSize: int32, lpStartAddress: WinThreadProc, lpParameter: pointer, dwCreationFlags: int32, lpThreadId: var int32): SysThread
proc winSuspendThread*(hThread: SysThread): int32
proc winResumeThread*(hThread: SysThread): int32
proc waitForSingleObject*(hHandle: SysThread, dwMilliseconds: int32): int32
proc waitForMultipleObjects*(nCount: int32, lpHandles: ptr SysThread, bWaitAll: int32, dwMilliseconds: int32): int32
proc terminateThread*(hThread: SysThread, dwExitCode: int32): int32
proc setThreadAffinityMask*(hThread: SysThread, dwThreadAffinityMask: uint)
const GenodeHeader* = "genode_cpp/threads.h"
type GenodeThreadProc* = proc(x: pointer)
proc initThread*(s: var SysThread, env: GenodeEnv, stackSize: culonglong, entry: GenodeThreadProc, arg: pointer, affinity: cuint)
const pthreadh* = "#define _GNU_SOURCE\n#include <pthread.h>"
type Pthread_attr* = object
type Timespec* = object
    tv_sec*: Time
    tv_nsec*: clong
proc pthread_attr_init*(a1: var Pthread_attr): cint
proc pthread_attr_setstack*(a1: ptr Pthread_attr, a2: pointer, a3: int): cint
proc pthread_attr_setstacksize*(a1: var Pthread_attr, a2: int): cint
proc pthread_attr_destroy*(a1: var Pthread_attr): cint
proc pthread_create*(a1: var SysThread, a2: var Pthread_attr, a3: proc(x: pointer): pointer, a4: pointer): cint
proc pthread_join*(a1: SysThread, a2: ptr pointer): cint
proc pthread_cancel*(a1: SysThread): cint
type CpuSet* = object
proc cpusetZero*(s: var CpuSet)
proc cpusetIncl*(cpu: cint; s: var CpuSet)
type Pid* = int32
proc setAffinityTID*(tid: Pid; setsize: csize_t; s: var CpuSet)
proc pthread_gettid_np*(thread: SysThread): Pid
proc setAffinity*(thread: SysThread; setsize: csize_t; s: var CpuSet)
const emulatedThreadVars* = compileOption("tlsEmulation")
type ThreadLocalStorage* = array[0..(nimTlsSize div sizeof(float)), float]
type PGcThread* = ptr GcThread
type GcThread* {.pure, inheritable.} = object
    tls*: ThreadLocalStorage
    next*, prev*: PGcThread
    stackBottom*, stackTop*: pointer
    stackSize*: int
const hasAllocStack* = defined(zephyr)
type Thread*[TArg] = object
    core*: PGcThread
    sys*: SysThread
    dataFn*: proc()
    dataFn*: proc(m: TArg)
    data*: TArg
    rawStack*: pointer
proc `=copy`*[TArg](x: var Thread[TArg], y: Thread[TArg])
type Time = clong
#module $std/private/underscored_calls.nim
proc underscoredCalls*(result, calls, arg0: NimNode)
#module $std/private/win_getsysteminfo.nim
type SystemInfo* = object
    dwNumberOfProcessors*: uint32
    dwAllocationGranularity*: uint32
proc getSystemInfo*(lpSystemInfo: ptr SystemInfo)
#module $std/private/win_setenv.nim
import std/widestrs
proc setEnvironmentVariableW*(lpName, lpValue: WideCString): int32
proc setEnvImpl*(name: string, value: string, overwrite: cint): cint
#module $std/random.nim
const nimrtl*: auto
type Rand* = object
template randState*(): untyped
proc next*(r: var Rand): uint64
proc skipRandomNumbers*(s: var Rand)
proc rand*(r: var Rand; max: Natural): int
proc rand*(max: int): int
proc rand*(r: var Rand; max: range[0.0..high(float)]): float
proc rand*(max: float): float
proc rand*[T: Ordinal or SomeFloat](r: var Rand; x: HSlice[T, T]): T
proc rand*[T: Ordinal or SomeFloat](x: HSlice[T, T]): T
proc rand*[T: Ordinal](r: var Rand; t: typedesc[T]): T
proc rand*[T: Ordinal](t: typedesc[T]): T
proc sample*[T](r: var Rand; s: set[T]): T
proc sample*[T](s: set[T]): T
proc sample*[T](r: var Rand; a: openArray[T]): T
proc sample*[T](a: openArray[T]): lent T
proc sample*[T, U](r: var Rand; a: openArray[T]; cdf: openArray[U]): T
proc sample*[T, U](a: openArray[T]; cdf: openArray[U]): T
proc gauss*(r: var Rand; mu = 0.0; sigma = 1.0): float
proc gauss*(mu = 0.0, sigma = 1.0): float
proc initRand*(seed: int64): Rand
proc randomize*(seed: int64)
proc shuffle*[T](r: var Rand; x: var openArray[T])
proc shuffle*[T](x: var openArray[T])
export initRand
proc randomize*()
#module $std/rationals.nim
import std/hashes
type Rational*[T] = object
    num*, den*: T
func reduce*[T: SomeInteger](x: var Rational[T])
func initRational*[T: SomeInteger](num, den: T): Rational[T]
func `//`*[T](num, den: T): Rational[T]
func `$`*[T](x: Rational[T]): string
func toRational*[T: SomeInteger](x: T): Rational[T]
func toRational*(x: float, n: int = high(int) shr(sizeof(int) div 2* 8)): Rational[int]
func toFloat*[T](x: Rational[T]): float
func toInt*[T](x: Rational[T]): int
func `+`*[T](x, y: Rational[T]): Rational[T]
func `+`*[T](x: Rational[T], y: T): Rational[T]
func `+`*[T](x: T, y: Rational[T]): Rational[T]
func `+=`*[T](x: var Rational[T], y: Rational[T])
func `+=`*[T](x: var Rational[T], y: T)
func `-`*[T](x: Rational[T]): Rational[T]
func `-`*[T](x, y: Rational[T]): Rational[T]
func `-`*[T](x: Rational[T], y: T): Rational[T]
func `-`*[T](x: T, y: Rational[T]): Rational[T]
func `-=`*[T](x: var Rational[T], y: Rational[T])
func `-=`*[T](x: var Rational[T], y: T)
func `*`*[T](x, y: Rational[T]): Rational[T]
func `*`*[T](x: Rational[T], y: T): Rational[T]
func `*`*[T](x: T, y: Rational[T]): Rational[T]
func `*=`*[T](x: var Rational[T], y: Rational[T])
func `*=`*[T](x: var Rational[T], y: T)
func reciprocal*[T](x: Rational[T]): Rational[T]
func `/`*[T](x, y: Rational[T]): Rational[T]
func `/`*[T](x: Rational[T], y: T): Rational[T]
func `/`*[T](x: T, y: Rational[T]): Rational[T]
func `/=`*[T](x: var Rational[T], y: Rational[T])
func `/=`*[T](x: var Rational[T], y: T)
func cmp*(x, y: Rational): int
func `<`*(x, y: Rational): bool
func `<=`*(x, y: Rational): bool
func `==`*(x, y: Rational): bool
func abs*[T](x: Rational[T]): Rational[T]
func `div`*[T: SomeInteger](x, y: Rational[T]): T
func `mod`*[T: SomeInteger](x, y: Rational[T]): Rational[T]
func floorDiv*[T: SomeInteger](x, y: Rational[T]): T
func floorMod*[T: SomeInteger](x, y: Rational[T]): Rational[T]
func hash*[T](x: Rational[T]): Hash
func `^`*[T: SomeInteger](x: Rational[T], y: T): Rational[T]
#module $std/rdstdin.nim
proc readLineFromStdin*(prompt: string): string
proc readLineFromStdin*(prompt: string, line: var string): bool
#module $std/re.nim
const MaxSubpatterns* = 20
type RegexFlag* = enum
    reIgnoreCase, reMultiLine, reDotAll, reExtended, reStudy
type Regex* = ref RegexDesc
type RegexError* = object of ValueError
proc re*(s: string, flags = { reStudy }): Regex
proc rex*(s: string, flags = { reStudy, reExtended }): Regex
const MaxReBufSize* = high(cint)
proc findBounds*(buf: cstring, pattern: Regex, matches: var openArray[string], start = 0, bufSize: int): tuple[first, last: int]
proc findBounds*(s: string, pattern: Regex, matches: var openArray[string], start = 0): tuple[first, last: int]
proc findBounds*(buf: cstring, pattern: Regex, matches: var openArray[tuple[first, last: int]], start = 0, bufSize: int): tuple[first, last: int]
proc findBounds*(s: string, pattern: Regex, matches: var openArray[tuple[first, last: int]], start = 0): tuple[first, last: int]
proc findBounds*(buf: cstring, pattern: Regex, start = 0, bufSize: int): tuple[first, last: int]
proc findBounds*(s: string, pattern: Regex, start = 0): tuple[first, last: int]
proc matchLen*(s: string, pattern: Regex, matches: var openArray[string], start = 0): int
proc matchLen*(buf: cstring, pattern: Regex, matches: var openArray[string], start = 0, bufSize: int): int
proc matchLen*(s: string, pattern: Regex, start = 0): int
proc matchLen*(buf: cstring, pattern: Regex, start = 0, bufSize: int): int
proc match*(s: string, pattern: Regex, start = 0): bool
proc match*(s: string, pattern: Regex, matches: var openArray[string], start = 0): bool
proc match*(buf: cstring, pattern: Regex, matches: var openArray[string], start = 0, bufSize: int): bool
proc find*(buf: cstring, pattern: Regex, matches: var openArray[string], start = 0, bufSize: int): int
proc find*(s: string, pattern: Regex, matches: var openArray[string], start = 0): int
proc find*(buf: cstring, pattern: Regex, start = 0, bufSize: int): int
proc find*(s: string, pattern: Regex, start = 0): int
iterator findAll*(s: string, pattern: Regex, start = 0): string
iterator findAll*(buf: cstring, pattern: Regex, start = 0, bufSize: int): string
proc findAll*(s: string, pattern: Regex, start = 0): seq[string]
template `=~`*(s: string, pattern: Regex): untyped =
  var matches {.inject.}: auto
proc contains*(s: string, pattern: Regex, start = 0): bool
proc contains*(s: string, pattern: Regex, matches: var openArray[string], start = 0): bool
proc startsWith*(s: string, prefix: Regex): bool
proc endsWith*(s: string, suffix: Regex): bool
proc replace*(s: string, sub: Regex, by = ""): string
proc replacef*(s: string, sub: Regex, by: string): string
proc multiReplace*(s: string, subs: openArray[tuple[pattern: Regex, repl: string]]): string
proc transformFile*(infile, outfile: string, subs: openArray[tuple[pattern: Regex, repl: string]])
iterator split*(s: string, sep: Regex; maxsplit = -1): string
proc split*(s: string, sep: Regex, maxsplit = -1): seq[string]
proc escapeRe*(s: string): string
type RegexDesc = object
#module $std/reservedmem.nim
template distance*(lhs, rhs: pointer): int
template shift*(p: pointer, distance: int): pointer
type MemAccessFlags* = int
type ReservedMem* = object
type ReservedMemSeq*[T] = object
const memExec* = MemAccessFlags(PAGE_EXECUTE)
const memExecRead* = MemAccessFlags(PAGE_EXECUTE_READ)
const memExecReadWrite* = MemAccessFlags(PAGE_EXECUTE_READWRITE)
const memRead* = MemAccessFlags(PAGE_READONLY)
const memReadWrite* = MemAccessFlags(PAGE_READWRITE)
let memExec* = MemAccessFlags(PROT_EXEC)
let memExecRead* = MemAccessFlags(PROT_EXEC or PROT_READ)
let memExecReadWrite* = MemAccessFlags(PROT_EXEC or PROT_READ or PROT_WRITE)
let memRead* = MemAccessFlags(PROT_READ)
let memReadWrite* = MemAccessFlags(PROT_READ or PROT_WRITE)
proc init*(T: type ReservedMem, maxLen: Natural, initLen: Natural = 0, initCommitLen = initLen, memStart = pointer(nil), accessFlags = memReadWrite, maxCommittedAndUnusedPages = 3): ReservedMem
func len*(m: ReservedMem): int
func commitedLen*(m: ReservedMem): int
func maxLen*(m: ReservedMem): int
proc setLen*(m: var ReservedMem, newLen: int)
proc init*(SeqType: type ReservedMemSeq, maxLen: Natural, initLen: Natural = 0, initCommitLen: Natural = 0, memStart = pointer(nil), accessFlags = memReadWrite, maxCommittedAndUnusedPages = 3): SeqType
func `[]`*[T](s: ReservedMemSeq[T], pos: Natural): lent T
func `[]`*[T](s: var ReservedMemSeq[T], pos: Natural): var T
func `[]`*[T](s: ReservedMemSeq[T], rpos: BackwardsIndex): lent T
func `[]`*[T](s: var ReservedMemSeq[T], rpos: BackwardsIndex): var T
func len*[T](s: ReservedMemSeq[T]): int
proc setLen*[T](s: var ReservedMemSeq[T], newLen: int)
proc add*[T](s: var ReservedMemSeq[T], val: T)
proc pop*[T](s: var ReservedMemSeq[T]): T
func commitedLen*[T](s: ReservedMemSeq[T]): int
func maxLen*[T](s: ReservedMemSeq[T]): int
#module $std/rlocks.nim
import std/private/syslocks
type RLock* = SysLock
proc initRLock*(lock: var RLock)
proc deinitRLock*(lock: RLock)
proc tryAcquire*(lock: var RLock): bool
proc acquire*(lock: var RLock)
proc release*(lock: var RLock)
template withRLock*(lock: RLock, code: untyped)
#module $std/ropes.nim
const nimrtl*: auto
import std/streams
import std/syncio
type Rope* = ref object
proc len*(a: Rope): int
proc rope*(s: string = ""): Rope
proc rope*(i: BiggestInt): Rope
proc rope*(f: BiggestFloat): Rope
proc enableCache*()
proc disableCache*()
proc `&`*(a, b: Rope): Rope
proc `&`*(a: Rope, b: string): Rope
proc `&`*(a: string, b: Rope): Rope
proc `&`*(a: openArray[Rope]): Rope
proc add*(a: var Rope, b: Rope)
proc add*(a: var Rope, b: string)
proc `[]`*(r: Rope, i: int): char
iterator leaves*(r: Rope): string
iterator items*(r: Rope): char
proc write*(f: File, r: Rope)
proc write*(s: Stream, r: Rope)
proc `$`*(r: Rope): string
proc `%`*(frmt: string, args: openArray[Rope]): Rope
proc addf*(c: var Rope, frmt: string, args: openArray[Rope])
proc equalsFile*(r: Rope, f: File): bool
proc equalsFile*(r: Rope, filename: string): bool
#module $std/rtarrays.nim
type RtArray*[T] = object
proc initRtArray*[T](len: Natural): RtArray[T]
proc getRawData*[T](x: var RtArray[T]): ptr UncheckedArray[T]
#module $std/segfaults.nim
proc c_memchr*(s: pointer, c: cint, n: csize_t): pointer
proc c_memcmp*(a, b: pointer, size: csize_t): cint
proc c_memcpy*(a, b: pointer, size: csize_t): pointer
proc c_memmove*(a, b: pointer, size: csize_t): pointer
proc c_memset*(p: pointer, value: cint, size: csize_t): pointer
proc c_strcmp*(a, b: cstring): cint
proc c_strlen*(a: cstring): csize_t
proc c_strstr*(haystack, needle: cstring): cstring
proc c_abort*()
type C_JmpBuf* = array[5, pointer]
const SIGABRT* = cint(22)
const SIGFPE* = cint(8)
const SIGILL* = cint(4)
const SIGINT* = cint(2)
const SIGSEGV* = cint(11)
const SIG_DFL* = cast[CSighandlerT](0)
const SIGABRT* = cint(6)
const SIGTERM* = cint(15)
const SIGPIPE* = cint(13)
const SIG_DFL* = CSighandlerT(nil)
const SIGPIPE* = cint(7)
var SIGINT*: cint
var SIGSEGV*: cint
var SIGABRT*: cint
var SIGFPE*: cint
var SIGILL*: cint
var SIG_DFL*: CSighandlerT
const SIGBUS* = cint(10)
const SIGBUS* = cint(30)
proc c_longjmp*(jmpb: C_JmpBuf, retval: cint)
proc c_setjmp*(jmpb: C_JmpBuf): cint
proc c_signal*(sign: cint, handler: CSighandlerT): CSighandlerT
proc c_raise*(sign: cint): cint
type CFilePtr* = ptr CFile
var cstderr*: CFilePtr
var cstdout*: CFilePtr
var cstdin*: CFilePtr
proc c_fprintf*(f: CFilePtr, frmt: cstring): cint
proc c_printf*(frmt: cstring): cint
proc c_fputs*(c: cstring, f: CFilePtr): cint
proc c_fputc*(c: char, f: CFilePtr): cint
proc c_sprintf*(buf, frmt: cstring): cint
proc c_snprintf*(buf: cstring, n: csize_t, frmt: cstring): cint
proc c_malloc*(size: csize_t): pointer
proc c_calloc*(nmemb, size: csize_t): pointer
proc c_free*(p: pointer)
proc c_realloc*(p: pointer, newsize: csize_t): pointer
proc c_fwrite*(buf: pointer, size, n: csize_t, f: CFilePtr): csize_t
proc c_fflush*(f: CFilePtr): cint
proc rawWriteString*(f: CFilePtr, s: cstring, length: int)
proc rawWrite*(f: CFilePtr, s: cstring)
type CSighandlerT = proc(a: cint)
type CFile = object
#module $std/selectors.nim
import std/oserrors
const ioselSupportedPlatform*: auto
type Selector*[T] = ref object
type IOSelectorsException* = object of CatchableError
type Event* {.pure.} = enum
    Read, Write, Timer, Signal, Process, Vnode, User, Error, VnodeWrite, VnodeDelete, VnodeExtend, VnodeAttrib, VnodeLink, VnodeRename, VnodeRevoke
type ReadyKey* = object
    fd*: int
    events*: set[Event]
    errorCode*: OSErrorCode
type SelectEvent* = object
proc newSelector*[T](): Selector[T]
proc close*[T](s: Selector[T])
proc registerHandle*[T](s: Selector[T], fd: int | SocketHandle, events: set[Event], data: T)
proc updateHandle*[T](s: Selector[T], fd: int | SocketHandle, events: set[Event])
proc registerTimer*[T](s: Selector[T], timeout: int, oneshot: bool, data: T): int
proc registerSignal*[T](s: Selector[T], signal: int, data: T): int
proc registerProcess*[T](s: Selector[T], pid: int, data: T): int
proc registerEvent*[T](s: Selector[T], ev: SelectEvent, data: T)
proc registerVnode*[T](s: Selector[T], fd: cint, events: set[Event], data: T)
proc newSelectEvent*(): SelectEvent
proc trigger*(ev: SelectEvent)
proc close*(ev: SelectEvent)
proc unregister*[T](s: Selector[T], ev: SelectEvent)
proc unregister*[T](s: Selector[T], fd: int | SocketHandle | cint)
proc selectInto*[T](s: Selector[T], timeout: int, results: var openArray[ReadyKey]): int
proc select*[T](s: Selector[T], timeout: int): seq[ReadyKey]
proc getData*[T](s: Selector[T], fd: SocketHandle | int): var T
proc setData*[T](s: Selector[T], fd: SocketHandle | int, data: var T): bool
template isEmpty*[T](s: Selector[T]): bool
template withData*[T](s: Selector[T], fd: SocketHandle | int, value, body: untyped)
template withData*[T](s: Selector[T], fd: SocketHandle | int, value, body1, body2: untyped)
proc contains*[T](s: Selector[T], fd: SocketHandle | int): bool
proc getFd*[T](s: Selector[T]): int
import std/posix
template maxDescriptors*(): int
type SignalFdInfo* {.pure.} = object
    ssi_signo*: uint32
    ssi_errno*: int32
    ssi_code*: int32
    ssi_pid*: uint32
    ssi_uid*: uint32
    ssi_fd*: int32
    ssi_tid*: uint32
    ssi_band*: uint32
    ssi_overrun*: uint32
    ssi_trapno*: uint32
    ssi_status*: int32
    ssi_int*: int32
    ssi_ptr*: uint64
    ssi_utime*: uint64
    ssi_stime*: uint64
    ssi_addr*: uint64
    pad*: array[0..47, uint8]
    pad*: array[0..47, uint8]
proc unregister*[T](s: Selector[T], fd: int | SocketHandle)
proc registerProcess*[T](s: Selector, pid: int, data: T): int
proc setData*[T](s: Selector[T], fd: SocketHandle | int, data: T): bool
proc unregister*[T](s: Selector[T], fd: SocketHandle | int)
proc flush*[T](s: Selector[T])
#module $std/sequtils.nim
func concat*[T](seqs: varargs[seq[T]]): seq[T]
func addUnique*[T](s: var seq[T], x: sink T)
func count*[T](s: openArray[T], x: T): int
func cycle*[T](s: openArray[T], n: Natural): seq[T]
proc repeat*[T](x: T, n: Natural): seq[T]
func deduplicate*[T](s: openArray[T], isSorted: bool = false): seq[T]
proc min*[T](x: openArray[T], cmp: proc(a, b: T): int): T
proc max*[T](x: openArray[T], cmp: proc(a, b: T): int): T
func minIndex*[T](s: openArray[T]): int
func minIndex*[T](s: openArray[T], cmp: proc(a, b: T): int): int
func maxIndex*[T](s: openArray[T]): int
func maxIndex*[T](s: openArray[T], cmp: proc(a, b: T): int): int
func minmax*[T](x: openArray[T]): (T, T)
func minmax*[T](x: openArray[T], cmp: proc(a, b: T): int): (T, T)
template findIt*(s, predicate: untyped): int =
  var it {.inject.}: auto
proc zip*[S, T](s1: openArray[S], s2: openArray[T]): seq[tuple[a: S, b: T]]
proc unzip*[S, T](s: openArray[(S, T)]): (seq[S], seq[T])
func distribute*[T](s: seq[T], num: Positive, spread = true): seq[seq[T]]
proc map*[T, S](s: openArray[T], op: proc(x: T): S): seq[S]
proc apply*[T](s: var openArray[T], op: proc(x: var T))
proc apply*[T](s: var openArray[T], op: proc(x: T): T)
proc apply*[T](s: openArray[T], op: proc(x: T))
iterator filter*[T](s: openArray[T], pred: proc(x: T): bool): T
proc filter*[T](s: openArray[T], pred: proc(x: T): bool): seq[T]
proc keepIf*[T](s: var seq[T], pred: proc(x: T): bool)
func delete*[T](s: var seq[T]; slice: Slice[int])
func delete*[T](s: var seq[T]; first, last: Natural)
func insert*[T](dest: var seq[T], src: openArray[T], pos = 0)
template filterIt*(s, pred: untyped): untyped =
  var it {.inject.}: auto
template keepItIf*(varSeq: seq, pred: untyped) =
  var it {.inject.}: auto
template countIt*(s, pred: untyped): int =
  var it {.inject.}: auto
proc all*[T](s: openArray[T], pred: proc(x: T): bool): bool
template allIt*(s, pred: untyped): bool =
  var it {.inject.}: auto
proc any*[T](s: openArray[T], pred: proc(x: T): bool): bool
template anyIt*(s, pred: untyped): bool =
  var it {.inject.}: auto
template toSeq*(iter: untyped): untyped
template foldl*(sequence, operation: untyped): untyped =
  var a {.inject.}: auto
  var b {.inject.}: auto
template foldl*(sequence, operation, first): untyped =
  var a {.inject.}: auto
  var b {.inject.}: auto
template foldr*(sequence, operation: untyped): untyped =
  var a {.inject.}: auto
  var b {.inject.}: auto
template mapIt*(s: typed, op: untyped): untyped =
  var it {.inject.}: auto
template applyIt*(varSeq, op: untyped) =
  var it {.inject.}: auto
template newSeqWith*(len: int, init: untyped): untyped
macro mapLiterals*(constructor, op: untyped; nested = true): untyped
iterator items*[T](xs: iterator: T): T
#module $std/setimpl.nim
#module $std/sets.nim
import std/hashes
type HashSet*[A] = object
type OrderedSet*[A] = object
type SomeSet*[A] = HashSet[A] | OrderedSet[A]
const defaultInitialSize* = 64
proc init*[A](s: var HashSet[A], initialSize = defaultInitialSize)
proc initHashSet*[A](initialSize = defaultInitialSize): HashSet[A]
proc `[]`*[A](s: var HashSet[A], key: A): var A
proc contains*[A](s: HashSet[A], key: A): bool
proc len*[A](s: HashSet[A]): int
proc card*[A](s: HashSet[A]): int
proc incl*[A](s: var HashSet[A], key: A)
proc incl*[A](s: var HashSet[A], other: HashSet[A])
proc toHashSet*[A](keys: openArray[A]): HashSet[A]
iterator items*[A](s: HashSet[A]): lent A
proc containsOrIncl*[A](s: var HashSet[A], key: A): bool
proc excl*[A](s: var HashSet[A], key: A)
proc excl*[A](s: var HashSet[A], other: HashSet[A])
proc missingOrExcl*[A](s: var HashSet[A], key: A): bool
proc pop*[A](s: var HashSet[A]): A
proc clear*[A](s: var HashSet[A])
proc union*[A](s1, s2: HashSet[A]): HashSet[A]
proc intersection*[A](s1, s2: HashSet[A]): HashSet[A]
proc difference*[A](s1, s2: HashSet[A]): HashSet[A]
proc symmetricDifference*[A](s1, s2: HashSet[A]): HashSet[A]
proc `+`*[A](s1, s2: HashSet[A]): HashSet[A]
proc `*`*[A](s1, s2: HashSet[A]): HashSet[A]
proc `-`*[A](s1, s2: HashSet[A]): HashSet[A]
proc `-+-`*[A](s1, s2: HashSet[A]): HashSet[A]
proc disjoint*[A](s1, s2: HashSet[A]): bool
proc `<`*[A](s, t: HashSet[A]): bool
proc `<=`*[A](s, t: HashSet[A]): bool
proc `==`*[A](s, t: HashSet[A]): bool
proc map*[A, B](data: HashSet[A], op: proc(x: A): B): HashSet[B]
proc hash*[A](s: HashSet[A]): Hash
proc `$`*[A](s: HashSet[A]): string
proc initSet*[A](initialSize = defaultInitialSize): HashSet[A]
proc toSet*[A](keys: openArray[A]): HashSet[A]
proc isValid*[A](s: HashSet[A]): bool
proc init*[A](s: var OrderedSet[A], initialSize = defaultInitialSize)
proc initOrderedSet*[A](initialSize = defaultInitialSize): OrderedSet[A]
proc toOrderedSet*[A](keys: openArray[A]): OrderedSet[A]
proc contains*[A](s: OrderedSet[A], key: A): bool
proc incl*[A](s: var OrderedSet[A], key: A)
proc incl*[A](s: var HashSet[A], other: OrderedSet[A])
proc containsOrIncl*[A](s: var OrderedSet[A], key: A): bool
proc excl*[A](s: var OrderedSet[A], key: A)
proc missingOrExcl*[A](s: var OrderedSet[A], key: A): bool
proc clear*[A](s: var OrderedSet[A])
proc len*[A](s: OrderedSet[A]): int
proc card*[A](s: OrderedSet[A]): int
proc `==`*[A](s, t: OrderedSet[A]): bool
proc hash*[A](s: OrderedSet[A]): Hash
proc `$`*[A](s: OrderedSet[A]): string
iterator items*[A](s: OrderedSet[A]): lent A
iterator pairs*[A](s: OrderedSet[A]): tuple[a: int, b: A]
#module $std/setutils.nim
template toSet*(iter: untyped): untyped
func fullSet*[T](U: typedesc[T]): set[T]
func complement*[T](s: set[T]): set[T]
func `[]=`*[T](t: var set[T], key: T, val: bool)
func symmetricDifference*[T](x, y: set[T]): set[T]
proc `-+-`*[T](x, y: set[T]): set[T]
proc toggle*[T](x: var set[T], y: set[T])
#module $std/sha1.nim
type Sha1Digest* = array[0..Sha1DigestSize - 1, uint8]
type SecureHash* = distinct Sha1Digest
type Sha1State* = object
proc newSha1State*(): Sha1State
proc update*(ctx: var Sha1State, data: openArray[char])
proc finalize*(ctx: var Sha1State): Sha1Digest
proc secureHash*(str: openArray[char]): SecureHash
proc secureHashFile*(filename: string): SecureHash
proc `$`*(self: SecureHash): string
proc parseSecureHash*(hash: string): SecureHash
proc `==`*(a, b: SecureHash): bool
proc isValidSha1Hash*(s: string): bool
#module $std/sharedlist.nim
import std/locks
type SharedList*[A] = object
    lock*: Lock
proc iterAndMutate*[A](x: var SharedList[A]; action: proc(x: A): bool)
iterator items*[A](x: var SharedList[A]): A
proc add*[A](x: var SharedList[A]; y: A)
proc init*[A](t: var SharedList[A])
proc clear*[A](t: var SharedList[A])
proc deinitSharedList*[A](t: var SharedList[A])
#module $std/sharedtables.nim
type SharedTable*[A, B] = object
const defaultInitialSize* = 32
template withValue*[A, B](t: var SharedTable[A, B], key: A, value, body: untyped) =
  var value {.inject.}: auto
template withValue*[A, B](t: var SharedTable[A, B], key: A, value, body1, body2: untyped): untyped =
  var value {.inject.}: auto
proc mget*[A, B](t: var SharedTable[A, B], key: A): var B
proc mgetOrPut*[A, B](t: var SharedTable[A, B], key: A, val: B): var B
proc hasKeyOrPut*[A, B](t: var SharedTable[A, B], key: A, val: B): bool
proc withKey*[A, B](t: var SharedTable[A, B], key: A, mapper: proc(key: A, val: var B, pairExists: var bool))
proc `[]=`*[A, B](t: var SharedTable[A, B], key: A, val: B)
proc add*[A, B](t: var SharedTable[A, B], key: A, val: B)
proc del*[A, B](t: var SharedTable[A, B], key: A)
proc len*[A, B](t: var SharedTable[A, B]): int
proc init*[A, B](t: var SharedTable[A, B], initialSize = 32)
proc deinitSharedTable*[A, B](t: var SharedTable[A, B])
#module $std/socketstreams.nim
import std/net
import std/streams
type ReadSocketStream* = ref ReadSocketStreamObj
type ReadSocketStreamObj* = object of StreamObj
type WriteSocketStream* = ref WriteSocketStreamObj
type WriteSocketStreamObj* = object of ReadSocketStreamObj
proc newReadSocketStream*(s: Socket): owned ReadSocketStream
proc resetStream*(s: ReadSocketStream)
proc newWriteSocketStream*(s: Socket): owned WriteSocketStream
proc resetStream*(s: WriteSocketStream)
#module $std/ssl_certs.nim
iterator scanSSLCertificates*(useEnvVars = false): string
#module $std/ssl_config.nim
const CiphersModern*: auto
const CiphersIntermediate*: auto
const CiphersOld*: auto
#module $std/stackframes.nim
template procName*(): string =
  var name {.inject.}: auto
template getPFrame*(): PFrame =
  var framePtr {.inject.}: auto
template setFrameMsg*(msg: string, prefix = " ") =
  var fr {.inject.}: auto
#module $std/staticos.nim
proc staticFileExists*(filename: string): bool
proc staticDirExists*(dir: string): bool
type PathComponent* = enum
    pcFile, pcLinkToFile, pcDir, pcLinkToDir
proc staticWalkDir*(dir: string; relative = false): seq[tuple[kind: PathComponent, path: string]]
#module $std/stats.nim
type RunningStat* = object
    n*: int
    min*, max*, sum*: float
type RunningRegress* = object
    n*: int
    x_stats*: RunningStat
    y_stats*: RunningStat
proc clear*(s: var RunningStat)
proc push*(s: var RunningStat, x: float)
proc push*(s: var RunningStat, x: int)
proc push*(s: var RunningStat, x: openArray[float | int])
proc mean*(s: RunningStat): float
proc variance*(s: RunningStat): float
proc varianceS*(s: RunningStat): float
proc standardDeviation*(s: RunningStat): float
proc standardDeviationS*(s: RunningStat): float
proc skewness*(s: RunningStat): float
proc skewnessS*(s: RunningStat): float
proc kurtosis*(s: RunningStat): float
proc kurtosisS*(s: RunningStat): float
proc `+`*(a, b: RunningStat): RunningStat
proc `+=`*(a: var RunningStat, b: RunningStat)
proc `$`*(a: RunningStat): string
proc mean*[T](x: openArray[T]): float
proc variance*[T](x: openArray[T]): float
proc varianceS*[T](x: openArray[T]): float
proc standardDeviation*[T](x: openArray[T]): float
proc standardDeviationS*[T](x: openArray[T]): float
proc skewness*[T](x: openArray[T]): float
proc skewnessS*[T](x: openArray[T]): float
proc kurtosis*[T](x: openArray[T]): float
proc kurtosisS*[T](x: openArray[T]): float
proc clear*(r: var RunningRegress)
proc push*(r: var RunningRegress, x, y: float)
proc push*(r: var RunningRegress, x, y: int)
proc push*(r: var RunningRegress, x, y: openArray[float | int])
proc slope*(r: RunningRegress): float
proc intercept*(r: RunningRegress): float
proc correlation*(r: RunningRegress): float
proc `+`*(a, b: RunningRegress): RunningRegress
proc `+=`*(a: var RunningRegress, b: RunningRegress)
#module $std/strbasics.nim
proc add*(x: var string, y: openArray[char])
func setSlice*(s: var string, slice: Slice[int])
func strip*(a: var string, leading = true, trailing = true, chars: set[char] = whitespaces)
#module $std/streams.nim
import std/syncio
export FileMode
type Stream* = ref StreamObj
type StreamObj* = object of RootObj
    closeImpl*: proc(s: Stream)
    atEndImpl*: proc(s: Stream): bool
    setPositionImpl*: proc(s: Stream, pos: int)
    getPositionImpl*: proc(s: Stream): int
    readDataStrImpl*: proc(s: Stream, buffer: var string, slice: Slice[int]): int
    readLineImpl*: proc(s: Stream, line: var string): bool
    readDataImpl*: proc(s: Stream, buffer: pointer, bufLen: int): int
    peekDataImpl*: proc(s: Stream, buffer: pointer, bufLen: int): int
    writeDataImpl*: proc(s: Stream, buffer: pointer, bufLen: int)
    flushImpl*: proc(s: Stream)
proc flush*(s: Stream)
proc close*(s: Stream)
proc atEnd*(s: Stream): bool
proc setPosition*(s: Stream, pos: int)
proc getPosition*(s: Stream): int
proc readData*(s: Stream, buffer: pointer, bufLen: int): int
proc readDataStr*(s: Stream, buffer: var string, slice: Slice[int]): int
proc readAll*(s: Stream): string
proc peekData*(s: Stream, buffer: pointer, bufLen: int): int
proc writeData*(s: Stream, buffer: pointer, bufLen: int)
proc write*[T](s: Stream, x: T)
proc write*(s: Stream, x: string)
proc write*(s: Stream, args: varargs[string,`$`])
proc writeLine*(s: Stream, args: varargs[string,`$`])
proc read*[T](s: Stream, result: var T)
proc peek*[T](s: Stream, result: var T)
proc readChar*(s: Stream): char
proc peekChar*(s: Stream): char
proc readBool*(s: Stream): bool
proc peekBool*(s: Stream): bool
proc readInt8*(s: Stream): int8
proc peekInt8*(s: Stream): int8
proc readInt16*(s: Stream): int16
proc peekInt16*(s: Stream): int16
proc readInt32*(s: Stream): int32
proc peekInt32*(s: Stream): int32
proc readInt64*(s: Stream): int64
proc peekInt64*(s: Stream): int64
proc readUint8*(s: Stream): uint8
proc peekUint8*(s: Stream): uint8
proc readUint16*(s: Stream): uint16
proc peekUint16*(s: Stream): uint16
proc readUint32*(s: Stream): uint32
proc peekUint32*(s: Stream): uint32
proc readUint64*(s: Stream): uint64
proc peekUint64*(s: Stream): uint64
proc readFloat32*(s: Stream): float32
proc peekFloat32*(s: Stream): float32
proc readFloat64*(s: Stream): float64
proc peekFloat64*(s: Stream): float64
proc readStr*(s: Stream, length: int, str: var string)
proc readStr*(s: Stream, length: int): string
proc peekStr*(s: Stream, length: int, str: var string)
proc peekStr*(s: Stream, length: int): string
proc readLine*(s: Stream, line: var string): bool
proc peekLine*(s: Stream, line: var string): bool
proc readLine*(s: Stream): string
proc peekLine*(s: Stream): string
iterator lines*(s: Stream): string
type StringStream* = ref StringStreamObj
type StringStreamObj* = object of StreamObj
    data*: string
proc newStringStream*(s: string = ""): owned StringStream
proc newStringStream*(s: sink string = ""): owned StringStream
type FileStream* = ref FileStreamObj
type FileStreamObj* = object of Stream
proc newFileStream*(f: File): owned FileStream
proc newFileStream*(filename: string, mode: FileMode = fmRead, bufSize: int = -1): owned FileStream
proc openFileStream*(filename: string, mode: FileMode = fmRead, bufSize: int = -1): owned FileStream
type FileHandleStream* = ref FileHandleStreamObj
type FileHandleStreamObj* = object of Stream
    handle*: FileHandle
proc newFileHandleStream*(handle: FileHandle): owned FileHandleStream
proc newFileHandleStream*(filename: string, mode: FileMode): owned FileHandleStream
#module $std/streamwrapper.nim
type PipeOutStream*[T] = ref object of T
proc newPipeOutStream*[T](s: sink(ref T)): owned PipeOutStream[T]
#module $std/strformat.nim
proc alignString*(s: string, minimumWidth: int; align = '\0'; fill = ' '): string
type StandardFormatSpecifier* = object
    fill*, align*: char
    sign*: char
    alternateForm*: bool
    padWithZero*: bool
    minimumWidth*, precision*: int
    typ*: char
    endPosition*: int
proc parseStandardFormatSpecifier*(s: string; start = 0; ignoreUnknownSuffix = false): StandardFormatSpecifier
proc formatValue*[T: SomeInteger](result: var string; value: T; specifier: static string)
proc formatValue*[T: SomeInteger](result: var string; value: T; specifier: string)
proc formatValue*(result: var string; value: SomeFloat; specifier: static string)
proc formatValue*(result: var string; value: SomeFloat; specifier: string)
proc formatValue*(result: var string; value: string; specifier: static string)
proc formatValue*(result: var string; value: string; specifier: string)
template fmt*(pattern: static string; openChar: static char, closeChar: static char): string
template fmt*(pattern: static string): untyped
template `&`*(pattern: string): string
#module $std/strmisc.nim
func expandTabs*(s: string, tabSize: int = 8): string
func partition*(s: string, sep: string, right: bool = false): (string, string, string)
func rpartition*(s: string, sep: string): (string, string, string)
#module $std/strscans.nim
macro scanf*(input: string; pattern: static[string]; results: varargs[typed]): bool
macro scanTuple*(input: untyped; pattern: static[string]; matcherTypes: varargs[untyped]): untyped
template atom*(input: string; idx: int; c: char): bool
template atom*(input: string; idx: int; s: set[char]): bool
template hasNxt*(input: string; idx: int): bool
template success*(x: int): bool
template nxt*(input: string; idx: int; step: int = 1)
macro scanp*(input, idx: typed; pattern: varargs[untyped]): bool
#module $std/strtabs.nim
const nimrtl*: auto
type StringTableMode* = enum
    modeCaseSensitive, modeCaseInsensitive, modeStyleInsensitive
type StringTableObj* = object of RootObj
type StringTableRef* = ref StringTableObj
type FormatFlag* = enum
    useEnvironment, useEmpty, useKey
proc mode*(t: StringTableRef): StringTableMode
iterator pairs*(t: StringTableRef): tuple[key, value: string]
iterator keys*(t: StringTableRef): string
iterator values*(t: StringTableRef): string
proc len*(t: StringTableRef): int
proc `[]`*(t: StringTableRef, key: string): var string
proc getOrDefault*(t: StringTableRef; key: string, default: string = ""): string
proc hasKey*(t: StringTableRef, key: string): bool
proc contains*(t: StringTableRef, key: string): bool
proc `[]=`*(t: StringTableRef, key, val: string)
proc newStringTable*(mode: StringTableMode): owned(StringTableRef)
proc newStringTable*(keyValuePairs: varargs[string], mode: StringTableMode): owned(StringTableRef)
proc newStringTable*(keyValuePairs: varargs[tuple[key, val: string]], mode: StringTableMode = modeCaseSensitive): owned(StringTableRef)
proc clear*(s: StringTableRef, mode: StringTableMode)
proc clear*(s: StringTableRef)
proc del*(t: StringTableRef, key: string)
proc `$`*(t: StringTableRef): string
proc `%`*(f: string, t: StringTableRef, flags: set[FormatFlag] = { }): string
#module $std/strutils.nim
from std / unicode import toLower, toUpper
export toLower, toUpper
const nimrtl*: auto
const Whitespace* = { ' ', '\t', '\v', '\r', '\l', '\f' }
const Letters* = { 'A'..'Z', 'a'..'z' }
const UppercaseLetters* = { 'A'..'Z' }
const LowercaseLetters* = { 'a'..'z' }
const PunctuationChars* = { '!'..'/', ':'..'@', '['..'`', '{'..'~' }
const Digits* = { '0'..'9' }
const HexDigits* = { '0'..'9', 'A'..'F', 'a'..'f' }
const IdentChars* = { 'a'..'z', 'A'..'Z', '0'..'9', '_' }
const IdentStartChars* = { 'a'..'z', 'A'..'Z', '_' }
const Newlines* = { '\13', '\10' }
const PrintableChars* = Letters + Digits + PunctuationChars + Whitespace
const AllChars* = { '\x00'..'\xFF' }
func isAlphaAscii*(c: char): bool
func isAlphaNumeric*(c: char): bool
func isDigit*(c: char): bool
func isSpaceAscii*(c: char): bool
func isLowerAscii*(c: char): bool
func isUpperAscii*(c: char): bool
func toLowerAscii*(c: char): char
func toLowerAscii*(s: string): string
func toUpperAscii*(c: char): char
func toUpperAscii*(s: string): string
func capitalizeAscii*(s: string): string
func nimIdentNormalize*(s: string): string
func normalize*(s: string): string
func cmpIgnoreCase*(a, b: string): int
func cmpIgnoreStyle*(a, b: string): int
iterator split*(s: string, sep: char, maxsplit: int = -1): string
iterator split*(s: string, seps: set[char] = Whitespace, maxsplit: int = -1): string
iterator split*(s: string, sep: string, maxsplit: int = -1): string
iterator rsplit*(s: string, sep: char, maxsplit: int = -1): string
iterator rsplit*(s: string, seps: set[char] = Whitespace, maxsplit: int = -1): string
iterator rsplit*(s: string, sep: string, maxsplit: int = -1, keepSeparators: bool = false): string
iterator splitLines*(s: string, keepEol = false): string
iterator splitWhitespace*(s: string, maxsplit: int = -1): string
func split*(s: string, sep: char, maxsplit: int = -1): seq[string]
func split*(s: string, seps: set[char] = Whitespace, maxsplit: int = -1): seq[string]
func split*(s: string, sep: string, maxsplit: int = -1): seq[string]
func rsplit*(s: string, sep: char, maxsplit: int = -1): seq[string]
func rsplit*(s: string, seps: set[char] = Whitespace, maxsplit: int = -1): seq[string]
func rsplit*(s: string, sep: string, maxsplit: int = -1): seq[string]
func splitLines*(s: string, keepEol = false): seq[string]
func splitWhitespace*(s: string, maxsplit: int = -1): seq[string]
func toBin*(x: BiggestInt, len: Positive): string
func toOct*(x: BiggestInt, len: Positive): string
func toHex*[T: SomeInteger](x: T, len: Positive): string
func toHex*[T: SomeInteger](x: T): string
func toHex*(s: string): string
func toOctal*(c: char): string
func fromBin*[T: SomeInteger](s: string): T
func fromOct*[T: SomeInteger](s: string): T
func fromHex*[T: SomeInteger](s: string): T
func intToStr*(x: int, minchars: Positive = 1): string
func parseInt*(s: string): int
func parseBiggestInt*(s: string): BiggestInt
func parseUInt*(s: string): uint
func parseBiggestUInt*(s: string): BiggestUInt
func parseFloat*(s: string): float
func parseBinInt*(s: string): int
func parseOctInt*(s: string): int
func parseHexInt*(s: string): int
func parseHexStr*(s: string): string
func parseBool*(s: string): bool
func parseEnum*[T: enum](s: string): T
func parseEnum*[T: enum](s: string, default: T): T
func repeat*(c: char, count: Natural): string
func repeat*(s: string, n: Natural): string
func spaces*(n: Natural): string
func align*(s: string, count: Natural, padding = ' '): string
func alignLeft*(s: string, count: Natural, padding = ' '): string
func center*(s: string, width: int, fillChar: char = ' '): string
func indent*(s: string, count: Natural, padding: string = " "): string
func unindent*(s: string, count: Natural = int.high, padding: string = " "): string
func indentation*(s: string): Natural
func dedent*(s: string, count: Natural = indentation(s)): string
func delete*(s: var string, slice: Slice[int])
func delete*(s: var string, first, last: int)
func startsWith*(s: string, prefix: char): bool
func startsWith*(s, prefix: string): bool
func endsWith*(s: string, suffix: char): bool
func endsWith*(s, suffix: string): bool
func continuesWith*(s, substr: string, start: Natural): bool
func removePrefix*(s: var string, chars: set[char] = Newlines)
func removePrefix*(s: var string, c: char)
func removePrefix*(s: var string, prefix: string)
func removeSuffix*(s: var string, chars: set[char] = Newlines)
func removeSuffix*(s: var string, c: char)
func removeSuffix*(s: var string, suffix: string)
func addSep*(dest: var string, sep = ", ", startLen: Natural = 0)
func allCharsInSet*(s: string, theSet: set[char]): bool
func abbrev*(s: string, possibilities: openArray[string]): int
func join*(a: openArray[string], sep: string = ""): string
proc join*[T: not string](a: openArray[T], sep: string = ""): string
type SkipTable* = array[char, int]
func initSkipTable*(a: var SkipTable, sub: string)
func initSkipTable*(sub: string): SkipTable
func find*(a: SkipTable, s, sub: string, start: Natural = 0, last = -1): int
func find*(s: string, sub: char, start: Natural = 0, last = -1): int
func find*(s: string, chars: set[char], start: Natural = 0, last = -1): int
func find*(s, sub: string, start: Natural = 0, last = -1): int
func rfind*(s: string, sub: char, start: Natural = 0, last = -1): int
func rfind*(s: string, chars: set[char], start: Natural = 0, last = -1): int
func rfind*(s, sub: string, start: Natural = 0, last = -1): int
func count*(s: string, sub: char): int
func count*(s: string, subs: set[char]): int
func count*(s: string, sub: string, overlapping: bool = false): int
func countLines*(s: string): int
func contains*(s, sub: string): bool
func contains*(s: string, chars: set[char]): bool
func replace*(s, sub: string, by = ""): string
func replace*(s: string, sub, by: char): string
func replaceWord*(s, sub: string, by = ""): string
func multiReplace*(s: string, replacements: varargs[(string, string)]): string
func multiReplace*(s: openArray[char]; replacements: varargs[(set[char], char)]): string
func insertSep*(s: string, sep = '_', digits = 3): string
func escape*(s: string, prefix = "\"", suffix = "\""): string
func unescape*(s: string, prefix = "\"", suffix = "\""): string
func validIdentifier*(s: string): bool
type FloatFormatMode* = enum
    ffDefault, ffDecimal, ffScientific
func formatBiggestFloat*(f: BiggestFloat, format: FloatFormatMode = ffDefault, precision: range[-1..32] = 16; decimalSep = '.'): string
func formatFloat*(f: float, format: FloatFormatMode = ffDefault, precision: range[-1..32] = 16; decimalSep = '.'): string
func trimZeros*(x: var string; decimalSep = '.')
type BinaryPrefixMode* = enum
    bpIEC, bpColloquial
func formatSize*(bytes: int64, decimalSep = '.', prefix = bpIEC, includeSpace = false): string
func formatEng*(f: BiggestFloat, precision: range[0..32] = 10, trim: bool = true, siPrefix: bool = false, unit: string = "", decimalSep = '.', useUnitSpace = false): string
func addf*(s: var string, formatstr: string, a: varargs[string,`$`])
func `%`*(formatstr: string, a: openArray[string]): string
func `%`*(formatstr, a: string): string
func format*(formatstr: string, a: varargs[string,`$`]): string
func strip*(s: string, leading = true, trailing = true, chars: set[char] = Whitespace): string
func stripLineEnd*(s: var string)
iterator tokenize*(s: string, seps: set[char] = Whitespace): tuple[token: string, isSep: bool]
func isEmptyOrWhitespace*(s: string): bool
#module $std/sugar.nim
macro `=>`*(p, b: untyped): untyped
macro `->`*(p, b: untyped): untyped
macro dump*(x: untyped): untyped
macro dumpToString*(x: untyped): string
macro capture*(locals: varargs[typed], body: untyped): untyped
macro dup*[T](arg: T, calls: varargs[untyped]): T
macro collect*(init, body: untyped): untyped
macro collect*(body: untyped): untyped
#module $std/symlinks.nim
from std / paths import Path, ReadDirEffect
proc symlinkExists*(link: Path): bool
proc createSymlink*(src, dest: Path)
proc expandSymlink*(symlinkPath: Path): Path
#module $std/syncio.nim
const nimrtl*: auto
from system / ansi_c import c_memchr, CFilePtr
type File* = CFilePtr
type FileMode* = enum
    fmRead, fmWrite, fmReadWrite, fmReadWriteExisting, fmAppend
type FileSeekPos* = enum
    fspSet, fspCur, fspEnd
type FileHandle* = int
var stdin*: File
var stdout*: File
var stderr*: File
template stdmsg*: File
proc readBuffer*(f: File, buffer: pointer, len: Natural): int
proc readBytes*(f: File, a: var openArray[int8 | uint8], start, len: Natural): int
proc readChars*(f: File, a: var openArray[char]): int
proc readChars*(f: File, a: var openArray[char], start, len: Natural): int
proc write*(f: File, c: cstring)
proc writeBuffer*(f: File, buffer: pointer, len: Natural): int
proc writeBytes*(f: File, a: openArray[int8 | uint8], start, len: Natural): int
proc writeChars*(f: File, a: openArray[char], start, len: Natural): int
proc write*(f: File, s: string)
proc close*(f: File)
proc readChar*(f: File): char
proc flushFile*(f: File)
proc getFileHandle*(f: File): FileHandle
proc getOsFileHandle*(f: File): FileHandle
proc setInheritable*(f: FileHandle, inheritable: bool): bool
proc readLine*(f: File, line: var string): bool
proc readLine*(f: File): string
proc write*(f: File, i: int)
proc write*(f: File, i: BiggestInt)
proc write*(f: File, b: bool)
proc write*(f: File, r: float32)
proc write*(f: File, r: BiggestFloat)
proc write*(f: File, c: char)
proc write*(f: File, a: varargs[string,`$`])
proc endOfFile*(f: File): bool
proc readAll*(file: File): string
proc writeLine*[Ty](f: File, x: varargs[Ty,`$`])
proc open*(f: var File, filename: string, mode: FileMode = fmRead, bufSize: int = -1): bool
proc reopen*(f: File, filename: string, mode: FileMode = fmRead): bool
proc open*(f: var File, filehandle: FileHandle, mode: FileMode = fmRead): bool
proc open*(filename: string, mode: FileMode = fmRead, bufSize: int = -1): File
proc setFilePos*(f: File, pos: int64, relativeTo: FileSeekPos = fspSet)
proc getFilePos*(f: File): int64
proc getFileSize*(f: File): int64
proc setStdIoUnbuffered*()
proc readFile*(filename: string): string
proc writeFile*(filename, content: string)
proc writeFile*(filename: string, content: openArray[byte])
proc readLines*(filename: string, n: Natural): seq[string]
template readLines*(filename: string): seq[string]
iterator lines*(filename: string): string
iterator lines*(f: File): string
template `&=`*(f: File, x: typed)
#module $std/sysatomics.nim
type AtomType* = SomeNumber | pointer | ptr | char | bool
type AtomMemModel* = distinct cint
var ATOMIC_RELAXED*: AtomMemModel
var ATOMIC_CONSUME*: AtomMemModel
var ATOMIC_ACQUIRE*: AtomMemModel
var ATOMIC_RELEASE*: AtomMemModel
var ATOMIC_ACQ_REL*: AtomMemModel
var ATOMIC_SEQ_CST*: AtomMemModel
proc atomicLoadN*[T: AtomType](p: ptr T, mem: AtomMemModel): T
proc atomicLoad*[T: AtomType](p, ret: ptr T, mem: AtomMemModel)
proc atomicStoreN*[T: AtomType](p: ptr T, val: T, mem: AtomMemModel)
proc atomicStore*[T: AtomType](p, val: ptr T, mem: AtomMemModel)
proc atomicExchangeN*[T: AtomType](p: ptr T, val: T, mem: AtomMemModel): T
proc atomicExchange*[T: AtomType](p, val, ret: ptr T, mem: AtomMemModel)
proc atomicCompareExchangeN*[T: AtomType](p, expected: ptr T, desired: T, weak: bool, success_memmodel: AtomMemModel, failure_memmodel: AtomMemModel): bool
proc atomicCompareExchange*[T: AtomType](p, expected, desired: ptr T, weak: bool, success_memmodel: AtomMemModel, failure_memmodel: AtomMemModel): bool
proc atomicAddFetch*[T: AtomType](p: ptr T, val: T, mem: AtomMemModel): T
proc atomicSubFetch*[T: AtomType](p: ptr T, val: T, mem: AtomMemModel): T
proc atomicOrFetch*[T: AtomType](p: ptr T, val: T, mem: AtomMemModel): T
proc atomicAndFetch*[T: AtomType](p: ptr T, val: T, mem: AtomMemModel): T
proc atomicXorFetch*[T: AtomType](p: ptr T, val: T, mem: AtomMemModel): T
proc atomicNandFetch*[T: AtomType](p: ptr T, val: T, mem: AtomMemModel): T
proc atomicFetchAdd*[T: AtomType](p: ptr T, val: T, mem: AtomMemModel): T
proc atomicFetchSub*[T: AtomType](p: ptr T, val: T, mem: AtomMemModel): T
proc atomicFetchOr*[T: AtomType](p: ptr T, val: T, mem: AtomMemModel): T
proc atomicFetchAnd*[T: AtomType](p: ptr T, val: T, mem: AtomMemModel): T
proc atomicFetchXor*[T: AtomType](p: ptr T, val: T, mem: AtomMemModel): T
proc atomicFetchNand*[T: AtomType](p: ptr T, val: T, mem: AtomMemModel): T
proc atomicTestAndSet*(p: pointer, mem: AtomMemModel): bool
proc atomicClear*(p: pointer, mem: AtomMemModel)
proc atomicThreadFence*(mem: AtomMemModel)
proc atomicSignalFence*(mem: AtomMemModel)
proc atomicAlwaysLockFree*(size: int, p: pointer): bool
proc atomicIsLockFree*(size: int, p: pointer): bool
template fence*()
const ATOMIC_RELAXED* = 0.AtomMemModel
const ATOMIC_CONSUME* = 1.AtomMemModel
const ATOMIC_ACQUIRE* = 2.AtomMemModel
const ATOMIC_RELEASE* = 3.AtomMemModel
const ATOMIC_ACQ_REL* = 4.AtomMemModel
const ATOMIC_SEQ_CST* = 5.AtomMemModel
proc fence*()
proc atomicStoreN*[T: AtomType](p: ptr T, val: T, mem: static[AtomMemModel])
proc atomicLoadN*[T: AtomType](p: ptr T, mem: static[AtomMemModel]): T
proc atomicCompareExchangeN*[T: ptr](p, expected: ptr T, desired: T, weak: bool, success_memmodel: AtomMemModel, failure_memmodel: AtomMemModel): bool
proc atomicExchangeN*[T: ptr](p: ptr T, val: T, mem: AtomMemModel): T
proc addAndFetch*(p: ptr int, val: int): int
proc atomicInc*(memLoc: var int, x: int = 1): int
proc atomicDec*(memLoc: var int, x: int = 1): int
proc cas*[T: bool | int | ptr](p: ptr T; oldValue, newValue: T): bool
proc cpuRelax*
#module $std/sysrand.nim
proc urandom*(dest: var openArray[byte]): bool
proc urandom*(size: Natural): seq[byte]
#module $std/system.nim
type int* {.magic.}
type int8* {.magic.}
type int16* {.magic.}
type int32* {.magic.}
type int64* {.magic.}
type uint* {.magic.}
type uint8* {.magic.}
type uint16* {.magic.}
type uint32* {.magic.}
type uint64* {.magic.}
type float* {.magic.}
type float32* {.magic.}
type float64* {.magic.}
type char* {.magic.}
type string* {.magic.}
type cstring* {.magic.}
type pointer* {.magic.}
type typedesc* {.magic.}
type `ptr`*[T] {.magic.}
type `ref`*[T] {.magic.}
type void* {.magic.}
type auto* {.magic.}
type any* = distinct auto
type untyped* {.magic.}
type typed* {.magic.}
type bool* {.magic.} = enum
    false, true
const on* = true
const off* = false
type SomeSignedInt* = int | int8 | int16 | int32 | int64
type SomeUnsignedInt* = uint | uint8 | uint16 | uint32 | uint64
type SomeInteger* = SomeSignedInt | SomeUnsignedInt
type SomeFloat* = float | float32 | float64
type SomeNumber* = SomeInteger | SomeFloat
type SomeOrdinal* = int | int8 | int16 | int32 | int64 | bool | enum | uint | uint8 | uint16 | uint32 | uint64
proc `not`*(x: bool): bool
proc `and`*(x, y: bool): bool
proc `or`*(x, y: bool): bool
proc `xor`*(x, y: bool): bool
func zeroDefault*[T](_: typedesc[T]): T
const NimMajor*: int
const NimMinor*: int
const NimPatch*: int
let nimvm*: bool
const isMainModule*: bool
const CompileDate*: string
const CompileTime*: string
proc defined*(x: untyped): bool
proc declared*(x: untyped): bool
proc declaredInScope*(x: untyped): bool
proc compiles*(x: untyped): bool
proc astToStr*[T](x: T): string
proc runnableExamples*(rdoccmd = "", body: untyped)
proc compileOption*(option: string): bool
proc compileOption*(option, arg: string): bool
template currentSourcePath*: string
proc slurp*(filename: string): string
proc staticRead*(filename: string): string
proc gorge*(command: string, input = "", cache = ""): string
proc staticExec*(command: string, input = "", cache = ""): string
proc gorgeEx*(command: string, input = "", cache = ""): tuple[output: string, exitCode: int]
type `static`*[T] {.magic.}
type `type`*[T] {.magic.}
type TypeOfMode* = enum
    typeOfProc, typeOfIter
type TypeOfModifiers* = enum
    CompatibleTypeModifiers, RemoveTypeModifiers, KeepTypeModifiers
proc typeof*(x: untyped; mode = typeOfIter; modifierMode = CompatibleTypeModifiers): typedesc
proc `or`*(a, b: typedesc): typedesc
proc `and`*(a, b: typedesc): typedesc
proc `not`*(a: typedesc): typedesc
type iterable*[T] {.magic.}
type Ordinal*[T] {.magic.}
proc `addr`*[T](x: T): ptr T
proc unsafeAddr*[T](x: T): ptr T
proc new*[T](a: var ref T, finalizer: proc(x: T))
proc new*[T](a: var ref T, finalizer: proc(x: ref T))
proc `=wasMoved`*[T](obj: var T)
proc wasMoved*[T](obj: var T)
proc move*[T](x: var T): T
proc ensureMove*[T](x: T): T
type range*[T] {.magic.}
type array*[I, T] {.magic.}
type openArray*[T] {.magic.}
type varargs*[T] {.magic.}
type seq*[T] {.magic.}
type set*[T] {.magic.}
type UncheckedArray*[T] {.magic.}
type sink*[T] {.magic.}
type lent*[T] {.magic.}
proc high*[T: Ordinal | enum | range](x: T): T
proc high*[T: Ordinal | enum | range](x: typedesc[T]): T
proc high*[T](x: openArray[T]): int
proc high*[I, T](x: array[I, T]): I
proc high*[I, T](x: typedesc[array[I, T]]): I
proc high*(x: cstring): int
proc high*(x: string): int
proc low*[T: Ordinal | enum | range](x: T): T
proc low*[T: Ordinal | enum | range](x: typedesc[T]): T
proc low*[T](x: openArray[T]): int
proc low*[I, T](x: array[I, T]): I
proc low*[I, T](x: typedesc[array[I, T]]): I
proc low*(x: cstring): int
proc low*(x: string): int
proc shallowCopy*[T](x: var T, y: T)
proc `=`*[T](dest: var T; src: T)
proc `=copy`*[T](dest: var T; src: T)
proc `=destroy`*[T](x: T)
proc `=destroy`*[T](x: var T)
proc `=destroy`*(x: string)
proc `=destroy`*[T](x: seq[T])
proc `=destroy`*[T](x: ref T)
proc `=dup`*[T](x: T): T
proc `=sink`*[T](x: var T; y: T)
proc `=trace`*[T](x: var T; env: pointer)
type HSlice*[T, U] = object
    a*: T
    b*: U
type Slice*[T] = HSlice[T, T]
proc `..`*[T, U](a: sink T, b: sink U): HSlice[T, U]
proc `..`*[T](b: sink T): HSlice[int, T]
proc succ*[T: Ordinal, V: SomeInteger](x: T, y: V = 1): T
proc pred*[T: Ordinal, V: SomeInteger](x: T, y: V = 1): T
proc inc*[T: Ordinal, V: SomeInteger](x: var T, y: V = 1)
proc dec*[T: Ordinal, V: SomeInteger](x: var T, y: V = 1)
proc `+`*(x: int): int
proc `+`*(x: int8): int8
proc `+`*(x: int16): int16
proc `+`*(x: int32): int32
proc `+`*(x: int64): int64
proc `-`*(x: int): int
proc `-`*(x: int8): int8
proc `-`*(x: int16): int16
proc `-`*(x: int32): int32
proc `-`*(x: int64): int64
proc `not`*(x: int): int
proc `not`*(x: int8): int8
proc `not`*(x: int16): int16
proc `not`*(x: int32): int32
proc `not`*(x: int64): int64
proc `+`*(x, y: int): int
proc `+`*(x, y: int8): int8
proc `+`*(x, y: int16): int16
proc `+`*(x, y: int32): int32
proc `+`*(x, y: int64): int64
proc `-`*(x, y: int): int
proc `-`*(x, y: int8): int8
proc `-`*(x, y: int16): int16
proc `-`*(x, y: int32): int32
proc `-`*(x, y: int64): int64
proc `*`*(x, y: int): int
proc `*`*(x, y: int8): int8
proc `*`*(x, y: int16): int16
proc `*`*(x, y: int32): int32
proc `*`*(x, y: int64): int64
proc `div`*(x, y: int): int
proc `div`*(x, y: int8): int8
proc `div`*(x, y: int16): int16
proc `div`*(x, y: int32): int32
proc `div`*(x, y: int64): int64
proc `mod`*(x, y: int): int
proc `mod`*(x, y: int8): int8
proc `mod`*(x, y: int16): int16
proc `mod`*(x, y: int32): int32
proc `mod`*(x, y: int64): int64
proc `shr`*(x: int, y: SomeInteger): int
proc `shr`*(x: int8, y: SomeInteger): int8
proc `shr`*(x: int16, y: SomeInteger): int16
proc `shr`*(x: int32, y: SomeInteger): int32
proc `shr`*(x: int64, y: SomeInteger): int64
proc `shl`*(x: int, y: SomeInteger): int
proc `shl`*(x: int8, y: SomeInteger): int8
proc `shl`*(x: int16, y: SomeInteger): int16
proc `shl`*(x: int32, y: SomeInteger): int32
proc `shl`*(x: int64, y: SomeInteger): int64
proc ashr*(x: int, y: SomeInteger): int
proc ashr*(x: int8, y: SomeInteger): int8
proc ashr*(x: int16, y: SomeInteger): int16
proc ashr*(x: int32, y: SomeInteger): int32
proc ashr*(x: int64, y: SomeInteger): int64
proc `and`*(x, y: int): int
proc `and`*(x, y: int8): int8
proc `and`*(x, y: int16): int16
proc `and`*(x, y: int32): int32
proc `and`*(x, y: int64): int64
proc `or`*(x, y: int): int
proc `or`*(x, y: int8): int8
proc `or`*(x, y: int16): int16
proc `or`*(x, y: int32): int32
proc `or`*(x, y: int64): int64
proc `xor`*(x, y: int): int
proc `xor`*(x, y: int8): int8
proc `xor`*(x, y: int16): int16
proc `xor`*(x, y: int32): int32
proc `xor`*(x, y: int64): int64
proc `not`*(x: uint): uint
proc `not`*(x: uint8): uint8
proc `not`*(x: uint16): uint16
proc `not`*(x: uint32): uint32
proc `not`*(x: uint64): uint64
proc `shr`*(x: uint, y: SomeInteger): uint
proc `shr`*(x: uint8, y: SomeInteger): uint8
proc `shr`*(x: uint16, y: SomeInteger): uint16
proc `shr`*(x: uint32, y: SomeInteger): uint32
proc `shr`*(x: uint64, y: SomeInteger): uint64
proc `shl`*(x: uint, y: SomeInteger): uint
proc `shl`*(x: uint8, y: SomeInteger): uint8
proc `shl`*(x: uint16, y: SomeInteger): uint16
proc `shl`*(x: uint32, y: SomeInteger): uint32
proc `shl`*(x: uint64, y: SomeInteger): uint64
proc `and`*(x, y: uint): uint
proc `and`*(x, y: uint8): uint8
proc `and`*(x, y: uint16): uint16
proc `and`*(x, y: uint32): uint32
proc `and`*(x, y: uint64): uint64
proc `or`*(x, y: uint): uint
proc `or`*(x, y: uint8): uint8
proc `or`*(x, y: uint16): uint16
proc `or`*(x, y: uint32): uint32
proc `or`*(x, y: uint64): uint64
proc `xor`*(x, y: uint): uint
proc `xor`*(x, y: uint8): uint8
proc `xor`*(x, y: uint16): uint16
proc `xor`*(x, y: uint32): uint32
proc `xor`*(x, y: uint64): uint64
proc `+`*(x, y: uint): uint
proc `+`*(x, y: uint8): uint8
proc `+`*(x, y: uint16): uint16
proc `+`*(x, y: uint32): uint32
proc `+`*(x, y: uint64): uint64
proc `-`*(x, y: uint): uint
proc `-`*(x, y: uint8): uint8
proc `-`*(x, y: uint16): uint16
proc `-`*(x, y: uint32): uint32
proc `-`*(x, y: uint64): uint64
proc `*`*(x, y: uint): uint
proc `*`*(x, y: uint8): uint8
proc `*`*(x, y: uint16): uint16
proc `*`*(x, y: uint32): uint32
proc `*`*(x, y: uint64): uint64
proc `div`*(x, y: uint): uint
proc `div`*(x, y: uint8): uint8
proc `div`*(x, y: uint16): uint16
proc `div`*(x, y: uint32): uint32
proc `div`*(x, y: uint64): uint64
proc `mod`*(x, y: uint): uint
proc `mod`*(x, y: uint8): uint8
proc `mod`*(x, y: uint16): uint16
proc `mod`*(x, y: uint32): uint32
proc `mod`*(x, y: uint64): uint64
proc `+=`*[T: SomeInteger](x: var T, y: T)
proc `-=`*[T: SomeInteger](x: var T, y: T)
proc `*=`*[T: SomeInteger](x: var T, y: T)
proc `+`*(x: float32): float32
proc `-`*(x: float32): float32
proc `+`*(x, y: float32): float32
proc `-`*(x, y: float32): float32
proc `*`*(x, y: float32): float32
proc `/`*(x, y: float32): float32
proc `+`*(x: float): float
proc `-`*(x: float): float
proc `+`*(x, y: float): float
proc `-`*(x, y: float): float
proc `*`*(x, y: float): float
proc `/`*(x, y: float): float
proc `+=`*[T: float | float32 | float64](x: var T, y: T)
proc `-=`*[T: float | float32 | float64](x: var T, y: T)
proc `*=`*[T: float | float32 | float64](x: var T, y: T)
proc `/=`*(x: var float64, y: float64)
proc `/=`*[T: float | float32](x: var T, y: T)
proc `+%`*(x, y: int): int
proc `+%`*(x, y: int8): int8
proc `+%`*(x, y: int16): int16
proc `+%`*(x, y: int32): int32
proc `+%`*(x, y: int64): int64
proc `-%`*(x, y: int): int
proc `-%`*(x, y: int8): int8
proc `-%`*(x, y: int16): int16
proc `-%`*(x, y: int32): int32
proc `-%`*(x, y: int64): int64
proc `*%`*(x, y: int): int
proc `*%`*(x, y: int8): int8
proc `*%`*(x, y: int16): int16
proc `*%`*(x, y: int32): int32
proc `*%`*(x, y: int64): int64
proc `/%`*(x, y: int): int
proc `/%`*(x, y: int8): int8
proc `/%`*(x, y: int16): int16
proc `/%`*(x, y: int32): int32
proc `/%`*(x, y: int64): int64
proc `%%`*(x, y: int): int
proc `%%`*(x, y: int8): int8
proc `%%`*(x, y: int16): int16
proc `%%`*(x, y: int32): int32
proc `%%`*(x, y: int64): int64
proc `==`*[Enum: enum](x, y: Enum): bool
proc `==`*(x, y: pointer): bool
proc `==`*(x, y: string): bool
proc `==`*(x, y: char): bool
proc `==`*(x, y: bool): bool
proc `==`*[T](x, y: set[T]): bool
proc `==`*[T](x, y: ref T): bool
proc `==`*[T](x, y: ptr T): bool
proc `==`*[T: proc | iterator](x, y: T): bool
proc isNil*(x: string): bool
proc `==`*(x: string; y: typeof(nil) | typeof(nil)): bool
proc `==`*(x: typeof(nil) | typeof(nil); y: string): bool
proc `<=`*[Enum: enum](x, y: Enum): bool
proc `<=`*(x, y: string): bool
proc `<=`*(x, y: char): bool
proc `<=`*[T](x, y: set[T]): bool
proc `<=`*(x, y: bool): bool
proc `<=`*[T](x, y: ref T): bool
proc `<=`*(x, y: pointer): bool
proc `<`*[Enum: enum](x, y: Enum): bool
proc `<`*(x, y: string): bool
proc `<`*(x, y: char): bool
proc `<`*[T](x, y: set[T]): bool
proc `<`*(x, y: bool): bool
proc `<`*[T](x, y: ref T): bool
proc `<`*[T](x, y: ptr T): bool
proc `<`*(x, y: pointer): bool
template `!=`*(x, y: untyped): untyped
template `>=`*(x, y: untyped): untyped
template `>`*(x, y: untyped): untyped
proc `==`*(x, y: int): bool
proc `==`*(x, y: int8): bool
proc `==`*(x, y: int16): bool
proc `==`*(x, y: int32): bool
proc `==`*(x, y: int64): bool
proc `<=`*(x, y: int): bool
proc `<=`*(x, y: int8): bool
proc `<=`*(x, y: int16): bool
proc `<=`*(x, y: int32): bool
proc `<=`*(x, y: int64): bool
proc `<`*(x, y: int): bool
proc `<`*(x, y: int8): bool
proc `<`*(x, y: int16): bool
proc `<`*(x, y: int32): bool
proc `<`*(x, y: int64): bool
proc `<=`*(x, y: uint): bool
proc `<=`*(x, y: uint8): bool
proc `<=`*(x, y: uint16): bool
proc `<=`*(x, y: uint32): bool
proc `<=`*(x, y: uint64): bool
proc `<`*(x, y: uint): bool
proc `<`*(x, y: uint8): bool
proc `<`*(x, y: uint16): bool
proc `<`*(x, y: uint32): bool
proc `<`*(x, y: uint64): bool
proc `<=%`*(x, y: int): bool
proc `<=%`*(x, y: int8): bool
proc `<=%`*(x, y: int16): bool
proc `<=%`*(x, y: int32): bool
proc `<=%`*(x, y: int64): bool
proc `<%`*(x, y: int): bool
proc `<%`*(x, y: int8): bool
proc `<%`*(x, y: int16): bool
proc `<%`*(x, y: int32): bool
proc `<%`*(x, y: int64): bool
template `>=%`*(x, y: untyped): untyped
template `>%`*(x, y: untyped): untyped
proc `==`*(x, y: uint): bool
proc `==`*(x, y: uint8): bool
proc `==`*(x, y: uint16): bool
proc `==`*(x, y: uint32): bool
proc `==`*(x, y: uint64): bool
proc `<=`*(x, y: float32): bool
proc `<=`*(x, y: float): bool
proc `<`*(x, y: float32): bool
proc `<`*(x, y: float): bool
proc `==`*(x, y: float32): bool
proc `==`*(x, y: float): bool
proc min*(x, y: int): int
proc min*(x, y: int8): int8
proc min*(x, y: int16): int16
proc min*(x, y: int32): int32
proc min*(x, y: int64): int64
proc min*(x, y: float32): float32
proc min*(x, y: float64): float64
proc min*[T: not SomeFloat](x, y: T): T
proc max*(x, y: int): int
proc max*(x, y: int8): int8
proc max*(x, y: int16): int16
proc max*(x, y: int32): int32
proc max*(x, y: int64): int64
proc max*(x, y: float32): float32
proc max*(x, y: float64): float64
proc max*[T: not SomeFloat](x, y: T): T
proc min*[T](x: openArray[T]): T
proc max*[T](x: openArray[T]): T
proc clamp*[T](x, a, b: T): T
proc `==`*[I, T](x, y: array[I, T]): bool
proc `==`*[T](x, y: openArray[T]): bool
proc `==`*[T](x, y: seq[T]): bool
const appType*: string
const nimrtl*: auto
type PNimType* = ptr TNimType
type byte* = uint8
type Natural* = range[0..high(int)]
type Positive* = range[1..high(int)]
type RootObj* {.inheritable.} = object
type RootRef* = ref RootObj
type RootEffect* = object of RootObj
type StackTraceEntry* = object
    procname*: cstring
    line*: int
    filename*: cstring
    frameMsg*: string
    programCounter*: uint
    procnameStr*, filenameStr*: string
type Exception* {.magic.} = object of RootObj
    parent*: ref Exception
    name*: cstring
    msg*: string
    trace*: string
    trace*: seq[StackTraceEntry]
type Defect* = object of Exception
type CatchableError* = object of Exception
type TimeEffect* = object of RootEffect
type IOEffect* = object of RootEffect
type ReadIOEffect* = object of IOEffect
type WriteIOEffect* = object of IOEffect
type ExecIOEffect* = object of IOEffect
type IOError* = object of CatchableError
type EOFError* = object of IOError
type OSError* = object of CatchableError
    errorCode*: int32
type LibraryError* = object of OSError
type ResourceExhaustedError* = object of CatchableError
type ArithmeticDefect* = object of Defect
type DivByZeroDefect* = object of ArithmeticDefect
type OverflowDefect* = object of ArithmeticDefect
type AccessViolationDefect* = object of Defect
type AssertionDefect* = object of Defect
type ValueError* = object of CatchableError
type KeyError* = object of ValueError
type OutOfMemDefect* = object of Defect
type IndexDefect* = object of Defect
type FieldDefect* = object of Defect
type RangeDefect* = object of Defect
type StackOverflowDefect* = object of Defect
type ReraiseDefect* = object of Defect
type ObjectAssignmentDefect* = object of Defect
type ObjectConversionDefect* = object of Defect
type FloatingPointDefect* = object of Defect
type FloatInvalidOpDefect* = object of FloatingPointDefect
type FloatDivByZeroDefect* = object of FloatingPointDefect
type FloatOverflowDefect* = object of FloatingPointDefect
type FloatUnderflowDefect* = object of FloatingPointDefect
type FloatInexactDefect* = object of FloatingPointDefect
type DeadThreadDefect* = object of Defect
type NilAccessDefect* = object of Defect
type ArithmeticError* = ArithmeticDefect
type DivByZeroError* = DivByZeroDefect
type OverflowError* = OverflowDefect
type AccessViolationError* = AccessViolationDefect
type AssertionError* = AssertionDefect
type OutOfMemError* = OutOfMemDefect
type IndexError* = IndexDefect
type FieldError* = FieldDefect
type RangeError* = RangeDefect
type StackOverflowError* = StackOverflowDefect
type ReraiseError* = ReraiseDefect
type ObjectAssignmentError* = ObjectAssignmentDefect
type ObjectConversionError* = ObjectConversionDefect
type FloatingPointError* = FloatingPointDefect
type FloatInvalidOpError* = FloatInvalidOpDefect
type FloatDivByZeroError* = FloatDivByZeroDefect
type FloatOverflowError* = FloatOverflowDefect
type FloatUnderflowError* = FloatUnderflowDefect
type FloatInexactError* = FloatInexactDefect
type DeadThreadError* = DeadThreadDefect
type NilAccessError* = NilAccessDefect
proc unsafeNew*[T](a: var ref T, size: Natural)
proc sizeof*[T](x: T): int
proc alignof*[T](x: T): int
proc alignof*(x: typedesc): int
template offsetOf*[T](t: typedesc[T]; member: untyped): int
template offsetOf*[T](value: T; member: untyped): int
proc sizeof*(x: typedesc): int
proc newSeq*[T](s: var seq[T], len: Natural)
proc newSeq*[T](len = 0.Natural): seq[T]
proc newSeqOfCap*[T](cap: Natural): seq[T]
func len*[TOpenArray: openArray | varargs](x: TOpenArray): int
func len*(x: string): int
proc len*(x: cstring): int
func len*(x:(type array) | array): int
func len*[T](x: seq[T]): int
func ord*[T: Ordinal | enum](x: T): int
func chr*(u: range[0..255]): char
func incl*[T](x: var set[T], y: T)
template incl*[T](x: var set[T], y: set[T])
func excl*[T](x: var set[T], y: T)
template excl*[T](x: var set[T], y: set[T])
func card*[T](x: set[T]): int
func len*[T](x: set[T]): int
func `*`*[T](x, y: set[T]): set[T]
func `+`*[T](x, y: set[T]): set[T]
func `-`*[T](x, y: set[T]): set[T]
func contains*[T](x: set[T], y: T): bool
proc contains*[U, V, W](s: HSlice[U, V], value: W): bool
template `in`*(x, y: untyped): untyped
template `notin`*(x, y: untyped): untyped
proc `is`*[T, S](x: T, y: S): bool
template `isnot`*(x, y: untyped): untyped
type owned*[T] {.magic.}
template owned*(t: typedesc): typedesc
proc new*[T](a: var owned(ref T))
proc new*(t: typedesc): auto
proc unown*[T](x: T): T
template unown*(x: typed): untyped
proc new*[T](a: var ref T)
template disarm*(x: typed)
proc `of`*[T, S](x: T, y: typedesc[S]): bool
proc cmp*[T](x, y: T): int
proc cmp*(x, y: string): int
proc `@`*[IDX, T](a: sink array[IDX, T]): seq[T]
proc default*[T](_: typedesc[T]): T
proc reset*[T](obj: var T)
proc setLen*[T](s: var seq[T], newlen: Natural)
func setLenUninit*[T](s: var seq[T], newlen: Natural)
proc setLen*(s: var string, newlen: Natural)
proc newString*(len: Natural): string
proc newStringOfCap*(cap: Natural): string
proc `&`*(x: string, y: char): string
proc `&`*(x, y: char): string
proc `&`*(x, y: string): string
proc `&`*(x: char, y: string): string
proc add*(x: var string, y: char)
proc add*(x: var string, y: string)
type Endianness* = enum
    littleEndian, bigEndian
const cpuEndian*: Endianness
const hostOS*: string
const hostCPU*: string
type TaintedString* = string
const QuitSuccess* = 0
const QuitFailure* = 1
var programResult*: int
import system/ctypes
export ctypes
export GenodeEnv
proc add*[T](x: var seq[T], y: sink openArray[T])
proc add*[T](x: var seq[T], y: openArray[T])
proc del*[T](x: var seq[T], i: Natural)
proc insert*[T](x: var seq[T], item: sink T, i = 0.Natural)
proc repr*[T](x: T): string
type csize* = int
const Inf* = 0x7FF0000000000000'f64
const NegInf* = 0xFFF0000000000000'f64
const NaN* = 0x7FF7FFFFFFFFFFFF'f64
proc high*(T: typedesc[SomeFloat]): T
proc low*(T: typedesc[SomeFloat]): T
proc toFloat*(i: int): float
proc toBiggestFloat*(i: BiggestInt): BiggestFloat
proc toInt*(f: float): int
proc toBiggestInt*(f: BiggestFloat): BiggestInt
proc `/`*(x, y: int): float
proc abs*[T: float64 | float32](x: T): T
func abs*(x: int): int
func abs*(x: int8): int8
func abs*(x: int16): int16
func abs*(x: int32): int32
func abs*(x: int64): int64
proc addQuitProc*(quitProc: proc())
proc swap*[T](a, b: var T)
template swapRefsInArray*(arr: openArray[ref], a, b: int)
import std/sysatomics
export sysatomics
proc zeroMem*(p: pointer, size: Natural)
proc copyMem*(dest, source: pointer, size: Natural)
proc moveMem*(dest, source: pointer, size: Natural)
proc equalMem*(a, b: pointer, size: Natural): bool
proc cmpMem*(a, b: pointer, size: Natural): int
proc allocImpl*(size: Natural): pointer
proc alloc0Impl*(size: Natural): pointer
proc deallocImpl*(p: pointer)
proc reallocImpl*(p: pointer, newSize: Natural): pointer
proc realloc0Impl*(p: pointer, oldSize, newSize: Natural): pointer
proc allocSharedImpl*(size: Natural): pointer
proc allocShared0Impl*(size: Natural): pointer
proc deallocSharedImpl*(p: pointer)
proc reallocSharedImpl*(p: pointer, newSize: Natural): pointer
proc reallocShared0Impl*(p: pointer, oldSize, newSize: Natural): pointer
type AllocStats* = object
proc `-`*(a, b: AllocStats): AllocStats
template dumpAllocstats*(code: untyped)
proc getAllocStats*(): AllocStats
template alloc*(size: Natural): pointer
proc createU*(T: typedesc, size = 1.Positive): ptr T
template alloc0*(size: Natural): pointer
proc create*(T: typedesc, size = 1.Positive): ptr T
template realloc*(p: pointer, newSize: Natural): pointer
template realloc0*(p: pointer, oldSize, newSize: Natural): pointer
proc resize*[T](p: ptr T, newSize: Natural): ptr T
proc dealloc*(p: pointer)
template allocShared*(size: Natural): pointer
proc createSharedU*(T: typedesc, size = 1.Positive): ptr T
template allocShared0*(size: Natural): pointer
proc createShared*(T: typedesc, size = 1.Positive): ptr T
template reallocShared*(p: pointer, newSize: Natural): pointer
template reallocShared0*(p: pointer, oldSize, newSize: Natural): pointer
proc resizeShared*[T](p: ptr T, newSize: Natural): ptr T
proc deallocShared*(p: pointer)
proc freeShared*[T](p: ptr T)
proc getOccupiedMem*(): int
proc getFreeMem*(): int
proc getTotalMem*(): int
proc getOccupiedSharedMem*(): int
proc getFreeSharedMem*(): int
proc getTotalSharedMem*(): int
proc `|`*(a, b: typedesc): typedesc
iterator countdown*[T](a, b: T, step: Positive = 1): T
iterator countup*[T](a, b: T, step: Positive = 1): T
iterator `..`*[T](a, b: T): T
iterator `..`*(a, b: int64): int64
iterator `..`*(a, b: int32): int32
iterator `..`*(a, b: uint64): uint64
iterator `..`*(a, b: uint32): uint32
iterator `..<`*[T](a, b: T): T
iterator `..<`*(a, b: int64): int64
iterator `..<`*(a, b: int32): int32
iterator `..<`*(a, b: uint64): uint64
iterator `..<`*(a, b: uint32): uint32
iterator `||`*[S, T](a: S, b: T, annotation: static string = "parallel for"): T
iterator `||`*[S, T](a: S, b: T, step: Positive, annotation: static string = "parallel for"): T
proc len*[U: Ordinal; V: Ordinal](x: HSlice[U, V]): int
proc isNil*[T](x: ref T): bool
proc isNil*[T](x: ptr T): bool
proc isNil*(x: pointer): bool
proc isNil*(x: cstring): bool
proc isNil*[T: proc | iterator](x: T): bool
proc `@`*[T](a: openArray[T]): seq[T]
proc `&`*[T](x, y: sink seq[T]): seq[T]
proc `&`*[T](x: sink seq[T], y: sink T): seq[T]
proc `&`*[T](x: sink T, y: sink seq[T]): seq[T]
proc `&`*[T](x, y: seq[T]): seq[T]
proc `&`*[T](x: seq[T], y: T): seq[T]
proc `&`*[T](x: T, y: seq[T]): seq[T]
proc instantiationInfo*(index = -1, fullPaths = false): tuple[filename: string, line: int, column: int]
proc nimCStrLen*(a: cstring): int
import system/exceptions
export exceptions
proc nimStrAtV3*(s: var SmallString; i: int): char
proc nimStrPutV3*(s: var SmallString; i: int; c: char)
proc continuesWith*(s, sub: SmallString; start: int): bool
proc startsWith*(s, sub: SmallString): bool
proc endsWith*(s, sub: SmallString): bool
proc prepareMutation*(s: var string)
proc nimStrAtMutV3*(s: var SmallString; i: int): var char
func capacity*(self: SmallString): int
proc completeStore*(s: var string)
proc beginStore*(s: var string; newLen: int; start = 0): ptr UncheckedArray[char]
proc endStore*(s: var string)
template readRawData*(s: string; start = 0): ptr UncheckedArray[char]
proc readRawDataStable*(s: var string; start = 0): ptr UncheckedArray[char]
func capacity*(self: string): int
template readRawDataStable*(s: var string; start = 0): ptr UncheckedArray[char]
type RwLock* {.pure.} = object
proc initRwLock*(L: var RwLock)
proc deinitRwLock*(L: var RwLock)
proc acquireRead*(L: var RwLock)
proc releaseRead*(L: var RwLock)
proc acquireWrite*(L: var RwLock)
proc releaseWrite*(L: var RwLock)
template withReadLock*(L: var RwLock, body: untyped)
template withWriteLock*(L: var RwLock, body: untyped)
proc getThreadId*(): int
template yrcMutatorLock*(t: typedesc; body: untyped)
type NimSeqV2*[T] = object
proc shrink*[T](x: var seq[T]; newLen: Natural)
proc grow*[T](x: var seq[T]; newLen: Natural; value: T)
proc add*[T](x: var seq[T]; y: sink T)
func capacity*[T](self: seq[T]): int
proc newSeqUninitialized*[T: SomeNumber](len: Natural): seq[T]
func newSeqUninit*[T](len: Natural): seq[T]
proc newStringUninit*(len: Natural): string
proc writeStackTrace*()
proc echo*(x: varargs[typed,`$`])
proc debugEcho*(x: varargs[typed,`$`])
type PFrame* = ptr TFrame
type TFrame* = object
    prev*: PFrame
    procname*: cstring
    line*: int
    filename*: cstring
    len*: int16
    calldepth*: int16
    frameMsgLen*: int
proc isUniqueRef*[T](x: ref T): bool
proc deallocatedRefId*(p: pointer): int
template `=dispose`*[T](x: owned(ref T))
type PreventThreadFromCollectProc* = proc(): bool
proc GC_setPreventThreadFromCollectProc*(cb: PreventThreadFromCollectProc)
proc GC_getPreventThreadFromCollectProc*(): PreventThreadFromCollectProc
type OrcStats* = object
    freedCyclicObjects*: int
    regFresh*, regRepeat*, regCross*, regSelf*: int
    capTotal*, capRepeat*, capPruned*: int
proc GC_orcStats*(): OrcStats
proc GC_runOrc*
proc GC_enableOrc*()
proc GC_disableOrc*()
proc GC_prepareOrc*(): int
proc GC_partialCollect*(limit: int)
proc GC_fullCollect*
proc GC_enableMarkAndSweep*()
proc GC_disableMarkAndSweep*()
proc thinout*[T](x: ref T)
proc thinout*[T: proc](x: T)
proc GC_unref*[T](x: ref T)
proc GC_ref*[T](x: ref T)
template GC_fullCollect*
template setupForeignThreadGc*
template tearDownForeignThreadGc*
template newException*(exceptn: typedesc, message: string; parentException: ref Exception = nil): untyped
proc GC_disable*()
proc GC_enable*()
proc GC_fullCollect*()
proc GC_getStatistics*(): string
proc GC_ref*[T](x: seq[T])
proc GC_ref*(x: string)
proc GC_unref*[T](x: seq[T])
proc GC_unref*(x: string)
proc nimGC_setStackBottom*(theStackBottom: pointer)
template GC_disable*
template GC_enable*
template GC_enableMarkAndSweep*
template GC_disableMarkAndSweep*
template GC_ref*[T](x: ref T)
template GC_ref*[T](x: seq[T])
template GC_ref*(x: string)
template GC_unref*[T](x: ref T)
template GC_unref*[T](x: seq[T])
template GC_unref*(x: string)
template GC_getStatistics*(): string
proc setControlCHook*(hook: proc())
proc unsetControlCHook*()
proc getStackTrace*(): string
proc getStackTrace*(e: ref Exception): string
var globalRaiseHook*: proc(e: ref Exception): bool
var localRaiseHook*: proc(e: ref Exception): bool
var outOfMemHook*: proc()
var unhandledExceptionHook*: proc(e: ref Exception)
type LogEntry* = object
    op*: cstring
    address*: pointer
    size*: int
    file*: cstring
    line*: int
    thread*: int
type TrackLog* = object
    count*: int
    data*: array[400, LogEntry]
type TrackLogger* = proc(log: TrackLog)
var gLog*: TrackLog
var gLogger*: TrackLogger
proc trackLocation*(p: pointer; size: int)
proc setTrackLogger*(logger: TrackLogger)
proc memTrackerOp*(op: cstring; address: pointer; size: int)
proc memTrackerDisable*()
proc memTrackerEnable*()
var errorMessageWriter*: (proc(msg: string))
var frameMsgBuf*: string
proc getFrameState*(): FrameState
proc setFrameState*(state: FrameState)
proc getFrame*(): PFrame
proc setFrame*(s: PFrame)
proc getGcFrame*(): GcFrame
proc popGcFrame*()
proc setGcFrame*(s: GcFrame)
proc pushGcFrame*(s: GcFrame)
proc stackTraceAvailable*(): bool
var onUnhandledException*: (proc(errorMsg: string))
proc getStackTraceEntries*(e: ref Exception): lent seq[StackTraceEntry]
proc getStackTraceEntries*(): seq[StackTraceEntry]
import std/assertions
export assertions
import system/iterators
export iterators
proc find*[T, S](a: T, item: S): int
proc contains*[T](a: openArray[T], item: T): bool
proc pop*[T](s: var seq[T]): T
proc `==`*[T: tuple | object](x, y: T): bool
proc `<=`*[T: tuple](x, y: T): bool
proc `<`*[T: tuple](x, y: T): bool
proc getTypeInfo*[T](x: T): pointer
template likely*(val: bool): bool
template unlikely*(val: bool): bool
import system/dollars
export dollars
template formatErrorIndexBound*[T](i, a, b: T): string
template formatErrorIndexBound*[T](i, n: T): string
template formatFieldDefect*(f, discVal): string
import std/formatfloat
export addFloat
proc delete*[T](x: var seq[T], i: Natural)
const NimVersion*: string
proc cstringArrayToSeq*(a: cstringArray, len: Natural): seq[string]
proc cstringArrayToSeq*(a: cstringArray): seq[string]
proc allocCStringArray*(a: openArray[string]): cstringArray
proc deallocCStringArray*(a: cstringArray)
proc getCurrentException*(): ref Exception
proc getCurrentExceptionMsg*(): string
proc setCurrentException*(exc: ref Exception)
var nimThreadDestructionHandlers*: seq[proc()]
proc setupForeignThreadGc*()
proc tearDownForeignThreadGc*()
proc onThreadDestruction*(handler: proc())
template nimThreadProcWrapperBody*(closure: untyped): untyped
import std/typedthreads
export typedthreads
proc countBits32*(n: uint32): int
proc countBits64*(n: uint64): int
proc iterToProc*(iter: typed, envType: typedesc; procName: untyped)
proc interiorAllocatedPtr*(p: pointer): pointer
proc isAllocatedPtr*(p: pointer): bool
proc getMaxMem*(): int
proc getMemCounters*(): (int, int)
type MemRegion* = object
template withRegion*(r: var MemRegion; body: untyped)
proc deallocAll*(r: var MemRegion)
proc obstackPtr*(r: MemRegion): StackPtr
proc setObstackPtr*(r: var MemRegion; sp: StackPtr)
proc obstackPtr*(): StackPtr
proc setObstackPtr*(sp: StackPtr)
proc deallocAll*()
template withScratchRegion*(body: untyped)
proc joinRegion*(dest: var MemRegion; src: MemRegion)
proc isOnHeap*(r: MemRegion; p: pointer): bool
proc getOccupiedMem*(r: MemRegion): int
proc getFreeMem*(r: MemRegion): int
proc getTotalMem*(r: MemRegion): int
proc traverseGlobals*()
proc traverseThreadLocals*()
var newObjHook*: proc(typ: PNimType, size: int): pointer
var traverseObjHook*: proc(p: pointer, op: int)
type ForeignCell* = object
    data*: pointer
proc protect*(x: pointer): ForeignCell
iterator dumpHeapInstances*(): tuple[name: cstring; count: int; sizes: int]
proc dumpNumberOfInstances*
proc dispose*(x: ForeignCell)
proc isNotForeign*(x: ForeignCell): bool
template setupForeignThreadGc*()
template tearDownForeignThreadGc*()
proc deallocHeap*(runFinalizers = true; allowGcAfterwards = true)
proc getCellId*[T](x: ref T): int
proc GC_logTrace*()
proc gcInvariant*()
proc GC_collectZct*()
proc GC_setMaxPause*(MaxPauseInUs: int)
proc GC_step*(us: int, strongAdvice = false, stackSize = -1)
import std/private/digitsutils as digitsutils2
proc reprDiscriminant*(e: int, typ: PNimType): string
func setLenUninit*(s: var string, newlen: Natural)
type Channel*[TMsg] = RawChannel
proc send*[TMsg](c: var Channel[TMsg], msg: sink TMsg)
proc trySend*[TMsg](c: var Channel[TMsg], msg: sink TMsg): bool
proc send*[TMsg](c: var Channel[TMsg], msg: TMsg)
proc trySend*[TMsg](c: var Channel[TMsg], msg: TMsg): bool
proc recv*[TMsg](c: var Channel[TMsg]): TMsg
proc tryRecv*[TMsg](c: var Channel[TMsg]): tuple[dataAvailable: bool, msg: TMsg]
proc peek*[TMsg](c: var Channel[TMsg]): int
proc open*[TMsg](c: var Channel[TMsg], maxItems: int = 0)
proc close*[TMsg](c: var Channel[TMsg])
proc ready*[TMsg](c: var Channel[TMsg]): bool
type StackTrace* = object
    lines*: array[0..MaxTraceLen -1, cstring]
    files*: array[0..MaxTraceLen -1, cstring]
type ProfilerHook* = proc(st: StackTrace)
proc `[]`*(st: StackTrace, i: int): cstring
var profilingRequestedHook*: proc(): bool
type MemProfilerHook* = proc(st: StackTrace, requestedSize: int)
var profilerHook*: MemProfilerHook
var profilerHook*: ProfilerHook
proc rawProc*[T: proc | iterator](x: T): pointer
proc rawEnv*[T: proc | iterator](x: T): pointer
proc finished*[T: iterator](x: T): bool
from std / private / digitsutils import addInt
export addInt
proc quit*(errorcode: int = QuitSuccess)
proc quit*(errormsg: string, errorcode = QuitFailure)
type BackwardsIndex* = distinct int
template `^`*(x: int): BackwardsIndex
proc `[]`*[T](s: openArray[T]; i: BackwardsIndex): T
proc `[]`*[Idx, T](a: array[Idx, T]; i: BackwardsIndex): T
proc `[]`*(s: string; i: BackwardsIndex): char
proc `[]`*[T](s: var openArray[T]; i: BackwardsIndex): var T
proc `[]`*[Idx, T](a: var array[Idx, T]; i: BackwardsIndex): var T
proc `[]`*(s: var string; i: BackwardsIndex): var char
proc `[]=`*[T](s: var openArray[T]; i: BackwardsIndex; x: T)
proc `[]=`*[Idx, T](a: var array[Idx, T]; i: BackwardsIndex; x: T)
proc `[]=`*(s: var string; i: BackwardsIndex; x: char)
template `..^`*(a, b: untyped): untyped
template `..<`*(a, b: untyped): untyped
template `[]`*(s: string; i: int): char
template `[]=`*(s: string; i: int; val: char)
proc `[]`*[T, U: Ordinal](s: string, x: HSlice[T, U]): string
proc `[]=`*[T, U: Ordinal](s: var string, x: HSlice[T, U], b: string)
proc `[]`*[Idx, T; U, V: Ordinal](a: array[Idx, T], x: HSlice[U, V]): seq[T]
proc `[]=`*[Idx, T; U, V: Ordinal](a: var array[Idx, T], x: HSlice[U, V], b: openArray[T])
proc `[]`*[T; U, V: Ordinal](s: openArray[T], x: HSlice[U, V]): seq[T]
proc `[]=`*[T; U, V: Ordinal](s: var seq[T], x: HSlice[U, V], b: openArray[T])
proc `&=`*(x: var string, y: string)
template `&=`*(x, y: typed)
template rangeCheck*(cond)
proc shallow*[T](s: var seq[T])
proc shallow*(s: var string)
type NimNode* {.magic.} = ref NimNodeObj
type ForLoopStmt* = object
macro varargsLen*(x: varargs[untyped]): int
import system/repr_v2
export repr_v2
proc repr*[T, U](x: HSlice[T, U]): string
proc insert*(x: var string, item: string, i = 0.Natural)
proc addEscapedChar*(s: var string, c: char)
proc addQuoted*[T](s: var string, x: T)
proc locals*(): RootObj
proc deepCopy*[T](x: out T, y: T)
proc deepCopy*[T](y: T): T
proc procCall*(x: untyped)
proc `==`*(x, y: cstring): bool
func `<`*(x, y: cstring): bool
func `<=`*(x, y: cstring): bool
template closureScope*(body: untyped): untyped
template once*(body: untyped): untyped
proc substr*(a: openArray[char]): string
proc substr*(s: string; first, last: int): string
proc substr*(s: string, first = 0): string
const buildOS*: string
const buildCPU*: string
proc getCurrentDir*(): string
proc paramStr*(i: int): string
proc paramCount*(): int
proc switch*(key: string, val = "")
proc warning*(name: string; val: bool)
proc hint*(name: string; val: bool)
proc patchFile*(package, filename, replacement: string)
proc getCommand*(): string
proc setCommand*(cmd: string; project = "")
proc cmpic*(a, b: string): int
proc getEnv*(key: string; default = ""): string
proc existsEnv*(key: string): bool
proc putEnv*(key, val: string)
proc delEnv*(key: string)
proc fileExists*(filename: string): bool
proc dirExists*(dir: string): bool
proc selfExe*(): string
proc toExe*(filename: string): string
proc toDll*(filename: string): string
template `--`*(key, val: untyped)
template `--`*(key: untyped)
type ScriptMode* {.pure.} = enum
    Silent, Verbose, Whatif
var mode*: ScriptMode
proc listDirs*(dir: string): seq[string]
proc listFiles*(dir: string): seq[string]
proc rmDir*(dir: string, checkDir = false)
proc rmFile*(file: string)
proc mkDir*(dir: string)
proc mvFile*(`from`, to: string)
proc mvDir*(`from`, to: string)
proc cpFile*(`from`, to: string)
proc cpDir*(`from`, to: string)
proc exec*(command: string)
proc exec*(command: string, input: string, cache = "")
proc selfExec*(command: string)
proc put*(key, value: string)
proc get*(key: string): string
proc exists*(key: string): bool
proc nimcacheDir*(): string
proc projectName*(): string
proc projectDir*(): string
proc projectPath*(): string
proc thisDir*(): string
proc cd*(dir: string)
proc findExe*(bin: string): string
template withDir*(dir: string; body: untyped): untyped
proc cppDefine*(define: string)
proc readLineFromStdin*(): string
proc readAllFromStdin*(): string
template task*(name: untyped; description: string; body: untyped): untyped
var packageName* = ""
var version*: string
var author*: string
var description*: string
var license*: string
var srcDir*: string
var binDir*: string
var backend*: string
var skipDirs*, skipFiles*, skipExt*, installDirs*, installFiles*, installExt*, bin*: seq[string]
var requiresData*: seq[string]
proc requires*(deps: varargs[string])
proc toOpenArray*[T](x: ptr UncheckedArray[T]; first, last: int): openArray[T]
proc toOpenArray*(x: cstring; first, last: int): openArray[char]
proc toOpenArrayByte*(x: cstring; first, last: int): openArray[byte]
proc toOpenArray*[T](x: seq[T]; first, last: int): openArray[T]
proc toOpenArray*[T](x: openArray[T]; first, last: int): openArray[T]
proc toOpenArray*[I, T](x: array[I, T]; first, last: I): openArray[T]
proc toOpenArray*(x: string; first, last: int): openArray[char]
proc toOpenArrayByte*(x: string; first, last: int): openArray[byte]
proc toOpenArrayByte*(x: openArray[char]; first, last: int): openArray[byte]
proc toOpenArrayByte*(x: seq[char]; first, last: int): openArray[byte]
proc toOpenArrayChar*(x: openArray[byte]; first, last: int): openArray[char]
var componentConstructHook*: proc(env: GenodeEnv)
import std/widestrs
export widestrs
import std/syncio
export syncio
type HcrProcGetter* = proc(libHandle: pointer, procName: cstring): pointer
type HcrModuleInitializer* = proc()
proc hcrRegisterProc*(module: cstring, name: cstring, fn: pointer): pointer
proc hcrGetProc*(module: cstring, name: cstring): pointer
proc hcrRegisterGlobal*(module: cstring, name: cstring, size: Natural, typeKey: cstring, gcMarker: HcrGcMarkerProc, outPtr: ptr pointer): bool
proc hcrGetGlobal*(module: cstring, name: cstring): pointer
proc hcrGetThreadVar*(module: cstring, name: cstring, size: int, typeKey: cstring): pointer
proc hcrInit*(moduleList: ptr pointer, main, sys: cstring, datInit: HcrModuleInitializer, handle: pointer, gpa: HcrProcGetter)
proc hcrHasModuleChanged*(moduleHash: string): bool
proc hcrReloadNeeded*(): bool
proc hcrPerformCodeReload*()
proc hcrAddEventHandler*(isBefore: bool, cb: proc())
proc hcrAddModule*(module: cstring)
proc hcrGeneration*(): int
proc hcrMarkGlobals*()
proc arrayWith*[T](y: T, size: static int): array[size, T]
proc arrayWithDefault*[T](size: static int): array[size, T]
type PNimType = ptr TNimType
type TNimType = object
    head*: pointer
    size*: int
    align*: int
    base*: ptr TNimType
    finalizer*: pointer
    marker*: proc(p: pointer, op: int)
    typeInfoV2*: pointer
type GenodeEnv = GenodeEnvPtr
type SmallString = object
type FrameState = tuple[framePtr: PFrame, currException: ref Exception]
type GcFrame = ptr GcFrameHeader
type MemRegion = object
type StackPtr = object
type RawChannel {.pure.} = object
type NimNodeObj = object
type HcrGcMarkerProc = proc()
type GcFrameHeader = object
#module $std/system/alloc.nim
proc iterToProc*(iter: typed, envType: typedesc; procName: untyped)
#module $std/system/ansi_c.nim
proc c_memchr*(s: pointer, c: cint, n: csize_t): pointer
proc c_memcmp*(a, b: pointer, size: csize_t): cint
proc c_memcpy*(a, b: pointer, size: csize_t): pointer
proc c_memmove*(a, b: pointer, size: csize_t): pointer
proc c_memset*(p: pointer, value: cint, size: csize_t): pointer
proc c_strcmp*(a, b: cstring): cint
proc c_strlen*(a: cstring): csize_t
proc c_strstr*(haystack, needle: cstring): cstring
proc c_abort*()
type C_JmpBuf* = array[5, pointer]
const SIGABRT* = cint(22)
const SIGFPE* = cint(8)
const SIGILL* = cint(4)
const SIGINT* = cint(2)
const SIGSEGV* = cint(11)
const SIG_DFL* = cast[CSighandlerT](0)
const SIGABRT* = cint(6)
const SIGTERM* = cint(15)
const SIGPIPE* = cint(13)
const SIG_DFL* = CSighandlerT(nil)
const SIGPIPE* = cint(7)
var SIGINT*: cint
var SIGSEGV*: cint
var SIGABRT*: cint
var SIGFPE*: cint
var SIGILL*: cint
var SIG_DFL*: CSighandlerT
const SIGBUS* = cint(10)
const SIGBUS* = cint(30)
proc c_longjmp*(jmpb: C_JmpBuf, retval: cint)
proc c_setjmp*(jmpb: C_JmpBuf): cint
proc c_signal*(sign: cint, handler: CSighandlerT): CSighandlerT
proc c_raise*(sign: cint): cint
type CFilePtr* = ptr CFile
var cstderr*: CFilePtr
var cstdout*: CFilePtr
var cstdin*: CFilePtr
proc c_fprintf*(f: CFilePtr, frmt: cstring): cint
proc c_printf*(frmt: cstring): cint
proc c_fputs*(c: cstring, f: CFilePtr): cint
proc c_fputc*(c: char, f: CFilePtr): cint
proc c_sprintf*(buf, frmt: cstring): cint
proc c_snprintf*(buf: cstring, n: csize_t, frmt: cstring): cint
proc c_malloc*(size: csize_t): pointer
proc c_calloc*(nmemb, size: csize_t): pointer
proc c_free*(p: pointer)
proc c_realloc*(p: pointer, newsize: csize_t): pointer
proc c_fwrite*(buf: pointer, size, n: csize_t, f: CFilePtr): csize_t
proc c_fflush*(f: CFilePtr): cint
proc rawWriteString*(f: CFilePtr, s: cstring, length: int)
proc rawWrite*(f: CFilePtr, s: cstring)
type CSighandlerT = proc(a: cint)
type CFile = object
#module $std/system/arc.nim
proc isUniqueRef*[T](x: ref T): bool
proc deallocatedRefId*(p: pointer): int
template `=dispose`*[T](x: owned(ref T))
type PreventThreadFromCollectProc* = proc(): bool
proc GC_setPreventThreadFromCollectProc*(cb: PreventThreadFromCollectProc)
proc GC_getPreventThreadFromCollectProc*(): PreventThreadFromCollectProc
type OrcStats* = object
    freedCyclicObjects*: int
    regFresh*, regRepeat*, regCross*, regSelf*: int
    capTotal*, capRepeat*, capPruned*: int
proc GC_orcStats*(): OrcStats
proc GC_runOrc*
proc GC_enableOrc*()
proc GC_disableOrc*()
proc GC_prepareOrc*(): int
proc GC_partialCollect*(limit: int)
proc GC_fullCollect*
proc GC_enableMarkAndSweep*()
proc GC_disableMarkAndSweep*()
proc thinout*[T](x: ref T)
proc thinout*[T: proc](x: T)
proc getThreadId*(): int
proc GC_unref*[T](x: ref T)
proc GC_ref*[T](x: ref T)
template GC_fullCollect*
template setupForeignThreadGc*
template tearDownForeignThreadGc*
#module $std/system/arithmetics.nim
proc succ*[T: Ordinal, V: SomeInteger](x: T, y: V = 1): T
proc pred*[T: Ordinal, V: SomeInteger](x: T, y: V = 1): T
proc inc*[T: Ordinal, V: SomeInteger](x: var T, y: V = 1)
proc dec*[T: Ordinal, V: SomeInteger](x: var T, y: V = 1)
proc `+`*(x: int): int
proc `+`*(x: int8): int8
proc `+`*(x: int16): int16
proc `+`*(x: int32): int32
proc `+`*(x: int64): int64
proc `-`*(x: int): int
proc `-`*(x: int8): int8
proc `-`*(x: int16): int16
proc `-`*(x: int32): int32
proc `-`*(x: int64): int64
proc `not`*(x: int): int
proc `not`*(x: int8): int8
proc `not`*(x: int16): int16
proc `not`*(x: int32): int32
proc `not`*(x: int64): int64
proc `+`*(x, y: int): int
proc `+`*(x, y: int8): int8
proc `+`*(x, y: int16): int16
proc `+`*(x, y: int32): int32
proc `+`*(x, y: int64): int64
proc `-`*(x, y: int): int
proc `-`*(x, y: int8): int8
proc `-`*(x, y: int16): int16
proc `-`*(x, y: int32): int32
proc `-`*(x, y: int64): int64
proc `*`*(x, y: int): int
proc `*`*(x, y: int8): int8
proc `*`*(x, y: int16): int16
proc `*`*(x, y: int32): int32
proc `*`*(x, y: int64): int64
proc `div`*(x, y: int): int
proc `div`*(x, y: int8): int8
proc `div`*(x, y: int16): int16
proc `div`*(x, y: int32): int32
proc `div`*(x, y: int64): int64
proc `mod`*(x, y: int): int
proc `mod`*(x, y: int8): int8
proc `mod`*(x, y: int16): int16
proc `mod`*(x, y: int32): int32
proc `mod`*(x, y: int64): int64
proc `shr`*(x: int, y: SomeInteger): int
proc `shr`*(x: int8, y: SomeInteger): int8
proc `shr`*(x: int16, y: SomeInteger): int16
proc `shr`*(x: int32, y: SomeInteger): int32
proc `shr`*(x: int64, y: SomeInteger): int64
proc `shl`*(x: int, y: SomeInteger): int
proc `shl`*(x: int8, y: SomeInteger): int8
proc `shl`*(x: int16, y: SomeInteger): int16
proc `shl`*(x: int32, y: SomeInteger): int32
proc `shl`*(x: int64, y: SomeInteger): int64
proc ashr*(x: int, y: SomeInteger): int
proc ashr*(x: int8, y: SomeInteger): int8
proc ashr*(x: int16, y: SomeInteger): int16
proc ashr*(x: int32, y: SomeInteger): int32
proc ashr*(x: int64, y: SomeInteger): int64
proc `and`*(x, y: int): int
proc `and`*(x, y: int8): int8
proc `and`*(x, y: int16): int16
proc `and`*(x, y: int32): int32
proc `and`*(x, y: int64): int64
proc `or`*(x, y: int): int
proc `or`*(x, y: int8): int8
proc `or`*(x, y: int16): int16
proc `or`*(x, y: int32): int32
proc `or`*(x, y: int64): int64
proc `xor`*(x, y: int): int
proc `xor`*(x, y: int8): int8
proc `xor`*(x, y: int16): int16
proc `xor`*(x, y: int32): int32
proc `xor`*(x, y: int64): int64
proc `not`*(x: uint): uint
proc `not`*(x: uint8): uint8
proc `not`*(x: uint16): uint16
proc `not`*(x: uint32): uint32
proc `not`*(x: uint64): uint64
proc `shr`*(x: uint, y: SomeInteger): uint
proc `shr`*(x: uint8, y: SomeInteger): uint8
proc `shr`*(x: uint16, y: SomeInteger): uint16
proc `shr`*(x: uint32, y: SomeInteger): uint32
proc `shr`*(x: uint64, y: SomeInteger): uint64
proc `shl`*(x: uint, y: SomeInteger): uint
proc `shl`*(x: uint8, y: SomeInteger): uint8
proc `shl`*(x: uint16, y: SomeInteger): uint16
proc `shl`*(x: uint32, y: SomeInteger): uint32
proc `shl`*(x: uint64, y: SomeInteger): uint64
proc `and`*(x, y: uint): uint
proc `and`*(x, y: uint8): uint8
proc `and`*(x, y: uint16): uint16
proc `and`*(x, y: uint32): uint32
proc `and`*(x, y: uint64): uint64
proc `or`*(x, y: uint): uint
proc `or`*(x, y: uint8): uint8
proc `or`*(x, y: uint16): uint16
proc `or`*(x, y: uint32): uint32
proc `or`*(x, y: uint64): uint64
proc `xor`*(x, y: uint): uint
proc `xor`*(x, y: uint8): uint8
proc `xor`*(x, y: uint16): uint16
proc `xor`*(x, y: uint32): uint32
proc `xor`*(x, y: uint64): uint64
proc `+`*(x, y: uint): uint
proc `+`*(x, y: uint8): uint8
proc `+`*(x, y: uint16): uint16
proc `+`*(x, y: uint32): uint32
proc `+`*(x, y: uint64): uint64
proc `-`*(x, y: uint): uint
proc `-`*(x, y: uint8): uint8
proc `-`*(x, y: uint16): uint16
proc `-`*(x, y: uint32): uint32
proc `-`*(x, y: uint64): uint64
proc `*`*(x, y: uint): uint
proc `*`*(x, y: uint8): uint8
proc `*`*(x, y: uint16): uint16
proc `*`*(x, y: uint32): uint32
proc `*`*(x, y: uint64): uint64
proc `div`*(x, y: uint): uint
proc `div`*(x, y: uint8): uint8
proc `div`*(x, y: uint16): uint16
proc `div`*(x, y: uint32): uint32
proc `div`*(x, y: uint64): uint64
proc `mod`*(x, y: uint): uint
proc `mod`*(x, y: uint8): uint8
proc `mod`*(x, y: uint16): uint16
proc `mod`*(x, y: uint32): uint32
proc `mod`*(x, y: uint64): uint64
proc `+=`*[T: SomeInteger](x: var T, y: T)
proc `-=`*[T: SomeInteger](x: var T, y: T)
proc `*=`*[T: SomeInteger](x: var T, y: T)
proc `+`*(x: float32): float32
proc `-`*(x: float32): float32
proc `+`*(x, y: float32): float32
proc `-`*(x, y: float32): float32
proc `*`*(x, y: float32): float32
proc `/`*(x, y: float32): float32
proc `+`*(x: float): float
proc `-`*(x: float): float
proc `+`*(x, y: float): float
proc `-`*(x, y: float): float
proc `*`*(x, y: float): float
proc `/`*(x, y: float): float
proc `+=`*[T: float | float32 | float64](x: var T, y: T)
proc `-=`*[T: float | float32 | float64](x: var T, y: T)
proc `*=`*[T: float | float32 | float64](x: var T, y: T)
proc `/=`*(x: var float64, y: float64)
proc `/=`*[T: float | float32](x: var T, y: T)
proc `+%`*(x, y: int): int
proc `+%`*(x, y: int8): int8
proc `+%`*(x, y: int16): int16
proc `+%`*(x, y: int32): int32
proc `+%`*(x, y: int64): int64
proc `-%`*(x, y: int): int
proc `-%`*(x, y: int8): int8
proc `-%`*(x, y: int16): int16
proc `-%`*(x, y: int32): int32
proc `-%`*(x, y: int64): int64
proc `*%`*(x, y: int): int
proc `*%`*(x, y: int8): int8
proc `*%`*(x, y: int16): int16
proc `*%`*(x, y: int32): int32
proc `*%`*(x, y: int64): int64
proc `/%`*(x, y: int): int
proc `/%`*(x, y: int8): int8
proc `/%`*(x, y: int16): int16
proc `/%`*(x, y: int32): int32
proc `/%`*(x, y: int64): int64
proc `%%`*(x, y: int): int
proc `%%`*(x, y: int8): int8
proc `%%`*(x, y: int16): int16
proc `%%`*(x, y: int32): int32
proc `%%`*(x, y: int64): int64
#module $std/system/assign.nim
#module $std/system/avltree.nim
#module $std/system/basic_types.nim
type int* {.magic.}
type int8* {.magic.}
type int16* {.magic.}
type int32* {.magic.}
type int64* {.magic.}
type uint* {.magic.}
type uint8* {.magic.}
type uint16* {.magic.}
type uint32* {.magic.}
type uint64* {.magic.}
type float* {.magic.}
type float32* {.magic.}
type float64* {.magic.}
type char* {.magic.}
type string* {.magic.}
type cstring* {.magic.}
type pointer* {.magic.}
type typedesc* {.magic.}
type `ptr`*[T] {.magic.}
type `ref`*[T] {.magic.}
type void* {.magic.}
type auto* {.magic.}
type any* = distinct auto
type untyped* {.magic.}
type typed* {.magic.}
type bool* {.magic.} = enum
    false, true
const on* = true
const off* = false
type SomeSignedInt* = int | int8 | int16 | int32 | int64
type SomeUnsignedInt* = uint | uint8 | uint16 | uint32 | uint64
type SomeInteger* = SomeSignedInt | SomeUnsignedInt
type SomeFloat* = float | float32 | float64
type SomeNumber* = SomeInteger | SomeFloat
type SomeOrdinal* = int | int8 | int16 | int32 | int64 | bool | enum | uint | uint8 | uint16 | uint32 | uint64
proc `not`*(x: bool): bool
proc `and`*(x, y: bool): bool
proc `or`*(x, y: bool): bool
proc `xor`*(x, y: bool): bool
#module $std/system/bitmasks.nim
#module $std/system/cellseqs_v1.nim
#module $std/system/cellseqs_v2.nim
#module $std/system/cellsets.nim
#module $std/system/cgprocs.nim
#module $std/system/channels_builtin.nim
type Channel*[TMsg] = RawChannel
proc send*[TMsg](c: var Channel[TMsg], msg: sink TMsg)
proc trySend*[TMsg](c: var Channel[TMsg], msg: sink TMsg): bool
proc send*[TMsg](c: var Channel[TMsg], msg: TMsg)
proc trySend*[TMsg](c: var Channel[TMsg], msg: TMsg): bool
proc recv*[TMsg](c: var Channel[TMsg]): TMsg
proc tryRecv*[TMsg](c: var Channel[TMsg]): tuple[dataAvailable: bool, msg: TMsg]
proc peek*[TMsg](c: var Channel[TMsg]): int
proc open*[TMsg](c: var Channel[TMsg], maxItems: int = 0)
proc close*[TMsg](c: var Channel[TMsg])
proc ready*[TMsg](c: var Channel[TMsg]): bool
type RawChannel {.pure.} = object
#module $std/system/chcks.nim
template formatErrorIndexBound*[T](i, a, b: T): string
template formatErrorIndexBound*[T](i, n: T): string
template formatFieldDefect*(f, discVal): string
export addFloat
#module $std/system/comparisons.nim
proc `==`*[Enum: enum](x, y: Enum): bool
proc `==`*(x, y: pointer): bool
proc `==`*(x, y: string): bool
proc `==`*(x, y: char): bool
proc `==`*(x, y: bool): bool
proc `==`*[T](x, y: set[T]): bool
proc `==`*[T](x, y: ref T): bool
proc `==`*[T](x, y: ptr T): bool
proc `==`*[T: proc | iterator](x, y: T): bool
proc isNil*(x: string): bool
proc `==`*(x: string; y: typeof(nil) | typeof(nil)): bool
proc `==`*(x: typeof(nil) | typeof(nil); y: string): bool
proc `<=`*[Enum: enum](x, y: Enum): bool
proc `<=`*(x, y: string): bool
proc `<=`*(x, y: char): bool
proc `<=`*[T](x, y: set[T]): bool
proc `<=`*(x, y: bool): bool
proc `<=`*[T](x, y: ref T): bool
proc `<=`*(x, y: pointer): bool
proc `<`*[Enum: enum](x, y: Enum): bool
proc `<`*(x, y: string): bool
proc `<`*(x, y: char): bool
proc `<`*[T](x, y: set[T]): bool
proc `<`*(x, y: bool): bool
proc `<`*[T](x, y: ref T): bool
proc `<`*[T](x, y: ptr T): bool
proc `<`*(x, y: pointer): bool
template `!=`*(x, y: untyped): untyped
template `>=`*(x, y: untyped): untyped
template `>`*(x, y: untyped): untyped
proc `==`*(x, y: int): bool
proc `==`*(x, y: int8): bool
proc `==`*(x, y: int16): bool
proc `==`*(x, y: int32): bool
proc `==`*(x, y: int64): bool
proc `<=`*(x, y: int): bool
proc `<=`*(x, y: int8): bool
proc `<=`*(x, y: int16): bool
proc `<=`*(x, y: int32): bool
proc `<=`*(x, y: int64): bool
proc `<`*(x, y: int): bool
proc `<`*(x, y: int8): bool
proc `<`*(x, y: int16): bool
proc `<`*(x, y: int32): bool
proc `<`*(x, y: int64): bool
proc `<=`*(x, y: uint): bool
proc `<=`*(x, y: uint8): bool
proc `<=`*(x, y: uint16): bool
proc `<=`*(x, y: uint32): bool
proc `<=`*(x, y: uint64): bool
proc `<`*(x, y: uint): bool
proc `<`*(x, y: uint8): bool
proc `<`*(x, y: uint16): bool
proc `<`*(x, y: uint32): bool
proc `<`*(x, y: uint64): bool
proc `<=%`*(x, y: int): bool
proc `<=%`*(x, y: int8): bool
proc `<=%`*(x, y: int16): bool
proc `<=%`*(x, y: int32): bool
proc `<=%`*(x, y: int64): bool
proc `<%`*(x, y: int): bool
proc `<%`*(x, y: int8): bool
proc `<%`*(x, y: int16): bool
proc `<%`*(x, y: int32): bool
proc `<%`*(x, y: int64): bool
template `>=%`*(x, y: untyped): untyped
template `>%`*(x, y: untyped): untyped
proc `==`*(x, y: uint): bool
proc `==`*(x, y: uint8): bool
proc `==`*(x, y: uint16): bool
proc `==`*(x, y: uint32): bool
proc `==`*(x, y: uint64): bool
proc `<=`*(x, y: float32): bool
proc `<=`*(x, y: float): bool
proc `<`*(x, y: float32): bool
proc `<`*(x, y: float): bool
proc `==`*(x, y: float32): bool
proc `==`*(x, y: float): bool
proc min*(x, y: int): int
proc min*(x, y: int8): int8
proc min*(x, y: int16): int16
proc min*(x, y: int32): int32
proc min*(x, y: int64): int64
proc min*(x, y: float32): float32
proc min*(x, y: float64): float64
proc min*[T: not SomeFloat](x, y: T): T
proc max*(x, y: int): int
proc max*(x, y: int8): int8
proc max*(x, y: int16): int16
proc max*(x, y: int32): int32
proc max*(x, y: int64): int64
proc max*(x, y: float32): float32
proc max*(x, y: float64): float64
proc max*[T: not SomeFloat](x, y: T): T
proc min*[T](x: openArray[T]): T
proc max*[T](x: openArray[T]): T
proc clamp*[T](x, a, b: T): T
proc `==`*[I, T](x, y: array[I, T]): bool
proc `==`*[T](x, y: openArray[T]): bool
proc `==`*[T](x, y: seq[T]): bool
#module $std/system/compilation.nim
const NimMajor*: int
const NimMinor*: int
const NimPatch*: int
let nimvm*: bool
const isMainModule*: bool
const CompileDate*: string
const CompileTime*: string
proc defined*(x: untyped): bool
proc declared*(x: untyped): bool
proc declaredInScope*(x: untyped): bool
proc compiles*(x: untyped): bool
proc astToStr*[T](x: T): string
proc runnableExamples*(rdoccmd = "", body: untyped)
proc compileOption*(option: string): bool
proc compileOption*(option, arg: string): bool
template currentSourcePath*: string
proc slurp*(filename: string): string
proc staticRead*(filename: string): string
proc gorge*(command: string, input = "", cache = ""): string
proc staticExec*(command: string, input = "", cache = ""): string
proc gorgeEx*(command: string, input = "", cache = ""): tuple[output: string, exitCode: int]
#module $std/system/coro_detection.nim
const nimCoroutines* = true
const nimCoroutines* = false
#module $std/system/countbits_impl.nim
const useBuiltins* = not defined(noIntrinsicsBitOpts)
const noUndefined* = defined(noUndefinedBitOpts)
const useGCC_builtins*: auto
const useICC_builtins* = defined(icc) and useBuiltins
const useVCC_builtins* = defined(vcc) and useBuiltins
const arch64* = sizeof(int) == 8
func countSetBitsImpl*(x: SomeInteger): int
#module $std/system/ctypes.nim
type BiggestInt* = int64
type BiggestFloat* = float64
type BiggestUInt* = uint64
type clong* = ClongImpl
type culong* = CulongImpl
type cchar* = char
type cschar* = int8
type cshort* = int16
type cint* = int32
type csize_t* = uint
type clonglong* = int64
type cfloat* = float32
type cdouble* = float64
type clongdouble* = BiggestFloat
type cuchar* = char
type cushort* = uint16
type cuint* = uint32
type culonglong* = uint64
type ByteAddress* = int
type cstringArray* = ptr UncheckedArray[cstring]
type PFloat32* = ptr float32
type PFloat64* = ptr float64
type PInt64* = ptr int64
type PInt32* = ptr int32
type ClongImpl = (when defined(windows): int32 else: int)
type CulongImpl = (when defined(windows): uint32 else: uint)
#module $std/system/cyclebreaker.nim
proc thinout*[T](x: ref T)
proc thinout*[T: proc](x: T)
#module $std/system/deepcopy.nim
#module $std/system/dollars.nim
export addFloat
func `$`*(x: float | float32): string
proc `$`*(x: int): string
proc `$`*(x: int8): string
proc `$`*(x: int16): string
proc `$`*(x: int32): string
proc `$`*(x: int64): string
proc `$`*(x: uint): string
proc `$`*(x: uint8): string
proc `$`*(x: uint16): string
proc `$`*(x: uint32): string
proc `$`*(x: uint64): string
proc `$`*(x: bool): string
proc `$`*(x: char): string
proc `$`*(x: cstring): string
proc `$`*(x: string): string
proc `$`*[Enum: enum](x: Enum): string
proc `$`*(t: typedesc): string
proc `$`*[T: tuple](x: T): string
import std/objectdollar
export objectdollar
proc `$`*[T](x: set[T]): string
proc `$`*[T](x: seq[T]): string
proc `$`*[T, U](x: HSlice[T, U]): string
proc `$`*[T, IDX](x: array[IDX, T]): string
proc `$`*[T](x: openArray[T]): string
#module $std/system/dyncalls.nim
#module $std/system/embedded.nim
#module $std/system/exceptions.nim
type TimeEffect* = object of RootEffect
type IOEffect* = object of RootEffect
type ReadIOEffect* = object of IOEffect
type WriteIOEffect* = object of IOEffect
type ExecIOEffect* = object of IOEffect
type IOError* = object of CatchableError
type EOFError* = object of IOError
type OSError* = object of CatchableError
    errorCode*: int32
type LibraryError* = object of OSError
type ResourceExhaustedError* = object of CatchableError
type ArithmeticDefect* = object of Defect
type DivByZeroDefect* = object of ArithmeticDefect
type OverflowDefect* = object of ArithmeticDefect
type AccessViolationDefect* = object of Defect
type AssertionDefect* = object of Defect
type ValueError* = object of CatchableError
type KeyError* = object of ValueError
type OutOfMemDefect* = object of Defect
type IndexDefect* = object of Defect
type FieldDefect* = object of Defect
type RangeDefect* = object of Defect
type StackOverflowDefect* = object of Defect
type ReraiseDefect* = object of Defect
type ObjectAssignmentDefect* = object of Defect
type ObjectConversionDefect* = object of Defect
type FloatingPointDefect* = object of Defect
type FloatInvalidOpDefect* = object of FloatingPointDefect
type FloatDivByZeroDefect* = object of FloatingPointDefect
type FloatOverflowDefect* = object of FloatingPointDefect
type FloatUnderflowDefect* = object of FloatingPointDefect
type FloatInexactDefect* = object of FloatingPointDefect
type DeadThreadDefect* = object of Defect
type NilAccessDefect* = object of Defect
type ArithmeticError* = ArithmeticDefect
type DivByZeroError* = DivByZeroDefect
type OverflowError* = OverflowDefect
type AccessViolationError* = AccessViolationDefect
type AssertionError* = AssertionDefect
type OutOfMemError* = OutOfMemDefect
type IndexError* = IndexDefect
type FieldError* = FieldDefect
type RangeError* = RangeDefect
type StackOverflowError* = StackOverflowDefect
type ReraiseError* = ReraiseDefect
type ObjectAssignmentError* = ObjectAssignmentDefect
type ObjectConversionError* = ObjectConversionDefect
type FloatingPointError* = FloatingPointDefect
type FloatInvalidOpError* = FloatInvalidOpDefect
type FloatDivByZeroError* = FloatDivByZeroDefect
type FloatOverflowError* = FloatOverflowDefect
type FloatUnderflowError* = FloatUnderflowDefect
type FloatInexactError* = FloatInexactDefect
type DeadThreadError* = DeadThreadDefect
type NilAccessError* = NilAccessDefect
#module $std/system/excpt.nim
var errorMessageWriter*: (proc(msg: string))
var frameMsgBuf*: string
proc getFrameState*(): FrameState
proc setFrameState*(state: FrameState)
proc getFrame*(): PFrame
proc setFrame*(s: PFrame)
proc getGcFrame*(): GcFrame
proc popGcFrame*()
proc setGcFrame*(s: GcFrame)
proc pushGcFrame*(s: GcFrame)
proc stackTraceAvailable*(): bool
var onUnhandledException*: (proc(errorMsg: string))
proc getStackTraceEntries*(e: ref Exception): lent seq[StackTraceEntry]
proc getStackTraceEntries*(): seq[StackTraceEntry]
type FrameState = tuple[framePtr: PFrame, currException: ref Exception]
type GcFrame = ptr GcFrameHeader
type GcFrameHeader = object
#module $std/system/fatal.nim
#module $std/system/formatfloat.nim
import std/formatfloat
export formatfloat
#module $std/system/gc.nim
type ForeignCell* = object
    data*: pointer
proc protect*(x: pointer): ForeignCell
iterator dumpHeapInstances*(): tuple[name: cstring; count: int; sizes: int]
proc dumpNumberOfInstances*
proc dispose*(x: ForeignCell)
proc isNotForeign*(x: ForeignCell): bool
proc setupForeignThreadGc*()
proc tearDownForeignThreadGc*()
template setupForeignThreadGc*()
template tearDownForeignThreadGc*()
proc deallocHeap*(runFinalizers = true; allowGcAfterwards = true)
proc gcInvariant*()
proc GC_collectZct*()
proc GC_setMaxPause*(MaxPauseInUs: int)
proc GC_step*(us: int, strongAdvice = false, stackSize = -1)
#module $std/system/gc_common.nim
type ForeignCell* = object
    data*: pointer
proc protect*(x: pointer): ForeignCell
iterator dumpHeapInstances*(): tuple[name: cstring; count: int; sizes: int]
proc dumpNumberOfInstances*
proc dispose*(x: ForeignCell)
proc isNotForeign*(x: ForeignCell): bool
proc setupForeignThreadGc*()
proc tearDownForeignThreadGc*()
template setupForeignThreadGc*()
template tearDownForeignThreadGc*()
proc deallocHeap*(runFinalizers = true; allowGcAfterwards = true)
#module $std/system/gc_hooks.nim
proc traverseGlobals*()
proc traverseThreadLocals*()
var newObjHook*: proc(typ: PNimType, size: int): pointer
var traverseObjHook*: proc(p: pointer, op: int)
#module $std/system/gc_interface.nim
proc GC_disable*()
proc GC_enable*()
proc GC_fullCollect*()
proc GC_enableMarkAndSweep*()
proc GC_disableMarkAndSweep*()
proc GC_getStatistics*(): string
proc GC_ref*[T](x: ref T)
proc GC_ref*[T](x: seq[T])
proc GC_ref*(x: string)
proc GC_unref*[T](x: ref T)
proc GC_unref*[T](x: seq[T])
proc GC_unref*(x: string)
proc nimGC_setStackBottom*(theStackBottom: pointer)
template GC_disable*
template GC_enable*
template GC_fullCollect*
template GC_enableMarkAndSweep*
template GC_disableMarkAndSweep*
template GC_ref*[T](x: ref T)
template GC_ref*[T](x: seq[T])
template GC_ref*(x: string)
template GC_unref*[T](x: ref T)
template GC_unref*[T](x: seq[T])
template GC_unref*(x: string)
template GC_getStatistics*(): string
#module $std/system/gc_ms.nim
type ForeignCell* = object
    data*: pointer
proc protect*(x: pointer): ForeignCell
iterator dumpHeapInstances*(): tuple[name: cstring; count: int; sizes: int]
proc dumpNumberOfInstances*
proc dispose*(x: ForeignCell)
proc isNotForeign*(x: ForeignCell): bool
proc setupForeignThreadGc*()
proc tearDownForeignThreadGc*()
template setupForeignThreadGc*()
template tearDownForeignThreadGc*()
proc deallocHeap*(runFinalizers = true; allowGcAfterwards = true)
proc getCellId*[T](x: ref T): int
proc GC_logTrace*()
#module $std/system/gc_regions.nim
type MemRegion* = object
template withRegion*(r: var MemRegion; body: untyped)
proc deallocAll*(r: var MemRegion)
proc obstackPtr*(r: MemRegion): StackPtr
proc setObstackPtr*(r: var MemRegion; sp: StackPtr)
proc obstackPtr*(): StackPtr
proc setObstackPtr*(sp: StackPtr)
proc deallocAll*()
template withScratchRegion*(body: untyped)
proc joinRegion*(dest: var MemRegion; src: MemRegion)
proc isOnHeap*(r: MemRegion; p: pointer): bool
proc getOccupiedMem*(r: MemRegion): int
proc getFreeMem*(r: MemRegion): int
proc getTotalMem*(r: MemRegion): int
type StackPtr = object
#module $std/system/hti.nim
type PNimType* = ptr TNimType
type PNimType = ptr TNimType
type TNimType = object
    head*: pointer
    size*: int
    align*: int
    base*: ptr TNimType
    finalizer*: pointer
    marker*: proc(p: pointer, op: int)
    typeInfoV2*: pointer
#module $std/system/inclrtl.nim
const nimrtl*: auto
#module $std/system/indexerrors.nim
template formatErrorIndexBound*[T](i, a, b: T): string
template formatErrorIndexBound*[T](i, n: T): string
template formatFieldDefect*(f, discVal): string
#module $std/system/indices.nim
type BackwardsIndex* = distinct int
template `^`*(x: int): BackwardsIndex
proc `[]`*[T](s: openArray[T]; i: BackwardsIndex): T
proc `[]`*[Idx, T](a: array[Idx, T]; i: BackwardsIndex): T
proc `[]`*(s: string; i: BackwardsIndex): char
proc `[]`*[T](s: var openArray[T]; i: BackwardsIndex): var T
proc `[]`*[Idx, T](a: var array[Idx, T]; i: BackwardsIndex): var T
proc `[]`*(s: var string; i: BackwardsIndex): var char
proc `[]=`*[T](s: var openArray[T]; i: BackwardsIndex; x: T)
proc `[]=`*[Idx, T](a: var array[Idx, T]; i: BackwardsIndex; x: T)
proc `[]=`*(s: var string; i: BackwardsIndex; x: char)
template `..^`*(a, b: untyped): untyped
template `..<`*(a, b: untyped): untyped
template `[]`*(s: string; i: int): char
template `[]=`*(s: string; i: int; val: char)
proc `[]`*[T, U: Ordinal](s: string, x: HSlice[T, U]): string
proc `[]=`*[T, U: Ordinal](s: var string, x: HSlice[T, U], b: string)
proc `[]`*[Idx, T; U, V: Ordinal](a: array[Idx, T], x: HSlice[U, V]): seq[T]
proc `[]=`*[Idx, T; U, V: Ordinal](a: var array[Idx, T], x: HSlice[U, V], b: openArray[T])
proc `[]`*[T; U, V: Ordinal](s: openArray[T], x: HSlice[U, V]): seq[T]
proc `[]=`*[T; U, V: Ordinal](s: var seq[T], x: HSlice[U, V], b: openArray[T])
#module $std/system/integerops.nim
#module $std/system/integerprims.nim
#module $std/system/iterators.nim
iterator items*[T: not char](a: openArray[T]): lent2 T
iterator items*[T: char](a: openArray[T]): T
iterator mitems*[T](a: var openArray[T]): var T
iterator items*[IX, T](a: array[IX, T]): lent2 T
iterator mitems*[IX, T](a: var array[IX, T]): var T
iterator items*[T](a: set[T]): T
iterator items*(a: cstring): char
iterator mitems*(a: var cstring): var char
iterator items*[T: enum and Ordinal](E: typedesc[T]): T
iterator items*[T: Ordinal](s: Slice[T]): T
iterator pairs*[T](a: openArray[T]): tuple[key: int, val: T]
iterator mpairs*[T](a: var openArray[T]): tuple[key: int, val: var T]
iterator pairs*[IX, T](a: array[IX, T]): tuple[key: IX, val: T]
iterator mpairs*[IX, T](a: var array[IX, T]): tuple[key: IX, val: var T]
iterator pairs*[T](a: seq[T]): tuple[key: int, val: T]
iterator mpairs*[T](a: var seq[T]): tuple[key: int, val: var T]
iterator pairs*(a: string): tuple[key: int, val: char]
iterator mpairs*(a: var string): tuple[key: int, val: var char]
iterator pairs*(a: cstring): tuple[key: int, val: char]
iterator mpairs*(a: var cstring): tuple[key: int, val: var char]
iterator items*[T](a: seq[T]): lent2 T
iterator mitems*[T](a: var seq[T]): var T
iterator items*(a: string): char
iterator mitems*(a: var string): var char
iterator fields*[T: tuple | object](x: T): RootObj
iterator fields*[S: tuple | object, T: tuple | object](x: S, y: T): tuple[key: string, val: RootObj]
iterator fieldPairs*[T: tuple | object](x: T): tuple[key: string, val: RootObj]
iterator fieldPairs*[S: tuple | object, T: tuple | object](x: S, y: T): tuple[key: string, a, b: RootObj]
#module $std/system/iterators_1.nim
iterator countdown*[T](a, b: T, step: Positive = 1): T
iterator countup*[T](a, b: T, step: Positive = 1): T
iterator `..`*[T](a, b: T): T
iterator `..`*(a, b: int64): int64
iterator `..`*(a, b: int32): int32
iterator `..`*(a, b: uint64): uint64
iterator `..`*(a, b: uint32): uint32
iterator `..<`*[T](a, b: T): T
iterator `..<`*(a, b: int64): int64
iterator `..<`*(a, b: int32): int32
iterator `..<`*(a, b: uint64): uint64
iterator `..<`*(a, b: uint32): uint32
iterator `||`*[S, T](a: S, b: T, annotation: static string = "parallel for"): T
iterator `||`*[S, T](a: S, b: T, step: Positive, annotation: static string = "parallel for"): T
#module $std/system/jssys.nim
template formatErrorIndexBound*[T](i, a, b: T): string
template formatErrorIndexBound*[T](i, n: T): string
template formatFieldDefect*(f, discVal): string
proc log*(s: cstring)
proc getCurrentException*(): ref Exception
proc getCurrentExceptionMsg*(): string
proc setCurrentException*(exc: ref Exception)
proc getStackTrace*(): string
proc getStackTrace*(e: ref Exception): string
type PNimType* = ptr TNimType
type PNimType = ptr TNimType
type TNimType = object
    head*: pointer
    size*: int
    align*: int
    base*: ptr TNimType
    finalizer*: pointer
    marker*: proc(p: pointer, op: int)
    typeInfoV2*: pointer
#module $std/system/memalloc.nim
proc zeroMem*(p: pointer, size: Natural)
proc copyMem*(dest, source: pointer, size: Natural)
proc moveMem*(dest, source: pointer, size: Natural)
proc equalMem*(a, b: pointer, size: Natural): bool
proc cmpMem*(a, b: pointer, size: Natural): int
proc allocImpl*(size: Natural): pointer
proc alloc0Impl*(size: Natural): pointer
proc deallocImpl*(p: pointer)
proc reallocImpl*(p: pointer, newSize: Natural): pointer
proc realloc0Impl*(p: pointer, oldSize, newSize: Natural): pointer
proc allocSharedImpl*(size: Natural): pointer
proc allocShared0Impl*(size: Natural): pointer
proc deallocSharedImpl*(p: pointer)
proc reallocSharedImpl*(p: pointer, newSize: Natural): pointer
proc reallocShared0Impl*(p: pointer, oldSize, newSize: Natural): pointer
type AllocStats* = object
proc `-`*(a, b: AllocStats): AllocStats
template dumpAllocstats*(code: untyped)
proc getAllocStats*(): AllocStats
template alloc*(size: Natural): pointer
proc createU*(T: typedesc, size = 1.Positive): ptr T
template alloc0*(size: Natural): pointer
proc create*(T: typedesc, size = 1.Positive): ptr T
template realloc*(p: pointer, newSize: Natural): pointer
template realloc0*(p: pointer, oldSize, newSize: Natural): pointer
proc resize*[T](p: ptr T, newSize: Natural): ptr T
proc dealloc*(p: pointer)
template allocShared*(size: Natural): pointer
proc createSharedU*(T: typedesc, size = 1.Positive): ptr T
template allocShared0*(size: Natural): pointer
proc createShared*(T: typedesc, size = 1.Positive): ptr T
template reallocShared*(p: pointer, newSize: Natural): pointer
template reallocShared0*(p: pointer, oldSize, newSize: Natural): pointer
proc resizeShared*[T](p: ptr T, newSize: Natural): ptr T
proc deallocShared*(p: pointer)
proc freeShared*[T](p: ptr T)
proc getOccupiedMem*(): int
proc getFreeMem*(): int
proc getTotalMem*(): int
proc getOccupiedSharedMem*(): int
proc getFreeSharedMem*(): int
proc getTotalSharedMem*(): int
#module $std/system/memory.nim
proc nimCopyMem*(dest, source: pointer, size: Natural)
proc nimSetMem*(a: pointer, v: cint, size: Natural)
proc nimZeroMem*(p: pointer, size: Natural)
proc nimCmpMem*(a, b: pointer, size: Natural): cint
proc nimCStrLen*(a: cstring): int
#module $std/system/memtracker.nim
type LogEntry* = object
    op*: cstring
    address*: pointer
    size*: int
    file*: cstring
    line*: int
    thread*: int
type TrackLog* = object
    count*: int
    data*: array[400, LogEntry]
type TrackLogger* = proc(log: TrackLog)
var gLog*: TrackLog
var gLogger*: TrackLogger
proc trackLocation*(p: pointer; size: int)
proc setTrackLogger*(logger: TrackLogger)
proc memTrackerOp*(op: cstring; address: pointer; size: int)
proc memTrackerDisable*()
proc memTrackerEnable*()
#module $std/system/mmdisp.nim
proc iterToProc*(iter: typed, envType: typedesc; procName: untyped)
proc interiorAllocatedPtr*(p: pointer): pointer
proc isAllocatedPtr*(p: pointer): bool
proc getMaxMem*(): int
proc getMemCounters*(): (int, int)
type MemRegion* = object
template withRegion*(r: var MemRegion; body: untyped)
proc deallocAll*(r: var MemRegion)
proc obstackPtr*(r: MemRegion): StackPtr
proc setObstackPtr*(r: var MemRegion; sp: StackPtr)
proc obstackPtr*(): StackPtr
proc setObstackPtr*(sp: StackPtr)
proc deallocAll*()
template withScratchRegion*(body: untyped)
proc joinRegion*(dest: var MemRegion; src: MemRegion)
proc isOnHeap*(r: MemRegion; p: pointer): bool
proc getOccupiedMem*(r: MemRegion): int
proc getFreeMem*(r: MemRegion): int
proc getTotalMem*(r: MemRegion): int
proc traverseGlobals*()
proc traverseThreadLocals*()
var newObjHook*: proc(typ: PNimType, size: int): pointer
var traverseObjHook*: proc(p: pointer, op: int)
type ForeignCell* = object
    data*: pointer
proc protect*(x: pointer): ForeignCell
iterator dumpHeapInstances*(): tuple[name: cstring; count: int; sizes: int]
proc dumpNumberOfInstances*
proc dispose*(x: ForeignCell)
proc isNotForeign*(x: ForeignCell): bool
proc setupForeignThreadGc*()
proc tearDownForeignThreadGc*()
template setupForeignThreadGc*()
template tearDownForeignThreadGc*()
proc deallocHeap*(runFinalizers = true; allowGcAfterwards = true)
proc getCellId*[T](x: ref T): int
proc GC_logTrace*()
proc gcInvariant*()
proc GC_collectZct*()
proc GC_setMaxPause*(MaxPauseInUs: int)
proc GC_step*(us: int, strongAdvice = false, stackSize = -1)
type MemRegion = object
type StackPtr = object
#module $std/system/nimscript.nim
const buildOS*: string
const buildCPU*: string
proc getCurrentDir*(): string
proc paramStr*(i: int): string
proc paramCount*(): int
proc switch*(key: string, val = "")
proc warning*(name: string; val: bool)
proc hint*(name: string; val: bool)
proc patchFile*(package, filename, replacement: string)
proc getCommand*(): string
proc setCommand*(cmd: string; project = "")
proc cmpic*(a, b: string): int
proc getEnv*(key: string; default = ""): string
proc existsEnv*(key: string): bool
proc putEnv*(key, val: string)
proc delEnv*(key: string)
proc fileExists*(filename: string): bool
proc dirExists*(dir: string): bool
proc selfExe*(): string
proc toExe*(filename: string): string
proc toDll*(filename: string): string
template `--`*(key, val: untyped)
template `--`*(key: untyped)
type ScriptMode* {.pure.} = enum
    Silent, Verbose, Whatif
var mode*: ScriptMode
proc listDirs*(dir: string): seq[string]
proc listFiles*(dir: string): seq[string]
proc rmDir*(dir: string, checkDir = false)
proc rmFile*(file: string)
proc mkDir*(dir: string)
proc mvFile*(`from`, to: string)
proc mvDir*(`from`, to: string)
proc cpFile*(`from`, to: string)
proc cpDir*(`from`, to: string)
proc exec*(command: string)
proc exec*(command: string, input: string, cache = "")
proc selfExec*(command: string)
proc put*(key, value: string)
proc get*(key: string): string
proc exists*(key: string): bool
proc nimcacheDir*(): string
proc projectName*(): string
proc projectDir*(): string
proc projectPath*(): string
proc thisDir*(): string
proc cd*(dir: string)
proc findExe*(bin: string): string
template withDir*(dir: string; body: untyped): untyped
proc cppDefine*(define: string)
proc readLineFromStdin*(): string
proc readAllFromStdin*(): string
template task*(name: untyped; description: string; body: untyped): untyped
var packageName* = ""
var version*: string
var author*: string
var description*: string
var license*: string
var srcDir*: string
var binDir*: string
var backend*: string
var skipDirs*, skipFiles*, skipExt*, installDirs*, installFiles*, installExt*, bin*: seq[string]
var requiresData*: seq[string]
proc requires*(deps: varargs[string])
#module $std/system/orc.nim
proc getThreadId*(): int
type OrcStats* = object
    freedCyclicObjects*: int
proc GC_orcStats*(): OrcStats
proc GC_runOrc*
proc GC_enableOrc*()
proc GC_disableOrc*()
proc GC_prepareOrc*(): int
proc GC_partialCollect*(limit: int)
proc GC_fullCollect*
proc GC_enableMarkAndSweep*()
proc GC_disableMarkAndSweep*()
#module $std/system/osalloc.nim
#module $std/system/platforms.nim
type CpuPlatform* {.pure.} = enum
    none, i386, m68k, alpha, powerpc, powerpc64, powerpc64el, sparc, sparc64, hppa, ia64, amd64, mips, mipsel, mips64, mips64el, arm, arm64, vm, avr, msp430, riscv32, riscv64, wasm32, e2k, loongarch64, s390x, wasm64
type OsPlatform* {.pure.} = enum
    none, dos, windows, os2, linux, morphos, skyos, solaris, irix, netbsd, freebsd, openbsd, aix, palmos, qnx, amiga, atari, netware, macos, macosx, haiku, android, js, standalone, nintendoswitch, illumos
const targetOS*: auto
const targetCPU*: auto
#module $std/system/profiler.nim
type StackTrace* = object
    lines*: array[0..MaxTraceLen -1, cstring]
    files*: array[0..MaxTraceLen -1, cstring]
type ProfilerHook* = proc(st: StackTrace)
proc `[]`*(st: StackTrace, i: int): cstring
var profilingRequestedHook*: proc(): bool
type MemProfilerHook* = proc(st: StackTrace, requestedSize: int)
var profilerHook*: MemProfilerHook
var profilerHook*: ProfilerHook
#module $std/system/ptrarith.nim
#module $std/system/rawquits.nim
#module $std/system/repr.nim
proc reprDiscriminant*(e: int, typ: PNimType): string
#module $std/system/repr_impl.nim
proc reprDiscriminant*(e: int, typ: PNimType): string
#module $std/system/repr_v2.nim
const nimrtl*: auto
proc repr*(x: NimNode): string
proc repr*(x: int): string
proc repr*(x: int8): string
proc repr*(x: int16): string
proc repr*(x: int32): string
proc repr*(x: int64): string
proc repr*(x: uint): string
proc repr*(x: uint8): string
proc repr*(x: uint16): string
proc repr*(x: uint32): string
proc repr*(x: uint64): string
proc repr*(x: float): string
proc repr*(x: float32): string
proc repr*(x: bool): string
proc repr*(x: char): string
proc repr*(x: string | cstring): string
proc repr*[Enum: enum](x: Enum): string
proc reprDiscriminant*(e: int): string
proc repr*(p: pointer): string
proc repr*(p: proc | iterator): string
template repr*[T: distinct |(range and not enum)](x: T): string
template repr*(t: typedesc): string
proc repr*[T: tuple | object](x: T): string
proc repr*[T](x: ref T | ptr T): string
proc repr*[T](x: set[T]): string
proc repr*[T](x: seq[T]): string
proc repr*[T, IDX](x: array[IDX, T]): string
proc repr*[T](x: openArray[T]): string
proc repr*[T](x: UncheckedArray[T]): string
#module $std/system/reprjs.nim
proc reprDiscriminant*(e: int, typ: PNimType): string
#module $std/system/rwlocks.nim
type RwLock* {.pure.} = object
proc initRwLock*(L: var RwLock)
proc deinitRwLock*(L: var RwLock)
proc acquireRead*(L: var RwLock)
proc releaseRead*(L: var RwLock)
proc acquireWrite*(L: var RwLock)
proc releaseWrite*(L: var RwLock)
template withReadLock*(L: var RwLock, body: untyped)
template withWriteLock*(L: var RwLock, body: untyped)
#module $std/system/seqs_v2.nim
type RwLock* {.pure.} = object
proc initRwLock*(L: var RwLock)
proc deinitRwLock*(L: var RwLock)
proc acquireRead*(L: var RwLock)
proc releaseRead*(L: var RwLock)
proc acquireWrite*(L: var RwLock)
proc releaseWrite*(L: var RwLock)
template withReadLock*(L: var RwLock, body: untyped)
template withWriteLock*(L: var RwLock, body: untyped)
proc getThreadId*(): int
template yrcMutatorLock*(t: typedesc; body: untyped)
type NimSeqV2*[T] = object
proc shrink*[T](x: var seq[T]; newLen: Natural)
proc grow*[T](x: var seq[T]; newLen: Natural; value: T)
proc add*[T](x: var seq[T]; y: sink T)
func capacity*[T](self: seq[T]): int
#module $std/system/seqs_v2_reimpl.nim
#module $std/system/setops.nim
func incl*[T](x: var set[T], y: T)
template incl*[T](x: var set[T], y: set[T])
func excl*[T](x: var set[T], y: T)
template excl*[T](x: var set[T], y: set[T])
func card*[T](x: set[T]): int
func len*[T](x: set[T]): int
func `*`*[T](x, y: set[T]): set[T]
func `+`*[T](x, y: set[T]): set[T]
func `-`*[T](x, y: set[T]): set[T]
func contains*[T](x: set[T], y: T): bool
#module $std/system/sets.nim
proc countBits32*(n: uint32): int
proc countBits64*(n: uint64): int
#module $std/system/stacktraces.nim
const reraisedFromBegin* = -10
const reraisedFromEnd* = -100
const maxStackTraceLines* = 128
type cuintptr_t* = uint
type StackTraceOverrideGetTracebackProc* = proc(): string
type StackTraceOverrideGetProgramCountersProc* = proc(maxLength: cint): seq[cuintptr_t]
type StackTraceOverrideGetDebuggingInfoProc* = proc(programCounters: seq[cuintptr_t], maxLength: cint): seq[StackTraceEntry]
proc registerStackTraceOverride*(overrideProc: StackTraceOverrideGetTracebackProc)
proc registerStackTraceOverrideGetProgramCounters*(overrideProc: StackTraceOverrideGetProgramCountersProc)
proc registerStackTraceOverrideGetDebuggingInfo*(overrideProc: StackTraceOverrideGetDebuggingInfoProc)
proc auxWriteStackTraceWithOverride*(s: var string)
proc auxWriteStackTraceWithOverride*(s: var seq[StackTraceEntry])
proc addDebuggingInfo*(s: seq[StackTraceEntry]): seq[StackTraceEntry]
#module $std/system/strmantle.nim
proc GC_getStatistics*(): string
#module $std/system/strs_v2.nim
proc prepareMutation*(s: var string)
func capacity*(self: string): int
proc beginStore*(s: var string; newLen: int; start = 0): ptr UncheckedArray[char]
proc endStore*(s: var string)
template readRawData*(s: string; start = 0): ptr UncheckedArray[char]
template readRawDataStable*(s: var string; start = 0): ptr UncheckedArray[char]
#module $std/system/strs_v3.nim
proc nimStrAtV3*(s: var SmallString; i: int): char
proc nimStrPutV3*(s: var SmallString; i: int; c: char)
proc continuesWith*(s, sub: SmallString; start: int): bool
proc startsWith*(s, sub: SmallString): bool
proc endsWith*(s, sub: SmallString): bool
proc prepareMutation*(s: var string)
proc nimStrAtMutV3*(s: var SmallString; i: int): var char
func capacity*(self: SmallString): int
proc completeStore*(s: var string)
proc beginStore*(s: var string; newLen: int; start = 0): ptr UncheckedArray[char]
proc endStore*(s: var string)
template readRawData*(s: string; start = 0): ptr UncheckedArray[char]
proc readRawDataStable*(s: var string; start = 0): ptr UncheckedArray[char]
type SmallString = object
#module $std/system/sysmem.nim
proc nimCStrLen*(a: cstring): int
#module $std/system/sysstr.nim
func capacity*(self: string): int
func capacity*[T](self: seq[T]): int
#module $std/system/threadids.nim
proc getThreadId*(): int
#module $std/system/threadimpl.nim
var nimThreadDestructionHandlers*: seq[proc()]
proc setupForeignThreadGc*()
proc tearDownForeignThreadGc*()
proc onThreadDestruction*(handler: proc())
template nimThreadProcWrapperBody*(closure: untyped): untyped
#module $std/system/threadlocalstorage.nim
#module $std/system/timers.nim
#module $std/system/yrc.nim
type PreventThreadFromCollectProc* = proc(): bool
proc GC_setPreventThreadFromCollectProc*(cb: PreventThreadFromCollectProc)
proc GC_getPreventThreadFromCollectProc*(): PreventThreadFromCollectProc
type OrcStats* = object
    freedCyclicObjects*: int
    regFresh*, regRepeat*, regCross*, regSelf*: int
    capTotal*, capRepeat*, capPruned*: int
proc GC_orcStats*(): OrcStats
proc GC_runOrc*
proc GC_enableOrc*()
proc GC_disableOrc*()
proc GC_prepareOrc*(): int
proc GC_partialCollect*(limit: int)
proc GC_fullCollect*
proc GC_enableMarkAndSweep*()
proc GC_disableMarkAndSweep*()
#module $std/tableimpl.nim
const defaultInitialSize* = 32
#module $std/tables.nim
import std/hashes
import std/algorithm
type Table*[A, B] = object
type TableRef*[A, B] = ref Table[A, B]
const defaultInitialSize* = 32
proc initTable*[A, B](initialSize = defaultInitialSize): Table[A, B]
proc `[]=`*[A, B](t: var Table[A, B], key: sink A, val: sink B)
proc toTable*[A, B](pairs: openArray[(A, B)]): Table[A, B]
proc `[]`*[A, B](t: Table[A, B], key: A): lent B
proc `[]`*[A, B](t: var Table[A, B], key: A): var B
proc hasKey*[A, B](t: Table[A, B], key: A): bool
proc contains*[A, B](t: Table[A, B], key: A): bool
proc hasKeyOrPut*[A, B](t: var Table[A, B], key: A, val: B): bool
proc getOrDefault*[A, B](t: Table[A, B], key: A): B
proc getOrDefault*[A, B](t: Table[A, B], key: A, def: B): B
proc mgetOrPut*[A, B](t: var Table[A, B], key: A, val: B): var B
proc mgetOrPut*[A, B](t: var Table[A, B], key: A): var B
proc len*[A, B](t: Table[A, B]): int
proc add*[A, B](t: var Table[A, B], key: sink A, val: sink B)
proc del*[A, B](t: var Table[A, B], key: A)
proc pop*[A, B](t: var Table[A, B], key: A, val: var B): bool
proc take*[A, B](t: var Table[A, B], key: A, val: var B): bool
proc clear*[A, B](t: var Table[A, B])
proc `$`*[A, B](t: Table[A, B]): string
proc `==`*[A, B](s, t: Table[A, B]): bool
proc indexBy*[A, B, C](collection: A, index: proc(x: B): C): Table[C, B]
template withValue*[A, B](t: var Table[A, B], key: A, value, body: untyped) =
  var value {.inject.}: auto
template withValue*[A, B](t: var Table[A, B], key: A, value, body1, body2: untyped): untyped =
  var value {.inject.}: auto
template withValue*[A, B](t: Table[A, B], key: A, value, body1, body2: untyped): untyped =
  var value {.inject.}: auto
template withValue*[A, B](t: Table[A, B], key: A, value, body: untyped)
iterator pairs*[A, B](t: Table[A, B]): (A, B)
iterator mpairs*[A, B](t: var Table[A, B]): (A, var B)
iterator keys*[A, B](t: Table[A, B]): lent A
iterator values*[A, B](t: Table[A, B]): lent B
iterator mvalues*[A, B](t: var Table[A, B]): var B
iterator allValues*[A, B](t: Table[A, B]; key: A): B
proc newTable*[A, B](initialSize = defaultInitialSize): TableRef[A, B]
proc newTable*[A, B](pairs: openArray[(A, B)]): TableRef[A, B]
proc newTableFrom*[A, B, C](collection: A, index: proc(x: B): C): TableRef[C, B]
proc `[]`*[A, B](t: TableRef[A, B], key: A): var B
proc `[]=`*[A, B](t: TableRef[A, B], key: sink A, val: sink B)
proc hasKey*[A, B](t: TableRef[A, B], key: A): bool
proc contains*[A, B](t: TableRef[A, B], key: A): bool
proc hasKeyOrPut*[A, B](t: TableRef[A, B], key: A, val: B): bool
proc getOrDefault*[A, B](t: TableRef[A, B], key: A): B
proc getOrDefault*[A, B](t: TableRef[A, B], key: A, def: B): B
proc mgetOrPut*[A, B](t: TableRef[A, B], key: A, val: B): var B
proc mgetOrPut*[A, B](t: TableRef[A, B], key: A): var B
proc len*[A, B](t: TableRef[A, B]): int
proc add*[A, B](t: TableRef[A, B], key: sink A, val: sink B)
proc del*[A, B](t: TableRef[A, B], key: A)
proc pop*[A, B](t: TableRef[A, B], key: A, val: var B): bool
proc take*[A, B](t: TableRef[A, B], key: A, val: var B): bool
proc clear*[A, B](t: TableRef[A, B])
proc `$`*[A, B](t: TableRef[A, B]): string
proc `==`*[A, B](s, t: TableRef[A, B]): bool
iterator pairs*[A, B](t: TableRef[A, B]): (A, B)
iterator mpairs*[A, B](t: TableRef[A, B]): (A, var B)
iterator keys*[A, B](t: TableRef[A, B]): lent A
iterator values*[A, B](t: TableRef[A, B]): lent B
iterator mvalues*[A, B](t: TableRef[A, B]): var B
type OrderedTable*[A, B] = object
type OrderedTableRef*[A, B] = ref OrderedTable[A, B]
proc initOrderedTable*[A, B](initialSize = defaultInitialSize): OrderedTable[A, B]
proc `[]=`*[A, B](t: var OrderedTable[A, B], key: sink A, val: sink B)
proc toOrderedTable*[A, B](pairs: openArray[(A, B)]): OrderedTable[A, B]
proc `[]`*[A, B](t: OrderedTable[A, B], key: A): lent B
proc `[]`*[A, B](t: var OrderedTable[A, B], key: A): var B
proc hasKey*[A, B](t: OrderedTable[A, B], key: A): bool
proc contains*[A, B](t: OrderedTable[A, B], key: A): bool
proc hasKeyOrPut*[A, B](t: var OrderedTable[A, B], key: A, val: B): bool
proc getOrDefault*[A, B](t: OrderedTable[A, B], key: A): B
proc getOrDefault*[A, B](t: OrderedTable[A, B], key: A, def: B): B
proc mgetOrPut*[A, B](t: var OrderedTable[A, B], key: A, val: B): var B
proc mgetOrPut*[A, B](t: var OrderedTable[A, B], key: A): var B
proc len*[A, B](t: OrderedTable[A, B]): int
proc add*[A, B](t: var OrderedTable[A, B], key: sink A, val: sink B)
proc del*[A, B](t: var OrderedTable[A, B], key: A)
proc pop*[A, B](t: var OrderedTable[A, B], key: A, val: var B): bool
proc clear*[A, B](t: var OrderedTable[A, B])
proc sort*[A, B](t: var OrderedTable[A, B], cmp: proc(x, y:(A, B)): int, order = SortOrder.Ascending)
proc `$`*[A, B](t: OrderedTable[A, B]): string
proc `==`*[A, B](s, t: OrderedTable[A, B]): bool
iterator pairs*[A, B](t: OrderedTable[A, B]): (A, B)
iterator mpairs*[A, B](t: var OrderedTable[A, B]): (A, var B)
iterator keys*[A, B](t: OrderedTable[A, B]): lent A
iterator values*[A, B](t: OrderedTable[A, B]): lent B
iterator mvalues*[A, B](t: var OrderedTable[A, B]): var B
proc newOrderedTable*[A, B](initialSize = defaultInitialSize): OrderedTableRef[A, B]
proc newOrderedTable*[A, B](pairs: openArray[(A, B)]): OrderedTableRef[A, B]
proc `[]`*[A, B](t: OrderedTableRef[A, B], key: A): var B
proc `[]=`*[A, B](t: OrderedTableRef[A, B], key: sink A, val: sink B)
proc hasKey*[A, B](t: OrderedTableRef[A, B], key: A): bool
proc contains*[A, B](t: OrderedTableRef[A, B], key: A): bool
proc hasKeyOrPut*[A, B](t: OrderedTableRef[A, B], key: A, val: B): bool
proc getOrDefault*[A, B](t: OrderedTableRef[A, B], key: A): B
proc getOrDefault*[A, B](t: OrderedTableRef[A, B], key: A, def: B): B
proc mgetOrPut*[A, B](t: OrderedTableRef[A, B], key: A, val: B): var B
proc mgetOrPut*[A, B](t: OrderedTableRef[A, B], key: A): var B
proc len*[A, B](t: OrderedTableRef[A, B]): int
proc add*[A, B](t: OrderedTableRef[A, B], key: sink A, val: sink B)
proc del*[A, B](t: OrderedTableRef[A, B], key: A)
proc pop*[A, B](t: OrderedTableRef[A, B], key: A, val: var B): bool
proc clear*[A, B](t: OrderedTableRef[A, B])
proc sort*[A, B](t: OrderedTableRef[A, B], cmp: proc(x, y:(A, B)): int, order = SortOrder.Ascending)
proc `$`*[A, B](t: OrderedTableRef[A, B]): string
proc `==`*[A, B](s, t: OrderedTableRef[A, B]): bool
iterator pairs*[A, B](t: OrderedTableRef[A, B]): (A, B)
iterator mpairs*[A, B](t: OrderedTableRef[A, B]): (A, var B)
iterator keys*[A, B](t: OrderedTableRef[A, B]): lent A
iterator values*[A, B](t: OrderedTableRef[A, B]): lent B
iterator mvalues*[A, B](t: OrderedTableRef[A, B]): var B
type CountTable*[A] = object
type CountTableRef*[A] = ref CountTable[A]
proc inc*[A](t: var CountTable[A], key: A, val = 1)
proc initCountTable*[A](initialSize = defaultInitialSize): CountTable[A]
proc toCountTable*[A](keys: openArray[A]): CountTable[A]
proc `[]`*[A](t: CountTable[A], key: A): int
proc `[]=`*[A](t: var CountTable[A], key: A, val: int)
proc len*[A](t: CountTable[A]): int
proc smallest*[A](t: CountTable[A]): tuple[key: A, val: int]
proc largest*[A](t: CountTable[A]): tuple[key: A, val: int]
proc hasKey*[A](t: CountTable[A], key: A): bool
proc contains*[A](t: CountTable[A], key: A): bool
proc getOrDefault*[A](t: CountTable[A], key: A; def: int = 0): int
proc del*[A](t: var CountTable[A], key: A)
proc pop*[A](t: var CountTable[A], key: A, val: var int): bool
proc clear*[A](t: var CountTable[A])
proc sort*[A](t: var CountTable[A], order = SortOrder.Descending)
proc merge*[A](s: var CountTable[A], t: CountTable[A])
proc merge*[A](s, t: CountTable[A]): CountTable[A]
proc `$`*[A](t: CountTable[A]): string
proc `==`*[A](s, t: CountTable[A]): bool
iterator pairs*[A](t: CountTable[A]): (A, int)
iterator mpairs*[A](t: var CountTable[A]): (A, var int)
iterator keys*[A](t: CountTable[A]): lent A
iterator values*[A](t: CountTable[A]): int
iterator mvalues*[A](t: var CountTable[A]): var int
proc inc*[A](t: CountTableRef[A], key: A, val = 1)
proc newCountTable*[A](initialSize = defaultInitialSize): CountTableRef[A]
proc newCountTable*[A](keys: openArray[A]): CountTableRef[A]
proc `[]`*[A](t: CountTableRef[A], key: A): int
proc `[]=`*[A](t: CountTableRef[A], key: A, val: int)
proc smallest*[A](t: CountTableRef[A]): tuple[key: A, val: int]
proc largest*[A](t: CountTableRef[A]): tuple[key: A, val: int]
proc hasKey*[A](t: CountTableRef[A], key: A): bool
proc contains*[A](t: CountTableRef[A], key: A): bool
proc getOrDefault*[A](t: CountTableRef[A], key: A, def: int): int
proc len*[A](t: CountTableRef[A]): int
proc del*[A](t: CountTableRef[A], key: A)
proc pop*[A](t: CountTableRef[A], key: A, val: var int): bool
proc clear*[A](t: CountTableRef[A])
proc sort*[A](t: CountTableRef[A], order = SortOrder.Descending)
proc merge*[A](s, t: CountTableRef[A])
proc `$`*[A](t: CountTableRef[A]): string
proc `==`*[A](s, t: CountTableRef[A]): bool
iterator pairs*[A](t: CountTableRef[A]): (A, int)
iterator mpairs*[A](t: CountTableRef[A]): (A, var int)
iterator keys*[A](t: CountTableRef[A]): A
iterator values*[A](t: CountTableRef[A]): int
iterator mvalues*[A](t: CountTableRef[A]): var int
proc hash*[K, V](s: Table[K, V]): Hash
proc hash*[K, V](s: OrderedTable[K, V]): Hash
proc hash*[V](s: CountTable[V]): Hash
#module $std/tasks.nim
import std/isolation
export isolation
type Task* = object
proc `=copy`*(x: var Task, y: Task)
proc `=destroy`*(t: Task)
proc `=destroy`*(t: var Task)
proc invoke*(task: Task; res: pointer = nil)
macro toTask*(e: typed): Task
#module $std/tempfiles.nim
import std/syncio
proc genTempPath*(prefix, suffix: string, dir = ""): string
proc createTempFile*(prefix, suffix: string, dir = ""): tuple[cfile: File, path: string]
proc createTempDir*(prefix, suffix: string, dir = ""): string
#module $std/terminal.nim
import std/colors
import std/syncio
const ansiResetCode* = "\e[0m"
proc terminalWidthIoctl*(handles: openArray[Handle]): int
proc terminalHeightIoctl*(handles: openArray[Handle]): int
proc terminalWidth*(): int
proc terminalHeight*(): int
proc getCursorPos*(): tuple[x, y: int]
proc terminalWidthIoctl*(fds: openArray[int]): int
proc terminalHeightIoctl*(fds: openArray[int]): int
proc terminalSize*(): tuple[w, h: int]
proc hideCursor*(f: File)
proc showCursor*(f: File)
proc setCursorPos*(f: File, x, y: int)
proc setCursorXPos*(f: File, x: int)
proc setCursorYPos*(f: File, y: int)
proc cursorUp*(f: File, count = 1)
proc cursorDown*(f: File, count = 1)
proc cursorForward*(f: File, count = 1)
proc cursorBackward*(f: File, count = 1)
proc eraseLineEnd*(f: File)
proc eraseLineStart*(f: File)
proc eraseDown*(f: File)
proc eraseUp*(f: File)
proc eraseLine*(f: File)
proc eraseScreen*(f: File)
proc resetAttributes*(f: File)
type Style* = enum
    styleBright, styleDim, styleItalic, styleUnderscore, styleBlink, styleBlinkRapid, styleReverse, styleHidden, styleStrikethrough
proc ansiStyleCode*(style: int): string
template ansiStyleCode*(style: Style): string
template ansiStyleCode*(style: static[Style]): string
proc setStyle*(f: File, style: set[Style])
proc writeStyled*(txt: string, style: set[Style] = { styleBright })
type ForegroundColor* = enum
    fgBlack, fgRed, fgGreen, fgYellow, fgBlue, fgMagenta, fgCyan, fgWhite, fg8Bit, fgDefault
type BackgroundColor* = enum
    bgBlack, bgRed, bgGreen, bgYellow, bgBlue, bgMagenta, bgCyan, bgWhite, bg8Bit, bgDefault
proc setForegroundColor*(f: File, fg: ForegroundColor, bright = false)
proc setBackgroundColor*(f: File, bg: BackgroundColor, bright = false)
proc ansiForegroundColorCode*(fg: ForegroundColor, bright = false): string
template ansiForegroundColorCode*(fg: static[ForegroundColor], bright: static[bool] = false): string
proc ansiForegroundColorCode*(color: Color): string
template ansiForegroundColorCode*(color: static[Color]): string
proc ansiBackgroundColorCode*(color: Color): string
template ansiBackgroundColorCode*(color: static[Color]): string
proc setForegroundColor*(f: File, color: Color)
proc setBackgroundColor*(f: File, color: Color)
proc isatty*(f: File): bool
type TerminalCmd* = enum
    resetStyle, fgColor, bgColor
macro styledWrite*(f: File, m: varargs[typed]): untyped
template styledWriteLine*(f: File, args: varargs[untyped])
template styledEcho*(args: varargs[untyped])
proc getch*(): char
proc readPasswordFromStdin*(prompt: string, password: var string): bool
proc readPasswordFromStdin*(prompt = "password: "): string
template hideCursor*()
template showCursor*()
template setCursorPos*(x, y: int)
template setCursorXPos*(x: int)
template setCursorYPos*(x: int)
template cursorUp*(count = 1)
template cursorDown*(count = 1)
template cursorForward*(count = 1)
template cursorBackward*(count = 1)
template eraseLine*()
template eraseScreen*()
template setStyle*(style: set[Style])
template setForegroundColor*(fg: ForegroundColor, bright = false)
template setBackgroundColor*(bg: BackgroundColor, bright = false)
template setForegroundColor*(color: Color)
template setBackgroundColor*(color: Color)
proc resetAttributes*()
proc isTrueColorSupported*(): bool
proc enableTrueColors*()
proc disableTrueColors*()
#module $std/termios.nim
type Speed* = cuint
type Cflag* = cuint
const NCCS* = when defined(macosx): 20 else: 32
type Termios* = object
    c_iflag*: Cflag
    c_oflag*: Cflag
    c_cflag*: Cflag
    c_lflag*: Cflag
    c_line*: cuchar
    c_cc*: array[NCCS, cuchar]
    c_ispeed*: Speed
    c_ospeed*: Speed
var VINTR*: cint
var VQUIT*: cint
var VERASE*: cint
var VKILL*: cint
var VEOF*: cint
var VTIME*: cint
var VMIN*: cint
var VSTART*: cint
var VSTOP*: cint
var VSUSP*: cint
var VEOL*: cint
var IGNBRK*: Cflag
var BRKINT*: Cflag
var IGNPAR*: Cflag
var PARMRK*: Cflag
var INPCK*: Cflag
var ISTRIP*: Cflag
var INLCR*: Cflag
var IGNCR*: Cflag
var ICRNL*: Cflag
var IUCLC*: Cflag
var IXON*: Cflag
var IXANY*: Cflag
var IXOFF*: Cflag
var OPOST*: Cflag
var ONLCR*: Cflag
var OCRNL*: Cflag
var ONOCR*: Cflag
var ONLRET*: Cflag
var OFILL*: Cflag
var OFDEL*: Cflag
var NLDLY*: Cflag
var NL0*: Cflag
var NL1*: Cflag
var CRDLY*: Cflag
var CR0*: Cflag
var CR1*: Cflag
var CR2*: Cflag
var CR3*: Cflag
var TABDLY*: Cflag
var TAB0*: Cflag
var TAB1*: Cflag
var TAB2*: Cflag
var TAB3*: Cflag
var BSDLY*: Cflag
var BS0*: Cflag
var BS1*: Cflag
var FFDLY*: Cflag
var FF0*: Cflag
var FF1*: Cflag
var VTDLY*: Cflag
var VT0*: Cflag
var VT1*: Cflag
var B0*: Speed
var B50*: Speed
var B75*: Speed
var B110*: Speed
var B134*: Speed
var B150*: Speed
var B200*: Speed
var B300*: Speed
var B600*: Speed
var B1200*: Speed
var B1800*: Speed
var B2400*: Speed
var B4800*: Speed
var B9600*: Speed
var B19200*: Speed
var B38400*: Speed
var B57600*: Speed
var B115200*: Speed
var B230400*: Speed
var B460800*: Speed
var B500000*: Speed
var B576000*: Speed
var B921600*: Speed
var B1000000*: Speed
var B1152000*: Speed
var B1500000*: Speed
var B2000000*: Speed
var B2500000*: Speed
var B3000000*: Speed
var B3500000*: Speed
var B4000000*: Speed
var EXTA*: Speed
var EXTB*: Speed
var CSIZE*: Cflag
var CS5*: Cflag
var CS6*: Cflag
var CS7*: Cflag
var CS8*: Cflag
var CSTOPB*: Cflag
var CREAD*: Cflag
var PARENB*: Cflag
var PARODD*: Cflag
var HUPCL*: Cflag
var CLOCAL*: Cflag
var ISIG*: Cflag
var ICANON*: Cflag
var ECHO*: Cflag
var ECHOE*: Cflag
var ECHOK*: Cflag
var ECHONL*: Cflag
var NOFLSH*: Cflag
var TOSTOP*: Cflag
var IEXTEN*: Cflag
var TCOOFF*: cint
var TCOON*: cint
var TCIOFF*: cint
var TCION*: cint
var TCIFLUSH*: cint
var TCOFLUSH*: cint
var TCIOFLUSH*: cint
var TCSANOW*: cint
var TCSADRAIN*: cint
var TCSAFLUSH*: cint
template cceq*(val, c): untyped
proc cfGetOspeed*(termios: ptr Termios): Speed
proc cfGetIspeed*(termios: ptr Termios): Speed
proc cfSetOspeed*(termios: ptr Termios; speed: Speed): cint
proc cfSetIspeed*(termios: ptr Termios; speed: Speed): cint
proc tcGetAttr*(fd: cint; termios: ptr Termios): cint
proc tcSetAttr*(fd: cint; optional_actions: cint; termios: ptr Termios): cint
proc tcSendBreak*(fd: cint; duration: cint): cint
proc tcDrain*(fd: cint): cint
proc tcFlush*(fd: cint; queue_selector: cint): cint
proc tcFlow*(fd: cint; action: cint): cint
var TIOCGWINSZ*: culong
type IOctl_WinSize* = object
    ws_row*, ws_col*, ws_xpixel*, ws_ypixel*: cushort
proc ioctl*(fd: cint, request: culong, reply: ptr IOctl_WinSize): int
#module $std/threadpool.nim
type FlowVarBase* = ref FlowVarBaseObj
type FlowVar*[T] = ref FlowVarObj[T]
proc blockUntil*(fv: var FlowVarBaseObj)
proc awaitAndThen*[T](fv: FlowVar[T]; action: proc(x: T))
proc unsafeRead*[T](fv: FlowVar[ref T]): ptr T
proc `^`*[T](fv: FlowVar[T]): T
proc blockUntilAny*(flowVars: openArray[FlowVarBase]): int
proc isReady*(fv: FlowVarBase): bool
const MaxThreadPoolSize* = 256
const MaxDistinguishedThread* = 32
type ThreadId* = range[0..MaxDistinguishedThread -1]
proc setMinPoolSize*(size: range[1..MaxThreadPoolSize])
proc setMaxPoolSize*(size: range[1..MaxThreadPoolSize])
proc preferSpawn*(): bool
proc spawn*(call: sink typed)
proc pinnedSpawn*(id: ThreadId; call: sink typed)
template spawnX*(call)
proc parallel*(body: untyped)
proc sync*()
type FlowVarBaseObj = object of RootObj
type FlowVarObj[T] = object of FlowVarBaseObj
#module $std/time_t.nim
type Time* = Impl
import std/posix
export posix.Time
type Impl = distinct int64
#module $std/times.nim
const nimrtl*: auto
type Month* = enum
    mJan, mFeb, mMar, mApr, mMay, mJun, mJul, mAug, mSep, mOct, mNov, mDec
type WeekDay* = enum
    dMon, dTue, dWed, dThu, dFri, dSat, dSun
type MonthdayRange* = range[1..31]
type HourRange* = range[0..23]
type MinuteRange* = range[0..59]
type SecondRange* = range[0..60]
type YeardayRange* = range[0..365]
type NanosecondRange* = range[0..999_999_999]
type IsoWeekRange* = range[1..53]
type IsoYear* = distinct int
type Time* = object
type DateTime* = object of RootObj
type Duration* = object
type TimeUnit* = enum
    Nanoseconds, Microseconds, Milliseconds, Seconds, Minutes, Hours, Days, Weeks, Months, Years
type FixedTimeUnit* = range[Nanoseconds..Weeks]
type TimeInterval* = object
    nanoseconds*: int
    microseconds*: int
    milliseconds*: int
    seconds*: int
    minutes*: int
    hours*: int
    days*: int
    weeks*: int
    months*: int
    years*: int
type Timezone* = ref object
type ZonedTime* = object
    time*: Time
    utcOffset*: int
    isDst*: bool
type DurationParts* = array[FixedTimeUnit, int64]
type TimeIntervalParts* = array[TimeUnit, int]
proc convert*[T: SomeInteger](unitFrom, unitTo: FixedTimeUnit, quantity: T): T
proc isLeapYear*(year: int): bool
proc getDaysInMonth*(month: Month, year: int): int
proc getDayOfYear*(monthday: MonthdayRange, month: Month, year: int): YeardayRange
proc getDayOfWeek*(monthday: MonthdayRange, month: Month, year: int): WeekDay
proc getDaysInYear*(year: int): int
proc `==`*(a, b: IsoYear): bool
proc `$`*(p: IsoYear): string
proc getWeeksInIsoYear*(y: IsoYear): IsoWeekRange
proc getIsoWeekAndYear*(dt: DateTime): tuple[isoweek: IsoWeekRange, isoyear: IsoYear]
const DurationZero* = Duration()
proc initDuration*(nanoseconds, microseconds, milliseconds, seconds, minutes, hours, days, weeks: int64 = 0): Duration
proc inWeeks*(dur: Duration): int64
proc inDays*(dur: Duration): int64
proc inHours*(dur: Duration): int64
proc inMinutes*(dur: Duration): int64
proc inSeconds*(dur: Duration): int64
proc inMilliseconds*(dur: Duration): int64
proc inMicroseconds*(dur: Duration): int64
proc inNanoseconds*(dur: Duration): int64
proc toParts*(dur: Duration): DurationParts
proc `$`*(dur: Duration): string
proc `+`*(a, b: Duration): Duration
proc `-`*(a, b: Duration): Duration
proc `-`*(a: Duration): Duration
proc `<`*(a, b: Duration): bool
proc `<=`*(a, b: Duration): bool
proc `==`*(a, b: Duration): bool
proc `*`*(a: int64, b: Duration): Duration
proc `*`*(a: Duration, b: int64): Duration
proc `+=`*(d1: var Duration, d2: Duration)
proc `-=`*(dt: var Duration, ti: Duration)
proc `*=`*(a: var Duration, b: int)
proc `div`*(a: Duration, b: int64): Duration
proc high*(typ: typedesc[Duration]): Duration
proc low*(typ: typedesc[Duration]): Duration
proc abs*(a: Duration): Duration
proc initTime*(unix: int64, nanosecond: NanosecondRange): Time
proc nanosecond*(time: Time): NanosecondRange
proc fromUnix*(unix: int64): Time
proc toUnix*(t: Time): int64
export fromUnixFloat
export toUnixFloat
proc fromWinTime*(win: int64): Time
proc toWinTime*(t: Time): int64
proc getTime*(): Time
proc `-`*(a, b: Time): Duration
proc `+`*(a: Time, b: Duration): Time
proc `-`*(a: Time, b: Duration): Time
proc `<`*(a, b: Time): bool
proc `<=`*(a, b: Time): bool
proc `==`*(a, b: Time): bool
proc `+=`*(t: var Time, b: Duration)
proc `-=`*(t: var Time, b: Duration)
proc high*(typ: typedesc[Time]): Time
proc low*(typ: typedesc[Time]): Time
proc nanosecond*(dt: DateTime): NanosecondRange
proc second*(dt: DateTime): SecondRange
proc minute*(dt: DateTime): MinuteRange
proc hour*(dt: DateTime): HourRange
proc monthday*(dt: DateTime): MonthdayRange
proc month*(dt: DateTime): Month
proc year*(dt: DateTime): int
proc weekday*(dt: DateTime): WeekDay
proc yearday*(dt: DateTime): YeardayRange
proc isDst*(dt: DateTime): bool
proc timezone*(dt: DateTime): Timezone
proc utcOffset*(dt: DateTime): int
export isInitialized
proc isLeapDay*(dt: DateTime): bool
proc toTime*(dt: DateTime): Time
proc newTimezone*(name: string, zonedTimeFromTimeImpl: proc(time: Time): ZonedTime, zonedTimeFromAdjTimeImpl: proc(adjTime: Time): ZonedTime): owned Timezone
proc name*(zone: Timezone): string
proc zonedTimeFromTime*(zone: Timezone, time: Time): ZonedTime
proc zonedTimeFromAdjTime*(zone: Timezone, adjTime: Time): ZonedTime
proc `$`*(zone: Timezone): string
proc `==`*(zone1, zone2: Timezone): bool
proc inZone*(time: Time, zone: Timezone): DateTime
proc inZone*(dt: DateTime, zone: Timezone): DateTime
proc utc*(): Timezone
proc local*(): Timezone
proc utc*(dt: DateTime): DateTime
proc local*(dt: DateTime): DateTime
proc utc*(t: Time): DateTime
proc local*(t: Time): DateTime
proc now*(): DateTime
proc dateTime*(year: int, month: Month, monthday: MonthdayRange, hour: HourRange = 0, minute: MinuteRange = 0, second: SecondRange = 0, nanosecond: NanosecondRange = 0, zone: Timezone = local()): DateTime
proc initDateTime*(monthday: MonthdayRange, month: Month, year: int, hour: HourRange, minute: MinuteRange, second: SecondRange, nanosecond: NanosecondRange, zone: Timezone = local()): DateTime
proc initDateTime*(monthday: MonthdayRange, month: Month, year: int, hour: HourRange, minute: MinuteRange, second: SecondRange, zone: Timezone = local()): DateTime
proc `+`*(dt: DateTime, dur: Duration): DateTime
proc `-`*(dt: DateTime, dur: Duration): DateTime
proc `-`*(dt1, dt2: DateTime): Duration
proc `<`*(a, b: DateTime): bool
proc `<=`*(a, b: DateTime): bool
proc `==`*(a, b: DateTime): bool
proc `+=`*(a: var DateTime, b: Duration)
proc `-=`*(a: var DateTime, b: Duration)
proc getDateStr*(dt = now()): string
proc getClockStr*(dt = now()): string
proc initDateTime*(weekday: WeekDay, isoweek: IsoWeekRange, isoyear: IsoYear, hour: HourRange, minute: MinuteRange, second: SecondRange, nanosecond: NanosecondRange, zone: Timezone = local()): DateTime
proc initDateTime*(weekday: WeekDay, isoweek: IsoWeekRange, isoyear: IsoYear, hour: HourRange, minute: MinuteRange, second: SecondRange, zone: Timezone = local()): DateTime
type DateTimeLocale* = object
    MMM*: array[mJan..mDec, string]
    MMMM*: array[mJan..mDec, string]
    ddd*: array[dMon..dSun, string]
    dddd*: array[dMon..dSun, string]
type TimeFormat* = object
type TimeParseError* = object of ValueError
type TimeFormatParseError* = object of ValueError
const DefaultLocale*: auto
proc `$`*(f: TimeFormat): string
proc initTimeFormat*(format: string): TimeFormat
proc format*(dt: DateTime, f: TimeFormat, loc: DateTimeLocale = DefaultLocale): string
proc format*(dt: DateTime, f: string, loc: DateTimeLocale = DefaultLocale): string
proc format*(dt: DateTime, f: static[string]): string
proc formatValue*(result: var string; value: DateTime | Time, specifier: string)
proc format*(time: Time, f: string, zone: Timezone = local()): string
proc format*(time: Time, f: static[string], zone: Timezone = local()): string
proc parse*(input: string, f: TimeFormat, zone: Timezone = local(), loc: DateTimeLocale = DefaultLocale): DateTime
proc parse*(input, f: string, tz: Timezone = local(), loc: DateTimeLocale = DefaultLocale): DateTime
proc parse*(input: string, f: static[string], zone: Timezone = local(), loc: DateTimeLocale = DefaultLocale): DateTime
proc parseTime*(input, f: string, zone: Timezone): Time
proc parseTime*(input: string, f: static[string], zone: Timezone): Time
proc `$`*(dt: DateTime): string
proc `$`*(time: Time): string
proc initTimeInterval*(nanoseconds = 0, microseconds = 0, milliseconds = 0, seconds = 0, minutes = 0, hours = 0, days = 0, weeks = 0, months = 0, years = 0): TimeInterval
proc `+`*(ti1, ti2: TimeInterval): TimeInterval
proc `-`*(ti: TimeInterval): TimeInterval
proc `-`*(ti1, ti2: TimeInterval): TimeInterval
proc `+=`*(a: var TimeInterval, b: TimeInterval)
proc `-=`*(a: var TimeInterval, b: TimeInterval)
proc between*(startDt, endDt: DateTime): TimeInterval
proc toParts*(ti: TimeInterval): TimeIntervalParts
proc `$`*(ti: TimeInterval): string
proc nanoseconds*(nanos: int): TimeInterval
proc microseconds*(micros: int): TimeInterval
proc milliseconds*(ms: int): TimeInterval
proc seconds*(s: int): TimeInterval
proc minutes*(m: int): TimeInterval
proc hours*(h: int): TimeInterval
proc days*(d: int): TimeInterval
proc weeks*(w: int): TimeInterval
proc months*(m: int): TimeInterval
proc years*(y: int): TimeInterval
proc `+`*(dt: DateTime, interval: TimeInterval): DateTime
proc `-`*(dt: DateTime, interval: TimeInterval): DateTime
proc `+`*(time: Time, interval: TimeInterval): Time
proc `-`*(time: Time, interval: TimeInterval): Time
proc `+=`*(a: var DateTime, b: TimeInterval)
proc `-=`*(a: var DateTime, b: TimeInterval)
proc `+=`*(t: var Time, b: TimeInterval)
proc `-=`*(t: var Time, b: TimeInterval)
proc epochTime*(): float
proc cpuTime*(): float
proc `nanosecond=`*(dt: var DateTime, value: NanosecondRange)
proc `second=`*(dt: var DateTime, value: SecondRange)
proc `minute=`*(dt: var DateTime, value: MinuteRange)
proc `hour=`*(dt: var DateTime, value: HourRange)
proc `monthdayZero=`*(dt: var DateTime, value: int)
proc `monthZero=`*(dt: var DateTime, value: int)
proc `year=`*(dt: var DateTime, value: int)
proc `weekday=`*(dt: var DateTime, value: WeekDay)
proc `yearday=`*(dt: var DateTime, value: YeardayRange)
proc `isDst=`*(dt: var DateTime, value: bool)
proc `timezone=`*(dt: var DateTime, value: Timezone)
proc `utcOffset=`*(dt: var DateTime, value: int)
#module $std/typedthreads.nim
import std/private/threadtypes
export Thread
proc running*[TArg](t: Thread[TArg]): bool
proc handle*[TArg](t: Thread[TArg]): SysThread
proc joinThread*[TArg](t: Thread[TArg])
proc joinThreads*[TArg](t: varargs[Thread[TArg]])
proc destroyThread*[TArg](t: var Thread[TArg])
proc createThread*[TArg](t: var Thread[TArg], tp: proc(arg: TArg), param: TArg)
proc pinToCpu*[Arg](t: var Thread[Arg]; cpu: Natural)
proc createThread*(t: var Thread[void], tp: proc())
proc getThreadId*(): int
#module $std/typeinfo.nim
const nimrtl*: auto
type PNimType* = ptr TNimType
type AnyKind* = enum
    akNone, akBool, akChar, akEnum, akArray, akObject, akTuple, akSet, akRange, akPtr, akRef, akSequence, akProc, akPointer, akString, akCString, akInt, akInt8, akInt16, akInt32, akInt64, akFloat, akFloat32, akFloat64, akFloat128, akUInt, akUInt8, akUInt16, akUInt32, akUInt64
type Any* = object
proc toAny*[T](x: var T): Any
proc kind*(x: Any): AnyKind
proc size*(x: Any): int
proc baseTypeKind*(x: Any): AnyKind
proc baseTypeSize*(x: Any): int
proc invokeNew*(x: Any)
proc invokeNewSeq*(x: Any, len: int)
proc extendSeq*(x: Any)
proc setObjectRuntimeType*(x: Any)
proc `[]`*(x: Any, i: int): Any
proc `[]=`*(x: Any, i: int, y: Any)
proc len*(x: Any): int
proc base*(x: Any): Any
proc isNil*(x: Any): bool
proc getPointer*(x: Any): pointer
proc setPointer*(x: Any, y: pointer)
iterator fields*(x: Any): tuple[name: string, any: Any]
proc `[]=`*(x: Any, fieldName: string, value: Any)
proc `[]`*(x: Any, fieldName: string): Any
proc `[]`*(x: Any): Any
proc `[]=`*(x, y: Any)
proc getInt*(x: Any): int
proc getInt8*(x: Any): int8
proc getInt16*(x: Any): int16
proc getInt32*(x: Any): int32
proc getInt64*(x: Any): int64
proc getBiggestInt*(x: Any): BiggestInt
proc setBiggestInt*(x: Any, y: BiggestInt)
proc getUInt*(x: Any): uint
proc getUInt8*(x: Any): uint8
proc getUInt16*(x: Any): uint16
proc getUInt32*(x: Any): uint32
proc getUInt64*(x: Any): uint64
proc getBiggestUint*(x: Any): uint64
proc setBiggestUint*(x: Any; y: uint64)
proc getChar*(x: Any): char
proc getBool*(x: Any): bool
proc skipRange*(x: Any): Any
proc getEnumOrdinal*(x: Any, name: string): int
proc getEnumField*(x: Any, ordinalValue: int): string
proc getEnumField*(x: Any): string
proc getFloat*(x: Any): float
proc getFloat32*(x: Any): float32
proc getFloat64*(x: Any): float64
proc getBiggestFloat*(x: Any): BiggestFloat
proc setBiggestFloat*(x: Any, y: BiggestFloat)
proc getString*(x: Any): string
proc setString*(x: Any, y: string)
proc getCString*(x: Any): cstring
proc assign*(x, y: Any)
iterator elements*(x: Any): int
proc inclSetElement*(x: Any, elem: int)
type PNimType = ptr TNimType
type TNimType = object
    head*: pointer
    size*: int
    align*: int
    base*: ptr TNimType
    finalizer*: pointer
    marker*: proc(p: pointer, op: int)
    typeInfoV2*: pointer
#module $std/typetraits.nim
export system.`$`
type HoleyEnum* = (not Ordinal) and enum
type OrdinalEnum* = Ordinal and enum
proc name*(t: typedesc): string
proc arity*(t: typedesc): int
proc genericHead*(t: typedesc): typedesc
proc stripGenericParams*(t: typedesc): typedesc
proc supportsCopyMem*(t: typedesc): bool
proc canFormCycles*(t: typedesc): bool
proc hasDefaultValue*(t: typedesc): bool
proc isNamedTuple*(T: typedesc): bool
template pointerBase*[T](_: typedesc[ptr T | ref T]): typedesc
proc rangeBase*(T: typedesc[range]): typedesc
template rangeBase*[T: range](a: T): untyped
proc distinctBase*(T: typedesc, recursive: static bool = true): typedesc
template distinctBase*[T](a: T, recursive: static bool = true): untyped
proc tupleLen*(T: typedesc[tuple]): int
template tupleLen*(t: tuple): int
template get*(T: typedesc[tuple], i: static int): untyped
type StaticParam*[value: static type] = object
template elementType*(a: untyped): typedesc
macro enumLen*(T: typedesc[enum]): int
template genericParams*(T: typedesc): untyped
proc hasClosure*(fn: NimNode): bool
template toUnsigned*(T: typedesc[SomeInteger and not range]): untyped
template toSigned*(T: typedesc[SomeInteger and not range]): untyped
#module $std/unicode.nim
const nimrtl*: auto
type Rune* = distinct RuneImpl
proc runeLen*(s: openArray[char]): int
proc runeLenAt*(s: openArray[char], i: Natural): int
template fastRuneAt*(s: openArray[char] or string, i: int, result: untyped, doInc = true)
proc runeAt*(s: openArray[char], i: Natural): Rune
proc validateUtf8*(s: openArray[char]): int
template fastToUTF8Copy*(c: Rune, s: var string, pos: int, doInc = true)
proc toUTF8*(c: Rune): string
proc add*(s: var string; c: Rune)
proc `$`*(rune: Rune): string
proc `$`*(runes: seq[Rune]): string
proc runeOffset*(s: openArray[char], pos: Natural, start: Natural = 0): int
proc runeReverseOffset*(s: openArray[char], rev: Positive): (int, int)
proc runeAtPos*(s: openArray[char], pos: int): Rune
proc runeStrAtPos*(s: openArray[char], pos: Natural): string
proc runeSubStr*(s: openArray[char], pos: int, len: int = int.high): string
proc `<=%`*(a, b: Rune): bool
proc `<%`*(a, b: Rune): bool
proc `==`*(a, b: Rune): bool
proc toLower*(c: Rune): Rune
proc toUpper*(c: Rune): Rune
proc toTitle*(c: Rune): Rune
proc isLower*(c: Rune): bool
proc isUpper*(c: Rune): bool
proc isAlpha*(c: Rune): bool
proc isTitle*(c: Rune): bool
proc isWhiteSpace*(c: Rune): bool
proc isCombining*(c: Rune): bool
proc isAlpha*(s: openArray[char]): bool
proc isSpace*(s: openArray[char]): bool
proc toUpper*(s: openArray[char]): string
proc toLower*(s: openArray[char]): string
proc swapCase*(s: openArray[char]): string
proc capitalize*(s: openArray[char]): string
proc translate*(s: openArray[char], replacements: proc(key: string): string): string
proc title*(s: openArray[char]): string
iterator runes*(s: openArray[char]): Rune
iterator utf8*(s: openArray[char]): string
proc toRunes*(s: openArray[char]): seq[Rune]
proc cmpRunesIgnoreCase*(a, b: openArray[char]): int
proc reversed*(s: openArray[char]): string
proc graphemeLen*(s: openArray[char]; i: Natural): Natural
proc lastRune*(s: openArray[char]; last: int): (Rune, int)
proc size*(r: Rune): int
iterator split*(s: openArray[char], seps: openArray[Rune] = unicodeSpaces, maxsplit: int = -1): string
iterator splitWhitespace*(s: openArray[char]): string
proc splitWhitespace*(s: openArray[char]): seq[string]
iterator split*(s: openArray[char], sep: Rune, maxsplit: int = -1): string
proc split*(s: openArray[char], seps: openArray[Rune] = unicodeSpaces, maxsplit: int = -1): seq[string]
proc split*(s: openArray[char], sep: Rune, maxsplit: int = -1): seq[string]
proc strip*(s: openArray[char], leading = true, trailing = true, runes: openArray[Rune] = unicodeSpaces): string
proc repeat*(c: Rune, count: Natural): string
proc align*(s: openArray[char], count: Natural, padding = ' '.Rune): string
proc alignLeft*(s: openArray[char], count: Natural, padding = ' '.Rune): string
proc runeLen*(s: string): int
proc runeLenAt*(s: string, i: Natural): int
proc runeAt*(s: string, i: Natural): Rune
proc validateUtf8*(s: string): int
proc runeOffset*(s: string, pos: Natural, start: Natural = 0): int
proc runeReverseOffset*(s: string, rev: Positive): (int, int)
proc runeAtPos*(s: string, pos: int): Rune
proc runeStrAtPos*(s: string, pos: Natural): string
proc runeSubStr*(s: string, pos: int, len: int = int.high): string
proc isAlpha*(s: string): bool
proc isSpace*(s: string): bool
proc toUpper*(s: string): string
proc toLower*(s: string): string
proc swapCase*(s: string): string
proc capitalize*(s: string): string
proc translate*(s: string, replacements: proc(key: string): string): string
proc title*(s: string): string
iterator runes*(s: string): Rune
iterator utf8*(s: string): string
proc toRunes*(s: string): seq[Rune]
proc cmpRunesIgnoreCase*(a, b: string): int
proc reversed*(s: string): string
proc graphemeLen*(s: string; i: Natural): Natural
proc lastRune*(s: string; last: int): (Rune, int)
iterator split*(s: string, seps: openArray[Rune] = unicodeSpaces, maxsplit: int = -1): string
iterator splitWhitespace*(s: string): string
proc splitWhitespace*(s: string): seq[string]
iterator split*(s: string, sep: Rune, maxsplit: int = -1): string
proc split*(s: string, seps: openArray[Rune] = unicodeSpaces, maxsplit: int = -1): seq[string]
proc split*(s: string, sep: Rune, maxsplit: int = -1): seq[string]
proc strip*(s: string, leading = true, trailing = true, runes: openArray[Rune] = unicodeSpaces): string
proc align*(s: string, count: Natural, padding = ' '.Rune): string
proc alignLeft*(s: string, count: Natural, padding = ' '.Rune): string
type RuneImpl = int32
#module $std/unittest.nim
import std/streams
type TestStatus* = enum
    OK, FAILED, SKIPPED
type OutputLevel* = enum
    PRINT_ALL, PRINT_FAILURES, PRINT_NONE
type TestResult* = object
    suiteName*: string
    testName*: string
    status*: TestStatus
type OutputFormatter* = ref object of RootObj
type ConsoleOutputFormatter* = ref object of OutputFormatter
type JUnitOutputFormatter* = ref object of OutputFormatter
var abortOnError*: bool
method suiteStarted*(formatter: OutputFormatter, suiteName: string)
method testStarted*(formatter: OutputFormatter, testName: string)
method failureOccurred*(formatter: OutputFormatter, checkpoints: seq[string], stackTrace: string)
method testEnded*(formatter: OutputFormatter, testResult: TestResult)
method suiteEnded*(formatter: OutputFormatter)
proc addOutputFormatter*(formatter: OutputFormatter)
proc delOutputFormatter*(formatter: OutputFormatter)
proc resetOutputFormatters*
proc newConsoleOutputFormatter*(outputLevel: OutputLevel = outputLevelDefault, colorOutput = true): ConsoleOutputFormatter
proc defaultConsoleFormatter*(): ConsoleOutputFormatter
method suiteStarted*(formatter: ConsoleOutputFormatter, suiteName: string)
method testStarted*(formatter: ConsoleOutputFormatter, testName: string)
method failureOccurred*(formatter: ConsoleOutputFormatter, checkpoints: seq[string], stackTrace: string)
method testEnded*(formatter: ConsoleOutputFormatter, testResult: TestResult)
method suiteEnded*(formatter: ConsoleOutputFormatter)
proc newJUnitOutputFormatter*(stream: Stream): JUnitOutputFormatter
proc close*(formatter: JUnitOutputFormatter)
method suiteStarted*(formatter: JUnitOutputFormatter, suiteName: string)
method testStarted*(formatter: JUnitOutputFormatter, testName: string)
method failureOccurred*(formatter: JUnitOutputFormatter, checkpoints: seq[string], stackTrace: string)
method testEnded*(formatter: JUnitOutputFormatter, testResult: TestResult)
method suiteEnded*(formatter: JUnitOutputFormatter)
template suite*(name, body)
template test*(name, body) =
  var stackTrace {.inject.}: auto
  var testStatusIMPL {.inject.}: auto
proc checkpoint*(msg: string)
template fail*
template skip*
macro check*(conditions: untyped): untyped
template require*(conditions: untyped)
macro expect*(exceptions: varargs[typed], body: untyped): untyped
proc disableParamFiltering*
#module $std/uri.nim
type Url* = distinct string
type Uri* = object
    scheme*, username*, password*: string
    hostname*, port*, path*, query*, anchor*: string
    opaque*: bool
    isIpv6*: bool
type UriParseError* = object of ValueError
proc uriParseError*(msg: string)
func encodeUrl*(s: string, usePlus = true): string
func decodeUrl*(s: string, decodePlus = true): string
func encodeQuery*(query: openArray[(string, string)], usePlus = true, omitEq = true, sep = '&'): string
iterator decodeQuery*(data: string, sep = '&'): tuple[key, value: string]
func initUri*(isIpv6 = false): Uri
func parseUri*(uri: string, result: var Uri)
func parseUri*(uri: string): Uri
func combine*(base: Uri, reference: Uri): Uri
func combine*(uris: varargs[Uri]): Uri
func isAbsolute*(uri: Uri): bool
func `/`*(x: Uri, path: string): Uri
func `?`*(u: Uri, query: openArray[(string, string)]): Uri
func `$`*(u: Uri): string
proc getDataUri*(data, mime: string, encoding = "utf-8"): string
#module $std/varints.nim
const maxVarIntLen* = 9
proc readVu64*(z: openArray[byte]; pResult: var uint64): int
proc writeVu64*(z: var openArray[byte], x: uint64): int
proc encodeZigzag*(x: int64): uint64
proc decodeZigzag*(x: uint64): int64
#module $std/vmutils.nim
proc vmTrace*(on: bool)
#module $std/volatile.nim
proc volatileLoad*[T](src: ptr T): T
proc volatileStore*[T](dest: ptr T, val: T)
#module $std/widestrs.nim
type Utf16Char* = distinct uint16
type WideCString* = ptr UncheckedArray[Utf16Char]
type WideCStringObj* = object
template `[]`*(a: WideCStringObj; idx: int): Utf16Char
template `[]=`*(a: WideCStringObj; idx: int; val: Utf16Char)
converter toWideCString*(x: WideCStringObj): WideCString
proc len*(w: WideCString): int
proc newWideCString*(size: int): WideCStringObj
proc newWideCString*(source: cstring, L: int): WideCStringObj
proc newWideCString*(s: cstring): WideCStringObj
proc newWideCString*(s: string): WideCStringObj
proc `$`*(w: openArray[Utf16Char]; replacement: int = 0xFFFD): string
proc `$`*(w: WideCString; estimate: int; replacement: int = 0xFFFD): string
proc `$`*(s: WideCString): string
proc `$`*(s: WideCStringObj, estimate: int, replacement: int = 0xFFFD): string
proc `$`*(s: WideCStringObj): string
proc len*(w: WideCStringObj): int
#module $std/with.nim
macro with*(arg: typed; calls: varargs[untyped]): untyped
#module $std/wordwrap.nim
proc wrapWords*(s: string, maxLineWidth = 80, splitLongWords = true, seps: set[char] = Whitespace, newLine = "\n"): string
#module $std/wrapnils.nim
macro `?.`*(a: typed): auto
from std / options import Option, isSome, get, option, unsafeGet, UnpackDefect
macro `??.`*(a: typed): Option
template fakeDot*(a: Option, b): untyped
func `[]`*[T, I](a: Option[T], i: I): auto
func `[]`*[U](a: Option[U]): auto
#module $std/xmlparser.nim
import std/streams
import std/parsexml
import std/xmltree
const xmlMaxDepth* = 256
type XmlError* = object of ValueError
    errors*: seq[string]
proc parseXml*(s: Stream, filename: string, errors: var seq[string], options: set[XmlParseOption] = { reportComments }): XmlNode
proc parseXml*(s: Stream, options: set[XmlParseOption] = { reportComments }): XmlNode
proc parseXml*(str: string, options: set[XmlParseOption] = { reportComments }): XmlNode
proc loadXml*(path: string, errors: var seq[string], options: set[XmlParseOption] = { reportComments }): XmlNode
proc loadXml*(path: string, options: set[XmlParseOption] = { reportComments }): XmlNode
#module $std/xmltree.nim
import std/strtabs
type XmlNode* = ref XmlNodeObj
type XmlNodeKind* = enum
    xnText, xnVerbatimText, xnElement, xnCData, xnEntity, xnComment
type XmlAttributes* = StringTableRef
const xmlHeader* = "<?xml version=\"1.0\" encoding=\"UTF-8\" ?>\n"
proc newElement*(tag: sink string): XmlNode
proc newText*(text: sink string): XmlNode
proc newVerbatimText*(text: sink string): XmlNode
proc newComment*(comment: sink string): XmlNode
proc newCData*(cdata: sink string): XmlNode
proc newEntity*(entity: string): XmlNode
proc newXmlTree*(tag: sink string, children: openArray[XmlNode], attributes: XmlAttributes = nil): XmlNode
proc text*(n: XmlNode): lent string
proc `text=`*(n: XmlNode, text: sink string)
proc tag*(n: XmlNode): lent string
proc `tag=`*(n: XmlNode, tag: sink string)
proc rawText*(n: XmlNode): string
proc rawTag*(n: XmlNode): string
proc innerText*(n: XmlNode): string
proc add*(father, son: XmlNode)
proc add*(father: XmlNode, sons: openArray[XmlNode])
proc insert*(father, son: XmlNode, index: int)
proc insert*(father: XmlNode, sons: openArray[XmlNode], index: int)
proc delete*(n: XmlNode, i: Natural)
proc delete*(n: XmlNode, slice: Slice[int])
proc replace*(n: XmlNode, i: Natural, replacement: openArray[XmlNode])
proc replace*(n: XmlNode, slice: Slice[int], replacement: openArray[XmlNode])
proc len*(n: XmlNode): int
proc kind*(n: XmlNode): XmlNodeKind
proc `[]`*(n: XmlNode, i: int): XmlNode
proc `[]`*(n: var XmlNode, i: int): var XmlNode
proc clear*(n: var XmlNode)
iterator items*(n: XmlNode): XmlNode
iterator mitems*(n: var XmlNode): var XmlNode
proc toXmlAttributes*(keyValuePairs: varargs[tuple[key, val: string]]): XmlAttributes
proc attrs*(n: XmlNode): XmlAttributes
proc `attrs=`*(n: XmlNode, attr: XmlAttributes)
proc attrsLen*(n: XmlNode): int
proc attr*(n: XmlNode, name: string): string
proc clientData*(n: XmlNode): int
proc `clientData=`*(n: XmlNode, data: int)
proc addEscaped*(result: var string, s: string)
proc escape*(s: string): string
proc add*(result: var string, n: XmlNode, indent = 0, indWidth = 2, addNewLines = true)
proc `$`*(n: XmlNode): string
proc child*(n: XmlNode, name: string): XmlNode
proc findAll*(n: XmlNode, tag: string, result: var seq[XmlNode], caseInsensitive = false)
proc findAll*(n: XmlNode, tag: string, caseInsensitive = false): seq[XmlNode]
macro `<>`*(x: untyped): untyped
type XmlNodeObj = object
