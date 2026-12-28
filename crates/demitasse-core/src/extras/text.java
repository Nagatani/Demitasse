import module java.base;

final class __ExtraScanner {
    static BigDecimal nextBigDecimal(Scanner self) {
        String token = self.next();
        try {
            return new BigDecimal(token);
        } catch (NumberFormatException e) {
            throw new InputMismatchException("For input string: \"" + token + "\"");
        }
    }

    static BigInteger nextBigInteger(Scanner self) {
        String token = self.next();
        try {
            return new BigInteger(token);
        } catch (NumberFormatException e) {
            throw new InputMismatchException("For input string: \"" + token + "\"");
        }
    }
}

final class __ExtraPattern {
    static Predicate<String> asPredicate(Pattern self) { return s -> self.matcher(s).find(); }
    static Predicate<String> asMatchPredicate(Pattern self) { return s -> self.matcher(s).matches(); }
}

final class __ExtraStringBuilder {
    static int codePointAt(StringBuilder self, int index) { return self.toString().codePointAt(index); }
}
