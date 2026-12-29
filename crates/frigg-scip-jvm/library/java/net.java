package java.net;

import java.io.*;

class URI implements Comparable<URI>, Serializable {
    URI(String text) {}
    URI(String scheme, String host, String path, String fragment) {}
    URI(String a, String b, String c) {}
    URI(String a, String b, String c, String d, String e) {}
    URI(String a, String b, String c, int d, String e, String f, String g) {}
    static URI create(String text);
    URI resolve(URI other);
    URI resolve(String other);
    URI relativize(URI other);
    URI normalize();
    URL toURL();
    String getScheme();
    String getAuthority();
    String getUserInfo();
    String getHost();
    int getPort();
    String getPath();
    String getRawPath();
    String getQuery();
    String getRawQuery();
    String getFragment();
    boolean isAbsolute();
    boolean isOpaque();
    String toASCIIString();
    int compareTo(URI other);
}
class URL implements Serializable {
    URL(String text) {}
    URL(URL around, String text) {}
    URL(String protocol, String host, String file) {}
    URL(String protocol, String host, int port, String file) {}
    URL(String a, String b, int c, String d, URLStreamHandler e) {}
    URL(URL a, String b, URLStreamHandler c) {}
    String getProtocol();
    String getHost();
    int getPort();
    int getDefaultPort();
    String getPath();
    String getFile();
    String getQuery();
    String getRef();
    String getAuthority();
    String getUserInfo();
    String toExternalForm();
    URI toURI();
    InputStream openStream();
    URLConnection openConnection();
    URLConnection openConnection(Proxy proxy);
}
abstract class URLConnection { void connect(); URL getURL(); InputStream getInputStream(); OutputStream getOutputStream(); String getContentType(); int getContentLength(); String getHeaderField(String name); String getHeaderField(int a); void setRequestProperty(String name, String value); void setDoOutput(boolean value); void setUseCaches(boolean value); void setConnectTimeout(int millis); void setReadTimeout(int millis); long getLastModified(); }
abstract class HttpURLConnection extends URLConnection { static int HTTP_OK, HTTP_NOT_FOUND, HTTP_MOVED_PERM, HTTP_MOVED_TEMP, HTTP_NOT_MODIFIED, HTTP_UNAUTHORIZED; int getResponseCode(); String getResponseMessage(); void setRequestMethod(String method); void disconnect(); InputStream getErrorStream(); }
class URLEncoder { static String encode(String text, String charset); static String encode(String text, java.nio.charset.Charset charset); static String encode(String a); }
class URLDecoder { static String decode(String text, String charset); static String decode(String text, java.nio.charset.Charset charset); static String decode(String a); }
class URLClassLoader extends ClassLoader implements Closeable { URLClassLoader(URL[] urls) {} URLClassLoader(URL[] urls, ClassLoader parent) {} URLClassLoader(String a, URL[] b, ClassLoader c) {} URLClassLoader(String a, URL[] b, ClassLoader c, URLStreamHandlerFactory d) {} URLClassLoader(URL[] a, ClassLoader b, URLStreamHandlerFactory c) {} URL[] getURLs(); void close(); }
class InetAddress implements Serializable { static InetAddress getByName(String host); static InetAddress getLocalHost(); static InetAddress getLoopbackAddress(); static InetAddress[] getAllByName(String host); static InetAddress getByAddress(byte[] address); static InetAddress getByAddress(String host, byte[] address); String getHostName(); String getCanonicalHostName(); String getHostAddress(); byte[] getAddress(); boolean isLoopbackAddress(); boolean isAnyLocalAddress(); boolean isReachable(int millis); boolean isReachable(NetworkInterface a, int b, int c); }
class Inet4Address extends InetAddress {}
class Inet6Address extends InetAddress { int getScopeId(); }
abstract class SocketAddress implements Serializable {}
class InetSocketAddress extends SocketAddress { InetSocketAddress(int port) {} InetSocketAddress(String host, int port) {} InetSocketAddress(InetAddress address, int port) {} static InetSocketAddress createUnresolved(String host, int port); InetAddress getAddress(); String getHostName(); String getHostString(); int getPort(); boolean isUnresolved(); }
class Socket implements Closeable { Socket() {} Socket(Proxy proxy) {} Socket(String host, int port) {} Socket(InetAddress address, int port) {} Socket(InetAddress a, int b, InetAddress c, int d) {} Socket(InetAddress a, int b, boolean c) {} Socket(SocketImpl a) {} Socket(String a, int b, InetAddress c, int d) {} Socket(String a, int b, boolean c) {} void connect(SocketAddress address); void connect(SocketAddress address, int millis); void bind(SocketAddress address); InputStream getInputStream(); OutputStream getOutputStream(); InetAddress getInetAddress(); InetAddress getLocalAddress(); int getPort(); int getLocalPort(); SocketAddress getRemoteSocketAddress(); SocketAddress getLocalSocketAddress(); void setSoTimeout(int millis); int getSoTimeout(); void setTcpNoDelay(boolean value); void setKeepAlive(boolean value); void setReuseAddress(boolean value); void shutdownInput(); void shutdownOutput(); boolean isClosed(); boolean isConnected(); boolean isInputShutdown(); boolean isOutputShutdown(); void close(); }
class ServerSocket implements Closeable { ServerSocket() {} ServerSocket(int port) {} ServerSocket(int port, int backlog) {} ServerSocket(int port, int backlog, InetAddress address) {} ServerSocket(SocketImpl a) {} Socket accept(); void bind(SocketAddress address); void bind(SocketAddress address, int backlog); int getLocalPort(); InetAddress getInetAddress(); SocketAddress getLocalSocketAddress(); void setSoTimeout(int millis); void setReuseAddress(boolean value); boolean isClosed(); boolean isBound(); void close(); }
class Proxy { static Proxy NO_PROXY; enum Type { DIRECT, HTTP, SOCKS } Proxy(Type type, SocketAddress address) {} Type type(); SocketAddress address(); }
abstract class ProxySelector { ProxySelector() {} static ProxySelector getDefault(); static void setDefault(ProxySelector selector); java.util.List<Proxy> select(URI uri); void connectFailed(URI uri, SocketAddress address, IOException error); }
class MalformedURLException extends IOException { MalformedURLException() {} MalformedURLException(String message) {} }
class URISyntaxException extends Exception { URISyntaxException(String input, String reason) {} URISyntaxException(String a, String b, int c) {} }
class UnknownHostException extends IOException { UnknownHostException() {} UnknownHostException(String host) {} }
class SocketException extends IOException { SocketException() {} SocketException(String message) {} SocketException(String a, Throwable b) {} SocketException(Throwable a) {} }
class ConnectException extends SocketException { ConnectException() {} ConnectException(String message) {} }
class NoRouteToHostException extends SocketException {}
class BindException extends SocketException {}
class SocketTimeoutException extends InterruptedIOException { SocketTimeoutException() {} SocketTimeoutException(String message) {} }
class ProtocolException extends IOException { ProtocolException() {} ProtocolException(String message) {} }
class UnknownServiceException extends IOException { UnknownServiceException() {} UnknownServiceException(String message) {} }
class NetworkInterface { static NetworkInterface getByIndex(int a); static NetworkInterface getByInetAddress(InetAddress a); static NetworkInterface getByName(String a); String getDisplayName(); byte[] getHardwareAddress(); int getIndex(); java.util.Enumeration<InetAddress> getInetAddresses(); java.util.List<InterfaceAddress> getInterfaceAddresses(); int getMTU(); String getName(); static java.util.Enumeration<NetworkInterface> getNetworkInterfaces(); NetworkInterface getParent(); java.util.Enumeration<NetworkInterface> getSubInterfaces(); java.util.stream.Stream<InetAddress> inetAddresses(); boolean isLoopback(); boolean isPointToPoint(); boolean isUp(); boolean isVirtual(); static java.util.stream.Stream<NetworkInterface> networkInterfaces(); java.util.stream.Stream<NetworkInterface> subInterfaces(); boolean supportsMulticast(); }
class HttpCookie implements Cloneable { HttpCookie(String a, String b) {} Object clone(); static boolean domainMatches(String a, String b); String getComment(); String getCommentURL(); boolean getDiscard(); String getDomain(); long getMaxAge(); String getName(); String getPath(); String getPortlist(); boolean getSecure(); String getValue(); int getVersion(); boolean hasExpired(); boolean isHttpOnly(); static java.util.List<HttpCookie> parse(String a); void setComment(String a); void setCommentURL(String a); void setDiscard(boolean a); void setDomain(String a); void setHttpOnly(boolean a); void setMaxAge(long a); void setPath(String a); void setPortlist(String a); void setSecure(boolean a); void setValue(String a); void setVersion(int a); }
abstract class CookieHandler { CookieHandler() {} abstract java.util.Map<String, java.util.List<String>> get(URI a, java.util.Map<String, java.util.List<String>> b); static CookieHandler getDefault(); abstract void put(URI a, java.util.Map<String, java.util.List<String>> b); static void setDefault(CookieHandler a); }
class CookieManager extends CookieHandler { CookieManager() {} CookieManager(CookieStore a, CookiePolicy b) {} java.util.Map<String, java.util.List<String>> get(URI a, java.util.Map<String, java.util.List<String>> b); CookieStore getCookieStore(); void put(URI a, java.util.Map<String, java.util.List<String>> b); void setCookiePolicy(CookiePolicy a); }
interface CookieStore { void add(URI a, HttpCookie b); java.util.List<HttpCookie> get(URI a); java.util.List<HttpCookie> getCookies(); java.util.List<URI> getURIs(); boolean remove(URI a, HttpCookie b); boolean removeAll(); }
interface CookiePolicy { static CookiePolicy ACCEPT_ALL; static CookiePolicy ACCEPT_NONE; static CookiePolicy ACCEPT_ORIGINAL_SERVER; boolean shouldAccept(URI a, HttpCookie b); }
abstract class Authenticator { Authenticator() {} static Authenticator getDefault(); protected PasswordAuthentication getPasswordAuthentication(); protected String getRequestingHost(); protected int getRequestingPort(); protected String getRequestingPrompt(); protected String getRequestingProtocol(); protected String getRequestingScheme(); protected InetAddress getRequestingSite(); protected URL getRequestingURL(); protected Authenticator.RequestorType getRequestorType(); static PasswordAuthentication requestPasswordAuthentication(Authenticator a, String b, InetAddress c, int d, String e, String f, String g, URL h, Authenticator.RequestorType i); static PasswordAuthentication requestPasswordAuthentication(InetAddress a, int b, String c, String d, String e); static PasswordAuthentication requestPasswordAuthentication(String a, InetAddress b, int c, String d, String e, String f); static PasswordAuthentication requestPasswordAuthentication(String a, InetAddress b, int c, String d, String e, String f, URL g, Authenticator.RequestorType h); PasswordAuthentication requestPasswordAuthenticationInstance(String a, InetAddress b, int c, String d, String e, String f, URL g, Authenticator.RequestorType h); static void setDefault(Authenticator a); enum RequestorType { PROXY, SERVER; } }
class PasswordAuthentication { PasswordAuthentication(String a, char[] b) {} char[] getPassword(); String getUserName(); }
abstract class ResponseCache { ResponseCache() {} abstract CacheResponse get(URI a, String b, java.util.Map<String, java.util.List<String>> c); static ResponseCache getDefault(); abstract CacheRequest put(URI a, URLConnection b); static void setDefault(ResponseCache a); }
