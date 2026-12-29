package java.nio;

abstract class Buffer {
    int capacity();
    int position();
    Buffer position(int at);
    int limit();
    Buffer limit(int at);
    Buffer mark();
    Buffer reset();
    Buffer clear();
    Buffer flip();
    Buffer rewind();
    int remaining();
    boolean hasRemaining();
    boolean isReadOnly();
    boolean hasArray();
    int arrayOffset();
    boolean isDirect();
}
abstract class ByteBuffer extends Buffer implements Comparable<ByteBuffer> {
    static ByteBuffer allocate(int capacity);
    static ByteBuffer allocateDirect(int capacity);
    static ByteBuffer wrap(byte[] bytes);
    static ByteBuffer wrap(byte[] bytes, int start, int count);
    ByteBuffer slice();
    ByteBuffer slice(int a, int b);
    ByteBuffer duplicate();
    ByteBuffer asReadOnlyBuffer();
    ByteBuffer compact();
    ByteBuffer position(int at);
    ByteBuffer limit(int at);
    ByteBuffer mark();
    ByteBuffer reset();
    ByteBuffer clear();
    ByteBuffer flip();
    ByteBuffer rewind();
    byte get();
    byte get(int at);
    ByteBuffer get(byte[] to);
    ByteBuffer get(byte[] to, int start, int count);
    ByteBuffer get(int a, byte[] b);
    ByteBuffer get(int a, byte[] b, int c, int d);
    ByteBuffer put(byte value);
    ByteBuffer put(int at, byte value);
    ByteBuffer put(byte[] from);
    ByteBuffer put(byte[] from, int start, int count);
    ByteBuffer put(ByteBuffer from);
    ByteBuffer put(int a, ByteBuffer b, int c, int d);
    ByteBuffer put(int a, byte[] b);
    ByteBuffer put(int a, byte[] b, int c, int d);
    byte[] array();
    ByteOrder order();
    ByteBuffer order(ByteOrder order);
    char getChar();
    char getChar(int a);
    short getShort();
    short getShort(int at);
    int getInt();
    int getInt(int at);
    long getLong();
    long getLong(int at);
    float getFloat();
    float getFloat(int a);
    double getDouble();
    double getDouble(int a);
    ByteBuffer putChar(char value);
    ByteBuffer putChar(int a, char b);
    ByteBuffer putShort(short value);
    ByteBuffer putShort(int a, short b);
    ByteBuffer putInt(int value);
    ByteBuffer putInt(int at, int value);
    ByteBuffer putLong(long value);
    ByteBuffer putLong(int at, long value);
    ByteBuffer putFloat(float value);
    ByteBuffer putFloat(int a, float b);
    ByteBuffer putDouble(double value);
    ByteBuffer putDouble(int a, double b);
    CharBuffer asCharBuffer();
    IntBuffer asIntBuffer();
    LongBuffer asLongBuffer();
}
abstract class CharBuffer extends Buffer implements Comparable<CharBuffer>, CharSequence, Appendable, Readable {
    static CharBuffer allocate(int capacity);
    static CharBuffer wrap(char[] chars);
    static CharBuffer wrap(char[] chars, int start, int count);
    static CharBuffer wrap(CharSequence text);
    static CharBuffer wrap(CharSequence a, int b, int c);
    CharBuffer flip();
    CharBuffer clear();
    CharBuffer slice();
    CharBuffer slice(int a, int b);
    CharBuffer duplicate();
    char get();
    char get(int at);
    CharBuffer get(char[] a);
    CharBuffer get(char[] a, int b, int c);
    CharBuffer get(int a, char[] b);
    CharBuffer get(int a, char[] b, int c, int d);
    CharBuffer put(char value);
    CharBuffer put(String text);
    CharBuffer put(char[] from);
    CharBuffer put(CharBuffer a);
    CharBuffer put(String a, int b, int c);
    CharBuffer put(char[] a, int b, int c);
    CharBuffer put(int a, CharBuffer b, int c, int d);
    CharBuffer put(int a, char b);
    CharBuffer put(int a, char[] b);
    CharBuffer put(int a, char[] b, int c, int d);
    char[] array();
}
abstract class IntBuffer extends Buffer implements Comparable<IntBuffer> { static IntBuffer allocate(int capacity); static IntBuffer wrap(int[] values); static IntBuffer wrap(int[] a, int b, int c); int get(); int get(int at); IntBuffer get(int a, int[] b); IntBuffer get(int a, int[] b, int c, int d); IntBuffer get(int[] a); IntBuffer get(int[] a, int b, int c); IntBuffer put(int value); IntBuffer put(IntBuffer a); IntBuffer put(int a, IntBuffer b, int c, int d); IntBuffer put(int a, int b); IntBuffer put(int a, int[] b); IntBuffer put(int a, int[] b, int c, int d); IntBuffer put(int[] a); IntBuffer put(int[] a, int b, int c); int[] array(); }
abstract class LongBuffer extends Buffer implements Comparable<LongBuffer> { static LongBuffer allocate(int capacity); static LongBuffer wrap(long[] values); static LongBuffer wrap(long[] a, int b, int c); long get(); long get(int at); LongBuffer get(int a, long[] b); LongBuffer get(int a, long[] b, int c, int d); LongBuffer get(long[] a); LongBuffer get(long[] a, int b, int c); LongBuffer put(long value); LongBuffer put(LongBuffer a); LongBuffer put(int a, LongBuffer b, int c, int d); LongBuffer put(int a, long b); LongBuffer put(int a, long[] b); LongBuffer put(int a, long[] b, int c, int d); LongBuffer put(long[] a); LongBuffer put(long[] a, int b, int c); long[] array(); }
abstract class MappedByteBuffer extends ByteBuffer { MappedByteBuffer force(); MappedByteBuffer force(int a, int b); MappedByteBuffer load(); }
class ByteOrder { static ByteOrder BIG_ENDIAN, LITTLE_ENDIAN; static ByteOrder nativeOrder(); }
class BufferOverflowException extends RuntimeException {}
class BufferUnderflowException extends RuntimeException {}
class ReadOnlyBufferException extends UnsupportedOperationException {}
abstract class FloatBuffer extends Buffer implements Comparable<FloatBuffer> { static FloatBuffer allocate(int a); float[] array(); int arrayOffset(); abstract FloatBuffer asReadOnlyBuffer(); FloatBuffer clear(); abstract FloatBuffer compact(); int compareTo(FloatBuffer a); abstract FloatBuffer duplicate(); FloatBuffer flip(); abstract float get(); FloatBuffer get(float[] a); FloatBuffer get(float[] a, int b, int c); abstract float get(int a); FloatBuffer get(int a, float[] b); FloatBuffer get(int a, float[] b, int c, int d); boolean hasArray(); abstract boolean isDirect(); FloatBuffer limit(int a); FloatBuffer mark(); int mismatch(FloatBuffer a); abstract ByteOrder order(); FloatBuffer position(int a); FloatBuffer put(FloatBuffer a); abstract FloatBuffer put(float a); FloatBuffer put(float[] a); FloatBuffer put(float[] a, int b, int c); FloatBuffer put(int a, FloatBuffer b, int c, int d); abstract FloatBuffer put(int a, float b); FloatBuffer put(int a, float[] b); FloatBuffer put(int a, float[] b, int c, int d); FloatBuffer reset(); FloatBuffer rewind(); abstract FloatBuffer slice(); abstract FloatBuffer slice(int a, int b); static FloatBuffer wrap(float[] a); static FloatBuffer wrap(float[] a, int b, int c); }
abstract class ShortBuffer extends Buffer implements Comparable<ShortBuffer> { static ShortBuffer allocate(int a); short[] array(); int arrayOffset(); abstract ShortBuffer asReadOnlyBuffer(); ShortBuffer clear(); abstract ShortBuffer compact(); int compareTo(ShortBuffer a); abstract ShortBuffer duplicate(); ShortBuffer flip(); abstract short get(); abstract short get(int a); ShortBuffer get(int a, short[] b); ShortBuffer get(int a, short[] b, int c, int d); ShortBuffer get(short[] a); ShortBuffer get(short[] a, int b, int c); boolean hasArray(); abstract boolean isDirect(); ShortBuffer limit(int a); ShortBuffer mark(); int mismatch(ShortBuffer a); abstract ByteOrder order(); ShortBuffer position(int a); ShortBuffer put(ShortBuffer a); ShortBuffer put(int a, ShortBuffer b, int c, int d); abstract ShortBuffer put(int a, short b); ShortBuffer put(int a, short[] b); ShortBuffer put(int a, short[] b, int c, int d); abstract ShortBuffer put(short a); ShortBuffer put(short[] a); ShortBuffer put(short[] a, int b, int c); ShortBuffer reset(); ShortBuffer rewind(); abstract ShortBuffer slice(); abstract ShortBuffer slice(int a, int b); static ShortBuffer wrap(short[] a); static ShortBuffer wrap(short[] a, int b, int c); }
abstract class DoubleBuffer extends Buffer implements Comparable<DoubleBuffer> { static DoubleBuffer allocate(int a); double[] array(); int arrayOffset(); abstract DoubleBuffer asReadOnlyBuffer(); DoubleBuffer clear(); abstract DoubleBuffer compact(); int compareTo(DoubleBuffer a); abstract DoubleBuffer duplicate(); DoubleBuffer flip(); abstract double get(); DoubleBuffer get(double[] a); DoubleBuffer get(double[] a, int b, int c); abstract double get(int a); DoubleBuffer get(int a, double[] b); DoubleBuffer get(int a, double[] b, int c, int d); boolean hasArray(); abstract boolean isDirect(); DoubleBuffer limit(int a); DoubleBuffer mark(); int mismatch(DoubleBuffer a); abstract ByteOrder order(); DoubleBuffer position(int a); DoubleBuffer put(DoubleBuffer a); abstract DoubleBuffer put(double a); DoubleBuffer put(double[] a); DoubleBuffer put(double[] a, int b, int c); DoubleBuffer put(int a, DoubleBuffer b, int c, int d); abstract DoubleBuffer put(int a, double b); DoubleBuffer put(int a, double[] b); DoubleBuffer put(int a, double[] b, int c, int d); DoubleBuffer reset(); DoubleBuffer rewind(); abstract DoubleBuffer slice(); abstract DoubleBuffer slice(int a, int b); static DoubleBuffer wrap(double[] a); static DoubleBuffer wrap(double[] a, int b, int c); }
