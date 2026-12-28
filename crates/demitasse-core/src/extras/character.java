import module java.base;

final class __ExtraCharacter {
    static boolean isHighSurrogate(char c) { return c >= '\uD800' && c <= '\uDBFF'; }
    static boolean isLowSurrogate(char c) { return c >= '\uDC00' && c <= '\uDFFF'; }
    static boolean isSurrogate(char c) { return c >= '\uD800' && c <= '\uDFFF'; }
    static int charCount(int codePoint) { return codePoint >= 0x10000 ? 2 : 1; }
    static int toCodePoint(char high, char low) { return (high - 0xD800 << 10) + (low - 0xDC00) + 0x10000; }
    static boolean isJavaIdentifierStart(char c) { return Character.isLetter(c) || c == '_' || c == '$'; }
    static boolean isJavaIdentifierPart(char c) { return isJavaIdentifierStart(c) || Character.isDigit(c); }
    static char reverseBytes(char c) { return (char) (c << 8 | c >> 8); }
}
