package java.math;

import java.util.Random;

class BigDecimal extends Number implements Comparable<BigDecimal> {
    static BigDecimal ZERO, ONE, TEN;
    BigDecimal(String text) {}
    BigDecimal(double value) {}
    BigDecimal(int value) {}
    BigDecimal(long value) {}
    BigDecimal(BigInteger value) {}
    BigDecimal(BigInteger value, int scale) {}
    BigDecimal(char[] text) {}
    BigDecimal(BigInteger a, MathContext b) {}
    BigDecimal(BigInteger a, int b, MathContext c) {}
    BigDecimal(String a, MathContext b) {}
    BigDecimal(char[] a, MathContext b) {}
    BigDecimal(char[] a, int b, int c) {}
    BigDecimal(char[] a, int b, int c, MathContext d) {}
    BigDecimal(double a, MathContext b) {}
    BigDecimal(int a, MathContext b) {}
    BigDecimal(long a, MathContext b) {}
    static BigDecimal valueOf(long value);
    static BigDecimal valueOf(long value, int scale);
    static BigDecimal valueOf(double value);
    BigDecimal add(BigDecimal other);
    BigDecimal add(BigDecimal a, MathContext b);
    BigDecimal subtract(BigDecimal other);
    BigDecimal subtract(BigDecimal a, MathContext b);
    BigDecimal multiply(BigDecimal other);
    BigDecimal multiply(BigDecimal a, MathContext b);
    BigDecimal divide(BigDecimal other);
    BigDecimal divide(BigDecimal other, RoundingMode mode);
    BigDecimal divide(BigDecimal other, int scale, RoundingMode mode);
    BigDecimal divide(BigDecimal other, MathContext context);
    BigDecimal divide(BigDecimal a, int b);
    BigDecimal divide(BigDecimal a, int b, int c);
    BigDecimal remainder(BigDecimal other);
    BigDecimal remainder(BigDecimal a, MathContext b);
    BigDecimal pow(int count);
    BigDecimal pow(int a, MathContext b);
    BigDecimal abs();
    BigDecimal abs(MathContext a);
    BigDecimal negate();
    BigDecimal negate(MathContext a);
    BigDecimal max(BigDecimal other);
    BigDecimal min(BigDecimal other);
    BigDecimal round(MathContext context);
    BigDecimal setScale(int scale);
    BigDecimal setScale(int scale, RoundingMode mode);
    BigDecimal setScale(int a, int b);
    BigDecimal stripTrailingZeros();
    BigDecimal movePointLeft(int count);
    BigDecimal movePointRight(int count);
    int signum();
    int scale();
    int precision();
    BigInteger unscaledValue();
    BigInteger toBigInteger();
    BigInteger toBigIntegerExact();
    int intValueExact();
    long longValueExact();
    String toPlainString();
    String toEngineeringString();
    int compareTo(BigDecimal other);
}
class BigInteger extends Number implements Comparable<BigInteger> {
    static BigInteger ZERO, ONE, TWO, TEN;
    BigInteger(String text) {}
    BigInteger(String text, int radix) {}
    BigInteger(byte[] bytes) {}
    BigInteger(int sign, byte[] bytes) {}
    BigInteger(int bits, java.util.Random random) {}
    BigInteger(byte[] a, int b, int c) {}
    BigInteger(int a, byte[] b, int c, int d) {}
    BigInteger(int a, int b, Random c) {}
    static BigInteger valueOf(long value);
    BigInteger add(BigInteger other);
    BigInteger subtract(BigInteger other);
    BigInteger multiply(BigInteger other);
    BigInteger divide(BigInteger other);
    BigInteger mod(BigInteger other);
    BigInteger remainder(BigInteger other);
    BigInteger pow(int count);
    BigInteger modPow(BigInteger count, BigInteger other);
    BigInteger gcd(BigInteger other);
    BigInteger abs();
    BigInteger negate();
    BigInteger max(BigInteger other);
    BigInteger min(BigInteger other);
    BigInteger shiftLeft(int count);
    BigInteger shiftRight(int count);
    BigInteger and(BigInteger other);
    BigInteger or(BigInteger other);
    BigInteger xor(BigInteger other);
    BigInteger not();
    BigInteger sqrt();
    boolean testBit(int index);
    BigInteger setBit(int index);
    int signum();
    int bitLength();
    int bitCount();
    int getLowestSetBit();
    boolean isProbablePrime(int certainty);
    byte[] toByteArray();
    String toString(int radix);
    String toString();
    int intValueExact();
    long longValueExact();
    int compareTo(BigInteger other);
}
class MathContext implements java.io.Serializable { static MathContext UNLIMITED, DECIMAL32, DECIMAL64, DECIMAL128; MathContext(int precision) {} MathContext(int precision, RoundingMode mode) {} MathContext(String a) {} }
enum RoundingMode { UP, DOWN, CEILING, FLOOR, HALF_UP, HALF_DOWN, HALF_EVEN, UNNECESSARY }
