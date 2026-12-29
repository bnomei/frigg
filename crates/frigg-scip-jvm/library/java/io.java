package java.io;

import java.nio.CharBuffer;
import java.nio.charset.Charset;
import java.nio.charset.CharsetEncoder;
import java.nio.file.Path;
import java.util.Enumeration;
import java.util.Locale;
import java.util.stream.Stream;

interface Serializable {}
interface Externalizable extends Serializable { void writeExternal(ObjectOutput to); void readExternal(ObjectInput from); }
interface Closeable extends AutoCloseable { void close(); }
interface Flushable { void flush(); }
interface FileFilter { boolean accept(File file); }
interface FilenameFilter { boolean accept(File directory, String name); }
interface DataInput { boolean readBoolean(); byte readByte(); short readShort(); char readChar(); int readInt(); long readLong(); float readFloat(); double readDouble(); String readUTF(); String readLine(); void readFully(byte[] to); void readFully(byte[] to, int start, int count); int skipBytes(int count); int readUnsignedByte(); int readUnsignedShort(); }
interface DataOutput { void write(int value); void write(byte[] bytes); void write(byte[] bytes, int start, int count); void writeBoolean(boolean value); void writeByte(int value); void writeShort(int value); void writeChar(int value); void writeInt(int value); void writeLong(long value); void writeFloat(float value); void writeDouble(double value); void writeBytes(String text); void writeChars(String text); void writeUTF(String text); }
interface ObjectInput extends DataInput, AutoCloseable { Object readObject(); }
interface ObjectOutput extends DataOutput, AutoCloseable { void writeObject(Object value); }

abstract class InputStream implements Closeable {
    InputStream() {}
    static InputStream nullInputStream();
    int read();
    int read(byte[] to);
    int read(byte[] to, int start, int count);
    byte[] readAllBytes();
    byte[] readNBytes(int count);
    int readNBytes(byte[] to, int start, int count);
    long skip(long count);
    int available();
    void close();
    void mark(int limit);
    void reset();
    boolean markSupported();
    long transferTo(OutputStream to);
}
abstract class OutputStream implements Closeable, Flushable {
    OutputStream() {}
    static OutputStream nullOutputStream();
    void write(int value);
    void write(byte[] bytes);
    void write(byte[] bytes, int start, int count);
    void flush();
    void close();
}
class FilterInputStream extends InputStream { FilterInputStream(InputStream in) {} InputStream in; }
class FilterOutputStream extends OutputStream { FilterOutputStream(OutputStream out) {} OutputStream out; }
class BufferedInputStream extends FilterInputStream { BufferedInputStream(InputStream in) {} BufferedInputStream(InputStream in, int size) {} }
class BufferedOutputStream extends FilterOutputStream { BufferedOutputStream(OutputStream out) {} BufferedOutputStream(OutputStream out, int size) {} }
class PushbackInputStream extends FilterInputStream { PushbackInputStream(InputStream in) {} PushbackInputStream(InputStream in, int size) {} void unread(int value); void unread(byte[] bytes); void unread(byte[] a, int b, int c); }
class DataInputStream extends FilterInputStream implements DataInput { DataInputStream(InputStream in) {} }
class DataOutputStream extends FilterOutputStream implements DataOutput { DataOutputStream(OutputStream out) {} int size(); }
class ByteArrayInputStream extends InputStream { ByteArrayInputStream(byte[] bytes) {} ByteArrayInputStream(byte[] bytes, int start, int count) {} }
class ByteArrayOutputStream extends OutputStream { ByteArrayOutputStream() {} ByteArrayOutputStream(int size) {} byte[] toByteArray(); int size(); void reset(); void writeTo(OutputStream out); void writeBytes(byte[] bytes); String toString(String charset); String toString(Charset charset); String toString(); String toString(int a); byte[] buf; int count; }
class FileInputStream extends InputStream { FileInputStream(String name) {} FileInputStream(File file) {} FileInputStream(FileDescriptor file) {} FileDescriptor getFD(); java.nio.channels.FileChannel getChannel(); }
class FileOutputStream extends OutputStream { FileOutputStream(String name) {} FileOutputStream(String name, boolean appends) {} FileOutputStream(File file) {} FileOutputStream(File file, boolean appends) {} FileOutputStream(FileDescriptor file) {} FileDescriptor getFD(); java.nio.channels.FileChannel getChannel(); }
class FileDescriptor { boolean valid(); void sync(); }
class SequenceInputStream extends InputStream { SequenceInputStream(InputStream one, InputStream other) {} SequenceInputStream(Enumeration<? extends InputStream> a) {} }
class PipedInputStream extends InputStream { PipedInputStream() {} PipedInputStream(PipedOutputStream from) {} PipedInputStream(PipedOutputStream a, int b) {} PipedInputStream(int a) {} }
class PipedOutputStream extends OutputStream { PipedOutputStream() {} PipedOutputStream(PipedInputStream to) {} }
class ObjectInputStream extends InputStream implements ObjectInput { ObjectInputStream(InputStream in) {} ObjectInputStream() {} void defaultReadObject(); Class<?> resolveClass(ObjectStreamClass type); GetField readFields(); abstract class GetField { Object get(String name, Object otherwise); int get(String name, int otherwise); long get(String name, long otherwise); boolean get(String a, boolean b); byte get(String a, byte b); char get(String a, char b); double get(String a, double b); float get(String a, float b); short get(String a, short b); } }
class ObjectOutputStream extends OutputStream implements ObjectOutput { ObjectOutputStream(OutputStream out) {} ObjectOutputStream() {} void defaultWriteObject(); PutField putFields(); void writeFields(); abstract class PutField { void put(String name, Object value); void put(String name, int value); void put(String name, long value); void put(String a, boolean b); void put(String a, byte b); void put(String a, char b); void put(String a, double b); void put(String a, float b); void put(String a, short b); } }
class ObjectStreamClass implements Serializable { String getName(); Class<?> forClass(); }
class PrintStream extends FilterOutputStream implements Appendable, Closeable {
    PrintStream(OutputStream out) {}
    PrintStream(OutputStream out, boolean flushes) {}
    PrintStream(OutputStream out, boolean flushes, String charset) {}
    PrintStream(OutputStream out, boolean flushes, Charset charset) {}
    PrintStream(File file) {}
    PrintStream(String name) {}
    PrintStream(File a, Charset b) {}
    PrintStream(File a, String b) {}
    PrintStream(String a, Charset b) {}
    PrintStream(String a, String b) {}
    void print(Object value);
    void print(String value);
    void print(boolean value);
    void print(char value);
    void print(char[] value);
    void print(int value);
    void print(long value);
    void print(double value);
    void print(float a);
    void println();
    void println(Object value);
    void println(String value);
    void println(boolean value);
    void println(char value);
    void println(char[] value);
    void println(int value);
    void println(long value);
    void println(float value);
    void println(double value);
    PrintStream printf(String format, Object... values);
    PrintStream printf(java.util.Locale locale, String format, Object... values);
    PrintStream format(String format, Object... values);
    PrintStream format(Locale a, String b, Object... c);
    PrintStream append(CharSequence text);
    PrintStream append(char value);
    PrintStream append(CharSequence a, int b, int c);
    boolean checkError();
}

abstract class Reader implements Readable, Closeable {
    Reader() {}
    Reader(Object a) {}
    int read();
    int read(char[] to);
    int read(char[] to, int start, int count);
    int read(CharBuffer a);
    long skip(long count);
    boolean ready();
    boolean markSupported();
    void mark(int limit);
    void reset();
    void close();
    long transferTo(Writer to);
    Object lock;
}
abstract class Writer implements Appendable, Closeable, Flushable {
    Writer() {}
    Writer(Object a) {}
    void write(int value);
    void write(char[] chars);
    void write(char[] chars, int start, int count);
    void write(String text);
    void write(String text, int start, int count);
    Writer append(CharSequence text);
    Writer append(CharSequence text, int start, int end);
    Writer append(char value);
    void flush();
    void close();
    Object lock;
}
class InputStreamReader extends Reader { InputStreamReader(InputStream in) {} InputStreamReader(InputStream in, String charset) {} InputStreamReader(InputStream in, Charset charset) {} InputStreamReader(InputStream in, java.nio.charset.CharsetDecoder decoder) {} String getEncoding(); }
class OutputStreamWriter extends Writer { OutputStreamWriter(OutputStream out) {} OutputStreamWriter(OutputStream out, String charset) {} OutputStreamWriter(OutputStream out, Charset charset) {} OutputStreamWriter(OutputStream a, CharsetEncoder b) {} }
class FileReader extends InputStreamReader { FileReader(String name) {} FileReader(File file) {} FileReader(File file, Charset charset) {} FileReader(FileDescriptor a) {} FileReader(String a, Charset b) {} }
class FileWriter extends OutputStreamWriter { FileWriter(String name) {} FileWriter(String name, boolean appends) {} FileWriter(File file) {} FileWriter(File file, boolean appends) {} FileWriter(File file, Charset charset) {} FileWriter(File a, Charset b, boolean c) {} FileWriter(FileDescriptor a) {} FileWriter(String a, Charset b) {} FileWriter(String a, Charset b, boolean c) {} }
class BufferedReader extends Reader { BufferedReader(Reader in) {} BufferedReader(Reader in, int size) {} String readLine(); Stream<String> lines(); }
class LineNumberReader extends BufferedReader { LineNumberReader(Reader in) {} LineNumberReader(Reader a, int b) {} int getLineNumber(); }
class BufferedWriter extends Writer { BufferedWriter(Writer out) {} BufferedWriter(Writer out, int size) {} void newLine(); }
class StringReader extends Reader { StringReader(String text) {} }
class StringWriter extends Writer { StringWriter() {} StringWriter(int size) {} StringBuffer getBuffer(); StringWriter append(CharSequence text); StringWriter append(char value); StringWriter append(CharSequence a, int b, int c); }
class CharArrayReader extends Reader { CharArrayReader(char[] chars) {} CharArrayReader(char[] a, int b, int c) {} }
class CharArrayWriter extends Writer { CharArrayWriter() {} CharArrayWriter(int size) {} char[] toCharArray(); int size(); void reset(); }
abstract class FilterReader extends Reader { FilterReader(Reader in) {} Reader in; }
abstract class FilterWriter extends Writer { FilterWriter(Writer out) {} Writer out; }
class PushbackReader extends FilterReader { PushbackReader(Reader in) {} PushbackReader(Reader in, int size) {} void unread(int value); void unread(char[] a); void unread(char[] a, int b, int c); }
class PrintWriter extends Writer {
    PrintWriter(Writer out) {}
    PrintWriter(Writer out, boolean flushes) {}
    PrintWriter(OutputStream out) {}
    PrintWriter(OutputStream out, boolean flushes) {}
    PrintWriter(String name) {}
    PrintWriter(String name, String charset) {}
    PrintWriter(File file) {}
    PrintWriter(File a, Charset b) {}
    PrintWriter(File a, String b) {}
    PrintWriter(OutputStream a, boolean b, Charset c) {}
    PrintWriter(String a, Charset b) {}
    void print(Object value);
    void print(String value);
    void print(boolean value);
    void print(char value);
    void print(int value);
    void print(long value);
    void print(double value);
    void print(char[] a);
    void print(float a);
    void println();
    void println(Object value);
    void println(String value);
    void println(boolean value);
    void println(char value);
    void println(int value);
    void println(long value);
    void println(double value);
    void println(char[] a);
    void println(float a);
    PrintWriter printf(String format, Object... values);
    PrintWriter printf(Locale a, String b, Object... c);
    PrintWriter format(String format, Object... values);
    PrintWriter format(Locale a, String b, Object... c);
    PrintWriter append(CharSequence text);
    PrintWriter append(char value);
    PrintWriter append(CharSequence a, int b, int c);
    boolean checkError();
}
class File implements Serializable, Comparable<File> {
    static String separator, pathSeparator;
    static char separatorChar, pathSeparatorChar;
    File(String path) {}
    File(String parent, String child) {}
    File(File parent, String child) {}
    File(java.net.URI uri) {}
    String getName();
    String getParent();
    File getParentFile();
    String getPath();
    boolean isAbsolute();
    String getAbsolutePath();
    File getAbsoluteFile();
    String getCanonicalPath();
    File getCanonicalFile();
    java.net.URL toURL();
    java.net.URI toURI();
    Path toPath();
    boolean canRead();
    boolean canWrite();
    boolean canExecute();
    boolean exists();
    boolean isDirectory();
    boolean isFile();
    boolean isHidden();
    long lastModified();
    long length();
    boolean createNewFile();
    boolean delete();
    void deleteOnExit();
    String[] list();
    String[] list(FilenameFilter filter);
    File[] listFiles();
    File[] listFiles(FilenameFilter filter);
    File[] listFiles(FileFilter filter);
    boolean mkdir();
    boolean mkdirs();
    boolean renameTo(File to);
    boolean setLastModified(long time);
    boolean setReadOnly();
    boolean setWritable(boolean value);
    boolean setWritable(boolean a, boolean b);
    boolean setReadable(boolean value);
    boolean setReadable(boolean a, boolean b);
    boolean setExecutable(boolean value);
    boolean setExecutable(boolean a, boolean b);
    long getFreeSpace();
    long getTotalSpace();
    long getUsableSpace();
    static File createTempFile(String prefix, String suffix);
    static File createTempFile(String prefix, String suffix, File directory);
    int compareTo(File other);
}
class RandomAccessFile implements DataOutput, DataInput, Closeable { RandomAccessFile(String name, String mode) {} RandomAccessFile(File file, String mode) {} int read(); int read(byte[] to); int read(byte[] to, int start, int count); long getFilePointer(); void seek(long at); long length(); void setLength(long length); void close(); java.nio.channels.FileChannel getChannel(); FileDescriptor getFD(); }

class IOException extends Exception { IOException() {} IOException(String message) {} IOException(String message, Throwable cause) {} IOException(Throwable cause) {} }
class UncheckedIOException extends RuntimeException { UncheckedIOException(String message, IOException cause) {} UncheckedIOException(IOException cause) {} IOException getCause(); }
class FileNotFoundException extends IOException { FileNotFoundException() {} FileNotFoundException(String message) {} }
class EOFException extends IOException { EOFException() {} EOFException(String message) {} }
class InterruptedIOException extends IOException { InterruptedIOException() {} InterruptedIOException(String message) {} int bytesTransferred; }
class UnsupportedEncodingException extends IOException { UnsupportedEncodingException() {} UnsupportedEncodingException(String message) {} }
class UTFDataFormatException extends IOException {}
class CharConversionException extends IOException {}
class SyncFailedException extends IOException {}
class ObjectStreamException extends IOException {}
class InvalidObjectException extends ObjectStreamException { InvalidObjectException(String message) {} InvalidObjectException(String message, Throwable cause) {} }
class NotSerializableException extends ObjectStreamException { NotSerializableException() {} NotSerializableException(String message) {} }
class StreamCorruptedException extends ObjectStreamException { StreamCorruptedException() {} StreamCorruptedException(String message) {} }
class InvalidClassException extends ObjectStreamException {}
class OptionalDataException extends ObjectStreamException {}
@interface Serial {}
