// 「対応状況」ページの項目。
// status は、JDK 25 と比べた結果（tools/site-check/check.mjs が、実際の結果と合っているか確かめる）
//   ok: 同じ結果になる / diff: 結果が違う / ng: 対応していない（JDK では動くが、コンパイルエラーになる）
export const FEATURE_GROUPS = [
  {
    title: "基本の構文",
    features: [
      {
        id: "compact",
        status: "ok",
        title: "クラスを書かない main",
        note: "Java 25 の Compact Source File",
        code: String.raw`void main() {
    IO.println("Hello");
}
`,
      },
      {
        id: "int-math",
        status: "ok",
        title: "整数の計算とあふれ",
        code: String.raw`void main() {
    IO.println(7 / 2 + " " + -7 % 3);
    IO.println(Integer.MAX_VALUE + 1);
    IO.println(0.1 + 0.2);
}
`,
      },
      {
        id: "char-math",
        status: "ok",
        title: "char の計算",
        code: String.raw`void main() {
    char c = 'A';
    c += 2;
    IO.println(c);
    IO.println(c + 1);
    IO.println((char) (c + 1));
}
`,
      },
      {
        id: "switch-expr",
        status: "ok",
        title: "switch 式と yield",
        code: String.raw`void main() {
    int month = 2;
    int days = switch (month) {
        case 4, 6, 9, 11 -> 30;
        case 2 -> {
            yield 28;
        }
        default -> 31;
    };
    IO.println(days);
}
`,
      },
      {
        id: "label",
        status: "ok",
        title: "ラベル付き break / continue",
        code: String.raw`void main() {
    outer:
    for (int i = 0; i < 3; i++) {
        for (int j = 0; j < 3; j++) {
            if (j == 1) continue outer;
            IO.println(i + "," + j);
        }
    }
}
`,
      },
      {
        id: "text-block-f",
        status: "ok",
        title: "テキストブロック",
        code: String.raw`void main() {
    String s = """
        1行目
          2行目
        """;
    System.out.print(s);
}
`,
      },
      {
        id: "varargs",
        status: "ok",
        title: "可変長引数",
        code: String.raw`int sum(int... values) {
    int total = 0;
    for (int v : values) total += v;
    return total;
}

void main() {
    IO.println(sum() + " " + sum(1, 2, 3));
}
`,
      },
      {
        id: "printf",
        status: "ok",
        title: "printf / String.format",
        code: String.raw`void main() {
    System.out.printf("%5d|%-5s|%05.1f|%,d%n", 42, "ab", 3.14159, 1234567);
}
`,
      },
      {
        id: "buffered-output",
        status: "ok",
        title: "BufferedWriter / PrintWriter",
        code: String.raw`import java.io.*;

void main() throws IOException {
    BufferedWriter out = new BufferedWriter(new OutputStreamWriter(System.out));
    out.write("まとめて表示");
    out.newLine();
    out.flush();

    StringWriter text = new StringWriter();
    try (PrintWriter w = new PrintWriter(text)) {
        w.printf("%02X", 10);
    }
    IO.println(text);
}
`,
      },
    ],
  },
  {
    title: "クラスとオブジェクト",
    features: [
      {
        id: "inherit",
        status: "ok",
        title: "継承・super・@Override",
        code: String.raw`class A {
    String name() { return "A"; }
}

class B extends A {
    @Override
    String name() { return super.name() + "B"; }
}

void main() {
    A a = new B();
    IO.println(a.name());
}
`,
      },
      {
        id: "iface",
        status: "ok",
        title: "interface の default / static メソッド",
        code: String.raw`interface Greeter {
    String name();
    default String greet() { return "Hi, " + name(); }
    static Greeter of(String n) { return () -> n; }
}

void main() {
    IO.println(Greeter.of("Hana").greet());
}
`,
      },
      {
        id: "inner",
        status: "ok",
        title: "内部クラス・匿名クラス",
        code: String.raw`class Outer {
    int x = 10;
    class Inner { int twice() { return x * 2; } }
}

void main() {
    IO.println(new Outer().new Inner().twice());
    Object o = new Object() {
        @Override public String toString() { return "匿名"; }
    };
    IO.println(o);
}
`,
      },
      {
        id: "generic",
        status: "ok",
        title: "ジェネリクス",
        code: String.raw`class Box<T> {
    private final T value;
    Box(T value) { this.value = value; }
    <R> Box<R> map(Function<T, R> f) { return new Box<>(f.apply(value)); }
    T get() { return value; }
}

void main() {
    IO.println(new Box<>("java").map(String::length).get());
}
`,
      },
      {
        id: "enum-f",
        status: "ok",
        title: "enum",
        code: String.raw`enum Size {
    S(100), M(150), L(200);
    final int price;
    Size(int price) { this.price = price; }
}

void main() {
    for (Size s : Size.values()) IO.println(s + " " + s.ordinal() + " " + s.price);
    IO.println(Size.valueOf("M").compareTo(Size.L));
}
`,
      },
      {
        id: "record-f",
        status: "ok",
        title: "record",
        code: String.raw`record Point(int x, int y) {
    Point {
        if (x < 0) throw new IllegalArgumentException("x < 0");
    }
}

void main() {
    var p = new Point(1, 2);
    IO.println(p + " " + p.equals(new Point(1, 2)));
}
`,
      },
      {
        id: "sealed-f",
        status: "ok",
        title: "sealed と switch のパターン",
        code: String.raw`sealed interface Animal permits Dog, Cat {}
record Dog(String name) implements Animal {}
record Cat(String name, int age) implements Animal {}

void main() {
    Animal a = new Cat("タマ", 3);
    IO.println(switch (a) {
        case Dog(var n) -> n;
        case Cat(var n, var age) when age > 10 -> n + "（長寿）";
        case Cat(var n, _) -> n;
    });
}
`,
      },
      {
        id: "instanceof-f",
        status: "ok",
        title: "instanceof のパターン",
        code: String.raw`void main() {
    Object o = "text";
    if (o instanceof String s && s.length() == 4) IO.println(s.toUpperCase());
}
`,
      },
      {
        id: "enum-functional",
        status: "ok",
        title: "関数型インターフェースを実装した enum",
        code: String.raw`import java.util.function.IntBinaryOperator;

enum Op implements IntBinaryOperator {
    ADD { public int applyAsInt(int a, int b) { return a + b; } },
    MUL { public int applyAsInt(int a, int b) { return a * b; } }
}

void main() {
    for (Op op : Op.values()) IO.println(op + " " + op.applyAsInt(3, 4));
    IO.println(IntStream.rangeClosed(1, 5).reduce(1, Op.MUL));
}
`,
      },
      {
        id: "class-token",
        status: "ok",
        title: "Class<T> を受け取るメソッド",
        code: String.raw`<T> List<T> only(Class<T> type, List<Object> values) {
    List<T> found = new ArrayList<>();
    for (Object v : values) {
        if (type.isInstance(v)) found.add(type.cast(v));
    }
    return found;
}

void main() {
    List<Object> values = List.of("a", 1, "bc", 2.5);
    for (String s : only(String.class, values)) IO.println(s + " " + s.length());
}
`,
      },
    ],
  },
  {
    title: "コレクション・ラムダ式・Stream",
    features: [
      {
        id: "list-f",
        status: "ok",
        title: "List / ArrayList",
        code: String.raw`void main() {
    List<Integer> list = new ArrayList<>(List.of(3, 1, 2));
    list.add(5);
    list.remove(Integer.valueOf(1));
    Collections.sort(list);
    IO.println(list + " " + list.indexOf(3));
}
`,
      },
      {
        id: "hashmap",
        status: "ok",
        title: "HashMap の順序",
        note: "JDK と同じ順序で並びます",
        code: String.raw`void main() {
    Map<String, Integer> map = new HashMap<>();
    for (String s : "banana apple cherry date".split(" ")) map.put(s, s.length());
    IO.println(map);
}
`,
      },
      {
        id: "treemap",
        status: "ok",
        title: "TreeMap / TreeSet",
        code: String.raw`void main() {
    var map = new TreeMap<>(Map.of("b", 2, "a", 1, "c", 3));
    IO.println(map.firstKey() + " " + map.headMap("c"));
    IO.println(new TreeSet<>(List.of(5, 1, 3)).ceiling(2));
}
`,
      },
      {
        id: "immutable",
        status: "ok",
        title: "変更できない List",
        code: String.raw`void main() {
    try {
        List.of(1, 2).add(3);
    } catch (UnsupportedOperationException e) {
        IO.println("変更できません: " + e);
    }
}
`,
      },
      {
        id: "cme",
        status: "ok",
        title: "ループ中の削除で起きる例外",
        code: String.raw`void main() {
    List<Integer> list = new ArrayList<>(List.of(1, 2, 3));
    for (int n : list) {
        if (n == 1) list.remove(0);
    }
}
`,
      },
      {
        id: "lambda-f",
        status: "ok",
        title: "ラムダ式とメソッド参照",
        code: String.raw`void main() {
    Function<String, Integer> length = String::length;
    Supplier<List<String>> maker = ArrayList::new;
    IO.println(length.andThen(n -> n * 2).apply("java") + " " + maker.get());
}
`,
      },
      {
        id: "stream-f",
        status: "ok",
        title: "Stream",
        code: String.raw`void main() {
    var words = List.of("java", "wasm", "rust", "go");
    IO.println(words.stream().filter(w -> w.length() == 4).sorted().toList());
    IO.println(words.stream().collect(Collectors.groupingBy(String::length, Collectors.counting())));
    IO.println(IntStream.rangeClosed(1, 5).mapToObj(Integer::toString).collect(Collectors.joining("+")));
}
`,
      },
      {
        id: "optional-f",
        status: "ok",
        title: "Optional",
        code: String.raw`void main() {
    Optional<String> found = Stream.of("a", "bb").filter(s -> s.length() > 1).findFirst();
    IO.println(found + " " + found.map(String::toUpperCase).orElse("なし"));
}
`,
      },
      {
        id: "list-remove",
        status: "ok",
        title: "Integer を渡す List.remove",
        note: "Integer なら値を、int なら番号を指定して取り除く",
        code: String.raw`void main() {
    List<Integer> numbers = new ArrayList<>(List.of(1, 2, 3));
    for (Integer n : List.of(2)) numbers.remove(n);
    IO.println(numbers);
    for (int i : new int[] {0}) numbers.remove(i);
    IO.println(numbers);
}
`,
      },
      {
        id: "object-arg",
        status: "ok",
        title: "違う型の値を探す",
        note: "contains や equals の引数は Object なので、違う型の値も渡せる",
        code: String.raw`void main() {
    List<Integer> numbers = List.of(1, 2, 3);
    Map<String, Integer> ages = Map.of("Aoi", 20);
    IO.println(numbers.contains("1"));
    IO.println(ages.get(20));
    IO.println("1".equals(numbers.get(0)));
}
`,
      },
    ],
  },
  {
    title: "標準ライブラリ",
    features: [
      {
        id: "sb-object",
        status: "ok",
        title: "Object に入れた StringBuilder",
        code: String.raw`void main() {
    Object o = new StringBuilder("a");
    if (o instanceof StringBuilder sb) IO.println(sb.append("b"));
}
`,
      },
      {
        id: "string-f",
        status: "ok",
        title: "String",
        code: String.raw`void main() {
    String s = " Hello, World ";
    IO.println(s.strip().toLowerCase().replace('o', '0') + s.isBlank());
    IO.println("a,b,,c".split(",").length + " " + "abc".compareTo("abd") + " " + "java".chars().sum());
}
`,
      },
      {
        id: "stringbuffer",
        status: "ok",
        title: "StringBuilder / StringBuffer",
        code: String.raw`void main() {
    StringBuffer sb = new StringBuffer("Hello");
    sb.append('!').insert(0, "[").reverse();
    IO.println(sb + " " + sb.length());
}
`,
      },
      {
        id: "math-f",
        status: "ok",
        title: "Math",
        code: String.raw`void main() {
    IO.println(Math.sqrt(2) + " " + Math.round(2.5) + " " + Math.floorMod(-7, 3));
    IO.println(Math.max(1, 2) + " " + Math.abs(-3.5) + " " + Math.pow(2, 10));
}
`,
      },
      {
        id: "random-f",
        status: "ok",
        title: "シードを決めた Random",
        note: "同じシードなら、JDK と同じ数が出ます",
        code: String.raw`import java.util.Random;

void main() {
    Random random = new Random(42);
    for (int i = 0; i < 5; i++) System.out.print(random.nextInt(100) + " ");
    System.out.println();
}
`,
      },
      {
        id: "bigdecimal",
        status: "ok",
        title: "BigDecimal / BigInteger",
        code: String.raw`import java.math.*;

void main() {
    IO.println(new BigDecimal("0.1").add(new BigDecimal("0.2")));
    IO.println(new BigDecimal("10").divide(new BigDecimal("3"), 4, RoundingMode.HALF_UP));
    IO.println(BigInteger.TWO.pow(100));
}
`,
      },
      {
        id: "date-f",
        status: "ok",
        title: "日付と書式",
        code: String.raw`import java.time.*;
import java.time.format.DateTimeFormatter;
import java.time.temporal.ChronoUnit;

void main() {
    LocalDate d = LocalDate.of(2026, 1, 31);
    IO.println(d.plusMonths(1) + " " + d.getDayOfWeek());
    IO.println(d.format(DateTimeFormatter.ofPattern("yyyy年M月d日(E)", Locale.JAPANESE)));
    IO.println(ChronoUnit.DAYS.between(d, LocalDate.of(2026, 12, 25)) + "日");
}
`,
      },
      {
        id: "display-name",
        status: "ok",
        title: "曜日と月の名前",
        code: String.raw`import java.time.*;
import java.time.format.TextStyle;

void main() {
    DayOfWeek day = LocalDate.of(2026, 1, 31).getDayOfWeek();
    IO.println(day.getDisplayName(TextStyle.SHORT, Locale.JAPANESE));
    IO.println(day.getDisplayName(TextStyle.FULL, Locale.US));
    IO.println(Locale.JAPAN + " " + Locale.JAPAN.getLanguage());
}
`,
      },
      {
        id: "localized-date",
        status: "ok",
        title: "地域に合わせた日付",
        note: "既定のロケールは ja_JP です。ホスト側の set_locale で変更できます",
        code: String.raw`import java.time.LocalDate;
import java.time.format.DateTimeFormatter;
import java.time.format.FormatStyle;

void main() {
    LocalDate d = LocalDate.of(2025, 12, 23);
    DateTimeFormatter f = DateTimeFormatter.ofLocalizedDate(FormatStyle.FULL);
    IO.println(d.format(f));
    IO.println(d.format(f.withLocale(Locale.US)));
    IO.println(String.format("%tY/%<tm/%<td %<tA", d));
    IO.println(Locale.getDefault().getDisplayLanguage());
}
`,
      },
      {
        id: "zoned",
        status: "ok",
        title: "タイムゾーン",
        code: String.raw`import java.time.*;
import java.time.format.DateTimeFormatter;

void main() {
    ZonedDateTime tokyo = ZonedDateTime.of(2026, 7, 1, 9, 0, 0, 0, ZoneId.of("Asia/Tokyo"));
    ZonedDateTime newYork = tokyo.withZoneSameInstant(ZoneId.of("America/New_York"));
    IO.println(tokyo);
    IO.println(newYork);
    IO.println(tokyo.format(DateTimeFormatter.ofPattern("yyyy-MM-dd HH:mm z VV xxx")));
}
`,
      },
      {
        id: "locale-number",
        status: "ok",
        title: "地域に合わせた数の表記",
        code: String.raw`import java.text.NumberFormat;

void main() {
    IO.println(String.format(Locale.GERMANY, "%,.2f", 1234567.891));
    IO.println(String.format(Locale.US, "%,.2f", 1234567.891));
    IO.println(NumberFormat.getPercentInstance(Locale.GERMANY).format(0.25));
}
`,
      },
      {
        id: "regex",
        status: "ok",
        title: "正規表現",
        code: String.raw`import java.util.regex.*;

void main() {
    Matcher m = Pattern.compile("(\\w+)@(\\w+)").matcher("a@x, bob@home");
    while (m.find()) IO.println(m.group(1) + " / " + m.group(2));
}
`,
      },
      {
        id: "scanner-f",
        status: "ok",
        title: "Scanner での入力",
        note: "標準入力に「3 4」を渡しています",
        stdin: "3 4\n",
        code: String.raw`import java.util.Scanner;

void main() {
    Scanner sc = new Scanner(System.in);
    int a = sc.nextInt();
    int b = sc.nextInt();
    IO.println(a + " + " + b + " = " + (a + b));
}
`,
      },
      {
        id: "bitset",
        status: "ok",
        title: "BitSet",
        code: String.raw`import java.util.BitSet;

void main() {
    BitSet b = new BitSet();
    b.set(5, 8);
    b.flip(6);
    IO.println(b + " " + b.cardinality());
}
`,
      },
      {
        id: "logger",
        status: "ok",
        title: "Logger（独自の Handler）",
        code: String.raw`import java.util.logging.*;

void main() {
    Logger logger = Logger.getLogger("app");
    logger.setUseParentHandlers(false);
    logger.addHandler(new Handler() {
        @Override public void publish(LogRecord r) { IO.println(r.getLevel() + " " + r.getMessage()); }
        @Override public void flush() {}
        @Override public void close() {}
    });
    logger.info("開始");
    logger.fine("表示されない");
}
`,
      },
      {
        id: "duration-period",
        status: "ok",
        title: "Duration と Period",
        code: String.raw`import java.time.*;

void main() {
    Duration movie = Duration.ofMinutes(95).plusSeconds(30);
    IO.println(movie + " " + movie.toHours() + "時間" + movie.toMinutesPart() + "分");
    IO.println(movie.compareTo(Duration.ofHours(2)) < 0);
    Period p = Period.between(LocalDate.of(2024, 1, 31), LocalDate.of(2025, 3, 15));
    IO.println(p + " " + p.toTotalMonths());
}
`,
      },
      {
        id: "files",
        status: "ok",
        title: "ファイルの読み書き（メモリー上の仮想ファイル）",
        code: String.raw`import java.io.IOException;
import java.nio.file.*;

void main() throws IOException {
    Path path = Path.of("memo.txt");
    Files.writeString(path, "メモ");
    IO.println(Files.readString(path));
}
`,
      },
    ],
  },
  {
    title: "例外",
    features: [
      {
        id: "try-f",
        status: "ok",
        title: "try-catch-finally",
        code: String.raw`void main() {
    try {
        Integer.parseInt("abc");
    } catch (NumberFormatException e) {
        IO.println(e.getMessage());
    } finally {
        IO.println("finally");
    }
}
`,
      },
      {
        id: "uncaught-zero",
        status: "ok",
        title: "0 で割る",
        note: "捕まえていない例外は、実行時エラーとして表示します",
        code: String.raw`void main() {
    int zero = 0;
    IO.println(10 / zero);
}
`,
      },
      {
        id: "uncaught-index",
        status: "ok",
        title: "配列の範囲外",
        code: String.raw`void main() {
    int[] a = new int[3];
    a[3] = 1;
}
`,
      },
      {
        id: "uncaught-null",
        status: "ok",
        title: "null のメソッド呼び出し",
        code: String.raw`void main() {
    String s = null;
    IO.println(s.length());
}
`,
      },
      {
        id: "uncaught-custom",
        status: "ok",
        title: "自作の例外",
        code: String.raw`class AgeException extends RuntimeException {
    AgeException(int age) { super("年齢が正しくありません: " + age); }
}

void main() {
    throw new AgeException(-1);
}
`,
      },
      {
        id: "deep-foreach",
        status: "ok",
        title: "forEach の中からの深い再帰",
        code: String.raw`List<List<Integer>> graph = new ArrayList<>();
boolean[] seen = new boolean[2000];
int count = 0;

void visit(int v) {
    seen[v] = true;
    count++;
    graph.get(v).forEach(next -> {
        if (!seen[next]) visit(next);
    });
}

void main() {
    for (int i = 0; i < 2000; i++) {
        graph.add(i < 1999 ? List.of(i + 1) : List.of());
    }
    visit(0);
    IO.println(count);
}
`,
      },
      {
        id: "deep-record",
        status: "ok",
        title: "深く入れ子にした record の比較",
        code: String.raw`record Node(int value, Node next) {}

Node make(int length) {
    Node head = null;
    for (int i = 0; i < length; i++) head = new Node(i, head);
    return head;
}

void main() {
    IO.println(make(3000).equals(make(3000)));
    IO.println(make(3000).equals(make(3001)));
}
`,
      },
      {
        id: "stack-overflow",
        status: "ok",
        title: "終わらない再帰",
        code: String.raw`int f(int n) { return f(n + 1); }

void main() {
    try {
        f(0);
    } catch (StackOverflowError e) {
        IO.println("StackOverflowError");
    }
}
`,
      },
      {
        id: "print-stack",
        status: "ok",
        title: "printStackTrace",
        note: "JDK が続けて表示する「at Main.main(…)」の行は、Demitasse では表示しません（JDK 側の表示からも省いています）",
        code: String.raw`void main() {
    try {
        throw new IllegalStateException("失敗");
    } catch (IllegalStateException e) {
        e.printStackTrace();
    }
}
`,
      },
      {
        id: "exc-format",
        status: "ok",
        title: "組み合わせられない書式",
        code: String.raw`void main() {
    IO.println(String.format("%.2d", 5));
}
`,
      },
    ],
  },
  {
    title: "コンパイルエラー",
    note: "文章は違いますが、同じコードをエラーにします。",
    features: [
      {
        id: "ce-type",
        status: "ok",
        title: "型が合わない",
        code: String.raw`void main() {
    int n = "abc";
}
`,
      },
      {
        id: "ce-semicolon",
        status: "ok",
        title: "セミコロンがない",
        code: String.raw`void main() {
    int n = 1
    IO.println(n);
}
`,
      },
      {
        id: "ce-undefined",
        status: "ok",
        title: "宣言していない変数",
        code: String.raw`void main() {
    IO.println(total);
}
`,
      },
      {
        id: "ce-init",
        status: "ok",
        title: "値を入れていない変数",
        code: String.raw`void main() {
    int n;
    if (Math.random() < 0.5) n = 1;
    IO.println(n);
}
`,
      },
      {
        id: "ce-final",
        status: "ok",
        title: "final 変数への代入",
        code: String.raw`void main() {
    final int MAX = 10;
    MAX = 20;
}
`,
      },
      {
        id: "ce-return",
        status: "ok",
        title: "return がない",
        code: String.raw`int sign(int n) {
    if (n > 0) return 1;
    if (n <= 0) return -1;
}

void main() {
    IO.println(sign(3));
}
`,
      },
      {
        id: "ce-unreachable",
        status: "ok",
        title: "実行されない文",
        code: String.raw`void main() {
    while (true) {
    }
    IO.println("ここには来ない");
}
`,
      },
      {
        id: "ce-checked",
        status: "ok",
        title: "処理していない検査例外",
        code: String.raw`void load() throws Exception {
    throw new Exception("失敗");
}

class Loader {
    void run() {
        throw new Exception("失敗");
    }
}

void main() {
    IO.println("ok");
}
`,
      },
      {
        id: "ce-private",
        status: "ok",
        title: "private フィールドの参照",
        code: String.raw`public class Main {
    public static void main(String[] args) {
        System.out.println(new Account().balance);
    }
}

class Account {
    private int balance = 100;
}
`,
      },
      {
        id: "ce-abstract",
        status: "ok",
        title: "抽象メソッドの実装もれ",
        code: String.raw`interface Shape { double area(); }

class Square implements Shape {}

void main() {
    IO.println(new Square());
}
`,
      },
      {
        id: "ce-switch",
        status: "ok",
        title: "switch の書きもれ",
        code: String.raw`enum Color { RED, GREEN, BLUE }

void main() {
    Color c = Color.RED;
    int n = switch (c) {
        case RED -> 1;
        case GREEN -> 2;
    };
}
`,
      },
      {
        id: "ce-long-int",
        status: "ok",
        title: "long を int に入れる",
        note: "ChronoUnit.between の戻り値は long",
        code: String.raw`import java.time.LocalDate;
import java.time.temporal.ChronoUnit;

void main() {
    int days = ChronoUnit.DAYS.between(LocalDate.of(2025, 1, 1), LocalDate.of(2025, 2, 1));
    IO.println(days);
}
`,
      },
      {
        id: "ce-bound",
        status: "ok",
        title: "型パラメータの上限",
        code: String.raw`<T extends Number> double half(T n) {
    return 1;
}

void main() {
    IO.println(half("文字列"));
}
`,
      },
      {
        id: "ce-infer",
        status: "ok",
        title: "Optional の型",
        code: String.raw`void main() {
    Optional<String> o = Optional.of(1);
    IO.println(o.isPresent());
}
`,
      },
      {
        id: "ce-forward",
        status: "ok",
        title: "後ろで宣言したフィールドの参照",
        code: String.raw`public class Main {
    static int a = b + 1;
    static int b = 1;

    public static void main(String[] args) {
        System.out.println(a);
    }
}
`,
      },
    ],
  },
  {
    title: "結果が違うもの",
    note: "JDK 25 と違う結果になります。ほとんどは、学習用途では影響が小さいため、そのままにしているものです。",
    features: [
      {
        id: "diff-limit",
        status: "diff",
        title: "長いくり返し",
        note: "無限ループでブラウザが止まらないように、100万ステップで停止します。プレイグラウンドの「最大ステップ」で増やせます",
        code: String.raw`void main() {
    long sum = 0;
    for (int i = 0; i < 3_000_000; i++) sum += i;
    IO.println(sum);
}
`,
      },
      {
        id: "diff-arraystore",
        status: "diff",
        title: "配列に違う型を入れる",
        code: String.raw`void main() {
    Object[] a = new String[1];
    a[0] = 1;
    IO.println(a[0]);
}
`,
      },
      {
        id: "diff-sbclass",
        status: "diff",
        title: "StringBuffer の getClass()",
        code: String.raw`void main() {
    IO.println(new StringBuffer("a").getClass().getSimpleName());
}
`,
      },
      {
        id: "diff-infer",
        status: "diff",
        title: "型パラメータに合わない引数",
        note: "JDK ではコンパイルエラーになりますが、Demitasse では通ります",
        code: String.raw`<T> T replace(T value, List<T> list) {
    return list.set(0, value);
}

void main() {
    String s = "文字列";
    List<Integer> numbers = new ArrayList<>(List.of(1));
    int old = replace(s, numbers);
    IO.println(old);
}
`,
      },
    ],
  },
  {
    title: "対応していないもの",
    note: "Demitasse ではコンパイルエラーになります。",
    features: [
      {
        id: "ng-thread",
        status: "ng",
        title: "スレッド（今後も対応しません）",
        code: String.raw`void main() {
    Thread t = new Thread(() -> IO.println("別のスレッド"));
    t.start();
}
`,
      },
      {
        id: "ng-executor",
        status: "ng",
        title: "ExecutorService",
        code: String.raw`import java.util.concurrent.*;

void main() {
    try (ExecutorService pool = Executors.newFixedThreadPool(2)) {
        pool.submit(() -> IO.println("実行"));
    }
}
`,
      },
      {
        id: "ng-url",
        status: "ng",
        title: "ネットワーク（java.net。今後も対応しません）",
        code: String.raw`import java.net.URI;

void main() {
    IO.println(URI.create("https://example.com/a").getHost());
}
`,
      },
      {
        id: "ng-swing",
        status: "ng",
        title: "GUI（Swing）",
        code: String.raw`import javax.swing.DefaultListModel;

void main() {
    var model = new DefaultListModel<String>();
    model.addElement("項目");
    IO.println(model.getSize());
}
`,
      },
      {
        id: "ng-reflection",
        status: "ng",
        title: "リフレクション",
        code: String.raw`void main() throws ClassNotFoundException {
    IO.println(Class.forName("java.lang.String").getSimpleName());
}
`,
      },
      {
        id: "ng-date",
        status: "ng",
        title: "古い日付のクラス",
        note: "java.time（LocalDate など）を使ってください",
        code: String.raw`import java.util.Date;

void main() {
    IO.println(new Date(0).getTime());
}
`,
      },
      {
        id: "ng-enumeration",
        status: "ng",
        title: "Enumeration",
        note: "Iterator を使ってください",
        code: String.raw`import java.util.*;

void main() {
    Enumeration<Integer> e = new Vector<>(List.of(1, 2)).elements();
    while (e.hasMoreElements()) IO.println(e.nextElement());
}
`,
      },
      {
        id: "ng-gather",
        status: "ng",
        title: "Stream の gather / mapMulti",
        code: String.raw`void main() {
    Stream.of(1, 2, 3, 4).gather(Gatherers.windowFixed(2)).forEach(IO::println);
}
`,
      },
      {
        id: "ng-stacktrace",
        status: "ng",
        title: "getStackTrace",
        code: String.raw`void main() {
    IO.println(new Exception().getStackTrace().length > 0);
}
`,
      },
      {
        id: "ng-abstractlist",
        status: "ng",
        title: "AbstractList の継承",
        code: String.raw`class Squares extends AbstractList<Integer> {
    @Override public Integer get(int i) { return i * i; }
    @Override public int size() { return 4; }
}

void main() {
    IO.println(new Squares());
}
`,
      },
    ],
  },
];
