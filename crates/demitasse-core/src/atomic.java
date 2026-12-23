import module java.base;

class AtomicInteger {
    private int value;

    AtomicInteger() {}
    AtomicInteger(int initial) { value = initial; }

    public int get() { return value; }
    public void set(int next) { value = next; }
    public int getAndSet(int next) { int old = value; value = next; return old; }
    public boolean compareAndSet(int expect, int next) {
        if (value != expect) return false;
        value = next;
        return true;
    }
    public int incrementAndGet() { return ++value; }
    public int decrementAndGet() { return --value; }
    public int getAndIncrement() { return value++; }
    public int getAndDecrement() { return value--; }
    public int addAndGet(int delta) { value += delta; return value; }
    public int getAndAdd(int delta) { int old = value; value += delta; return old; }
    public int updateAndGet(IntUnaryOperator f) { value = f.applyAsInt(value); return value; }
    public int getAndUpdate(IntUnaryOperator f) { int old = value; value = f.applyAsInt(old); return old; }
    public int accumulateAndGet(int x, IntBinaryOperator f) { value = f.applyAsInt(value, x); return value; }
    public int intValue() { return value; }
    public long longValue() { return value; }
    public double doubleValue() { return value; }
    public String toString() { return String.valueOf(value); }
}

class AtomicLong {
    private long value;

    AtomicLong() {}
    AtomicLong(long initial) { value = initial; }

    public long get() { return value; }
    public void set(long next) { value = next; }
    public long getAndSet(long next) { long old = value; value = next; return old; }
    public boolean compareAndSet(long expect, long next) {
        if (value != expect) return false;
        value = next;
        return true;
    }
    public long incrementAndGet() { return ++value; }
    public long decrementAndGet() { return --value; }
    public long getAndIncrement() { return value++; }
    public long getAndDecrement() { return value--; }
    public long addAndGet(long delta) { value += delta; return value; }
    public long getAndAdd(long delta) { long old = value; value += delta; return old; }
    public int intValue() { return (int) value; }
    public long longValue() { return value; }
    public double doubleValue() { return value; }
    public String toString() { return String.valueOf(value); }
}

class AtomicBoolean {
    private boolean value;

    AtomicBoolean() {}
    AtomicBoolean(boolean initial) { value = initial; }

    public boolean get() { return value; }
    public void set(boolean next) { value = next; }
    public boolean getAndSet(boolean next) { boolean old = value; value = next; return old; }
    public boolean compareAndSet(boolean expect, boolean next) {
        if (value != expect) return false;
        value = next;
        return true;
    }
    public String toString() { return String.valueOf(value); }
}
