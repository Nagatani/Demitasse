import module java.base;

interface OpenOption {}

interface CopyOption {}

enum StandardOpenOption implements OpenOption {
    READ, WRITE, APPEND, TRUNCATE_EXISTING, CREATE, CREATE_NEW, DELETE_ON_CLOSE, SPARSE, SYNC, DSYNC
}

enum StandardCopyOption implements CopyOption { REPLACE_EXISTING, COPY_ATTRIBUTES, ATOMIC_MOVE }

/** メモリー上のファイルかフォルダー */
class __ExtraFileNode {
    /** 書いた内容。フォルダーなら `null` */
    final ByteArrayOutputStream written;
    /** 消さずに先頭から上書きしているときの、元の内容 */
    private byte[] old = new byte[0];

    __ExtraFileNode(boolean isFolder) { written = isFolder ? null : new ByteArrayOutputStream(); }

    byte[] content() {
        byte[] bytes = written.toByteArray();
        if (bytes.length >= old.length) return bytes;
        byte[] all = Arrays.copyOf(old, old.length);
        System.arraycopy(bytes, 0, all, 0, bytes.length);
        return all;
    }

    /** 元の内容を残したまま、先頭から上書きする */
    void rewind() {
        old = content();
        written.reset();
    }

    void clear() {
        old = new byte[0];
        written.reset();
    }

    /** 終わりに書き足せるようにする */
    void seekToEnd() {
        byte[] all = content();
        clear();
        written.writeBytes(all);
    }
}

/** メモリー上のファイルの表。本物のファイルは読み書きしない */
class __ExtraFileStore {
    static final String HOME = "/work";
    static final String TEMP = "/tmp";
    /** 正規化した絶対パスから引く */
    private static final TreeMap<String, __ExtraFileNode> NODES = new TreeMap<>();

    static {
        for (String folder : List.of("/", HOME, TEMP)) NODES.put(folder, new __ExtraFileNode(true));
        // 実行前に、VM を使う側が置いたファイル
        for (int i = 0; __HostFiles.path(i) != null; i++) {
            String path = __HostFiles.path(i);
            for (int end = path.indexOf('/', 1); end > 0; end = path.indexOf('/', end + 1)) {
                NODES.putIfAbsent(path.substring(0, end), new __ExtraFileNode(true));
            }
            add(path, false).written.writeBytes(__HostFiles.content(i));
        }
    }

    static String key(String path) {
        String full = path.startsWith("/") ? path : HOME + "/" + path;
        List<String> names = new ArrayList<>();
        for (String name : full.split("/")) {
            if (name.equals("..")) {
                if (!names.isEmpty()) names.removeLast();
            } else if (!name.isEmpty() && !name.equals(".")) {
                names.add(name);
            }
        }
        return "/" + String.join("/", names);
    }

    private static String parentOf(String key) { return key.substring(0, Math.max(1, key.lastIndexOf('/'))); }

    static __ExtraFileNode find(String path) { return NODES.get(key(path)); }

    static boolean isFolder(String path) {
        __ExtraFileNode node = find(path);
        return node != null && node.written == null;
    }

    static boolean isFile(String path) {
        __ExtraFileNode node = find(path);
        return node != null && node.written != null;
    }

    /** 新しく作れない理由。作れるなら `null` */
    static String problem(String path) {
        String parent = parentOf(key(path));
        if (isFolder(parent)) return null;
        return isFile(parent) ? "Not a directory" : "No such file or directory";
    }

    static __ExtraFileNode add(String path, boolean isFolder) {
        __ExtraFileNode node = new __ExtraFileNode(isFolder);
        NODES.put(key(path), node);
        return node;
    }

    static void remove(String path) { NODES.remove(key(path)); }

    /** フォルダーの中にあるものの名前 */
    static List<String> names(String path) {
        String prefix = key(path).equals("/") ? "/" : key(path) + "/";
        List<String> names = new ArrayList<>();
        for (String key : NODES.tailMap(prefix, false).keySet()) {
            if (!key.startsWith(prefix)) break;
            if (key.indexOf('/', prefix.length()) < 0) names.add(key.substring(prefix.length()));
        }
        return names;
    }

    static void rename(String from, String to) {
        String source = key(from);
        String target = key(to);
        if (source.equals(target)) return;
        for (String key : new ArrayList<>(NODES.tailMap(source, true).keySet())) {
            if (key.equals(source) || key.startsWith(source + "/")) NODES.put(target + key.substring(source.length()), NODES.remove(key));
        }
    }

    // ===== java.io の形の例外を投げるもの =====

    static InputStream input(String path) throws FileNotFoundException {
        if (!path.isEmpty() && isFolder(path)) throw new FileNotFoundException(path + " (Is a directory)");
        if (path.isEmpty() || !isFile(path)) {
            String problem = problem(path);
            throw new FileNotFoundException(path + " (" + (problem == null ? "No such file or directory" : problem) + ")");
        }
        return new ByteArrayInputStream(find(path).content());
    }

    static InputStream input(File file) throws FileNotFoundException { return input(file.getPath()); }

    static OutputStream output(String path, boolean append) throws FileNotFoundException {
        if (!path.isEmpty() && isFolder(path)) throw new FileNotFoundException(path + " (Is a directory)");
        __ExtraFileNode node = path.isEmpty() ? null : find(path);
        if (node == null) {
            String problem = path.isEmpty() ? "No such file or directory" : problem(path);
            if (problem != null) throw new FileNotFoundException(path + " (" + problem + ")");
            node = add(path, false);
        }
        if (append) node.seekToEnd();
        else node.clear();
        return node.written;
    }

    static OutputStream output(String path) throws FileNotFoundException { return output(path, false); }
    static OutputStream output(File file) throws FileNotFoundException { return output(file.getPath(), false); }
    static OutputStream output(File file, boolean append) throws FileNotFoundException { return output(file.getPath(), append); }

    static InputStreamReader reader(String path) throws FileNotFoundException { return new InputStreamReader(input(path)); }
    static InputStreamReader reader(File file) throws FileNotFoundException { return new InputStreamReader(input(file)); }
    static InputStreamReader reader(String path, Charset charset) throws IOException { return new InputStreamReader(input(path), charset); }
    static InputStreamReader reader(File file, Charset charset) throws IOException { return new InputStreamReader(input(file), charset); }

    static OutputStreamWriter writer(String path) throws IOException { return new OutputStreamWriter(output(path)); }
    static OutputStreamWriter writer(File file) throws IOException { return new OutputStreamWriter(output(file)); }
    static OutputStreamWriter writer(String path, boolean append) throws IOException { return new OutputStreamWriter(output(path, append)); }
    static OutputStreamWriter writer(File file, boolean append) throws IOException { return new OutputStreamWriter(output(file, append)); }
    static OutputStreamWriter writer(String path, Charset charset) throws IOException { return new OutputStreamWriter(output(path), charset); }
    static OutputStreamWriter writer(File file, Charset charset) throws IOException { return new OutputStreamWriter(output(file), charset); }
    static OutputStreamWriter writer(String path, Charset charset, boolean append) throws IOException {
        return new OutputStreamWriter(output(path, append), charset);
    }
    static OutputStreamWriter writer(File file, Charset charset, boolean append) throws IOException {
        return new OutputStreamWriter(output(file, append), charset);
    }

    static PrintWriter printWriter(String path) throws FileNotFoundException { return new PrintWriter(output(path)); }
    static PrintWriter printWriter(File file) throws FileNotFoundException { return new PrintWriter(output(file)); }
    static PrintWriter printWriter(String path, Charset charset) throws IOException { return new PrintWriter(output(path), false, charset); }
    static PrintWriter printWriter(File file, Charset charset) throws IOException { return new PrintWriter(output(file), false, charset); }
    static PrintWriter printWriter(String path, String charset) throws FileNotFoundException, UnsupportedEncodingException {
        return new PrintWriter(new OutputStreamWriter(output(path), charset));
    }
    static PrintWriter printWriter(File file, String charset) throws FileNotFoundException, UnsupportedEncodingException {
        return printWriter(file.getPath(), charset);
    }
    static PrintStream printStream(String path) throws FileNotFoundException { return new PrintStream(output(path)); }
    static PrintStream printStream(File file) throws FileNotFoundException { return new PrintStream(output(file)); }

    static Scanner scanner(File file) throws FileNotFoundException { return new Scanner(input(file)); }
    static Scanner scanner(Path path) throws IOException { return new Scanner(Files.newInputStream(path)); }
}

final class Path implements Comparable<Path> {
    private final String text;

    private Path(String text) { this.text = text; }

    public static Path of(String first, String... more) {
        StringBuilder all = new StringBuilder(first);
        for (String part : more) {
            if (part.isEmpty()) continue;
            if (!all.isEmpty()) all.append('/');
            all.append(part);
        }
        String text = all.toString();
        while (text.contains("//")) text = text.replace("//", "/");
        return new Path(text.length() > 1 && text.endsWith("/") ? text.substring(0, text.length() - 1) : text);
    }

    private List<String> names() {
        if (text.equals("/")) return List.of();
        return List.of((isAbsolute() ? text.substring(1) : text).split("/", -1));
    }

    private static Path join(boolean isAbsolute, List<String> names) { return new Path((isAbsolute ? "/" : "") + String.join("/", names)); }

    public boolean isAbsolute() { return text.startsWith("/"); }
    public Path getRoot() { return isAbsolute() ? new Path("/") : null; }
    public Path getFileName() { return text.equals("/") ? null : new Path(text.substring(text.lastIndexOf('/') + 1)); }

    public Path getParent() {
        int end = text.lastIndexOf('/');
        if (end < 0 || text.equals("/")) return null;
        return new Path(text.substring(0, Math.max(1, end)));
    }

    public int getNameCount() { return names().size(); }

    public Path getName(int index) {
        List<String> names = names();
        if (index < 0 || index >= names.size()) throw new IllegalArgumentException();
        return new Path(names.get(index));
    }

    public Path subpath(int from, int to) {
        List<String> names = names();
        if (from < 0 || to > names.size() || from >= to) throw new IllegalArgumentException();
        return join(false, names.subList(from, to));
    }

    public Path resolve(String other) { return resolve(Path.of(other)); }

    public Path resolve(Path other) {
        if (other.isAbsolute() || text.isEmpty()) return other;
        return other.text.isEmpty() ? this : Path.of(text, other.text);
    }

    public Path resolveSibling(String other) { return resolveSibling(Path.of(other)); }

    public Path resolveSibling(Path other) {
        Path parent = getParent();
        return parent == null ? other : parent.resolve(other);
    }

    public Path normalize() {
        List<String> names = new ArrayList<>();
        for (String name : names()) {
            if (name.equals(".")) continue;
            if (name.equals("..") && !names.isEmpty() && !names.getLast().equals("..")) names.removeLast();
            else if (!name.equals("..") || !isAbsolute()) names.add(name);
        }
        return join(isAbsolute(), names);
    }

    public Path relativize(Path other) {
        if (isAbsolute() != other.isAbsolute()) throw new IllegalArgumentException("'other' is different type of Path");
        if (text.isEmpty()) return other;
        List<String> from = names();
        List<String> to = other.names();
        int same = 0;
        while (same < from.size() && same < to.size() && from.get(same).equals(to.get(same))) same++;
        List<String> names = new ArrayList<>(Collections.nCopies(from.size() - same, ".."));
        names.addAll(to.subList(same, to.size()));
        return join(false, names);
    }

    public Path toAbsolutePath() { return isAbsolute() ? this : Path.of(__ExtraFileStore.HOME, text); }

    public boolean startsWith(String other) { return startsWith(Path.of(other)); }
    public boolean startsWith(Path other) {
        List<String> names = names();
        List<String> head = other.names();
        return isAbsolute() == other.isAbsolute() && head.size() <= names.size() && names.subList(0, head.size()).equals(head);
    }

    public boolean endsWith(String other) { return endsWith(Path.of(other)); }
    public boolean endsWith(Path other) {
        if (other.isAbsolute()) return equals(other);
        List<String> names = names();
        List<String> tail = other.names();
        return tail.size() <= names.size() && names.subList(names.size() - tail.size(), names.size()).equals(tail);
    }

    public File toFile() { return new File(text); }

    @Override public int compareTo(Path other) { return text.compareTo(other.text); }
    @Override public boolean equals(Object other) { return other instanceof Path p && text.equals(p.text); }
    @Override public int hashCode() { return text.hashCode(); }
    @Override public String toString() { return text; }
}

final class Paths {
    private Paths() {}
    public static Path get(String first, String... more) { return Path.of(first, more); }
}

class File implements Comparable<File> {
    public static final String separator = "/";
    public static final char separatorChar = '/';
    public static final String pathSeparator = ":";

    private final String path;

    public File(String path) { this.path = Path.of(path).toString(); }
    public File(String parent, String child) { this.path = parent == null ? Path.of(child).toString() : Path.of(parent, child).toString(); }
    public File(File parent, String child) { this(parent == null ? null : parent.path, child); }

    public static File createTempFile(String prefix, String suffix) throws IOException { return Files.createTempFile(prefix, suffix).toFile(); }

    public String getPath() { return path; }
    public String getName() { return path.substring(path.lastIndexOf('/') + 1); }
    public String getParent() {
        Path parent = toPath().getParent();
        return parent == null ? null : parent.toString();
    }
    public File getParentFile() { return getParent() == null ? null : new File(getParent()); }
    public boolean isAbsolute() { return path.startsWith("/"); }
    public String getAbsolutePath() { return toPath().toAbsolutePath().toString(); }
    public File getAbsoluteFile() { return new File(getAbsolutePath()); }
    public String getCanonicalPath() throws IOException { return __ExtraFileStore.key(path); }

    public boolean exists() { return __ExtraFileStore.find(path) != null; }
    public boolean isFile() { return __ExtraFileStore.isFile(path); }
    public boolean isDirectory() { return __ExtraFileStore.isFolder(path); }
    public boolean isHidden() { return getName().startsWith("."); }
    public boolean canRead() { return exists(); }
    public boolean canWrite() { return exists(); }
    public long length() { return isFile() ? __ExtraFileStore.find(path).content().length : 0; }

    public boolean createNewFile() throws IOException {
        if (path.isEmpty()) throw new IOException("No such file or directory");
        if (exists()) return false;
        String problem = __ExtraFileStore.problem(path);
        if (problem != null) throw new IOException(problem);
        __ExtraFileStore.add(path, false);
        return true;
    }

    public boolean mkdir() {
        if (path.isEmpty() || exists() || __ExtraFileStore.problem(path) != null) return false;
        __ExtraFileStore.add(path, true);
        return true;
    }

    public boolean mkdirs() {
        if (path.isEmpty() || exists()) return false;
        File parent = getAbsoluteFile().getParentFile();
        if (parent != null && !parent.exists()) parent.mkdirs();
        return mkdir();
    }

    public boolean delete() {
        if (!exists() || isDirectory() && !__ExtraFileStore.names(path).isEmpty()) return false;
        __ExtraFileStore.remove(path);
        return true;
    }

    public void deleteOnExit() {}

    public boolean renameTo(File target) {
        if (!exists() || target.isDirectory() || __ExtraFileStore.problem(target.path) != null) return false;
        __ExtraFileStore.rename(path, target.path);
        return true;
    }

    public String[] list() { return isDirectory() ? __ExtraFileStore.names(path).toArray(new String[0]) : null; }

    public File[] listFiles() {
        String[] names = list();
        if (names == null) return null;
        File[] files = new File[names.length];
        for (int i = 0; i < names.length; i++) files[i] = new File(this, names[i]);
        return files;
    }

    public Path toPath() { return Path.of(path); }

    @Override public int compareTo(File other) { return path.compareTo(other.path); }
    @Override public boolean equals(Object other) { return other instanceof File f && path.equals(f.path); }
    @Override public int hashCode() { return path.hashCode() ^ 1234321; }
    @Override public String toString() { return path; }
}

final class Files {
    private static int temporary = 0;

    private Files() {}

    private static __ExtraFileNode existing(Path path) throws IOException {
        __ExtraFileNode node = __ExtraFileStore.find(path.toString());
        if (node != null) return node;
        if ("Not a directory".equals(__ExtraFileStore.problem(path.toString()))) throw new FileSystemException(path + ": Not a directory");
        throw new NoSuchFileException(path.toString());
    }

    private static byte[] contentOf(Path path) throws IOException {
        __ExtraFileNode node = existing(path);
        if (node.written == null) throw new IOException("Is a directory");
        return node.content();
    }

    private static void checkParent(Path path) throws IOException {
        String problem = __ExtraFileStore.problem(path.toString());
        if (problem == null) return;
        if (problem.equals("Not a directory")) throw new FileSystemException(path + ": Not a directory");
        throw new NoSuchFileException(path.toString());
    }

    private static OutputStream open(Path path, OpenOption[] options) throws IOException {
        List<OpenOption> given = List.of(options);
        boolean isDefault = given.isEmpty();
        boolean append = given.contains(StandardOpenOption.APPEND);
        if (given.contains(StandardOpenOption.READ)) throw new IllegalArgumentException("READ not allowed");
        if (append && given.contains(StandardOpenOption.TRUNCATE_EXISTING)) {
            throw new IllegalArgumentException("APPEND + TRUNCATE_EXISTING not allowed");
        }
        __ExtraFileNode node = __ExtraFileStore.find(path.toString());
        if (node != null && given.contains(StandardOpenOption.CREATE_NEW)) throw new FileAlreadyExistsException(path.toString());
        if (node == null) {
            checkParent(path);
            boolean creates = isDefault || given.contains(StandardOpenOption.CREATE) || given.contains(StandardOpenOption.CREATE_NEW);
            if (!creates) throw new NoSuchFileException(path.toString());
            node = __ExtraFileStore.add(path.toString(), false);
        }
        if (node.written == null) throw new FileSystemException(path + ": Is a directory");
        if (append) node.seekToEnd();
        else if (isDefault || given.contains(StandardOpenOption.TRUNCATE_EXISTING)) node.clear();
        else node.rewind();
        return node.written;
    }

    /** 文字コードに合わないバイトがあれば、例外にする */
    private static String decode(byte[] bytes, Charset charset) throws IOException {
        String text = new String(bytes, charset);
        boolean isUtf16 = charset.name().startsWith("UTF-16");
        if (!isUtf16 && !Arrays.equals(text.getBytes(charset), bytes)) throw new MalformedInputException("Input length = 1");
        return text;
    }

    public static boolean exists(Path path) { return __ExtraFileStore.find(path.toString()) != null; }
    public static boolean notExists(Path path) { return !exists(path); }
    public static boolean isDirectory(Path path) { return __ExtraFileStore.isFolder(path.toString()); }
    public static boolean isRegularFile(Path path) { return __ExtraFileStore.isFile(path.toString()); }
    public static boolean isReadable(Path path) { return exists(path); }
    public static boolean isWritable(Path path) { return exists(path); }
    public static boolean isSameFile(Path a, Path b) throws IOException { return a.equals(b) || existing(a) == existing(b); }
    public static long size(Path path) throws IOException {
        __ExtraFileNode node = existing(path);
        return node.written == null ? 0 : node.content().length;
    }

    public static String readString(Path path) throws IOException { return readString(path, StandardCharsets.UTF_8); }
    public static String readString(Path path, Charset charset) throws IOException { return decode(contentOf(path), charset); }
    public static byte[] readAllBytes(Path path) throws IOException { return contentOf(path); }
    public static List<String> readAllLines(Path path) throws IOException { return readAllLines(path, StandardCharsets.UTF_8); }
    public static List<String> readAllLines(Path path, Charset charset) throws IOException {
        List<String> lines = new ArrayList<>();
        BufferedReader reader = newBufferedReader(path, charset);
        for (String line = reader.readLine(); line != null; line = reader.readLine()) lines.add(line);
        return lines;
    }
    public static Stream<String> lines(Path path) throws IOException { return readAllLines(path).stream(); }
    public static Stream<String> lines(Path path, Charset charset) throws IOException { return readAllLines(path, charset).stream(); }

    public static Path writeString(Path path, CharSequence text, OpenOption... options) throws IOException {
        return write(path, text.toString().getBytes(StandardCharsets.UTF_8), options);
    }
    public static Path writeString(Path path, CharSequence text, Charset charset, OpenOption... options) throws IOException {
        return write(path, text.toString().getBytes(charset), options);
    }
    // `StringBuilder` は `CharSequence` 型の引数に渡せないので、別に用意する
    public static Path writeString(Path path, StringBuilder text, OpenOption... options) throws IOException {
        return writeString(path, text.toString(), options);
    }
    public static Path writeString(Path path, StringBuilder text, Charset charset, OpenOption... options) throws IOException {
        return writeString(path, text.toString(), charset, options);
    }
    public static Path write(Path path, byte[] bytes, OpenOption... options) throws IOException {
        open(path, options).write(bytes);
        return path;
    }
    public static Path write(Path path, Collection<? extends CharSequence> lines, OpenOption... options) throws IOException {
        return write(path, lines, StandardCharsets.UTF_8, options);
    }
    public static Path write(Path path, Collection<? extends CharSequence> lines, Charset charset, OpenOption... options) throws IOException {
        StringBuilder text = new StringBuilder();
        for (CharSequence line : lines) text.append(line).append('\n');
        return write(path, text.toString().getBytes(charset), options);
    }

    public static BufferedReader newBufferedReader(Path path) throws IOException { return newBufferedReader(path, StandardCharsets.UTF_8); }
    public static BufferedReader newBufferedReader(Path path, Charset charset) throws IOException {
        byte[] bytes = contentOf(path);
        decode(bytes, charset);
        return new BufferedReader(new InputStreamReader(new ByteArrayInputStream(bytes), charset));
    }
    public static BufferedWriter newBufferedWriter(Path path, OpenOption... options) throws IOException {
        return newBufferedWriter(path, StandardCharsets.UTF_8, options);
    }
    public static BufferedWriter newBufferedWriter(Path path, Charset charset, OpenOption... options) throws IOException {
        return new BufferedWriter(new OutputStreamWriter(open(path, options), charset));
    }
    public static InputStream newInputStream(Path path, OpenOption... options) throws IOException {
        return new ByteArrayInputStream(contentOf(path));
    }
    public static OutputStream newOutputStream(Path path, OpenOption... options) throws IOException { return open(path, options); }

    public static Path createFile(Path path) throws IOException {
        if (exists(path)) throw new FileAlreadyExistsException(path.toString());
        checkParent(path);
        __ExtraFileStore.add(path.toString(), false);
        return path;
    }
    public static Path createDirectory(Path path) throws IOException {
        if (exists(path)) throw new FileAlreadyExistsException(path.toString());
        checkParent(path);
        __ExtraFileStore.add(path.toString(), true);
        return path;
    }
    public static Path createDirectories(Path path) throws IOException {
        if (isDirectory(path)) return path;
        if (exists(path)) throw new FileAlreadyExistsException(path.toString());
        Path parent = path.toAbsolutePath().normalize().getParent();
        if (parent != null && !isDirectory(parent)) createDirectories(parent);
        return createDirectory(path);
    }

    private static Path temporary(Path folder, String prefix, String suffix, boolean isFolder) throws IOException {
        String number = String.valueOf(1000000000000000000L + ++temporary * 7919L);
        Path path = folder.resolve((prefix == null ? "" : prefix) + number + suffix);
        return isFolder ? createDirectory(path) : createFile(path);
    }
    public static Path createTempFile(String prefix, String suffix) throws IOException {
        return createTempFile(Path.of(__ExtraFileStore.TEMP), prefix, suffix);
    }
    public static Path createTempFile(Path folder, String prefix, String suffix) throws IOException {
        return temporary(folder, prefix, suffix == null ? ".tmp" : suffix, false);
    }
    public static Path createTempDirectory(String prefix) throws IOException { return createTempDirectory(Path.of(__ExtraFileStore.TEMP), prefix); }
    public static Path createTempDirectory(Path folder, String prefix) throws IOException { return temporary(folder, prefix, "", true); }

    public static void delete(Path path) throws IOException {
        existing(path);
        if (isDirectory(path) && !__ExtraFileStore.names(path.toString()).isEmpty()) throw new DirectoryNotEmptyException(path.toString());
        __ExtraFileStore.remove(path.toString());
    }
    public static boolean deleteIfExists(Path path) throws IOException {
        if (notExists(path)) return false;
        delete(path);
        return true;
    }

    /** コピーや移動の先を空ける */
    private static void makeRoom(Path target, CopyOption[] options) throws IOException {
        if (exists(target)) {
            if (!List.of(options).contains(StandardCopyOption.REPLACE_EXISTING)) throw new FileAlreadyExistsException(target.toString());
            delete(target);
        }
        checkParent(target);
    }
    public static Path copy(Path source, Path target, CopyOption... options) throws IOException {
        __ExtraFileNode node = existing(source);
        if (exists(target) && isSameFile(source, target)) return target;
        makeRoom(target, options);
        if (node.written == null) return createDirectory(target);
        return write(target, node.content());
    }
    public static long copy(InputStream source, Path target, CopyOption... options) throws IOException {
        makeRoom(target, options);
        byte[] bytes = source.readAllBytes();
        write(target, bytes);
        return bytes.length;
    }
    public static long copy(Path source, OutputStream target) throws IOException {
        byte[] bytes = contentOf(source);
        target.write(bytes);
        return bytes.length;
    }
    public static Path move(Path source, Path target, CopyOption... options) throws IOException {
        existing(source);
        if (exists(target) && isSameFile(source, target)) return target;
        makeRoom(target, options);
        __ExtraFileStore.rename(source.toString(), target.toString());
        return target;
    }

    public static Stream<Path> list(Path folder) throws IOException {
        existing(folder);
        if (!isDirectory(folder)) throw new NotDirectoryException(folder.toString());
        List<Path> paths = new ArrayList<>();
        for (String name : __ExtraFileStore.names(folder.toString())) paths.add(folder.resolve(name));
        return paths.stream();
    }
    private static void collect(Path path, int depth, List<Path> found) {
        found.add(path);
        if (depth == 0 || !isDirectory(path)) return;
        for (String name : __ExtraFileStore.names(path.toString())) collect(path.resolve(name), depth - 1, found);
    }
    public static Stream<Path> walk(Path start) throws IOException { return walk(start, Integer.MAX_VALUE); }
    public static Stream<Path> walk(Path start, int maxDepth) throws IOException {
        if (maxDepth < 0) throw new IllegalArgumentException("'maxDepth' is negative");
        existing(start);
        List<Path> found = new ArrayList<>();
        collect(start, maxDepth, found);
        return found.stream();
    }
}
