import module java.base;

final class __ExtraBigDecimal {
    static BigDecimal ulp(BigDecimal self) { return BigDecimal.valueOf(1, self.scale()); }
    static BigDecimal scaleByPowerOfTen(BigDecimal self, int n) { return new BigDecimal(self.unscaledValue(), self.scale() - n); }
    static BigInteger toBigIntegerExact(BigDecimal self) { return self.setScale(0, RoundingMode.UNNECESSARY).toBigInteger(); }
}

final class __ExtraBigInteger {
    static BigInteger setBit(BigInteger self, int n) { return self.or(bit(n)); }
    static BigInteger clearBit(BigInteger self, int n) { return self.testBit(n) ? self.xor(bit(n)) : self; }
    static BigInteger flipBit(BigInteger self, int n) { return self.xor(bit(n)); }

    private static BigInteger bit(int n) {
        if (n < 0) throw new ArithmeticException("Negative bit address");
        return BigInteger.ONE.shiftLeft(n);
    }

    static int getLowestSetBit(BigInteger self) {
        if (self.signum() == 0) return -1;
        int n = 0;
        while (!self.testBit(n)) n++;
        return n;
    }

    static BigInteger[] sqrtAndRemainder(BigInteger self) {
        BigInteger root = self.sqrt();
        return new BigInteger[]{root, self.subtract(root.multiply(root))};
    }
}
