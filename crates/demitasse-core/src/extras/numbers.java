import module java.base;

final class __ExtraInteger {
    static long toUnsignedLong(int x) { return x & 0xffffffffL; }
    static int parseUnsignedInt(String s) { return parseUnsignedInt(s, 10); }

    static int parseUnsignedInt(String s, int radix) {
        if (s == null) throw new NumberFormatException("Cannot parse null string");
        if (radix < 2 || radix > 36) return Integer.parseInt(s, radix);
        if (s.startsWith("-")) throw new NumberFormatException("Illegal leading minus sign on unsigned string " + s + ".");
        if (s.length() <= 5 || radix == 10 && s.length() <= 9) return Integer.parseInt(s, radix);
        long value = Long.parseLong(s, radix);
        if (value >>> 32 != 0) throw new NumberFormatException("String value " + s + " exceeds range of unsigned int.");
        return (int) value;
    }
}

final class __ExtraLong {
    static String toUnsignedString(long x) { return unsigned(x).toString(); }
    static String toUnsignedString(long x, int radix) { return unsigned(x).toString(radix); }

    private static BigInteger unsigned(long x) {
        BigInteger value = BigInteger.valueOf(x);
        return x < 0 ? value.add(BigInteger.TWO.pow(64)) : value;
    }

    static long parseUnsignedLong(String s) { return parseUnsignedLong(s, 10); }

    static long parseUnsignedLong(String s, int radix) {
        if (s == null) throw new NumberFormatException("Cannot parse null string");
        if (radix < 2 || radix > 36) return Integer.parseInt(s, radix);
        if (s.startsWith("-")) throw new NumberFormatException("Illegal leading minus sign on unsigned string " + s + ".");
        if (s.length() <= 12 || radix == 10 && s.length() <= 18) return Long.parseLong(s, radix);
        BigInteger value;
        try {
            value = new BigInteger(s, radix);
        } catch (NumberFormatException e) {
            throw new NumberFormatException("For input string: \"" + s + "\"" + (radix == 10 ? "" : " under radix " + radix));
        }
        if (value.bitLength() > 64) throw new NumberFormatException("String value " + s + " exceeds range of unsigned long.");
        return value.longValue();
    }

    static Long decode(String nm) {
        if (nm == null) throw new NullPointerException("Cannot invoke \"String.isEmpty()\" because \"nm\" is null");
        if (nm.isEmpty()) throw new NumberFormatException("Zero length string");
        boolean isNegative = nm.startsWith("-");
        String rest = isNegative || nm.startsWith("+") ? nm.substring(1) : nm;
        int radix = 10;
        if (rest.startsWith("0x") || rest.startsWith("0X")) {
            rest = rest.substring(2);
            radix = 16;
        } else if (rest.startsWith("#")) {
            rest = rest.substring(1);
            radix = 16;
        } else if (rest.startsWith("0") && rest.length() > 1) {
            rest = rest.substring(1);
            radix = 8;
        }
        if (rest.startsWith("-") || rest.startsWith("+")) throw new NumberFormatException("Sign character in wrong position");
        return Long.parseLong(isNegative ? "-" + rest : rest, radix);
    }
}
