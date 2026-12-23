import module java.base;

final class MathContext {
    static final MathContext UNLIMITED = new MathContext(0, RoundingMode.HALF_UP);
    static final MathContext DECIMAL32 = new MathContext(7, RoundingMode.HALF_EVEN);
    static final MathContext DECIMAL64 = new MathContext(16, RoundingMode.HALF_EVEN);
    static final MathContext DECIMAL128 = new MathContext(34, RoundingMode.HALF_EVEN);

    private final int precision;
    private final RoundingMode roundingMode;

    MathContext(int precision) { this(precision, RoundingMode.HALF_UP); }

    MathContext(int precision, RoundingMode roundingMode) {
        if (precision < 0) throw new IllegalArgumentException("Digits < 0");
        this.precision = precision;
        this.roundingMode = roundingMode;
    }

    public int getPrecision() { return precision; }
    public RoundingMode getRoundingMode() { return roundingMode; }
    public String toString() { return "precision=" + precision + " roundingMode=" + roundingMode; }
}
