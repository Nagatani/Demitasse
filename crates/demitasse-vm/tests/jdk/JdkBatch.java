import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.OutputStream;
import java.io.PrintStream;
import java.lang.reflect.Method;
import java.lang.reflect.Modifier;
import java.net.URI;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.List;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.Executors;
import javax.tools.DiagnosticCollector;
import javax.tools.FileObject;
import javax.tools.ForwardingJavaFileManager;
import javax.tools.JavaCompiler;
import javax.tools.JavaFileManager;
import javax.tools.JavaFileObject;
import javax.tools.SimpleJavaFileObject;
import javax.tools.ToolProvider;

/**
 * jdk_differential.rs のケースを、1つの JVM でまとめてコンパイル・実行する（JVM の起動を減らすため）。
 *
 * 使い方: java JdkBatch.java <フォルダー> <並行数>
 * フォルダーの「名前.java」ごとに、次のどちらかを書く。どちらも書かなかったものは、呼び出し側が個別の JVM で調べる。
 * - 名前.out: 実行できたときの標準出力
 * - 名前.err: コンパイルエラーの内容
 */
class JdkBatch {
    static final JavaCompiler COMPILER = ToolProvider.getSystemJavaCompiler();
    static final long STACK_SIZE = 16L << 20;
    /** 並行して動くケースの標準出力を分ける。ケースが作ったスレッドにも引き継ぐ */
    static final InheritableThreadLocal<PrintStream> CASE_OUT = new InheritableThreadLocal<>();

    record Compiled(Map<String, ByteArrayOutputStream> classes, String errors) {}

    static class Source extends SimpleJavaFileObject {
        final String code;

        Source(String code) {
            super(URI.create("string:///Main.java"), Kind.SOURCE);
            this.code = code;
        }

        @Override
        public CharSequence getCharContent(boolean ignoreEncodingErrors) {
            return code;
        }
    }

    static class ClassFile extends SimpleJavaFileObject {
        final ByteArrayOutputStream bytes;

        ClassFile(String name, ByteArrayOutputStream bytes) {
            super(URI.create("mem:///" + name.replace('.', '/') + ".class"), Kind.CLASS);
            this.bytes = bytes;
        }

        @Override
        public OutputStream openOutputStream() {
            return bytes;
        }
    }

    static class CaseLoader extends ClassLoader {
        final Map<String, ByteArrayOutputStream> classes;

        CaseLoader(Map<String, ByteArrayOutputStream> classes) {
            super(ClassLoader.getPlatformClassLoader());
            this.classes = classes;
        }

        @Override
        protected Class<?> findClass(String name) throws ClassNotFoundException {
            var file = classes.get(name);
            if (file == null) throw new ClassNotFoundException(name);
            byte[] bytes = file.toByteArray();
            return defineClass(name, bytes, 0, bytes.length);
        }
    }

    /** 書き込みを、動いているケースの出力先へ回す */
    static class CaseOutput extends OutputStream {
        @Override
        public void write(int b) {
            var out = CASE_OUT.get();
            if (out != null) out.write(b);
        }

        @Override
        public void write(byte[] bytes, int offset, int length) {
            var out = CASE_OUT.get();
            if (out != null) out.write(bytes, offset, length);
        }

        @Override
        public void close() {
            // ケースが System.out を閉じても、ほかのケースの出力は止めない
        }
    }

    static class SharedOut extends PrintStream {
        SharedOut() {
            super(new CaseOutput(), true, StandardCharsets.UTF_8);
        }

        @Override
        public void close() {
            var out = CASE_OUT.get();
            if (out != null) out.close();
        }
    }

    static Compiled compile(String code) throws IOException {
        var classes = new ConcurrentHashMap<String, ByteArrayOutputStream>();
        var diagnostics = new DiagnosticCollector<JavaFileObject>();
        try (var standard = COMPILER.getStandardFileManager(null, null, StandardCharsets.UTF_8);
                var files = new ForwardingJavaFileManager<JavaFileManager>(standard) {
                    @Override
                    public JavaFileObject getJavaFileForOutput(Location l, String name, JavaFileObject.Kind k, FileObject f) {
                        return new ClassFile(name, classes.computeIfAbsent(name, n -> new ByteArrayOutputStream()));
                    }
                }) {
            var options = List.of("-proc:none", "-Xlint:none");
            boolean ok = COMPILER.getTask(null, files, diagnostics, options, null, List.of(new Source(code))).call();
            return new Compiled(classes, ok ? null : diagnostics.getDiagnostics().toString());
        }
    }

    /** java コマンドと同じように main を呼ぶ */
    static void callMain(Map<String, ByteArrayOutputStream> classes) throws ReflectiveOperationException {
        Class<?> main = new CaseLoader(classes).loadClass("Main");
        Method method;
        Object[] args = {new String[0]};
        try {
            method = main.getDeclaredMethod("main", String[].class);
        } catch (NoSuchMethodException e) {
            method = main.getDeclaredMethod("main");
            args = new Object[0];
        }
        method.setAccessible(true);
        Object self = null;
        if (!Modifier.isStatic(method.getModifiers())) {
            var constructor = main.getDeclaredConstructor();
            constructor.setAccessible(true);
            self = constructor.newInstance();
        }
        method.invoke(self, args);
    }

    /** 標準出力を返す。例外で終わったら null */
    static byte[] run(Map<String, ByteArrayOutputStream> classes) throws InterruptedException {
        var bytes = new ByteArrayOutputStream();
        var finished = new boolean[1];
        var thread = new Thread(null, () -> {
            CASE_OUT.set(new PrintStream(bytes, true, StandardCharsets.UTF_8));
            try {
                callMain(classes);
                finished[0] = true;
            } catch (Throwable e) {
                // 個別の JVM で調べ直して、そこで報告する
            }
        }, "main", STACK_SIZE);
        thread.start();
        thread.join();
        return finished[0] ? bytes.toByteArray() : null;
    }

    static void check(Path source) {
        String name = source.getFileName().toString().replace(".java", "");
        try {
            var compiled = compile(Files.readString(source));
            if (compiled.errors() != null) {
                Files.writeString(source.resolveSibling(name + ".err"), compiled.errors());
                return;
            }
            byte[] output = run(compiled.classes());
            if (output != null) Files.write(source.resolveSibling(name + ".out"), output);
        } catch (Exception | Error e) {
            // 結果を書かなければ、個別の JVM で調べ直す
        }
    }

    public static void main(String[] args) throws Exception {
        List<Path> sources;
        try (var files = Files.list(Path.of(args[0]))) {
            sources = files.filter(f -> f.toString().endsWith(".java")).sorted().toList();
        }
        System.setOut(new SharedOut());
        // javac も深い再帰をするので、スタックを大きくする
        try (var pool = Executors.newFixedThreadPool(Integer.parseInt(args[1]), r -> new Thread(null, r, "worker", STACK_SIZE))) {
            for (Path source : sources) pool.submit(() -> check(source));
        }
        // ケースが作ったスレッドが残っていても終わる
        System.exit(0);
    }
}
