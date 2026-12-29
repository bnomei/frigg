package java.security;

import java.nio.ByteBuffer;

abstract class MessageDigest { static MessageDigest getInstance(String name); static MessageDigest getInstance(String a, Provider b); static MessageDigest getInstance(String a, String b); void update(byte value); void update(byte[] bytes); void update(byte[] bytes, int start, int count); void update(ByteBuffer a); byte[] digest(); byte[] digest(byte[] bytes); int digest(byte[] a, int b, int c); void reset(); static boolean isEqual(byte[] one, byte[] other); String getAlgorithm(); int getDigestLength(); }
class SecureRandom extends java.util.Random { SecureRandom() {} SecureRandom(SecureRandomSpi a, Provider b) {} SecureRandom(byte[] a) {} static SecureRandom getInstance(String name); static SecureRandom getInstance(String a, Provider b); static SecureRandom getInstance(String a, SecureRandomParameters b); static SecureRandom getInstance(String a, SecureRandomParameters b, Provider c); static SecureRandom getInstance(String a, SecureRandomParameters b, String c); static SecureRandom getInstance(String a, String b); static SecureRandom getInstanceStrong(); }
interface Principal { String getName(); }
interface Key extends java.io.Serializable { String getAlgorithm(); String getFormat(); byte[] getEncoded(); }
interface PublicKey extends Key {}
interface PrivateKey extends Key {}
class KeyPair implements java.io.Serializable { KeyPair(PublicKey one, PrivateKey other) {} PublicKey getPublic(); PrivateKey getPrivate(); }
interface PrivilegedAction<T> { T run(); }
interface PrivilegedExceptionAction<T> { T run(); }
class AccessController { static <T> T doPrivileged(PrivilegedAction<T> action); static <T> T doPrivileged(PrivilegedExceptionAction<T> action); static <T> T doPrivileged(PrivilegedAction<T> a, AccessControlContext b); static <T> T doPrivileged(PrivilegedAction<T> a, AccessControlContext b, Permission... c); static <T> T doPrivileged(PrivilegedExceptionAction<T> a, AccessControlContext b); static <T> T doPrivileged(PrivilegedExceptionAction<T> a, AccessControlContext b, Permission... c); }
class GeneralSecurityException extends Exception { GeneralSecurityException() {} GeneralSecurityException(String message) {} GeneralSecurityException(String message, Throwable cause) {} GeneralSecurityException(Throwable cause) {} }
class NoSuchAlgorithmException extends GeneralSecurityException { NoSuchAlgorithmException() {} NoSuchAlgorithmException(String message) {} NoSuchAlgorithmException(String a, Throwable b) {} NoSuchAlgorithmException(Throwable a) {} }
class KeyException extends GeneralSecurityException {}
class InvalidKeyException extends KeyException { InvalidKeyException() {} InvalidKeyException(String message) {} InvalidKeyException(String a, Throwable b) {} InvalidKeyException(Throwable a) {} }
class KeyStoreException extends GeneralSecurityException {}
class PrivilegedActionException extends Exception { Exception getException(); }
