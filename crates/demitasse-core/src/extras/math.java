import module java.base;

final class __ExtraMath {
    private static final long SIGN = Long.MIN_VALUE;

    static double copySign(double magnitude, double sign) {
        return Double.longBitsToDouble(Double.doubleToRawLongBits(magnitude) & ~SIGN | Double.doubleToRawLongBits(sign) & SIGN);
    }

    static float copySign(float magnitude, float sign) { return (float) copySign((double) magnitude, (double) sign); }

    static double nextUp(double d) {
        if (Double.isNaN(d) || d == Double.POSITIVE_INFINITY) return d;
        if (d == 0) return Double.MIN_VALUE;
        long bits = Double.doubleToRawLongBits(d);
        return Double.longBitsToDouble(d > 0 ? bits + 1 : bits - 1);
    }

    static double nextDown(double d) { return -nextUp(-d); }

    static float nextUp(float f) {
        if (Float.isNaN(f) || f == Float.POSITIVE_INFINITY) return f;
        if (f == 0) return Float.MIN_VALUE;
        int bits = Float.floatToRawIntBits(f);
        return Float.intBitsToFloat(f > 0 ? bits + 1 : bits - 1);
    }

    static float nextDown(float f) { return -nextUp(-f); }

    static double nextAfter(double start, double direction) {
        if (start > direction) return nextDown(start);
        if (start < direction) return nextUp(start);
        return start + direction != start + direction ? start + direction : direction;
    }

    static double ulp(double d) {
        d = Math.abs(d);
        if (Double.isNaN(d) || Double.isInfinite(d)) return d;
        return d == Double.MAX_VALUE ? d - nextDown(d) : nextUp(d) - d;
    }

    static float ulp(float f) {
        f = Math.abs(f);
        if (Float.isNaN(f) || Float.isInfinite(f)) return f;
        return f == Float.MAX_VALUE ? f - nextDown(f) : nextUp(f) - f;
    }

    static int getExponent(double d) { return (int) (Double.doubleToRawLongBits(d) >>> 52 & 0x7ff) - 1023; }
    static int getExponent(float f) { return (Float.floatToRawIntBits(f) >>> 23 & 0xff) - 127; }

    static double IEEEremainder(double a, double b) {
        if (Double.isNaN(a) || Double.isNaN(b) || Double.isInfinite(a) || b == 0) return Double.NaN;
        if (Double.isInfinite(b)) return a;
        double divisor = Math.abs(b), rest = Math.abs(a) % divisor, other = divisor - rest;
        // ちょうど真ん中のときは、商が偶数になるほうを選ぶ
        boolean isOdd = Math.abs(a) % (divisor * 2) >= divisor;
        if (rest > other || rest == other && isOdd) rest = -other;
        return a < 0 || 1 / a < 0 ? -rest : rest;
    }

    static long multiplyFull(int a, int b) { return (long) a * b; }

    static long multiplyHigh(long a, long b) {
        long lowA = a & 0xffffffffL, highA = a >> 32, lowB = b & 0xffffffffL, highB = b >> 32;
        long middle = highA * lowB + (lowA * lowB >>> 32);
        long other = (middle & 0xffffffffL) + lowA * highB;
        return highA * highB + (middle >> 32) + (other >> 32);
    }

    static long unsignedMultiplyHigh(long a, long b) { return multiplyHigh(a, b) + (a >> 63 & b) + (b >> 63 & a); }

    static int absExact(int a) {
        if (a == Integer.MIN_VALUE) throw new ArithmeticException("Overflow to represent absolute value of Integer.MIN_VALUE");
        return Math.abs(a);
    }

    static long absExact(long a) {
        if (a == Long.MIN_VALUE) throw new ArithmeticException("Overflow to represent absolute value of Long.MIN_VALUE");
        return Math.abs(a);
    }

    static int powExact(int x, int n) {
        BigInteger value = power(x, n, 32);
        if (value == null || value.bitLength() > 31) throw new ArithmeticException("integer overflow");
        return value.intValue();
    }

    static long powExact(long x, int n) {
        BigInteger value = power(x, n, 64);
        if (value == null || value.bitLength() > 63) throw new ArithmeticException("long overflow");
        return value.longValue();
    }

    private static BigInteger power(long x, int n, int limit) {
        if (n < 0) throw new ArithmeticException("negative exponent");
        if (x == 0 || x == 1 || x == -1) return BigInteger.valueOf(n == 0 ? 1 : n % 2 == 0 ? x * x : x);
        return n >= limit ? null : BigInteger.valueOf(x).pow(n);
    }

    static int divideExact(int a, int b) {
        if (a == Integer.MIN_VALUE && b == -1) throw new ArithmeticException("integer overflow");
        return a / b;
    }

    static long divideExact(long a, long b) {
        if (a == Long.MIN_VALUE && b == -1) throw new ArithmeticException("long overflow");
        return a / b;
    }

    static int floorDivExact(int a, int b) {
        divideExact(a, b);
        return Math.floorDiv(a, b);
    }

    static long floorDivExact(long a, long b) {
        divideExact(a, b);
        return Math.floorDiv(a, b);
    }

    static int ceilDivExact(int a, int b) {
        divideExact(a, b);
        return -Math.floorDiv(-(long) a, (long) b) == 0 ? 0 : (int) -Math.floorDiv(-(long) a, (long) b);
    }

    static long ceilDivExact(long a, long b) {
        long quotient = divideExact(a, b);
        return a % b != 0 && (a < 0) == (b < 0) ? quotient + 1 : quotient;
    }
}
