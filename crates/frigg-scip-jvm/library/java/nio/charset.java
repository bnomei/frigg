package java.nio.charset;

import java.nio.*;
import java.util.Locale;

abstract class Charset implements Comparable<Charset> {
    static Charset forName(String name);
    static Charset forName(String a, Charset b);
    static Charset defaultCharset();
    static boolean isSupported(String name);
    static java.util.SortedMap<String, Charset> availableCharsets();
    String name();
    String displayName();
    String displayName(Locale a);
    java.util.Set<String> aliases();
    boolean canEncode();
    CharsetDecoder newDecoder();
    CharsetEncoder newEncoder();
    CharBuffer decode(ByteBuffer from);
    ByteBuffer encode(CharBuffer from);
    ByteBuffer encode(String from);
    int compareTo(Charset other);
}
class StandardCharsets { static Charset US_ASCII, ISO_8859_1, UTF_8, UTF_16BE, UTF_16LE, UTF_16; }
abstract class CharsetDecoder { CharsetDecoder onMalformedInput(CodingErrorAction action); CharsetDecoder onUnmappableCharacter(CodingErrorAction action); CharBuffer decode(ByteBuffer from); CoderResult decode(ByteBuffer from, CharBuffer to, boolean isEnd); CoderResult flush(CharBuffer to); CharsetDecoder reset(); float maxCharsPerByte(); }
abstract class CharsetEncoder { CharsetEncoder onMalformedInput(CodingErrorAction action); CharsetEncoder onUnmappableCharacter(CodingErrorAction action); ByteBuffer encode(CharBuffer from); CoderResult encode(CharBuffer from, ByteBuffer to, boolean isEnd); CoderResult flush(ByteBuffer to); CharsetEncoder reset(); float maxBytesPerChar(); float averageBytesPerChar(); boolean canEncode(char value); boolean canEncode(CharSequence a); }
class CodingErrorAction { static CodingErrorAction IGNORE, REPLACE, REPORT; }
class CoderResult { static CoderResult OVERFLOW, UNDERFLOW; boolean isOverflow(); boolean isUnderflow(); boolean isError(); void throwException(); }
class CharacterCodingException extends java.io.IOException {}
class MalformedInputException extends CharacterCodingException {}
class UnsupportedCharsetException extends IllegalArgumentException { UnsupportedCharsetException(String name) {} }
class IllegalCharsetNameException extends IllegalArgumentException {}
