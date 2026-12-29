package java.lang;

import java.io.File;
import java.io.IOException;
import java.io.InputStream;
import java.io.PrintStream;
import java.io.PrintWriter;
import java.io.Serializable;
import java.lang.annotation.Annotation;
import java.lang.reflect.AnnotatedElement;
import java.lang.reflect.Constructor;
import java.lang.reflect.Field;
import java.lang.reflect.GenericDeclaration;
import java.lang.reflect.Method;
import java.lang.reflect.RecordComponent;
import java.lang.reflect.Type;
import java.lang.reflect.TypeVariable;
import java.net.URL;
import java.nio.ByteBuffer;
import java.nio.charset.Charset;
import java.security.ProtectionDomain;
import java.time.Duration;
import java.util.*;
import java.util.concurrent.TimeUnit;
import java.util.function.*;
import java.util.stream.*;

class Object {
    Object() {}
    Class<?> getClass();
    int hashCode();
    boolean equals(Object other);
    Object clone();
    String toString();
    void notify();
    void notifyAll();
    void wait();
    void wait(long millis);
    void wait(long a, int b);
    void finalize();
}

interface CharSequence {
    int length();
    char charAt(int index);
    CharSequence subSequence(int start, int end);
    String toString();
    default boolean isEmpty() {}
    default IntStream chars() {}
    default IntStream codePoints() {}
    static int compare(CharSequence one, CharSequence other) {}
}

interface Comparable<T> { int compareTo(T other); }
interface Iterable<T> {
    Iterator<T> iterator();
    default void forEach(Consumer<? super T> action) {}
    default Spliterator<T> spliterator() {}
}
interface Runnable { void run(); }
interface AutoCloseable { void close(); }
interface Cloneable {}
interface Appendable {
    Appendable append(CharSequence text);
    Appendable append(CharSequence text, int start, int end);
    Appendable append(char value);
}
interface Readable { int read(java.nio.CharBuffer buffer); }

class String implements Serializable, Comparable<String>, CharSequence {
    static Comparator<String> CASE_INSENSITIVE_ORDER;
    String() {}
    String(String other) {}
    String(char[] chars) {}
    String(char[] chars, int start, int count) {}
    String(byte[] bytes) {}
    String(byte[] bytes, Charset charset) {}
    String(byte[] bytes, String charset) {}
    String(byte[] bytes, int start, int count) {}
    String(byte[] bytes, int start, int count, Charset charset) {}
    String(byte[] bytes, int start, int count, String charset) {}
    String(StringBuilder builder) {}
    String(StringBuffer builder) {}
    String(byte[] a, int b) {}
    String(byte[] a, int b, int c, int d) {}
    String(int[] a, int b, int c) {}
    int length();
    boolean isEmpty();
    boolean isBlank();
    char charAt(int index);
    int codePointAt(int index);
    int codePointCount(int start, int end);
    int offsetByCodePoints(int index, int count);
    void getChars(int start, int end, char[] to, int at);
    byte[] getBytes();
    byte[] getBytes(Charset charset);
    byte[] getBytes(String charset);
    void getBytes(int a, int b, byte[] c, int d);
    boolean contentEquals(CharSequence other);
    boolean contentEquals(StringBuffer a);
    boolean equalsIgnoreCase(String other);
    int compareTo(String other);
    int compareToIgnoreCase(String other);
    boolean regionMatches(int start, String other, int at, int count);
    boolean regionMatches(boolean ignoresCase, int start, String other, int at, int count);
    boolean startsWith(String prefix);
    boolean startsWith(String prefix, int start);
    boolean endsWith(String suffix);
    int indexOf(int value);
    int indexOf(int value, int start);
    int indexOf(String part);
    int indexOf(String part, int start);
    int indexOf(String a, int b, int c);
    int indexOf(int a, int b, int c);
    int lastIndexOf(int value);
    int lastIndexOf(int value, int start);
    int lastIndexOf(String part);
    int lastIndexOf(String part, int start);
    String substring(int start);
    String substring(int start, int end);
    CharSequence subSequence(int start, int end);
    String concat(String other);
    String replace(char one, char other);
    String replace(CharSequence one, CharSequence other);
    String replaceAll(String pattern, String by);
    String replaceFirst(String pattern, String by);
    boolean matches(String pattern);
    boolean contains(CharSequence part);
    String[] split(String pattern);
    String[] split(String pattern, int limit);
    static String join(CharSequence between, CharSequence... parts);
    static String join(CharSequence between, Iterable<? extends CharSequence> parts);
    String toLowerCase();
    String toLowerCase(Locale locale);
    String toUpperCase();
    String toUpperCase(Locale locale);
    String trim();
    String strip();
    String stripLeading();
    String stripTrailing();
    String stripIndent();
    String translateEscapes();
    String indent(int count);
    String repeat(int count);
    String intern();
    String formatted(Object... values);
    <R> R transform(Function<? super String, ? extends R> function);
    char[] toCharArray();
    Stream<String> lines();
    static String format(String format, Object... values);
    static String format(Locale locale, String format, Object... values);
    static String valueOf(Object value);
    static String valueOf(char[] value);
    static String valueOf(char[] value, int start, int count);
    static String valueOf(boolean value);
    static String valueOf(char value);
    static String valueOf(int value);
    static String valueOf(long value);
    static String valueOf(float value);
    static String valueOf(double value);
    static String copyValueOf(char[] value);
    static String copyValueOf(char[] a, int b, int c);
}

class StringBuilder implements Serializable, CharSequence, Comparable<StringBuilder>, Appendable {
    StringBuilder() {}
    StringBuilder(int capacity) {}
    StringBuilder(String text) {}
    StringBuilder(CharSequence text) {}
    StringBuilder append(Object value);
    StringBuilder append(String value);
    StringBuilder append(StringBuffer value);
    StringBuilder append(CharSequence value);
    StringBuilder append(CharSequence value, int start, int end);
    StringBuilder append(char[] value);
    StringBuilder append(char[] value, int start, int count);
    StringBuilder append(boolean value);
    StringBuilder append(char value);
    StringBuilder append(int value);
    StringBuilder append(long value);
    StringBuilder append(float value);
    StringBuilder append(double value);
    StringBuilder appendCodePoint(int value);
    StringBuilder delete(int start, int end);
    StringBuilder deleteCharAt(int index);
    StringBuilder replace(int start, int end, String by);
    StringBuilder insert(int at, Object value);
    StringBuilder insert(int at, String value);
    StringBuilder insert(int at, char value);
    StringBuilder insert(int at, int value);
    StringBuilder insert(int at, long value);
    StringBuilder insert(int a, CharSequence b);
    StringBuilder insert(int a, CharSequence b, int c, int d);
    StringBuilder insert(int a, boolean b);
    StringBuilder insert(int a, char[] b);
    StringBuilder insert(int a, char[] b, int c, int d);
    StringBuilder insert(int a, double b);
    StringBuilder insert(int a, float b);
    StringBuilder reverse();
    int compareTo(StringBuilder other);
    int length();
    int capacity();
    void ensureCapacity(int capacity);
    void setLength(int length);
    void setCharAt(int index, char value);
    char charAt(int index);
    int indexOf(String part);
    int indexOf(String part, int start);
    int lastIndexOf(String part);
    int lastIndexOf(String part, int start);
    CharSequence subSequence(int start, int end);
    String substring(int start);
    String substring(int start, int end);
}
class StringBuffer implements Serializable, CharSequence, Comparable<StringBuffer>, Appendable {
    StringBuffer() {}
    StringBuffer(int capacity) {}
    StringBuffer(String text) {}
    StringBuffer(CharSequence text) {}
    StringBuffer append(Object value);
    StringBuffer append(String value);
    StringBuffer append(CharSequence value);
    StringBuffer append(CharSequence value, int start, int end);
    StringBuffer append(char[] value);
    StringBuffer append(boolean value);
    StringBuffer append(char value);
    StringBuffer append(int value);
    StringBuffer append(long value);
    StringBuffer append(float value);
    StringBuffer append(double value);
    StringBuffer append(StringBuffer a);
    StringBuffer append(char[] a, int b, int c);
    StringBuffer delete(int start, int end);
    StringBuffer deleteCharAt(int index);
    StringBuffer replace(int start, int end, String by);
    StringBuffer insert(int at, Object value);
    StringBuffer insert(int at, String value);
    StringBuffer insert(int at, char value);
    StringBuffer insert(int at, int value);
    StringBuffer insert(int a, CharSequence b);
    StringBuffer insert(int a, CharSequence b, int c, int d);
    StringBuffer insert(int a, boolean b);
    StringBuffer insert(int a, char[] b);
    StringBuffer insert(int a, char[] b, int c, int d);
    StringBuffer insert(int a, double b);
    StringBuffer insert(int a, float b);
    StringBuffer insert(int a, long b);
    StringBuffer reverse();
    int compareTo(StringBuffer other);
    int length();
    void setLength(int length);
    char charAt(int index);
    int indexOf(String part);
    int indexOf(String a, int b);
    int lastIndexOf(String part);
    int lastIndexOf(String a, int b);
    CharSequence subSequence(int start, int end);
    String substring(int start);
    String substring(int start, int end);
}

class Class<T> implements Serializable, GenericDeclaration, Type, AnnotatedElement {
    static Class<?> forName(String name);
    static Class<?> forName(String name, boolean initializes, ClassLoader loader);
    static Class<?> forName(Module a, String b);
    T newInstance();
    boolean isInstance(Object value);
    boolean isAssignableFrom(Class<?> other);
    boolean isInterface();
    boolean isArray();
    boolean isPrimitive();
    boolean isAnnotation();
    boolean isEnum();
    boolean isRecord();
    boolean isSealed();
    boolean isHidden();
    boolean isSynthetic();
    boolean isAnonymousClass();
    boolean isLocalClass();
    boolean isMemberClass();
    String getName();
    String getSimpleName();
    String getTypeName();
    String getCanonicalName();
    String getPackageName();
    Package getPackage();
    ClassLoader getClassLoader();
    TypeVariable<Class<T>>[] getTypeParameters();
    Class<? super T> getSuperclass();
    Type getGenericSuperclass();
    Class<?>[] getInterfaces();
    Type[] getGenericInterfaces();
    Class<?> getComponentType();
    Class<?> componentType();
    Class<?> arrayType();
    int getModifiers();
    Class<?> getDeclaringClass();
    Class<?> getEnclosingClass();
    Method getEnclosingMethod();
    Constructor<?> getEnclosingConstructor();
    Class<?>[] getClasses();
    Class<?>[] getDeclaredClasses();
    Class<?>[] getPermittedSubclasses();
    Field[] getFields();
    Field[] getDeclaredFields();
    Field getField(String name);
    Field getDeclaredField(String name);
    Method[] getMethods();
    Method[] getDeclaredMethods();
    Method getMethod(String name, Class<?>... types);
    Method getDeclaredMethod(String name, Class<?>... types);
    Constructor<?>[] getConstructors();
    Constructor<?>[] getDeclaredConstructors();
    Constructor<T> getConstructor(Class<?>... types);
    Constructor<T> getDeclaredConstructor(Class<?>... types);
    RecordComponent[] getRecordComponents();
    InputStream getResourceAsStream(String name);
    URL getResource(String name);
    boolean desiredAssertionStatus();
    T[] getEnumConstants();
    T cast(Object value);
    <U> Class<? extends U> asSubclass(Class<U> other);
    <A extends Annotation> A getAnnotation(Class<A> type);
    <A extends Annotation> A[] getAnnotationsByType(Class<A> type);
    <A extends Annotation> A getDeclaredAnnotation(Class<A> type);
    boolean isAnnotationPresent(Class<? extends Annotation> type);
    Annotation[] getAnnotations();
    Annotation[] getDeclaredAnnotations();
    java.security.ProtectionDomain getProtectionDomain();
}
class Package implements AnnotatedElement {
    String getName();
    String getImplementationVersion();
    String getImplementationTitle();
    static Package getPackage(String name);
}
class ClassLoader {
    ClassLoader() {}
    ClassLoader(ClassLoader parent) {}
    ClassLoader(String a, ClassLoader b) {}
    Class<?> loadClass(String name);
    Class<?> loadClass(String a, boolean b);
    Class<?> findClass(String name);
    Class<?> findClass(String a, String b);
    Class<?> defineClass(String name, byte[] bytes, int start, int count);
    Class<?> defineClass(String a, ByteBuffer b, ProtectionDomain c);
    Class<?> defineClass(String a, byte[] b, int c, int d, ProtectionDomain e);
    Class<?> defineClass(byte[] a, int b, int c);
    URL getResource(String name);
    Enumeration<URL> getResources(String name);
    InputStream getResourceAsStream(String name);
    ClassLoader getParent();
    static ClassLoader getSystemClassLoader();
}

class Enum<E extends Enum<E>> implements Comparable<E>, Serializable {
    Enum(String name, int ordinal) {}
    String name();
    int ordinal();
    int compareTo(E other);
    Class<E> getDeclaringClass();
    static <T extends Enum<T>> T valueOf(Class<T> type, String name);
}
class Record {}

class Number implements Serializable {
    int intValue();
    long longValue();
    float floatValue();
    double doubleValue();
    byte byteValue();
    short shortValue();
}
class Integer extends Number implements Comparable<Integer> {
    static int MIN_VALUE, MAX_VALUE, SIZE, BYTES;
    static Class<Integer> TYPE;
    Integer(int value) {}
    Integer(String a) {}
    static String toString(int value);
    static String toString(int value, int radix);
    String toString();
    static String toHexString(int value);
    static String toBinaryString(int value);
    static String toOctalString(int value);
    static int parseInt(String text);
    static int parseInt(String text, int radix);
    static int parseInt(CharSequence a, int b, int c, int d);
    static int parseUnsignedInt(String text);
    static int parseUnsignedInt(CharSequence a, int b, int c, int d);
    static int parseUnsignedInt(String a, int b);
    static Integer valueOf(int value);
    static Integer valueOf(String text);
    static Integer valueOf(String text, int radix);
    static Integer decode(String text);
    static Integer getInteger(String name);
    static Integer getInteger(String a, Integer b);
    static Integer getInteger(String a, int b);
    static int hashCode(int value);
    int hashCode();
    static int compare(int one, int other);
    static int compareUnsigned(int one, int other);
    static int divideUnsigned(int one, int other);
    static int remainderUnsigned(int one, int other);
    static long toUnsignedLong(int value);
    static int sum(int one, int other);
    static int max(int one, int other);
    static int min(int one, int other);
    static int signum(int value);
    static int bitCount(int value);
    static int reverse(int value);
    static int reverseBytes(int value);
    static int rotateLeft(int value, int count);
    static int rotateRight(int value, int count);
    static int highestOneBit(int value);
    static int lowestOneBit(int value);
    static int numberOfLeadingZeros(int value);
    static int numberOfTrailingZeros(int value);
    int compareTo(Integer other);
}
class Long extends Number implements Comparable<Long> {
    static long MIN_VALUE, MAX_VALUE;
    static int SIZE, BYTES;
    static Class<Long> TYPE;
    Long(long value) {}
    Long(String a) {}
    static String toString(long value);
    static String toString(long value, int radix);
    String toString();
    static String toHexString(long value);
    static String toBinaryString(long value);
    static String toUnsignedString(long value);
    static String toUnsignedString(long a, int b);
    static long parseLong(String text);
    static long parseLong(String text, int radix);
    static long parseLong(CharSequence a, int b, int c, int d);
    static long parseUnsignedLong(String text);
    static long parseUnsignedLong(CharSequence a, int b, int c, int d);
    static long parseUnsignedLong(String a, int b);
    static Long valueOf(long value);
    static Long valueOf(String text);
    static Long valueOf(String a, int b);
    static int hashCode(long value);
    int hashCode();
    static int compare(long one, long other);
    static int compareUnsigned(long one, long other);
    static long sum(long one, long other);
    static long max(long one, long other);
    static long min(long one, long other);
    static int signum(long value);
    static int bitCount(long value);
    static long reverse(long value);
    static long reverseBytes(long value);
    static long rotateLeft(long value, int count);
    static long rotateRight(long value, int count);
    static int numberOfLeadingZeros(long value);
    static int numberOfTrailingZeros(long value);
    int compareTo(Long other);
}
class Short extends Number implements Comparable<Short> {
    static short MIN_VALUE, MAX_VALUE;
    static Class<Short> TYPE;
    static String toString(short value);
    String toString();
    static short parseShort(String text);
    static short parseShort(String a, int b);
    static Short valueOf(short value);
    static Short valueOf(String text);
    static Short valueOf(String a, int b);
    static int hashCode(short value);
    int hashCode();
    static int compare(short one, short other);
    static int toUnsignedInt(short value);
    int compareTo(Short other);
}
class Byte extends Number implements Comparable<Byte> {
    static byte MIN_VALUE, MAX_VALUE;
    static Class<Byte> TYPE;
    static String toString(byte value);
    String toString();
    static byte parseByte(String text);
    static byte parseByte(String a, int b);
    static Byte valueOf(byte value);
    static Byte valueOf(String text);
    static Byte valueOf(String a, int b);
    static int hashCode(byte value);
    int hashCode();
    static int compare(byte one, byte other);
    static int toUnsignedInt(byte value);
    int compareTo(Byte other);
}
class Float extends Number implements Comparable<Float> {
    static float MIN_VALUE, MAX_VALUE, NaN, POSITIVE_INFINITY, NEGATIVE_INFINITY;
    static Class<Float> TYPE;
    static String toString(float value);
    String toString();
    static float parseFloat(String text);
    static Float valueOf(float value);
    static Float valueOf(String text);
    static boolean isNaN(float value);
    static boolean isInfinite(float value);
    static boolean isFinite(float value);
    boolean isNaN();
    boolean isInfinite();
    static int hashCode(float value);
    int hashCode();
    static int compare(float one, float other);
    static int floatToIntBits(float value);
    static int floatToRawIntBits(float value);
    static float intBitsToFloat(int value);
    static float max(float one, float other);
    static float min(float one, float other);
    static float sum(float one, float other);
    int compareTo(Float other);
}
class Double extends Number implements Comparable<Double> {
    static double MIN_VALUE, MAX_VALUE, NaN, POSITIVE_INFINITY, NEGATIVE_INFINITY;
    static Class<Double> TYPE;
    static String toString(double value);
    String toString();
    static double parseDouble(String text);
    static Double valueOf(double value);
    static Double valueOf(String text);
    static boolean isNaN(double value);
    static boolean isInfinite(double value);
    static boolean isFinite(double value);
    boolean isNaN();
    boolean isInfinite();
    static int hashCode(double value);
    int hashCode();
    static int compare(double one, double other);
    static long doubleToLongBits(double value);
    static long doubleToRawLongBits(double value);
    static double longBitsToDouble(long value);
    static double max(double one, double other);
    static double min(double one, double other);
    static double sum(double one, double other);
    int compareTo(Double other);
}
class Boolean implements Serializable, Comparable<Boolean> {
    static Boolean TRUE, FALSE;
    static Class<Boolean> TYPE;
    boolean booleanValue();
    static String toString(boolean value);
    String toString();
    static boolean parseBoolean(String text);
    static Boolean valueOf(boolean value);
    static Boolean valueOf(String text);
    static boolean getBoolean(String name);
    static int hashCode(boolean value);
    int hashCode();
    static int compare(boolean one, boolean other);
    static boolean logicalAnd(boolean one, boolean other);
    static boolean logicalOr(boolean one, boolean other);
    static boolean logicalXor(boolean one, boolean other);
    int compareTo(Boolean other);
}
class Character implements Serializable, Comparable<Character> {
    static char MIN_VALUE, MAX_VALUE;
    static Class<Character> TYPE;
    char charValue();
    static String toString(char value);
    static String toString(int value);
    String toString();
    static Character valueOf(char value);
    static int hashCode(char value);
    int hashCode();
    static int compare(char one, char other);
    static char[] toChars(int value);
    static int toChars(int a, char[] b, int c);
    static int toCodePoint(char high, char low);
    static int charCount(int value);
    static int digit(char value, int radix);
    static int digit(int value, int radix);
    static char forDigit(int value, int radix);
    static int getNumericValue(char value);
    static int getNumericValue(int a);
    static int getType(char value);
    static int getType(int value);
    static boolean isLetter(char value);
    static boolean isLetter(int value);
    static boolean isDigit(char value);
    static boolean isDigit(int value);
    static boolean isLetterOrDigit(char value);
    static boolean isLetterOrDigit(int value);
    static boolean isAlphabetic(int value);
    static boolean isUpperCase(char value);
    static boolean isUpperCase(int value);
    static boolean isLowerCase(char value);
    static boolean isLowerCase(int value);
    static boolean isWhitespace(char value);
    static boolean isWhitespace(int value);
    static boolean isSpaceChar(char value);
    static boolean isSpaceChar(int a);
    static boolean isISOControl(char value);
    static boolean isISOControl(int a);
    static boolean isSurrogate(char value);
    static boolean isHighSurrogate(char value);
    static boolean isLowSurrogate(char value);
    static boolean isSurrogatePair(char high, char low);
    static boolean isValidCodePoint(int value);
    static boolean isJavaIdentifierStart(char value);
    static boolean isJavaIdentifierStart(int a);
    static boolean isJavaIdentifierPart(char value);
    static boolean isJavaIdentifierPart(int a);
    static char toUpperCase(char value);
    static int toUpperCase(int value);
    static char toLowerCase(char value);
    static int toLowerCase(int value);
    static char toTitleCase(char value);
    static int toTitleCase(int a);
    static int codePointAt(CharSequence text, int index);
    static int codePointAt(char[] text, int index);
    static int codePointAt(char[] a, int b, int c);
    int compareTo(Character other);
}
class Void { static Class<Void> TYPE; }

class Math {
    static double E, PI;
    static int abs(int value);
    static long abs(long value);
    static float abs(float value);
    static double abs(double value);
    static int max(int one, int other);
    static long max(long one, long other);
    static float max(float one, float other);
    static double max(double one, double other);
    static int min(int one, int other);
    static long min(long one, long other);
    static float min(float one, float other);
    static double min(double one, double other);
    static int round(float value);
    static long round(double value);
    static double pow(double one, double other);
    static double sqrt(double value);
    static double cbrt(double value);
    static double floor(double value);
    static double ceil(double value);
    static double rint(double value);
    static double random();
    static double sin(double value);
    static double cos(double value);
    static double tan(double value);
    static double atan(double value);
    static double atan2(double one, double other);
    static double exp(double value);
    static double log(double value);
    static double log10(double value);
    static double hypot(double one, double other);
    static double signum(double value);
    static float signum(float a);
    static double toRadians(double value);
    static double toDegrees(double value);
    static int addExact(int one, int other);
    static long addExact(long one, long other);
    static int subtractExact(int one, int other);
    static long subtractExact(long one, long other);
    static int multiplyExact(int one, int other);
    static long multiplyExact(long one, long other);
    static long multiplyExact(long a, int b);
    static int toIntExact(long value);
    static int floorDiv(int one, int other);
    static long floorDiv(long one, long other);
    static long floorDiv(long a, int b);
    static int floorMod(int one, int other);
    static long floorMod(long one, long other);
    static int floorMod(long a, int b);
    static int clamp(long value, int low, int high);
    static double clamp(double a, double b, double c);
    static float clamp(float a, float b, float c);
    static long clamp(long a, long b, long c);
    static double ulp(double value);
    static float ulp(float a);
}

class System {
    static PrintStream out, err;
    static InputStream in;
    static long currentTimeMillis();
    static long nanoTime();
    static void arraycopy(Object from, int start, Object to, int at, int count);
    static int identityHashCode(Object value);
    static String getProperty(String name);
    static String getProperty(String name, String otherwise);
    static String setProperty(String name, String value);
    static String clearProperty(String name);
    static Properties getProperties();
    static void setProperties(Properties properties);
    static String getenv(String name);
    static Map<String, String> getenv();
    static String lineSeparator();
    static void exit(int status);
    static void gc();
    static void setOut(PrintStream stream);
    static void setErr(PrintStream stream);
    static void setIn(InputStream stream);
    static void load(String name);
    static void loadLibrary(String name);
    static SecurityManager getSecurityManager();
}
class SecurityManager {}
class Runtime {
    static Runtime getRuntime();
    int availableProcessors();
    long freeMemory();
    long totalMemory();
    long maxMemory();
    void gc();
    void addShutdownHook(Thread thread);
    Process exec(String command);
    Process exec(String[] command);
    Process exec(String a, String[] b);
    Process exec(String a, String[] b, File c);
    Process exec(String[] a, String[] b);
    Process exec(String[] a, String[] b, File c);
}
class Process {
    InputStream getInputStream();
    InputStream getErrorStream();
    java.io.OutputStream getOutputStream();
    int waitFor();
    boolean waitFor(long count, TimeUnit unit);
    int exitValue();
    void destroy();
    Process destroyForcibly();
    boolean isAlive();
    long pid();
}
class ProcessBuilder {
    ProcessBuilder(List<String> command) {}
    ProcessBuilder(String... command) {}
    ProcessBuilder command(List<String> command);
    ProcessBuilder command(String... command);
    List<String> command();
    Map<String, String> environment();
    File directory();
    ProcessBuilder directory(File directory);
    ProcessBuilder redirectErrorStream(boolean value);
    boolean redirectErrorStream();
    ProcessBuilder inheritIO();
    Process start();
}

class Thread implements Runnable {
    interface UncaughtExceptionHandler { void uncaughtException(Thread thread, Throwable error); }
    enum State { NEW, RUNNABLE, BLOCKED, WAITING, TIMED_WAITING, TERMINATED }
    static int MIN_PRIORITY, NORM_PRIORITY, MAX_PRIORITY;
    Thread() {}
    Thread(Runnable work) {}
    Thread(String name) {}
    Thread(Runnable work, String name) {}
    Thread(ThreadGroup group, Runnable work) {}
    Thread(ThreadGroup group, Runnable work, String name) {}
    Thread(ThreadGroup a, Runnable b, String c, long d) {}
    Thread(ThreadGroup a, Runnable b, String c, long d, boolean e) {}
    Thread(ThreadGroup a, String b) {}
    static Thread currentThread();
    static void sleep(long millis);
    static void sleep(Duration a);
    static void sleep(long a, int b);
    static void yield();
    static void onSpinWait();
    static boolean interrupted();
    static boolean holdsLock(Object lock);
    static Map<Thread, StackTraceElement[]> getAllStackTraces();
    static UncaughtExceptionHandler getDefaultUncaughtExceptionHandler();
    static void setDefaultUncaughtExceptionHandler(UncaughtExceptionHandler handler);
    void start();
    void run();
    void interrupt();
    boolean isInterrupted();
    boolean isAlive();
    boolean isDaemon();
    void setDaemon(boolean value);
    void join();
    void join(long millis);
    boolean join(Duration a);
    void join(long a, int b);
    String getName();
    void setName(String name);
    long getId();
    long threadId();
    int getPriority();
    void setPriority(int value);
    State getState();
    ThreadGroup getThreadGroup();
    StackTraceElement[] getStackTrace();
    ClassLoader getContextClassLoader();
    void setContextClassLoader(ClassLoader loader);
    UncaughtExceptionHandler getUncaughtExceptionHandler();
    void setUncaughtExceptionHandler(UncaughtExceptionHandler handler);
}
class ThreadGroup implements Thread.UncaughtExceptionHandler { ThreadGroup(String name) {} ThreadGroup(ThreadGroup a, String b) {} String getName(); }
class ThreadLocal<T> {
    ThreadLocal() {}
    static <S> ThreadLocal<S> withInitial(Supplier<? extends S> supplier);
    T get();
    void set(T value);
    void remove();
    T initialValue();
}
class InheritableThreadLocal<T> extends ThreadLocal<T> {}
class StackTraceElement implements Serializable {
    String getClassName();
    String getMethodName();
    String getFileName();
    int getLineNumber();
}

class Throwable implements Serializable {
    Throwable() {}
    Throwable(String message) {}
    Throwable(String message, Throwable cause) {}
    Throwable(Throwable cause) {}
    Throwable(String a, Throwable b, boolean c, boolean d) {}
    String getMessage();
    String getLocalizedMessage();
    Throwable getCause();
    Throwable initCause(Throwable cause);
    void printStackTrace();
    void printStackTrace(PrintStream stream);
    void printStackTrace(PrintWriter writer);
    Throwable fillInStackTrace();
    StackTraceElement[] getStackTrace();
    void setStackTrace(StackTraceElement[] trace);
    void addSuppressed(Throwable other);
    Throwable[] getSuppressed();
}
class Exception extends Throwable {
    Exception() {}
    Exception(String message) {}
    Exception(String message, Throwable cause) {}
    Exception(Throwable cause) {}
    Exception(String a, Throwable b, boolean c, boolean d) {}
}
class RuntimeException extends Exception {
    RuntimeException() {}
    RuntimeException(String message) {}
    RuntimeException(String message, Throwable cause) {}
    RuntimeException(Throwable cause) {}
    RuntimeException(String a, Throwable b, boolean c, boolean d) {}
}
class Error extends Throwable {
    Error() {}
    Error(String message) {}
    Error(String message, Throwable cause) {}
    Error(Throwable cause) {}
    Error(String a, Throwable b, boolean c, boolean d) {}
}
class IllegalArgumentException extends RuntimeException {
    IllegalArgumentException() {}
    IllegalArgumentException(String message) {}
    IllegalArgumentException(String message, Throwable cause) {}
    IllegalArgumentException(Throwable cause) {}
}
class IllegalStateException extends RuntimeException {
    IllegalStateException() {}
    IllegalStateException(String message) {}
    IllegalStateException(String message, Throwable cause) {}
    IllegalStateException(Throwable cause) {}
}
class UnsupportedOperationException extends RuntimeException {
    UnsupportedOperationException() {}
    UnsupportedOperationException(String message) {}
    UnsupportedOperationException(String message, Throwable cause) {}
    UnsupportedOperationException(Throwable cause) {}
}
class AssertionError extends Error {
    AssertionError() {}
    AssertionError(Object message) {}
    AssertionError(String message, Throwable cause) {}
    AssertionError(boolean a) {}
    AssertionError(char a) {}
    AssertionError(double a) {}
    AssertionError(float a) {}
    AssertionError(int a) {}
    AssertionError(long a) {}
}
class NumberFormatException extends IllegalArgumentException { NumberFormatException() {} NumberFormatException(String message) {} }
class NullPointerException extends RuntimeException { NullPointerException() {} NullPointerException(String message) {} }
class ClassCastException extends RuntimeException { ClassCastException() {} ClassCastException(String message) {} }
class ArithmeticException extends RuntimeException { ArithmeticException() {} ArithmeticException(String message) {} }
class IndexOutOfBoundsException extends RuntimeException { IndexOutOfBoundsException() {} IndexOutOfBoundsException(String message) {} IndexOutOfBoundsException(int index) {} IndexOutOfBoundsException(long a) {} }
class ArrayIndexOutOfBoundsException extends IndexOutOfBoundsException { ArrayIndexOutOfBoundsException() {} ArrayIndexOutOfBoundsException(String message) {} ArrayIndexOutOfBoundsException(int index) {} }
class StringIndexOutOfBoundsException extends IndexOutOfBoundsException { StringIndexOutOfBoundsException() {} StringIndexOutOfBoundsException(String message) {} StringIndexOutOfBoundsException(int index) {} }
class ArrayStoreException extends RuntimeException {}
class NegativeArraySizeException extends RuntimeException {}
class SecurityException extends RuntimeException { SecurityException() {} SecurityException(String message) {} SecurityException(String message, Throwable cause) {} SecurityException(Throwable a) {} }
class IllegalMonitorStateException extends RuntimeException {}
class EnumConstantNotPresentException extends RuntimeException {}
class ReflectiveOperationException extends Exception {}
class ClassNotFoundException extends ReflectiveOperationException { ClassNotFoundException() {} ClassNotFoundException(String message) {} ClassNotFoundException(String message, Throwable cause) {} }
class NoSuchMethodException extends ReflectiveOperationException { NoSuchMethodException() {} NoSuchMethodException(String message) {} }
class NoSuchFieldException extends ReflectiveOperationException { NoSuchFieldException() {} NoSuchFieldException(String message) {} }
class InstantiationException extends ReflectiveOperationException { InstantiationException() {} InstantiationException(String message) {} }
class IllegalAccessException extends ReflectiveOperationException { IllegalAccessException() {} IllegalAccessException(String message) {} }
class InterruptedException extends Exception { InterruptedException() {} InterruptedException(String message) {} }
class CloneNotSupportedException extends Exception { CloneNotSupportedException() {} CloneNotSupportedException(String message) {} }
class LinkageError extends Error { LinkageError() {} LinkageError(String message) {} LinkageError(String message, Throwable cause) {} }
class NoClassDefFoundError extends LinkageError { NoClassDefFoundError() {} NoClassDefFoundError(String message) {} }
class ExceptionInInitializerError extends LinkageError {}
class IncompatibleClassChangeError extends LinkageError {}
class NoSuchMethodError extends IncompatibleClassChangeError {}
class NoSuchFieldError extends IncompatibleClassChangeError {}
class AbstractMethodError extends IncompatibleClassChangeError {}
class UnsatisfiedLinkError extends LinkageError {}
class VirtualMachineError extends Error {}
class OutOfMemoryError extends VirtualMachineError { OutOfMemoryError() {} OutOfMemoryError(String message) {} }
class StackOverflowError extends VirtualMachineError {}
class InternalError extends VirtualMachineError {}

@interface Override {}
@interface Deprecated { String since(); boolean forRemoval(); }
@interface SuppressWarnings { String[] value(); }
@interface FunctionalInterface {}
@interface SafeVarargs {}
