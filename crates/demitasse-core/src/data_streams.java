import module java.base;

class DataOutputStream implements Closeable {
    private final OutputStream out;
    private int count = 0;

    public DataOutputStream(OutputStream out) { this.out = out; }

    public void write(int value) throws IOException {
        out.write(value);
        count++;
    }
    public void write(byte[] bytes) throws IOException { write(bytes, 0, bytes.length); }
    public void write(byte[] bytes, int from, int length) throws IOException {
        out.write(bytes, from, length);
        count += length;
    }
    public void writeByte(int value) throws IOException { write(value); }
    public void writeBoolean(boolean value) throws IOException { write(value ? 1 : 0); }
    public void writeShort(int value) throws IOException {
        write(value >> 8);
        write(value);
    }
    public void writeChar(int value) throws IOException { writeShort(value); }
    public void writeInt(int value) throws IOException {
        writeShort(value >> 16);
        writeShort(value);
    }
    public void writeLong(long value) throws IOException {
        writeInt((int) (value >> 32));
        writeInt((int) value);
    }
    public void writeFloat(float value) throws IOException { writeInt(Float.floatToIntBits(value)); }
    public void writeDouble(double value) throws IOException { writeLong(Double.doubleToLongBits(value)); }
    public void writeBytes(String text) throws IOException {
        for (int i = 0; i < text.length(); i++) write(text.charAt(i));
    }
    public void writeChars(String text) throws IOException {
        for (int i = 0; i < text.length(); i++) writeChar(text.charAt(i));
    }
    /** 長さと、1文字ずつ UTF-8 の形にしたもの（`\0` は2バイト） */
    public void writeUTF(String text) throws IOException {
        int length = 0;
        for (int i = 0; i < text.length(); i++) {
            int c = text.charAt(i);
            length += c >= 1 && c < 0x80 ? 1 : c < 0x800 ? 2 : 3;
        }
        if (length > 65535) throw new IOException("encoded string too long: " + length + " bytes");
        writeShort(length);
        for (int i = 0; i < text.length(); i++) {
            int c = text.charAt(i);
            if (c >= 1 && c < 0x80) {
                write(c);
            } else if (c < 0x800) {
                write(0xc0 | c >> 6);
                write(0x80 | c & 0x3f);
            } else {
                write(0xe0 | c >> 12);
                write(0x80 | c >> 6 & 0x3f);
                write(0x80 | c & 0x3f);
            }
        }
    }
    public int size() { return count; }
    public void flush() throws IOException { out.flush(); }
    @Override public void close() throws IOException { out.close(); }
}

class DataInputStream implements Closeable {
    private final InputStream in;

    public DataInputStream(InputStream in) { this.in = in; }

    private int next() throws IOException {
        int value = in.read();
        if (value < 0) throw new EOFException();
        return value;
    }

    public int read() throws IOException { return in.read(); }
    public int read(byte[] bytes) throws IOException { return in.read(bytes); }
    public int read(byte[] bytes, int from, int length) throws IOException { return in.read(bytes, from, length); }
    public byte[] readAllBytes() throws IOException { return in.readAllBytes(); }
    public void readFully(byte[] bytes) throws IOException {
        for (int i = 0; i < bytes.length; i++) bytes[i] = readByte();
    }
    public int available() throws IOException { return in.available(); }
    public int skipBytes(int count) throws IOException { return (int) in.skip(count); }
    public byte readByte() throws IOException { return (byte) next(); }
    public int readUnsignedByte() throws IOException { return next(); }
    public boolean readBoolean() throws IOException { return next() != 0; }
    public int readUnsignedShort() throws IOException {
        int high = next();
        return high << 8 | next();
    }
    public short readShort() throws IOException { return (short) readUnsignedShort(); }
    public char readChar() throws IOException { return (char) readUnsignedShort(); }
    public int readInt() throws IOException {
        int high = readUnsignedShort();
        return high << 16 | readUnsignedShort();
    }
    public long readLong() throws IOException {
        long high = readInt();
        return high << 32 | readInt() & 0xffffffffL;
    }
    public float readFloat() throws IOException { return Float.intBitsToFloat(readInt()); }
    public double readDouble() throws IOException { return Double.longBitsToDouble(readLong()); }
    public String readUTF() throws IOException {
        int left = readUnsignedShort();
        // 2つの `char` で1文字になるものがあるので、まとめてから文字列にする
        char[] text = new char[left];
        int length = 0;
        while (left > 0) {
            int a = next();
            if (a < 0x80) {
                text[length++] = (char) a;
                left--;
            } else if (a < 0xe0) {
                text[length++] = (char) ((a & 0x1f) << 6 | next() & 0x3f);
                left -= 2;
            } else {
                int b = next() & 0x3f;
                text[length++] = (char) ((a & 0x0f) << 12 | b << 6 | next() & 0x3f);
                left -= 3;
            }
        }
        return new String(text, 0, length);
    }
    @Override public void close() throws IOException { in.close(); }
}
