import module java.base;

// 容量は、結果に影響しない
final class __ExtraHashMap {
    static <K, V> HashMap<K, V> newHashMap(int size) { return new HashMap<>(capacity(size, "mappings")); }

    static int capacity(int size, String what) {
        if (size < 0) throw new IllegalArgumentException("Negative number of " + what + ": " + size);
        return Math.min((int) Math.ceil(size / 0.75), 1 << 30);
    }
}

final class __ExtraLinkedHashMap {
    static <K, V> LinkedHashMap<K, V> newLinkedHashMap(int size) { return new LinkedHashMap<>(__ExtraHashMap.capacity(size, "mappings")); }
}

final class __ExtraHashSet {
    static <T> HashSet<T> newHashSet(int size) { return new HashSet<>(__ExtraHashMap.capacity(size, "elements")); }
}

final class __ExtraLinkedHashSet {
    static <T> LinkedHashSet<T> newLinkedHashSet(int size) { return new LinkedHashSet<>(__ExtraHashMap.capacity(size, "elements")); }
}

final class __ExtraCollections {
    static <T> Iterator<T> emptyIterator() { return new ArrayList<T>().iterator(); }
}

final class __ExtraObjects {
    static int checkFromToIndex(int from, int to, int length) {
        if (from < 0 || from > to || to > length) {
            throw new IndexOutOfBoundsException("Range [" + from + ", " + to + ") out of bounds for length " + length);
        }
        return from;
    }

    static int checkFromIndexSize(int from, int size, int length) {
        if (from < 0 || size < 0 || length < 0 || size > length - from) {
            throw new IndexOutOfBoundsException("Range [" + from + ", " + from + " + " + size + ") out of bounds for length " + length);
        }
        return from;
    }

    static <T> T requireNonNullElseGet(T value, Supplier<? extends T> supplier) {
        return value != null ? value : Objects.requireNonNull(Objects.requireNonNull(supplier, "supplier").get(), "supplier.get()");
    }
}

final class __ExtraIntUnaryOperator {
    static IntUnaryOperator identity() { return x -> x; }
}

final class __ExtraLongUnaryOperator {
    static LongUnaryOperator identity() { return x -> x; }
}

final class __ExtraDoubleUnaryOperator {
    static DoubleUnaryOperator identity() { return x -> x; }
}
