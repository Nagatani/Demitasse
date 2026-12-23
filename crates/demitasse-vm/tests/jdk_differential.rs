//! JDK 25 Differential Testing & Static-Check Positive/Negative Pair Suite.
//!
//! 目的:
//! 1. 「JDK 25 では通る正しいコード」を Demitasse が誤ってコンパイルエラーにする後退（False Positive）を防ぐ。
//! 2. 「JDK 25 でコンパイルエラーになる不正なコード」を Demitasse が通してしまう漏れ（False Negative）を防ぐ。
//! 3. 実行結果の標準出力が本物の JDK 25 と 1 文字も違わず一致することを自動検証する。
//!
//! ローカルまたは CI に `javac` / `java` が存在すれば実機 JDK 25 と突き合わせます。
//! CI では `DEMITASSE_REQUIRE_JDK=1` を設定し、JDK が無い場合は失敗扱いにします。

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use demitasse_core::compile;
use demitasse_vm::{Vm, VmConfig, VmOutcome};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

fn has_jdk() -> bool {
    Command::new("javac")
        .arg("-version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn require_jdk_or_check() -> bool {
    let available = has_jdk();
    if std::env::var("DEMITASSE_REQUIRE_JDK").ok().as_deref() == Some("1") {
        assert!(
            available,
            "DEMITASSE_REQUIRE_JDK=1 が設定されていますが javac が見つかりません"
        );
    }
    available
}

struct TempJdkDir(PathBuf);

impl TempJdkDir {
    fn new(prefix: &str) -> Self {
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "demitasse_jdk_diff_{}_{}_{}",
            prefix,
            std::process::id(),
            id
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("一時ディレクトリの作成に失敗しました");
        Self(dir)
    }
}

impl Drop for TempJdkDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn jdk_compile_and_run(source: &str) -> Result<String, String> {
    let tmp = TempJdkDir::new("run");
    let java_path = tmp.0.join("Main.java");
    fs::write(&java_path, source).expect("Main.java の書き込みに失敗しました");

    // 並行して動く JVM が性能情報のファイルを取り合うと、標準出力に警告が混ざるので、使わせない
    let comp = Command::new("javac")
        .arg("-J-XX:-UsePerfData")
        .arg("-encoding")
        .arg("UTF-8")
        .arg(&java_path)
        .current_dir(&tmp.0)
        .output()
        .expect("javac の起動に失敗しました");

    if !comp.status.success() {
        return Err(String::from_utf8_lossy(&comp.stderr).to_string());
    }

    let run = Command::new("java")
        .arg("-XX:-UsePerfData")
        // 既定の大きさは環境によって違うので、深い再帰のケースのために大きくする
        .arg("-Xss16m")
        // Demitasse の既定のロケールに合わせる
        .args(["-Duser.language=ja", "-Duser.country=JP"])
        .arg("-cp")
        .arg(&tmp.0)
        .arg("Main")
        .current_dir(&tmp.0)
        .output()
        .expect("java の起動に失敗しました");

    if !run.status.success() {
        return Err(format!(
            "java 実行エラー (exit={:?}): {}",
            run.status.code(),
            String::from_utf8_lossy(&run.stderr)
        ));
    }

    Ok(String::from_utf8_lossy(&run.stdout).to_string())
}

fn demitasse_compile_and_run(source: &str) -> Result<String, String> {
    let program = compile(source).map_err(|diags| {
        diags
            .iter()
            .map(|d| d.to_string())
            .collect::<Vec<_>>()
            .join("\n")
    })?;
    let mut vm = Vm::new(program, VmConfig::default());
    match vm.run() {
        VmOutcome::Finished { .. } => Ok(vm.output().to_string()),
        other => Err(format!("Demitasse 実行失敗: {:?}", other)),
    }
}

struct PositiveCase {
    name: &'static str,
    source: &'static str,
    expected_output: &'static str,
}

struct NegativeCase {
    name: &'static str,
    source: &'static str,
}

/// 正常系コーパス:
/// すべて JDK 25 でも Demitasse でもコンパイル・実行に成功し、標準出力が完全一致しなければならない。
const POSITIVE_CASES: &[PositiveCase] = &[
    PositiveCase {
        name: "private_access_same_top_level_class_and_nestmates",
        source: r#"
public class Main {
    private static int k = 7;
    private int x = 3;
    private int secret() { return x * 2; }
    static class In {
        private int z = 5;
        private int g(Main m) { return k + m.x + m.secret(); }
    }
    public static void main(String[] args) {
        Main m = new Main();
        In in = new In();
        System.out.println(m.x + "," + in.z + "," + in.g(m));
    }
}
"#,
        expected_output: "3,5,16\n",
    },
    PositiveCase {
        name: "definite_assignment_infinite_loops_and_switch",
        source: r#"
void main() {
    int a;
    while (true) { a = 3; break; }

    int b;
    int i = 0;
    while (true) {
        i++;
        if (i > 2) { b = i * 10; break; }
    }

    int c;
    for (;;) { c = 7; break; }

    int d;
    do { d = 9; } while (false);

    int e;
    int k = 1;
    while (true) {
        switch (k) {
            case 1: break;
        }
        e = 42;
        break;
    }

    int f;
    if (k == 1) { f = 100; } else { f = 200; }

    IO.println(a + "," + b + "," + c + "," + d + "," + e + "," + f);
}
"#,
        expected_output: "3,30,7,9,42,100\n",
    },
    PositiveCase {
        name: "for_loop_comma_init_and_update",
        source: r#"
void main() {
    int s = 0;
    for (int i = 0, j = 5; i < j; i++, j--) {
        s += i * 10 + j;
    }
    int a, b;
    int p = 0;
    for (a = 1, b = 4; a < b; a++, b--) {
        p += a * b;
    }
    IO.println(s + "," + p);
}
"#,
        expected_output: "42,10\n",
    },
    PositiveCase {
        name: "natural_sort_compareto_and_collection_tostring",
        source: r#"
import java.util.*;
class P implements Comparable<P> {
    int v;
    P(int v) { this.v = v; }
    public int compareTo(P o) { return v - o.v; }
    public String toString() { return "P(" + v + ")"; }
}
enum E { A, B, C }
void main() {
    List<P> l = new ArrayList<>(List.of(new P(3), new P(1), new P(2)));
    Collections.sort(l);
    IO.println(l);
    IO.println(Collections.max(l).v + "," + Collections.min(l).v);

    List<String> s = new ArrayList<>(List.of("b", "c", "a"));
    s.sort(null);
    IO.println(s);

    Map<E, Integer> tm = new TreeMap<>();
    tm.put(E.C, 3); tm.put(E.A, 1); tm.put(E.B, 2);
    IO.println(tm);
    IO.println(List.of(E.values()));
}
"#,
        expected_output: "[P(1), P(2), P(3)]\n3,1\n[a, b, c]\n{A=1, B=2, C=3}\n[A, B, C]\n",
    },
    PositiveCase {
        name: "priority_queue_and_treemap_treeset_navigation",
        source: r#"
import java.util.*;
record Item(String n) {}
void main() {
    PriorityQueue<String> pq = new PriorityQueue<>();
    pq.add("b"); pq.add("a");
    IO.println(pq.poll() + pq.poll());

    PriorityQueue<Item> q = new PriorityQueue<>(Comparator.comparing(Item::n));
    q.add(new Item("z")); q.add(new Item("m"));
    IO.println(q.poll().n());

    PriorityQueue<int[]> p = new PriorityQueue<>(Comparator.comparingInt(a -> a[0]));
    p.add(new int[]{8, 1}); p.add(new int[]{3, 7});
    IO.println(p.poll()[0]);

    TreeMap<Integer, String> m = new TreeMap<>();
    m.put(1, "a"); m.put(3, "c"); m.put(2, "b");
    IO.println(m.descendingMap());
    var e = m.pollFirstEntry();
    IO.println(e.getKey() + "=" + e.getValue() + "," + m.lastEntry().getKey());

    TreeSet<Integer> ts = new TreeSet<>(List.of(3, 1, 2));
    IO.println(ts.descendingSet() + "," + ts.pollLast());
}
"#,
        expected_output: "ab\nm\n3\n{3=c, 2=b, 1=a}\n1=a,3\n[3, 2, 1],3\n",
    },
    PositiveCase {
        name: "functional_collections_and_diamond_inference",
        source: r#"
import java.util.*;
import java.util.function.*;
class Box<T> {
    T v;
    Box(T v) { this.v = v; }
    <R> Box<R> map(Function<T, R> f) { return new Box<>(f.apply(v)); }
}
void main() {
    List<Runnable> rs = new ArrayList<>();
    rs.add(() -> IO.println("run"));
    for (Runnable r : rs) r.run();

    List<Supplier<String>> sups = new ArrayList<>();
    sups.add(() -> "ok");
    IO.println(sups.get(0).get());

    List<Function<Integer, Integer>> fs = List.of(x -> x + 1);
    IO.println(fs.get(0).apply(41));

    IO.println(new Box<>(5).map(x -> x * 2).v);
}
"#,
        expected_output: "run\nok\n42\n10\n",
    },
    PositiveCase {
        name: "multi_catch_and_switch_exhaustiveness",
        source: r#"
enum Color { RED, GREEN, BLUE }
void main() {
    try { Integer.parseInt("x"); }
    catch (ArithmeticException | NumberFormatException e) { IO.println("mc1"); }

    try { int[] a = new int[1]; int x = a[5]; }
    catch (ArithmeticException | NullPointerException | ArrayIndexOutOfBoundsException e) { IO.println("mc2"); }

    Color c = Color.GREEN;
    int code = switch (c) {
        case RED -> 1;
        case GREEN -> 2;
        case BLUE -> 3;
    };
    IO.println(code);
}
"#,
        expected_output: "mc1\nmc2\n2\n",
    },
    PositiveCase {
        name: "streams_radix_tokenizer_and_class_names",
        source: r#"
import java.util.*;
import java.util.stream.*;
class P {}
public class Main {
    public static void main(String[] args) {
        System.out.println(IntStream.empty().count());
        System.out.println(Stream.iterate(1, i -> i * 2).limit(4).toList());
        System.out.println(Integer.parseInt("ff", 16) + "," + Integer.toString(255, 16));
        StringTokenizer st = new StringTokenizer("a,b;c", ",;");
        System.out.println(st.nextToken() + "|" + st.nextToken() + "|" + st.nextToken());
        P p = new P();
        System.out.println(p.getClass().getName() + "," + p.toString().startsWith("P@"));
        int[] a = {1, 2};
        System.out.println(a.toString().startsWith("[I@"));
    }
}
"#,
        expected_output: "0\n[1, 2, 4, 8]\n255,ff\na|b|c\nP,true\ntrue\n",
    },
    PositiveCase {
        name: "issue76_finally_return_break_continue_and_exception",
        source: r#"
static int f1() {
    try { return 1; }
    finally { IO.println("finally1"); }
}
static int f2() {
    try { return 1; }
    finally { return 2; }
}
void main() {
    IO.println(f1());
    IO.println(f2());
    for (int i = 0; i < 2; i++) {
        try {
            if (i == 0) continue;
            break;
        } finally {
            IO.println("fin" + i);
        }
    }
    try {
        try { throw new RuntimeException(); }
        finally { IO.println("finEx"); }
    } catch (RuntimeException e) {
        IO.println("caught");
    }
}
"#,
        expected_output: "finally1\n1\n2\nfin0\nfin1\nfinEx\ncaught\n",
    },
    PositiveCase {
        name: "issue76_user_equals_hashcode_in_collections",
        source: r#"
import java.util.*;
class P {
    int x;
    P(int x) { this.x = x; }
    public boolean equals(Object o) { return o instanceof P p && p.x == x; }
    public int hashCode() { return x; }
}
record R(int x) {}
void main() {
    Set<P> s = new HashSet<>(); s.add(new P(1)); s.add(new P(1));
    IO.println(s.size());
    List<P> l = new ArrayList<>(); l.add(new P(1));
    IO.println(l.contains(new P(1)) + " " + l.indexOf(new P(1)) + " " + l.remove(new P(1)));
    Map<P, Integer> m = new HashMap<>(); m.put(new P(1), 1); m.put(new P(1), 2);
    IO.println(m.size() + " " + m.get(new P(1)));
    IO.println(List.of(new P(1), new P(1)).stream().distinct().count());
    IO.println(Objects.equals(new P(2), new P(2)));
    IO.println(List.of(new R(1)).contains(new R(1)));
}
"#,
        expected_output: "1\ntrue 0 true\n1 2\n1\ntrue\ntrue\n",
    },
    PositiveCase {
        name: "issue76_char_byte_short_compound_assign_twr_cause_lambda_default_misc",
        source: r#"
import java.util.*;
class Res implements AutoCloseable {
    public void close() { IO.println("close"); }
}
interface G {
    String name();
    default String hi() { return "hi " + name(); }
}
void main() {
    char c = 'a'; c += 2; IO.println(c);
    char[] cs = "abc".toCharArray(); cs[0]++; cs[1] += 1;
    IO.println(new String(cs));
    byte b = 10; b += 120; IO.println(b);
    short s = 1; s *= 1000; s *= 100; IO.println(s);

    try (Res r = new Res()) { throw new RuntimeException("x"); }
    catch (RuntimeException e) { IO.println("caught"); }

    Exception ex = new RuntimeException("w", new IllegalArgumentException("in"));
    IO.println(ex.getMessage() + " " + ex.getCause().getMessage());
    try {
        try { Integer.parseInt("z"); }
        catch (NumberFormatException e) { throw new IllegalStateException("wrap", e); }
    } catch (IllegalStateException e) {
        IO.println(e.getCause().getClass().getSimpleName());
    }

    G g = () -> "x";
    IO.println(g.hi());

    List<Number> nums = List.of(1, 2.5);
    IO.println(nums);
    IO.println(false ? 'a' : 98);
    double[] da = new double[0];
    String[] sa = new String[2];
    IO.println(da.toString().startsWith("[D@") + " " + sa.toString().startsWith("[Ljava.lang.String;@"));
}
"#,
        expected_output: "c\nbcc\n-126\n-31072\nclose\ncaught\nw in\nNumberFormatException\nhi x\n[1, 2.5]\nb\ntrue true\n",
    },
    PositiveCase {
        name: "issue77_user_class_shadowing_stdlib_and_init_blocks",
        source: r#"
class Stack {
    int n;
    { n = 10; }
    void push(int v) { n += v; }
}
class Queue {
    int v;
    Queue(int v) { this.v = v; }
}
public class Main {
    static int[] t = new int[5];
    static { for (int i = 0; i < 5; i++) t[i] = i * i; }
    public static void main(String[] a) {
        Stack s = new Stack();
        s.push(3);
        Queue q = new Queue(9);
        System.out.println(s.n + "," + q.v + "," + t[4]);
    }
}
"#,
        expected_output: "13,9,16\n",
    },
    PositiveCase {
        name: "issue77_bitwise_shift_compound_assign_generics_nested_lists_overloads_stdlib",
        source: r#"
import java.util.*;
class A { static String s() { return "A"; } }
class B extends A { static String s() { return "B"; } }
record Rec(int v) {}
static class StaticC { int v = 5; }
class NonStaticC { int v = 7; }
static Rec makeRec() { return new Rec(3); }
static StaticC makeStatic() { return new StaticC(); }
NonStaticC makeNonStatic() { return new NonStaticC(); }
static <T> T id(T x) { return x; }
static String ov(int x) { return "int:" + x; }
static String ov(Integer x) { return "Integer:" + x; }
void main() {
    int x = 1;
    x <<= 3; x >>= 1; x |= 8; x &= 12; x ^= 1; x >>>= 1;
    IO.println(x);

    IO.println(id(3) + id(4));
    IO.println(Collections.max(List.of(1, 5)) + 1);

    var m = Map.of(1, "one");
    for (var e : m.entrySet()) IO.println(e.getKey() + e.getValue());
    for (Map.Entry<Integer, String> e : m.entrySet()) IO.println(e.getKey() + 1);

    Map<String, List<Integer>> g = new HashMap<>();
    g.computeIfAbsent("a", k -> new ArrayList<>()).add(1);
    IO.println(g);

    List<List<Integer>> adj = new ArrayList<>();
    adj.add(new ArrayList<>());
    adj.get(0).add(42);
    List<List<Integer>> g2 = List.of(List.of(1, 2), List.of(3));
    IO.println(adj + " " + g2);

    Integer boxed = 10;
    IO.println(ov(5) + " " + ov(boxed) + " " + A.s() + B.s());

    StringBuilder sb = new StringBuilder("abcde");
    sb.setCharAt(1, 'X');
    sb.replace(2, 4, "YZ");
    IO.println(sb.toString());

    List<String> li = new ArrayList<>(List.of("a", "b"));
    ListIterator<String> it = li.listIterator();
    IO.println(it.next() + "," + it.hasPrevious() + "," + it.previous());

    IO.println(Math.rint(2.5) + "," + Integer.numberOfTrailingZeros(8) + "," + Long.numberOfTrailingZeros(16L));
    IO.println(makeRec().v() + "," + makeStatic().v + "," + makeNonStatic().v);
}
"#,
        expected_output: "6\n7\n6\n1one\n2\n{a=[1]}\n[[42]] [[1, 2], [3]]\nint:5 Integer:10 AB\naXYZe\na,true,a\n2.0,3,4\n3,5,7\n",
    },
    PositiveCase {
        name: "issue80_views_groupingby_lazy_clinit_enum_valueof_and_arrays",
        source: r#"
import java.util.*;
import java.util.stream.*;
class LazyA {
    static { IO.println("static A"); }
    static int v = 1;
}
enum Dir { N, S }
void main() {
    Map<String, Integer> m = new HashMap<>(Map.of("a", 1, "b", 2, "c", 3));
    m.keySet().removeIf(k -> k.equals("b"));
    m.values().removeIf(v -> v == 3);
    m.entrySet().removeIf(e -> e.getValue() > 5);
    IO.println(m);

    List<Integer> l = new ArrayList<>(List.of(1, 2, 3, 4));
    l.subList(1, 3).clear();
    IO.println(l);

    IO.println(Stream.of("b", "a", "ab").collect(Collectors.groupingBy(s -> s.charAt(0), TreeMap::new, Collectors.counting())));
    IO.println(Stream.of("a", "ab", "b").collect(Collectors.groupingBy(String::length, Collectors.mapping(String::toUpperCase, Collectors.toList()))));

    IO.println("start");
    IO.println(LazyA.v);

    try { Dir.valueOf("X"); }
    catch (IllegalArgumentException e) { IO.println(e.getMessage().startsWith("No enum constant ") && e.getMessage().endsWith("Dir.X")); }

    IO.println(String.valueOf(new double[0]).startsWith("[D@"));
    IO.println(("" + new long[0]).startsWith("[J@"));
    IO.println(("" + new char[0][0]).startsWith("[[C@"));
    IO.println(("" + new boolean[0]).startsWith("[Z@"));
}
"#,
        expected_output: "{a=1}\n[1, 4]\n{a=2, b=1}\n{1=[A, B], 2=[AB]}\nstart\nstatic A\n1\ntrue\ntrue\ntrue\ntrue\ntrue\n",
    },
    PositiveCase {
        name: "issue81_generics_functional_map_compute_deque_and_stdlib",
        source: r#"
import java.util.*;
import java.util.function.*;

class P { int v = 42; }
P instP = new P();
static class MyEx extends RuntimeException { MyEx(String m) { super(m); } }
static void throwStatic() { throw new MyEx("ok"); }

static <T extends Comparable<T>> T mx(T a, T b) { return a.compareTo(b) >= 0 ? a : b; }
interface Stack<T> { void push(T t); T pop(); }
class AS<T> implements Stack<T> {
    List<T> data = new ArrayList<>();
    public void push(T t) { data.add(t); }
    public T pop() { return data.remove(data.size() - 1); }
}
interface Tr<T> {
    T ap(T x);
    default Tr<T> twice() { return x -> ap(ap(x)); }
}
static double sum(List<? extends Number> xs) {
    double s = 0;
    for (Number n : xs) s += n.doubleValue();
    return s;
}
record S(String name, int age) {}
record Pair<A, B>(A a, B b) {
    static <A, B> Pair<A, B> of(A a, B b) { return new Pair<>(a, b); }
}

void main() {
    IO.println(instP.v);
    try { throwStatic(); } catch (MyEx e) { IO.println(e.getMessage()); }

    IO.println((mx(3, 7) + 1) + "," + (mx(3, 7) + mx(2, 5)));

    Stack<Integer> st = new AS<>();
    st.push(10); st.push(20);
    int total = st.pop() + st.pop();
    IO.println(total);

    Tr<Integer> inc = x -> x + 1;
    IO.println(inc.twice().ap(5));

    Function<Integer, Integer> f = x -> x * 2;
    IO.println(f.andThen(x -> x + 1).compose((Integer x) -> x - 1).apply(5));

    Map<Integer, Integer> c = new HashMap<>();
    c.compute(5, (k, v) -> v == null ? 1 : v + 1);
    c.compute(5, (k, v) -> v == null ? 1 : v + 1);
    Map<String, Integer> m = new HashMap<>(Map.of("a", 1));
    m.computeIfPresent("a", (k, v) -> v + 10);
    m.computeIfPresent("b", (k, v) -> v + 10);
    IO.println(c.get(5) + "," + m);

    IO.println(sum(List.of(1, 2.5)));

    Deque<String> dq = new ArrayDeque<>();
    dq.offerFirst("b");
    dq.offerFirst("a");
    dq.offerLast("c");
    StringBuilder rev = new StringBuilder();
    Iterator<String> dit = dq.descendingIterator();
    while (dit.hasNext()) rev.append(dit.next());
    IO.println(rev.toString());

    List<S> ss = new ArrayList<>(List.of(new S("a", 20), new S("b", 30), new S("c", 10)));
    ss.sort(Comparator.comparing(S::age, Comparator.reverseOrder()));
    IO.println(ss.get(0).name() + "," + ss.get(2).name());

    IO.println("a1b2c".chars().filter(Character::isLetter).count() + "," + Character.isAlphabetic('a'));

    IO.println(Math.abs(-5L) + "," + Math.addExact(3, 4) + "," + Math.multiplyExact(3L, 4L));
    try { Math.addExact(Integer.MAX_VALUE, 1); } catch (ArithmeticException e) { IO.println("add_ovf"); }
    try { Math.multiplyExact(100000, 100000); } catch (ArithmeticException e) { IO.println("mul_ovf"); }
    IO.println(Integer.toUnsignedString(-1) + "," + Long.toUnsignedString(-1L));

    IO.println("a\nb".indent(2).replace("\n", "\\n"));
    IO.println("  a\n b".indent(-1).replace("\n", "\\n"));

    var pair = Pair.of("x", 9);
    IO.println(pair.a() + ":" + pair.b());
}
"#,
        expected_output: "42\nok\n8,12\n30\n7\n9\n2,{a=11}\n3.5\ncba\nb,c\n3,true\n5,7,12\nadd_ovf\nmul_ovf\n4294967295,18446744073709551615\n  a\\n  b\\n\n a\\nb\\n\nx:9\n",
    },
    PositiveCase {
        name: "issue98_assign_and_update_semantics",
        source: r#"
import java.util.Arrays;

class C {
    int c;
    static int s;
    char ch = 'a';
    byte b = 127;
    void run() {
        IO.println(c++ + " " + ++c + " " + c-- + " " + --c + " " + s++ + " " + ++s);
        IO.println(ch++ + " " + ch);
        b++;
        IO.println(b);
        this.c++;
        IO.println(this.c++ + c);
    }
}
class P {
    int x;
    P(int x) { this.x = x; }
    @Override public boolean equals(Object o) {
        if (o == null || getClass() != o.getClass()) return false;
        return x == ((P) o).x;
    }
}
int f(int n) { IO.println("f" + n); return n; }

void main() {
    new C().run();
    IO.println(new P(1).equals(new P(1)) + " " + new P(1).equals("x"));
    int[] a = new int[3];
    a[f(1)] += f(2);
    int i = 0;
    a[i] = ++i;
    a[i++]++;
    ++a[2];
    IO.println(Arrays.toString(a) + " " + i + " " + a[0]--);
    byte b = 127; b++; IO.println(b);
    b = 10; b <<= 4; IO.println(b);
    short sh = 32767; IO.println(sh++ + " " + sh);
    int x = 5; x += x++; IO.println(x);
    x += 1.7; IO.println(x);
    x += 3L; IO.println(x);
    boolean ok = false; ok |= x > 1; ok &= true; IO.println(ok);
}
"#,
        expected_output: "0 2 2 0 0 2\na b\n-128\n3\ntrue false\nf1\nf2\n[1, 3, 1] 2 1\n-128\n-96\n32767 -32768\n10\n11\n14\ntrue\n",
    },
    PositiveCase {
        name: "issue98_implicit_super_and_static_init",
        source: r#"
class A { String n = "a"; A() { IO.println("A()"); } }
class B extends A { int k; B(int k) { this.k = k; IO.println("B " + n); } }
abstract class Animal {
    String name;
    Animal(String name) { this.name = name; init(); }
    Animal() { this("none"); }
    void init() { IO.println("Animal.init"); }
}
class Dog extends Animal {
    int legs = 4;
    Dog() { IO.println("Dog " + name + legs); }
    Dog(String n) { super(n); IO.println("Dog(String) " + name + legs); }
    void init() { IO.println("Dog.init " + legs); }
}
class Base { static { IO.println("init Base"); } static void hello() { IO.println("hello"); } }
class Derived extends Base { static { IO.println("init Derived"); } static void bye() { IO.println("bye"); } }
class Bank {
    private int total = 10;
    class Acc { int bal; Acc(int b) { bal = b; total += b; } void show() { IO.println(bal + "/" + total); } }
    class Vip extends Acc { int point = 1; Vip(int b) { super(b * 2); } void show() { IO.println("vip " + bal + "/" + total + "/" + point); } }
    Acc open(int b) { return new Acc(b); }
}
class Fields { long count; float rate; Long boxed; void add() { count++; rate += 0.5; IO.println(count + " " + rate + " " + boxed); } }

void main() {
    new B(1);
    new Dog();
    new Dog("pochi");
    Derived.bye();
    Base.hello();
    Bank bank = new Bank();
    bank.open(5).show();
    bank.new Vip(3).show();
    new Fields().add();
}
"#,
        expected_output: "A()\nB a\nDog.init 0\nDog none4\nDog.init 0\nDog(String) pochi4\ninit Base\ninit Derived\nbye\nhello\n5/15\nvip 6/21/1\n1 0.5 null\n",
    },
    PositiveCase {
        name: "issue98_lambda_captures_and_dispatch",
        source: r#"
import java.util.List;
import java.util.function.Function;
import java.util.function.Supplier;

interface Op { int ap(int a, int b); }
class Add implements Op { public int ap(int a, int b) { return a + b; } }
interface Step { int f(int x); default int twice(int x) { return f(f(x)); } default void nop() {} }

class Counter {
    int n = 4;
    int total;
    void show() { Runnable r = () -> IO.println(n); r.run(); }
    void sum() { List.of(1, 2).forEach(x -> total += x); IO.println(total); }
}

void main() {
    new Counter().show();
    new Counter().sum();
    // 同じインターフェースの実装クラスがあっても、ラムダ自身が呼ばれる
    Op add = new Add();
    Op mul = (x, y) -> x * y;
    IO.println(add.ap(3, 4) + " " + mul.ap(3, 4));
    Step step = x -> x + 1;
    step.nop();
    IO.println(step.twice(1));
    // ラムダ内で変数を宣言した後の捕捉と、二重のラムダでの捕捉
    int n = 5;
    String s = "q";
    Runnable r = () -> { int k = 1; { int y = 9; IO.println(y + n); } IO.println(n + k); IO.println(s); };
    r.run();
    Function<Integer, Function<Integer, Integer>> g = x -> y -> x * y + n;
    IO.println(g.apply(2).apply(5));
}
"#,
        expected_output: "4\n3\n7 12\n3\n14\n6\nq\n15\n",
    },
    PositiveCase {
        name: "issue98_text_block_and_switch_null",
        source: r#"
enum Color { RED, BLUE }

void main() {
    String t = """
          a
            b
        """;
    IO.print(t);
    String u = """
        a\nb
        c
        """;
    IO.print(u);
    IO.print("""
        join \
        line\s\s
          tab\tend   
        "q" \"""
        no newline""".replace(' ', '.'));
    IO.println("");

    String s = null;
    try {
        switch (s) { case "a" -> IO.println("a"); default -> IO.println("default"); }
    } catch (NullPointerException e) { IO.println("npe1"); }
    Color c = null;
    try {
        IO.println(switch (c) { case RED -> 1; default -> 2; });
    } catch (NullPointerException e) { IO.println("npe2"); }
    Object o = null;
    IO.println(switch (o) { case null -> "null!"; case String q -> q; default -> "other"; });
}
"#,
        expected_output: "  a\n    b\na\nb\nc\njoin.line..\n..tab\tend\n\"q\".\"\"\"\nno.newline\nnpe1\nnpe2\nnull!\n",
    },
    PositiveCase {
        name: "issue94_custom_exception_classes",
        source: r#"
import java.util.Optional;

class LackException extends Exception {
    private final int lack;
    LackException(int lack) { super("あと" + lack + "円足りません"); this.lack = lack; }
    int getLack() { return lack; }
}
class EmptyBoxException extends RuntimeException { EmptyBoxException() { super("空です"); } }
class WrapException extends RuntimeException {
    WrapException(String m, Throwable c) { super(m, c); }
    WrapException(Throwable c) { super(c); }
}
class My extends RuntimeException { My(String m) { super(m); } My() {} }
class Sub extends My {
    int code = 7;
    Sub(String m) { super(m); }
    @Override public String getMessage() { return "[" + code + "] " + super.getMessage(); }
}
class Quiet extends IllegalArgumentException { @Override public String toString() { return "Quiet!"; } }

class Wallet {
    int money = 100;
    void pay(int price) throws LackException {
        if (price > money) throw new LackException(price - money);
        money -= price;
    }
}

void main() {
    try { new Wallet().pay(130); } catch (LackException e) { IO.println(e.getMessage() + " " + e.getLack()); }
    try { throw new EmptyBoxException(); } catch (RuntimeException e) { IO.println(e.getMessage()); }
    try {
        try { Integer.parseInt("x1"); } catch (NumberFormatException e) { throw new WrapException("wrap", e); }
    } catch (WrapException e) { IO.println(e.getMessage() + " / " + e.getCause().getMessage()); }
    IO.println(new WrapException(new IllegalStateException("in")).getMessage());
    IO.println(new RuntimeException(new IllegalStateException("in2")).getMessage());
    try { throw new Sub("x"); } catch (My e) { IO.println("My: " + e.getMessage()); }
    try { throw new My(); } catch (Sub e) { IO.println("no"); } catch (My e) { IO.println(e.getMessage()); }
    try { throw new Quiet(); } catch (IllegalStateException | IllegalArgumentException e) { IO.println(e); }
    try { throw new Sub("y"); } catch (Exception e) {
        if (e instanceof Sub s) IO.println(s.code + " " + (e instanceof My) + " " + (e instanceof IllegalStateException));
        Sub cast = (Sub) e;
        IO.println(cast.getMessage());
    }
    // 組み込み例外の継承関係
    try { Integer.parseInt("a"); } catch (IllegalArgumentException e) { IO.println("IAE " + (e instanceof NumberFormatException)); }
    try { Optional.empty().orElseThrow(() -> new Sub("none")); } catch (Sub e) { IO.println(e.getMessage() + e.code); }
    try { try { throw new Sub("f"); } finally { IO.println("finally"); } } catch (Sub e) { IO.println(e.getMessage()); }
}
"#,
        expected_output: "あと30円足りません 30\n空です\nwrap / For input string: \"x1\"\njava.lang.IllegalStateException: in\njava.lang.IllegalStateException: in2\nMy: [7] x\nnull\nQuiet!\n7 true false\n[7] y\nIAE true\n[7] none7\nfinally\n[7] f\n",
    },
    PositiveCase {
        name: "issue96_collections",
        source: r#"
enum C { R, G, B }
record Ev(String name, LocalDate d) {}
record S(int v) implements Comparable<S> { public int compareTo(S o) { return Integer.compare(o.v, v); } }
void main() {
    long big = 5000000000L;
    IO.println(Math.max(big, 1) + " " + Math.max(1.5f, 2) + " " + Math.round(4.6e10) + " " + Math.floorMod(-7L, 3));
    Set<S> t = new TreeSet<>(); t.add(new S(1)); t.add(new S(5)); IO.println(t);
    PriorityQueue<S> pq = new PriorityQueue<>(List.of(new S(1), new S(5))); IO.println(pq.poll());
    List<Ev> evs = new ArrayList<>(List.of(new Ev("b", LocalDate.of(2025, 5, 1)), new Ev("a", LocalDate.of(2024, 1, 1))));
    evs.sort(Comparator.comparing(Ev::d)); IO.println(evs);
    List<BigDecimal> l = new ArrayList<>(List.of(new BigDecimal("10"), new BigDecimal("9.5"), new BigDecimal("100")));
    Collections.sort(l); IO.println(l + " " + Collections.max(l));
    Set<Integer> s = new HashSet<>(Set.of(1, 2, 3, 4)); Iterator<Integer> i = s.iterator(); while (i.hasNext()) if (i.next() % 2 == 0) i.remove(); IO.println(s);
    int[] a = {7, 7, 7, 7, 7}; Arrays.fill(a, 1, 3, 0); IO.println(Arrays.toString(a));
    Map<String, Integer> m = new TreeMap<>(); m.put("a", 1); List<String> k = new ArrayList<>(m.keySet()); IO.println(k);
    Stack<Integer> st = new Stack<>(); st.push(1); st.push(2); IO.println(st); for (int x : st) IO.print(x + " "); st.pop(); st.pop();
    try { st.pop(); } catch (EmptyStackException e) { IO.println("empty"); }
    Map<C, Integer> em = new EnumMap<>(C.class); em.put(C.B, 1); em.put(C.R, 2); IO.println(em + " " + EnumSet.allOf(C.class));
    List<Integer> li = new ArrayList<>(List.of(5, 3)); li.addAll(0, List.of(0)); IO.println(li);
    Integer[] arr = {3, 1, 2}; Collections.reverse(Arrays.asList(arr)); IO.println(Arrays.toString(arr));
    Integer x5 = 5; Long y5 = 5L; IO.println(x5.equals(y5)); Map<Long, String> lm = new HashMap<>(); lm.put(1L, "a"); IO.println(lm.get(1) + " " + lm.get(1L) + " " + lm.containsKey(1));
    StringBuilder sb = new StringBuilder("x"); sb.append(new char[]{'h', 'i'}); IO.println(sb);
    Set<Long> ls = new HashSet<>(Set.of(1L)); IO.println(ls.contains(1) + " " + ls.contains(1L) + " " + ls.remove(1) + ls);
}
"#,
        expected_output: "5000000000 2.0 46000000000 2\n[S[v=5], S[v=1]]\nS[v=5]\n[Ev[name=a, d=2024-01-01], Ev[name=b, d=2025-05-01]]\n[9.5, 10, 100] 100\n[1, 3]\n[7, 0, 0, 7, 7]\n[a]\n[1, 2]\n1 2 empty\n{R=2, B=1} [R, G, B]\n[0, 5, 3]\n[2, 1, 3]\nfalse\nnull a false\nxhi\nfalse true false[1]\n",
    },
    PositiveCase {
        name: "issue96_exceptions_in_lambdas",
        source: r#"
class P { int x; P(int x) { this.x = x; } public String toString() { return "P" + x; } }
void f() { List.of(1, 2, 3).forEach(x -> { if (x == 2) throw new IllegalStateException("f" + x); IO.println(x); }); }
void main() {
 try { f(); } catch (IllegalStateException e) { IO.println(e.getMessage()); } finally { IO.println("fin"); }
 List.of(1, 2).forEach(x -> { try { if (x == 1) throw new RuntimeException("in"); IO.println("ok" + x); } catch (RuntimeException e) { IO.println(e.getMessage()); } });
 Map<String, Integer> m = new HashMap<>(); try { m.computeIfAbsent("k", k -> { throw new RuntimeException("cia"); }); } catch (RuntimeException e) { IO.println(e.getMessage() + m); }
 for (int i = 0; i < 3; i++) { try { int j = i; Optional.of(1).map(v -> 10 / j).ifPresent(v -> IO.println(v)); } catch (ArithmeticException e) { IO.println(e.getMessage()); } }
 try { List.of(1).forEach(x -> List.of(2).forEach(y -> { throw new RuntimeException("deep" + x + y); })); } catch (RuntimeException e) { IO.println(e.getMessage()); }
 IO.println(String.format("%s %s", new P(1), List.of(new P(2))) + String.join(",", List.of("a")) + Stream.of(new P(3)).map(P::toString).collect(Collectors.joining("|")));
}
"#,
        expected_output: "1\nf2\nfin\nin\nok2\ncia{}\n/ by zero\n10\n5\ndeep12\nP1 [P2]aP3\n",
    },
    PositiveCase {
        name: "issue96_math_format_regex_time",
        source: r#"
void main() {
 IO.println(Math.floorMod(7, -3));
 IO.println(Math.floorMod(-7, 3));
 IO.println(Math.floorDiv(-7, 2));
 IO.println(Math.floorDiv(7L, -2));
 IO.println(Math.min(3L, 2));
 IO.println(Math.round(2.5));
 IO.println(Math.round(-2.5));
 IO.println(Math.round(2.4f));
 IO.println(Math.min(1f, 2f) + Math.clamp(15L, 0, 10));
 int r = Math.round(2.5f); long q = Math.round(3.7); int z = (int) Math.round(1.2); IO.println(r + q + z);
 IO.println(new BigDecimal(0.1).toString().length());
 IO.println(BigDecimal.valueOf(0.1));
 IO.println(BigDecimal.valueOf(100.0));
 IO.println(BigDecimal.valueOf(5));
 IO.println(new BigDecimal(2.5));
 IO.println(String.format("%05d|%-5s|%1$s|%,.1f|%08.3f|%.1f", 42, "ab", new BigDecimal("12345.65"), new BigDecimal("-3.14159"), new BigDecimal("0.05")));
 IO.println("a-b_c".replaceAll("(?<x>[a-z])-(?<y>[a-z])", "${y}-${x}"));
 IO.println("price: $5".replaceAll("\\$(\\d)", "\\$$1$1"));
 IO.println("foobar".replaceAll("(?<=foo)bar", "X"));
 IO.println("foobaz".matches("foo(?!bar).*"));
 IO.println("aXbxc".split("(?i)x").length);
 try { IO.println("a".matches("(a")); } catch (PatternSyntaxException e) { IO.println("pse"); }
 IO.println(LocalDate.parse("2025/04/01", DateTimeFormatter.ofPattern("yyyy/MM/dd")));
 IO.println(LocalDate.parse("1/2/2025", DateTimeFormatter.ofPattern("d/M/yyyy")));
 IO.println(LocalTime.parse("09:05"));
 IO.println(LocalDateTime.parse("2025-04-01T10:20:30"));
 IO.println(LocalDateTime.parse("2025-04-01 10:20", DateTimeFormatter.ofPattern("yyyy-MM-dd HH:mm")));
 for (String s : List.of("2025-02-30", "2025-13-01", "abc", "2025-04-01x")) try { LocalDate.parse(s); IO.println("ok"); } catch (DateTimeParseException e) { IO.print("ng "); }
 IO.println(LocalTime.of(0, 5).format(DateTimeFormatter.ofPattern("h:mm")) + LocalTime.of(12, 5).format(DateTimeFormatter.ofPattern("hh:mm")));
 Long a = 5L; Integer b = 5; Object o = 5; IO.println(a.equals(5L) + " " + b.equals(5) + " " + o.equals(5L) + " " + (a == 5) + " " + new HashSet<>(List.of(1, 2)).contains(1) + List.of(1L, 2L).contains(1L));
 Stack<String> st = new Stack<>(); st.push("a"); st.push("b"); IO.println(st.peek() + st.pop() + st.size() + st.isEmpty() + st); Deque<Integer> dq = new ArrayDeque<>(); dq.push(1); dq.push(2); IO.println(dq + " " + dq.pop());
}
"#,
        expected_output: "-2\n2\n-4\n-4\n2\n3\n-2\n2\n11.0\n8\n57\n0.1\n100.0\n5\n2.5\n00042|ab   |42|12,345.7|-003.142|0.1\nb-a_c\nprice: $55\nfooX\ntrue\n3\npse\n2025-04-01\n2025-02-01\n09:05\n2025-04-01T10:20:30\n2025-04-01T10:20\nng ng ng ng 12:0512:05\ntrue true false true truetrue\nbb1false[a]\n[2, 1] 2\n",
    },
    PositiveCase {
        name: "issue96_streams",
        source: r#"
void main() {
 IO.println(Stream.iterate(1, x -> x * 2).peek(x -> IO.print("p" + x + " ")).takeWhile(x -> x < 20).map(x -> x + 1).toList());
 IO.println(Stream.iterate(1, x -> x + 1).filter(x -> x % 7 == 0).findFirst().get() + " " + Stream.iterate(1, x -> x + 1).anyMatch(x -> x > 10));
 IO.println(Stream.of(3, 1, 2).peek(x -> IO.print(x)).sorted().limit(2).skip(1).map(x -> "s" + x).collect(Collectors.joining(",")));
 IO.println(Stream.of(List.of(1, 2), List.of(3)).flatMap(l -> l.stream()).distinct().count());
 IO.println(IntStream.range(0, 5).mapToDouble(i -> i).average().getAsDouble() + " " + IntStream.rangeClosed(1, 3).mapToObj(i -> "n" + i).toList());
 IO.println("hello".chars().filter(c -> c == 'l').count() + " " + "abc".chars().mapToObj(c -> (char) c).map(c -> (char) (c + 1)).toList() + "ab".chars().map(c -> c + 1).boxed().toList());
 Stream.of(1, 2, 3, 4).filter(x -> { IO.print("f" + x); return x % 2 == 0; }).forEach(x -> IO.println("!" + x));
 IO.println(Stream.of("a", "bb").mapToInt(String::length).max().getAsInt());
 double[] d = new double[3]; Arrays.fill(d, 1); IO.println(Arrays.toString(d)); long[] la = {1, 2}; IO.println(Arrays.stream(la).sum());
 List<String> fixed = Arrays.asList("b", "a"); Collections.sort(fixed); IO.println(fixed); try { fixed.add("c"); } catch (UnsupportedOperationException e) { IO.println("uoe"); }
}
"#,
        expected_output: "p1 p2 p4 p8 p16 p32 [2, 3, 5, 9, 17]\n7 true\n312s2\n3\n2.0 [n1, n2, n3]\n2 [b, c, d][98, 99]\nf1f2!2\nf3f4!4\n2\n[1.0, 1.0, 1.0]\n3\n[a, b]\nuoe\n",
    },
    PositiveCase {
        name: "issue96_tree_collections",
        source: r#"
enum C { R, G, B }
void main() {
 TreeSet<String> t = new TreeSet<>(Comparator.comparing(String::length)); t.add("bbb"); t.add("a"); t.add("ccc"); t.add("zz"); IO.println(t + " " + t.first() + t.last() + t.floor("xx") + t.higher("qq") + t.headSet("yyy") + t.descendingSet() + t.contains("qqq"));
 TreeMap<Integer, String> m = new TreeMap<>((a, b) -> b - a); for (int i = 0; i < 5; i++) m.put(i, "v" + i); IO.println(m + " " + m.firstKey() + m.lastKey() + m.floorKey(3) + m.headMap(2) + m.tailMap(2) + m.get(3) + m.descendingMap()); m.remove(4); m.merge(3, "x", String::concat); m.computeIfAbsent(9, k -> "n" + k); IO.println(m); IO.println(m.pollFirstEntry());
 TreeSet<Integer> n = new TreeSet<>(List.of(5, 1, 9)); IO.println(n.ceiling(6) + " " + n.lower(5) + " " + n.subSet(1, 9) + n.tailSet(5, false) + n.floor(0) + n.pollFirst() + n);
 Set<C> es = EnumSet.of(C.B, C.R); es.add(C.G); IO.println(es + " " + EnumSet.range(C.G, C.B) + EnumSet.complementOf(EnumSet.of(C.G)) + EnumSet.noneOf(C.class));
 Map<String, Integer> hm = new HashMap<>(Map.of("a", 1, "b", 2)); hm.entrySet().removeIf(e -> e.getValue() == 1); IO.println(hm); Iterator<String> it = hm.keySet().iterator(); it.next(); it.remove(); IO.println(hm);
}
"#,
        expected_output: "[a, zz, bbb] abbbzzbbb[a, zz][bbb, zz, a]true\n{4=v4, 3=v3, 2=v2, 1=v1, 0=v0} 403{4=v4, 3=v3}{2=v2, 1=v1, 0=v0}v3{0=v0, 1=v1, 2=v2, 3=v3, 4=v4}\n{9=n9, 3=v3x, 2=v2, 1=v1, 0=v0}\n9=n9\n9 1 [1, 5][9]null1[5, 9]\n[R, G, B] [G, B][R, B][]\n{b=2}\n{}\n",
    },
    PositiveCase {
        name: "issue97_anon_capture",
        source: r#"
import java.util.*;import java.util.function.*;import java.util.stream.*;
abstract class Shape { String n;
int w;
Shape(String n, int w) { this.n = n;
this.w = w;
} abstract double area();
public String toString() { return n + ":" + area();
} }
interface Greeter { String greet(String x);
default Greeter twice() { return x -> greet(greet(x));
} }
void main() {
  double r = 2.5;
int[] cnt = {0};
List<String> log = new ArrayList<>();
String pre = "Hi ";
  Shape s = new Shape("circle", 3) { double area() { cnt[0]++;
log.add(n);
return r * w;
} };
  IO.println(s);
IO.println(cnt[0] + " " + log);
  Greeter g = new Greeter() { public String greet(String x) { return pre + x;
} };
  IO.println(g.twice().greet("Bob"));
  for (int i = 0; i < 3; i++) { final int j = i;
Greeter h = new Greeter() { public String greet(String x) { Function<String, String> f = y -> y + j + pre;
return f.apply(x);
} };
IO.println(h.greet("a"));
}
  Greeter outer = new Greeter() { public String greet(String x) { Greeter in = new Greeter() { public String greet(String y) { return pre + x + y;
} };
return in.greet("z");
} };
  IO.println(outer.greet("q"));
  Runnable run = () -> { Greeter k = new Greeter() { public String greet(String x) { return x + log.size();
} };
IO.println(k.greet("n"));
};
run.run();
}
"#,
        expected_output: "circle:7.5\n1 [circle]\nHi Hi Bob\na0Hi \na1Hi \na2Hi \nHi qz\nn1\n",
    },
    PositiveCase {
        name: "issue97_anon_field_init",
        source: r#"
import java.util.*;import java.util.function.*;import java.util.stream.*;
interface V { double f(double x);
} class Fn { static V of(double a) { return new V() { public double f(double x) { return a * x;
} };
} V fld = new V() { public double f(double x) { return x + c;
} };
double c = 3;
Fn() {} Fn(double c) { this.c = c;
} } void main() { IO.println(Fn.of(2).f(4));
IO.println(new Fn().fld.f(1));
IO.println(new Fn(10).fld.f(1));
}
"#,
        expected_output: "8.0\n4.0\n11.0\n",
    },
    PositiveCase {
        name: "issue97_anon_in_class",
        source: r#"
import java.util.*;import java.util.function.*;import java.util.stream.*;
class Counter { private int n = 10;
private String name;
Counter(String s) { name = s;
}
  private int next() { return ++n;
} static int twice(int x) { return x * 2;
}
  Supplier<Integer> sup() { return new Supplier<Integer>() { public Integer get() { return next() + n;
} };
}
  interface Act { int go(int a);
}
  Act act(int k) { int m = k * 2;
return new Act() { int calls = 0;
public int go(int a) { calls++;
n += a;
return calls * 100 + n + m + twice(k) + helper();
} private int helper() { return name.length();
} };
}
}
void main() { Counter c = new Counter("ab");
IO.println(c.sup().get());
Counter.Act a = c.act(3);
IO.println(a.go(1));
IO.println(a.go(1));
}
"#,
        expected_output: "22\n126\n227\n",
    },
    PositiveCase {
        name: "issue97_anon_shadowing",
        source: r#"
import java.util.*;import java.util.function.*;import java.util.stream.*;
interface G { int g();
} class Base { int v = 7;
int get() { return v;
} } void main() { int v = 1;
Base b = new Base() { int get() { return v * 2;
} };
IO.println(b.get());
int k = 1;
{ G g = new G() { public int g() { int k = 5;
k++;
return k;
} };
IO.println(g.g());
} k = 9;
IO.println(k);
}
"#,
        expected_output: "14\n6\n9\n",
    },
    PositiveCase {
        name: "issue97_enum_and_record",
        source: r#"
import java.util.*;import java.util.function.*;import java.util.stream.*;
enum Op { ADD((a, b) -> a + b), MUL((a, b) -> a * b);
private final IntBinaryOperator f;
Op(IntBinaryOperator f) { this.f = f;
} int ap(int a, int b) { return f.applyAsInt(a, b);
} } record Btn(String l, Runnable r) { void click() { r.run();
} } void main() { for (Op o : Op.values()) IO.println(o.ap(3, 4));
new Btn("ok", () -> IO.println("clicked")).click();
Btn b = new Btn("x", new Runnable() { public void run() { IO.println("anon"); } });
b.click();
 String pre = "p";
Function<String, String> c = pre::concat;
IO.println(c.apply("q"));
Runnable rr = () -> { Function<String, String> d = pre::concat;
IO.println(d.apply("z"));
};
rr.run();
}
"#,
        expected_output: "7\n12\nclicked\nanon\npq\npz\n",
    },
    PositiveCase {
        name: "issue97_functional_classes",
        source: r#"
import java.util.*;import java.util.function.*;import java.util.stream.*;
class ByLen implements Comparator<String> { @Override public int compare(String a, String b) { return a.length() - b.length();
} }
class Dbl implements Function<Integer, Integer> { @Override public Integer apply(Integer x) { return x * 2;
} }
class Even implements Predicate<Integer> { public boolean test(Integer x) { return x % 2 == 0;
} }
class Pr implements Consumer<String> { int c = 0;
public void accept(String s) { c++;
IO.println(c + s);
} }
class Task implements Runnable { String n;
Task(String n) { this.n = n;
} @Override public void run() { IO.println("task " + n);
} }
static void go(Runnable r) { r.run();
}
void main() {
  List<String> l = new ArrayList<>(List.of("ccc", "a", "bb"));
Collections.sort(l, new ByLen());
IO.println(l);
  l.sort(new ByLen().reversed());
IO.println(l);
  Comparator<String> c = new ByLen();
IO.println(c.compare("a", "bbb"));
l.sort(c.thenComparing(Comparator.naturalOrder()));
IO.println(l);
  IO.println(Stream.of(1, 2, 3, 4).filter(new Even()).map(new Dbl()).toList());
  Pr p = new Pr();
l.forEach(p);
IO.println(p.c);
  go(new Task("x"));
List<Runnable> rs = new ArrayList<>();
rs.add(new Task("y"));
rs.add(() -> IO.println("lam"));
for (Runnable r : rs) r.run();
  TreeSet<String> ts = new TreeSet<>(new ByLen());
ts.add("zz");
ts.add("y");
IO.println(ts);
  PriorityQueue<String> pq = new PriorityQueue<>(new ByLen());
pq.add("zzz");
pq.add("y");
IO.println(pq.poll());
  Runnable[] arr = { new Task("a1"), new Task("a2") };
for (Runnable r : arr) r.run();
  IO.println(Collections.max(l, new ByLen()));
}
"#,
        expected_output: "[a, bb, ccc]\n[ccc, bb, a]\n-2\n[a, bb, ccc]\n[4, 8]\n1a\n2bb\n3ccc\n3\ntask x\ntask y\nlam\n[y, zz]\ny\ntask a1\ntask a2\nccc\n",
    },
    PositiveCase {
        name: "issue97_functional_interfaces",
        source: r##"
import java.util.*;import java.util.function.*;import java.util.stream.*;
void main() {
  IntBinaryOperator add = (a, b) -> a + b;
IntUnaryOperator sq = x -> x * x;
IntFunction<String> st = n -> "#" + n;
ToIntFunction<String> len = String::length;
  ToDoubleFunction<Integer> half = x -> x / 2.0;
DoubleUnaryOperator dd = d -> d * 2;
DoubleBinaryOperator db = Math::pow;
IntSupplier is = () -> 7;
BooleanSupplier bs = () -> true;
DoubleSupplier ds = () -> 1.5;
IntConsumer ic = i -> IO.println("c" + i);
BiPredicate<String, Integer> bp = (s, n) -> s.length() == n;
ToIntBiFunction<String, String> tb = (a, b) -> a.length() + b.length();
  IO.println(add.applyAsInt(2, 3));
IO.println(sq.applyAsInt(4));
IO.println(st.apply(5));
IO.println(len.applyAsInt("abc"));
IO.println(half.applyAsDouble(3));
IO.println(dd.applyAsDouble(1.5));
IO.println(db.applyAsDouble(2, 3));
IO.println(is.getAsInt());
IO.println(bs.getAsBoolean());
IO.println(ds.getAsDouble());
ic.accept(3);
IO.println(bp.test("ab", 2));
IO.println(tb.applyAsInt("a", "bc"));
  IntPredicate even = n -> n % 2 == 0;
IO.println(IntStream.range(0, 6).filter(even.negate()).sum());
IO.println(IntStream.range(0, 6).map(sq).filter(even).sum());
  BiConsumer<String, Integer> pr = (k, v) -> IO.println(k + v);
Map<String, Integer> m = new TreeMap<>(Map.of("a", 1, "b", 2));
m.forEach(pr);
pr.andThen((k, v) -> IO.println(v + k)).accept("z", 9);
  BiFunction<Integer, Integer, Integer> mul = (a, b) -> a * b;
IO.println(mul.andThen(x -> x + 1).apply(3, 4));
IO.println(IntStream.rangeClosed(1, 4).reduce(1, (a, b) -> a * b));
  IO.println(Stream.of("a", "", "b").filter(Predicate.not(String::isEmpty)).toList());
  Predicate<String> e = String::isEmpty;
IO.println(e.or(s -> s.length() > 2).test("abc"));
IO.println(e.negate().and(s -> s.startsWith("a")).test("abc"));
  Function<Integer, Integer> f = Function.identity();
IO.println(f.apply(3));
UnaryOperator<String> u = UnaryOperator.identity();
IO.println(u.apply("u"));
  IO.println(Stream.of("a", "b", "a").collect(Collectors.groupingBy(Function.identity(), TreeMap::new, Collectors.counting())));
}
"##,
        expected_output: "5\n16\n#5\n3\n1.5\n3.0\n8.0\n7\ntrue\n1.5\nc3\ntrue\n3\n9\n20\na1\nb2\nz9\n9z\n13\n24\n[a, b]\ntrue\ntrue\n3\nu\n{a=2, b=1}\n",
    },
    PositiveCase {
        name: "issue97_generic_lambda_args",
        source: r#"
import java.util.*;import java.util.function.*;import java.util.stream.*;
static <T> List<T> filter(List<T> l, Predicate<T> p) { List<T> r = new ArrayList<>();
for (T t : l) if (p.test(t)) r.add(t);
return r;
}
static <T, R> List<R> map(List<T> l, Function<T, R> f) { List<R> r = new ArrayList<>();
for (T t : l) r.add(f.apply(t));
return r;
}
static <T> void each(List<T> l, Consumer<T> c) { for (T t : l) c.accept(t);
}
static <T> T make(Supplier<T> s) { return s.get();
}
void main() {
  List<String> ws = List.of("apple", "fig", "banana");
  IO.println(filter(ws, w -> w.length() > 3));
  List<Integer> ls = map(ws, w -> w.length());
  int sum = 0;
for (int n : ls) sum += n;
IO.println(sum);
  IO.println(map(ws, String::toUpperCase));
  each(ls, n -> IO.println(n * 2));
  IO.println(make(() -> "made").length());
  IO.println(map(ws, w -> { String s = w + "!"; return s; }).get(0).length());
}
"#,
        expected_output: "[apple, banana]\n14\n[APPLE, FIG, BANANA]\n10\n6\n12\n4\n6\n",
    },
    PositiveCase {
        name: "issue97_main_class",
        source: r#"
import java.util.*;import java.util.function.*;import java.util.stream.*;
class Main { static int cnt = 0;
interface Shape { double area();
} static class Sq implements Shape { double s;
Sq(double s) { this.s = s;
} public double area() { return s * s;
} } static double total(List<? extends Shape> l, ToDoubleFunction<Shape> f) { double t = 0;
for (Shape s : l) t += f.applyAsDouble(s);
return t;
} static int twice(IntUnaryOperator f, int x) { return f.applyAsInt(f.applyAsInt(x));
} static void hello(String s) { cnt++;
System.out.println("h" + s);
} static <T extends Comparable<T>> T max(List<T> l, Comparator<T> c) { T m = l.get(0);
for (T t : l) if (c.compare(t, m) > 0) m = t;
return m;
} public static void main(String[] args) { System.out.println(total(List.of(new Sq(2), new Sq(3)), s -> s.area()));
System.out.println(twice(x -> x * 3, 2));
Runnable r = new Runnable() { @Override public void run() { hello("x");
cnt += 5;
} };
r.run();
System.out.println(cnt);
System.out.println(max(List.of("a", "ccc", "bb"), (a, b) -> a.length() - b.length()).length());
System.out.println(max(List.of(3, 9, 4), Comparator.naturalOrder()) + 1);
Shape s = new Shape() { int calls = 0;
public double area() { calls++;
hello("in" + calls);
return calls;
} };
s.area();
System.out.println(s.area());
} }
"#,
        expected_output: "13.0\n18\nhx\n6\n3\n10\nhin1\nhin2\n2.0\n",
    },
    PositiveCase {
        name: "issue97_overload_and_varargs",
        source: r#"
import java.util.*;import java.util.function.*;import java.util.stream.*;
class Node<T> { T v;
Node(T v) { this.v = v;
} <R> Node<R> map(Function<T, R> f) { return new Node<>(f.apply(v));
} void with(Consumer<T> c) { c.accept(v);
} } static void run(int n, Runnable r) { for (int i = 0; i < n; i++) r.run();
} static void run(int n, IntConsumer c) { for (int i = 0; i < n; i++) c.accept(i);
} static String fmt(String s, Object... xs) { return s + xs.length;
} void main() { Node<String> n = new Node<>("abc");
n.with(s -> IO.println(s.length()));
IO.println(n.map(s -> s.length()).v);
run(2, () -> IO.println("r"));
run(2, i -> IO.println(i));
IO.println(fmt("x", 1, "b"));
int[] total = {0};
List.of(1, 2, 3).forEach(x -> { if (x == 2) return; total[0] += x; });
IO.println(total[0]);
Map<String, Integer> m = new TreeMap<>();
m.put("a", 1);
m.put("b", 2);
m.forEach((k, v) -> { if (v == 1) return; IO.println(k); });
}
"#,
        expected_output: "3\n3\nr\nr\n0\n1\nx2\n4\nb\n",
    },
    PositiveCase {
        name: "issue97_this_ref_and_assign",
        source: r#"
import java.util.*;import java.util.function.*;import java.util.stream.*;
record P(String n, int a, double s) {}
class Reg { private final List<Runnable> hs = new ArrayList<>();
private Function<Integer, Integer> f;
int base = 5;
  void on(Runnable r) { hs.add(r);
} void fire() { for (Runnable r : hs) r.run();
} void set(Function<Integer, Integer> g) { this.f = g;
} int use(int x) { return f.apply(x);
}
  void init() { f = x -> x + base;
this.f = x -> x * base;
on(this::hello);
on(() -> hello());
set(this::plus);
}
  void hello() { IO.println("hello " + base);
} int plus(int x) { return x + base;
} String join(List<Integer> l) { return l.stream().map(this::plus).map(String::valueOf).collect(Collectors.joining(","));
} }
void main() {
  Reg r = new Reg();
r.init();
r.fire();
IO.println(r.use(2));
IO.println(r.join(List.of(1, 2)));
  List<P> l = new ArrayList<>(List.of(new P("b", 2, 1.5), new P("b", 1, 2.5), new P("a", 9, 0.5)));
  l.sort(Comparator.comparing(P::n).thenComparingInt(P::a));
IO.println(l);
l.sort(Comparator.comparingInt(P::a).reversed().thenComparing(P::n, Comparator.reverseOrder()));
IO.println(l);
l.sort(Comparator.comparing(P::n).thenComparingDouble(p -> -p.s()));
IO.println(l);
  Runnable t = new Runnable() { int n = 0;
@Override public void run() { n++;
IO.println("n" + n);
} };
t.run();
t.run();
  Supplier<Integer> s;
if (l.size() > 1) s = () -> 1;
else s = () -> 2;
IO.println(s.get());
  Function<Integer, Function<Integer, Integer>> add = x -> y -> x + y;
IO.println(add.apply(1).apply(2));
}
"#,
        expected_output: "hello 5\nhello 5\n7\n6,7\n[P[n=a, a=9, s=0.5], P[n=b, a=1, s=2.5], P[n=b, a=2, s=1.5]]\n[P[n=a, a=9, s=0.5], P[n=b, a=2, s=1.5], P[n=b, a=1, s=2.5]]\n[P[n=a, a=9, s=0.5], P[n=b, a=1, s=2.5], P[n=b, a=2, s=1.5]]\nn1\nn2\n1\n3\n",
    },
    PositiveCase {
        name: "issue91_args",
        source: r#"
class Main {

    static int fact(int n) {
        return n <= 1 ? 1 : n * fact(n - 1);
    }

    public static void main(String[] args) {

        System.out.println(args.length);

        for (String a : args) {

            System.out.println(a);

        }

        if (args.length > 0) {

            System.out.println(args[0]);

        } else {

            System.out.println("no args " + fact(5));

        }

    }

}
"#,
        expected_output: "0\nno args 120\n",
    },
    PositiveCase {
        name: "issue91_compact_this",
        source: r#"
String name = "f";

int count = 0;

void set(String name) {
    this.name = name;
    this.count += 2;
    this.count++;
}

int twice() {
    return this.count * 2;
}

static final int UP = 1, DOWN = 2;

static int b = 3, a, c[] = {4, 5};

void main() {

    this.set("g");

    IO.println(name + count + " " + this.twice());

    IO.println(UP + DOWN + a + b + c[1]);

    Runnable r = () -> this.set("h");

    r.run();

    IO.println(this.name);

}
"#,
        expected_output: "g3 6\n11\nh\n",
    },
    PositiveCase {
        name: "issue91_constants",
        source: r#"
import static java.lang.Math.*;

static int max(int a, int b) {
    return a - b;
}

void main() {

    IO.println(max(5, 2) + min(5, 2));

    char d = 'a' + 1;
    char e = (char) (d + 1);
    d += 1;
    char z = 'z' - 25;

    IO.println("" + d + e + z);

    int m = -2147483648;
    IO.println(m);
    IO.println(m - 1);
    IO.println(-2147483648 + 1);
    long g = -9223372036854775808L;
    IO.println(g);

    float f = 10;
    f += 0.5;
    IO.println(f);

    int[] t = new int[2];
    ++t[1];
    IO.println(t[1]);

}
"#,
        expected_output: "5\ncca\n-2147483648\n2147483647\n-2147483647\n-9223372036854775808\n10.5\n1\n",
    },
    PositiveCase {
        name: "issue91_control_flow",
        source: r#"
static int days(int m) {
    switch (m) {
        case 2: return 28;
        case 4: case 6: return 30;
        default: return 31;
    }
}

static int f() {
    int i = 0;
    do {
        if (i > 3) return i;
        i++;
    } while (true);
}

static int g(int[][] a) {

    outer:
    for (;;) {

        for (int[] r : a) {
            for (int v : r) {
                if (v < 0) break outer;
                if (v == 9) return v;
            }
        }

        return 0;

    }

    return -1;

}

static int sign(int x) {
    if (x > 0) {
        return 1;
    } else if (x < 0) {
        return -1;
    } else {
        throw new IllegalArgumentException("zero");
    }
}

static int tr(String s) {
    try {
        return Integer.parseInt(s);
    } catch (NumberFormatException e) {
        return -1;
    } finally {
        IO.println("fin");
    }
}

static int w(int n) {
    while (true) {
        switch (n) {
            case 0: return 5;
            default: n--;
            break;
        }
    }
}

sealed interface S permits A, B {}
record A(int n) implements S {}
record B(String s) implements S {}

static int st(S s) {
    switch (s) {
        case A a -> {
            return a.n();
        }
        case B b -> {
            return b.s().length();
        }
    }
}

static int fall(int n) {
    int r = 0;
    switch (n) {
        case 1: r += 1;
        case 2: r += 2;
        break;
        case 3: r += 3;
        default: r += 10;
    }
    return r;
}

void main() {

    IO.println(days(2) + " " + days(4) + " " + days(6) + " " + days(7) + " " + f());

    int n = 0;

    lp: while (true) {
        switch (n) {
            case 3: break lp;
            default: n++;
        }
    }

    IO.println(n);

    IO.println(g(new int[][]{{1, -1}}) + " " + g(new int[][]{{1, 9}}) + " " + g(new int[][]{{1}}));

    IO.println(sign(3) + sign(-3) + " " + tr("12") + tr("x") + " " + w(3) + " " + st(new B("abc")) + st(new A(4)));

    IO.println(fall(1) + " " + fall(2) + " " + fall(3) + " " + fall(4));

    int k;

    if (n == 3) {
        k = 1;
    } else {
        throw new RuntimeException();
    }

    for (int i = 0; i < 3; i++) {
        int z;
        if (i == 1) continue;
        else z = i;
        IO.println(z + k);
    }

}
"#,
        expected_output: "28 30 30 31 4\n3\n-1 9 0\nfin\nfin\n0 12-1 5 34\n3 2 13 10\n1\n3\n",
    },
    PositiveCase {
        name: "issue91_generic_array",
        source: r#"
import java.util.*;

class Stack2<T> {

    private T[] d = (T[]) new Object[2];
    private int n;

    void push(T t) {
        if (n == d.length) {
            T[] e = (T[]) new Object[n * 2];
            for (int i = 0; i < n; i++) e[i] = d[i];
            d = e;
        }
        d[n++] = t;
    }

    T pop() {
        T t = d[--n];
        d[n] = null;
        return t;
    }

    boolean isEmpty() {
        return n == 0;
    }

}

void main() {

    Stack2<String> s = new Stack2<>();
    s.push("a");
    s.push("b");
    s.push("c");
    IO.println(s.pop() + s.pop() + s.isEmpty());

    List<Integer>[] g = new ArrayList[3];

    for (int i = 0; i < 3; i++) g[i] = new ArrayList<>();

    g[0].add(1);
    g[0].add(2);
    g[1].add(5);

    int sum = 0;

    for (List<Integer> l : g) for (int v : l) sum += v;

    for (int v : g[0]) sum += v;

    IO.println(g[0] + " " + g.length + " " + sum + g[0].get(1));

    Map<String, Integer>[] ms = new HashMap[2];
    ms[0] = new HashMap<>();
    ms[0].put("k", 3);
    IO.println(ms[0].get("k") + 1);

    List<String>[] t = new List[1];
    t[0] = List.of("x");
    IO.println(t[0].get(0).length());

    Object o = new int[]{1, 2};
    int[] back = (int[]) o;
    IO.println(back[1]);

    Object q = new String[]{"p"};
    String[] qs = (String[]) q;
    IO.println(qs[0].length());

}
"#,
        expected_output: "cbfalse\n[1, 2] 3 112\n4\n1\n2\n1\n",
    },
    PositiveCase {
        name: "issue91_instance_main",
        source: r#"
import java.util.*;

class Main {

    private int v = 4;

    private final List<String> log = new ArrayList<>();

    static final Map<String, Integer> TABLE = new HashMap<>();

    static final int N, M;

    static {

        TABLE.put("a", 1);

        N = TABLE.size() + 2;

        if (N > 2) {

            M = 10;

        } else {

            M = 20;

        }

    }

    enum Color {
        RED, GREEN }

    static class Tool {

        static int count = 0;

        static int next() {
            return ++count;
        }

    }

    void add(String s) {
        log.add(s + v);
    }

    void main() {

        add("x");

        this.add("y");

        v++;

        System.out.println(v + " " + log + " " + N + " " + M);

        Main.Color c = Main.Color.GREEN;

        System.out.println(c + " " + Main.Tool.next() + " " + Main.Tool.count);

        Main.Tool.count = 5;

        Main.Tool.count++;

        System.out.println(Main.Tool.next());

    }

}
"#,
        expected_output: "5 [x4, y4] 3 10\nGREEN 1 1\n7\n",
    },
    PositiveCase {
        name: "issue91_negated_pattern",
        source: r#"
import java.util.*;

record Q(int a, String b) {}

class P {

    int x;
    P(int x) {
        this.x = x;
    }

    @Override public boolean equals(Object o) {
        if (!(o instanceof P p)) return false;
        return x == p.x;
    }

    @Override public int hashCode() {
        return x;
    }

    public final int g() {
        return x;
    }

}

static String f(Object o) {

    if (!(o instanceof Q(int a, String b)) || a < 0) {
        return "no";
    }

    return b + a;

}

static boolean h(Object o) {
    return !(o instanceof String s) ? false : s.length() > 1;
}

void main() {

    IO.println(new P(1).equals(new P(1)) + " " + new P(1).equals("a") + " " + new P(3).g());

    IO.println(f(new Q(2, "z")) + f("q") + f(new Q(-1, "z")));

    Object[] os = {"ab", 3, "c"};

    for (Object o : os) {

        if (!(o instanceof String s)) {
            continue;
        }

        IO.println(s + h(o));

    }

    Object v = 5;

    if (!(v instanceof Integer n)) {

        IO.println("not");

    } else {

        IO.println(n + 1);

    }

    Object w = "w";

    if (!(w instanceof String s)) throw new IllegalStateException();

    int k = 7;

    IO.println(s + k);

}
"#,
        expected_output: "true false 3\nz2nono\nabtrue\ncfalse\n6\nw7\n",
    },
    PositiveCase {
        name: "issue91_nested_record_patterns",
        source: r#"
sealed interface T permits Num, Add, Neg {}

record Num(int v) implements T {}

record Add(T l, T r) implements T {}

record Neg(T t) implements T {}

record Box<X>(X v) {}

static int ev(T t) {

    return switch (t) {

        case Num(int v) -> v;

        case Add(Num(var a), Num(var b)) -> a + b;

        case Add(Num a, Add b) -> ev(b);

        case Add(Num a, Neg b) -> 0;

        case Add(Add a, T b) -> 7;

        case Add(Neg a, var b) -> 8;

        case Neg(Num(int n)) -> -n;

        case Neg(Add x) -> -ev(x);

        case Neg(Neg(T in)) -> ev(in);

    };

}

static int len(Box<String> b) {

    return switch (b) {

        case Box<String>(String s) -> s.length();

    };

}

void main() {

    IO.println(ev(new Add(new Num(1), new Num(2))));

    IO.println(ev(new Neg(new Neg(new Num(4)))));

    IO.println(ev(new Add(new Neg(new Num(1)), new Num(2))));

    IO.println(len(new Box<>("abc")));

}
"#,
        expected_output: "3\n4\n8\n3\n",
    },
    PositiveCase {
        name: "issue91_static_import",
        source: r#"
import static java.lang.Math.*;

import static java.util.stream.Collectors.toList;

import static java.util.stream.Collectors.joining;

import java.util.stream.*;

void main() {

    IO.println(max(1, 2) + abs(-3) + (int) sqrt(16));

    IO.println(PI > 3);

    IO.println(Stream.of("a", "b").map(s -> s + pow(2, 1)).collect(joining("-")));

    IO.println(Stream.of(3, 4).map(x -> x * 2).collect(toList()));

}
"#,
        expected_output: "9\ntrue\na2.0-b2.0\n[6, 8]\n",
    },
    PositiveCase {
        name: "issue91_static_members",
        source: r#"
import java.util.*;

enum Dir {

    UP(0, -1), DOWN(0, 1);

    final int dx, dy;

    private static final Map<Integer, Dir> BY = new HashMap<>();

    static int made;

    static {
        for (Dir d : values()) {
            BY.put(d.dy, d);
            made++;
        }
    }

    Dir(int x, int y) {
        dx = x;
        dy = y;
    }

    static Dir of(int y) {
        return BY.get(y);
    }

    final int sum() {
        return dx + dy;
    }

}

interface K {
    int A = 1, B = 2;
}

record Pt(int x) {
    static int c = 3, d;
    static final int Z = 7;
}

class Base {
    static int n = 1;
    static String hi() {
        return "hi";
    }
    protected static final double RATE = 1.5;
}

class Sub extends Base implements K {
    int m() {
        return n + A;
    }
    static String two() {
        return hi() + hi();
    }
}

abstract class An {}
class Dog extends An {}
class Cat extends An {}

void main() {

    IO.println(Dir.of(1) + " " + Dir.made + " " + Dir.UP.sum() + Dir.DOWN.dy);

    IO.println(K.B + Pt.c + Pt.d + Pt.Z);

    Sub.n = 4;
    Sub s = new Sub();

    IO.println(Sub.n + " " + Base.n + " " + Sub.hi() + " " + s.m() + " " + Sub.two() + " " + s.hi() + " " + s.n + " " + Sub.A + " " + Sub.RATE);

    An a = 1 > 0 ? new Dog() : new Cat();

    IO.println(a instanceof Dog);

    var b = a == null ? new Dog() : new Cat();

    IO.println(b instanceof Cat);

    List<Integer> li = a == null ? new ArrayList<>() : List.of(1);
    IO.println(li);

    Runnable r = a != null ? () -> IO.println("L") : () -> IO.println("R");
    r.run();

}
"#,
        expected_output: "DOWN 2 -11\n12\n4 4 hi 5 hihi hi 4 1 1.5\ntrue\ntrue\n[1]\nL\n",
    },
    PositiveCase {
        name: "issue91_switch_expr",
        source: r#"
sealed interface Shape {}
record Circle(double r) implements Shape {}
record Rect(double w, double h) implements Shape {}

sealed interface Poly extends Shape {}
record Tri(double b, double h) implements Poly {}
record Sq(double a) implements Poly {}

enum Lv {
    LOW, HIGH }

static double area(Shape s) {
    return switch (s) {
        case Circle(double r) -> r;
        case Rect(double w, double h) -> w * h;
        case Tri(var b, var h) -> b * h / 2;
        case Sq q -> q.a() * q.a();
    };
}

static String kind(Shape s) {
    return switch (s) {
        case Circle c -> "c";
        case Rect r -> "r";
        case Poly p -> "p";
    };
}

static String old(int x) {

    return switch (x) {

        case 1: yield "one";

        case 2:
        case 3: {
            String s = "few";
            yield s + x;
        }

        case 4: x++;

        case 5: yield "f" + x;

        default:
        for (int i = 0; i < 10; i++) {
            if (i * i > x) yield "sq" + i;
        }

        yield "big";

    };

}

static int lv(Lv l) {
    return switch (l) {
        case LOW: yield 1;
        case HIGH: yield 2;
    };
}

void main() {

    IO.println(area(new Circle(2)) + area(new Rect(2, 3)) + area(new Tri(2, 3)) + area(new Sq(2)));

    IO.println(kind(new Tri(1, 1)) + kind(new Circle(1)));

    for (int i : new int[]{1, 2, 3, 4, 5, 9, 1000}) IO.println(old(i));

    IO.println(lv(Lv.HIGH));

    IO.println(switch (3) {
        case 3 -> {
            if (lv(Lv.LOW) == 1) {
                yield "deep";
            }
            yield "no";
        }
        default -> "d";
    });

    double d = switch (2) {
        case 2 -> {
            yield 1;
        }
        default -> 2.5;
    };

    IO.println(d);

}
"#,
        expected_output: "15.0\npc\none\nfew2\nfew3\nf5\nf5\nsq4\nbig\n2\ndeep\n1.0\n",
    },
    PositiveCase {
        name: "issue92_bounded_and_mixed",
        source: r#"
import java.util.*;

interface En {
    int id();
}
record U(int id, String name) implements En {}
record V(int id) implements En {}

class Repo<T extends En> {
    private final List<T> l = new ArrayList<>();
    void add(T t) {
        l.add(t);
    }
    T first() {
        return l.get(0);
    }
    Optional<T> find(int id) {
        for (T t : l) if (t.id() == id) return Optional.of(t);
        return Optional.empty();
    }
    List<T> all() {
        return l;
    }
    T max(Comparator<T> c) {
        T m = l.get(0);
        for (T t : l) if (c.compare(t, m) > 0) m = t;
        return m;
    }
}

class Animal {
    String s() {
        return "?";
    }
}
class Dog extends Animal {
    String s() {
        return "wan";
    }
}
class Cat extends Animal {
    String s() {
        return "nya";
    }
}

class Cage<T extends Animal> {
    T a;
    Cage(T a) {
        this.a = a;
    }
    String cry() {
        return a.s();
    }
}

static <T extends Comparable<T>> T best(List<T> l) {
    T b = l.get(0);
    for (T t : l) if (t.compareTo(b) > 0) b = t;
    return b;
}

static double total(List<? extends Number> l) {
    double d = 0;
    for (Number n : l) d += n.doubleValue();
    return d;
}

static void fill(List<? super Integer> l) {
    l.add(3);
}

static int cries(List<? extends Animal> l) {
    int n = 0;
    for (Animal a : l) n += a.s().length();
    return n;
}

void main() {

    Repo<U> r = new Repo<>();
    r.add(new U(1, "n"));
    r.add(new U(2, "mm"));
    IO.println(r.first().name());
    IO.println(r.find(2).get().name());
    IO.println(r.find(2).map(u -> u.name().length()).orElse(0));

    for (U u : r.all()) IO.println(u.name());
    IO.println(r.max((x, y) -> x.name().length() - y.name().length()).id());
    IO.println(r.find(5).isPresent());

    Cage<Dog> c = new Cage<>(new Dog());
    IO.println(c.cry() + c.a.s());

    IO.println(best(List.of(3, 9, 2)) + best(List.of("a", "z")).length());
    IO.println(total(List.of(1, 2, 3)));

    List<Integer> li = new ArrayList<>();
    fill(li);
    IO.println(li);
    IO.println(cries(List.of(new Dog(), new Cat())));

    for (Animal a : List.of(new Dog(), new Cat())) IO.println(a.s());

    for (En e : List.of(new U(1, "q"), new V(2))) IO.println(e.id());

    Object[] os = {1};
    for (Object o : List.of("ab", 3, 'c')) IO.println(o);
    IO.println(os.length);

    List<Animal> as = List.of(new Dog(), new Cat());
    List<Animal> bs = Arrays.asList(new Dog(), new Cat());
    IO.println(as.size() + bs.get(1).s());

    Map<String, Animal> ma = Map.of("d", new Dog());
    IO.println(ma.get("d").s());

}
"#,
        expected_output: "n\nmm\n2\nn\nmm\n2\nfalse\nwanwan\n10\n6.0\n[3]\n6\nwan\nnya\n1\n2\nab\n3\nc\n1\n2nya\nwan\n",
    },
    PositiveCase {
        name: "issue92_boxed_and_optional",
        source: r#"
import java.util.*;

import java.util.function.*;

import java.util.stream.*;

class Reg {
    Integer cached;
    Integer find(int x) {
        if (x > 0) {
            return x;
        }
        return null;
    }
    static Double half(int x) {
        return x % 2 == 0 ? x / 2.0 : null;
    }
    int prim() {
        return 4;
    }
}

static Integer find(int x) {
    if (x > 0) return x;
    return null;
}

static Boolean flag(int x) {
    return x == 0 ? null : x > 0;
}

static Character ch(String s) {
    return s.isEmpty() ? null : s.charAt(0);
}

static int fib(int n, Map<Integer, Integer> memo) {
    if (n < 2) return n;
    if (memo.containsKey(n)) return memo.get(n);
    int v = fib(n - 1, memo) + fib(n - 2, memo);
    memo.put(n, v);
    return v;
}

static int size(Map<Integer, List<String>> m, Set<String> s, List<int[]> l) {
    return m.size() + s.size() + l.size();
}

void main() {

    Integer a = 1, b = 2;
    IO.println(a.compareTo(b));
    IO.println(b.compareTo(1));
    Character x = 'c', y = 'a';
    IO.println(x.compareTo(y));
    Double d = 1.5;
    IO.println(d.compareTo(2.0));
    Long g = 5L;
    IO.println(g.compareTo(5L));
    Boolean t = true;
    IO.println(t.compareTo(false));

    IO.println(find(0));
    IO.println(find(3));
    IO.println(find(0) == null);
    Integer f = find(-1);
    if (f == null) IO.println("none");
    if (find(2) != null) IO.println(find(2) + 1);

    Reg r = new Reg();
    IO.println(r.find(0) == null);
    IO.println(r.cached == null);
    r.cached = 5;
    IO.println(r.cached + 1);
    IO.println(Reg.half(3) + " " + Reg.half(4));
    IO.println(flag(0) + " " + flag(1) + ch("") + ch("q"));

    IO.println(fib(30, new HashMap<>()));
    IO.println(size(new HashMap<>(), new HashSet<>(), new ArrayList<>()));
    IO.println(size(Map.of(), Set.of(), List.of()));

    OptionalInt m = Arrays.stream(new int[]{1, 2}).max();
    IO.println(m.getAsInt());
    IO.println(m);
    if (m.isPresent()) IO.println("p");
    m.ifPresent(v -> IO.println(v * 2));
    IO.println(m.orElseThrow());
    OptionalInt e = IntStream.empty().max();
    IO.println(e.isPresent() + " " + e + e.orElse(-1));

    OptionalDouble av = IntStream.of(1, 2).average();
    IO.println(av.getAsDouble());
    IO.println(av);
    IO.println(IntStream.of(4).average().orElse(0));

    Integer[] arr = {1, 3, 2};
    Arrays.sort(arr, (p, q) -> q - p);
    IO.println(Arrays.toString(arr));
    int[][] iv = {{3, 1}, {1, 2}};
    Arrays.sort(iv, (p, q) -> p[0] - q[0]);
    IO.println(iv[0][1]);
    Arrays.sort(iv, Comparator.comparingInt(p -> -p[0]));
    IO.println(iv[0][0]);
    String[] ss = {"bbb", "a"};
    Arrays.sort(ss, (p, q) -> p.length() - q.length());
    IO.println(ss[0]);

    Supplier<Supplier<Supplier<Integer>>> sss = () -> () -> () -> 3;
    IO.println(sss.get().get().get());
    Map<String, BinaryOperator<Integer>> ops = new HashMap<>();
    ops.put("+", (p, q) -> p + q);
    ops.put("*", (p, q) -> p * q);
    IO.println(ops.get("+").apply(3, 4) + ops.get("*").apply(3, 4));

    List<RuntimeException> ex = new ArrayList<>();
    ex.add(new IllegalStateException("bad"));
    IO.println(ex.get(0).getMessage());
    Integer w = a > 5 ? a : null;
    IO.println(w);

    try {
        int z = find(0);
        IO.println(z);
    } catch (NullPointerException n) {
        IO.println("NPE");
    }

    Map<String, Integer> mi = new HashMap<>();
    if (mi.get("k") == null) IO.println("nokey");
    Integer got = mi.get("k");
    IO.println(got == null);
    IO.println(new Reg().prim());

}
"#,
        expected_output: "-1\n1\n2\n-1\n0\n1\nnull\n3\ntrue\nnone\n3\ntrue\ntrue\n6\nnull 2.0\nnull truenullq\n832040\n0\n0\n2\nOptionalInt[2]\np\n4\n2\nfalse OptionalInt.empty-1\n1.5\nOptionalDouble[1.5]\n4.0\n[3, 2, 1]\n2\n3\na\n3\n19\nbad\nnull\nNPE\nnokey\ntrue\n4\n",
    },
    PositiveCase {
        name: "issue92_element_types",
        source: r#"
import java.util.*;

record Edge(int to, int w) {}

void main() {

    Queue<int[]> q = new ArrayDeque<>();
    q.add(new int[]{1, 2});
    q.offer(new int[]{3, 4});

    int[] c = q.poll();
    IO.println(c[1] + q.peek()[0]);

    while (!q.isEmpty()) {
        int[] d = q.poll();
        IO.println(d[0] + d[1]);
    }

    List<int[]> l = new ArrayList<>();
    l.add(new int[]{5, 6});
    for (int[] a : l) IO.println(a[0] * a[1]);
    IO.println(l.get(0).length);

    List<List<Integer>> g = new ArrayList<>();
    for (int i = 0; i < 3; i++) g.add(new ArrayList<>());
    g.get(0).add(2);
    g.get(0).add(1);
    g.get(1).add(2);

    for (int n : g.get(0)) IO.println(n);

    Map<String, List<Integer>> m = new TreeMap<>();
    m.put("a", List.of(1, 2));
    m.computeIfAbsent("b", k -> new ArrayList<>()).add(7);

    for (Map.Entry<String, List<Integer>> e : m.entrySet()) for (int v : e.getValue()) IO.println(e.getKey() + v);

    IO.println(m.getOrDefault("z", List.of()).size() + m.getOrDefault("a", new ArrayList<>()).get(1));

    Map<String, Map<String, Integer>> mm = new HashMap<>();
    mm.put("x", new HashMap<>());
    mm.get("x").put("y", 1);
    mm.get("x").merge("y", 5, Integer::sum);
    IO.println(mm.get("x").get("y") + 1);

    List<List<List<Integer>>> deep = new ArrayList<>();
    deep.add(new ArrayList<>());
    deep.get(0).add(new ArrayList<>(List.of(9)));
    IO.println(deep.get(0).get(0).get(0) + 1);

    Map<Integer, List<Edge>> graph = new HashMap<>();
    graph.computeIfAbsent(1, k -> new ArrayList<>()).add(new Edge(2, 5));

    for (Edge e : graph.get(1)) IO.println(e.to() + e.w());

    Map<String, int[]> arrs = new HashMap<>();
    arrs.put("p", new int[]{1, 2, 3});
    arrs.get("p")[1]++;
    IO.println(arrs.get("p")[1]);

    Optional<List<String>> o = Optional.of(List.of("k"));
    IO.println(o.get().get(0).length());

    List<Map<String, Integer>> lm = List.of(Map.of("a", 1), Map.of("a", 2));
    int t = 0;
    for (Map<String, Integer> x : lm) t += x.get("a");
    IO.println(t);

    List<Optional<Integer>> lo = List.of(Optional.of(1), Optional.empty());
    for (Optional<Integer> x : lo) IO.println(x.orElse(-1));

    Map<String, Set<Integer>> ms = new TreeMap<>();
    ms.computeIfAbsent("s", k -> new TreeSet<>()).add(3);
    for (int x : ms.get("s")) IO.println(x);

    List<StringBuilder> sbs = new ArrayList<>();
    sbs.add(new StringBuilder("ab"));
    sbs.get(0).append("c");
    IO.println(sbs.get(0).reverse());

    Deque<int[]> st = new ArrayDeque<>();
    st.push(new int[]{1});
    IO.println(st.pop()[0]);

}
"#,
        expected_output: "5\n7\n30\n2\n2\n1\na1\na2\nb7\n2\n7\n10\n7\n3\n1\n3\n1\n-1\n3\ncba\n1\n",
    },
    PositiveCase {
        name: "issue92_generic_classes",
        source: r#"
import java.util.*;

import java.util.function.*;

record Pair<A, B>(A first, B second) {

    static <X, Y> Pair<X, Y> of(X x, Y y) {
        return new Pair<>(x, y);
    }

    Pair<B, A> swap() {
        return new Pair<>(second, first);
    }

    <C> Pair<A, C> with(C c) {
        return new Pair<>(first, c);
    }

}

class Box<T> {

    private T v;
    Box(T v) {
        this.v = v;
    }
    T get() {
        return v;
    }
    void set(T t) {
        v = t;
    }

    <R> Box<R> map(Function<T, R> f) {
        return new Box<>(f.apply(v));
    }

    boolean same(Box<T> o) {
        return v.equals(o.v);
    }

}

class Node<T> {
    T val;
    Node<T> next;
    Node(T val) {
        this.val = val;
    }
}

class MyList<T> {

    private Node<T> head, tail;
    private int n;

    void add(T t) {
        Node<T> x = new Node<>(t);
        if (head == null) {
            head = x;
        } else {
            tail.next = x;
        }
        tail = x;
        n++;
    }

    T get(int i) {
        Node<T> c = head;
        while (i-- > 0) c = c.next;
        return c.val;
    }

    public Iterator<T> iterator() {
        List<T> l = new ArrayList<>();
        for (Node<T> c = head; c != null; c = c.next) l.add(c.val);
        return l.iterator();
    }

}

class Cache<K extends Comparable<K>, V> {
    private final Map<K, V> m = new TreeMap<>();
    void put(K k, V v) {
        m.put(k, v);
    }
    V get(K k) {
        return m.get(k);
    }
    Map<K, V> all() {
        return m;
    }
}

void main() {

    Pair<Integer, List<Integer>> p = new Pair<>(1, List.of(1, 2));
    IO.println(p.second().get(1) + p.first());

    IO.println(p.swap().first().size());
    IO.println(p.with("zz").second().length());

    var q = Pair.of("k", 3);
    IO.println(q.first().length() + q.second());

    Box<String> b = new Box<>("hello");
    IO.println(b.get().length());
    Box<Integer> bi = b.map(s -> s.length());
    IO.println(bi.get() + 1);
    IO.println(b.map(String::toUpperCase).get().charAt(0));

    b.set("x");
    IO.println(b.same(new Box<>("x")));

    Node<String> h = new Node<>("n1");
    h.next = new Node<>("node2");
    IO.println(h.next.val.length() + h.val.substring(1));

    MyList<String> l = new MyList<>();
    l.add("aa");
    l.add("b");
    IO.println(l.get(0).length());
    for (Iterator<String> it = l.iterator(); it.hasNext(); ) IO.println(it.next());

    Cache<String, List<Integer>> c = new Cache<>();
    c.put("a", new ArrayList<>(List.of(4)));
    c.get("a").add(6);
    IO.println(c.get("a").get(1));
    IO.println(c.all().get("a").size());

    List<Pair<String, Integer>> ps = new ArrayList<>();
    ps.add(new Pair<>("b", 2));
    ps.add(new Pair<>("a", 9));
    ps.add(Pair.of("ccc", 1));

    ps.sort(Comparator.comparing(Pair::first));
    IO.println(ps);
    ps.sort((x, y) -> x.second() - y.second());
    IO.println(ps.get(0).first().length());

    for (Pair<String, Integer> x : ps) {
        String f = x.first();
        int s = x.second();
        IO.println(f + s);
    }

    IO.println(ps.stream().map(x -> x.first().length()).toList());
    IO.println(ps.stream().mapToInt(x -> x.second()).sum());

    Map<String, Pair<Integer, Integer>> mp = new HashMap<>();
    mp.put("o", new Pair<>(1, 2));
    IO.println(mp.get("o").second() * 2);

    Box<Box<String>> bb = new Box<>(new Box<>("in"));
    IO.println(bb.get().get().length());

    Box<int[]> ba = new Box<>(new int[]{3, 4});
    IO.println(ba.get()[1]);

    Object o = p;
    if (o instanceof Pair<?, ?>(Integer a, List<?> z)) IO.println(a + z.size());

    if (q instanceof Pair<String, Integer>(String a, Integer z)) IO.println(a + z);

}
"#,
        expected_output: "3\n2\n2\n4\n5\n6\nH\ntrue\n51\n2\naa\nb\n6\n2\n[Pair[first=a, second=9], Pair[first=b, second=2], Pair[first=ccc, second=1]]\n3\nccc1\nb2\na9\n[3, 1, 1]\n12\n4\n2\n4\n3\nk3\n",
    },
    PositiveCase {
        name: "issue92_generic_interfaces",
        source: r#"
import java.util.*;

import java.util.function.*;

interface Shape<R> {
    R visit(Vis<R> v);
}

interface Vis<R> {
    R num(int n);
    R add(Ex a, Ex b);
}

interface Ex {
    <R> R accept(Vis<R> v);
}

record Num(int n) implements Ex {
    public <R> R accept(Vis<R> v) {
        return v.num(n);
    }
}

record Add(Ex a, Ex b) implements Ex {
    public <R> R accept(Vis<R> v) {
        return v.add(a, b);
    }
}

class Eval implements Vis<Integer> {
    public Integer num(int n) {
        return n;
    }
    public Integer add(Ex a, Ex b) {
        return a.accept(this) + b.accept(this);
    }
}

class Show implements Vis<String> {
    public String num(int n) {
        return "" + n;
    }
    public String add(Ex a, Ex b) {
        return "(" + a.accept(this) + "+" + b.accept(this) + ")";
    }
}

interface Conv<A, B> {
    B conv(A a);
    default <C> Conv<A, C> then(Conv<B, C> n) {
        return x -> n.conv(conv(x));
    }
}

class Tree<T extends Comparable<T>> {
    private class Nd {
        T v;
        Nd l, r;
        Nd(T v) {
            this.v = v;
        }
    }
    private Nd root;
    int size;
    void add(T v) {
        root = ins(root, v);
    }
    private Nd ins(Nd n, T v) {
        if (n == null) {
            size++;
            return new Nd(v);
        }
        int c = v.compareTo(n.v);
        if (c < 0) n.l = ins(n.l, v);
        else if (c > 0) n.r = ins(n.r, v);
        return n;
    }
    void walk(Consumer<T> f) {
        walk(root, f);
    }
    private void walk(Nd n, Consumer<T> f) {
        if (n == null) return;
        walk(n.l, f);
        f.accept(n.v);
        walk(n.r, f);
    }
}

class Ev<T> {
    private final Map<String, List<Consumer<T>>> hs = new HashMap<>();
    void on(String k, Consumer<T> c) {
        hs.computeIfAbsent(k, x -> new ArrayList<>()).add(c);
    }
    void fire(String k, T t) {
        for (Consumer<T> c : hs.getOrDefault(k, List.of())) c.accept(t);
    }
}

sealed interface Res<T> permits Ok, Err {}
record Ok<T>(T v) implements Res<T> {}
record Err<T>(String m) implements Res<T> {}

static Res<Integer> parse(String s) {
    try {
        return new Ok<>(Integer.parseInt(s));
    } catch (NumberFormatException e) {
        return new Err<>("bad " + s);
    }
}

class Base<T> {
    T t;
    Base(T t) {
        this.t = t;
    }
    T get() {
        return t;
    }
}
class Str extends Base<String> {
    Str(String s) {
        super(s);
    }
    int len() {
        return get().length();
    }
}

void main() {

    Ex e = new Add(new Num(1), new Add(new Num(2), new Num(3)));
    IO.println(e.accept(new Eval()));
    IO.println(e.accept(new Show()));

    Conv<String, Integer> c = s -> s.length();
    IO.println(c.then(n -> n * 2).conv("abc"));

    Tree<String> t = new Tree<>();
    t.add("m");
    t.add("a");
    t.add("z");
    t.add("a");
    t.walk(s -> IO.println(s.toUpperCase()));
    IO.println(t.size);

    Ev<String> ev = new Ev<>();
    ev.on("k", s -> IO.println(s.length()));
    ev.fire("k", "four");
    ev.fire("n", "x");

    for (String s : List.of("12", "x")) {
        String r = switch (parse(s)) {
            case Ok<Integer>(Integer v) -> "ok" + (v + 1);
            case Err<Integer>(String m) -> m;
        };
        IO.println(r);
    }

    IO.println(new Str("abcd").len());
    Base<List<String>> bl = new Base<>(List.of("q"));
    IO.println(bl.get().get(0).length());

}
"#,
        expected_output: "6\n(1+(2+3))\n6\nA\nM\nZ\n3\n4\nok13\nbad x\n4\n1\n",
    },
    PositiveCase {
        name: "issue92_grouping",
        source: r#"
import java.util.*;

import java.util.stream.*;

record Emp(String name, String dept, int pay) {}

void main() {

    Map<Integer, List<String>> g = Stream.of("a", "b", "cc").collect(Collectors.groupingBy(String::length));

    IO.println(g);

    for (Map.Entry<Integer, List<String>> e : g.entrySet()) {
        for (String s : e.getValue()) IO.println(e.getKey() + s.toUpperCase());
    }

    IO.println(g.get(1).get(0).length());

    List<Emp> es = List.of(new Emp("a", "x", 3), new Emp("b", "y", 5), new Emp("c", "x", 8));

    Map<String, List<Emp>> by = es.stream().collect(Collectors.groupingBy(Emp::dept));

    IO.println(by.get("x").size() + by.get("x").get(1).name());

    Map<String, Long> cnt = es.stream().collect(Collectors.groupingBy(Emp::dept, Collectors.counting()));

    IO.println(cnt);

    Map<String, Integer> sum = es.stream().collect(Collectors.groupingBy(e -> e.dept(), TreeMap::new, Collectors.summingInt(Emp::pay)));

    IO.println(sum);

    Map<String, Double> avg = es.stream().collect(Collectors.groupingBy(Emp::dept, Collectors.averagingInt(Emp::pay)));

    IO.println(avg.get("x") + 1);

    Map<String, List<String>> names = es.stream().collect(Collectors.groupingBy(Emp::dept, Collectors.mapping(Emp::name, Collectors.toList())));

    for (String n : names.get("x")) IO.println(n);

    Map<String, String> js = es.stream().collect(Collectors.groupingBy(Emp::dept, Collectors.mapping(e -> e.name(), Collectors.joining("/"))));

    IO.println(js);

    Map<Boolean, Long> p = es.stream().collect(Collectors.partitioningBy(e -> e.pay() > 4, Collectors.counting()));

    IO.println(p + " " + p.get(true));

    Map<Boolean, List<Emp>> q = es.stream().collect(Collectors.partitioningBy(e -> e.pay() > 4));

    IO.println(q.get(true).get(0).name());

    Map<String, Map<Integer, List<Emp>>> nest = es.stream().collect(Collectors.groupingBy(Emp::dept, Collectors.groupingBy(Emp::pay)));

    IO.println(nest.get("x").get(3).get(0).name());

    Map<String, Optional<Emp>> top = es.stream().collect(Collectors.groupingBy(Emp::dept, Collectors.maxBy(Comparator.comparingInt(Emp::pay))));

    IO.println(top.get("x").get().name());

    long c = es.stream().collect(Collectors.counting());
    IO.println(c);

    Set<String> ds = es.stream().map(Emp::dept).collect(Collectors.toSet());
    IO.println(ds);

    TreeMap<String, List<Emp>> tm = es.stream().collect(Collectors.groupingBy(Emp::dept, TreeMap::new, Collectors.toList()));
    IO.println(tm.firstKey());

}
"#,
        expected_output: "{1=[a, b], 2=[cc]}\n1A\n1B\n2CC\n1\n2c\n{x=2, y=1}\n{x=11, y=5}\n6.5\na\nc\n{x=a/c, y=b}\n{false=1, true=2} 2\nb\na\nc\n3\n[x, y]\nx\n",
    },
    PositiveCase {
        name: "issue92_inherited_type_args",
        source: r#"
import java.util.*;

import java.util.function.*;

import java.util.stream.*;

abstract class Animal<T> {
    abstract T make();
    T twice() {
        make();
        return make();
    }
}

class Num extends Animal<Integer> {
    int n;
    Integer make() {
        return ++n;
    }
}

interface Repo<K, V> {
    void save(K k, V v);
    V find(K k);
    default V must(K k) {
        V v = find(k);
        if (v == null) throw new IllegalArgumentException("no " + k);
        return v;
    }
}

class MemRepo implements Repo<String, List<Integer>> {
    private final Map<String, List<Integer>> m = new HashMap<>();
    public void save(String k, List<Integer> v) {
        m.put(k, v);
    }
    public List<Integer> find(String k) {
        return m.get(k);
    }
}

class Stack2<T> {
    private final List<T> l = new ArrayList<>();
    void push(T t) {
        l.add(t);
    }
    T pop() {
        return l.remove(l.size() - 1);
    }
    boolean isEmpty() {
        return l.isEmpty();
    }
}

static <T> List<T> rep(T t, int n) {
    List<T> l = new ArrayList<>();
    for (int i = 0; i < n; i++) l.add(t);
    return l;
}

static <A, B> List<B> map(List<A> l, Function<A, B> f) {
    List<B> r = new ArrayList<>();
    for (A a : l) r.add(f.apply(a));
    return r;
}

static <K, V extends Comparable<V>> K argmax(Map<K, V> m) {
    K k = null;
    V best = null;
    for (Map.Entry<K, V> e : m.entrySet()) if (best == null || e.getValue().compareTo(best) > 0) {
        k = e.getKey();
        best = e.getValue();
    }
    return k;
}

void main() {

    Map<String, Integer> tm = Stream.of("cc", "a", "bbb", "a").collect(Collectors.toMap(s -> s, String::length, Integer::sum, TreeMap::new));
    IO.println(tm);

    IO.println(new Num().twice() + 1);

    Repo<String, List<Integer>> r = new MemRepo();
    r.save("a", List.of(4, 5));
    IO.println(r.must("a").get(1) + 1);
    try {
        r.must("z");
    } catch (IllegalArgumentException e) {
        IO.println(e.getMessage());
    }

    Stack2<int[]> s = new Stack2<>();
    s.push(new int[]{7});
    IO.println(s.pop()[0]);
    IO.println(s.isEmpty());

    IO.println(rep("ab", 2).get(1).length());
    for (int x : map(List.of("a", "bb"), String::length)) IO.println(x + 1);
    IO.println(map(List.of(1, 2), x -> "n" + x));

    IO.println(argmax(Map.of("p", 1, "q", 5)));

    Map<String, Integer> cnt = new TreeMap<>();
    for (String w : "b a b".split(" ")) cnt.merge(w, 1, Integer::sum);
    List<Map.Entry<String, Integer>> es = new ArrayList<>(cnt.entrySet());
    es.sort((a, b) -> b.getValue() - a.getValue());
    IO.println(es.get(0).getKey().length() + es.get(0).getValue());

    es.sort((a, b) -> a.getKey().compareTo(b.getKey()));
    IO.println(es);
    for (var e : es) IO.println(e.getKey().toUpperCase());

}
"#,
        expected_output: "{a=2, bbb=3, cc=2}\n3\n6\nno z\n7\ntrue\n2\n2\n3\n[n1, n2]\nq\n3\n[a=1, b=2]\nA\nB\n",
    },
    PositiveCase {
        name: "issue92_priority_queue",
        source: r#"
import java.util.*;

record Task(String n, int p) implements Comparable<Task> {
    public int compareTo(Task o) {
        return Integer.compare(p, o.p);
    }
}

class Sched {
    private final Queue<Task> q = new PriorityQueue<>();
    private final PriorityQueue<int[]> r = new PriorityQueue<>((a, b) -> b[0] - a[0]);
    void add(Task t) {
        q.offer(t);
        r.add(new int[]{t.p()});
    }
    String next() {
        return q.isEmpty() ? "-" : q.poll().n();
    }
    int top() {
        int[] x = r.peek();
        return x[0];
    }
}

static int drain(Queue<Integer> q) {
    int s = 0, i = 1;
    while (!q.isEmpty()) s += q.poll() * i++;
    return s;
}

void main() {

    Queue<Integer> q = new PriorityQueue<>();
    q.add(5);
    q.add(1);
    q.offer(4);
    q.add(2);
    q.add(3);
    IO.println(q);
    IO.println(q.size() + " " + q.peek() + q.contains(4));
    for (int v : q) IO.print(v + " ");
    IO.println();
    q.remove(4);
    IO.println(q);
    IO.println(q.poll());
    IO.println(q);
    IO.println(q.remove());
    IO.println(q);

    IO.println(drain(q));
    IO.println(q.poll() == null);
    IO.println(q.peek());

    PriorityQueue<Integer> p = new PriorityQueue<>(List.of(9, 3, 7, 1, 8, 2));
    IO.println(p);
    p.addAll(List.of(0, 5));
    IO.println(p);
    for (Integer v : p) IO.print(v + ",");
    IO.println();
    IO.println(p.stream().mapToInt(v -> v).sum());
    IO.println(new ArrayList<>(p));
    IO.println(drain(p));

    Queue<Integer> mx = new PriorityQueue<>(Comparator.reverseOrder());
    mx.addAll(List.of(1, 9, 5));
    IO.println(mx.poll());
    mx.clear();
    IO.println(mx.isEmpty());

    Queue<int[]> d = new PriorityQueue<>((a, b) -> a[1] - b[1]);
    d.add(new int[]{1, 9});
    d.add(new int[]{2, 3});
    IO.println(d.poll()[0]);

    Queue<Task> t = new PriorityQueue<>(Comparator.comparing(Task::n));
    t.add(new Task("z", 1));
    t.add(new Task("b", 2));
    IO.println(t.poll().n());

    Sched s = new Sched();
    s.add(new Task("lo", 9));
    s.add(new Task("hi", 1));
    IO.println(s.next() + s.next() + s.next() + s.top());

    Queue<String> plain = new LinkedList<>();
    plain.add("k");
    IO.println(plain.poll().length());
    IO.println(plain.poll());

}
"#,
        expected_output: "[1, 2, 4, 5, 3]\n5 1true\n1 2 4 5 3 \n[1, 2, 3, 5]\n1\n[2, 5, 3]\n2\n[3, 5]\n13\ntrue\nnull\n[1, 3, 2, 9, 8, 7]\n[0, 3, 1, 5, 8, 7, 2, 9]\n0,3,1,5,8,7,2,9,\n35\n[0, 3, 1, 5, 8, 7, 2, 9]\n215\n9\ntrue\n2\nb\nhilo-9\n1\nnull\n",
    },
    PositiveCase {
        name: "issue93_casts_switch_lambdas",
        source: r#"
import java.util.*;

import java.util.function.*;

sealed interface S permits C, R, T {}
record C(int r) implements S {}
record R(int w) implements S {}
static final class T implements S {}

interface I {}
class K {}
class KI extends K implements I {}
final class Fin implements I {}
enum E {
    A, B;
    int v() {
        return ordinal();
    }
    static E first() {
        return A;
    }
}

static String f(S s) {
    switch (s) {
        case C c -> {
            return "c" + c.r();
        }
        case R r -> {
            return "r";
        }
        case T t -> {
            return "t";
        }
    }
}

static void g(Object o) {
    switch (o) {
        case String s when s.isEmpty() -> IO.println("empty");
        case String s -> IO.println(s);
        case null -> IO.println("null");
        default -> IO.println("other");
    }
}

static void h(E e) {
    switch (e) {
        case A -> IO.println("a");
    }
    switch (3) {
        case 1: IO.println("1");
    }
    switch ("x") {
        case "y" -> IO.println("y");
    }
}

static int run(Function<Integer, Integer> f) {
    return f.apply(2);
}
static void run2(Runnable r) {
    r.run();
}

void main() {

    IO.println(f(new C(1)) + f(new T()));
    g("");
    g("q");
    g(null);
    g(1);
    h(E.A);
    I i = new KI();
    K k = (K) i;
    IO.println(k instanceof I);
    K k2 = new KI();
    I i2 = (I) k2;
    IO.println(i2 instanceof KI);
    Object o = "s";
    IO.println((String) o + (o instanceof Integer));
    S s = new C(2);
    if (s instanceof C c) IO.println(((C) s).r());
    Number n = 3;
    IO.println(n instanceof Integer);

    Function<Integer, Integer> a = x -> {
        if (x > 0) return 1;
        else return -1;
    };
    Function<Integer, Integer> b = x -> {
        throw new IllegalStateException();
    };
    Supplier<Integer> c = () -> {
        while (true) {
        }
    };
    Function<Integer, Integer> d = x -> {
        switch (x) {
            case 1: return 5;
            default: return 6;
        }
    };
    IO.println(a.apply(1) + d.apply(1) + run(x -> {
        int y = x;
        return y * 2;
    }));
    run2(() -> {
        IO.println("r");
    });
    Consumer<Integer> co = x -> {
        if (x > 0) return;
        IO.println("neg");
    };
    co.accept(-1);
    BiFunction<Integer, Integer, Integer> bf = (x, y) -> {
        return x + y;
    };
    IO.println(bf.apply(1, 2));
    Comparator<String> cm = (x, y) -> {
        return x.length() - y.length();
    };
    IO.println(cm.compare("a", "bb"));

    IO.println(E.first().v() + E.B.v() + E.valueOf("B").ordinal() + E.values().length);
    int x = 0;
    x++;
    ++x;
    x += 1;
    new K();
    f(s);
    (x)++;
    IO.println(x);
    for (int p = 0, q = 9; p < q; p += 3, q--) IO.print(p);
    IO.println();
    Map<String, Integer> m = new HashMap<>();
    m.put("a", 1);
    m.computeIfAbsent("b", z -> 3);
    m.forEach((kk, v) -> {
        IO.println(kk + v);
    });
    List.of(3, 1).forEach(z -> {
        IO.print(z);
    });
    IO.println(List.of(1, 2).stream().reduce(0, (z, y) -> z + y));

}
"#,
        expected_output: "c1t\nempty\nq\nnull\nother\na\ntrue\ntrue\nsfalse\n2\ntrue\n10\nr\nneg\n3\n-1\n4\n4\n036\na1\nb3\n313\n",
    },
    PositiveCase {
        name: "issue93_declarations",
        source: r#"
import java.util.*;

import java.util.function.*;

interface A {
    default String f() {
        return "A";
    }
}
interface B {
    default String f() {
        return "B";
    }
}
interface B2 extends B {
    default String f() {
        return "B2";
    }
}
interface A2 extends A {
}

class C implements A, B {
    public String f() {
        return A.super.f() + B.super.f();
    }
}
class D implements B, B2 {}
class E1 implements A, A2 {}
class F0 {
    public String f() {
        return "F0";
    }
}
class F extends F0 implements A, B {}
class G extends C implements A, B {}
interface Both extends A, B {
    default String f() {
        return "Both";
    }
}
class H implements Both, A {}

interface Sh extends Comparable<Sh> {
    double area();
    default int compareTo(Sh o) {
        return Double.compare(area(), o.area());
    }
}
record Sq(double s) implements Sh {
    public double area() {
        return s * s;
    }
}

interface N1 {
    void go();
}
interface N2 extends N1 {
    default void go() {
        IO.println("n2");
    }
}
class N implements N2 {}

abstract class Ab implements Comparable<Ab> {
    int k;
    abstract int key();
    public int compareTo(Ab o) {
        return key() - o.key();
    }
}
class Ab1 extends Ab {
    Ab1(int k) {
        this.k = k;
    }
    int key() {
        return k;
    }
}

interface HasStatic {
    static int s() {
        return priv() + 1;
    }
    private static int priv() {
        return 1;
    }
    private int q() {
        return 5;
    }
    default int r() {
        return q();
    }
    int K = 3;
}
class HS implements HasStatic {}

abstract class Late implements Comparable<Late>, Runnable {}

class Res implements AutoCloseable {
    public void close() {
        IO.println("close");
    }
}

class Eq {
    int v;
    Eq(int v) {
        this.v = v;
    }
    @Override public boolean equals(Object o) {
        return o instanceof Eq e && e.v == v;
    }
    @Override public int hashCode() {
        return v;
    }
    @Override public String toString() {
        return "Eq" + v;
    }
    boolean equals(Eq a, Eq b) {
        return a.equals(b);
    }
}

interface Calc {
    int applyAsInt(int a, int b);
}
enum Op implements Calc {
    ADD {
        public int applyAsInt(int a, int b) {
            return a + b;
        }
    }, SUB {
        public int applyAsInt(int a, int b) {
            return a - b;
        }
    }
}

enum Lv {
    LO, HI }

void main() {

    IO.println(new C().f() + new D().f() + new E1().f() + new F().f() + new G().f() + new H().f());
    List<Sh> l = new ArrayList<>(List.of(new Sq(3), new Sq(1)));
    Collections.sort(l);
    IO.println(l);
    new N().go();
    List<Ab> ab = new ArrayList<>(List.of(new Ab1(4), new Ab1(2)));
    Collections.sort(ab);
    IO.println(ab.get(0).k);
    IO.println(HasStatic.s() + new HS().r() + HasStatic.K + HS.K);

    try (Res r = new Res()) {
        IO.println("in");
    }
    IO.println(new Eq(1).equals(new Eq(1)) + " " + new Eq(2));
    IO.println(Op.SUB.applyAsInt(5, 3));
    List<Lv> lv = new ArrayList<>(List.of(Lv.HI, Lv.LO));
    Collections.sort(lv);
    IO.println(lv);

}
"#,
        expected_output: "ABB2AF0ABBoth\n[Sq[s=1.0], Sq[s=3.0]]\nn2\n2\n13\nin\nclose\ntrue Eq2\n2\n[LO, HI]\n",
    },
    PositiveCase {
        name: "issue93_final_fields",
        source: r#"
import java.util.*;

class Acc {
    private final int id;
    private final List<Integer> log = new ArrayList<>();
    final int[] a = {1, 2};
    private static int next = 1;
    final String tag;
    {
        tag = "t";
    }
    Acc() {
        this(next++);
    }
    Acc(int id) {
        this.id = id;
    }
    void add(int x) {
        log.add(x);
        a[0]++;
    }
    int id() {
        return id;
    }
    int sum() {
        int s = a[0];
        for (int x : log) s += x;
        return s;
    }
}

class Two {
    final int x;
    final int y;
    Two(boolean b) {
        if (b) {
            x = 1;
        } else {
            x = 2;
        }
        y = x + 1;
    }
}

class Base {
    final int v;
    protected int w;
    Base(int v) {
        this.v = v;
    }
}
class Sub extends Base {
    final int z;
    Sub() {
        super(3);
        z = v + 1;
        w = 5;
    }
    int all() {
        return v + w + z;
    }
}

record P(int x, int y) {
    P {
        if (x < 0) x = 0;
    }
    P(int x) {
        this(x, 1);
    }
    static int count = 0;
    static final int MAX = 9;
    int s() {
        count++;
        return x + y;
    }
}

record Q(int a) {
    Q(int a) {
        this.a = a * 2;
    }
}

enum Color {
    RED("r"), BLUE("b");
    private final String code;
    Color(String c) {
        code = c;
    }
    String code() {
        return code;
    }
}

static int f(final int x, final int[] a) {
    a[0] = x;
    return a[0];
}

static int g(int x) {
    x = x + 1;
    x++;
    return x;
}

void main() {

    Acc a = new Acc();
    a.add(4);
    IO.println(a.id() + " " + a.sum() + a.tag);
    IO.println(new Two(true).y + new Two(false).y);
    IO.println(new Sub().all());

    P p = new P(-3, 2);
    IO.println(p + " " + p.s() + P.count + P.MAX + new P(4));
    IO.println(new Q(4));
    IO.println(Color.RED.code());
    IO.println(f(2, new int[1]) + g(1));

    final int k;
    if (p.x() == 0) k = 1;
    else k = 2;
    IO.println(k);
    final int m;
    m = 3;
    IO.println(m);
    for (final int q : new int[]{1, 2}) IO.println(q);

}
"#,
        expected_output: "1 6t\n5\n12\nP[x=0, y=2] 219P[x=4, y=1]\nQ[a=8]\nr\n5\n1\n3\n1\n2\n",
    },
    PositiveCase {
        name: "issue93_generics_and_boxing",
        source: r#"
import java.util.*;

import java.util.function.*;

import java.util.stream.*;

class Animal {
    String s() {
        return "?";
    }
}
class Dog extends Animal {
    String s() {
        return "wan";
    }
}

static int n(List<? extends Animal> l) {
    return l.size();
}

static <T extends Animal> String first(List<T> l) {
    return l.get(0).s();
}

static int all(List<Animal> l) {
    return l.size();
}

static int any(List<?> l) {
    return l.size();
}

static int objs(Collection<? extends Animal> l) {
    return l.size();
}

void main() {

    List<Dog> d = new ArrayList<>();
    d.add(new Dog());
    IO.println(n(d) + first(d) + any(d));
    IO.println(all(new ArrayList<>(d)) + all(List.of(new Dog(), new Dog())));

    List<Animal> as = new ArrayList<>(d);
    IO.println(all(as));
    IO.println(all(d.stream().collect(Collectors.toList())));

    Queue<Integer> q = new LinkedList<>();
    q.offer(1);
    q.offer('a' - 90);
    Deque<Double> dq = new ArrayDeque<>();
    dq.push(1.5);
    dq.addFirst(2.0);
    dq.offerLast(3.0);
    dq.addLast(4.5);
    IO.println(q + " " + dq);
    Deque<Character> cs = new ArrayDeque<>();
    cs.push('(');
    IO.println(cs.peek() == '(');
    Deque<Animal> da = new ArrayDeque<>();
    da.push(new Dog());
    IO.println(da.peek().s());
    Queue<Object> qo = new LinkedList<>();
    qo.offer("a");
    qo.offer(1);
    IO.println(qo);

    long c = List.of(1, 2).stream().count();
    int ci = (int) List.of(1, 2).stream().filter(x -> x > 1).count();
    IO.println(c + ci);
    IO.println(IntStream.range(0, 4).count());
    if (Stream.of(1).count() == 1) IO.println("one");
    double r = Stream.of(1, 2).count() / 4.0;
    IO.println(r);
    Long bc = Stream.of(1).count();
    IO.println(bc);
    long rr = Math.round(2.5);
    int ri = Math.round(2.5f);
    IO.println(rr + ri);

    Double dd = 1.0;
    Double de = 1 + 0.5;
    Long l = 1L;
    Long l2 = l + 1;
    Integer i = 'a' + 1;
    Character ch = 'a';
    Object o = 1;
    Number nn = 1;
    double pd = 1;
    long pl = 'a';
    IO.println("" + dd + de + l2 + i + ch + o + nn + pd + pl);
    dd = 2.5;
    dd += 1;
    IO.println(dd);
    Float ff = 1f;
    IO.println(ff);
    Integer bx = 5;
    IO.println(bx.toString().length() + bx.compareTo(3) + bx.hashCode() + bx.intValue());
    for (Integer e : List.of(1, 2)) IO.print(e.equals(1) + " ");
    for (var e : List.of(3)) IO.println(e.toString());
    Object ob = 3;
    if (ob instanceof Integer w) IO.println(w.compareTo(1));

    ArrayList<Integer> al = new ArrayList<>(List.of(1, 2));
    List<Integer> li = Arrays.asList(3, 4);
    LinkedList<String> ll = new LinkedList<>();
    IO.println(al + "" + li + ll);
    Collections.sort(al);
    List<String> ss = new ArrayList<>(List.of("b", "a"));
    Collections.sort(ss);
    IO.println(ss + Collections.max(ss));

}
"#,
        expected_output: "1wan1\n3\n1\n1\n[1, 7] [2.0, 1.5, 3.0, 4.5]\ntrue\nwan\n[a, 1]\n3\n4\none\n0.5\n1\n6\n1.01.5298a111.097\n3.5\n1.0\n12\ntrue false 3\n1\n[1, 2][3, 4][]\n[a, b]b\n",
    },
    PositiveCase {
        name: "issue93_private_members",
        source: r#"
import java.util.*;

import java.util.function.*;

class Animal {
    private String name;
    Animal(String n) {
        name = n;
    }
    String getName() {
        return name;
    }
    protected int age = 2;
    private String secret() {
        return "s";
    }
    boolean same(Animal o) {
        return name.equals(o.name);
    }
    String s2() {
        return secret();
    }
}

class Dog extends Animal {
    private String name = "dog";
    Dog(String n) {
        super(n);
    }
    String hi() {
        return name + getName() + age + this.name;
    }
}

static class S {
    private static final S I = new S();
    private int c;
    private S() {}
    static S get() {
        return I;
    }
    int inc() {
        return ++c;
    }
    static class B {
        private int v;
        private B() {}
    }
    static int useB() {
        B b = new B();
        b.v = 3;
        return b.v;
    }
}

static class Out {
    private int x = 1;
    class In {
        private int y = x + 1;
        int f() {
            return x + y;
        }
    }
    static class Ch extends Out {
        int g() {
            return ((Out) this).x;
        }
    }
    int h() {
        return new In().y;
    }
}

class Sup {
    private int p = 5;
    Runnable r() {
        return new Runnable() {
            public void run() {
                IO.println(p);
                p++;
            }
        };
    }
    int p() {
        return p;
    }
}

void main() {

    IO.println(new Dog("pochi").hi());
    IO.println(new Dog("a").same(new Dog("a")));
    IO.println(new Dog("a").s2());
    IO.println(S.get().inc() + S.get().inc() + S.useB());
    IO.println(new Out().h() + new Out.Ch().g());
    Sup s = new Sup();
    s.r().run();
    IO.println(s.p());

}
"#,
        expected_output: "dogpochi2dog\ntrue\ns\n6\n3\n5\n6\n",
    },
    PositiveCase {
        name: "issue93_try_assignment",
        source: r#"
import java.util.*;

static int parse(String s) {
    int n;
    try {
        n = Integer.parseInt(s);
    } catch (NumberFormatException e) {
        n = -1;
    }
    return n;
}

static int ret(String s) {
    int n;
    try {
        n = Integer.parseInt(s);
    } catch (NumberFormatException e) {
        return -2;
    }
    return n;
}

static int thr(String s) {
    int n;
    try {
        n = Integer.parseInt(s);
    } catch (NumberFormatException e) {
        throw new IllegalArgumentException("bad");
    }
    return n + 1;
}

static int fin() {
    int n;
    try {
        IO.println("t");
    } finally {
        n = 7;
    }
    return n;
}

static int loop(Iterator<String> it) {
    int n;
    while (true) {
        try {
            n = Integer.parseInt(it.next());
            break;
        } catch (NumberFormatException e) {
            IO.println("again");
        }
    }
    return n;
}

static int pre() {
    int n = 0;
    try {
        n = Integer.parseInt("x");
    } catch (Exception e) {
        IO.println("c" + n);
    }
    return n;
}

static int nested(String s) {
    int n;
    try {
        try {
            n = Integer.parseInt(s);
        } finally {
            IO.println("f");
        }
    } catch (RuntimeException e) {
        n = 9;
    }
    return n;
}

static int multi(String s) {
    int n;
    try {
        n = Integer.parseInt(s);
    } catch (NumberFormatException | NullPointerException e) {
        n = 1;
    } finally {
        IO.println("z");
    }
    return n;
}

void main() {

    IO.println(parse("5") + parse("x"));
    IO.println(ret("8") + ret("x"));
    IO.println(thr("1"));
    IO.println(fin());
    IO.println(loop(List.of("a", "3").iterator()));
    IO.println(pre());
    IO.println(nested("q"));
    IO.println(multi("4"));

    String line;
    try {
        line = "ok";
        IO.println(line);
    } catch (RuntimeException e) {
        IO.println("no");
    }

}
"#,
        expected_output: "4\n6\n2\nt\n7\nagain\n3\nc0\n0\nf\n9\nz\n4\nok\n",
    },
    PositiveCase {
        name: "issue95_streams",
        source: r#"
import java.util.*;

import java.util.stream.*;

void main() {

    IO.println(Stream.generate(() -> "a").limit(2).toList());
    int[] n = {0};
    IO.println(Stream.generate(() -> n[0]++).limit(4).map(x -> x * 2).toList());
    Stream<Integer> g = Stream.generate(() -> 5);
    IO.println(g.limit(3).mapToInt(x -> x).sum());
    Random r = new Random(1);
    IO.println(Stream.generate(() -> r.nextInt(6)).limit(5).allMatch(x -> x >= 0 && x < 6));
    IO.println(Stream.generate(() -> "z").limit(3).collect(Collectors.joining("-")));
    IO.println(Stream.generate(() -> 1).peek(x -> IO.print("p")).limit(0).count());
    IO.println(Stream.generate(() -> n[0]++).takeWhile(x -> x < 7).toList());
    IO.println(Stream.generate(() -> "q").findFirst().get());

    IO.println(Stream.of(1, 2).mapToLong(x -> x).sum());
    IO.println(IntStream.rangeClosed(1, 20).mapToLong(x -> x).reduce(1L, (a, b) -> a * b));
    long t = Stream.of("aa", "b").mapToLong(String::length).sum();
    IO.println(t);
    IO.println(Stream.of(3000000000L, 1L).mapToLong(x -> x).max().getAsLong());
    IO.println(Stream.of(1, 2).mapToLong(x -> x * 10L).boxed().toList());
    IO.println(Stream.of(1, 2, 4).mapToLong(x -> x).average().getAsDouble());

    int[] arr = {1, 2, 3};
    IO.println(IntStream.of(arr).sum());
    IO.println(IntStream.of(new int[]{4, 5}).max().getAsInt());
    IO.println(IntStream.of(arr).map(x -> x * x).boxed().toList());
    IO.println(IntStream.of(7).sum() + IntStream.of(1, 2).sum());
    IO.println(DoubleStream.of(new double[]{1.5, 2}).sum());
    IO.println(IntStream.of(arr).anyMatch(x -> x == 3));
    IntStream is = IntStream.of(arr);
    IO.println(is.filter(x -> x > 1).count());
    IO.println(LongStream.of(1L, 2L).sum());
    IO.println(Arrays.toString(IntStream.of(arr).toArray()));
    IO.println(DoubleStream.of(3).sum());

}
"#,
        expected_output: "[a, a]\n[0, 2, 4, 6]\n15\ntrue\nz-z-z\n0\n[4, 5, 6]\nq\n3\n2432902008176640000\n3\n3000000000\n[10, 20]\n2.3333333333333335\n6\n5\n[1, 4, 9]\n10\n3.5\ntrue\n2\n3\n[1, 2, 3]\n3.0\n",
    },
    PositiveCase {
        name: "issue95_system_and_text",
        source: r#"
import java.util.*;

void main() {

    long s = System.currentTimeMillis();
    long n = System.nanoTime();
    int k = 0;
    for (int i = 0; i < 1000; i++) k += i;
    long e = System.nanoTime() - n;
    IO.println(s > 1700000000000L);
    IO.println(e >= 0);
    IO.println(System.currentTimeMillis() - s < 60000);
    double sec = (System.nanoTime() - n) / 1e9;
    IO.println(sec < 60 && k == 499500);
    IO.println("a" + System.lineSeparator() + "b");

    System.out.format("%d %s%n", 1, "x");
    System.out.format("done%n");
    System.out.printf("%03d%n", 7);

    IO.println(Integer.BYTES + Integer.SIZE + Long.BYTES + Long.SIZE + Double.BYTES + Character.BYTES + Byte.SIZE + Short.BYTES + Float.SIZE);
    IO.println(Character.compare('a', 'b') + " " + Character.compare('c', 'a') + Character.compare('x', 'x'));
    IO.println(Math.toIntExact(3L) + 1);
    long big = 1L << 40;
    try {
        IO.println(Math.toIntExact(big));
    } catch (ArithmeticException x) {
        IO.println(x.getMessage());
    }

    CharSequence c = "abc";
    IO.println(c.length() + "" + c.charAt(1) + c);
    IO.println(len("hello") + "" + new StringBuilder().append("abcdef", 1, 3).append("xyz", 0, 0).append('!'));
    StringBuilder sb = new StringBuilder("0123");
    IO.println(new StringBuilder("a").append(sb, 2, 4));
    try {
        new StringBuilder().append("abc", 1, 9);
    } catch (IndexOutOfBoundsException x) {
        IO.println(x.getMessage());
    }

    int[] a = new int[4];
    Arrays.setAll(a, i -> i * i);
    IO.println(Arrays.toString(a));
    double[] d = new double[3];
    Arrays.setAll(d, i -> i / 2.0);
    IO.println(Arrays.toString(d));
    String[] ss = new String[2];
    Arrays.setAll(ss, i -> "s" + i);
    IO.println(ss[1].length() + ss[0]);
    int[][] g = new int[2][];
    Arrays.setAll(g, i -> new int[i + 1]);
    IO.println(g[1].length);
    long[] l = new long[2];
    Arrays.setAll(l, i -> i + 1L);
    IO.println(l[1]);

}

static int len(CharSequence s) {
    return s.length();
}
"#,
        expected_output: "true\ntrue\ntrue\ntrue\na\nb\n1 x\ndone\n007\n160\n-1 20\n4\ninteger overflow\n3babc\n5bc!\na23\nRange [1, 9) out of bounds for length 3\n[0, 1, 4, 9]\n[0.0, 0.5, 1.0]\n2s0\n2\n2\n",
    },
    PositiveCase {
        name: "issue95_time_and_sorted_maps",
        source: r#"
import java.time.*;

import java.util.*;

static String kind(DayOfWeek d) {
    return switch (d) {
        case SATURDAY, SUNDAY -> "off";
        default -> "on";
    };
}

static int all(DayOfWeek d) {
    return switch (d) {
        case MONDAY -> 1;
        case TUESDAY -> 2;
        case WEDNESDAY -> 3;
        case THURSDAY -> 4;
        case FRIDAY -> 5;
        case SATURDAY -> 6;
        case SUNDAY -> 7;
    };
}

static String season(Month m) {
    switch (m) {
        case MARCH: case APRIL: case MAY: return "spring";
        case DECEMBER: return "winter";
        default: return "?";
    }
}

void main() {

    LocalDate d = LocalDate.of(2025, 11, 1);
    switch (d.getDayOfWeek()) {
        case SATURDAY: IO.println("sat");
        break;
        case SUNDAY: IO.println("sun");
        break;
        default: IO.println("no");
    }
    IO.println(kind(d.getDayOfWeek()) + kind(DayOfWeek.MONDAY));
    IO.println(all(d.plusDays(2).getDayOfWeek()));
    IO.println(season(d.getMonth()) + season(Month.MAY) + season(Month.DECEMBER));
    switch (d.getDayOfWeek()) {
        case FRIDAY -> IO.println("fri");
        case SATURDAY -> IO.println("SAT");
    }

    IO.println(LocalTime.NOON);
    IO.println(LocalTime.MIDNIGHT.plusMinutes(5));
    IO.println(LocalTime.of(13, 0).isAfter(LocalTime.NOON));
    IO.println(d.plus(Period.ofDays(3)));
    IO.println(d.plus(Period.of(1, 2, 3)));
    IO.println(LocalDate.of(2025, 3, 31).minus(Period.ofMonths(1)));
    IO.println(LocalDate.of(2024, 1, 31).plus(Period.of(0, 1, 1)));
    LocalDate x = d.minus(Period.ofWeeks(1));
    IO.println(x);

    SortedMap<String, Integer> m = new TreeMap<>();
    m.put("b", 2);
    m.put("a", 1);
    IO.println(m.firstKey() + m.lastKey() + m);
    NavigableMap<Integer, String> nm = new TreeMap<>();
    nm.put(1, "x");
    nm.put(5, "y");
    IO.println(nm.floorKey(4) + nm.get(5));
    SortedSet<Integer> ss = new TreeSet<>(List.of(3, 1));
    IO.println(ss.first() + ss.last());
    NavigableSet<Integer> ns = new TreeSet<>(List.of(3, 1));
    IO.println(ns.higher(1));

}
"#,
        expected_output: "sat\noffon\n1\n?springwinter\nSAT\n12:00\n00:05\ntrue\n2025-11-04\n2027-01-04\n2025-02-28\n2024-03-01\n2025-10-25\nab{a=1, b=2}\n1y\n4\n3\n",
    },
    PositiveCase {
        name: "issue84_enum_value_of_message",
        source: r#"
enum D {
    A }
void main() {
    try {
        D.valueOf("X");
    } catch (IllegalArgumentException e) {
        IO.println(e.getMessage());
    }
}
"#,
        expected_output: "No enum constant Main.D.X\n",
    },
    PositiveCase {
        name: "issue84_hash_codes",
        source: r#"
import java.util.*;

import java.util.stream.*;

record Pt(int x, String s) {}

class K {
    int v;
    K(int v) {
        this.v = v;
    }
    public boolean equals(Object o) {
        return o instanceof K k && k.v == v;
    }
    public int hashCode() {
        return v * 7;
    }
    public String toString() {
        return "K" + v;
    }
}

class N {
    int v;
    N(int v) {
        this.v = v;
    }
}

enum Co {
    R, G }

void main() {

    IO.println(new Pt(3, "ab").hashCode() + " " + List.of(1, "a", 2.5).hashCode() + " " + Map.of("a", 1).hashCode() + " " + Objects.hash(1, "x", null, true, 2L) + " " + Set.of("a", "b").hashCode() + " " + Optional.of("z").hashCode() + " " + Objects.hash(new K(2), List.of(new K(1))));

    Set<K> ks = new HashSet<>(List.of(new K(1), new K(5), new K(1)));
    IO.println(ks);
    IO.println(Set.of(new K(1)).contains(new K(1)));
    IO.println(List.of(new K(3)).hashCode());

    IO.println(Stream.of(new K(1), new K(2), new K(1)).collect(Collectors.groupingBy(k -> new K(k.v % 2), Collectors.counting())));
    IO.println(Stream.of(new K(1), new K(1)).collect(Collectors.toSet()).size());

    N n = new N(1);
    Set<N> ns = new HashSet<>();
    ns.add(n);
    n.v = 9;
    IO.println(ns.contains(n));
    Map<N, Integer> nm = new HashMap<>();
    nm.put(n, 1);
    n.v = 10;
    IO.println(nm.get(n));
    IO.println(Co.R.hashCode() == Co.R.hashCode());

    Set<Pt> ps = new HashSet<>();
    for (int i = 0; i < 20; i++) ps.add(new Pt(i, "p" + i % 3));
    IO.println(ps);

    Set<List<Integer>> ls = new HashSet<>();
    for (int i = 0; i < 9; i++) ls.add(List.of(i, i * 31));
    IO.println(ls);
    int[] ar = {1};
    IO.println(ar.hashCode() == ar.hashCode());
    Set<int[]> as = new HashSet<>();
    as.add(ar);
    ar[0] = 5;
    IO.println(as.contains(ar));

    Set<String> lk = Collections.unmodifiableSet(new LinkedHashSet<>(List.of("z", "a", "m")));
    IO.println(lk);

}
"#,
        expected_output: "3198 1074037727 96 33165755 195 122 1433\n[K5, K1]\ntrue\n52\n{K0=1, K1=2}\n1\ntrue\n1\ntrue\n[Pt[x=0, s=p0], Pt[x=1, s=p1], Pt[x=2, s=p2], Pt[x=18, s=p0], Pt[x=19, s=p1], Pt[x=15, s=p0], Pt[x=16, s=p1], Pt[x=17, s=p2], Pt[x=12, s=p0], Pt[x=13, s=p1], Pt[x=14, s=p2], Pt[x=9, s=p0], Pt[x=10, s=p1], Pt[x=11, s=p2], Pt[x=6, s=p0], Pt[x=7, s=p1], Pt[x=8, s=p2], Pt[x=3, s=p0], Pt[x=4, s=p1], Pt[x=5, s=p2]]\n[[0, 0], [8, 248], [7, 217], [6, 186], [5, 155], [4, 124], [3, 93], [2, 62], [1, 31]]\ntrue\ntrue\n[z, a, m]\n",
    },
    PositiveCase {
        name: "issue84_identity_hash",
        source: r#"
import java.util.*;

class P {}
void main() {
    P p = new P();
    Object o = p;
    IO.println(o.hashCode() == p.hashCode());
    IO.println(p.hashCode() == p.hashCode());
    IO.println(Objects.hashCode(p) == p.hashCode());
    IO.println(System.identityHashCode(p) == p.hashCode());
    IO.println(p.toString().equals("P@" + Integer.toHexString(p.hashCode())) || p.toString().endsWith("P@" + Integer.toHexString(p.hashCode())));
    List<P> l = List.of(p);
    IO.println(l.get(0).hashCode() == p.hashCode());
    IO.println(new P().hashCode() == new P().hashCode());
    Set<P> s = new HashSet<>();
    s.add(p);
    IO.println(s.contains(p));
}
"#,
        expected_output: "true\ntrue\ntrue\ntrue\ntrue\ntrue\nfalse\ntrue\n",
    },
    PositiveCase {
        name: "issue84_integer_elements",
        source: r#"
import java.util.*;

void main() {
    List<Integer> l = List.of(1000, 1000);
    IO.println(l.get(0) == l.get(1));
    List<Integer> k = List.of(100, 100);
    IO.println(k.get(0) == k.get(1));
    List<Integer> a = new ArrayList<>();
    a.add(1000);
    a.add(1000);
    IO.println(a.get(0) == a.get(1));
    IO.println(a.get(0).equals(a.get(1)));
    IO.println(a.get(0) == 1000);
    Integer x = a.get(0);
    IO.println(x == a.get(0));
    Map<String,Integer> m = new HashMap<>();
    m.put("a", 500);
    m.put("b", 500);
    IO.println(m.get("a") == m.get("b"));
    IO.println(l.get(0) == l.get(0));
    Integer c = 128, d = 128;
    IO.println(c == d);
}
"#,
        expected_output: "false\ntrue\nfalse\ntrue\ntrue\ntrue\nfalse\ntrue\nfalse\n",
    },
    PositiveCase {
        name: "issue84_map_order",
        source: r#"
import java.util.*;

import java.util.stream.*;

void main() {
    Map<String, Integer> m = new HashMap<>();
    for (int i = 0; i < 60; i++) {
        m.put("k" + (i * 37 % 61) + "x", i);
        if (i % 5 == 0) m.remove("k" + i + "x");
    }
    IO.println(m);
    Set<String> s = new HashSet<>(m.keySet());
    IO.println(s);
    Map<String, Integer> c = new HashMap<>(m);
    IO.println(c);
    Map<Integer, Integer> im = new HashMap<>();
    for (int i = 0; i < 40; i++) im.put(i * 1000003, i);
    IO.println(im);
    Map<String,Integer> e = new HashMap<>(64);
    e.putAll(m);
    IO.println(e);
    IO.println(Stream.of("a","bb","cc","dddddddd").collect(Collectors.groupingBy(String::length)));
}
"#,
        expected_output: "{k52x=8, k60x=28, k9x=53, k5x=43, k1x=33, k28x=9, k48x=59, k16x=40, k36x=29, k44x=49, k56x=18, k12x=30, k20x=50, k32x=19, k51x=36, k6x=15, k2x=5, k19x=17, k39x=6, k59x=56, k27x=37, k35x=57, k47x=26, k11x=58, k23x=27, k31x=47, k43x=16, k7x=48, k3x=38, k18x=45, k26x=4, k38x=34, k46x=54, k58x=23, k14x=35, k22x=55, k34x=24, k42x=44, k54x=13, k10x=25, k41x=11, k8x=20, k4x=10, k17x=12, k29x=42, k37x=1, k49x=31, k13x=2, k57x=51, k25x=32, k33x=52, k53x=41, k21x=22}\n[k52x, k60x, k9x, k5x, k1x, k28x, k48x, k16x, k36x, k44x, k56x, k12x, k20x, k32x, k51x, k6x, k2x, k19x, k39x, k59x, k27x, k35x, k47x, k11x, k23x, k31x, k43x, k7x, k3x, k18x, k26x, k38x, k46x, k58x, k14x, k22x, k34x, k42x, k54x, k10x, k41x, k8x, k4x, k17x, k29x, k37x, k49x, k13x, k57x, k25x, k33x, k53x, k21x]\n{k52x=8, k60x=28, k9x=53, k5x=43, k1x=33, k28x=9, k48x=59, k16x=40, k36x=29, k44x=49, k56x=18, k12x=30, k20x=50, k32x=19, k51x=36, k6x=15, k2x=5, k19x=17, k39x=6, k59x=56, k27x=37, k35x=57, k47x=26, k11x=58, k23x=27, k31x=47, k43x=16, k7x=48, k3x=38, k18x=45, k26x=4, k38x=34, k46x=54, k58x=23, k14x=35, k22x=55, k34x=24, k42x=44, k54x=13, k10x=25, k41x=11, k8x=20, k4x=10, k17x=12, k29x=42, k37x=1, k49x=31, k13x=2, k57x=51, k25x=32, k33x=52, k53x=41, k21x=22}\n{0=0, 26000078=26, 5000015=5, 16000048=16, 31000093=31, 10000030=10, 11000033=11, 32000096=32, 6000018=6, 15000045=15, 36000108=36, 27000081=27, 1000003=1, 20000060=20, 22000066=22, 9000027=9, 12000036=12, 30000090=30, 33000099=33, 2000006=2, 19000057=19, 23000069=23, 37000111=37, 34000102=34, 13000039=13, 8000024=8, 3000009=3, 18000054=18, 24000072=24, 39000117=39, 29000087=29, 17000051=17, 4000012=4, 38000114=38, 25000075=25, 7000021=7, 14000042=14, 21000063=21, 28000084=28, 35000105=35}\n{k52x=8, k60x=28, k9x=53, k5x=43, k1x=33, k28x=9, k48x=59, k16x=40, k36x=29, k44x=49, k56x=18, k12x=30, k20x=50, k32x=19, k51x=36, k6x=15, k2x=5, k19x=17, k39x=6, k59x=56, k27x=37, k35x=57, k47x=26, k11x=58, k23x=27, k31x=47, k43x=16, k7x=48, k3x=38, k18x=45, k26x=4, k38x=34, k46x=54, k58x=23, k14x=35, k22x=55, k34x=24, k42x=44, k54x=13, k10x=25, k41x=11, k8x=20, k4x=10, k17x=12, k29x=42, k37x=1, k49x=31, k13x=2, k57x=51, k25x=32, k33x=52, k53x=41, k21x=22}\n{1=[a], 2=[bb, cc], 8=[dddddddd]}\n",
    },
    PositiveCase {
        name: "issue84_merge_order",
        source: r#"
import java.util.*;

void main() {
    Map<String, Integer> m = new HashMap<>();
    for (String w : "the quick brown fox jumps over the lazy dog".split(" ")) m.merge(w, 1, Integer::sum);
    IO.println(m);
    IO.println(m.keySet());
}
"#,
        expected_output: "{over=1, the=2, quick=1, lazy=1, jumps=1, brown=1, dog=1, fox=1}\n[over, the, quick, lazy, jumps, brown, dog, fox]\n",
    },
    PositiveCase {
        name: "issue84_random_methods",
        source: r#"
import java.util.*;

void main() {
    Random r = new Random(3);
    IO.println(r.nextGaussian() + " " + r.nextGaussian() + " " + r.nextGaussian());
    IO.println(r.ints(4, 0, 10).boxed().toList());
    IO.println(r.nextInt(16) + " " + r.nextInt(1 << 30) + " " + r.nextInt(1500000000) + " " + r.nextFloat());
    IO.println(r.doubles(2).sum());
    IO.println(r.ints(3).sum());
    r.setSeed(5);
    IO.println(r.nextInt());
    IO.println(r.nextDouble(2.0, 3.0) + " " + r.nextLong(100) + " " + r.nextDouble(5));
}
"#,
        expected_output: "0.1522797214496331 -0.28274022892366824 -1.1666487967487917\n[7, 4, 1, 6]\n12 145184068 327992911 0.71190906\n1.9094225260311206\n-1478261467\n-1157408321\n2.1766020817795155 10 4.724873264270812\n",
    },
    PositiveCase {
        name: "issue84_random_ranges",
        source: r#"
import java.util.*;

void main() {

    Random r = new Random(1);
    int[] d = new int[6];
    for (int i = 0; i < 600; i++) d[r.nextInt(6)]++;
    IO.println(Arrays.toString(d));
    for (int i = 0; i < 5; i++) IO.print(r.nextInt(1, 7) + " ");
    IO.println();
    IO.println(r.nextInt(-5, 6) + " " + r.nextInt(Integer.MIN_VALUE, Integer.MAX_VALUE) + " " + r.nextLong(5L, 1L << 50) + " " + r.nextDouble(1.5));
    IO.println(new Random(0).nextInt(10));
    IO.println(new Random(-3L).nextInt(1000));
    IO.println(new Random(10).ints(5, 1, 7).boxed().toList());
    IO.println(new Random(10).ints(1, 7).limit(5).sum());
    IO.println(new Random(3).doubles(3, 0, 2).boxed().toList());
    IO.println(new Random(3).longs(2).boxed().toList());
    IO.println(new Random(5).ints(4).max().getAsInt());

    try {
        r.nextInt(0);
    } catch (IllegalArgumentException e) {
        IO.println(e.getMessage());
    }
    try {
        r.nextInt(5, 5);
    } catch (IllegalArgumentException e) {
        IO.println(e.getMessage());
    }
    int s = new Random().nextInt(10);
    IO.println(s >= 0 && s < 10);
    double m = Math.random();
    IO.println(m >= 0 && m < 1);

    List<String> c = new ArrayList<>(List.of("a", "b", "c", "d"));
    Collections.shuffle(c, new Random(42));
    IO.println(c);
    Collections.shuffle(c);
    IO.println(c.size());
    List<Integer> l = new ArrayList<>(List.of(5, 300, 300, 7));
    l.remove(l.get(0));
    IO.println(l);
    IO.println(l.get(0) == l.get(0));
    IO.println(l.get(0) != l.get(1));
    IO.println(l.get(0).equals(l.get(1)));
    Integer mx = l.get(0);
    IO.println(mx == l.get(0));
    if (l.get(0) < l.get(2)) IO.println("x");
    IO.println(l.get(0) == 300);

}
"#,
        expected_output: "[98, 97, 86, 100, 109, 110]\n2 2 5 2 6 \n5 -1254443527 322744170917973 1.077218677177726\n0\n164\n[4, 1, 4, 1, 5]\n15\n[1.462114738297724, 0.14198406950386278, 0.13424001878099912]\n[-4961115986754665064, 1309571695633557482]\n758500184\nbound must be positive\nbound must be greater than origin\ntrue\ntrue\n[d, b, a, c]\n4\n[300, 300, 7]\ntrue\ntrue\ntrue\ntrue\ntrue\n",
    },
    PositiveCase {
        name: "issue84_random_sequence",
        source: r#"
import java.util.*;

void main() {
    Random r = new Random(42);
    IO.println(r.nextInt(100) + " " + r.nextInt(100) + " " + r.nextInt() + " " + r.nextLong() + " " + r.nextDouble() + " " + r.nextBoolean() + " " + r.nextInt(5, 10));
}
"#,
        expected_output: "30 63 -1360544799 884324181205335268 0.9420735430282128 true 9\n",
    },
    PositiveCase {
        name: "issue84_reference_equality",
        source: r#"
import java.util.*;

record P(int a) {}

void main() {
    P a = new P(1), b = new P(1);
    IO.println(a == b);
    IO.println(a.equals(b));
    List<Integer> l = new ArrayList<>(List.of(1)), m = new ArrayList<>(l);
    IO.println(l == m);
    IO.println(l.equals(m));
    IO.println(l != m);
    Object o = a;
    IO.println(o == b);
    IO.println(o.equals(b));
    Map<String,Integer> x = new HashMap<>(), y = new HashMap<>();
    IO.println(x == y);
    IO.println(x.equals(y));
    Optional<Integer> q = Optional.of(1), r = Optional.of(1);
    double d = Double.NaN;
    IO.println(d == d);
    Exception e1 = new Exception("a"), e2 = new Exception("a");
    IO.println(e1 == e1);
}
"#,
        expected_output: "false\ntrue\nfalse\ntrue\ntrue\nfalse\ntrue\nfalse\ntrue\nfalse\ntrue\n",
    },
    PositiveCase {
        name: "issue84_seeded_shuffle",
        source: r#"
import java.util.*;

void main() {
    List<Integer> l = new ArrayList<>(List.of(1,2,3,4,5,6,7));
    Collections.shuffle(l, new Random(7));
    IO.println(l);
}
"#,
        expected_output: "[6, 7, 2, 5, 1, 3, 4]\n",
    },
    PositiveCase {
        name: "issue84_word_count_order",
        source: r#"
import java.util.*;

import java.util.stream.*;

void main() {

    String t = "It was the best of times it was the worst of times it was the age of wisdom it was the age of foolishness it was the epoch of belief it was the epoch of incredulity it was the season of light";

    Map<String, Integer> a = new HashMap<>(), b = new HashMap<>(), d = new HashMap<>(), e = new HashMap<>();
    Map<String, List<Integer>> c = new HashMap<>();
    int i = 0;

    for (String w : t.split(" ")) {
        a.merge(w, 1, Integer::sum);
        b.put(w, b.getOrDefault(w, 0) + 1);
        c.computeIfAbsent(w, k -> new ArrayList<>()).add(i++);
        d.compute(w, (k, v) -> v == null ? 1 : v + 1);
        e.putIfAbsent(w, i);
    }

    IO.println(a);
    IO.println(b);
    IO.println(c);
    IO.println(d);
    IO.println(e);
    Map<String, Integer> f = new HashMap<>(b);
    IO.println(f);
    Map<String, Integer> g = new HashMap<>();
    g.put("zz", 1);
    g.putAll(a);
    IO.println(g);
    Map<String, Integer> h = new HashMap<>(100);
    h.putAll(a);
    IO.println(h);
    Set<String> s = new HashSet<>(Arrays.asList(t.split(" ")));
    IO.println(s);
    Set<String> s2 = new HashSet<>(5);
    s2.addAll(s);
    IO.println(s2);
    IO.println(Arrays.stream(t.split(" ")).collect(Collectors.toSet()));
    IO.println(Arrays.stream(t.split(" ")).collect(Collectors.groupingBy(w -> w, Collectors.counting())));
    IO.println(Arrays.stream(t.split(" ")).distinct().collect(Collectors.toMap(w -> w, String::length)));
    IO.println(Arrays.stream(t.split(" ")).collect(Collectors.toMap(w -> w, w -> 1, Integer::sum)));

    a.merge("the", 1, (x, y) -> null);
    IO.println(a.containsKey("the"));
    a.put("nn", 5);
    a.merge("nn", 2, (x, y) -> x * y);
    IO.println(a.get("nn"));
    a.clear();
    a.put("x", 1);
    IO.println(a);
    a.entrySet().removeIf(x -> x.getValue() == 1);
    IO.println(a.isEmpty());

}
"#,
        expected_output: "{was=7, epoch=2, best=1, it=6, It=1, wisdom=1, the=7, incredulity=1, times=2, foolishness=1, light=1, of=7, season=1, worst=1, belief=1, age=2}\n{was=7, best=1, epoch=2, It=1, it=6, wisdom=1, the=7, times=2, incredulity=1, foolishness=1, light=1, of=7, season=1, worst=1, belief=1, age=2}\n{was=[1, 7, 13, 19, 25, 31, 37], epoch=[27, 33], best=[3], it=[6, 12, 18, 24, 30, 36], It=[0], wisdom=[17], the=[2, 8, 14, 20, 26, 32, 38], incredulity=[35], times=[5, 11], foolishness=[23], light=[41], of=[4, 10, 16, 22, 28, 34, 40], season=[39], worst=[9], belief=[29], age=[15, 21]}\n{was=7, epoch=2, best=1, it=6, It=1, wisdom=1, the=7, incredulity=1, times=2, foolishness=1, light=1, of=7, season=1, worst=1, belief=1, age=2}\n{was=2, best=4, epoch=28, It=1, it=7, wisdom=18, the=3, times=6, incredulity=36, foolishness=24, light=42, of=5, season=40, worst=10, belief=30, age=16}\n{was=7, best=1, epoch=2, It=1, it=6, wisdom=1, the=7, times=2, incredulity=1, foolishness=1, light=1, of=7, season=1, worst=1, belief=1, age=2}\n{zz=1, was=7, epoch=2, best=1, it=6, It=1, wisdom=1, the=7, incredulity=1, times=2, foolishness=1, light=1, of=7, season=1, worst=1, belief=1, age=2}\n{incredulity=1, foolishness=1, season=1, it=6, light=1, worst=1, epoch=2, best=1, It=1, wisdom=1, times=2, of=7, belief=1, was=7, the=7, age=2}\n[best, epoch, It, wisdom, times, incredulity, foolishness, of, season, belief, was, it, the, light, worst, age]\n[was, best, epoch, It, it, wisdom, the, times, incredulity, foolishness, light, of, season, worst, belief, age]\n[was, best, epoch, It, it, wisdom, the, times, incredulity, foolishness, light, of, season, worst, belief, age]\n{was=7, epoch=2, best=1, it=6, It=1, wisdom=1, the=7, incredulity=1, times=2, foolishness=1, light=1, of=7, season=1, worst=1, belief=1, age=2}\n{was=3, best=4, epoch=5, It=2, it=2, wisdom=6, the=3, times=5, incredulity=11, foolishness=11, light=5, of=2, season=6, worst=5, belief=6, age=3}\n{was=7, epoch=2, best=1, it=6, It=1, wisdom=1, the=7, incredulity=1, times=2, foolishness=1, light=1, of=7, season=1, worst=1, belief=1, age=2}\nfalse\n10\n{x=1}\ntrue\n",
    },
    PositiveCase {
        name: "issue86_capacity_constructors",
        source: r#"
import java.util.*;

void main() {
    List<Integer> l = new ArrayList<>(100);
    l.add(1);
    IO.println(l);
    Map<String, Integer> m = new HashMap<>(50);
    m.put("a", 1);
    IO.println(m);
    Set<Integer> s = new HashSet<>(10);
    s.add(2);
    IO.println(s);
    StringBuilder sb = new StringBuilder(20);
    sb.append("q");
    IO.println(sb + "" + sb.length());
    Deque<Integer> d = new ArrayDeque<>(8);
    d.push(1);
    IO.println(d);
    PriorityQueue<Integer> p = new PriorityQueue<>(11);
    p.add(3);
    IO.println(p);
    int n = 5;
    List<String> q = new ArrayList<>(n);
    q.add("z");
    IO.println(q.size());
    PriorityQueue<Integer> pc = new PriorityQueue<>(5, (a, b) -> b - a);
    pc.add(1);
    pc.add(9);
    IO.println(pc.peek());
    try {
        new ArrayList<Integer>(-1);
    } catch (IllegalArgumentException e) {
        IO.println(e.getMessage());
    }
}
"#,
        expected_output: "[1]\n{a=1}\n[2]\nq1\n[1]\n[3]\n1\n9\nIllegal Capacity: -1\n",
    },
    PositiveCase {
        name: "issue86_class_names",
        source: r#"
import java.util.*;

class A {}
void main() {
    IO.println(new int[0].getClass().getSimpleName());
    IO.println(new String[0][0].getClass().getSimpleName());
    IO.println("s".getClass().getName() + new ArrayList<Integer>().getClass().getSimpleName() + new A().getClass().getSimpleName());
    IO.println(new int[0].getClass().getName());
    Object o = 1;
    IO.println(o.getClass().getName());
    Object a = new double[1];
    IO.println(a.getClass().getSimpleName());
}
"#,
        expected_output: "int[]\nString[][]\njava.lang.StringArrayListA\n[I\njava.lang.Integer\ndouble[]\n",
    },
    PositiveCase {
        name: "issue86_constant_strings",
        source: r#"
class K {
    static final String C = "ab";
}
void main() {
    String a = "abc";
    final String e = "ab";
    IO.println(a == (e + "c"));
    String c = "ab";
    IO.println(a == (c + "c"));
    IO.println(a == "ab" + "c");
    IO.println(a == (K.C + "c"));
    final int n = 1;
    IO.println("x1" == ("x" + n));
    final String z = c;
    IO.println(a == (z + "c"));
    IO.println(a == (c + "c").intern());
}
"#,
        expected_output: "true\nfalse\ntrue\ntrue\ntrue\nfalse\ntrue\n",
    },
    PositiveCase {
        name: "issue86_constants_and_optionals",
        source: r#"
import java.util.*;

import java.util.stream.*;

class K {
    static final String A = "a";
    static final int N = 3;
    static final boolean T = true;
    static String V = "a";
}

void main() {

    final String x = "p";
    final int n = 7;
    final char c = 'q';
    final boolean b = false;
    final long g = 5;
    IO.println("p7" == x + n);
    IO.println("pq" == x + c);
    IO.println("pfalse" == (x + b));
    IO.println("p5" == x + g);
    IO.println("a3" == K.A + K.N);
    IO.println("atrue" == K.A + K.T);
    IO.println("ap" == K.V + "p");
    final String y = x + "z";
    IO.println("pz" == y);
    IO.println("pzz" == y + "z");
    final String w;
    w = "p";
    IO.println("pp" == w + "p");
    String s = "p";
    IO.println("pp" == s + "p");
    for (int i = 0; i < 2; i++) {
        final String q = "i" + i;
        IO.println(q == "i" + i);
    }
    {
        final String z1 = "k";
        IO.println(z1 + 1);
    }
    {
        String z2 = "m";
        IO.println(z2 + 1);
    }
    final String u = args("t");
    IO.println(u + "v" == "tv");

    for (String k : List.of("e", "f")) {
        IO.println(k + "!");
    }
    Runnable r = () -> IO.println(x + n);
    r.run();

    OptionalInt m = IntStream.of(1, 2).max();
    IO.println(m.getAsInt() + "" + m);
    m.ifPresent(v -> IO.println(v));
    IO.println(IntStream.of(1, 2).min().orElse(0));
    IO.println(IntStream.empty().max().orElseGet(() -> 9));
    double avg = IntStream.of(1, 2).average().orElse(0);
    IO.println(avg);
    OptionalDouble od = Stream.of(1.5, 2.5).mapToDouble(v -> v).max();
    IO.println(od.isPresent() + "" + od.getAsDouble());
    IO.println(Stream.of(1, 2).mapToInt(v -> v).max().orElseThrow());
    IO.println(Stream.of(5L).mapToLong(v -> v).max().getAsLong());
    OptionalLong ol = Stream.of(5L, 6L).mapToLong(v -> v).min();
    IO.println(ol + "" + ol.orElse(1L) + ol.isEmpty());
    IO.println(IntStream.of(2).max().equals(IntStream.of(2).max()));
    IntStream.of(3).average().ifPresentOrElse(v -> IO.println(v), () -> IO.println("none"));

    IO.println("b".compareTo("a") > 0 ? "gt" : "le");
    IO.println(Stream.of("b", "B", "a", "あ", "A").sorted().toList());
    IO.println(Stream.of("b", "B", "a").sorted(String.CASE_INSENSITIVE_ORDER).toList());
    IO.println("abc".compareToIgnoreCase("ABD") + "" + "".compareTo("abc"));
    Character h = 'a';
    IO.println(h.compareTo('c'));
    Integer in = 5;
    IO.println(in.compareTo(9));
    IO.println(Comparator.comparing((String v) -> v).compare("a", "e"));

    IO.println(String.format("|%.0s|%5.3s|%-6.2s|%S|", "abc", "abcdef", "xyz", "up"));
    IO.println(String.format("%g|%.2g|%.0g|%12.4g|%g", 100000.0, 123.0, 5.5, 3.14159, 999999.9));
    IO.println(Math.round(-0.5) + " " + Math.round(1.4999999999999998) + " " + Math.round(2.5f) + " " + Math.round(0.49999997f) + " " + Math.max(1.0f, Float.NaN) + " " + Math.min(-0.0, 0.0) + " " + Math.max(3, 2.5));
    StringBuilder sb = new StringBuilder("hello");
    sb.insert(5, "!").deleteCharAt(0).replace(0, 2, "XY").delete(2, 100);
    IO.println(sb);
    IO.println(sb.substring(2) + "|" + sb.substring(0, 1));
    sb.setLength(1);
    IO.println(sb);

}

static String args(String s) {
    return s;
}
"#,
        expected_output: "true\ntrue\ntrue\ntrue\ntrue\ntrue\nfalse\ntrue\ntrue\nfalse\nfalse\nfalse\nfalse\nk1\nm1\nfalse\ne!\nf!\np7\n2OptionalInt[2]\n2\n1\n9\n1.5\ntrue2.5\n2\n5\nOptionalLong[5]5false\ntrue\n3.0\ngt\n[A, B, a, b, あ]\n[a, b, B]\n-1-3\n-2\n-1\n-4\n||  abc|xy    |UP|\n100000|1.2e+02|6|       3.142|1.00000e+06\n0 1 3 0 NaN -0.0 3.0\nXY\n|X\nX\n",
    },
    PositiveCase {
        name: "issue86_equals_overload",
        source: r#"
import java.util.*;

class P {
    int x;
    P(int x) {
        this.x = x;
    }
    public boolean equals(P o) {
        return o.x == x;
    }
}
void main() {
    List<P> l = new ArrayList<>();
    l.add(new P(1));
    IO.println(l.contains(new P(1)));
    IO.println(l.indexOf(new P(1)));
    IO.println(new P(1).equals(new P(1)));
    Object o = new P(1);
    IO.println(new P(1).equals(o));
    IO.println(Objects.equals(new P(2), new P(2)));
    IO.println(l.equals(List.of(new P(1))));
    Set<P> s = new HashSet<>(l);
    IO.println(s.contains(new P(1)));
}
"#,
        expected_output: "false\n-1\ntrue\nfalse\nfalse\nfalse\nfalse\n",
    },
    PositiveCase {
        name: "issue86_exception_messages",
        source: r#"
import java.util.*;

import java.util.stream.*;

import java.math.*;

import java.time.*;

class U {}
class W extends U {}
record R(int a) {}
enum E {
    A }
class MyEx extends RuntimeException {
    MyEx(String m) {
        super(m);
    }
}

interface X {
    void r() throws Exception;
}

void t(X r) {
    try {
        r.r();
        IO.println("OK");
    } catch (Exception e) {
        IO.println(e);
    }
}

void main() {

    t(() -> {
        Object o = "a";
        Integer i = (Integer) o;
    });
    t(() -> {
        U u = new U();
        W w = (W) u;
    });
    t(() -> {
        Object u = new U();
        String w = (String) u;
    });
    t(() -> {
        Object u = 5;
        U w = (U) u;
    });
    t(() -> {
        throw new MyEx("q");
    });
    t(() -> {
        throw new MyEx(null);
    });

    t(() -> BigDecimal.ONE.divide(new BigDecimal(3)));
    t(() -> BigInteger.ONE.divide(BigInteger.ZERO));
    t(() -> LocalDate.of(2025, 2, 29));
    t(() -> LocalDate.of(2025, 13, 1));
    t(() -> "a".repeat(-2));
    t(() -> {
        int[] a = new int[-2];
    });
    t(() -> new ArrayList<>(List.of(1)).subList(0, 3));
    t(() -> new ArrayList<>(List.of(1)).iterator().remove());
    t(() -> Objects.requireNonNull(null));
    t(() -> Objects.requireNonNull(null, "msg"));
    t(() -> List.of(1, 2, 3).get(5));
    t(() -> Stream.of(1).toList().get(3));
    t(() -> Integer.valueOf("z"));
    t(() -> Double.valueOf("z"));
    t(() -> Long.parseLong("z"));

    IO.println(new U().getClass().getName() + " " + new R(1).getClass() + E.A.getClass().getSimpleName() + new MyEx("a").getClass().getName());
    Class<?> c = "a".getClass();
    IO.println(c.getSimpleName() + (c == String.class) + (c == Integer.class) + String.class + U.class.getSimpleName());
    IO.println(new U().getClass() == new W().getClass());
    Object o = new W();
    IO.println(o.getClass().equals(W.class));
    IO.println(new int[0][0].getClass().getSimpleName() + new String[0].getClass().getName() + new U[0].getClass().getSimpleName());
    IO.println(new HashMap<String, Integer>().getClass().getSimpleName() + new TreeSet<Integer>().getClass().getSimpleName() + new LinkedHashMap<Integer, Integer>().getClass().getName());
    IO.println(BigDecimal.ONE.getClass().getName() + new StringBuilder().getClass().getSimpleName() + new RuntimeException().getClass().getSimpleName());

}
"#,
        expected_output: "java.lang.ClassCastException: class java.lang.String cannot be cast to class java.lang.Integer (java.lang.String and java.lang.Integer are in module java.base of loader 'bootstrap')\njava.lang.ClassCastException: class Main$U cannot be cast to class Main$W (Main$U and Main$W are in unnamed module of loader 'app')\njava.lang.ClassCastException: class Main$U cannot be cast to class java.lang.String (Main$U is in unnamed module of loader 'app'; java.lang.String is in module java.base of loader 'bootstrap')\njava.lang.ClassCastException: class java.lang.Integer cannot be cast to class Main$U (java.lang.Integer is in module java.base of loader 'bootstrap'; Main$U is in unnamed module of loader 'app')\nMain$MyEx: q\nMain$MyEx\njava.lang.ArithmeticException: Non-terminating decimal expansion; no exact representable decimal result.\njava.lang.ArithmeticException: BigInteger divide by zero\njava.time.DateTimeException: Invalid date 'February 29' as '2025' is not a leap year\njava.time.DateTimeException: Invalid value for MonthOfYear (valid values 1 - 12): 13\njava.lang.IllegalArgumentException: count is negative: -2\njava.lang.NegativeArraySizeException: -2\njava.lang.IndexOutOfBoundsException: toIndex = 3\njava.lang.IllegalStateException\njava.lang.NullPointerException\njava.lang.NullPointerException: msg\njava.lang.ArrayIndexOutOfBoundsException: Index 5 out of bounds for length 3\njava.lang.ArrayIndexOutOfBoundsException: Index 3 out of bounds for length 1\njava.lang.NumberFormatException: For input string: \"z\"\njava.lang.NumberFormatException: For input string: \"z\"\njava.lang.NumberFormatException: For input string: \"z\"\nMain$U class Main$REMain$MyEx\nStringtruefalseclass java.lang.StringU\nfalse\ntrue\nint[][][Ljava.lang.String;U[]\nHashMapTreeSetjava.util.LinkedHashMap\njava.math.BigDecimalStringBuilderRuntimeException\n",
    },
    PositiveCase {
        name: "issue86_exception_text",
        source: r#"
import java.util.*;

import java.util.stream.*;

void t(Runnable r) {
    try {
        r.run();
    } catch (Exception e) {
        IO.println(e + "|" + e.getMessage() + "|" + e.getClass().getName() + "|" + e.getClass().getSimpleName());
    }
}
void main() {
    t(() -> new ArrayList<Integer>().iterator().next());
    t(() -> new Scanner("").nextInt());
    t(() -> new LinkedList<Integer>().getFirst());
    t(() -> new ArrayDeque<Integer>().pop());
    t(() -> new TreeSet<Integer>().first());
    t(() -> List.of(1).get(3));
    t(() -> new ArrayDeque<Integer>().getLast());
    t(() -> new TreeMap<String, Integer>().firstKey());
    t(() -> new LinkedList<Integer>().removeLast());
    t(() -> new ArrayList<Integer>().getFirst());
    t(() -> new ArrayList<Integer>().get(0));
    t(() -> new int[1][0].toString());
    t(() -> List.of().iterator().next());
    t(() -> new Scanner("x").nextInt());
    t(() -> new Scanner("").nextLine());
    t(() -> new PriorityQueue<Integer>().remove());
    t(() -> new PriorityQueue<Integer>().element());
    t(() -> List.of(1).add(2));
    t(() -> new Stack<Integer>().pop());
    t(() -> Optional.empty().get());
    t(() -> new HashSet<Integer>().iterator().next());
    t(() -> new HashMap<String, Integer>().entrySet().iterator().next());
    t(() -> Integer.parseInt("x"));
    t(() -> List.of(1, 2, 3).get(5));
    t(() -> new ArrayList<>(List.of(1, 2)).remove(4));
    t(() -> new ArrayDeque<Integer>().removeFirst());
    t(() -> {
        Object o = "a";
        Integer i = (Integer) o;
    });
    t(() -> {
        int[] a = new int[-1];
    });
    t(() -> "abc".substring(5));
    t(() -> "abc".charAt(9));
    t(() -> IntStream.empty().max().getAsInt());
}
"#,
        expected_output: "java.util.NoSuchElementException|null|java.util.NoSuchElementException|NoSuchElementException\njava.util.NoSuchElementException|null|java.util.NoSuchElementException|NoSuchElementException\njava.util.NoSuchElementException|null|java.util.NoSuchElementException|NoSuchElementException\njava.util.NoSuchElementException|null|java.util.NoSuchElementException|NoSuchElementException\njava.util.NoSuchElementException|null|java.util.NoSuchElementException|NoSuchElementException\njava.lang.IndexOutOfBoundsException: Index: 3 Size: 1|Index: 3 Size: 1|java.lang.IndexOutOfBoundsException|IndexOutOfBoundsException\njava.util.NoSuchElementException|null|java.util.NoSuchElementException|NoSuchElementException\njava.util.NoSuchElementException|null|java.util.NoSuchElementException|NoSuchElementException\njava.util.NoSuchElementException|null|java.util.NoSuchElementException|NoSuchElementException\njava.util.NoSuchElementException|null|java.util.NoSuchElementException|NoSuchElementException\njava.lang.IndexOutOfBoundsException: Index 0 out of bounds for length 0|Index 0 out of bounds for length 0|java.lang.IndexOutOfBoundsException|IndexOutOfBoundsException\njava.util.NoSuchElementException|null|java.util.NoSuchElementException|NoSuchElementException\njava.util.InputMismatchException|null|java.util.InputMismatchException|InputMismatchException\njava.util.NoSuchElementException: No line found|No line found|java.util.NoSuchElementException|NoSuchElementException\njava.util.NoSuchElementException|null|java.util.NoSuchElementException|NoSuchElementException\njava.util.NoSuchElementException|null|java.util.NoSuchElementException|NoSuchElementException\njava.lang.UnsupportedOperationException|null|java.lang.UnsupportedOperationException|UnsupportedOperationException\njava.util.EmptyStackException|null|java.util.EmptyStackException|EmptyStackException\njava.util.NoSuchElementException: No value present|No value present|java.util.NoSuchElementException|NoSuchElementException\njava.util.NoSuchElementException|null|java.util.NoSuchElementException|NoSuchElementException\njava.util.NoSuchElementException|null|java.util.NoSuchElementException|NoSuchElementException\njava.lang.NumberFormatException: For input string: \"x\"|For input string: \"x\"|java.lang.NumberFormatException|NumberFormatException\njava.lang.ArrayIndexOutOfBoundsException: Index 5 out of bounds for length 3|Index 5 out of bounds for length 3|java.lang.ArrayIndexOutOfBoundsException|ArrayIndexOutOfBoundsException\njava.lang.IndexOutOfBoundsException: Index 4 out of bounds for length 2|Index 4 out of bounds for length 2|java.lang.IndexOutOfBoundsException|IndexOutOfBoundsException\njava.util.NoSuchElementException|null|java.util.NoSuchElementException|NoSuchElementException\njava.lang.ClassCastException: class java.lang.String cannot be cast to class java.lang.Integer (java.lang.String and java.lang.Integer are in module java.base of loader 'bootstrap')|class java.lang.String cannot be cast to class java.lang.Integer (java.lang.String and java.lang.Integer are in module java.base of loader 'bootstrap')|java.lang.ClassCastException|ClassCastException\njava.lang.NegativeArraySizeException: -1|-1|java.lang.NegativeArraySizeException|NegativeArraySizeException\njava.lang.StringIndexOutOfBoundsException: Range [5, 3) out of bounds for length 3|Range [5, 3) out of bounds for length 3|java.lang.StringIndexOutOfBoundsException|StringIndexOutOfBoundsException\njava.lang.StringIndexOutOfBoundsException: Index 9 out of bounds for length 3|Index 9 out of bounds for length 3|java.lang.StringIndexOutOfBoundsException|StringIndexOutOfBoundsException\njava.util.NoSuchElementException: No value present|No value present|java.util.NoSuchElementException|NoSuchElementException\n",
    },
    PositiveCase {
        name: "issue86_format_precision",
        source: r#"
void main() {
    IO.println(String.format("[%.2s]", "abcdef"));
    IO.println(String.format("%g", 0.0001234));
    IO.println(String.format("[%5.1s][%-5.2s]", "abc", "xyz"));
    IO.println(String.format("%g %g %.3g %g %G", 123456.789, 1e10, 12.3456, 0.0, 0.00001234));
    IO.println("%.3s|%s".formatted("hello", null));
}
"#,
        expected_output: "[ab]\n0.000123400\n[    a][xy   ]\n123457 1.00000e+10 12.3 0.00000 1.23400E-05\nhel|null\n",
    },
    PositiveCase {
        name: "issue86_math_rounding",
        source: r#"
void main() {
    IO.println(Math.round(0.49999999999999994));
    IO.println(Math.max(Double.NaN, 1) + " " + Math.min(1, Double.NaN) + " " + Math.round(-2.5) + Math.round(2.5) + " " + Math.max(-0.0, 0.0) + Math.min(0.0, -0.0) + " " + Math.round(Double.NaN) + " " + Math.round(1e30));
}
"#,
        expected_output: "0\nNaN NaN -23 0.0-0.0 0 9223372036854775807\n",
    },
    PositiveCase {
        name: "issue86_npe_class_name",
        source: r#"
void main() {
    try {
        String s = null;
        s.length();
    } catch (NullPointerException e) {
        IO.println(e.getClass().getName() + e.getClass().getSimpleName());
    }
    try {
        Object o = null;
        o.toString();
    } catch (Exception e) {
        IO.println(e.getClass().getName());
        IO.println(e.getClass());
    }
}
"#,
        expected_output: "java.lang.NullPointerExceptionNullPointerException\njava.lang.NullPointerException\nclass java.lang.NullPointerException\n",
    },
    PositiveCase {
        name: "issue86_primitive_optionals",
        source: r#"
import java.util.*;

import java.util.stream.*;

void main() {
    IO.println(new PriorityQueue<>(List.of(5, 1, 4, 2, 3)));
    IO.println(IntStream.of(1, 5).average());
    IO.println(IntStream.empty().average());
    IO.println(IntStream.of(1, 5).max() + " " + IntStream.empty().min());
    IO.println(DoubleStream.of(1.5).max());
    IO.println(Stream.of(1).max(Comparator.naturalOrder()));
    var o = IntStream.of(3).average();
    IO.println(o);
    IO.println(Stream.of(1, 2).mapToInt(x -> x).average());
    IO.println(Stream.of(1L).mapToLong(x -> x).max());
}
"#,
        expected_output: "[1, 2, 4, 5, 3]\nOptionalDouble[3.0]\nOptionalDouble.empty\nOptionalInt[5] OptionalInt.empty\nOptionalDouble[1.5]\nOptional[1]\nOptionalDouble[3.0]\nOptionalDouble[1.5]\nOptionalLong[1]\n",
    },
    PositiveCase {
        name: "issue86_string_builder_range",
        source: r#"
void main() {
    try {
        new StringBuilder("ab").charAt(5);
    } catch (StringIndexOutOfBoundsException e) {
        IO.println(e);
    }
    try {
        char c = new StringBuilder("ab").charAt(-1);
        IO.println(c);
    } catch (IndexOutOfBoundsException e) {
        IO.println(e.getMessage());
    }
    try {
        new StringBuilder("ab").deleteCharAt(3);
    } catch (StringIndexOutOfBoundsException e) {
        IO.println(e.getMessage());
    }
    try {
        new StringBuilder("ab").insert(4, "x");
    } catch (StringIndexOutOfBoundsException e) {
        IO.println(e.getMessage());
    }
    try {
        new StringBuilder("ab").setCharAt(2, 'c');
    } catch (StringIndexOutOfBoundsException e) {
        IO.println(e.getMessage());
    }
}
"#,
        expected_output: "java.lang.StringIndexOutOfBoundsException: Index 5 out of bounds for length 2\nIndex -1 out of bounds for length 2\nIndex 3 out of bounds for length 2\nRange [4, 2) out of bounds for length 2\nIndex 2 out of bounds for length 2\n",
    },
    PositiveCase {
        name: "issue86_string_compare",
        source: r#"
import java.util.*;

void main() {
    IO.println("A".compareTo("a") + " " + "10".compareTo("9") + " " + "apple".compareTo("banana") + " " + "abc".compareTo("a") + " " + "a".compareTo("a") + " " + "A".compareToIgnoreCase("c"));
    String a = "x";
    Comparator<String> c = String::compareTo;
    IO.println(c.compare("a", "f"));
    IO.println(Comparator.<String>naturalOrder().compare("a", "d"));
    IO.println(Objects.compare("a", "e", Comparator.naturalOrder()));
}
"#,
        expected_output: "-32 -8 -1 2 0 -2\n-5\n-3\n-4\n",
    },
    PositiveCase {
        name: "issue86_text_block_continuation",
        source: r#"
void main() {
    String t = """
    c \
    d
    """;
    IO.print(t);
    String u = """
      a\tb \
        q \
      z""" ;
    IO.println(u);
    String v = """
    x\s\s
    y"z"
  """;
    IO.print(v.replace(" ", "."));
}
"#,
        expected_output: "c d\na\tb   q z\n..x..\n..y\"z\"\n",
    },
    PositiveCase {
        name: "issue86_user_equals",
        source: r#"
import java.util.*;

class P {
    int x;
    P(int x) {
        this.x = x;
    }
    public boolean equals(P o) {
        return o.x == x;
    }
}
class Q {
    int x;
    Q(int x) {
        this.x = x;
    }
    @Override public boolean equals(Object o) {
        if (this == o) return true;
        if (o == null || getClass() != o.getClass()) return false;
        Q q = (Q) o;
        return x == q.x;
    }
    public boolean equals(Q q) {
        return true;
    }
    @Override public int hashCode() {
        return Integer.hashCode(x);
    }
}
class S extends Q {
    S(int x) {
        super(x);
    }
}

class G<T> {
    T v;
    G(T v) {
        this.v = v;
    }
    @Override public boolean equals(Object o) {
        return o instanceof G<?> g && Objects.equals(v, g.v);
    }
    @Override public int hashCode() {
        return 1;
    }
}

void main() {

    List<P> l = new ArrayList<>(List.of(new P(1)));
    IO.println(l.contains(new P(1)));
    IO.println(l.contains(l.get(0)));
    IO.println(new P(1).equals("x"));
    IO.println(l.remove(new P(1)));
    List<Q> q = new ArrayList<>(List.of(new Q(1)));
    IO.println(q.contains(new Q(1)));
    IO.println(q.contains(new Q(2)));
    IO.println(q.indexOf(new Q(1)));
    IO.println(new Q(1).equals(new Q(2)));
    Object o = new Q(2);
    IO.println(new Q(1).equals(o));
    IO.println(o.equals(new Q(2)));
    IO.println(q.equals(List.of(new Q(1))));
    IO.println(new Q(1).equals((Object) new S(1)));
    Map<Q, String> m = new HashMap<>();
    m.put(new Q(3), "z");
    IO.println(m.get(new Q(3)));
    IO.println(new G<>(1).equals(new G<>(1)));
    IO.println(Objects.equals(new Q(1), new Q(1)));
    IO.println(Optional.of(new Q(1)).equals(Optional.of(new Q(1))));
    IO.println(Arrays.asList(new Q(4)).equals(Arrays.asList(new Q(4))));
    IO.println(Arrays.equals(new Q[]{new Q(1)}, new Q[]{new Q(1)}));

}
"#,
        expected_output: "false\ntrue\nfalse\nfalse\ntrue\nfalse\n0\ntrue\nfalse\ntrue\ntrue\nfalse\nz\ntrue\ntrue\ntrue\ntrue\ntrue\n",
    },
    PositiveCase {
        name: "issue87_byte_members",
        source: r#"
static byte f(int x) {
    return (byte) x;
}
static char g(char c) {
    return c;
}
static short h() {
    return 7;
}
static byte k() {
    return 5;
}
record R(byte b, short s) {}
class A {
    byte v = 3;
    short w;
    void set(byte x) {
        v = x;
        w = x;
    }
}
void main() {
    IO.println(f(300) + g('a') + h() + k());
    IO.println(new R((byte) 1, (short) 2));
    A a = new A();
    a.set((byte) 9);
    IO.println(a.v + a.w);
    a.v = 12;
    a.v++;
    a.v += 2;
    IO.println(a.v);
    byte q = "ab".getBytes()[0];
    IO.println(q);
}
"#,
        expected_output: "153\nR[b=1, s=2]\n18\n15\n97\n",
    },
    PositiveCase {
        name: "issue87_checked_catch",
        source: r#"
import java.io.*;

class My extends Exception {}
class Res implements AutoCloseable {
    public void close() throws Exception {
    }
}
static void f() throws IOException {
    throw new FileNotFoundException("x");
}
void main() {
    try {
        f();
    } catch (IOException e) {
        IO.println(e.getMessage());
    }
    try {
        IO.println(1);
    } catch (Exception e) {
    }
    try {
        IO.println(2);
    } catch (Throwable e) {
    }
    try {
        throw new My();
    } catch (My e) {
        IO.println("my");
    }
    try {
        f();
    } catch (FileNotFoundException e) {
        IO.println("fnf");
    } catch (IOException e) {
    }
    try (Res r = new Res()) {
    } catch (Exception e) {
    }
    try {
        try {
            f();
        } finally {
            IO.println("fin");
        }
    } catch (IOException e) {
        IO.println("o");
    }
    try {
        BufferedReader br = new BufferedReader(new StringReader("q"));
        IO.println(br.readLine());
    } catch (IOException e) {
    }
    try {
        Exception ex = new IOException("z");
        throw ex;
    } catch (IOException e) {
        IO.println("io");
    } catch (Exception e) {
    }
}
"#,
        expected_output: "x\n1\n2\nmy\nfnf\nfin\no\nq\nio\n",
    },
    PositiveCase {
        name: "issue87_duplicate_and_null",
        source: r#"
import java.util.*;

void main() {
    try {
        IO.println(Map.of("a", 1, "a", 2));
    } catch (IllegalArgumentException e) {
        IO.println(e);
    }
    try {
        Set.of(1, 1);
    } catch (IllegalArgumentException e) {
        IO.println(e);
    }
    try {
        List.of("a", null);
    } catch (NullPointerException e) {
        IO.println("npe");
    }
    try {
        Map.of("a", null);
    } catch (NullPointerException e) {
        IO.println("npe2");
    }
    try {
        new TreeMap<String, Integer>().put(null, 1);
    } catch (NullPointerException e) {
        IO.println("npe3");
    }
    try {
        new TreeSet<String>().add(null);
    } catch (NullPointerException e) {
        IO.println("npe4");
    }
}
"#,
        expected_output: "java.lang.IllegalArgumentException: duplicate key: a\njava.lang.IllegalArgumentException: duplicate element: 1\nnpe\nnpe2\nnpe3\nnpe4\n",
    },
    PositiveCase {
        name: "issue87_inheritance_rules",
        source: r#"
class A {
    A() {}
    A(int x) {}
    protected Object f() {
        return 1;
    }
    Number n() {
        return 1;
    }
    void g() throws Exception {}
}
class B extends A {
    B() {
    }
    public String f() {
        return "s";
    }
    Integer n() {
        return 2;
    }
    void g() {}
}
class C extends A {
}
class V {
    V(int... x) {
        IO.println(x.length);
    }
}
class W extends V {
}
class F {
    final int a;
    final int b = 2;
    {
        a = 5;
    }
}
class G {
    final int a;
    G() {
        this(3);
    }
    G(int a) {
        this.a = a;
    }
}
class H {
    final int a;
    H(boolean b) {
        if (b) a = 1;
        else a = 2;
    }
}
class T {
    final int a;
    T(String s) {
        int t;
        try {
            t = Integer.parseInt(s);
        } catch (NumberFormatException e) {
            t = 0;
        }
        a = t;
    }
}
class U {
    final int a;
    U(int x) {
        if (x < 0) throw new IllegalArgumentException();
        a = x;
    }
}
class X {
    final int a;
    X(int k) {
        switch (k) {
            case 1 -> a = 1;
            default -> a = 2;
        }
    }
}
void main() {
    IO.println(new B().f() + new B().n());
    new C();
    new W();
    IO.println(new F().a + new G().a + new H(true).a + new T("4").a + new U(5).a + new X(1).a);
}
"#,
        expected_output: "s2\n0\n19\n",
    },
    PositiveCase {
        name: "issue87_narrowing_constants",
        source: r#"
void main() {
    final int K = 10;
    byte b = K;
    b += 5;
    b++;
    short s = 100;
    char c = 65;
    c += 1;
    c++;
    byte d = (byte) 300;
    byte[] a = {1, 2, 3};
    a[0] = 5;
    short t = b;
    int i = b + s;
    long l = i;
    char e = (char) (c + 1);
    byte n = -128;
    final byte F = 3;
    byte g = F + 1;
    short h = 'a';
    IO.println(b + s + c + d + a[0] + t + i + l + e + n + g + h);
    byte[] bs = new byte[2];
    bs[0] = 7;
    bs[1] = (byte) (bs[0] * 2);
    for (byte z : bs) IO.println(z);
    short m = true ? 1 : 2;
    IO.println(m);
    byte u = b;
    IO.println(u);
    for (char q = 'a'; q < 'd'; q++) IO.print(q);
    IO.println();
    switch (b) {
        case 16 -> IO.println("s");
        default -> IO.println("d");
    }
    Byte bb = 5;
    Short ss = 6;
    IO.println(bb + ss);
    byte w = b--;
    IO.println(w);
}
"#,
        expected_output: "521\n7\n14\n1\n16\nabc\ns\n11\n16\n",
    },
    PositiveCase {
        name: "issue87_narrowing_edges",
        source: r#"
import java.util.*;

class K {
    static final int N = 5 * 2;
    static final byte B = 4;
    static final int M = Integer.parseInt("3");
    final int f = 7;
    byte g = 1;
    static byte sb = 2;
    void t() {
        g = 3;
        g = (byte) (g + 1);
        this.g = 5;
        sb = 6;
        K.sb = 7;
        byte q = N;
        byte w = B;
        IO.println(g + sb + q + w);
    }
}

byte ret(int k) {
    if (k > 0) return 1;
    return (byte) k;
}
char rc() {
    return 66;
}
short rs(byte b) {
    return b;
}
byte arr(byte[] a) {
    return a[0];
}
int wid(byte b) {
    return b;
}
void va(byte... bs) {
    IO.println(bs.length);
}

void main() {

    final int k = 10;
    final int k2 = k * 3 + 1;
    byte b = k2;
    short s = b;
    s = 1000;
    b = -128;
    b = 'a';
    char c = k2 + 40;
    c = 'a' + 1;
    IO.println(b + " " + s + " " + c);

    byte[] ba = {1, -2, 'c', (byte) 200};
    ba[1] = 4;
    ba[0] = ba[1];
    short[][] sa = {{1, 2}, {300}};
    sa[1][0] = 5;
    Byte[] bb = {1, 2};
    IO.println(ba[3] + sa[1][0] + bb[1]);

    new K().t();
    IO.println(ret(3) + rc() + rs((byte) 4) + arr(ba) + wid(b));
    byte x = arr(ba);
    short y = rs(x);
    var v = x;
    byte z = v;
    IO.println(x + y + z);

    for (byte e : ba) {
        byte f = e;
        IO.print(f + " ");
    }
    IO.println();
    byte t = true ? (byte) 1 : b;
    boolean fl = b > 0;
    byte u = fl ? b : x;
    IO.println(t + u);
    short sh = 0x7f;
    byte bit = 0b101 & 7;
    byte neg = ~5;
    byte shf = 1 << 3;
    IO.println(sh + bit + neg + shf);

    List<Byte> lb = new ArrayList<>();
    lb.add((byte) 3);
    byte g = lb.get(0);
    IO.println(g);
    Integer boxed = 5;
    int i = boxed;
    long l = b;
    float fl2 = s;
    double d = b;
    IO.println(i + l + fl2 + d);
    char up = 'a';
    up += 2;
    up++;
    int ci = up;
    IO.println(up + "" + ci);
    byte sw = switch (i) {
        case 5 -> 9;
        default -> 1;
    };
    IO.println(sw);
    va((byte) 1, (byte) 2);
    byte a1 = 1, a2 = 2;
    a1 = a2;
    a1 += 300;
    IO.println(a1);
    short r = (short) (a1 + a2);
    IO.println(r);
    final char fc = 'x';
    short fs = fc;
    byte fb = fc;
    IO.println(fs + fb);
    b = x = 3;
    IO.println(b + x);

}
"#,
        expected_output: "97 1000 b\n-49\n26\n172\n12\n4 4 99 -56 \n98\n134\n3\n1199.0\nd100\n9\n2\n46\n48\n240\n6\n",
    },
    PositiveCase {
        name: "issue87_override_edges",
        source: r#"
import java.util.*;

import java.util.function.*;

import java.io.*;

abstract class Shape {
    protected abstract double area();
    public String toString() {
        return "S" + area();
    }
    Shape self() {
        return this;
    }
    Object any() {
        return 1;
    }
    List<Integer> l() {
        return new ArrayList<>();
    }
    int[] arr() {
        return new int[1];
    }
    void t() throws IOException {}
    private void p() {}
    static void s() {}
}

class Sq extends Shape {
    public double area() {
        return 4;
    }
    Sq self() {
        return this;
    }
    Integer any() {
        return 2;
    }
    public ArrayList<Integer> l() {
        return new ArrayList<>(List.of(1));
    }
    int[] arr() {
        return new int[2];
    }
    void t() throws FileNotFoundException {}
    int p() {
        return 1;
    }
    static void s() {}
}

interface G<T> {
    T get(T t);
    default String nm() {
        return "g";
    }
    static int st() {
        return 1;
    }
}
class GI implements G<Integer> {
    public Integer get(Integer t) {
        return t + 1;
    }
    public String nm() {
        return "gi";
    }
    static String st() {
        return "s";
    }
}

abstract class GA<T extends Comparable<T>> {
    abstract T best(List<T> l);
    void put(T t) {
    }
}
class GB extends GA<String> {
    String best(List<String> l) {
        return l.get(0);
    }
    void put(String t) {
        IO.println(t);
    }
}

class Cmp implements Comparable<Cmp>, Runnable, AutoCloseable {
    public int compareTo(Cmp o) {
        return 0;
    }
    public void run() {
        IO.println("run");
    }
    public void close() {
        IO.println("close");
    }
    @Override public boolean equals(Object o) {
        return true;
    }
    public boolean equals(Cmp c) {
        return false;
    }
    boolean equals(String s) {
        return true;
    }
    public int hashCode() {
        return 1;
    }
    String toString(int x) {
        return "x";
    }
}

enum Op {
    ADD {
        int ap(int a) {
            return a + 1;
        }
    }, SUB {
        int ap(int a) {
            return a - 1;
        }
    };
    abstract int ap(int a);
}
enum Lv {
    LO(1), HI(2);
    private final int v;
    Lv(int v) {
        this.v = v;
    }
    int v() {
        return v;
    }
}
record P(int x) {
    public int x() {
        return x + 1;
    }
    public String toString() {
        return "P";
    }
    P {
        if (x < 0) throw new IllegalArgumentException();
    }
}

class Ex extends Exception {
    final int code;
    Ex(int c) {
        super("e");
        code = c;
    }
    public String getMessage() {
        return "m" + code;
    }
}
class V {
    V(String s, int... x) {}
    V(Object... o) {
        IO.println("v" + o.length);
    }
}
class W extends V {
    W() {
        IO.println("w");
    }
}
class Outer {
    class In {
        In() {
            IO.println("in");
        }
    }
    class In2 extends In {
    }
    class Loc extends In {
        final int q;
        Loc() {
            q = 1;
        }
    }
}

class Fin {
    private final List<String> l;
    private final int[] a = {1};
    final String s;
    final int n;
    Fin(List<String> l) {
        this(l, 1);
    }
    Fin(List<String> l, int n) {
        this.l = l;
        if (n > 0) {
            this.n = 1;
        } else {
            this.n = 2;
            return2();
        }
        String t;
        for (int i = 0; ; i++) {
            if (i > 2) {
                t = "z";
                break;
            }
        }
        s = t;
    }
    void return2() {
    }
    int k() {
        return l.size() + a[0] + s.length() + n;
    }
}
class Fr {
    final int a;
    Fr(int x) {
        if (x > 0) {
            a = 1;
            return;
        }
        a = 2;
    }
}
class Ft {
    final int a;
    Ft() {
        while (true) {
            a = 1;
            break;
        }
    }
}

class Fl {
    final Function<Integer, Integer> f;
    final Runnable r;
    Fl() {
        f = z -> {
            if (z > 0) {
                return z;
            }
            return 0;
        };
        r = () -> {
            return;
        };
    }
}
class Fs {
    final int a;
    Fs(String s) {
        a = switch (s) {
            case "a" -> 1;
            default -> 2;
        };
    }
}
class An {
    final int z;
    An() {
        z = 3;
        Runnable r = new Runnable() {
            final int y = 4;
            public void run() {
                IO.println(z + y);
            }
        };
        r.run();
    }
}

void main() throws Exception {
    Shape s = new Sq();
    IO.println(s + "" + s.self().any() + s.l() + s.arr().length);
    s.t();
    IO.println(new GI().get(1) + new GI().nm() + GI.st() + G.st());
    new GB().put("k");
    try (Cmp c = new Cmp()) {
        c.run();
    }
    IO.println(Op.ADD.ap(1) + Lv.HI.v() + new P(1).x() + "" + new P(2));
    new W();
    Outer o = new Outer();
    o.new In2();
    o.new Loc();
    IO.println(new Fin(List.of("a")).k() + new Fr(1).a + new Fr(0).a + new Ft().a + new Fs("a").a);
    new Fl().r.run();
    IO.println(new Fl().f.apply(3));
    new An();
    try {
        throw new Ex(3);
    } catch (Ex e) {
        IO.println(e.getMessage());
    }
    Comparator<String> cmp = new Comparator<>() {
        public int compare(String a, String b) {
            return b.compareTo(a);
        }
    };
    IO.println(cmp.compare("a", "b"));
}
"#,
        expected_output: "S4.02[1]2\n2gis1\nk\nrun\nclose\n6P\nv0\nw\nin\nin\n9\n3\n7\nm3\n1\n",
    },
    PositiveCase {
        name: "issue87_thrown_and_nulls",
        source: r#"
import java.util.*;

import java.util.stream.*;

import java.io.*;

import java.util.function.*;

import java.util.concurrent.*;

class My extends Exception {
    My(String s) {
        super(s);
    }
}
class Sub extends My {
    Sub() {
        super("sub");
    }
}
class Rs implements Closeable {
    public void close() throws IOException {
        IO.println("c");
    }
}
class Ct {
    Ct() throws My {
        throw new My("ct");
    }
}
class Cd extends Ct {
    Cd() throws My {
    }
}
interface Th {
    void go() throws My;
}

void f() throws My {
    throw new Sub();
}
void g(Th t) {
    try {
        t.go();
    } catch (Sub e) {
        IO.println("S");
    } catch (My e) {
        IO.println("M" + e.getMessage());
    }
}

void main() throws Exception {

    try {
        f();
    } catch (Sub e) {
        IO.println("s");
    } catch (My e) {
        IO.println("m");
    }
    try (Rs r = new Rs()) {
        IO.println("b");
    } catch (IOException e) {
    }
    try {
        new Ct();
    } catch (My e) {
        IO.println(e.getMessage());
    }
    try {
        new Cd();
    } catch (My e) {
        IO.println("cd");
    }
    g(() -> {
        throw new My("l");
    });
    g(() -> {
        throw new Sub();
    });
    g(this::f);
    try {
        try {
            f();
        } catch (Sub e) {
            throw e;
        }
    } catch (My e) {
        IO.println("re");
    }
    try {
        try {
            f();
        } catch (Exception e) {
            throw e;
        }
    } catch (My e) {
        IO.println("re2");
    }
    try {
        throw new Exception("q");
    } catch (RuntimeException e) {
    } catch (Exception e) {
        IO.println("q");
    }
    Callable<Integer> cl = () -> 3;
    try {
        IO.println(cl.call());
    } catch (Exception e) {
    }
    try {
        if (true) throw new IOException("io");
    } catch (IOException | IllegalStateException e) {
        IO.println(e.getMessage());
    }
    try {
        IO.println("n");
    } catch (RuntimeException | Error e) {
    }
    Exception w = new My("w");
    try {
        throw w;
    } catch (My e) {
        IO.println("w");
    }

    try {
        Map<Integer, String> m = Stream.of("a", "bb").collect(Collectors.toMap(String::length, x -> x));
        IO.println(m);
        m = Stream.of("a", "b").collect(Collectors.toMap(String::length, x -> x, (a, b) -> a + b));
        IO.println(m);
    } catch (IllegalStateException e) {
        IO.println("no");
    }

    Stream<Integer> s = Stream.of(3, 1, 2);
    s = s.filter(x -> x > 1);
    s = s.map(x -> x * 2);
    IO.println(s.toList());
    IntStream is = IntStream.rangeClosed(1, 3);
    is = is.map(x -> x + 1);
    IO.println(is.sum());
    for (int i = 0; i < 2; i++) {
        Stream<String> q = Stream.of("z");
        IO.println(q.count());
    }
    Supplier<Stream<String>> sp = () -> Stream.of("a", "b");
    IO.println(sp.get().count() + sp.get().count());
    Stream<Integer> inf = Stream.iterate(1, x -> x + 1);
    IO.println(inf.limit(3).toList());
    Stream<Integer> r2 = Stream.of(1, 2);
    boolean any = r2.anyMatch(x -> x > 1);
    try {
        r2.anyMatch(x -> x > 5);
    } catch (IllegalStateException e) {
        IO.println("used" + any);
    }
    IO.println(Stream.of("a", null).filter(Objects::nonNull).toList());

    TreeMap<String, Integer> tm = new TreeMap<>((a, b) -> a == null ? (b == null ? 0 : -1) : b == null ? 1 : a.compareTo(b));
    tm.put(null, 1);
    tm.put("a", 2);
    IO.println(tm);
    TreeSet<String> ts = new TreeSet<>((a, b) -> a == null ? (b == null ? 0 : 1) : b == null ? -1 : a.compareTo(b));
    ts.add(null);
    ts.add("b");
    IO.println(ts);
    try {
        new TreeMap<String, Integer>().get(null);
    } catch (NullPointerException e) {
        IO.println("n1");
    }
    IO.println(new ArrayList<>(Arrays.asList("a", null)));
    try {
        Set.of("x", null);
    } catch (NullPointerException e) {
        IO.println("n2");
    }
    try {
        Map.of("k", 1, "j", 2, "k", 3);
    } catch (IllegalArgumentException e) {
        IO.println(e.getMessage());
    }
    try {
        Stream.of("x").collect(Collectors.toMap(x -> x, x -> (String) null));
    } catch (NullPointerException e) {
        IO.println("n3");
    }

}
"#,
        expected_output: "s\nb\nc\nct\ncd\nMl\nS\nS\nre\nre2\nq\n3\nio\nn\nw\n{1=a, 2=bb}\n{1=ab}\n[6, 4]\n9\n1\n1\n4\n[1, 2, 3]\nusedtrue\n[a]\n{null=1, a=2}\n[b, null]\nn1\n[a, null]\nn2\nduplicate key: k\nn3\n",
    },
    PositiveCase {
        name: "issue87_to_map_and_stream_reuse",
        source: r#"
import java.util.*;

import java.util.stream.*;

void main() {
    try {
        Stream.of("a", "b", "aa").collect(Collectors.toMap(String::length, s -> s));
    } catch (IllegalStateException e) {
        IO.println(e);
    }
    Stream<String> s = Stream.of("a", "b");
    IO.println(s.count());
    try {
        s.forEach(x -> IO.println(x));
    } catch (IllegalStateException e) {
        IO.println(e);
    }
    IntStream q = IntStream.range(0, 3);
    q.map(x -> x + 1);
    try {
        q.sum();
    } catch (IllegalStateException e) {
        IO.println(e.getMessage());
    }
    Stream<Integer> t = List.of(1, 2).stream();
    Stream<Integer> u = t.filter(x -> x > 1);
    IO.println(u.toList());
    try {
        u.toList();
    } catch (IllegalStateException e) {
        IO.println("closed");
    }
}
"#,
        expected_output: "java.lang.IllegalStateException: Duplicate key 1 (attempted merging values a and b)\n2\njava.lang.IllegalStateException: stream has already been operated upon or closed\nstream has already been operated upon or closed\n[2]\nclosed\n",
    },
    PositiveCase {
        name: "issue85_array_typed_lambda_params_and_sort",
        source: r#"
import java.util.*;

import java.util.function.*;

class Main {

    public static void main(String[] args) {

        Function<int[], Integer> f = (int[] p) -> p[0] + p[1];

        BiFunction<List<String>, Integer, String> g = (List<String> l, Integer i) -> l.get(i);

        BinaryOperator<Integer> h = (final Integer a, final Integer b) -> a * b;

        System.out.println(f.apply(new int[]{1, 2}) + g.apply(List.of("a", "b"), 1) + h.apply(3, 4));

        int[][] iv = {{3, 1}, {1, 2}, {2, 0}};

        Arrays.sort(iv, (x, y) -> x[0] - y[0]);

        System.out.println(Arrays.deepToString(iv));

        Arrays.sort(iv, Comparator.comparingInt(x -> x[1]));

        System.out.println(Arrays.deepToString(iv));

    }

}
"#,
        expected_output: "3b12\n[[1, 2], [2, 0], [3, 1]]\n[[2, 0], [3, 1], [1, 2]]\n",
    },
    PositiveCase {
        name: "issue85_arraycopy",
        source: r#"
import java.util.*;

class Main {

    public static void main(String[] args) {

        int[] a = {1, 2, 3, 4, 5};

        System.arraycopy(a, 0, a, 1, 4);

        System.out.println(Arrays.toString(a));

        String[] s = {"a", "b"}, t = new String[3];

        System.arraycopy(s, 0, t, 1, 2);

        System.out.println(Arrays.toString(t));

        int[][] tests = {{-1, 0, 1}, {0, -1, 1}, {0, 0, -1}, {4, 0, 2}, {0, 4, 2}, {5, 5, 0}};

        for (int[] q : tests) {

            try {
                System.arraycopy(a, q[0], a, q[1], q[2]);
                System.out.println("ok");
            }
            catch (ArrayIndexOutOfBoundsException e) {
                System.out.println(e.getMessage());
            }

        }

        try {
            System.arraycopy(s, 1, t, 0, 5);
        } catch (IndexOutOfBoundsException e) {
            System.out.println(e.getMessage());
        }

        try {
            int[] n = null;
            System.arraycopy(n, 0, a, 0, 1);
        } catch (NullPointerException e) {
            System.out.println("npe");
        }

        long[] big = new long[2];
        Object o = "str";

        try {
            System.arraycopy(a, 0, big, 0, 1);
        } catch (ArrayStoreException e) {
            System.out.println(e.getMessage());
        }

        try {
            System.arraycopy(s, 0, a, 0, 1);
        } catch (ArrayStoreException e) {
            System.out.println(e.getMessage());
        }

        try {
            System.arraycopy(a, 0, s, 0, 1);
        } catch (ArrayStoreException e) {
            System.out.println(e.getMessage());
        }

        try {
            System.arraycopy(o, 0, a, 0, 1);
        } catch (ArrayStoreException e) {
            System.out.println(e.getMessage());
        }

        try {
            System.arraycopy(a, 0, o, 0, 1);
        } catch (ArrayStoreException e) {
            System.out.println(e.getMessage());
        }

    }

}
"#,
        expected_output: "[1, 1, 2, 3, 4]\n[null, a, b]\narraycopy: source index -1 out of bounds for int[5]\narraycopy: destination index -1 out of bounds for int[5]\narraycopy: length -1 is negative\narraycopy: last source index 6 out of bounds for int[5]\narraycopy: last destination index 6 out of bounds for int[5]\nok\narraycopy: last source index 6 out of bounds for object array[2]\nnpe\narraycopy: type mismatch: can not copy int[] into long[]\narraycopy: type mismatch: can not copy object array[] into int[]\narraycopy: type mismatch: can not copy int[] into object array[]\narraycopy: source type java.lang.String is not an array\narraycopy: destination type java.lang.String is not an array\n",
    },
    PositiveCase {
        name: "issue85_boolean_and_character",
        source: r#"
import java.util.*;

class Main {

    public static void main(String[] args) {

        System.out.println(Boolean.TRUE + " " + Boolean.FALSE + " " + Boolean.valueOf("TRUE") + " " + Boolean.parseBoolean("yes") + " " + Boolean.parseBoolean(null));

        System.out.println(Boolean.logicalXor(true, false) + " " + Boolean.logicalAnd(true, false) + " " + Boolean.logicalOr(true, false) + " " + Boolean.compare(true, false) + " " + Boolean.toString(true).length());

        Boolean b = Boolean.valueOf(true);

        if (b) System.out.println("yes " + b.equals(Boolean.TRUE));

        Character c = Character.valueOf('x');

        System.out.println(c + " " + c.equals('x') + " " + (char) (c + 1));

        System.out.println(java.util.stream.Stream.of("true", "no").map(Boolean::parseBoolean).toList());

    }

}
"#,
        expected_output: "true false true false false\ntrue false true 1 4\nyes true\nx true y\n[true, false]\n",
    },
    PositiveCase {
        name: "issue85_iterable_and_iterator",
        source: r#"
import java.util.*;

class Range implements Iterable<Integer> {

    private final int lo, hi;

    Range(int lo, int hi) {
        this.lo = lo;
        this.hi = hi;
    }

    @Override public Iterator<Integer> iterator() {

        return new Iterator<>() {

            int cur = lo;

            @Override public boolean hasNext() {
                return cur < hi;
            }

            @Override public Integer next() {

                if (!hasNext()) throw new NoSuchElementException("end");

                return cur++;

            }

        };

    }

}

class Bag<T> implements Iterable<T> {

    private final List<T> items;

    Bag(List<T> items) {
        this.items = items;
    }

    public Iterator<T> iterator() {
        return items.iterator();
    }

}

class Main {

    static <T> void show(Iterable<T> xs) {
        for (T x : xs) System.out.print(x + ";");
        System.out.println();
    }

    public static void main(String[] args) {

        Range r = new Range(1, 4);

        outer:
        for (int i : r) {

            for (int j : r) {

                if (j == 3) continue outer;

                if (i == 3) break outer;

                System.out.println(i + "," + j);

            }

        }

        Iterator<Integer> it = r.iterator();

        it.next();

        it.forEachRemaining(x -> System.out.println("rest " + x));

        try {
            it.remove();
        } catch (UnsupportedOperationException e) {
            System.out.println(e.getMessage());
        }

        try {
            it.next();
        } catch (NoSuchElementException e) {
            System.out.println("none " + e.getMessage());
        }

        r.forEach(x -> System.out.print(x + " "));

        System.out.println();

        show(List.of("a", "b"));

        show(new TreeSet<>(List.of("z", "y")));

        show(new Bag<>(List.of("p", "q")));

        Iterable<String> raw = List.of("m", "n");

        raw.forEach(System.out::println);

        for (String s : raw) System.out.println(s.length());

        Iterator<String> li = new ArrayList<>(List.of("k", "l")).iterator();

        while (li.hasNext()) System.out.println(li.next());

    }

}
"#,
        expected_output: "1,1\n1,2\n2,1\n2,2\nrest 2\nrest 3\nremove\nnone end\n1 2 3 \na;b;\ny;z;\np;q;\nm\nn\n1\n1\nk\nl\n",
    },
    PositiveCase {
        name: "issue85_local_class_captures",
        source: r#"
import java.util.*;

import java.util.function.*;

class MyIt implements Iterator<String> {
    int n = 2;
    public boolean hasNext() {
        return n > 0;
    }
    public String next() {
        return "n" + n--;
    }
}

class Main {

    public static void main(String[] args) {

        for (int i = 0; i < 3; i++) {

            final int id = i;

            class Job {
                int run() {
                    return id * id;
                }
            }

            Supplier<Job> mk = () -> new Job();

            System.out.println(mk.get().run());

        }

        class Node {
            int v;
            Node next;
            Node(int v, Node next) {
                this.v = v;
                this.next = next;
            }
            int sum() {
                return v + (next == null ? 0 : next.sum());
            }
        }

        System.out.println(new Node(1, new Node(2, null)).sum());

        class Box<T> {
            T v;
            Box(T v) {
                this.v = v;
            }
            T get() {
                return v;
            }
        }

        System.out.println(new Box<>("hi").get().length());

        String tag = "t";

        class Ev implements Comparable<Ev> {
            int p;
            Ev(int p) {
                this.p = p;
            }
            public int compareTo(Ev o) {
                return Integer.compare(p, o.p);
            }
            public String toString() {
                return tag + p;
            }
        }

        List<Ev> l = new ArrayList<>(List.of(new Ev(3), new Ev(1)));

        Collections.sort(l);

        System.out.println(l);

        new MyIt().forEachRemaining(System.out::println);

    }

}
"#,
        expected_output: "0\n1\n4\n3\n2\n[t1, t3]\nn2\nn1\n",
    },
    PositiveCase {
        name: "issue85_local_types",
        source: r#"
import java.util.*;

class Main {

    int k = 7;

    int inst(int add) {

        class Helper {
            int get() {
                return k + add;
            }
        }

        return new Helper().get();

    }

    static void a() {
        record P(int v) {}
        System.out.println(new P(1));
    }

    static void b() {
        record P(String s, int w) {}
        System.out.println(new P("x", 2));
        class Q {
            String n() {
                return getClass().getName();
            }
        }
        System.out.println(new Q().n());
    }

    public static void main(String[] args) {

        int base = 10;

        class Counter {

            int n;

            Counter() {
                this(1);
            }

            Counter(int n) {
                this.n = n;
            }

            int next() {
                n++;
                return n + base;
            }

            Counter copy() {
                return new Counter(n);
            }

        }

        Counter c = new Counter();

        System.out.println(c.next() + " " + c.copy().next() + " " + new Counter(5).next());

        abstract class Shape {
            abstract int area();
            public String toString() {
                return "S" + area();
            }
        }

        final class Sq extends Shape {
            int s;
            Sq(int s) {
                this.s = s;
            }
            int area() {
                return s * s;
            }
        }

        List<Shape> shapes = List.of(new Sq(2), new Sq(3));

        System.out.println(shapes);

        enum Color {
            RED, GREEN;
            Color other() {
                return this == RED ? GREEN : RED;
            }
        }

        System.out.println(Color.RED.other() + " " + Color.values().length);

        interface Op {
            int run(int x);
        }

        Op dbl = x -> x * 2;

        System.out.println(dbl.run(4));

        record Pt(int x, int y) {
            int sum() {
                return x + y;
            }
            static Pt zero() {
                return new Pt(0, 0);
            }
        }

        System.out.println(new Pt(1, 2) + " " + Pt.zero().sum() + " " + new Pt(1, 2).equals(new Pt(1, 2)));

        a();
        b();

        System.out.println(new Main().inst(3));

    }

}
"#,
        expected_output: "12 13 16\n[S4, S9]\nGREEN 2\n8\nPt[x=1, y=2] 0 true\nP[v=1]\nP[s=x, w=2]\nMain$1Q\n10\n",
    },
    PositiveCase {
        name: "issue85_map_entry_and_replace_all",
        source: r#"
import java.util.*;

class Main {

    public static void main(String[] args) {

        Map<String, Integer> m = new TreeMap<>(Map.of("a", 1, "b", 2));

        for (Map.Entry<String, Integer> e : m.entrySet()) {

            int old = e.setValue(e.getValue() * 10);

            System.out.println(old + " " + e);

        }

        System.out.println(m);

        m.replaceAll((k, v) -> v + k.length());

        System.out.println(m);

        Map.Entry<String, Integer> e = Map.entry("k", 3);

        System.out.println(e + " " + e.getKey() + " " + (e.getValue() + 1) + " " + e.equals(Map.entry("k", 3)));

        try {
            e.setValue(4);
        } catch (UnsupportedOperationException x) {
            System.out.println("uoe " + x.getMessage());
        }

        Map.Entry<String, Integer> s = new AbstractMap.SimpleEntry<>("s", 1);

        System.out.println(s.setValue(9) + " " + s);

        System.out.println(new TreeMap<>(Map.ofEntries(Map.entry(2, "x"), Map.entry(1, "y"))));

        try {
            Map.entry(null, 1);
        } catch (NullPointerException x) {
            System.out.println("npe");
        }

        try {
            Map.ofEntries(Map.entry(1, 1), Map.entry(1, 2));
        } catch (IllegalArgumentException x) {
            System.out.println(x.getMessage());
        }

        try {
            Map.of("a", 1).replaceAll((k, v) -> 0);
        } catch (UnsupportedOperationException x) {
            System.out.println("uoe2");
        }

        try {
            Map.of("a", 1).entrySet().iterator().next().setValue(3);
        } catch (UnsupportedOperationException x) {
            System.out.println("uoe3");
        }

        List<Map.Entry<String, Integer>> es = new ArrayList<>(m.entrySet());

        es.sort((p, q) -> q.getValue() - p.getValue());

        System.out.println(es);

        Map<String, List<Integer>> g = new HashMap<>();

        g.put("z", new ArrayList<>(List.of(1)));

        for (var en : g.entrySet()) en.getValue().add(2);

        System.out.println(g);

    }

}
"#,
        expected_output: "1 a=10\n2 b=20\n{a=10, b=20}\n{a=11, b=21}\nk=3 k 4 true\nuoe not supported\n1 s=9\n{1=y, 2=x}\nnpe\nduplicate key: 1\nuoe2\nuoe3\n[b=21, a=11]\n{z=[1, 2]}\n",
    },
    PositiveCase {
        name: "issue88_access_order_map",
        source: r#"
import java.util.*;

class Lru<K, V> extends LinkedHashMap<K, V> {
    private final int cap;
    Lru(int cap) {
        super(16, 0.75f, true);
        this.cap = cap;
    }

    @Override protected boolean removeEldestEntry(Map.Entry<K, V> e) {
        return size() > cap;
    }
}

class Main {

    public static void main(String[] args) {

        Lru<String, Integer> c = new Lru<>(2);

        c.put("a", 1);
        c.put("b", 2);
        c.get("a");
        c.put("c", 3);
        System.out.println(c + " " + c.size() + c.containsKey("b"));

        Map<String, Integer> t = new LinkedHashMap<>(8, 0.5f, true);

        for (String k : "x y z".split(" ")) t.put(k, k.length());

        t.get("x");
        t.merge("y", 5, Integer::sum);
        t.containsKey("z");
        t.computeIfAbsent("w", k -> 0);

        System.out.println(t);

        Map<Integer, Integer> f = new LinkedHashMap<>(16, 0.75f, false);
        f.put(1, 1);
        f.put(2, 2);
        f.get(1);
        System.out.println(f);

        try {
            for (String k : t.keySet()) t.get(k);
        } catch (ConcurrentModificationException e) {
            System.out.println("cme");
        }

    }

}
"#,
        expected_output: "{a=1, c=3} 2false\n{z=1, x=1, y=6, w=0}\n{1=1, 2=2}\ncme\n",
    },
    PositiveCase {
        name: "issue88_annotations",
        source: r#"
import java.util.*;

import java.lang.annotation.*;

@Retention(RetentionPolicy.RUNTIME) @Target({
    ElementType.METHOD, ElementType.TYPE})
@interface Info {
    String author() default "x";
    int version() default 1;
}

@Info(author = "me", version = 2) class Doc {

    @Deprecated(since = "1") int count = 1;

    @Info @Deprecated public int old() {
        return count;
    }

    @java.lang.Override public String toString() {
        return "doc";
    }

}

class Main {

    @SafeVarargs static <T> T first(final T... ts) {
        return ts[0];
    }

    public static void main(String[] args) {

        @SuppressWarnings({
            "unchecked", "rawtypes"}) List<String> xs = new ArrayList<>();

        xs.add("a");

        for (@SuppressWarnings("unused") String s : xs) System.out.println(s);

        System.out.println(new Doc().old() + first("p", "q"));

    }

}
"#,
        expected_output: "a\n1p\n",
    },
    PositiveCase {
        name: "issue88_collection_type",
        source: r#"
import java.util.*;

class Main {

    static void show(Collection<?> c) {
        for (Object o : c) System.out.print(o + ",");
        System.out.println(c.size());
    }

    static double total(Collection<? extends Number> c) {
        double t = 0;
        for (Number n : c) t += n.doubleValue();
        return t;
    }

    public static void main(String[] args) {

        Collection<Integer> s = new TreeSet<>(List.of(3, 1, 2));

        Collection<Integer> l = new ArrayList<>(List.of(1, 2, 2, 5));

        show(s);
        show(l);
        show(new PriorityQueue<>(List.of(4)));
        show(Map.of("k", 7).values());

        System.out.println(s.add(1) + " " + l.add(1) + " " + s.remove(1) + " " + l.remove(5) + " " + s.contains(2) + " " + l.containsAll(s));

        s.addAll(l);
        l.removeAll(List.of(2));
        l.removeIf(x -> x > 3);

        System.out.println(s + " " + l + " " + s.isEmpty() + s.equals(Set.of(1, 2, 3)));

        s.retainAll(List.of(1));
        s.forEach(System.out::println);
        l.forEach(x -> System.out.print(x + ";"));
        System.out.println();

        System.out.println(l.stream().mapToInt(x -> x).sum() + s.stream().count());

        List<Integer> copy = new ArrayList<>(s);
        copy.addAll(l);
        System.out.println(copy + " " + Collections.max(l) + new HashSet<>(l));

        Iterator<Integer> it = s.iterator();
        it.next();
        it.remove();
        System.out.println(s.size());

        Object o = l;
        System.out.println((o instanceof Collection<?>) + " " + (o instanceof Collection<?> c ? c.size() : -1));

        Collection<String> names = Set.of("z");
        for (String n : names) System.out.println(n.toUpperCase());

        List<Integer> back = (List<Integer>) l;
        System.out.println(back.get(0));

        l.clear();
        System.out.println(l + "" + total(List.of(1.5, 2.5)));

        try {
            for (Integer x : copy) copy.add(x);
        } catch (ConcurrentModificationException e) {
            System.out.println("cme");
        }

        Collection<Integer> q = new ArrayDeque<>();
        q.add(4);
        System.out.println(q);

    }

}
"#,
        expected_output: "1,2,3,3\n1,2,2,5,4\n4,1\n7,1\nfalse true true true true false\n[1, 2, 3] [1, 1] falsetrue\n1\n1;1;\n3\n[1, 1, 1] 1[1]\n0\ntrue 2\nZ\n1\n[]4.0\ncme\n[4]\n",
    },
    PositiveCase {
        name: "issue88_entry_comparators",
        source: r#"
import java.util.*;

import java.util.stream.*;

class Main {

    public static void main(String[] args) {

        Map<String, Integer> m = new HashMap<>(Map.of("x", 2, "y", 9, "z", 5));

        System.out.println(m.entrySet().stream().sorted(Map.Entry.comparingByValue()).map(e -> e.getKey()).toList());

        System.out.println(m.entrySet().stream().sorted(Map.Entry.<String, Integer>comparingByValue().reversed()).limit(2).map(Map.Entry::getKey).collect(Collectors.joining(",")));

        System.out.println(m.entrySet().stream().sorted(Map.Entry.comparingByKey(Comparator.reverseOrder())).toList());

        System.out.println(Collections.max(m.entrySet(), Map.Entry.comparingByValue()).getKey());

        System.out.println(m.entrySet().stream().min(Map.Entry.comparingByValue()).get().getKey());

        Iterator<Map.Entry<String, Integer>> it = new TreeMap<>(m).entrySet().iterator();

        while (it.hasNext()) {
            Map.Entry<String, Integer> e = it.next();
            System.out.print(e.getKey() + e.getValue() + " ");
        }

        System.out.println();

    }

}
"#,
        expected_output: "[x, z, y]\ny,z\n[z=5, y=9, x=2]\ny\nx\nx2 y9 z5 \n",
    },
    PositiveCase {
        name: "issue88_max_with_comparator",
        source: r#"
import java.util.*;

class Main {
    public static void main(String[] a) {
        List<Integer> l = List.of(3, 9, 1);
        System.out.println(Collections.max(l, (x, y) -> y - x) + " " + Collections.min(l, Comparator.reverseOrder()) + Collections.max(Set.of("aa", "b"), Comparator.comparing(s -> s.length())));
    }
}
"#,
        expected_output: "1 9aa\n",
    },
    PositiveCase {
        name: "issue88_null_elements",
        source: r#"
import java.util.*;

class Main {

    public static void main(String[] args) {

        Map<String, Integer> m = new LinkedHashMap<>();

        m.put("a", null);
        m.put(null, 1);
        System.out.println(m + " " + m.get(null) + m.containsKey(null) + m.containsValue(null));

        System.out.println(m.putIfAbsent("a", 5) + " " + m.putIfAbsent("a", 6) + " " + m.get("a"));

        List<Integer> l = new ArrayList<>(Arrays.asList(1, null, 3));
        l.add(0, null);

        System.out.println(l + " " + l.contains(null) + l.indexOf(null) + l.remove(null) + l);

        Set<String> s = new HashSet<>();
        s.add(null);
        System.out.println(s.contains(null) + " " + s + s.remove(null));

        try {
            int x = m.get("none");
        } catch (NullPointerException e) {
            System.out.println("npe");
        }

        System.out.println(m.getOrDefault("z", null));

    }

}
"#,
        expected_output: "{a=null, null=1} 1truetrue\nnull 5 5\n[null, 1, null, 3] true0true[1, null, 3]\ntrue [null]true\nnpe\nnull\n",
    },
    PositiveCase {
        name: "issue88_qualified_this",
        source: r#"
import java.util.function.*;

class Outer {
    int v = 3;

    class In {
        int v = 4;
        class Deep {
            int v = 5;
            String s() {
                return v + "" + In.this.v + Outer.this.v + Deep.this.v;
            }
        }
    }

    void run() {

        System.out.println(new In().new Deep().s());

        Runnable r = new Runnable() {
            int v = 9;
            public void run() {
                Outer.this.v++;
                System.out.println(v + " " + Outer.this.v + " " + Outer.this.me());
            }
        };

        r.run();

        Supplier<Integer> s = () -> Outer.this.v;

        System.out.println(s.get());

        class L {
            int g() {
                return Outer.this.v * 2;
            }
        }

        System.out.println(new L().g());

        System.out.println(Outer.this == this);

    }

    String me() {
        return "me" + v;
    }
}

class Main {

    public static void main(String[] args) {

        new Outer().run();

    }

}
"#,
        expected_output: "5435\n9 4 me4\n4\n8\ntrue\n",
    },
    PositiveCase {
        name: "issue88_stack_queue_and_tree_map",
        source: r#"
import java.util.*;

class Main {

    public static void main(String[] args) {

        Stack<String> s = new Stack<>();
        System.out.println(s.empty() + " " + s.search("a"));
        s.push("a");
        s.push("b");
        s.push("a");

        System.out.println(s.search("a") + " " + s.search("b") + " " + s.empty());

        TreeMap<String, Integer> m = new TreeMap<>(Map.of("b", 1, "d", 2));

        System.out.println(m.floorEntry("c") + " " + m.ceilingEntry("c") + " " + m.higherEntry("d") + " " + m.lowerEntry("d").getKey() + m.navigableKeySet());

        try {
            m.floorEntry("c").setValue(1);
        } catch (UnsupportedOperationException e) {
            System.out.println("uoe");
        }

        Queue<Integer> q = new LinkedList<>();
        q.offer(1);
        System.out.println(q.element() + q.remove());
        try {
            q.remove();
        } catch (NoSuchElementException e) {
            System.out.println("empty");
        }

    }

}
"#,
        expected_output: "true -1\n1 2 false\nb=1 d=2 null b[b, d]\nuoe\n2\nempty\n",
    },
    PositiveCase {
        name: "issue88_super_field",
        source: r#"
class A {
    int x = 1;
    protected String name = "a";
    int[] data = {1, 2};
}

class B extends A {
    int x = 2;
    int up() {
        return super.x;
    }
}

class C extends B {
    int x = 3;

    C() {
        super.x = 20;
        super.name = "c";
    }

    void show() {
        super.x += 5;
        super.data[0]++;
        System.out.println(super.x + " " + up() + " " + super.name.length() + " " + super.data[0]);
        Runnable r = () -> System.out.println(super.x);
        r.run();
    }
}

class Main {

    public static void main(String[] args) {

        C c = new C();
        c.show();
        System.out.println(c.x + " " + ((B) c).x + " " + ((A) c).x);

    }

}
"#,
        expected_output: "25 1 1 2\n25\n3 25 1\n",
    },
    PositiveCase {
        name: "issue88_varargs_type_inference",
        source: r#"
class Main {
    static <T> T f(T... t) {
        return t[0];
    }
    static <T> T g(T t) {
        return t;
    }

    public static void main(String[] a) {
        System.out.println(1 + f("p", "q"));
        System.out.println(1 + g("p"));
        String s = f("z");
        System.out.println(f("p","q") + 1);
        System.out.println(f(3, 4) + 1);
    }
}
"#,
        expected_output: "1p\n1p\np1\n4\n",
    },
    PositiveCase {
        name: "issue89_array_and_collection_utilities",
        source: r#"
import java.util.*;

class Main {

    public static void main(String[] args) {

        List<Integer> l = new ArrayList<>(List.of(1, 2, 3, 4, 5));
        Collections.rotate(l, 2);
        System.out.println(l);
        Collections.rotate(l, -7);
        System.out.println(l);
        Collections.rotate(new ArrayList<>(), 1);

        int[] a = {1, 2, 3}, b = {1, 2};
        System.out.println(Arrays.compare(a, b) + " " + Arrays.mismatch(a, b) + " " + Arrays.mismatch(a, a.clone()) + " " + Arrays.hashCode(a) + " " + (Arrays.hashCode(a) == List.of(1, 2, 3).hashCode()));

        System.out.println(Arrays.compare(new String[]{"a", "x"}, new String[]{"a", "c"}) + " " + Arrays.compare(new char[]{'a'}, new char[]{'d'}) + " " + Arrays.compare(new boolean[]{true}, new boolean[]{false}) + " " + Arrays.compare(new double[]{1.5}, new double[]{2.5}));

        System.out.println(Integer.reverse(6) + " " + Integer.highestOneBit(0) + Integer.highestOneBit(-1) + " " + Integer.lowestOneBit(24) + " " + Integer.rotateLeft(1, 33) + " " + Integer.reverseBytes(1) + " " + Long.highestOneBit(1000L) + " " + Long.rotateRight(1L, 1));

        List<String> sy = Collections.synchronizedList(new ArrayList<>());
        sy.add("q");
        System.out.println(sy.get(0).length());

        Map<String, Integer> sm = Collections.synchronizedMap(new TreeMap<>());
        sm.put("k", 1);
        System.out.println(sm.get("k") + 1);

    }

}
"#,
        expected_output: "[4, 5, 1, 2, 3]\n[1, 2, 3, 4, 5]\n1 2 -1 30817 true\n21 -3 1 -1\n1610612736 0-2147483648 8 2 16777216 512 -9223372036854775808\n1\n2\n",
    },
    PositiveCase {
        name: "issue89_collectors",
        source: r#"
import java.util.*;

import java.util.stream.*;

class Main {

    public static void main(String[] args) {

        List<String> w = List.of("b", "aa", "cc", "a");

        TreeSet<String> rs = w.stream().collect(Collectors.toCollection(() -> new TreeSet<String>(Comparator.reverseOrder())));
        System.out.println(rs);

        LinkedHashSet<String> lh = w.stream().collect(Collectors.toCollection(LinkedHashSet::new));
        System.out.println(lh);

        Deque<String> dq = w.stream().collect(Collectors.toCollection(ArrayDeque::new));
        System.out.println(dq.peekLast());

        Map<Integer, String> tm = w.stream().collect(Collectors.toMap(String::length, s -> s, (x, y) -> x + "|" + y, TreeMap::new));
        System.out.println(tm);

        Map<Integer, TreeSet<String>> gm = w.stream().collect(Collectors.groupingBy(String::length, TreeMap::new, Collectors.toCollection(TreeSet::new)));
        System.out.println(gm + gm.get(1).first());

        System.out.println(w.stream().collect(Collectors.partitioningBy(s -> s.length() > 1, Collectors.joining("+", "<", ">"))));

        System.out.println(w.stream().collect(Collectors.groupingBy(String::length, Collectors.summingInt(String::length))));

        Map<Integer, Optional<String>> mx = w.stream().collect(Collectors.groupingBy(String::length, Collectors.maxBy(Comparator.<String>naturalOrder())));
        System.out.println(mx.get(2).get());

        IntSummaryStatistics st = w.stream().collect(Collectors.summarizingInt(String::length));
        System.out.println(st.getSum() + " " + st.getAverage() + " " + st.getCount());

        DoubleSummaryStatistics ds = w.stream().collect(Collectors.summarizingDouble(s -> s.length() * 1.5));
        System.out.println(ds.getMax() + " " + ds + DoubleStream.of(1, 2.5).summaryStatistics().getAverage());

        int n = w.stream().collect(Collectors.collectingAndThen(Collectors.toSet(), Set::size));
        System.out.println(n + 1);

        String j = w.stream().collect(Collectors.collectingAndThen(Collectors.joining(), s -> s.toUpperCase()));
        System.out.println(j);

        System.out.println(w.stream().collect(Collectors.reducing(0, String::length, Integer::sum)));

        System.out.println(w.stream().map(String::length).collect(Collectors.reducing(Integer::max)).get());

        double avg = Stream.of(1, 2, 6).collect(Collectors.teeing(Collectors.summingInt(x -> x), Collectors.counting(), (s, c) -> (double) s / c));
        System.out.println(avg);

        long sl = w.stream().collect(Collectors.summingLong(String::length));
        System.out.println(sl + " " + w.stream().collect(Collectors.averagingLong(String::length)));

        List<String> un = w.stream().collect(Collectors.collectingAndThen(Collectors.toList(), Collections::unmodifiableList));

        try {
            un.add("z");
        } catch (UnsupportedOperationException e) {
            System.out.println("uoe");
        }

    }

}
"#,
        expected_output: "[cc, b, aa, a]\n[b, aa, cc, a]\na\n{1=b|a, 2=aa|cc}\n{1=[a, b], 2=[aa, cc]}a\n{false=<b+a>, true=<aa+cc>}\n{1=2, 2=4}\ncc\n6 1.5 4\n3.0 DoubleSummaryStatistics{count=4, sum=9.000000, min=1.500000, average=2.250000, max=3.000000}1.75\n5\nBAACCA\n6\n2\n3.0\n6 1.5\nuoe\n",
    },
    PositiveCase {
        name: "issue89_short_and_byte",
        source: r#"
import java.util.*;

import java.util.stream.*;

class Main {

    public static void main(String[] args) {

        System.out.println(Short.MAX_VALUE + Short.MIN_VALUE + " " + Byte.MAX_VALUE + Byte.MIN_VALUE + " " + (int) Character.MIN_VALUE);

        short s = Short.parseShort("-12");
        byte b = Byte.parseByte("7");
        System.out.println(s + b);

        for (String t : new String[]{"300", "x", "", "-129"}) {
            try {
                System.out.println(Byte.parseByte(t));
            } catch (NumberFormatException e) {
                System.out.println(e.getMessage());
            }
        }

        try {
            Short.parseShort("40000");
        } catch (NumberFormatException e) {
            System.out.println(e.getMessage());
        }

        System.out.println(Short.compare((short) 5, (short) 2) + " " + Byte.compare((byte) 1, (byte) 3) + Byte.toString((byte) 4) + Byte.toUnsignedInt((byte) -1) + Short.valueOf("9"));

        System.out.println(Character.forDigit(15, 16) + "" + Character.forDigit(9, 10) + Character.digit('7', 10) + Character.digit('G', 16) + Character.digit('F', 16));

        byte lo = Byte.MIN_VALUE;
        lo--;
        System.out.println(lo);

        System.out.println(Stream.of("1", "2").map(Short::parseShort).toList());

    }

}
"#,
        expected_output: "-1 127-128 0\n-5\nValue out of range. Value:\"300\" Radix:10\nFor input string: \"x\"\nFor input string: \"\"\nValue out of range. Value:\"-129\" Radix:10\nValue out of range. Value:\"40000\" Radix:10\n3 -242559\nf97-115\n127\n[1, 2]\n",
    },
    PositiveCase {
        name: "issue89_stream_iterate_and_flat_map",
        source: r#"
import java.util.*;

import java.util.stream.*;

class Main {

    public static void main(String[] args) {

        System.out.println(IntStream.iterate(10, x -> x > 0, x -> x - 3).sum() + " " + IntStream.iterate(1, x -> x + 1).limit(3).boxed().toList());

        System.out.println(LongStream.iterate(1L, x -> x * 10).limit(4).sum() + " " + DoubleStream.iterate(1, x -> x < 5, x -> x * 2).sum());

        Stream.iterate("a", s -> s.length() < 4, s -> {
            System.out.print("n");
            return s + "b";
        }).peek(s -> System.out.print("p")).forEach(System.out::println);

        System.out.println(Stream.of("ab", "c").flatMapToInt(String::chars).mapToObj(c -> "" + (char) c).collect(Collectors.joining("-")));

        System.out.println(Stream.of(1, 2).flatMapToInt(x -> IntStream.range(0, x)).max().getAsInt() + Stream.of(1).flatMapToDouble(x -> DoubleStream.of(x, 0.5)).sum());

        System.out.println(IntStream.iterate(0, i -> i < 2000, i -> i + 1).count());

    }

}
"#,
        expected_output: "22 [1, 2, 3]\n1111 7.0\npa\nnpab\nnpabb\nna-b-c\n2.5\n2000\n",
    },
    PositiveCase {
        name: "issue89_string_search",
        source: r#"
class Main {

    public static void main(String[] args) {

        String s = "banana";

        System.out.println(s.indexOf("a", 2) + " " + s.indexOf('n', 3) + " " + s.indexOf("a", 10) + " " + s.indexOf("", 10) + " " + s.indexOf("b", -5) + " " + s.indexOf("z", 1));

        System.out.println(s.startsWith("nan", 2) + " " + s.startsWith("b", 1) + " " + s.startsWith("", 6) + " " + s.startsWith("a", -1) + " " + s.startsWith("a", 9));

        System.out.println(s.regionMatches(1, "xana", 1, 3) + " " + s.regionMatches(true, 0, "BAN", 0, 3) + " " + s.regionMatches(false, 0, "BAN", 0, 3) + " " + s.regionMatches(4, "na", 0, 5));

        int count = 0;
        for (int i = s.indexOf("an"); i >= 0; i = s.indexOf("an", i + 1)) count++;
        System.out.println(count);

        StringBuilder b = new StringBuilder();
        System.out.println(b.isEmpty());
        b.append("b");
        System.out.println(b.isEmpty() + " " + b.compareTo(new StringBuilder("a")));

    }

}
"#,
        expected_output: "3 4 -1 6 0 -1\ntrue false true false false\ntrue true false false\n2\ntrue\nfalse 1\n",
    },
    PositiveCase {
        name: "issue89_to_array",
        source: r#"
import java.util.*;

import java.util.stream.*;

record P(int v) {}

class Main {

    public static void main(String[] args) {

        List<Integer> l = new ArrayList<>(List.of(3, 1, 2));

        Integer[] a = l.toArray(new Integer[0]);
        Arrays.sort(a, Collections.reverseOrder());
        System.out.println(Arrays.toString(a) + l);

        Object[] o = l.toArray();
        System.out.println(o.length + " " + o[0]);

        String[] filled = {"x", "y", "z", "w"};
        String[] same = List.of("p", "q").toArray(filled);

        System.out.println((same == filled) + Arrays.toString(filled));

        String[] g = new TreeSet<>(Set.of("b", "a")).toArray(String[]::new);
        System.out.println(g[0] + g.length);

        int[][] ps = new ArrayList<>(List.of(new int[]{1, 2}, new int[]{3})).toArray(new int[0][]);
        System.out.println(ps[1][0] + ps[0].length);

        int[][] qs = Stream.of(new int[]{4}, new int[]{5, 6}).toArray(int[][]::new);
        System.out.println(qs[1][1]);

        Object[] os = Stream.of("k", "m").toArray();
        System.out.println(os.length);

        Collection<String> c = new LinkedList<>(List.of("n"));
        System.out.println(c.toArray(new String[0])[0].length());

        String[] mapped = Stream.of(1, 2).map(x -> "v" + x).toArray(n -> new String[n]);
        System.out.println(mapped[1]);

        Deque<Integer> d = new ArrayDeque<>(List.of(8, 9));
        System.out.println(d.toArray(new Integer[0])[1] + new PriorityQueue<>(List.of(5)).toArray().length);

        P[] ps2 = List.of(new P(1), new P(2)).toArray(new P[0]);
        System.out.println(ps2[1].v());

    }

}
"#,
        expected_output: "[3, 2, 1][3, 1, 2]\n3 3\ntrue[p, q, null, w]\na2\n5\n6\n2\n1\nv2\n10\n2\n",
    },
    PositiveCase {
        name: "issue89_vector_and_hashtable",
        source: r#"
import java.util.*;

class Main {

    public static void main(String[] args) {

        Vector<String> v = new Vector<>();
        v.add("a");
        v.addElement("b");
        System.out.println(v.elementAt(1) + v.firstElement() + v.lastElement() + v.size());
        for (String s : v) System.out.print(s);
        System.out.println(v);

        Hashtable<String, Integer> h = new Hashtable<>();
        for (int i = 0; i < 30; i++) h.put("key" + i, i);
        System.out.println(h);
        h.remove("key3");
        System.out.println(h.size() + " " + h.containsKey("key3") + h.keySet().iterator().next());

        Hashtable<Integer, String> n = new Hashtable<>();
        for (int i : new int[]{5, 16, 27, 1, -4}) n.put(i, "x" + i);
        System.out.println(n);

    }

}
"#,
        expected_output: "bab2\nab[a, b]\n{key19=19, key18=18, key17=17, key16=16, key15=15, key14=14, key13=13, key12=12, key11=11, key10=10, key9=9, key29=29, key8=8, key28=28, key7=7, key27=27, key6=6, key26=26, key5=5, key25=25, key4=4, key24=24, key3=3, key23=23, key2=2, key22=22, key1=1, key21=21, key0=0, key20=20}\n29 falsekey19\n{-4=x-4, 27=x27, 16=x16, 5=x5, 1=x1}\n",
    },
    PositiveCase {
        name: "issue115_format_flags_and_dates",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        System.out.println(String.format("%(d|%(d|%(,d|%(.2f|%(8d|%-(8d|",-5,5,-1234567,-2.5,-3,-4));
        java.time.LocalDate d=java.time.LocalDate.of(2024,3,5);
        System.out.println(String.format("%tY-%tm-%td %1$tF %1$tD %1$tj %1$te %1$ty",d,d,d));
        java.time.LocalDateTime t=java.time.LocalDateTime.of(2024,1,2,3,4,5);
        System.out.println(String.format("%tH:%<tM",t));
        System.out.printf("%tT %tR%n",t,java.time.LocalTime.of(13,5));
        try{
            System.out.printf("%tY%n","a");
        }catch(IllegalArgumentException e){
            System.out.println(e.getMessage());
        }

    }

}
"#,
        expected_output: "(5)|5|(1,234,567)|(2.50)|     (3)|(4)     |\n2024-03-05 2024-03-05 03/05/24 065 5 24\n03:04\n03:04:05 13:05\nY != java.lang.String\n",
    },
    PositiveCase {
        name: "issue115_octal_literals",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        System.out.println(017+" "+0+" "+00+" "+0_17+" "+0755+" "+0L+" "+017L+" "+037777777777+" "+0.5+" "+00.5+" "+09.5+" "+0x1F+" "+01f+" "+08e1+" "+(-010));
        int[] a={0,01,010};
        System.out.println(a[2]);
        System.out.println(0777777777777777777777L);

    }

}
"#,
        expected_output: "15 0 0 15 493 0 15 -1 0.5 0.5 9.5 31 1.0 80.0 -8\n8\n9223372036854775807\n",
    },
    PositiveCase {
        name: "issue115_overload_with_boxing",
        source: r#"
import java.util.*;

import java.io.*;

class D{
    D(){}
    D(int i){
        System.out.println("ci");
    }
    D(Object i){
        System.out.println("co");
    }
    void p(int i){
        System.out.println("pi");
    }
    void p(Object i){
        System.out.println("po");
    }
}

class Main {

    static void f(long o){
        System.out.println("l");
    }
    static void f(Integer s){
        System.out.println("I");
    }
    static void g(Object s){
        System.out.println("o");
    }
    static void g(int s){
        System.out.println("i");
    }
    static void h(double d){
        System.out.println("d");
    }
    static void h(long d){
        System.out.println("L");
    }
    static int len(String s){
        return s.length();
    }
    static Integer box(int i){
        return i;
    }
    static void v(int... o){
        System.out.println("v");
    }
    static void v(Object a,Object b){
        System.out.println("oo");
    }
    static void w(int... o){
        System.out.println("wv");
    }
    static void w(double a){
        System.out.println("wd");
    }
    static void q(long a){
        System.out.println("ql");
    }
    static void q(Object a){
        System.out.println("qo");
    }

    public static void main(String[] args) throws Exception {

        f(1);
        Integer z=3;
        g(z);
        g(3);
        List<Integer> l=List.of(1);
        g(l.get(0));
        g(l.get(0)+1);
        for(Integer i:l) g(i);
        for(int i:l) g(i);
        Map<String,Integer> m=Map.of("a",1);
        g(m.get("a"));
        int[] a={1};
        g(a[0]);
        g(len("ab"));
        g(box(1));
        g("a".length());
        f('a');
        h(1);
        h(1L);
        h('c');
        h(2.5f);
        Object o=1;
        g(o);
        g(true?1:2);
        v(1,2);
        v(1);
        w(1);
        D d=new D();
        d.p(z);
        d.p(1);
        new D(z);
        new D(1);
        Long L=5L;
        q(L);
        q(5L);

    }

}
"#,
        expected_output: "l\no\ni\no\ni\no\ni\no\ni\ni\no\ni\nl\nL\nL\nL\nd\no\ni\noo\nv\nwd\npo\npi\nco\nci\nqo\nql\n",
    },
    PositiveCase {
        name: "issue115_overload_with_null",
        source: r#"
import java.io.*;

class A{}
class B extends A{}
class C{
    String s;
    C(Object o){
        s="o";
    }
    C(String t){
        s="s";
    }
    void m(A a){
        System.out.println("A");
    }
    void m(B a){
        System.out.println("B");
    }
}

class Main {

    static void f(Object o){
        System.out.println("o");
    }
    static void f(String s){
        System.out.println("s");
    }
    static void g(Object o){
        System.out.println("o");
    }
    static void g(int[] s){
        System.out.println("a");
    }
    static void h(A o){
        System.out.println("A");
    }
    static void h(B s){
        System.out.println("B");
    }
    static void k(Object o,int i){
        System.out.println("o");
    }
    static void k(String o,int i){
        System.out.println("s");
    }

    public static void main(String[] args) throws Exception {

        f(null);
        g(null);
        h(null);
        System.out.println(new C(null).s);
        new C("x").m(null);
        k(null,1);

    }

}
"#,
        expected_output: "s\na\nB\ns\nB\ns\n",
    },
    PositiveCase {
        name: "issue115_reverse_order_of_comparator",
        source: r#"
import java.util.*;

import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        List<String> l=new ArrayList<>(List.of("a","bbb","cc"));
        l.sort(Collections.reverseOrder(Comparator.comparing(String::length)));
        System.out.println(l);
        Collections.sort(l,Collections.reverseOrder());
        System.out.println(l);
        Comparator<String> c=Comparator.naturalOrder();
        l.sort(Collections.reverseOrder(c));
        System.out.println(l);
        Map<String,Integer> m=new TreeMap<>(Collections.reverseOrder(c));
        m.put("a",1);
        m.put("b",2);
        System.out.println(m);
        l.sort(Collections.reverseOrder((x,y)->x.length()-y.length()));
        System.out.println(l);

    }

}
"#,
        expected_output: "[bbb, cc, a]\n[cc, bbb, a]\n[cc, bbb, a]\n{b=2, a=1}\n[bbb, cc, a]\n",
    },
    PositiveCase {
        name: "issue115_stream_shared_by_variables",
        source: r#"
import java.util.*;

import java.util.stream.*;

import java.io.*;

class Main {

    static int sum(IntStream s){
        return s.map(x->x*2).sum();
    }
    static Stream<Integer> mk(){
        Stream<Integer> s=Stream.of(1);
        Stream<Integer> t=s;
        return t;
    }

    public static void main(String[] args) throws Exception {

        Stream<Integer> s=Stream.of(1,2,3);
        Stream<Integer> t=s;
        System.out.println(s.count());
        try{
            t.count();
        }catch(IllegalStateException e){
            System.out.println(e.getMessage());
        }
        IntStream a=IntStream.range(0,3);
        System.out.println(sum(a));
        try{
            a.sum();
        }catch(IllegalStateException e){
            System.out.println("2");
        }
        Stream<String> x=Stream.of("a");
        x=x.map(q->q+"b");
        Stream<String> y=x;
        y=y.filter(q->true);
        System.out.println(y.toList());
        try{
            x.toList();
        }catch(IllegalStateException e){
            System.out.println("3");
        }
        Stream<Integer> c=Stream.of(1),d=Stream.of(2);
        Stream<Integer> f=d;
        System.out.println(Stream.concat(c,f).toList());
        try{
            d.count();
        }catch(IllegalStateException e){
            System.out.println("4");
        }
        System.out.println(mk().map(q->q+1).toList());
        Stream<Integer> g=Stream.iterate(1,q->q+1);
        Stream<Integer> h=g;
        System.out.println(h.limit(2).toList());

    }

}
"#,
        expected_output: "3\nstream has already been operated upon or closed\n6\n2\n[ab]\n3\n[1, 2]\n4\n[2]\n[1, 2]\n",
    },
    PositiveCase {
        name: "issue115_summary_statistics_and_double_to_string",
        source: r#"
import java.util.*;

import java.util.stream.*;

import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        System.out.println(Double.toString(2)+Double.toString(1.5f)+Float.toString(3)+Double.toString('a')+Double.valueOf(2));
        System.out.println(LongStream.of(1L,5000000000L).summaryStatistics());
        LongSummaryStatistics s=new LongSummaryStatistics();
        s.accept(3);
        s.accept(4L);
        System.out.println(s.getAverage()+" "+s.getMax()+" "+s.getSum()+s.getCount());
        LongSummaryStatistics t=Stream.of("a","bb").collect(Collectors.summarizingLong(String::length));
        t.combine(s);
        System.out.println(t);
        IntSummaryStatistics i=IntStream.of(Integer.MAX_VALUE,Integer.MAX_VALUE).summaryStatistics();
        long sum=i.getSum();
        System.out.println(sum+" "+i.getMin()+" "+i.getCount()+i);
        System.out.println(new LongSummaryStatistics().getMin());

    }

}
"#,
        expected_output: "2.01.53.097.02.0\nLongSummaryStatistics{count=2, sum=5000000001, min=1, average=2500000000.500000, max=5000000000}\n3.5 4 72\nLongSummaryStatistics{count=4, sum=10, min=1, average=2.500000, max=4}\n4294967294 2147483647 2IntSummaryStatistics{count=2, sum=4294967294, min=2147483647, average=2147483647.000000, max=2147483647}\n9223372036854775807\n",
    },
    PositiveCase {
        name: "issue115_to_string_of_object_cast",
        source: r#"
import java.util.*;

import java.io.*;

class Z{}
class Y{
    public String toString(){
        return "y";
    }
    String g(){
        return ((Object)this).toString();
    }
}

class Main {

    public static void main(String[] args) throws Exception {

        Object o=new Y();
        System.out.println(((Object)new Y()).toString()+o.toString()+(Object)new Y()+new Y().g());
        Object e=new IllegalStateException("m");
        System.out.println(e.toString());
        Object l=List.of(new Y());
        System.out.println(l.toString());
        Object n=3;
        System.out.println(n.toString());
        Object z=new Z();
        System.out.println(z.toString().startsWith("Z@"));

    }

}
"#,
        expected_output: "yyyy\njava.lang.IllegalStateException: m\n[y]\n3\ntrue\n",
    },
    PositiveCase {
        name: "issue117_lambda_catch",
        source: r#"
import java.util.*;

import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        try {
            Runnable r=()->{
                try {
                    Integer.parseInt("z");
                } catch(NumberFormatException e){
                    System.out.println("in");
                }
            };
            r.run();
        } catch(RuntimeException e){
        }
        for(String s:List.of("a","b")){
            System.out.print(s);
        }
        List.of("c").forEach(s->System.out.println(s));
        List<String> l=List.of("q");
        l.stream().map(a->a+a).map(a->a+"!").forEach(a->System.out.println(a));

    }

}
"#,
        expected_output: "in\nabc\nqq!\n",
    },
    PositiveCase {
        name: "issue117_lambda_names",
        source: r#"
import java.util.function.*;

import java.io.*;

class L{
    int v=3;
    void go(){
        Function<Integer,Integer> f=v->v+this.v;
        System.out.println(f.apply(1));
    }
}

class Main {

    public static void main(String[] args) throws Exception {

        {
            int x=1;
            System.out.println(x);
        }
        Function<Integer,Integer> f=x->x+1;
        Function<Integer,Integer> g=x->x*2;
        System.out.println(f.apply(1)+g.apply(2));
        Runnable r=()->{
            int y=f.apply(3);
            for(int i=0;i<1;i++) System.out.println(y);
        };
        r.run();
        int y=5;
        for(int i=0;i<1;i++) System.out.println(y);
        new L().go();
        Object o="s";
        if(!(o instanceof String t)) {
            Function<String,String> h=t->t;
            return;
        }
        Runnable q=()->System.out.println(t);
        q.run();
        Runnable an=new Runnable(){
            public void run(){
                int y=9;
                System.out.println(y);
            }
        };
        an.run();

    }

}
"#,
        expected_output: "1\n6\n4\n5\n4\ns\n9\n",
    },
    PositiveCase {
        name: "issue117_object_ok",
        source: r#"
import java.util.*;

import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        Object o="abc";
        System.out.println(((String)o).length()+o.toString()+o.equals("abc")+o.hashCode()+o.getClass().getName());
        if(o instanceof String s && s.length()==3) System.out.println("ok");
        List<Object> l=new ArrayList<>();
        l.add(1);
        for(Object e:l) System.out.println(e);
        var m=new HashMap<String,List<Integer>>();
        m.computeIfAbsent("a",k->new ArrayList<>()).add(1);
        m.forEach((k,v)->System.out.println(k+v.size()));
        switch(o){
            case String t -> System.out.println(t.length());
            default -> {}
        }

    }

}
"#,
        expected_output: "3abctrue96354java.lang.String\nok\n1\na1\n3\n",
    },
    PositiveCase {
        name: "issue117_overload_box",
        source: r#"
import java.util.*;

import java.io.*;

class A{
    static void f(int a){
        System.out.println("int");
    }
    static void f(Integer a){
        System.out.println("Integer");
    }
}

class Main {

    public static void main(String[] args) throws Exception {

        Integer b=2;
        A.f(1);
        A.f(b);
        Comparator<String> k=(Comparator<String>)(x,y)->y.compareTo(x);
        System.out.println(k.compare("a","b"));

    }

}
"#,
        expected_output: "int\nInteger\n1\n",
    },
    PositiveCase {
        name: "issue117_overloads",
        source: r#"
import java.io.*;

class A{
    A(){}
    A(int x){}
    A(String s){
        System.out.println("c"+s);
    }
    void f(int a){
        System.out.println("i");
    }
    void f(double a){
        System.out.println("d");
    }
    void f(String a){
        System.out.println("s");
    }
    void f(int[] a){
        System.out.println("a");
    }
    void f(int a,int b){
        System.out.println("ii");
    }
    void f(Object o){
        System.out.println("o");
    }
}
class B<T>{
    void g(T t){}
    void g(String s){}
}
record P(int x){
    int y(){
        return 1;
    }
    public int x(){
        return x+1;
    }
    P{
    }
}

class Main {

    public static void main(String[] args) throws Exception {

        A a=new A();
        a.f(1);
        a.f(1.0);
        a.f("s");
        a.f(new int[]{1});
        a.f(1,2);
        a.f((Object)"o");
        new A("x");

    }

}
"#,
        expected_output: "i\nd\ns\na\nii\no\ncx\n",
    },
    PositiveCase {
        name: "issue117_reach",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        if(false){
            System.out.println(1);
        }
        boolean b=false;
        while(b){
            System.out.println(2);
        }
        do {
            System.out.println(3);
        } while(false);
        for(;b;){
        }
        for(int i=0;i<1;i++){
            if(true) continue;
        }

    }

}
"#,
        expected_output: "3\n",
    },
    PositiveCase {
        name: "issue117_switch_ok",
        source: r#"
import java.io.*;

interface I{
    int X=1;
    public static final int Y=2;
    private int z(){
        return 1;
    }
}
class G<T>{
    static int n=4;
    static <T> T id(T t){
        return t;
    }
    T v;
}

class Main {

    public static void main(String[] args) throws Exception {

        char k='a';
        switch(k){
            case 'a': System.out.println("a");
            break;
            default: }
        byte y=1;
        switch(y){
            case 1 -> System.out.println("b");
            default -> {}
        }
        String s=switch(3){
            case 3 -> "t";
            default -> "u";
        };
        System.out.println(s+I.X+G.n);

    }

}
"#,
        expected_output: "a\nb\nt14\n",
    },
    PositiveCase {
        name: "issue117_void_lambda",
        source: r#"
import java.util.*;

import java.util.function.*;

import java.io.*;

interface V{
    void go();
}

class Main {

    static void ex(Runnable r){
        r.run();
    }
    static void ex(Supplier<Integer> s){
        System.out.println("sup"+s.get());
    }

    public static void main(String[] args) throws Exception {

        int[] c={0};
        Runnable r=()->c[0]++;
        r.run();
        r=()->c[0]+=2;
        r.run();
        r=()->new ArrayList<Integer>();
        r.run();
        r=()->Integer.parseInt("1");
        r.run();
        List<Integer> l=new ArrayList<>();
        Consumer<Integer> a=l::add;
        a.accept(1);
        Consumer<Integer> b=x->l.add(x);
        b.accept(2);
        ex(()->5);
        ex(()->{
            System.out.println("run");
        });
        System.out.println(c[0]+""+l);
        Object f=(Runnable)()->System.out.println("k");
        ((Runnable)f).run();
        V v=()->l.size();
        v.go();
        Supplier<Integer> s=()->1;
        System.out.println(s.get());

    }

}
"#,
        expected_output: "sup5\nrun\n3[1, 2]\nk\n1\n",
    },
    PositiveCase {
        name: "issue118_arrays",
        source: r#"
import java.util.*;

import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        int[] a={5,4,3,2,1};
        Arrays.sort(a,1,4);
        System.out.println(Arrays.toString(a));
        Integer[] b={1,2,3,4};
        Arrays.sort(b,0,3,Comparator.reverseOrder());
        System.out.println(Arrays.toString(b));
        Arrays.sort(b,1,4,(x,y)->x-y);
        System.out.println(Arrays.toString(b));
        System.out.println(Arrays.stream(a,1,3).sum());
        System.out.println(Arrays.deepEquals(new int[][]{{1},{2}},new int[][]{{1},{2}})+" "+Arrays.deepEquals(new String[][]{{"a"}},new String[][]{{"b"}}));
        int[] c={1,2,3};
        Arrays.parallelPrefix(c,(x,y)->x+y);
        System.out.println(Arrays.toString(c));
        try {
            Arrays.sort(a,2,9);
        } catch(ArrayIndexOutOfBoundsException e){
            System.out.println(e.getMessage());
        }
        try {
            Arrays.sort(a,3,1);
        } catch(IllegalArgumentException e){
            System.out.println(e.getMessage());
        }

    }

}
"#,
        expected_output: "[5, 2, 3, 4, 1]\n[3, 2, 1, 4]\n[3, 1, 2, 4]\n5\ntrue false\n[1, 3, 6]\nArray index out of range: 9\nfromIndex(3) > toIndex(1)\n",
    },
    PositiveCase {
        name: "issue118_atomic",
        source: r#"
import java.util.*;

import java.util.stream.*;

import java.io.*;

import java.util.concurrent.*;
import java.util.concurrent.atomic.*;

class Main {

    public static void main(String[] args) throws Exception {

        AtomicInteger n=new AtomicInteger();
        IntStream.range(0,5).forEach(i->n.incrementAndGet());
        n.addAndGet(3);
        System.out.println(n+" "+n.get()+n.getAndIncrement()+n.updateAndGet(x->x*2)+n.compareAndSet(18,1)+n.accumulateAndGet(5,(a,b)->a*b));
        AtomicLong l=new AtomicLong(5L);
        l.incrementAndGet();
        System.out.println(l.get());
        AtomicBoolean b=new AtomicBoolean(true);
        Runnable r=()->b.set(false);
        r.run();
        System.out.println(b);
        Map<String,Integer> m=new ConcurrentHashMap<>();
        m.merge("a",1,Integer::sum);
        m.merge("a",1,Integer::sum);
        ConcurrentHashMap<String,Integer> k=new ConcurrentHashMap<>(m);
        k.putIfAbsent("b",3);
        System.out.println(k);

    }

}
"#,
        expected_output: "8 8818true5\n6\nfalse\n{a=2, b=3}\n",
    },
    PositiveCase {
        name: "issue118_classes",
        source: r#"
import java.io.*;

enum C{
    A, B{
        void f(){}
    };
    void f(){}
}
class T{}
class S extends T{}
class X extends IllegalStateException{}

class Main {

    public static void main(String[] args) throws Exception {

        System.out.println(C.A.getDeclaringClass()+" "+C.B.getDeclaringClass().getSimpleName());
        System.out.println(new S().getClass().getSuperclass().getName()+" "+new T().getClass().getSuperclass().getSimpleName()+" "+new Object().getClass().getSuperclass()+" "+new X().getClass().getSuperclass().getName()+" "+C.A.getClass().getSuperclass().getName());

    }

}
"#,
        expected_output: "class C C\nT Object null java.lang.IllegalStateException java.lang.Enum\n",
    },
    PositiveCase {
        name: "issue118_null_exception",
        source: r#"
import java.io.*;

class Main {

    static String g(Exception e){
        return e==null?"none":e.getMessage();
    }

    public static void main(String[] args) throws Exception {

        Exception last=null;
        for(int i=0;i<3;i++){
            try {
                if(i==1) throw new IOException("x"+i);
            } catch(IOException e){
                last=e;
            }
        }
        if(last!=null) System.out.println(last.getMessage());
        Throwable t=null;
        System.out.println(t==null);
        System.out.println(g(null));
        RuntimeException r=null;
        try {
            throw r;
        } catch(NullPointerException e){
            System.out.println("npe");
        }

    }

}
"#,
        expected_output: "x1\ntrue\nnone\nnpe\n",
    },
    PositiveCase {
        name: "issue118_nulls",
        source: r#"
import java.util.*;

import java.util.function.*;

import java.util.stream.*;

import java.io.*;

record P(String n,int a){}

class Main {

    public static void main(String[] args) throws Exception {

        List<String> l=new ArrayList<>(Arrays.asList("b",null,"a"));
        l.sort(Comparator.nullsFirst(Comparator.naturalOrder()));
        System.out.println(l);
        l.sort(Comparator.nullsLast(Comparator.reverseOrder()));
        System.out.println(l);
        List<P> p=new ArrayList<>(List.of(new P("x",2),new P(null,1)));
        p.sort(Comparator.comparing(P::n,Comparator.nullsFirst(Comparator.naturalOrder())));
        System.out.println(p);
        BinaryOperator<String> mx=BinaryOperator.maxBy(Comparator.naturalOrder());
        System.out.println(mx.apply("a","c")+BinaryOperator.minBy(Comparator.<Integer>naturalOrder()).apply(3,2));
        Predicate<String> eq=Predicate.isEqual("a");
        System.out.println(eq.test("a")+" "+eq.test(null));
        System.out.println(Stream.of("a","b").filter(Predicate.isEqual("b")).count());

    }

}
"#,
        expected_output: "[null, a, b]\n[b, a, null]\n[P[n=null, a=1], P[n=x, a=2]]\nc2\ntrue false\n1\n",
    },
    PositiveCase {
        name: "issue118_numbers",
        source: r##"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        System.out.println(Integer.decode("0x1F")+Integer.decode("-010")+Integer.decode("#a")+" "+Integer.compareUnsigned(-1,1)+Integer.divideUnsigned(-1,2)+" "+Integer.remainderUnsigned(-1,7)+" "+Long.divideUnsigned(-1L,10)+" "+Long.compareUnsigned(1,2));
        System.out.println(Math.ceilDiv(7,2)+" "+Math.ceilDiv(-7,2)+" "+Math.ceilMod(7,2)+" "+Math.ceilDiv(7L,2)+" "+Math.fma(2.0,3.0,1.0));
        try {
            Integer.decode("zz");
        } catch(NumberFormatException e){
            System.out.println(e.getMessage());
        }

    }

}
"##,
        expected_output: "33 12147483647 3 1844674407370955161 -1\n4 -3 -1 4 7.0\nFor input string: \"zz\"\n",
    },
    PositiveCase {
        name: "issue118_optional_or",
        source: r#"
import java.util.*;

import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        Optional<String> e=Optional.empty();
        System.out.println(e.or(()->Optional.of("d")).get()+Optional.of("a").or(()->Optional.of("z")).get());
        String r=e.or(()->Optional.of("q")).map(x->x+x).orElse("n");
        System.out.println(r);

    }

}
"#,
        expected_output: "da\nqq\n",
    },
    PositiveCase {
        name: "issue118_sleep",
        source: r#"
import java.io.*;

class Main {

    static void w() throws InterruptedException {
        Thread.sleep(1L);
    }

    public static void main(String[] args) throws Exception {

        long s=System.currentTimeMillis();
        try {
            Thread.sleep(30);
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
        }
        System.out.println(System.currentTimeMillis()-s>=30);
        w();
        System.out.println(Thread.currentThread().getName());

    }

}
"#,
        expected_output: "true\nmain\n",
    },
    PositiveCase {
        name: "issue118_streams",
        source: r#"
import java.util.*;

import java.util.stream.*;

import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        System.out.println(List.of(1,2,3).parallelStream().mapToInt(x->x).sum());
        System.out.println(IntStream.rangeClosed(1,5).parallel().sum()+" "+Stream.of("b","a").sequential().sorted().toList());
        Set<Integer> s=new TreeSet<>(List.of(2,1));
        System.out.println(s.parallelStream().map(x->x*2).collect(Collectors.toList()));

    }

}
"#,
        expected_output: "6\n15 [a, b]\n[2, 4]\n",
    },
    PositiveCase {
        name: "issue118_suppressed",
        source: r#"
import java.io.*;

class R implements AutoCloseable{
    String n;
    R(String n){
        this.n=n;
    }
    public void close() throws Exception {
        System.out.println("close "+n);
        throw new Exception("close-"+n);
    }
}
class Q implements AutoCloseable{
    public void close(){
        System.out.println("q");
    }
}

class Main {

    static int f(){
        for(int i=0;i<3;i++){
            try(Q q=new Q()){
                if(i==0) continue;
                return i;
            }
        }
        return -1;
    }

    public static void main(String[] args) throws Exception {

        try (R a=new R("a"); R b=new R("b")) {
            System.out.println("body");
            throw new IllegalStateException("main");
        } catch (Exception e) {
            System.out.println(e);
            for (Throwable s : e.getSuppressed()) System.out.println("  "+s.getMessage());
        }
        try (R a=new R("c")) {
            System.out.println("ok");
        } catch (Exception e) {
            System.out.println(e.getMessage()+e.getSuppressed().length);
        }
        R r=new R("d");
        try (r) {
            System.out.println("in");
        } catch (Exception e) {
            System.out.println(e.getMessage());
        }
        System.out.println(f());

    }

}
"#,
        expected_output: "body\nclose b\nclose a\njava.lang.IllegalStateException: main\n  close-b\n  close-a\nok\nclose c\nclose-c0\nin\nclose d\nclose-d\nq\nq\n1\n",
    },
    PositiveCase {
        name: "issue118_texts",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        String s="hello";
        System.out.println(s.subSequence(1,3)+" "+s.contentEquals(new StringBuilder("hello"))+String.copyValueOf(new char[]{'a','b'})+s.transform(x->x+"!")+s.transform(String::length));
        System.out.println("a\\tb\\101".translateEscapes());
        System.out.println(new StringBuilder("abc").chars().sum());
        int n=s.transform(x->x.length()+1);
        System.out.println(n);
        CharSequence cs=s.subSequence(0,2);
        System.out.println(cs);

    }

}
"#,
        expected_output: "el trueabhello!5\na\tbA\n294\n6\nhe\n",
    },
    PositiveCase {
        name: "issue118_throwable",
        source: r#"
import java.io.*;

class My extends RuntimeException{
    int v=7;
    My(String s){
        super(s);
    }
}

class Main {

    public static void main(String[] args) throws Exception {

        Exception e=new Exception("a");
        e.addSuppressed(new RuntimeException("b"));
        e.initCause(new Error("c"));
        System.out.println(e.getSuppressed()[0]+" "+e.getCause());
        My m=new My("m");
        m.addSuppressed(e);
        m.addSuppressed(new My("n"));
        System.out.println(m.getSuppressed().length+m.getSuppressed()[1].getMessage()+m.v+m.getMessage()+new My("z").getSuppressed().length);
        m.initCause(e);
        System.out.println(m.getCause()==e);
        try {
            m.initCause(null);
        } catch(IllegalStateException x){
            System.out.println("ise");
        }
        try {
            e.addSuppressed(e);
        } catch(IllegalArgumentException x){
            System.out.println(x.getMessage());
        }
        Exception p=new Exception("a"), q=new Exception("a");
        System.out.println(p.equals(q)+" "+p.equals(p));

    }

}
"#,
        expected_output: "java.lang.RuntimeException: b java.lang.Error: c\n2n7m0\ntrue\nise\nSelf-suppression not permitted\nfalse true\n",
    },
    PositiveCase {
        name: "issue118_try_nested",
        source: r#"
import java.io.*;

class R implements AutoCloseable{
    public void close(){
        System.out.println("close");
    }
}

class Main {

    static R mk(){
        throw new IllegalStateException("mk");
    }
    static void a() throws Exception {
        try(R r=new R()){
            try(R s=new R()){
                throw new Exception("in");
            }
        }
    }

    public static void main(String[] args) throws Exception {

        try {
            a();
        } catch(Exception e){
            System.out.println(e.getMessage()+e.getSuppressed().length);
        }
        try(R r=null){
            System.out.println("n");
        }
        try(R x=new R(); R y=mk()){
            System.out.println("no");
        } catch(IllegalStateException e){
            System.out.println(e.getMessage());
        } finally {
            System.out.println("f");
        }
        Runnable q=()->{
            try(R r=new R()){
                System.out.println("lam");
            }
        };
        q.run();

    }

}
"#,
        expected_output: "close\nclose\nin0\nn\nclose\nmk\nf\nlam\nclose\n",
    },
    PositiveCase {
        name: "issue118_writer",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        PrintWriter o=new PrintWriter(System.out);
        o.printf("%d-%s%n",1,"a");
        o.println("x");
        o.print(2.5);
        o.println();
        o.flush();
        PrintWriter q=new PrintWriter(System.out,true);
        q.println("auto");
        q.printf("%03d%n",7);
        StringWriter sw=new StringWriter();
        PrintWriter p=new PrintWriter(sw);
        p.printf("%s!","hi");
        p.flush();
        System.out.println(sw);
        PrintWriter z=new PrintWriter(System.out);
        z.println("lost");

    }

}
"#,
        expected_output: "1-a\nx\n2.5\nauto\n007\nhi!\n",
    },
    PositiveCase {
        name: "issue124_anon",
        source: r#"
import java.util.*;

import java.util.function.*;

import java.io.*;

interface I{
    void m(int a);
    void m(Integer a);
}
class Box<T>{
    T v;
    void set(T t){
        v=t;
    }
}
interface Op{
    int apply(int a,int b);
}
enum EN implements Op{
    A{
        public int apply(int a,int b){
            return a+b;
        }
    };
    void g(int a){
        System.out.println("e.int");
    }
    void g(Integer a){
        System.out.println("e.Integer");
    }
}
record RR(int v){
    void g(int a){
        System.out.println("r.int");
    }
    void g(Integer a){
        System.out.println("r.Integer");
    }
}
class IB implements IntBinaryOperator{
    @Override public int applyAsInt(int a,int b){
        return a*b;
    }
}

class Main {

    public static void main(String[] args) throws Exception {

        I i=new I(){
            public void m(int a){
                System.out.println("i");
            }
            public void m(Integer a){
                System.out.println("I");
            }
        };
        Integer b=1;
        i.m(1);
        i.m(b);
        Box<Integer> x=new Box<>();
        x.set(5);
        x.set(b);
        System.out.println(x.v);
        EN.A.g(1);
        EN.A.g(b);
        new RR(1).g(b);
        new RR(1).g(2);
        Op s=EN.A;
        System.out.println(s.apply(1,2));
        IntBinaryOperator io=new IB();
        System.out.println(io.applyAsInt(1,2));
        Comparator<Integer> cc=new Comparator<>(){
            @Override public int compare(Integer p,Integer q){
                return q-p;
            }
        };
        System.out.println(cc.compare(1,2));

    }

}
"#,
        expected_output: "i\nI\n1\ne.int\ne.Integer\nr.Integer\nr.int\n3\n2\n1\n",
    },
    PositiveCase {
        name: "issue124_casts",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        Object o=5;
        int a=(int)o;
        Integer b=(Integer)o;
        System.out.println(a+b);
        Integer n=null;
        Integer m=(Integer)n;
        System.out.println(m);
        long c=(long)(Integer)7;
        double d=(Double)2.5;
        System.out.println(c+d);
        System.out.println((Integer)5+1);
        char ch=(Character)'x';
        System.out.println(ch);
        boolean z=(Boolean)true;
        System.out.println(z);
        Object q=null;
        try{
            int w=(int)q;
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            String s=(String)o;
        } catch(ClassCastException e){
            System.out.println("cce");
        }
        byte by=(byte)(int)o;
        System.out.println(by);
        System.out.println((Integer)1==(Integer)1);
        switch((Integer)3){
            case 3 -> System.out.println("3");
            default -> {}
        }

    }

}
"#,
        expected_output: "10\nnull\n9.5\n6\nx\ntrue\nnpe\ncce\n5\ntrue\n3\n",
    },
    PositiveCase {
        name: "issue124_ctor",
        source: r#"
import java.io.*;

class A{
    A(int a){
        System.out.println("int");
    }
    A(Integer a){
        System.out.println("Integer");
    }
}
class B extends A{
    B(){
        super(Integer.valueOf(1));
    }
}
class D{
    D(Integer x){
        this(x.intValue());
        System.out.println("D");
    }
    D(int x){
        System.out.println("d");
    }
}

class Main {

    public static void main(String[] args) throws Exception {

        Integer b=2;
        new A(1);
        new A(b);
        new A(Integer.valueOf(3));
        new B();
        new D(b);

    }

}
"#,
        expected_output: "int\nInteger\nInteger\nInteger\nd\nD\n",
    },
    PositiveCase {
        name: "issue124_inst",
        source: r#"
import java.util.*;

import java.io.*;

class A{
    void g(int a){
        System.out.println("int"+a);
    }
    void g(Integer a){
        System.out.println("Integer"+a);
    }
    void h(){
        g(1);
        Integer q=9;
        g(q);
        this.g(8);
    }
}

class Main {

    public static void main(String[] args) throws Exception {

        A a=new A();
        Integer b=2;
        a.g(3);
        a.g(b);
        a.g(Integer.valueOf(4));
        a.g((Integer)5);
        a.g((int)b);
        List<Integer> l=List.of(7);
        a.g(l.get(0));
        for(Integer x:l) a.g(x);
        for(int x:l) a.g(x);
        a.h();

    }

}
"#,
        expected_output: "int3\nInteger2\nInteger4\nInteger5\nint2\nInteger7\nInteger7\nint7\nint1\nInteger9\nint8\n",
    },
    PositiveCase {
        name: "issue124_mref",
        source: r#"
import java.util.*;

import java.util.function.*;

import java.io.*;

class A{
    void g(int a){
        System.out.println("int"+a);
    }
    void g(Integer a){
        System.out.println("Integer"+a);
    }
    int r(){
        return 1;
    }
    Integer s(){
        return 2;
    }
}

class Main {

    public static void main(String[] args) throws Exception {

        A a=new A();
        Consumer<Integer> c=a::g;
        c.accept(1);
        List.of(5).forEach(a::g);
        Runnable r=()->a.g(3);
        r.run();
        record P2(Integer n){}
        a.g(new P2(3).n());
        int[] z={1};
        a.g(z[0]);
        Integer[] y={1};
        a.g(y[0]);
        Map<String,Integer> m=Map.of("a",1);
        a.g(m.get("a"));
        a.g(a.r());
        a.g(a.s());
        a.g(1+Integer.valueOf(2));
        Integer t=1;
        a.g(true?t:t);
        a.g(null);

    }

}
"#,
        expected_output: "Integer1\nInteger5\nint3\nInteger3\nint1\nInteger1\nInteger1\nint1\nInteger2\nint3\nInteger1\nIntegernull\n",
    },
    PositiveCase {
        name: "issue124_nulls",
        source: r#"
import java.io.*;

class A{
    A(Integer x){
        System.out.println(x);
    }
    static void g(Integer a){
        System.out.println(a==null);
    }
    void h(Integer a,String b){
        System.out.println(a+b);
    }
    void s(String s){
        System.out.println(s);
    }
    void p(int x){
        System.out.println("p");
    }
}

class Main {

    static void t(Double d){
        System.out.println(d);
    }

    public static void main(String[] args) throws Exception {

        A.g(null);
        A a=new A(null);
        a.h(null,"x");
        t(null);
        a.s(null);
        Integer n=null;
        A.g(n);

    }

}
"#,
        expected_output: "true\nnull\nnullx\nnull\nnull\ntrue\n",
    },
    PositiveCase {
        name: "issue124_override",
        source: r#"
import java.io.*;

class A{
    void g(int a){
        System.out.println("A.int");
    }
    void g(Integer a){
        System.out.println("A.Integer");
    }
}
class B extends A{
    @Override void g(Integer a){
        System.out.println("B.Integer");
        super.g(a);
        super.g(1);
    }
}
interface I{
    void m(int a);
    void m(Integer a);
}
class J implements I{
    public void m(int a){
        System.out.println("J.int");
    }
    public void m(Integer a){
        System.out.println("J.Integer");
    }
}
class K implements Comparable<K>{
    public int compareTo(K o){
        return 7;
    }
}
abstract class C2<T>{
    abstract void p(T t);
}
class E extends C2<Integer>{
    @Override void p(Integer t){
        System.out.println("E"+t);
    }
}

class Main {

    public static void main(String[] args) throws Exception {

        A a=new B();
        Integer b=2;
        a.g(1);
        a.g(b);
        I i=new J();
        i.m(1);
        i.m(b);
        K k=new K();
        System.out.println(k.compareTo(new K()));
        C2<Integer> c=new E();
        c.p(5);
        new B().g(3);
        new B().g(b);

    }

}
"#,
        expected_output: "A.int\nB.Integer\nA.Integer\nA.int\nJ.int\nJ.Integer\n7\nE5\nA.int\nB.Integer\nA.Integer\nA.int\n",
    },
    PositiveCase {
        name: "issue124_override2",
        source: r#"
import java.util.*;

import java.util.function.*;

import java.util.stream.*;

import java.io.*;

class F implements Consumer<Integer>{
    public void accept(Integer a){
        System.out.println("F"+a);
    }
}
class G implements Function<Integer,Integer>{
    public Integer apply(Integer a){
        return a*2;
    }
}
class R implements Comparator<Integer>{
    public int compare(Integer a,Integer b){
        return b-a;
    }
}
interface X<T>{
    T id(T t);
}
class Y implements X<Integer>{
    public Integer id(Integer t){
        return t+1;
    }
}

class Main {

    public static void main(String[] args) throws Exception {

        F f=new F();
        f.accept(3);
        Consumer<Integer> c=f;
        c.accept(4);
        G g=new G();
        System.out.println(g.apply(2));
        Function<Integer,Integer> h=g;
        System.out.println(h.apply(3));
        Comparator<Integer> r=new R();
        System.out.println(r.compare(1,2));
        System.out.println(Stream.of(3,1,2).sorted(new R()).toList());
        X<Integer> x=new Y();
        System.out.println(x.id(4));

    }

}
"#,
        expected_output: "F3\nF4\n4\n6\n1\n[3, 2, 1]\n5\n",
    },
    PositiveCase {
        name: "issue124_single",
        source: r#"
import java.io.*;

class A{
    void g(Integer a){
        System.out.println("only"+a);
    }
    void w(long a){
        System.out.println("long");
    }
    void w(Integer a){
        System.out.println("Integer");
    }
    void k(int a,Integer b){
        System.out.println("iI");
    }
    void k(Integer a,int b){
        System.out.println("Ii");
    }
    void o(Object x){
        System.out.println("Object");
    }
    void o(int x){
        System.out.println("int");
    }
    void v(int... x){
        System.out.println("var");
    }
    void v(Integer x){
        System.out.println("Integer");
    }
}

class Main {

    public static void main(String[] args) throws Exception {

        A a=new A();
        Integer b=2;
        a.g(1);
        a.g(b);
        a.w(1);
        a.k(1,b);
        a.k(b,1);
        Object o=1;
        a.o(1);
        a.o(b);
        a.v(1);
        a.v(1,2);

    }

}
"#,
        expected_output: "only1\nonly2\nlong\niI\nIi\nint\nObject\nInteger\nvar\n",
    },
    PositiveCase {
        name: "issue124_stat",
        source: r#"
import java.io.*;

class A{
    static void f(int a){
        System.out.println("int");
    }
    static void f(Integer a){
        System.out.println("Integer");
    }
    static void d(double a){
        System.out.println("double");
    }
    static void d(Double a){
        System.out.println("Double");
    }
    static void c(char a){
        System.out.println("char");
    }
    static void c(Character a){
        System.out.println("Character");
    }
    static void z(boolean a){
        System.out.println("boolean");
    }
    static void z(Boolean a){
        System.out.println("Boolean");
    }
}

class Main {

    static void t(int a){
        System.out.println("int");
    }
    static void t(Integer a){
        System.out.println("Integer");
    }

    public static void main(String[] args) throws Exception {

        Integer b=2;
        A.f(1);
        A.f(b);
        A.f(Integer.valueOf(2));
        t(1);
        t(b);
        t(Integer.valueOf(3));
        A.d(1.5);
        A.d(Double.valueOf(1.5));
        A.c('a');
        A.c(Character.valueOf('b'));
        A.z(true);
        A.z(Boolean.valueOf(true));

    }

}
"#,
        expected_output: "int\nInteger\nInteger\nint\nInteger\nInteger\ndouble\nDouble\nchar\nCharacter\nboolean\nBoolean\n",
    },
    PositiveCase {
        name: "issue116_anonymous_class_uses_type_parameter",
        source: r#"
import java.util.*;

import java.util.function.*;

import java.io.*;

class Bag<T> implements Iterable<T>{
    private List<T> l=new ArrayList<>();
    void add(T t){
        l.add(t);
    }
    public Iterator<T> iterator(){
        return new Iterator<T>(){
            int i=0;
            public boolean hasNext(){
                return i<l.size();
            }
            public T next(){
                T t=l.get(i++);
                return t;
            }
        };
    }
    <R> R first(Function<T,R> f){
        return f.apply(l.get(0));
    }
}

class Main {

    public static void main(String[] args) throws Exception {

        Bag<String> b=new Bag<>();
        b.add("p");
        b.add("q");
        for(String s:b) System.out.print(s);
        System.out.println();
        int n=b.first(x->x.length());
        System.out.println(n);

    }

}
"#,
        expected_output: "pq\n1\n",
    },
    PositiveCase {
        name: "issue116_anonymous_generic_interface",
        source: r#"
import java.io.*;

interface Src<T>{
    T get();
}
class Q<T>{
    Src<T> wrap(T v){
        return new Src<>(){
            public T get(){
                T r=v;
                return r;
            }
        };
    }
}

class Main {

    public static void main(String[] args) throws Exception {

        System.out.println(new Q<Integer>().wrap(4).get());

    }

}
"#,
        expected_output: "4\n",
    },
    PositiveCase {
        name: "issue116_anonymous_object",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        Object o=new Object(){
            int n=3;
            @Override public String toString(){
                return "o"+n;
            }
        };
        System.out.println(o);

    }

}
"#,
        expected_output: "o3\n",
    },
    PositiveCase {
        name: "issue116_cast_to_type_parameter",
        source: r#"
import java.io.*;

class Box<T>{
    private Object[] d=new Object[2];
    void set(T t){
        d[0]=t;
    }
    @SuppressWarnings("unchecked") T get(){
        return (T) d[0];
    }
}

class Main {

    @SuppressWarnings("unchecked") static <T> T conv(Object o){
        return (T) o;
    }
    @SuppressWarnings("unchecked") static <T> T[] mk(int n){
        return (T[]) new Object[n];
    }

    public static void main(String[] args) throws Exception {

        Box<String> b=new Box<>();
        b.set("x");
        System.out.println(b.get()+Main.<Integer>conv(5));
        Object[] a=mk(3);
        System.out.println(a.length);

    }

}
"#,
        expected_output: "x5\n3\n",
    },
    PositiveCase {
        name: "issue116_collection_double_brace",
        source: r#"
import java.util.*;

import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        List<Integer> l=new ArrayList<>(){
            {
                add(1);
                add(2);
            }
        };
        Map<String,Integer> m=new HashMap<>(){
            {
                put("a",1);
            }
        };
        Set<String> s=new TreeSet<String>(){
            {
                for(int i=0;i<3;i++) add("k"+i);
            }
        };
        System.out.println(l+""+m+s);

    }

}
"#,
        expected_output: "[1, 2]{a=1}[k0, k1, k2]\n",
    },
    PositiveCase {
        name: "issue116_linked_hash_map_remove_eldest",
        source: r#"
import java.util.*;

import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        Map<Integer,String> m=new LinkedHashMap<>(16,0.75f,true){
            @Override protected boolean removeEldestEntry(Map.Entry<Integer,String> e){
                return size()>2;
            }
        };
        m.put(1,"a");
        m.put(2,"b");
        m.get(1);
        m.put(3,"c");
        System.out.println(m);

    }

}
"#,
        expected_output: "{1=a, 3=c}\n",
    },
    PositiveCase {
        name: "issue116_nested_double_brace",
        source: r#"
import java.util.*;

import java.io.*;

class H{
    final Map<String,List<Integer>> m=new HashMap<>(){
        {
            put("a",new ArrayList<>(List.of(1)){
                {
                    add(2);
                }
            });
        }
    };
}

class Main {

    static <T> List<T> two(T v){
        return new ArrayList<T>(){
            {
                add(v);
                add(v);
            }
        };
    }

    public static void main(String[] args) throws Exception {

        System.out.println(Main.<String>two("z")+""+new H().m);

    }

}
"#,
        expected_output: "[z, z]{a=[1, 2]}\n",
    },
    PositiveCase {
        name: "issue116_qualified_catch",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        try {
            throw new java.io.IOException("x");
        } catch (java.io.IOException | IllegalStateException e) {
            System.out.println(e.getMessage());
        }
        try {
            Integer.parseInt("z");
        } catch (final java.lang.NumberFormatException e) {
            System.out.println("nf");
        }

    }

}
"#,
        expected_output: "x\nnf\n",
    },
    PositiveCase {
        name: "issue116_super_object_methods",
        source: r#"
import java.io.*;

class D implements Cloneable{
    int v;
    D(int v){
        this.v=v;
    }
    Object copy(){
        try {
            return (D) super.clone();
        } catch (CloneNotSupportedException e){
            return null;
        }
    }
    public boolean equals(Object o){
        return super.equals(o);
    }
    public int hashCode(){
        return super.hashCode();
    }
}

class Main {

    public static void main(String[] args) throws Exception {

        D d=new D(1);
        D e=(D) d.copy();
        System.out.println(e.v+" "+(e!=d)+d.equals(d)+(d.hashCode()==d.hashCode()));

    }

}
"#,
        expected_output: "1 truetruetrue\n",
    },
    PositiveCase {
        name: "issue116_thread_modifiers",
        source: r#"
import java.io.*;

class C{
    volatile int n;
    private transient int t;
    synchronized void inc(){
        n++;
    }
    static synchronized int z(){
        return 1;
    }
}

class Main {

    public static void main(String[] args) throws Exception {

        C c=new C();
        c.inc();
        synchronized (c) {
            c.inc();
        }
        System.out.println(c.n);

    }

}
"#,
        expected_output: "2\n",
    },
    PositiveCase {
        name: "issue116_varargs_constructor",
        source: r#"
import java.io.*;

class V{
    int n;
    V(int... a){
        n=a.length;
    }
}
class W extends V{
    W(){
        this("a","b");
    }
    W(String... s){
        super(s.length,7,8);
    }
}

class Main {

    public static void main(String[] args) throws Exception {

        System.out.println(new V(1,2,3).n+" "+new W().n+" "+new V().n);

    }

}
"#,
        expected_output: "3 3 0\n",
    },
    PositiveCase {
        name: "issue116_various_syntax",
        source: r#"
import java.util.function.*;

import java.io.*;

record R(int a, double... b){}

class Main {

    public static void main(String[] args) throws Exception {

        Comparable<String> k="a";
        System.out.println(k.compareTo("b"));
        BiFunction<Integer,Integer,Integer> f=(var a, var b)->a+b;
        System.out.println(f.apply(1,2));
        Function<Integer,int[]> g=int[]::new;
        System.out.println(g.apply(3).length);
        Function<String,Integer> h=Integer::new;
        System.out.println(h.apply("12"));
        R r=new R(1,2.0,3.0);
        System.out.println(r.b().length);
        System.out.println((int)'\101'+"\101\60");
        System.out.println(int[].class.getSimpleName()+String[].class.getName());

    }

}
"#,
        expected_output: "-1\n3\n3\n12\n2\n65A0\nint[][Ljava.lang.String;\n",
    },
    PositiveCase {
        name: "issue125_copies",
        source: r#"
import java.util.*;

import java.util.stream.*;

import java.io.*;

class ML extends ArrayList<Integer>{}
class MM extends HashMap<String,Integer>{}

class Main {

    public static void main(String[] args) throws Exception {

        ML l=new ML();
        l.add(3);
        l.add(1);
        System.out.println(new ArrayList<>(l)+""+new LinkedList<>(l)+new HashSet<>(l)+new LinkedHashSet<>(l)+new TreeSet<>(l)+new ArrayDeque<>(l)+new PriorityQueue<>(l));
        MM m=new MM();
        m.put("b",1);
        m.put("a",2);
        System.out.println(new HashMap<>(m)+""+new TreeMap<>(m)+new LinkedHashMap<>(m)+Map.copyOf(m).size());
        Map<String,Integer> q=new HashMap<>();
        q.putAll(m);
        System.out.println(q);
        System.out.println(Collections.unmodifiableList(l)+""+Collections.frequency(l,3));
        System.out.println(Stream.of(l,l).flatMap(List::stream).toList());
        System.out.println(l.stream().sorted().map(String::valueOf).collect(Collectors.joining("-")));
        Object[] arr=l.toArray();
        System.out.println(arr.length);
        Iterable<Integer> it=l;
        for(int x:it) System.out.println(x);
        System.out.println(String.format("%s",l));
        Optional<ML> o=Optional.of(l);
        System.out.println(o.get().size());
        List<? extends Number> w=l;
        System.out.println(w.size());
        var v=l;
        v.add(4);
        System.out.println(v);
        ML[] as={l};
        System.out.println(as[0]);
        System.out.println(l==v);
        List<Integer> e=l;
        System.out.println(e==l);

    }

}
"#,
        expected_output: "[3, 1][3, 1][1, 3][3, 1][1, 3][3, 1][1, 3]\n{a=2, b=1}{a=2, b=1}{a=2, b=1}2\n{a=2, b=1}\n[3, 1]1\n[3, 1, 3, 1]\n1-3\n2\n3\n1\n[3, 1]\n2\n2\n[3, 1, 4]\n[3, 1, 4]\ntrue\ntrue\n",
    },
    PositiveCase {
        name: "issue125_counting",
        source: r#"
import java.util.*;

import java.io.*;

class Counting<E> extends HashSet<E>{
    int count=0;
    Counting(){}
    Counting(int cap,float lf){
        super(cap,lf);
    }
    @Override public boolean add(E e){
        count++;
        return super.add(e);
    }
    @Override public boolean addAll(Collection<? extends E> c){
        count+=c.size();
        return super.addAll(c);
    }
}
class Plain extends HashSet<Integer>{
    int n;
    @Override public boolean add(Integer x){
        n++;
        return super.add(x);
    }
}

class Main {

    public static void main(String[] args) throws Exception {

        Counting<String> s=new Counting<>();
        s.addAll(List.of("a","b","c"));
        System.out.println(s.count+" "+s.size());
        Set<String> t=new Counting<>();
        t.add("x");
        t.addAll(Set.of("y"));
        System.out.println(((Counting<String>)t).count);
        Plain p=new Plain();
        p.addAll(List.of(1,2));
        System.out.println(p.n+" "+p);
        System.out.println(p.addAll(List.of(1)));

    }

}
"#,
        expected_output: "6 3\n3\n2 [1, 2]\nfalse\n",
    },
    PositiveCase {
        name: "issue125_ctors",
        source: r#"
import java.util.*;

import java.io.*;

class A extends ArrayList<String>{
    A(int n){
        super(n);
    }
    A(Collection<String> c){
        super(c);
    }
}
class T extends TreeSet<Integer>{}
class M extends HashMap<String,Integer>{
    M(int n){
        super(n);
    }
}
class TM extends TreeMap<String,Integer>{}
class D extends LinkedList<Integer>{}

class Main {

    public static void main(String[] args) throws Exception {

        A a=new A(10);
        a.add("z");
        System.out.println(a);
        A b=new A(List.of("p","q"));
        System.out.println(b+" "+b.size());
        T t=new T();
        t.add(3);
        t.add(1);
        System.out.println(t+" "+t.first());
        SortedSet<Integer> ss=t;
        System.out.println(ss.first());
        M m=new M(4);
        for(String k:List.of("banana","apple","cherry","zeta","q1")) m.put(k,1);
        System.out.println(m);
        TM tm=new TM();
        tm.put("b",1);
        tm.put("a",2);
        System.out.println(tm.firstKey()+tm);
        D d=new D();
        d.add(1);
        d.addFirst(0);
        System.out.println(d+""+d.getLast()+d.removeFirst());
        Deque<Integer> dq=d;
        dq.push(9);
        System.out.println(dq.peek()+""+dq);

    }

}
"#,
        expected_output: "[z]\n[p, q] 2\n[1, 3] 1\n1\n{banana=1, zeta=1, q1=1, apple=1, cherry=1}\na{a=2, b=1}\n[0, 1]10\n9[9, 1]\n",
    },
    PositiveCase {
        name: "issue125_deep",
        source: r#"
import java.util.*;

import java.io.*;

class ML extends ArrayList<Integer>{
    int sum(){
        int s=0;
        for(int x:this) s+=x;
        return s;
    }
}
class B extends ML{
    @Override public boolean add(Integer x){
        return super.add(x+1);
    }
    @Override public boolean addAll(Collection<? extends Integer> c){
        return super.addAll(c);
    }
}
class C extends ArrayList<Integer>{}

class Main {

    public static void main(String[] args) throws Exception {

        List<Integer> l=new B();
        l.add(1);
        l.addAll(List.of(5,6));
        System.out.println(l+" "+l.size());
        if(l instanceof B b) System.out.println(b.sum());
        System.out.println(l instanceof ML);
        ML m=(ML)l;
        System.out.println(m.sum());
        System.out.println(l.equals(List.of(2,5,6))+" "+List.of(2,5,6).equals(l)+" "+(l.hashCode()==List.of(2,5,6).hashCode()));
        System.out.println(new B().equals(new ArrayList<Integer>()));
        try{
            C c=(C)l;
        } catch(ClassCastException e){
            System.out.println("cce");
        }
        Object o=l;
        List<Integer> back=(List<Integer>)o;
        System.out.println(back.get(0));
        Map<List<Integer>,String> k=new HashMap<>();
        k.put(l,"v");
        System.out.println(k.get(List.of(2,5,6)));

    }

}
"#,
        expected_output: "[2, 5, 6] 3\n13\ntrue\n13\ntrue true true\ntrue\ncce\n2\nv\n",
    },
    PositiveCase {
        name: "issue125_generic",
        source: r#"
import java.util.*;

import java.io.*;

class Stack2<T> extends ArrayList<T>{
    void push(T t){
        add(t);
    }
    T pop(){
        return remove(size()-1);
    }
}
class IL extends ArrayList<Integer>{}
class H{
    List<Integer> items=new IL();
}

class Main {

    static List<Integer> mk(){
        IL i=new IL();
        i.add(8);
        return i;
    }

    public static void main(String[] args) throws Exception {

        Stack2<String> s=new Stack2<>();
        s.push("a");
        s.push("b");
        System.out.println(s.pop()+s);
        List<String> l=s;
        System.out.println(l.size());
        Object o=s;
        System.out.println(o instanceof List);
        System.out.println(o);
        H h=new H();
        h.items.add(1);
        System.out.println(h.items);
        List<List<Integer>> n=new ArrayList<>();
        n.add(new IL());
        n.get(0).add(4);
        System.out.println(n);
        System.out.println(mk());

    }

}
"#,
        expected_output: "b[a]\n1\ntrue\n[a]\n[1]\n[[4]]\n[8]\n",
    },
    PositiveCase {
        name: "issue125_inherited",
        source: r#"
import java.util.*;

import java.io.*;

class ML extends ArrayList<String>{
    String first(){
        return get(0)+size();
    }
}

class Main {

    public static void main(String[] args) throws Exception {

        ML l=new ML();
        l.add("b");
        l.addAll(List.of("a","c"));
        l.sort(null);
        System.out.println(l+l.first());
        for(String s:l) System.out.print(s);
        System.out.println();
        l.removeIf(s->s.equals("a"));
        System.out.println(l.stream().map(s->s+"!").toList());
        l.forEach(System.out::println);
        Collections.reverse(l);
        System.out.println(l+" "+String.join(",",l)+new ArrayList<>(l));
        System.out.println(l.equals(List.of("c","b"))+" "+l.isEmpty());

    }

}
"#,
        expected_output: "[a, b, c]a3\nabc\n[b!, c!]\nb\nc\n[c, b] c,b[c, b]\ntrue false\n",
    },
    PositiveCase {
        name: "issue125_inside",
        source: r#"
import java.util.*;

import java.io.*;

class Hist extends TreeMap<String,Integer>{
    void fill(){
        for(String s:List.of("b","a","b")) merge(s,1,Integer::sum);
        putIfAbsent("z",0);
        computeIfAbsent("y",k->9);
    }
    String top(){
        return entrySet().stream().max(Map.Entry.comparingByValue()).get().getKey();
    }
}
class Bag extends ArrayList<String>{
    void addTwice(String s){
        add(s);
        this.add(s);
        addAll(List.of("c","d"));
        removeIf(x->x.equals("d"));
    }
    long n(){
        return stream().filter(x->x.equals("x")).count();
    }
    List<String> up(){
        List<String> r=new ArrayList<>();
        forEach(x->r.add(x.toUpperCase()));
        for(String s:this) r.add(s);
        return r;
    }
}

class Main {

    public static void main(String[] args) throws Exception {

        Hist h=new Hist();
        h.fill();
        System.out.println(h);
        System.out.println(h.top());
        Bag b=new Bag();
        b.addTwice("x");
        System.out.println(b.n()+" "+b.up());

    }

}
"#,
        expected_output: "{a=1, b=2, y=9, z=0}\ny\n2 [X, X, C, x, x, c]\n",
    },
    PositiveCase {
        name: "issue125_list",
        source: r#"
import java.util.*;

import java.io.*;

class ML extends ArrayList<Integer>{
    @Override public boolean add(Integer x){
        return super.add(x*2);
    }
}

class Main {

    static void show(List<Integer> l){
        System.out.println("show"+l);
    }

    public static void main(String[] args) throws Exception {

        List<Integer> l=new ML();
        l.add(3);
        l.add(1);
        System.out.println(l.size()+" "+l.get(0)+l);
        show(l);
        ArrayList<Integer> a=new ML();
        a.add(5);
        System.out.println(a);
        Collection<Integer> k=new ML();
        k.add(6);
        System.out.println(k.size());
        for(int x:l) System.out.println(x);
        System.out.println(l.stream().mapToInt(x->x).sum()+" "+l.contains(6)+l.indexOf(2));

    }

}
"#,
        expected_output: "2 6[6, 2]\nshow[6, 2]\n[10]\n1\n6\n2\n8 true1\n",
    },
    PositiveCase {
        name: "issue125_lru",
        source: r#"
import java.util.*;

import java.io.*;

class Lru<K,V> extends LinkedHashMap<K,V>{
    int cap;
    Lru(int c){
        super(16,0.75f,true);
        cap=c;
    }
    @Override protected boolean removeEldestEntry(Map.Entry<K,V> e){
        return size()>cap;
    }
}

class Main {

    public static void main(String[] args) throws Exception {

        Map<Integer,String> m=new Lru<>(2);
        m.put(1,"a");
        m.put(2,"b");
        m.get(1);
        m.put(3,"c");
        System.out.println(m);
        Lru<String,Integer> k=new Lru<>(1);
        k.put("x",1);
        k.put("y",2);
        System.out.println(k+""+k.size());

    }

}
"#,
        expected_output: "{1=a, 3=c}\n{y=2}1\n",
    },
    PositiveCase {
        name: "issue125_lru2",
        source: r#"
import java.util.*;

import java.io.*;

class Lru<K,V> extends LinkedHashMap<K,V>{
    private final int cap;
    Lru(int c){
        super(16,0.75f,true);
        cap=c;
    }
    protected boolean removeEldestEntry(Map.Entry<K,V> e){
        return size()>cap;
    }
}

class Main {

    public static void main(String[] args) throws Exception {

        Lru<String,Integer> m=new Lru<>(2);
        m.merge("a",1,Integer::sum);
        m.putIfAbsent("b",2);
        m.computeIfAbsent("c",k->3);
        System.out.println(m+" "+m.size());
        System.out.println(m.getOrDefault("a",-1));
        m.get("b");
        m.put("d",4);
        System.out.println(m.keySet());
        Map<String,Integer> q=m;
        q.putAll(Map.of("e",5));
        System.out.println(q);
        for(var e:q.entrySet()) System.out.println(e);
        q.replaceAll((k,v)->v*2);
        System.out.println(q.values());
        q.remove("e");
        System.out.println(q);

    }

}
"#,
        expected_output: "{b=2, c=3} 2\n-1\n[b, d]\n{d=4, e=5}\nd=4\ne=5\n[8, 10]\n{d=8}\n",
    },
    PositiveCase {
        name: "issue125_map",
        source: r#"
import java.util.*;

import java.io.*;

class CM extends HashMap<String,Integer>{
    int puts=0;
    @Override public Integer put(String k,Integer v){
        puts++;
        return super.put(k,v);
    }
    @Override public Integer get(Object k){
        return getOrDefault(k,-1);
    }
}

class Main {

    public static void main(String[] args) throws Exception {

        Map<String,Integer> m=new CM();
        m.put("a",1);
        m.put("a",2);
        System.out.println(m+" "+m.get("zz"));
        for(Map.Entry<String,Integer> e:m.entrySet()) System.out.println(e.getKey()+e.getValue());
        m.merge("b",1,Integer::sum);
        m.forEach((k,v)->System.out.println(k+v));
        System.out.println(((CM)m).puts+" "+m.containsKey("a")+m.keySet()+m.values());
        if(m instanceof CM c) System.out.println(c.puts);

    }

}
"#,
        expected_output: "{a=2} -1\na2\na2\nb1\n2 true[a, b][2, 1]\n2\n",
    },
    PositiveCase {
        name: "issue125_misc",
        source: r#"
import java.util.*;

import java.io.*;

class ML extends ArrayList<Integer>{}

class Main {

    public static void main(String[] args) throws Exception {

        ML l=new ML();
        l.add(3);
        l.add(1);
        l.add(2);
        l.remove(0);
        l.remove(Integer.valueOf(2));
        System.out.println(l);
        l.addAll(List.of(9,8,7));
        Collections.sort(l);
        System.out.println(Collections.max(l)+" "+l+l.subList(0,2)+l.indexOf(8));
        Iterator<Integer> it=l.iterator();
        while(it.hasNext()) if(it.next()>8) it.remove();
        System.out.println(l);
        Integer[] a=l.toArray(new Integer[0]);
        System.out.println(a.length);
        List<Integer> c=List.copyOf(l);
        System.out.println(c);
        List<ML> n=List.of(l);
        System.out.println(n.get(0).size());
        Set<Integer> s=new TreeSet<>(l);
        System.out.println(s);
        List<Integer> z=new ArrayList<>();
        z.addAll(l);
        System.out.println(z.containsAll(l));
        System.out.println(l.get(0)+l.size());
        try{
            l.get(99);
        } catch(IndexOutOfBoundsException e){
            System.out.println(e.getMessage());
        }
        try{
            for(Integer x:l) l.add(1);
        } catch(ConcurrentModificationException e){
            System.out.println("cme");
        }
        System.out.println(Objects.requireNonNull(l).size());
        l.clear();
        System.out.println(l.isEmpty()+String.valueOf(l));

    }

}
"#,
        expected_output: "[1]\n9 [1, 7, 8, 9][1, 7]2\n[1, 7, 8]\n3\n[1, 7, 8]\n3\n[1, 7, 8]\ntrue\n4\nIndex 99 out of bounds for length 3\ncme\n4\ntrue[]\n",
    },
    PositiveCase {
        name: "issue125_overrides",
        source: r#"
import java.util.*;

import java.util.function.*;

import java.io.*;

class V extends ArrayList<String>{
    @Override public String get(int i){
        return "<"+super.get(i)+">";
    }
    @Override public int size(){
        return super.size();
    }
    @Override public boolean add(String s){
        if(s==null) throw new IllegalArgumentException("null!");
        return super.add(s);
    }
    @Override public void clear(){
        System.out.println("clear");
        super.clear();
    }
    @Override public boolean contains(Object o){
        return true;
    }
    @Override public boolean remove(Object o){
        System.out.println("rm"+o);
        return super.remove(o);
    }
    @Override public String toString(){
        return "V"+super.toString();
    }
}

class Main {

    static int use(Collection<String> c){
        c.add("u");
        return c.size();
    }

    public static void main(String[] args) throws Exception {

        List<String> l=new V();
        l.add("a");
        l.add("b");
        System.out.println(l.get(0)+l.size()+l);
        for(String s:l) System.out.print(s);
        System.out.println();
        l.forEach(x->System.out.print(x));
        System.out.println();
        try{
            l.add(null);
        } catch(IllegalArgumentException e){
            System.out.println(e.getMessage());
        }
        l.clear();
        System.out.println(l.contains("q"));
        System.out.println(use(l));
        l.remove("a");
        Supplier<List<String>> sp=V::new;
        System.out.println(sp.get().size());
        Function<String,Boolean> f=l::add;
        f.apply("m");
        System.out.println(l.get(0));

    }

}
"#,
        expected_output: "<a>2V[a, b]\nab\nab\nnull!\nclear\ntrue\n1\nrma\n0\n<u>\n",
    },
    PositiveCase {
        name: "issue125_set",
        source: r#"
import java.util.*;

import java.io.*;

class LS extends HashSet<String>{
    @Override public boolean add(String x){
        return super.add(x.toLowerCase());
    }
}

class Main {

    public static void main(String[] args) throws Exception {

        Set<String> s=new LS();
        System.out.println(s.add("A")+" "+s.add("a")+s+s.contains("A"));
        for(String x:s) System.out.println(x);
        System.out.println(s.stream().count());

    }

}
"#,
        expected_output: "true false[a]false\na\n1\n",
    },
    PositiveCase {
        name: "issue128_allowed",
        source: r#"
import java.util.*;

import java.util.function.*;

import java.io.*;

class H{
    Integer v;
    Integer[] a={1};
    static Integer sv=1;
    void set(Integer x){
        v=x;
        this.v=x;
    }
    Integer get(){
        return v;
    }
}
record R(Integer x){}
class Box<T>{
    T t;
    Box(T t){
        this.t=t;
    }
}
enum EE{
    A(null);
    final Integer v;
    EE(Integer v){
        this.v=v;
    }
}

class Main {

    static Integer pass(Integer x){
        return x;
    }
    static String va(Integer... x){
        return x.length+""+x[0];
    }

    public static void main(String[] args) throws Exception {

        Integer n=null;
        Boolean b=null;
        Integer[] a={null,1};
        Integer[][] g={{n,2},{null}};
        g[0][0]=n;
        a[1]=n;
        for(Integer[] r:g) r[0]=n;
        for(Integer x:a) System.out.println(x);
        var v=new Integer[]{n};
        v[0]=n;
        H h=new H();
        h.v=n;
        h.a[0]=n;
        H.sv=n;
        h.set(n);
        System.out.println(h.v+" "+H.sv+h.a[0]+h.get());
        Integer q=n;
        q=n;
        Object o=n;
        System.out.println(o+" "+(n==null)+(b!=null)+(q==n)+(null==n));
        List<Integer> l=new ArrayList<>();
        l.add(n);
        l.add(null);
        l.set(0,n);
        System.out.println(l+""+l.contains(n)+l.indexOf(null));
        Map<String,Integer> m=new HashMap<>();
        m.put("a",n);
        System.out.println(m+""+m.get("z")+m.getOrDefault("q",n));
        System.out.println(new R(n)+" "+pass(n)+va(n,n)+Optional.ofNullable(n).orElse(null));
        Function<Integer,Integer> f=x->x;
        System.out.println(f.apply(n)+""+f.apply(null));
        Supplier<Boolean> s=()->b;
        System.out.println(s.get());
        Integer t=true?n:n;
        System.out.println(t+""+(Integer)null+(Integer)n);
        String w="x";
        w+=n;
        System.out.println(w+n+b);
        Box<Integer> bx=new Box<>(n);
        System.out.println(bx.t);
        bx.t=n;
        EE e=EE.A;
        System.out.println(e.v);
        System.out.println(Objects.hash(n)+Objects.requireNonNullElse(n,5));
        switch(w){
            default -> System.out.println("d");
        }

    }

}
"#,
        expected_output: "null\nnull\nnull nullnullnull\nnull truefalsetruetrue\n[null, null]true0\n{a=null}nullnull\nR[x=null] null2nullnull\nnullnull\nnull\nnullnullnull\nxnullnullnull\nnull\nnull\n36\nd\n",
    },
    PositiveCase {
        name: "issue128_args",
        source: r#"
import java.io.*;

class A{
    int f;
    static int sf;
    A(){}
    A(int x){}
    void p(int x){}
    void two(String s,double d){}
    static void s(int x){}
    void v(int... x){}
    void l(long x){}
    void z(boolean b){}
    void c(char c){}
    void i(Integer x){}
    void o(Object x){}
    <T> void g(T x){}
    Integer nul(){
        return null;
    }
    static Integer snul(){
        return null;
    }
}
class B extends A{
    B(Integer n){
        super(n);
    }
    void q(Integer n){
        super.p(n);
    }
}
class D{
    D(Integer n){
        this(n,1);
    }
    D(int a,int b){}
}
record R(int x){}
enum E1{
    X;
    void e(int x){}
}
interface I1{
    void m(int x);
}

class Main {

    static void t(int x){}

    public static void main(String[] args) throws Exception {

        Integer n=null;
        A a=new A();
        try{
            a.p(n);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            A.s(n);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            new A(n);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            t(n);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            new B(n);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            new B(1).q(n);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            new D(n);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            new R(n);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            E1.X.e(n);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            I1 i=x->{};
            i.m(n);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }

    }

}
"#,
        expected_output: "npe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\n",
    },
    PositiveCase {
        name: "issue128_assign",
        source: r#"
import java.io.*;

class A{
    int f;
    static int sf;
    A(){}
    A(int x){}
    void p(int x){}
    void two(String s,double d){}
    static void s(int x){}
    void v(int... x){}
    void l(long x){}
    void z(boolean b){}
    void c(char c){}
    void i(Integer x){}
    void o(Object x){}
    <T> void g(T x){}
    Integer nul(){
        return null;
    }
    static Integer snul(){
        return null;
    }
}
class B extends A{
    B(Integer n){
        super(n);
    }
    void q(Integer n){
        super.p(n);
    }
}
class D{
    D(Integer n){
        this(n,1);
    }
    D(int a,int b){}
}
record R(int x){}
enum E1{
    X;
    void e(int x){}
}
interface I1{
    void m(int x);
}

class Main {

    static int r1(Integer q){
        return q;
    }
    static int r2(){
        Integer q=null;
        return q;
    }

    public static void main(String[] args) throws Exception {

        Integer n=null;
        A a=new A();
        try{
            int x=n;
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            int x;
            x=n;
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            a.f=n;
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            A.sf=n;
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            int[] z={0};
            z[0]=n;
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            int[] z={n};
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            int[] z=new int[]{1,n};
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            r1(n);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            r2();
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            long y=n;
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            double y=n;
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            int x=1;
            x+=n;
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            int x=n+1;
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            if(n==1){}
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            n++;
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            int x=-n;
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            int[] z={1};
            int q=z[n];
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            switch(n){
                default -> {}
            }
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            Integer k=n;
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }

    }

}
"#,
        expected_output: "npe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nno\n",
    },
    PositiveCase {
        name: "issue128_cond",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        Boolean b=null;
        try{
            if(b){}
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            while(b){}
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            boolean x=!b;
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            boolean x=b&&true;
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            int x=b?1:2;
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            for(;b;){}
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            do{}
            while(b);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            boolean x=b;
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }

    }

}
"#,
        expected_output: "npe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\n",
    },
    PositiveCase {
        name: "issue128_exc",
        source: r#"
import java.util.*;

import java.io.*;

class A2{
    int count=3;
}

class Main {

    static Integer find(String s){
        return null;
    }
    static void show(int x){
        System.out.println(x);
    }

    public static void main(String[] args) throws Exception {

        try{
            show(null==null?find("x"):1);
        } catch(Exception e){
            System.out.println(e.getClass().getSimpleName());
        } finally {
            System.out.println("f");
        }
        int t=0;
        try{
            for(int x:Arrays.asList(1,2,null,4)) t+=x;
        } catch(NullPointerException e){
            System.out.println(t);
        }
        A2 a=new A2();
        System.out.println(a.count);
        try{
            a.count=find("q");
        } catch(NullPointerException e){
            System.out.println(a.count);
        }

    }

}
"#,
        expected_output: "NullPointerException\nf\n3\n3\n3\n",
    },
    PositiveCase {
        name: "issue128_kinds",
        source: r#"
import java.io.*;

class A{
    int f;
    static int sf;
    A(){}
    A(int x){}
    void p(int x){}
    void two(String s,double d){}
    static void s(int x){}
    void v(int... x){}
    void l(long x){}
    void z(boolean b){}
    void c(char c){}
    void i(Integer x){}
    void o(Object x){}
    <T> void g(T x){}
    Integer nul(){
        return null;
    }
    static Integer snul(){
        return null;
    }
}
class B extends A{
    B(Integer n){
        super(n);
    }
    void q(Integer n){
        super.p(n);
    }
}
class D{
    D(Integer n){
        this(n,1);
    }
    D(int a,int b){}
}
record R(int x){}
enum E1{
    X;
    void e(int x){}
}
interface I1{
    void m(int x);
}

class Main {

    public static void main(String[] args) throws Exception {

        A a=new A();
        Double d=null;
        Boolean b=null;
        Character c=null;
        Long l=null;
        Integer n=null;
        try{
            a.two("s",d);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            a.z(b);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            a.c(c);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            a.l(l);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            a.l(n);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            a.v(n);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            a.v(1,n);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            a.i(n);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            a.o(n);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            a.g(n);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }

    }

}
"#,
        expected_output: "npe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nno\nno\nno\n",
    },
    PositiveCase {
        name: "issue128_library",
        source: r#"
import java.util.*;

import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        Integer n=null;
        List<Integer> l=new ArrayList<>(List.of(1,2));
        try{
            Math.abs(n);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            Math.max(1,n);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            "abc".charAt(n);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            "abc".substring(n);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            l.get(n);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            l.add(n);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            new int[n].clone();
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            String.valueOf(n);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            Integer.toString(n);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            "a".repeat(n);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            Objects.equals(n,1);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            System.out.println(n);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            new ArrayList<Integer>(n);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }

    }

}
"#,
        expected_output: "npe\nnpe\nnpe\nnpe\nnpe\nno\nnpe\nno\nnpe\nnpe\nno\nnull\nno\nnpe\n",
    },
    PositiveCase {
        name: "issue128_loops",
        source: r#"
import java.util.*;

import java.util.function.*;

import java.io.*;

class Main {

    static void t(int x){}

    public static void main(String[] args) throws Exception {

        List<Integer> l=new ArrayList<>();
        l.add(1);
        l.add(null);
        try{
            int s=0;
            for(int x:l) s+=x;
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            for(Integer x:l) System.out.println(x);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            int s=0;
            for(Integer x:l) s+=x;
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            l.forEach(x->{
                int y=x;
            });
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            Supplier<Integer> s=()->null;
            int v=s.get();
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            Function<String,Integer> f=x->null;
            t(f.apply("a"));
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            Integer[] w={null};
            for(int x:w){}
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            Optional<Integer> o=Optional.empty();
            int z=o.orElse(null);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }

    }

}
"#,
        expected_output: "npe\n1\nnull\nno\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\n",
    },
    PositiveCase {
        name: "issue128_order",
        source: r#"
import java.io.*;

class A{
    int f;
    static int sf;
    A(){}
    A(int x){}
    void p(int x){}
    void two(String s,double d){}
    static void s(int x){}
    void v(int... x){}
    void l(long x){}
    void z(boolean b){}
    void c(char c){}
    void i(Integer x){}
    void o(Object x){}
    <T> void g(T x){}
    Integer nul(){
        return null;
    }
    static Integer snul(){
        return null;
    }
}
class B extends A{
    B(Integer n){
        super(n);
    }
    void q(Integer n){
        super.p(n);
    }
}
class D{
    D(Integer n){
        this(n,1);
    }
    D(int a,int b){}
}
record R(int x){}
enum E1{
    X;
    void e(int x){}
}
interface I1{
    void m(int x);
}

class Main {

    static String s(){
        System.out.println("s");
        return "s";
    }
    static double d(int x){
        return x;
    }
    static void u(String a,int b){
        System.out.println(a+b);
    }
    static Integer ok(int x){
        return x;
    }
    static int sum(Integer a,int b){
        return a+b;
    }

    public static void main(String[] args) throws Exception {

        Integer n=null;
        A a=null;
        try{
            new A().two(s(),null==n?d(n):1);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            u(s(),n);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            new A().p(ok(5));
            u("k",ok(6));
            Integer w=7;
            new A().p(w);
            new A(w);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            u("m",n);
        } catch(NullPointerException e){
            System.out.println(e.getClass().getName());
        }
        int r=0;
        Integer[] c={1,2,3};
        for(int i=0;i<3;i++) r+=sum(c[i],i);
        System.out.println(r);

    }

}
"#,
        expected_output: "s\nnpe\ns\nnpe\nk6\nno\njava.lang.NullPointerException\n9\n",
    },
    PositiveCase {
        name: "issue128_sources",
        source: r#"
import java.util.*;

import java.io.*;

class A{
    int f;
    static int sf;
    A(){}
    A(int x){}
    void p(int x){}
    void two(String s,double d){}
    static void s(int x){}
    void v(int... x){}
    void l(long x){}
    void z(boolean b){}
    void c(char c){}
    void i(Integer x){}
    void o(Object x){}
    <T> void g(T x){}
    Integer nul(){
        return null;
    }
    static Integer snul(){
        return null;
    }
}
class B extends A{
    B(Integer n){
        super(n);
    }
    void q(Integer n){
        super.p(n);
    }
}
class D{
    D(Integer n){
        this(n,1);
    }
    D(int a,int b){}
}
record R(int x){}
enum E1{
    X;
    void e(int x){}
}
interface I1{
    void m(int x);
}
class H{
    Integer v;
    static Integer sv;
}
class G<T>{
    T t;
}

class Main {

    public static void main(String[] args) throws Exception {

        A a=new A();
        Map<String,Integer> m=new HashMap<>();
        List<Integer> l=new ArrayList<>();
        l.add(null);
        Integer[] ar={null};
        try{
            a.p(m.get("x"));
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            a.p(l.get(0));
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            a.p(ar[0]);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            a.p(a.nul());
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            a.p(A.snul());
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            a.p((Integer)null);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            a.p(new H().v);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            a.p(new G<Integer>().t);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            a.p(true?ar[0]:ar[0]);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            a.p(H.sv);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }

    }

}
"#,
        expected_output: "npe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\n",
    },
    PositiveCase {
        name: "issue128_traps",
        source: r#"
import java.util.*;

import java.io.*;

class H{
    int f;
    Integer b;
    static int st;
}

class Main {

    public static void main(String[] args) throws Exception {

        Integer n=null;
        Map<String,Integer> m=new HashMap<>();
        try{
            Integer r=true?n:0;
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            int c=m.get("k")+1;
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            m.put("a",m.get("a")+1);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            if(m.get("x")>0){}
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            for(int i=0;i<n;i++){}
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            Integer k=null;
            k+=1;
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            Integer k=null;
            ++k;
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            Long g=null;
            g++;
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            Double g=null;
            g+=1.5;
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            switch(n){
                case 1 -> {}
                default -> {}
            }
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            String s=switch(n){
                case 1 -> "a";
                default -> "b";
            };
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            int[] z=new int[3];
            z[1]=n;
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            double[] z={1.0};
            Double d=null;
            z[0]=d;
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            boolean x=n>1||true;
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            int x=n<<1;
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            long y=(int)n;
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            char ch="abc".charAt(m.get("p"));
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            H h=new H();
            h.f+=n;
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            H h=new H();
            h.b++;
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            H.st+=n;
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            boolean e=n.equals(1);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            int e=n.intValue();
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            boolean e=1==m.get("u");
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            boolean e=n!=2;
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            Integer p=1;
            boolean e=p.equals(n);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            Integer p=1;
            int e=p.compareTo(n);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }

    }

}
"#,
        expected_output: "npe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nno\nnpe\n",
    },
    PositiveCase {
        name: "issue131_arrays_allow_null",
        source: r#"
import java.util.*;

import java.io.*;

class A{
    int[] f={1,2};
    static int[] s={1};
    double[] d={1};
    int[][] g={{1},{2}};
    Integer[] b={1,null};
    static Integer[] sb={null};
    Integer[][] bb={{null}};
    int[] get(){
        return f;
    }
    Integer[] getB(){
        return b;
    }
    static Integer[] sget(){
        return sb;
    }
    void own(Integer n){
        f[0]=n;
    }
    void own2(Integer n){
        this.f[1]=n;
    }
}
record R(int[] a,Integer[] b){}
class G<T>{
    T[] t;
}
interface I2{
    void go(Integer k);
}

class Main {

    public static void main(String[] args) throws Exception {

        Integer n=null;
        A a=new A();
        a.b[0]=n;
        A.sb[0]=n;
        a.bb[0][0]=n;
        a.getB()[0]=n;
        A.sget()[0]=n;
        for(Integer[] r:a.bb) r[0]=n;
        var v=new Integer[1];
        v[0]=n;
        Integer[][] z=new Integer[2][2];
        z[1][0]=n;
        Integer[] c=a.b.clone();
        c[0]=n;
        new R(null,c).b()[0]=n;
        G<Integer> g=new G<>();
        g.t=new Integer[]{1};
        g.t[0]=n;
        Integer[] cp=Arrays.copyOf(a.b,3);
        cp[0]=n;
        Integer[] l=List.of(1).toArray(new Integer[0]);
        l[0]=n;
        Integer x=a.b[0];
        System.out.println(x+""+a.b[0]+A.sb[0]+z[1][0]+c[0]+cp[2]+l[0]+(a.b[0]==null));
        Object[] o=a.b;
        o[0]=n;
        System.out.println(Arrays.toString(a.b)+Arrays.deepToString(z));
        int[] q=a.f;
        q[0]=5;
        a.f[1]=Integer.valueOf(7);
        System.out.println(a.f[0]+a.f[1]);
        for(Integer w:a.b) System.out.print(w);
        System.out.println();
        I2 i=new I2(){
            Integer[] m={1};
            public void go(Integer k){
                m[0]=k;
                a.b[1]=k;
                System.out.println(m[0]);
            }
        };
        i.go(null);
        Runnable run=()->{
            a.b[0]=n;
            Integer[] t={2};
            t[0]=n;
            System.out.println(t[0]);
        };
        run.run();

    }

}
"#,
        expected_output: "nullnullnullnullnullnullnulltrue\n[null, null][[null, null], [null, null]]\n12\nnullnull\nnull\nnull\n",
    },
    PositiveCase {
        name: "issue131_boxed_default",
        source: r#"
import java.util.*;

import java.util.function.*;

import java.io.*;

class Main {

    static Integer nn(){
        return null;
    }

    public static void main(String[] args) throws Exception {

        Integer[] a=new Integer[2];
        System.out.println(a[0]+""+(a[1]==null));
        Boolean[] b=new Boolean[1];
        Double[][] d=new Double[1][2];
        System.out.println(b[0]+Arrays.deepToString(d));
        a[0]=1;
        a[1]=2;
        System.out.println(Arrays.stream(a).mapToInt(x->x).sum()+Arrays.toString(a));
        Integer[][] j=new Integer[2][];
        System.out.println(j[0]==null);
        IntFunction<Integer[]> f=Integer[]::new;
        System.out.println(f.apply(1)[0]);
        Integer[] t=List.of(3,4).toArray(new Integer[0]);
        System.out.println(t[1]);
        Integer[] s=new Integer[]{3,1,2};
        Arrays.sort(s,Comparator.reverseOrder());
        System.out.println(Arrays.toString(s));
        Character[] c=new Character[1];
        c[0]='x';
        System.out.println(c[0]);
        int[] p=new int[1];
        p[0]=a[1];
        System.out.println(p[0]);
        Integer[] h=new Integer[3];
        Arrays.fill(h,0);
        h[1]++;
        h[2]+=5;
        System.out.println(Arrays.asList(h));
        try{
            Integer[] q=new Integer[1];
            q[0]++;
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            Integer[] q=new Integer[1];
            q[0]+=1;
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            int[] q={1};
            q[0]+=a.length>5?1:nn();
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }

    }

}
"#,
        expected_output: "nulltrue\nnull[[null, null]]\n3[1, 2]\ntrue\nnull\n4\n[3, 2, 1]\nx\n2\n[0, 1, 5]\nnpe\nnpe\nnpe\n",
    },
    PositiveCase {
        name: "issue131_load",
        source: r#"
import java.io.*;

class A{
    int[] f={1,2};
    static int[] s={1};
    double[] d={1};
    int[][] g={{1},{2}};
    Integer[] b={1,null};
    static Integer[] sb={null};
    Integer[][] bb={{null}};
    int[] get(){
        return f;
    }
    Integer[] getB(){
        return b;
    }
    static Integer[] sget(){
        return sb;
    }
    void own(Integer n){
        f[0]=n;
    }
    void own2(Integer n){
        this.f[1]=n;
    }
}
record R(int[] a,Integer[] b){}
class G<T>{
    T[] t;
}

class Main {

    static void p(int x){}

    public static void main(String[] args) throws Exception {

        A a=new A();
        try{
            int x=a.b[1];
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            int x=A.sb[0];
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            int x=a.bb[0][0];
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            int x=a.getB()[1];
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            int x=A.sget()[0];
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            p(a.b[1]);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            if(a.b[1]==1){}
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            Integer[][] z={{null}};
            p(z[0][0]);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            for(int x:a.b) System.out.println(x);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            for(Integer[] r:a.bb) p(r[0]);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            var z=new Integer[1];
            p(z[0]);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            a.f[a.b[1]]=1;
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            for(int x:a.bb[0]){}
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            p(new R(null,new Integer[1]).b()[0]);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }

    }

}
"#,
        expected_output: "npe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\n1\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\n",
    },
    PositiveCase {
        name: "issue131_store",
        source: r#"
import java.io.*;

class A{
    int[] f={1,2};
    static int[] s={1};
    double[] d={1};
    int[][] g={{1},{2}};
    Integer[] b={1,null};
    static Integer[] sb={null};
    Integer[][] bb={{null}};
    int[] get(){
        return f;
    }
    Integer[] getB(){
        return b;
    }
    static Integer[] sget(){
        return sb;
    }
    void own(Integer n){
        f[0]=n;
    }
    void own2(Integer n){
        this.f[1]=n;
    }
}
record R(int[] a,Integer[] b){}
class G<T>{
    T[] t;
}

class Main {

    public static void main(String[] args) throws Exception {

        Integer n=null;
        Double x=null;
        A a=new A();
        try{
            a.f[0]=n;
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            a.own(n);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            a.own2(n);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            A.s[0]=n;
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            a.d[0]=x;
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            a.g[0][0]=n;
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            a.get()[0]=n;
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            int[][] z=new int[2][2];
            z[1][1]=n;
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            double[] z={1};
            z[0]=x;
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            long[] z={1};
            z[0]=n;
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            for(int[] r:a.g) r[0]=n;
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            var z=new int[2];
            z[0]=n;
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            new R(new int[1],null).a()[0]=n;
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            int[] z=a.f.clone();
            z[0]=n;
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            int[][] z=a.g;
            z[0][0]=n;
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            boolean[] z=new boolean[1];
            Boolean q=null;
            z[0]=q;
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            char[] z={1};
            Character q=null;
            z[0]=q;
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        System.out.println(a.f[0]+""+a.f[1]+a.g[0][0]+A.s[0]);

    }

}
"#,
        expected_output: "npe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\n1211\n",
    },
    PositiveCase {
        name: "issue130_downstream",
        source: r#"
import java.util.*;

import java.util.stream.*;

import java.io.*;

record P2(Integer v){}

class Main {

    public static void main(String[] args) throws Exception {

        try{
            Stream.of(new P2(null)).collect(Collectors.groupingBy(p->1,Collectors.summingInt(P2::v)));
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            Stream.of(new P2(null)).collect(Collectors.groupingBy(p->1,Collectors.averagingInt(p->p.v())));
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            new ArrayList<>(List.of(new P2(null),new P2(2))).sort(Comparator.comparingInt(P2::v));
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            Stream.of(new P2(null)).collect(Collectors.summarizingInt(P2::v));
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        System.out.println(Stream.of(new P2(3),new P2(4)).collect(Collectors.groupingBy(p->p.v()%2,Collectors.summingInt(P2::v))));
        System.out.println(Stream.of(new P2(3),new P2(1)).sorted(Comparator.comparingInt(P2::v).reversed()).map(P2::v).toList());

    }

}
"#,
        expected_output: "npe\nnpe\nnpe\nnpe\n{0=4, 1=3}\n[3, 1]\n",
    },
    PositiveCase {
        name: "issue130_functions",
        source: r#"
import java.util.*;

import java.util.function.*;

import java.io.*;

interface Op{
    int go(int a,int b);
}
class W{
    static Integer nul(int a,int b){
        return null;
    }
    Integer sz(){
        return null;
    }
}

class Main {

    static void use(Op o){
        o.go(1,1);
    }

    public static void main(String[] args) throws Exception {

        Integer n=null;
        Boolean b=null;
        Double d=null;
        try{
            ToIntFunction<String> f=s->n;
            f.applyAsInt("a");
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            ToDoubleFunction<String> f=s->d;
            f.applyAsDouble("a");
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            ToLongFunction<String> f=s->{
                Long q=null;
                return q;
            };
            f.applyAsLong("a");
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            Predicate<String> f=s->b;
            f.test("a");
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            BiPredicate<String,String> f=(s,t)->b;
            f.test("a","b");
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            IntUnaryOperator f=i->n;
            f.applyAsInt(1);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            IntBinaryOperator f=(i,j)->n;
            f.applyAsInt(1,2);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            IntPredicate f=i->b;
            f.test(1);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            IntSupplier f=()->n;
            f.getAsInt();
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            BooleanSupplier f=()->b;
            f.getAsBoolean();
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            ToIntFunction<Integer> f=x->x;
            f.applyAsInt(null);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            Op f=(x,y)->n;
            f.go(1,2);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            Op f=(x,y)->{
                if(x>0) return n;
                return 1;
            };
            f.go(1,2);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            use((x,y)->n);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            ToIntBiFunction<String,String> f=(p,q)->n;
            f.applyAsInt("","");
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            Op f=W::nul;
            f.go(1,2);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            Comparator<String> f=(p,q)->n;
            f.compare("a","b");
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            ToIntFunction<W> f=W::sz;
            f.applyAsInt(new W());
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            DoubleUnaryOperator f=x->d;
            f.applyAsDouble(1);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            IntFunction<Integer> f=x->n;
            int r=f.apply(1);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }

    }

}
"#,
        expected_output: "npe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\n",
    },
    PositiveCase {
        name: "issue130_lambdas_allow_null",
        source: r#"
import java.util.*;

import java.util.function.*;

import java.util.stream.*;

import java.io.*;

interface Op{
    Integer go(int a);
}
interface Gen<T>{
    T make();
}

class Main {

    public static void main(String[] args) throws Exception {

        Integer n=null;
        Boolean b=null;
        Map<String,Integer> m=new HashMap<>();
        Function<String,Integer> f=s->n;
        System.out.println(f.apply("a"));
        Supplier<Integer> s=()->n;
        System.out.println(s.get());
        BiFunction<Integer,Integer,Integer> g=(x,y)->n;
        System.out.println(g.apply(1,2));
        UnaryOperator<Integer> u=x->x;
        System.out.println(u.apply(null));
        BinaryOperator<Integer> bo=(x,y)->null;
        System.out.println(bo.apply(1,2));
        IntFunction<Integer> i=x->n;
        System.out.println(i.apply(1));
        Op o=(x)->n;
        System.out.println(o.go(1));
        Op o2=x->{
            return n;
        };
        System.out.println(o2.go(1));
        Gen<Integer> ge=()->n;
        System.out.println(ge.make());
        System.out.println(Stream.of("a","b").map(k->m.get(k)).map(String::valueOf).toList());
        Function<String,Boolean> fb=k->b;
        System.out.println(fb.apply("a"));
        java.util.concurrent.Callable<Integer> c=()->n;
        System.out.println(c.call());
        System.out.println(Stream.of(1,2).mapToInt(x->x).sum()+Stream.of("aa").mapToInt(String::length).sum());
        System.out.println(IntStream.range(0,3).mapToObj(x->n).map(String::valueOf).toList());
        System.out.println(IntStream.of(1,2).boxed().map(x->m.get("q")).filter(Objects::isNull).count());
        System.out.println(Optional.of(1).map(x->n).isPresent());
        m.computeIfAbsent("k",k->n);
        System.out.println(m);
        Runnable r=()->m.get("a");
        r.run();
        Consumer<Integer> co=x->System.out.println(x);
        co.accept(n);
        ToIntFunction<String> outer=k->{
            Supplier<Integer> in=()->n;
            return in.get()==null?1:2;
        };
        System.out.println(outer.applyAsInt(""));
        System.out.println(Stream.of("x").mapToInt(k->{
            Function<String,Integer> in=z->n;
            return in.apply(k)==null?3:4;
        }).sum());

    }

}
"#,
        expected_output: "null\nnull\nnull\nnull\nnull\nnull\nnull\nnull\nnull\n[null, null]\nnull\nnull\n5\n[null, null, null]\n2\nfalse\n{}\nnull\n1\n3\n",
    },
    PositiveCase {
        name: "issue130_streams",
        source: r#"
import java.util.*;

import java.util.stream.*;

import java.io.*;

record P2(Integer v){}

class Main {

    public static void main(String[] args) throws Exception {

        List<Integer> l=new ArrayList<>();
        l.add(1);
        l.add(null);
        Map<String,Integer> m=new HashMap<>();
        Boolean b=null;
        try{
            l.stream().mapToInt(x->x).sum();
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            l.stream().mapToInt(Integer::intValue).sum();
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            l.stream().mapToDouble(x->x).sum();
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            l.stream().mapToLong(x->x).sum();
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            Stream.of("a").mapToInt(k->m.get(k)).sum();
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            Stream.of("a").mapToInt(m::get).sum();
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            Stream.of("a").mapToInt(k->{
                return m.get(k);
            }).sum();
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            Stream.of(new P2(null)).mapToInt(P2::v).sum();
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            Stream.of("a").filter(k->b).toList();
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            Stream.of("a").anyMatch(k->b);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            Stream.of(new P2(null)).collect(Collectors.summingInt(P2::v));
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            Stream.of(new P2(null),new P2(1)).sorted(Comparator.comparingInt(P2::v)).toList();
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            Stream.of(new P2(null)).collect(Collectors.averagingInt(p->p.v()));
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            IntStream.range(0,2).map(i->m.get("z")).sum();
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            l.removeIf(x->b);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            Stream.of(1).collect(Collectors.partitioningBy(x->b));
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            Stream.of(new P2(null)).mapToInt(p->p.v()).max();
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            Stream.of(new P2(null)).mapToInt(P2::v).forEach(System.out::println);
            System.out.println("no");
        } catch(NullPointerException e){
            System.out.println("npe");
        }

    }

}
"#,
        expected_output: "npe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\nnpe\n",
    },
    PositiveCase {
        name: "issue133_constants",
        source: r#"
import java.io.*;

class D{
    static final int K=5;
    static final String S="s"+K;
    static final double M=K*2.5;
    static final long L=1L<<40;
    static final char C='c';
    static final int X=-K%3;
    static final Integer B=6;
    static{
        System.out.println("sD");
    }
}
interface I{
    int V=3;
    Object o=pr();
    static Object pr(){
        System.out.println("I init");
        return 1;
    }
}
class A{
    static final int N=10;
    static final int Z=f();
    static int c=Z+N;
    static int f(){
        System.out.println("A init");
        return 1;
    }
}
enum E1{
    P;
    static final int Q=4;
}

class Main {

    public static void main(String[] args) throws Exception {

        System.out.println(D.K);

        System.out.println(D.S+D.M+D.L+D.C+D.X);

        final int k=D.K;
        System.out.println(k);

        switch(5){
            case D.K: System.out.println("five");

        }
        System.out.println(D.B);

        System.out.println(I.V);

        System.out.println(A.N+A.c);

        System.out.println(E1.Q);

    }

}
"#,
        expected_output: "5\ns512.51099511627776c-2\n5\nfive\nsD\n6\n3\nA init\n21\n4\n",
    },
    PositiveCase {
        name: "issue133_double_equals",
        source: r#"
import java.util.*;

import java.io.*;

record R(double d){}

class Main {

    public static void main(String[] args) throws Exception {

        Double a=0.0,b=-0.0,n=Double.NaN;
        Object x=n;
        System.out.println(a.equals(b)+" "+n.equals(Double.NaN)+" "+x.equals(Double.NaN)+(0.0==-0.0)+(Double.NaN==Double.NaN));

        System.out.println(Objects.equals(0.0,-0.0)+" "+Objects.equals(1.5,1.5));

        System.out.println(List.of(Double.NaN).contains(Double.NaN)+" "+new HashSet<>(List.of(Double.NaN)).contains(Double.NaN)+List.of(0.0).indexOf(-0.0));

        System.out.println(new R(Double.NaN).equals(new R(Double.NaN))+" "+new R(0.0).equals(new R(-0.0)));

        Float f=Float.NaN;
        System.out.println(f.equals(Float.NaN)+" "+Arrays.equals(new double[]{Double.NaN},new double[]{Double.NaN}));

        double p=0.0;
        System.out.println(p==-0.0);

    }

}
"#,
        expected_output: "false true truetruefalse\nfalse true\ntrue true-1\ntrue false\ntrue true\ntrue\n",
    },
    PositiveCase {
        name: "issue133_local_field",
        source: r#"
import java.util.function.*;

import java.io.*;

class Outer{
    int n=10;
}

class Main {

    public static void main(String[] args) throws Exception {

        int i=3;
        String t="s";
        int[] a={1};
        Outer v=new Outer();
        class L{
            int q=i;
            int z=a[0];
            String w=t+"!";
            int n=v.n;
            int k;
            L(){
                k=q+i;
            }
            int g(){
                return i+q;
            }
        }
        System.out.println(new L().q+new L().w+new L().z+new L().n+new L().g()+new L().k);

        class M extends L{
            int r=i*2;
            int s=q;
        }
        System.out.println(new M().r+" "+new M().s);

        record R(int c){}
        for(int j=0;j<2;j++){
            int h=j;
            class N{
                int p=h;
                Supplier<Integer> u=()->p+h;
            }
            System.out.println(new N().p+" "+new N().u.get());

        }

    }

}
"#,
        expected_output: "3s!11066\n6 3\n0 0\n1 2\n",
    },
    PositiveCase {
        name: "issue133_local_inherit",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        int i=3;
        String s="z";
        class L{
            int f=i;
            int g(){
                return i+f;
            }
        }
        class M extends L{
            int r=5;
            int h(){
                return r+g()+s.length();
            }
        }
        class N extends M{
            int y=i*7;
            int k(){
                return y+h();
            }
        }
        System.out.println(new M().h()+" "+new N().k());

        L x=new L(){
            int w=9;
            int g(){
                return super.g()+w+i;
            }
        };
        System.out.println(x.g());

        L z=new N(){
            int g(){
                return super.g()*100;
            }
        };
        System.out.println(z.g()+" "+((N)z).k());

    }

}
"#,
        expected_output: "12 33\n18\n600 627\n",
    },
    PositiveCase {
        name: "issue133_mref_primitive",
        source: r#"
import java.util.*;

import java.util.function.*;

import java.util.stream.*;

import java.io.*;

interface Op{
    void go(int x);
}
interface Op2{
    void go(Integer x);
}
interface OpT<T>{
    void go(T x);
}
class A{
    void g(int x){
        System.out.println("int");
    }
    void g(Integer x){
        System.out.println("Integer");
    }
    String h(int x){
        return "hi";
    }
    String h(Integer x){
        return "hI";
    }
}

class Main {

    public static void main(String[] args) throws Exception {

        A a=new A();
        IntConsumer i=a::g;
        i.accept(1);
        Consumer<Integer> c=a::g;
        c.accept(2);
        IntConsumer j=x->a.g(x);
        j.accept(3);
        Op p=a::g;
        p.go(4);
        Op2 q=a::g;
        q.go(5);
        OpT<Integer> r=a::g;
        r.go(6);
        IntStream.range(0,1).forEach(a::g);
        List.of(1).forEach(a::g);
        IntStream.of(1).boxed().forEach(a::g);
        IntFunction<String> f=a::h;
        System.out.println(f.apply(1));
        Function<Integer,String> k=a::h;
        System.out.println(k.apply(1));
        IntStream.of(5).filter(x->x>1).mapToObj(a::h).forEach(System.out::println);
        Consumer<Integer> n=x->System.out.println(x==null);
        n.accept(null);
        LongUnaryOperator l=x->x+1;
        System.out.println(l.applyAsLong(4));
        System.out.println(IntStream.range(0,4).reduce(0,(x,y)->x+y));

    }

}
"#,
        expected_output: "int\nInteger\nint\nint\nInteger\nInteger\nint\nInteger\nInteger\nhi\nhI\nhi\ntrue\n5\n6\n",
    },
    PositiveCase {
        name: "issue133_number",
        source: r#"
import java.util.*;

import java.util.stream.*;

import java.io.*;

class Main {

    static double s1(List<? extends Number> l){
        double s=0;
        for(Number n:l) s+=n.doubleValue();
        return s;
    }

    public static void main(String[] args) throws Exception {

        Number a=3L,b=1,d=2.7,f=1.5f;
        System.out.println(a.doubleValue()+" "+b.doubleValue()+" "+d.intValue()+" "+f.doubleValue()+" "+a.intValue()+" "+a.longValue()+" "+b.longValue()+" "+d.longValue()+" "+a.floatValue()+" "+f.floatValue()+" "+f.intValue());

        for(Number n:List.of(1,2.5,3L)) System.out.println(n.doubleValue()+" "+n);

        System.out.println(s1(List.of(3L))+s1(List.of(1,2.5)));

        Object x=3L;
        Number n=(Number)x;
        System.out.println(n.doubleValue()+0.5);

        Long y=4L;
        Number m=y;
        System.out.println(m.doubleValue()/8);

        System.out.println(Long.valueOf(5).doubleValue()+Long.valueOf(1L<<33).intValue());

        Integer i=7;
        long w=i.longValue();
        System.out.println(w*1000000000+" "+i.doubleValue()/2);

        Double q=1e10;
        System.out.println(q.longValue()+" "+q.intValue());

        System.out.println(Stream.of(1L,2L).mapToDouble(Number::doubleValue).sum());

        Number z=null;
        try{
            z.doubleValue();
        }catch(NullPointerException e){
            System.out.println("npe");
        }

    }

}
"#,
        expected_output: "3.0 1.0 2 1.5 3 3 1 2 3.0 1.5 1\n1.0 1\n2.5 2.5\n3.0 3\n6.5\n3.5\n0.5\n5.0\n7000000000 3.5\n10000000000 2147483647\n3.0\nnpe\n",
    },
    PositiveCase {
        name: "issue133_numeric_value",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        System.out.println(Character.getNumericValue('a')+" "+Character.getNumericValue('Z')+" "+Character.getNumericValue('7')+" "+Character.getNumericValue('-'));

    }

}
"#,
        expected_output: "10 35 7 -1\n",
    },
    PositiveCase {
        name: "issue134_api_more",
        source: r#"
import java.io.*;

import java.math.*;

class Main {

    public static void main(String[] args) throws Exception {

        StringBuilder b=new StringBuilder("q");
        System.out.println(b.repeat("ab",2).repeat('x',3).repeat("z",0));

        try{
            b.repeat("a",-1);
        }catch(IllegalArgumentException e){
            System.out.println(e.getMessage());
        }
        System.out.println(BigInteger.TWO.pow(100).bitLength()+" "+BigInteger.valueOf(-8).bitLength()+" "+BigInteger.ZERO.bitLength()+" "+BigInteger.valueOf(255).bitCount()+" "+BigInteger.valueOf(-1).bitLength()+" "+BigInteger.valueOf(-8).bitCount());

        System.out.println(BigInteger.TWO.pow(40).longValue()+1);

        System.out.println(Character.toChars(97)[0]+""+Character.toChars(0x1F600).length+new String(Character.toChars(66)));

        System.out.println(new BigDecimal("12345678901.5").longValue());

    }

}
"#,
        expected_output: "qababxxx\ncount is negative: -1\n101 3 0 8 0 3\n1099511627777\na2B\n12345678901\n",
    },
    PositiveCase {
        name: "issue134_assert",
        source: r#"
import java.io.*;

class Main {

    static boolean check(){
        System.out.println("called");
        return true;
    }
    static int f(int n){
        assert n>10;
        return n;
    }

    public static void main(String[] args) throws Exception {

        int x=2;
        assert x>1;
        assert x>1:"msg";
        assert(x>5);
        assert x>5:"no "+x;
        assert check():check();
        if(x>1) assert false;
        System.out.println("k");

        System.out.println(f(3));

    }

}
"#,
        expected_output: "k\n3\n",
    },
    PositiveCase {
        name: "issue134_clone_covariant",
        source: r#"
import java.io.*;

class D implements Cloneable{
    int[] v={1};
    int k=1;
    @Override public D clone(){
        try{
            return (D)super.clone();
        }catch(CloneNotSupportedException e){
            throw new AssertionError(e);
        }
    }
}
class E1 implements Cloneable{
    int z;
    @Override protected Object clone() throws CloneNotSupportedException{
        return super.clone();
    }
    E1 copy(){
        try{
            return (E1)clone();
        }catch(CloneNotSupportedException e){
            return null;
        }
    }
}

class Main {

    public static void main(String[] args) throws Exception {

        D a=new D();
        D b=a.clone();
        b.v[0]=9;
        b.k=2;
        System.out.println(a.v[0]+""+a.k+b.k);

        E1 e=new E1();
        e.z=7;
        E1 g=e.copy();
        System.out.println(g.z+" "+(g!=e));

    }

}
"#,
        expected_output: "912\n7 true\n",
    },
    PositiveCase {
        name: "issue134_collections_more",
        source: r#"
import java.util.*;

import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        List<Integer> l=new ArrayList<>(List.of(1,2,3,8,9,8));
        System.out.println(Collections.replaceAll(l,8,0)+""+l+Collections.replaceAll(l,77,0));

        System.out.println(Collections.indexOfSubList(l,List.of(0,9))+" "+Collections.lastIndexOfSubList(l,List.of(0))+" "+Collections.indexOfSubList(l,List.of(9,1)));

        Map<String,Integer> m=Collections.singletonMap("a",1);
        System.out.println(m.get("a")+1+""+m);

        try{
            m.put("b",1);
        }catch(UnsupportedOperationException e){
            System.out.println("uoe");
        }
        Iterator<Integer> it=l.iterator();
        it.next();
        it.forEachRemaining(x->System.out.print(x*2+" "));
        System.out.println(it.hasNext());

        List.of("a","b").iterator().forEachRemaining(s->System.out.print(s.length()));
        System.out.println("");

    }

}
"#,
        expected_output: "true[1, 2, 3, 0, 9, 0]false\n3 5 -1\n2{a=1}\nuoe\n4 6 0 18 0 false\n11\n",
    },
    PositiveCase {
        name: "issue134_escape_s",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        System.out.println("a\sb|");

        System.out.println('\s'+"|");

        System.out.println("\s\t|".length());

    }

}
"#,
        expected_output: "a b|\n |\n3\n",
    },
    PositiveCase {
        name: "issue134_map_entry_ops",
        source: r#"
import java.util.*;

import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        Map<String,Integer> m=new HashMap<>(Map.of("a",1,"b",2));
        System.out.println(m.remove("a",9)+" "+m.remove("a",1)+" "+m.remove("zz",1)+m);

        System.out.println(m.replace("b",3,4)+" "+m.replace("b",2,5)+m);

        m.put("n",null);
        System.out.println(m.remove("n",null)+" "+m);

        try{
            Map.of("a",1).remove("a",1);
        }catch(UnsupportedOperationException e){
            System.out.println("uoe");
        }
        Map<Integer,Integer> t=new TreeMap<>(Map.of(1,1000));
        int v=1000;
        System.out.println(t.remove(1,v)+""+t);

        boolean b=m.remove("b",5);
        System.out.println(b);

    }

}
"#,
        expected_output: "false true false{b=2}\nfalse true{b=5}\ntrue {b=5}\nuoe\ntrue{}\ntrue\n",
    },
    PositiveCase {
        name: "issue134_regex_more",
        source: r##"
import java.util.*;

import java.util.stream.*;

import java.io.*;

import java.util.regex.*;

class Main {

    public static void main(String[] args) throws Exception {

        System.out.println(Pattern.compile(",").splitAsStream("a,b,c").map(String::toUpperCase).toList());

        System.out.println(Pattern.compile("\\d+").matcher("a1b22c").replaceAll(r->"<"+Integer.parseInt(r.group())*2+">"));

        System.out.println(Pattern.compile("(\\w)(\\d)").matcher("a1b2").replaceAll(r->"$2"+r.group(1).toUpperCase()));

        System.out.println(Pattern.compile("\\d").matcher("a1b2").replaceFirst(r->"#"+r.start()));

        System.out.println(Pattern.compile("[a-z]+").matcher("ab 12 cd").results().map(MatchResult::group).toList());

        System.out.println(Pattern.compile("x*").matcher("axb").replaceAll(r->"-"));

        for(MatchResult r:Pattern.compile("\\d").matcher("5 6").results().toList()) System.out.println(r.group()+"@"+r.start());

    }

}
"##,
        expected_output: "[A, B, C]\na<2>b<44>c\n1A2B\na#1b2\n[ab, cd]\n-a--b-\n5@0\n6@2\n",
    },
    PositiveCase {
        name: "issue134_sb_out_of_range",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        StringBuilder b=new StringBuilder("abc");
        try{
            b.insert(50,"x");
        }catch(StringIndexOutOfBoundsException e){
            System.out.println(e.getMessage());
        }
        try{
            b.deleteCharAt(9);
        }catch(StringIndexOutOfBoundsException e){
            System.out.println(e.getMessage());
        }
        try{
            b.setCharAt(3,(char)65);
        }catch(StringIndexOutOfBoundsException e){
            System.out.println("set");
        }
        try{
            b.replace(5,6,"z");
        }catch(StringIndexOutOfBoundsException e){
            System.out.println(e.getMessage());
        }
        try{
            b.delete(4,5);
        }catch(StringIndexOutOfBoundsException e){
            System.out.println("del");
        }
        System.out.println(b);

    }

}
"#,
        expected_output: "Range [50, 3) out of bounds for length 3\nIndex 9 out of bounds for length 3\nset\nRange [5, 3) out of bounds for length 3\ndel\nabc\n",
    },
    PositiveCase {
        name: "issue134_sequenced",
        source: r#"
import java.util.*;

import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        SequencedCollection<Integer> s=new LinkedHashSet<>(List.of(1,2,3));
        System.out.println(s.reversed()+" "+s.getFirst()+s.getLast()+s.removeFirst()+s+s.size());

        SequencedCollection<String> l=new ArrayList<>(List.of("a","b"));
        System.out.println(l.getLast()+l.reversed());

        LinkedHashMap<String,Integer> m=new LinkedHashMap<>();
        m.put("a",1);
        m.put("b",2);
        m.putFirst("z",0);
        m.putFirst("b",5);
        m.putLast("a",9);
        System.out.println(m+" "+m.firstEntry()+m.lastEntry()+m.reversed());

        System.out.println(new TreeMap<>(Map.of(1,"x",2,"y")).reversed());

        LinkedHashSet<Integer> h=new LinkedHashSet<>(List.of(4,5));
        System.out.println(h.reversed()+" "+h.getFirst()+h.removeLast()+h);

        System.out.println(new TreeSet<>(Set.of(3,1)).reversed());

        try{
            new LinkedHashSet<Integer>().getFirst();
        }catch(NoSuchElementException e){
            System.out.println("nse");
        }

    }

}
"#,
        expected_output: "[3, 2, 1] 131[2, 3]2\nb[b, a]\n{b=5, z=0, a=9} b=5a=9{a=9, z=0, b=5}\n{2=y, 1=x}\n[5, 4] 45[4]\n[3, 1]\nnse\n",
    },
    PositiveCase {
        name: "issue134_stream_find_primitive",
        source: r#"
import java.util.*;

import java.util.stream.*;

import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        System.out.println(IntStream.of(3,1).filter(x->x>1).findFirst()+" "+IntStream.of(3).findAny()+LongStream.of(4).findFirst()+DoubleStream.of(1.5).findAny()+IntStream.empty().findFirst());

        System.out.println(IntStream.of(3).findFirst().getAsInt()+IntStream.range(0,5).filter(x->x>9).findFirst().orElse(-1));

        OptionalInt a=IntStream.of(8).findAny();
        if(a.isPresent()) System.out.println(a.getAsInt());

        IntStream.of(8).findFirst().ifPresent(x->System.out.println(x+1));
        String s="hello";
        int i=IntStream.range(0,s.length()).filter(k->s.charAt(k)=='l').findFirst().orElse(-1);
        System.out.println(i);

        Optional<Integer> b=IntStream.of(5).boxed().findFirst();
        System.out.println(b.get()+""+b);

    }

}
"#,
        expected_output: "OptionalInt[3] OptionalInt[3]OptionalLong[4]OptionalDouble[1.5]OptionalInt.empty\n2\n8\n9\n2\n5Optional[5]\n",
    },
    PositiveCase {
        name: "issue134_streams_more",
        source: r#"
import java.util.*;

import java.util.stream.*;

import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        System.out.println(LongStream.rangeClosed(1,20).reduce(1,(a,b)->a*b));

        System.out.println(LongStream.range(0,3).sum()+" "+LongStream.range(5,1).count()+LongStream.empty().sum());

        System.out.println(IntStream.range(0,3).asLongStream().max()+" "+IntStream.of(1,2).asDoubleStream().boxed().toList()+LongStream.of(4).asDoubleStream().sum());

        System.out.println(Stream.ofNullable(null).count()+" "+Stream.ofNullable("a").toList());

        String s=null;
        System.out.println(Stream.ofNullable(s).map(String::length).toList());

        System.out.println(IntStream.range(0,200000).count()+" "+IntStream.range(0,150000).count());

        System.out.println(LongStream.rangeClosed(1,3).mapToObj(x->"n"+x).toList());

        System.out.println(IntStream.rangeClosed(Integer.MAX_VALUE-1,Integer.MAX_VALUE).count());

    }

}
"#,
        expected_output: "2432902008176640000\n3 00\nOptionalLong[2] [1.0, 2.0]4.0\n0 [a]\n[]\n200000 150000\n[n1, n2, n3]\n2\n",
    },
    PositiveCase {
        name: "issue134_super_object",
        source: r#"
import java.io.*;

class F{
    final int v;
    int w=5;
    F(int x){
        int y=x*2;
        if(y<0) throw new IllegalArgumentException();
        super();
        this.v=y+w;
    }
    F(){
        super();
        v=1;
    }
}
class B{
    int b;
    B(int b){
        this.b=b;
        System.out.println("B"+b);
    }
}
class G extends B{
    int f=pr("field");
    int r;
    G(int n){
        int a=n;
        int c=a+1;
        System.out.println("before");
        super(a+c);
        r=a*c+f;
    }
    static int pr(String s){
        System.out.println(s);
        int q=100;
        return q;
    }
    public String toString(){
        return b+" "+r;
    }
}
class H extends B{
    H(){
        int k=1;
        int m=2;
        this(k+m,"x");
        System.out.println("H");
    }
    H(int a,String s){
        super(a);
    }
}

class Main {

    public static void main(String[] args) throws Exception {

        System.out.println(new F(3).v);
        System.out.println(new G(4));
        new H();

    }

}
"#,
        expected_output: "11\nbefore\nB9\nfield\n9 120\nB3\nH\n",
    },
    PositiveCase {
        name: "issue134_wildcard_lambda",
        source: r#"
import java.util.*;

import java.util.function.*;

import java.io.*;

record Pair<A,B>(A a,B b){
    static <X,Y> Pair<X,Y> of(X x,Y y){
        return new Pair<>(x,y);
    }
    <C> Pair<A,C> map(Function<? super B,? extends C> f){
        return new Pair<>(a,f.apply(b));
    }
}
class Animal{
    String name(){
        return "n";
    }
}
class Dog extends Animal{
    String bark(){
        return "wan";
    }
}

class Main {

    static <T,R> List<R> conv(List<? extends T> l,Function<? super T,? extends R> f){
        List<R> r=new ArrayList<>();
        for(T t:l) r.add(f.apply(t));
        return r;
    }
    static <T> List<T> keep(List<T> l,Predicate<? super T> p){
        List<T> r=new ArrayList<>();
        for(T t:l) if(p.test(t)) r.add(t);
        return r;
    }
    static <T> void each(List<T> l,Consumer<? super T> c){
        for(T t:l) c.accept(t);
    }
    static <T> T best(List<T> l,Comparator<? super T> c){
        T b=l.get(0);
        for(T t:l) if(c.compare(t,b)>0) b=t;
        return b;
    }
    static void plain(Consumer<? super String> c){
        c.accept("four");
    }
    static <T,A> A fold(List<T> l,A z,BiFunction<? super A,? super T,? extends A> f){
        A a=z;
        for(T t:l) a=f.apply(a,t);
        return a;
    }

    public static void main(String[] args) throws Exception {

        Pair<String,Integer> p=Pair.of("k",1);
        System.out.println(p.map(v->v+0.5).b());

        Pair<String,Integer> q=p.map(v->v*2);
        System.out.println(q.b());

        System.out.println(p.map(v->"s"+v).b().length());

        System.out.println(conv(List.of(1,2,3),x->x*x));

        System.out.println(keep(List.of("a","bbb"),s->s.length()>1));

        each(List.of("p","q"),s->System.out.print(s.toUpperCase()));
        System.out.println("");

        System.out.println(best(List.of("aa","b"),(a,b)->a.length()-b.length()));

        System.out.println(best(List.of(new Dog(),new Dog()),Comparator.comparing(Animal::name)).bark());

        Predicate<Object> any=x->true;
        System.out.println(keep(List.of("z"),any));

        plain(s->System.out.println(s.length()));
        System.out.println(conv(List.of("a"),String::length));

        Comparator<Animal> ca=(a,b)->0;
        Dog d=best(List.of(new Dog()),ca);
        System.out.println(d.bark());

        System.out.println(fold(List.of(1,2,3),0,(a,b)->a+b));

    }

}
"#,
        expected_output: "1.5\n2\n2\n[1, 4, 9]\n[bbb]\nPQ\naa\nwan\n[z]\n4\n[1]\nwan\n6\n",
    },
    PositiveCase {
        name: "issue135_generic_args",
        source: r#"
import java.util.*;

import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        List<Object> a=new ArrayList<Object>();
        a.add(1);
        List<?> b=new ArrayList<String>();
        List<? extends Object> d=new ArrayList<String>(List.of("x"));
        List<Object> e=new ArrayList<>(List.of("p","q"));
        List<Object> f=new ArrayList();
        Map<String,Object> m=new HashMap<String,Object>();
        Map<?,?> g=new HashMap<String,Integer>();
        Map<String,?> h=new TreeMap<String,Integer>();
        List<? super Integer> i=new ArrayList<Object>();
        List<List<Object>> j=new ArrayList<List<Object>>();
        Collection<Object> k=new HashSet<Object>();
        Set<Object> l=new TreeSet<Object>();
        List<Number> n=new ArrayList<Number>();
        n.add(1);
        List<Map.Entry<String,Integer>> q=new ArrayList<Map.Entry<String,Integer>>();
        System.out.println(a+""+b+d+e+f+m+g+h+i+j+k+l+n+q);

    }

}
"#,
        expected_output: "[1][][x][p, q][]{}{}{}[][][][][1][]\n",
    },
    PositiveCase {
        name: "issue135_inner_from_anon",
        source: r#"
import java.util.*;

import java.io.*;

class Oa{
    int g=5;
    class Mi{
        int m=9;
        int s(){
            return m+g;
        }
        class De{
            int t(){
                return s()+1;
            }
            De same(){
                return new De();
            }
            Mi up(){
                return new Mi();
            }
        }
    }
    class Sub extends Mi{
        int s(){
            return super.s()*2;
        }
    }
    void run(){
        new Object(){
            void f(){
                System.out.println(new Mi().s()+new Sub().s());
                Runnable r=()->System.out.println(new Mi().s());
                r.run();
            }
        }.f();
        System.out.println(new Mi().new De().same().up().s());
        Comparator<Integer> c=new Comparator<>(){
            public int compare(Integer a,Integer b){
                return new Mi().s()+a-b;
            }
        };
        System.out.println(c.compare(3,1));
        class Lo{
            int z(){
                return new Mi().s()+g;
            }
        }
        System.out.println(new Lo().z());
    }
}

class Main {

    int g=5;
    class Mine{
        int s(){
            return g;
        }
    }
    void go(){
        new Object(){
            void f(){
                System.out.println(new Mine().s());
            }
        }.f();
    }

    public static void main(String[] args) throws Exception {

        new Main().go();
        new Oa().run();

    }

}
"#,
        expected_output: "5\n42\n14\n14\n16\n19\n",
    },
    PositiveCase {
        name: "issue135_inner_with_outer",
        source: r#"
import java.util.function.*;

import java.io.*;

class Outer{
    int k=2;
    class In{
        int v(){
            return k;
        }
        class Deep{
            int w(){
                return k+1;
            }
        }
        Deep dp(){
            return new Deep();
        }
        In again(){
            return new In();
        }
    }
    static class St{
        int z=1;
        In viaOuter(Outer o){
            return o.new In();
        }
    }
    In mk(){
        return new Outer.In();
    }
    In lam(){
        java.util.function.Supplier<In> s=()->new In();
        java.util.function.Supplier<In> t=In::new;
        return s.get().again();
    }
    static In stat(Outer o){
        return o.new In();
    }
}

class Main {

    class Mine{
        int m=9;
    }
    void go(){
        System.out.println(new Mine().m);
        Runnable r=()->System.out.println(new Mine().m);
        r.run();
        new Object(){
            void f(){
                System.out.println(new Mine().m);
            }
        }.f();
    }

    public static void main(String[] args) throws Exception {

        Outer u=new Outer();
        Outer.In a=u.new In();
        Outer.In b=u.mk();
        Outer.In d=new Outer().new In();
        System.out.println(a.v()+b.v()+d.v()+new Outer.St().z+u.lam().v()+Outer.stat(u).v());

        new Main().go();
        class Loc{
            int q=4;
        }
        System.out.println(new Loc().q);

    }

}
"#,
        expected_output: "11\n9\n9\n9\n4\n",
    },
    PositiveCase {
        name: "issue135_number_big",
        source: r#"
import java.util.*;

import java.util.stream.*;

import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        Number[] ns={new java.math.BigDecimal("12.75"),java.math.BigInteger.TWO.pow(40),7,2.5f};
        double s=0;
        for(Number n:ns){
            s+=n.doubleValue();
            System.out.println(n.intValue()+" "+n.longValue()+" "+n.floatValue()+" "+n.doubleValue());
        }
        System.out.println(s);
        String q="abc";
        System.out.println(q.toString()+q.toString().length());
        CharSequence cs="xyz";
        System.out.println(cs.toString().toUpperCase());
        String nu=null;
        try{
            nu.toString();
        }catch(NullPointerException e){
            System.out.println("npe");
        }
        System.out.println(Stream.of("a","b").map(String::toString).toList());

    }

}
"#,
        expected_output: "12 12 12.75 12.75\n0 1099511627776 1.0995116E12 1.099511627776E12\n7 7 7.0 7.0\n2 2 2.5 2.5\n1.09951162779825E12\nabc3\nXYZ\nnpe\n[a, b]\n",
    },
    PositiveCase {
        name: "issue135_number_patterns",
        source: r#"
import java.util.*;

import java.io.*;

class Dg implements Comparable<Dg>{
    public int compareTo(Dg d){
        return 0;
    }
}
class Ct{}
enum E{
    X}
record Rn(Number n,CharSequence s){}

class Main {

    public static void main(String[] args) throws Exception {

        Object[] os={1,2L,1.5,2f,(char)99,true,"s",new StringBuilder("b"),new Dg(),new Ct(),E.X,List.of(1),Map.of(),new java.math.BigDecimal("1"),java.math.BigInteger.ONE,new int[]{1},(byte)1,(short)2};
        for(Object ob:os){
            System.out.print((ob instanceof Number)+" "+(ob instanceof CharSequence)+" "+(ob instanceof Comparable)+"; ");
            if(ob instanceof Number n) System.out.print(n.intValue());
            if(ob instanceof CharSequence c && c.length()>0) System.out.print(c.length()+c.toString().toUpperCase()+c.charAt(0));
            if(!(ob instanceof Number)) System.out.print("not");
            System.out.println(switch(ob){
                case Number n->"num"+n.intValue();
                case CharSequence c->"cs"+c.length()+c;
                case Comparable<?> c->"cmp";
                default->"d";
            });
            try{
                Number q=(Number)ob;
                System.out.println(q.doubleValue());
            }catch(ClassCastException e){
                System.out.println("cce");
            }
        }
        Object s="x";
        try{
            Number q=(Number)s;
        }catch(ClassCastException e){
            System.out.println(e.getMessage());
        }
        Number nn=5;
        System.out.println(switch(nn){
            case Integer i when i>9->"big";
            case Number z->"n"+z;
        });
        Object r=new Rn(3,"a");
        System.out.println(switch(r){
            case Rn(Integer i,CharSequence c)->"i"+i+c.length();
            case Rn(Number i,var c)->"n";
            default->"d";
        });
        Object r2=new Rn(2.5,"b");
        if(r2 instanceof Rn(Number i,CharSequence c)) System.out.println(i.intValue()+c.length());
        Object nul=null;
        System.out.println((nul instanceof Number)+""+(Number)nul);

    }

}
"#,
        expected_output: "true false true; 1num1\n1.0\ntrue false true; 2num2\n2.0\ntrue false true; 1num1\n1.5\ntrue false true; 2num2\n2.0\nfalse false true; notcmp\ncce\nfalse false true; notcmp\ncce\nfalse true true; 1Ssnotcs1s\ncce\nfalse true true; 1Bbnotcs1b\ncce\nfalse false true; notcmp\ncce\nfalse false false; notd\ncce\nfalse false true; notcmp\ncce\nfalse false false; notd\ncce\nfalse false false; notd\ncce\ntrue false true; 1num1\n1.0\ntrue false true; 1num1\n1.0\nfalse false false; notd\ncce\ntrue false true; 1num1\n1.0\ntrue false true; 2num2\n2.0\nclass java.lang.String cannot be cast to class java.lang.Number (java.lang.String and java.lang.Number are in module java.base of loader 'bootstrap')\nn5\ni31\n3\nfalsenull\n",
    },
    PositiveCase {
        name: "issue135_private_super_nested",
        source: r#"
import java.io.*;

class Out{
    static class A2{
        private A2(){
            System.out.println("A2");
        }
        private A2(int x){
            System.out.println("A2 "+x);
        }
    }
    static class B2 extends A2{}
    static class C2 extends A2{
        C2(int q){
            super(q);
        }
    }
    static String make(){
        return new A2(){
            public String toString(){
                return "anon";
            }
        }.toString();
    }
}
class Pub{
    protected Pub(){}
    private Pub(int x){}
}
class Q2 extends Pub{}
enum Op{
    P{
        int f(){
            return 1;
        }
    };
    private Op(){}
    abstract int f();
}

class Main {

    public static void main(String[] args) throws Exception {

        new Out.B2();
        new Out.C2(3);
        System.out.println(Out.make());

    }

}
"#,
        expected_output: "A2\nA2 3\nA2\nanon\n",
    },
    PositiveCase {
        name: "issue135_record_primitive",
        source: r#"
import java.io.*;

record R(int a,double b){}

class Main {

    public static void main(String[] args) throws Exception {

        Object x=new R(1,2.5);
        {
            Object r=switch(x){
                case R(int a,double b) when a>5->"big";
                case R(int a,double b)->a+b;
                default->"d";
            };
            System.out.println(r);
        }

        if(x instanceof R(int a,var b)) System.out.println(a+b);
        int[] arr={1};
        Object z=arr;
        {
            Object r=switch(z){
                case int[] q->q.length;
                default->0;
            };
            System.out.println(r);
        }

        if(z instanceof int[] w) System.out.println(w[0]);

    }

}
"#,
        expected_output: "3.5\n3.5\n1\n1\n",
    },
    PositiveCase {
        name: "issue135_switch_expr_ends",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        int k=2;
        System.out.println(switch(k){
            case 1->{
                yield 1;
            }
            case 2->{
                if(k>1) yield 5;
                else yield 6;
            }
            default->{
                throw new IllegalStateException();
            }
        });

        System.out.println(switch(k){
            case 1: yield 1;
            case 2: System.out.println("two");
            case 3: yield 3;
            default: yield 0;
        });

        System.out.println(switch(k){
            case 1->0;
            default->{
                while(true){
                    if(k>5) yield k;
                    k++;
                }
            }
        });

        System.out.println(switch(k){
            default->{
                try{
                    yield Integer.parseInt("x");
                }catch(NumberFormatException e){
                    yield -1;
                }
            }
        });

        System.out.println(switch(k){
            case 1->0;
            default->{
                switch(k){
                    case 6: yield 60;
                    default: yield 7;
                }
            }
        });

        System.out.println(switch(k){
            default->{
                synchronized(new Object()){
                    yield 8;
                }
            }
        });

        System.out.println(switch(k){
            default->{
                for(int i=0;;i++){
                    if(i>3) yield i;
                }
            }
        });

    }

}
"#,
        expected_output: "5\ntwo\n3\n6\n-1\n60\n8\n4\n",
    },
    PositiveCase {
        name: "issue135_switch_order",
        source: r#"
import java.util.*;

import java.io.*;

interface Pet{}
class Animal{}
class Dog extends Animal implements Pet{}
class Cat extends Animal{}
sealed interface Sh permits Ci,Sq{}
record Ci(int r) implements Sh{}
record Sq(int s) implements Sh{}
enum E{
    X,Y}

class Main {

    public static void main(String[] args) throws Exception {

        Object[] os={1,2L,"s",new Dog(),new Cat(),new Ci(3),new Sq(4),new StringBuilder("b"),List.of(1),E.X,1.5};
        for(Object ob:os){
            {
                Object r=switch(ob){
                    case Integer i when i>5->"big";
                    case Integer i->"int";
                    case Number n->"num";
                    case String s when s.isEmpty()->"e";
                    case String s->"str";
                    case CharSequence cs->"cs";
                    case Dog d->"dog";
                    case Pet p->"pet";
                    case Animal a->"ani";
                    case Ci(int r1) when r1>5->"ci5";
                    case Ci(var r1)->"ci";
                    case Ci c2->"never";
                    case Sh s->"sh";
                    case E e->"enum";
                    case Object x->"obj";
                };
                System.out.println(r);
            }

        }
        Integer n0=1;
        {
            Object r=switch(n0){
                case 1->"one";
                case Integer i when i>3->"gt";
                case 2->"two";
                case Integer i->"rest";
            };
            System.out.println(r);
        }

        String s0="b";
        {
            Object r=switch(s0){
                case "a"->1;
                case String s when s.length()>1->2;
                case "b"->3;
                case String s->4;
            };
            System.out.println(r);
        }

        Number nn=2;
        {
            Object r=switch(nn){
                case Number n when n.intValue()>5->"n";
                case Integer i->"i";
                default->"d";
            };
            System.out.println(r);
        }

        Object nu=null;
        {
            Object r=switch(nu){
                case null->"null";
                case String s->"s";
                default->"d";
            };
            System.out.println(r);
        }

        {
            Object r=switch(nu){
                case String s->"s";
                case null,default->"nd";
            };
            System.out.println(r);
        }

        int k=3;
        {
            Object r=switch(k){
                default->"d";
                case 3->"three";
            };
            System.out.println(r);
        }

        String t="q";
        {
            Object r=switch(t){
                default->"d";
                case "q"->"Q";
            };
            System.out.println(r);
        }

        E ee=E.Y;
        {
            Object r=switch(ee){
                default->"d";
                case Y->"y";
            };
            System.out.println(r);
        }

        Animal an=new Dog();
        switch(an){
            case Dog d: System.out.println("D");
            break;
            case Cat q: System.out.println("C");
            break;
            case Animal a: System.out.println("A");
        }
        try{
            throw new IllegalArgumentException("x");
        }catch(RuntimeException ex){
            {
                Object r=switch(ex){
                    case IllegalArgumentException i->"iae";
                    case RuntimeException q->"re";
                };
                System.out.println(r);
            }

        }

    }

}
"#,
        expected_output: "int\nnum\nstr\ndog\nani\nci\nsh\ncs\nobj\nenum\nnum\none\n3\ni\nnull\nnd\nthree\nQ\ny\nD\niae\n",
    },
    PositiveCase {
        name: "issue135_text_blocks",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        String a="""
abc""";
        System.out.println(a);

        String b="""   
  x "y" ""
    z\
 w
  """;
        System.out.println(b+"|");

        String d="""
  """;
        System.out.println(d.isEmpty()+"" + "");

        System.out.println("""
  a\tb
  """.length());

    }

}
"#,
        expected_output: "abc\n x \"y\" \"\"\n   zw\n|\ntrue\n4\n",
    },
    PositiveCase {
        name: "issue135_type_bounds",
        source: r#"
import java.util.*;

import java.io.*;

class A<T extends Number>{
    T t;
    A(T t){
        this.t=t;
    }
    double d(){
        return t.doubleValue();
    }
}
class Sub<U extends Number> extends A<U>{
    Sub(U u){
        super(u);
    }
}
class Animal{
    String n(){
        return "an";
    }
}
class Dog extends Animal{
    String n(){
        return "dog";
    }
}
class B<T extends Animal>{
    T t;
    B(T t){
        this.t=t;
    }
}
class C1<T extends Comparable<T>>{
    T a,b;
    C1(T a,T b){
        this.a=a;
        this.b=b;
    }
    T max(){
        return a.compareTo(b)>0?a:b;
    }
}
class Ver implements Comparable<Ver>{
    int v;
    Ver(int v){
        this.v=v;
    }
    public int compareTo(Ver o){
        return v-o.v;
    }
}
class D1<T extends Dog>{
    T t;
    D1(T t){
        this.t=t;
    }
}
enum E{
    X}
class F1<T extends Enum<T>>{
    T t;
    F1(T t){
        this.t=t;
    }
}

class Main {

    public static void main(String[] args) throws Exception {

        A<Integer> a=new A<>(3);
        A<Double> b=new A<Double>(1.5);
        A<?> w=a;
        System.out.println(a.d()+b.d());

        B<Dog> x=new B<Dog>(new Dog());
        B<? extends Animal> y=x;
        C1<String> z=new C1<>("b","a");
        C1<Integer> z2=new C1<Integer>(2,1);
        C1<Ver> z3=new C1<>(new Ver(2),new Ver(1));
        System.out.println(x.t.n()+z.max()+z2.max()+z3.max().v);

        D1<Dog> q=new D1<>(new Dog());
        System.out.println(q.t.n());

        F1<E> e=new F1<>(E.X);
        System.out.println(e.t);

        A<Number> num=new A<>(5);
        System.out.println(num.d());

        System.out.println(new Sub<Integer>(4).d());

    }

}
"#,
        expected_output: "4.5\ndogb22\ndog\nX\n5.0\n4.0\n",
    },
    PositiveCase {
        name: "issue139_bigint_radix",
        source: r#"
import java.io.*;

import java.math.*;

class Main {

    public static void main(String[] args) throws Exception {

        System.out.println(new BigInteger("ff",16)+" "+new BigInteger("-1010",2)+" "+new BigInteger("zz",36)+" "+new BigInteger("+77",8)+new BigInteger("ffffffffffffffffffffffff",16)+" "+new BigInteger("12",10));

        for(String s:new String[]{"12a","","-","1-2"}) try{
            System.out.println(new BigInteger(s,10));
        }catch(NumberFormatException e){
            System.out.println("nfe");
        }
        try{
            System.out.println(new BigInteger("2",2));
        }catch(NumberFormatException e){
            System.out.println("nfe2");
        }

    }

}
"#,
        expected_output: "255 -10 1295 6379228162514264337593543950335 12\nnfe\nnfe\nnfe\nnfe\nnfe2\n",
    },
    PositiveCase {
        name: "issue139_class_literals",
        source: r#"
import java.util.*;

import java.io.*;

interface Pet{}
class A1 implements Pet{}
enum E{
    X}
record R(int x){}

class Main {

    public static void main(String[] args) throws Exception {

        System.out.println(int.class+" "+boolean.class+void.class+double[].class+int.class.getName()+int.class.getSimpleName());

        System.out.println(String.class+" "+Integer.class+int[].class.getSimpleName()+(int.class==int.class)+(int.class.equals(Integer.class)));

        System.out.println(Pet.class+" "+Runnable.class+List.class+A1.class+E.class+R.class+Pet.class.getName()+Pet.class.getSimpleName());

        System.out.println(new A1().getClass()+" "+new A1().getClass().getSimpleName()+(new A1().getClass()==A1.class)+Comparable.class);

    }

}
"#,
        expected_output: "int booleanvoidclass [Dintint\nclass java.lang.String class java.lang.Integerint[]truefalse\ninterface Pet interface java.lang.Runnableinterface java.util.Listclass A1class Eclass RPetPet\nclass A1 A1trueinterface java.lang.Comparable\n",
    },
    PositiveCase {
        name: "issue139_max_ties",
        source: r#"
import java.util.*;

import java.util.function.*;

import java.util.stream.*;

import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        Comparator<String> len=Comparator.comparing(String::length);
        System.out.println(Stream.of("aa","bb","c").max(len).get()+Stream.of("aa","b","c").min(len).get());

        System.out.println(Stream.of("aa","bb").collect(Collectors.maxBy(len)).get()+Stream.of("b","c").collect(Collectors.minBy(len)).get());

        System.out.println(Collections.max(List.of("aa","bb"),len)+Collections.min(List.of("a","b"),len));

        System.out.println(Stream.of("x","aa","yy","b").collect(Collectors.groupingBy(String::length,Collectors.maxBy(Comparator.comparing(s->0)))));

        System.out.println(Stream.of("aa","bb").max(len.reversed()).get()+Stream.of("aa","bb").reduce(BinaryOperator.maxBy(len)).get());

        Stream.of(3,1,2).max((a,b)->{
            System.out.print(a+":"+b+" ");
            return a-b;
        }).ifPresent(System.out::println);
        System.out.println(Stream.<Integer>empty().max(Integer::compare)+" "+IntStream.of(1,5,5).max()+DoubleStream.of(-0.0,0.0).max()+Stream.of(4).max(Comparator.naturalOrder()));

        try{
            Stream.of(1,2).max((a,b)->{
                throw new IllegalStateException("cmp");
            });
        }catch(IllegalStateException e){
            System.out.println(e.getMessage());
        }

    }

}
"#,
        expected_output: "aab\naab\naaa\n{1=Optional[x], 2=Optional[aa]}\naaaa\n3:1 3:2 3\nOptional.empty OptionalInt[5]OptionalDouble[0.0]Optional[4]\ncmp\n",
    },
    PositiveCase {
        name: "issue140_arrays_3d",
        source: r#"
import java.util.*;

import java.io.*;

class Main {

    static int[][] f(int[][][] a){
        return new int[][]{a[0][0],{1,2,a[1][2][3]}};
    }

    public static void main(String[] args) throws Exception {

        int[][][] c=new int[2][3][4];
        c[1][2][3]=5;
        c[0][0][0]++;
        int s=0;
        for(int[][] a:c) for(int[] b:a) for(int x:b) s+=x;
        System.out.println(s+" "+c.length+c[0].length+c[0][0].length);
        int[][][] l={{{1,2},{3}},{{4}}};
        System.out.println(Arrays.deepToString(l)+l[0][1][0]+l[1].length);
        String[][][] t=new String[1][2][];
        System.out.println(t[0][1]+Arrays.deepToString(t));
        t[0][0]=new String[]{"a"};
        System.out.println(t[0][0][0]);
        char[][][] g=new char[2][][];
        g[0]=new char[][]{"xy".toCharArray()};
        System.out.println(g[0][0][1]);
        System.out.println(f(c)[1][2]);
        long[][][][] q=new long[2][2][2][2];
        q[1][1][1][1]=9L;
        System.out.println(q[1][1][1][1]+q[0][0][0][0]);
        Integer[][][] n=new Integer[1][1][1];
        System.out.println(n[0][0][0]);
        boolean[][][] vis=new boolean[3][3][3];
        vis[0][1][2]=true;
        System.out.println(vis[0][1][2]&&!vis[2][1][0]);
        try{
            int[][][] z=new int[1][-2][3];
        }catch(NegativeArraySizeException e){
            System.out.println(e.getMessage());
        }
        try{
            c[2][0][0]=1;
        }catch(ArrayIndexOutOfBoundsException e){
            System.out.println(e.getMessage());
        }
        int[][][] u=c.clone();
        System.out.println(u[1]==c[1]);
        List<int[][][]> w=new ArrayList<>();
        w.add(c);
        System.out.println(w.get(0)[1][2][3]);
        var h=new int[][][]{{{7}}};
        System.out.println(h[0][0][0]);

    }

}
"#,
        expected_output: "6 234\n[[[1, 2], [3]], [[4]]]31\nnull[[null, null]]\na\ny\n5\n9\nnull\ntrue\n-2\nIndex 2 out of bounds for length 2\ntrue\n5\n7\n",
    },
    PositiveCase {
        name: "issue140_bigdecimal_precision",
        source: r#"
import java.io.*;

import java.math.*;
import java.time.*;

class Main {

    public static void main(String[] args) throws Exception {

        System.out.println(new BigDecimal("12.30").precision()+" "+BigDecimal.ZERO.precision()+new BigDecimal("0.001").precision()+new BigDecimal("-100").precision()+new BigDecimal("0.00").precision());

    }

}
"#,
        expected_output: "4 1131\n",
    },
    PositiveCase {
        name: "issue140_biginteger_bits",
        source: r#"
import java.io.*;

import java.math.*;
import java.time.*;

class Main {

    public static void main(String[] args) throws Exception {

        BigInteger a=new BigInteger("123456789012345678901234567890"),b=BigInteger.valueOf(-255);
        System.out.println(a.sqrt()+" "+a.multiply(a).sqrt().equals(a)+BigInteger.ZERO.sqrt()+new BigInteger("143").sqrt());

        System.out.println(a.and(b)+" "+a.or(b)+" "+a.xor(b)+" "+a.not()+" "+b.not()+BigInteger.ZERO.not());

        System.out.println(a.shiftLeft(70)+" "+a.shiftRight(65)+" "+b.shiftRight(3)+" "+b.shiftRight(100)+" "+b.shiftLeft(3)+" "+a.shiftLeft(-3)+BigInteger.ONE.shiftLeft(32));

        System.out.println(a.toString(16)+" "+b.toString(2)+" "+a.toString(36)+BigInteger.ZERO.toString(2)+a.toString()+" "+a.testBit(0)+a.testBit(1)+b.testBit(200)+b.testBit(1));

        System.out.println(BigInteger.valueOf(3).modPow(BigInteger.valueOf(4),BigInteger.valueOf(5))+" "+a.modPow(a,new BigInteger("1000000007"))+" "+b.modPow(BigInteger.valueOf(3),BigInteger.valueOf(1000))+BigInteger.TWO.modPow(BigInteger.ZERO,BigInteger.ONE));

        StringBuilder s=new StringBuilder();
        for(int i=-2;i<60;i++) if(BigInteger.valueOf(i).isProbablePrime(20)) s.append(i).append(",");
        System.out.println(s);
        System.out.println(BigInteger.TWO.pow(127).subtract(BigInteger.ONE).isProbablePrime(50)+" "+BigInteger.TWO.pow(67).subtract(BigInteger.ONE).isProbablePrime(50)+" "+new BigInteger("1000000000").nextProbablePrime()+BigInteger.ZERO.nextProbablePrime()+BigInteger.valueOf(3215031751L).isProbablePrime(20));

        try{
            b.sqrt();
        }catch(ArithmeticException e){
            System.out.println(e.getMessage());
        }
        try{
            a.modPow(a,BigInteger.ZERO);
        }catch(ArithmeticException e){
            System.out.println(e.getMessage());
        }
        BigInteger x=new BigInteger("2305843009213693951");
        System.out.println(x.shiftLeft(3).longValue()+" "+x.shiftRight(1).intValue());

    }

}
"#,
        expected_output: "351364182882014 true011\n123456789012345678901234567680 -45 -123456789012345678901234567725 -123456789012345678901234567891 254-1\n145752050628652680975897013633443949312730317455360 3346302971 -32 -1 -2040 154320986265432098626543209864294967296\n18ee90ff6c373e0ee4e3f0ad2 -11111111 byw97um9s91dlz68tsi0123456789012345678901234567890 falsetruetruefalse\n1 301787077 6250\n-2,2,3,5,7,11,13,17,19,23,29,31,37,41,43,47,53,59,\ntrue false 10000000072false\nNegative BigInteger\nBigInteger: modulus not positive\n-8 -1\n",
    },
    PositiveCase {
        name: "issue140_enum_statics",
        source: r#"
import java.util.*;

import java.io.*;

enum Op{
    A(1),B(2);
    static final int cnt=values().length;
    static int k=f();
    static final Op D=valueOf("B");
    static final Map<String,Op> M=mk();
    static final List<Op> L=List.of(values());
    static final Op LAST=values()[cnt-1];
    final int v;
    Op(int v){
        this.v=v;
    }
    static int f(){
        return A.v+B.v;
    }
    private static Map<String,Op> mk(){
        Map<String,Op> m=new TreeMap<>();
        for(Op x:values()) m.put(x.name(),x);
        return m;
    }
    static Op of(String s){
        return M.get(s);
    }
}

class Main {

    public static void main(String[] args) throws Exception {

        System.out.println(Op.cnt+Op.k+" "+Op.D+Op.M+Op.L.size()+Op.of("B")+Op.LAST);

    }

}
"#,
        expected_output: "5 B{A=A, B=B}2BB\n",
    },
    PositiveCase {
        name: "issue140_float_literals",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        double a=.5,b=1.,d=.5e1,e=0x1p3,f=0x1.8p1,g=0xA.8p-1,h=1.e2;
        float i=.25f,j=1.f,k=0x1p-2f;
        System.out.println(a+" "+b+" "+d+" "+e+" "+f+" "+g+" "+h+" "+i+" "+j+" "+k+" "+1.d+(1.+.5)+" "+0x1P+4);
        int[] q={1,2};
        System.out.println(q[1]*.5);
        System.out.println(0x1F+0xeL);

    }

}
"#,
        expected_output: "0.5 1.0 5.0 8.0 3.0 5.25 100.0 0.25 1.0 0.25 1.01.5 16.0\n1.0\n45\n",
    },
    PositiveCase {
        name: "issue140_labeled_blocks",
        source: r#"
import java.io.*;

class Main {

    static int f(int k){
        int x;
        p:{
            if(k==1){
                x=10;
                break p;
            }
            x=20;
        }
        return x;
    }

    public static void main(String[] args) throws Exception {

        int n=1;
        blk:{
            if(n>0) break blk;
            System.out.println("no");
        }
        a: if(n>0){
            if(n==1) break a;
            System.out.println("no");
        }
        b:{
            for(int i=0;i<3;i++){
                if(i==1) break b;
                System.out.println("i"+i);
            }
            System.out.println("no");
        }
        c:{
            for(int i=0;i<3;i++){
                if(i==1) break;
                System.out.println("c"+i);
            }
            System.out.println("yes");
        }
        d: try{
            if(n==1) break d;
            System.out.println("no");
        }finally{
            System.out.println("fin");
        }
        e:{
            try{
                break e;
            }finally{
                System.out.println("fin2");
            }
        }
        for(int i=0;i<3;i++){
            f:{
                if(i==0) continue;
                if(i==1) break f;
                System.out.println("f"+i);
            }
            System.out.println("g"+i);
        }
        h:{
            i:{
                if(n==1) break h;
            }
            System.out.println("no");
        }
        switch(n){
            case 1: j:{
                if(n==1) break j;
                System.out.println("no");
            }
            System.out.println("sw");
            break;
            default: System.out.println("no");
        }
        System.out.println(f(1)+f(2));

        Runnable r=()->{
            z:{
                if(n>0) break z;
                System.out.println("no");
            }
            System.out.println("lam");
        };
        r.run();

    }

}
"#,
        expected_output: "i0\nc0\nyes\nfin\nfin2\ng1\nf2\ng2\nsw\n30\nlam\n",
    },
    PositiveCase {
        name: "issue140_labeled_iterable",
        source: r#"
import java.util.*;

import java.io.*;

class R implements Iterable<Integer>{
    public Iterator<Integer> iterator(){
        return List.of(1,2,3).iterator();
    }
}

class Main {

    public static void main(String[] args) throws Exception {

        a: for(int x:new R()){
            for(int y:new R()){
                if(y==2) continue a;
                if(x==3) break a;
                System.out.println(x+","+y);
            }
        }
        b:{
            for(int x:new R()){
                if(x==2) break b;
                System.out.println(x);
            }
        }
        c: for(String s:new TreeMap<>(Map.of("k",1,"j",2)).keySet()){
            for(;;){
                System.out.println(s);
                continue c;
            }
        }

    }

}
"#,
        expected_output: "1,1\n2,1\n1\nj\nk\n",
    },
    PositiveCase {
        name: "issue140_labeled_loops2",
        source: r#"
import java.util.*;

import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        o: while(true){
            int k=0;
            while(true){
                if(++k>3) break o;
                if(k==2) continue;
                System.out.println(k);
            }
        }
        p: do{
            for(int i:new int[]{1,2,3}){
                if(i==2) continue p;
                System.out.println("p"+i);
            }
        }while(false);
        q: for(int x:List.of(1,2,3)) for(int y:List.of(1,2)){
            if(y==2) continue q;
            if(x==3) break q;
            System.out.println(x+""+y);
        }
        s: switch(1){
            case 1: for(;;){
                break s;
            }
        }
        System.out.println("end");
        final int v;
        t: while(true){
            v=5;
            break t;
        }
        System.out.println(v);

    }

}
"#,
        expected_output: "1\n3\np1\n11\n21\nend\n5\n",
    },
    PositiveCase {
        name: "issue140_null_in_of",
        source: r#"
import java.util.*;

import java.util.stream.*;

import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        try{
            List.of(1,null);
        }catch(NullPointerException e){
            System.out.println("npe");
        }
        try{
            Set.of(null,2.5);
        }catch(NullPointerException e){
            System.out.println("npe2");
        }
        try{
            List.of("a",null);
        }catch(NullPointerException e){
            System.out.println("npe3");
        }
        System.out.println(Arrays.asList(1,null,3)+""+Stream.of(1,null).toList());
        List<Integer> l=Arrays.asList(null,2);
        System.out.println(l.get(0));
        try{
            Map.of("a",null);
        }catch(NullPointerException e){
            System.out.println("npe4");
        }

    }

}
"#,
        expected_output: "npe\nnpe2\nnpe3\n[1, null, 3][1, null]\nnull\nnpe4\n",
    },
    PositiveCase {
        name: "issue140_pattern_after_loop",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        Object x="a";
        while(!(x instanceof Integer i)){
            x=5;
        }
        System.out.println(i+1);
        Object y="b";
        for(;!(y instanceof Integer j);){
            y=7;
        }
        System.out.println(j+1);
        Object z="c";
        do{
            z=9;
        }while(!(z instanceof Integer k));
        System.out.println(k+1);
        Object w=1;
        while(w instanceof Integer m && m<3){
            w=m+1;
        }
        int m=4;
        System.out.println(w+""+m);
        do{
            w="q";
        }while(w instanceof Integer q);
        String q="ok";
        System.out.println(q);
        for(Object u=1;u instanceof Integer t&&t<3;u=t+1) System.out.print(t);
        int t=0;
        System.out.println(t);

    }

}
"#,
        expected_output: "6\n8\n10\n34\nok\n120\n",
    },
    PositiveCase {
        name: "issue140_static_init_anon",
        source: r#"
import java.util.function.*;

import java.io.*;

enum E{
    A;
    static final Supplier<Integer> r=new Supplier<Integer>(){
        int n=2;
        int h(){
            return n;
        }
        public Integer get(){
            return h()+this.n+hashCode()*0;
        }
    };
    static int k=new Q().f();
    int g(){
        return f();
    }
    int f(){
        return 7;
    }
}
class Q{
    static Q me=new Q();
    int f(){
        return 5;
    }
}

class Main {

    public static void main(String[] args) throws Exception {

        System.out.println(E.r.get()+E.k+E.A.g());

    }

}
"#,
        expected_output: "16\n",
    },
    PositiveCase {
        name: "issue140_time_constants",
        source: r#"
import java.io.*;

import java.math.*;
import java.time.*;

class Main {

    public static void main(String[] args) throws Exception {

        System.out.println(LocalDate.MAX+" "+LocalDate.MIN+" "+LocalDate.EPOCH+LocalTime.NOON+LocalTime.MIDNIGHT+LocalTime.MAX+LocalTime.MIN);

        System.out.println(LocalDate.of(2024,1,1).isBefore(LocalDate.MAX)+""+LocalDate.of(2024,1,1).isAfter(LocalDate.MIN));

        System.out.println(DayOfWeek.MONDAY.plus(8)+" "+DayOfWeek.MONDAY.minus(1)+DayOfWeek.SUNDAY.plus(-7)+Month.DECEMBER.plus(1)+Month.MARCH.minus(15)+Month.MAY.plus(1200L));

        System.out.println(LocalDate.of(12345,1,2)+" "+LocalDate.of(5,1,2)+LocalDate.of(-5,1,2));

    }

}
"#,
        expected_output: "+999999999-12-31 -999999999-01-01 1970-01-0112:0000:0023:59:59.99999999900:00\ntruetrue\nTUESDAY SUNDAYSUNDAYJANUARYDECEMBERMAY\n+12345-01-02 0005-01-02-0005-01-02\n",
    },
    PositiveCase {
        name: "issue140_unicode_ident",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        int \u0061b=5;
        System.out.println(ab+a\u0062);
        String \u3042="x";
        System.out.println(\u3042+あ);
        \u0069nt z=3;
        System.out.println(z);

    }

}
"#,
        expected_output: "10\nxx\n3\n",
    },
    PositiveCase {
        name: "issue141_case_constants",
        source: r#"
import java.io.*;

enum D{
    A,B }
interface I{
    int T=3;
}
class C{
    static final int Z=70;
    static final String N="n";
    final int inst=8;
    int f(int x){
        switch(x){
            case inst: return 1;
            default: return 0;
        }
    }
}

class Main {

    static final int K=10;
    static final String S="s"+K;

    public static void main(String[] args) throws Exception {

        final int a=2;
        final String t="x";
        final char ch='q';
        switch(2){
            case a: System.out.println("a");
            break;
            case K: System.out.println("K");
            break;
            case K+a*2: break;
            case C.Z: break;
            case (int)9L: break;
            case 'z': break;
            case Integer.MAX_VALUE: break;
            case -1: break;
        }
        switch("xy"){
            case t: break;
            case t+"y": System.out.println("ty");
            break;
            case S: break;
            case C.N+"b": break;
        }
        char c0='r';
        switch(c0){
            case ch: break;
            case (char)(ch+1): System.out.println("r");
            break;
            case 65: break;
        }
        byte b0=3;
        switch(b0){
            case 3: System.out.println("b");
        }
        final byte fb=4;
        switch(4){
            case fb: System.out.println("fb");
        }
        switch(D.A){
            case A: System.out.println("A");
            break;
            case B: break;
        }
        Integer bx=2;
        switch(bx){
            case a -> System.out.println("bx");
            default -> {}
        }
        System.out.println(new C().f(8));
        final int late;
        late=1;
        long q=switch(3){
            case I.T -> 1L;
            default -> 2L;
        };
        System.out.println(q);
        switch(5){
            case 1<<2|1: System.out.println("sh");
        }
        switch(1){
            case K>0?1:0: System.out.println("tern");
        }

    }

}
"#,
        expected_output: "a\nty\nr\nb\nfb\nA\nbx\n1\n1\nsh\ntern\n",
    },
    PositiveCase {
        name: "issue141_case_in_lambda",
        source: r#"
import java.util.function.*;

import java.io.*;

class Main {

    static final int K=2;

    public static void main(String[] args) throws Exception {

        final int a=1;
        final String s="k";
        Function<Integer,String> f=x->switch(x){
            case a -> s;
            case K -> "K";
            default -> "d";
        };
        System.out.println(f.apply(1)+f.apply(2)+f.apply(3));
        Runnable r=()->{
            final int z=3;
            switch(3){
                case z: System.out.println("z");
            }
        };
        r.run();

    }

}
"#,
        expected_output: "kKd\nz\n",
    },
    PositiveCase {
        name: "issue141_ctor_prologue",
        source: r#"
import java.io.*;

class A{
    int y;
    static int s=7;
    A(){
        this(s+g());
    }
    A(int a){
        int t=a*2;
        super();
        y=t;
    }
    static int g(){
        return 1;
    }
}
class B extends A{
    int z;
    B(int q){
        z=q;
        super(q);
    }
}
class O{
    int o=9;
    int h(){
        return 1;
    }
    class N{
        int k;
        N(int a){
            this(a+o+h(),"");
        }
        N(int a,String s){
            k=a;
        }
    }
}
class W{
    String s;
    W(Object o){
        s="o"+o;
    }
    W(String x){
        this((Object)new Object(){
            int v=5;
            int m(){
                return v+this.v;
            }
            public String toString(){
                return x+m();
            }
        });
    }
}
class V{
    int t;
    V(int a){
        t=a;
    }
    V(int a,int b){
        if(a>b) throw new IllegalArgumentException();
        this(a+b);
    }
}
class F{
    final int v;
    F(){
        this(1);
    }
    F(int a){
        this(a,2);
    }
    F(int a,int b){
        v=a+b;
    }
}

class Main {

    public static void main(String[] args) throws Exception {

        System.out.println(new A().y+" "+new A(4).y+new B(3).z+" "+new O().new N(2).k+new W("q").s+new V(1,2).t+new F().v);

    }

}
"#,
        expected_output: "16 83 12oq1033\n",
    },
    PositiveCase {
        name: "issue141_erasure_ok",
        source: r#"
import java.util.*;

import java.io.*;

class Main {

    static void f(List<Integer> a){
        System.out.println("l");
    }
    static void f(Set<Integer> a){
        System.out.println("s");
    }
    static void f(Map<Integer,Integer> a){
        System.out.println("m");
    }
    static void f(List<Integer> a,int b){
        System.out.println("li");
    }
    static void f(List<Integer> a,String b){
        System.out.println("ls");
    }

    public static void main(String[] args) throws Exception {

        f(List.of(1));
        f(Set.of(2));
        f(Map.of());
        f(new ArrayList<>(List.of(3)),1);
        f(List.of(3),"");

    }

}
"#,
        expected_output: "l\ns\nm\nli\nls\n",
    },
    PositiveCase {
        name: "issue141_exceptions_ok",
        source: r#"
import java.io.*;

import java.io.*;

class X extends Exception{
    X(String m){
        super(m);
    }
}

class Main {

    static void f(int x) throws IllegalArgumentException,java.io.IOException{
        throw new IllegalArgumentException("i");
    }
    static <E extends Exception> void g(E e) throws E{
        throw e;
    }
    static void h() throws Throwable,Error{
        throw new Error("t");
    }

    public static void main(String[] args) throws Exception {

        try{
            f(1);
        }catch(IllegalStateException | IllegalArgumentException e){
            System.out.println(e.getMessage());
        }
        try{
            g(new X("x"));
        }catch(X | IllegalStateException e){
            System.out.println(e.getMessage());
        }
        try{
            h();
        }catch(Throwable e){
            System.out.println(e);
        }

    }

}
"#,
        expected_output: "i\nx\njava.lang.Error: t\n",
    },
    PositiveCase {
        name: "issue141_final_in_loops",
        source: r#"
import java.io.*;

class A{
    final int v;
    A(int k){
        while(true){
            if(k>0){
                v=k;
                break;
            }
            k++;
        }
    }
}

class Main {

    static int f(int k){
        final int r;
        for(;;){
            r=k;
            return r;
        }
    }

    public static void main(String[] args) throws Exception {

        for(int i=0;i<2;i++){
            final int x;
            x=i;
            System.out.println(x);
        }
        final int y;
        while(true){
            y=3;
            break;
        }
        System.out.println(y);
        final int z;
        for(int i=0;;i++){
            if(i==2){
                z=i;
                break;
            }
        }
        System.out.println(z);
        for(final int e:new int[]{1,2}) System.out.println(e);
        final int w;
        do{
            w=1;
        }while(false);
        System.out.println(w);
        System.out.println(new A(3).v+f(4));
        int n;
        for(int i=0;i<2;i++){
            n=i;
            System.out.println(n);
        }

    }

}
"#,
        expected_output: "0\n1\n3\n2\n1\n2\n1\n7\n0\n1\n",
    },
    PositiveCase {
        name: "issue141_functional_ok",
        source: r#"
import java.io.*;

interface I1{
    void a();
    default void d(){
        System.out.println("d");
    }
    static void s(){}
    boolean equals(Object o);
    String toString();
    int hashCode();
}
interface I2 extends I1{
    void a();
}
interface I3{
    int f(int x);
    private int z(){
        return 1;
    }
}
interface I4<T>{
    int g(T t);
}
interface I0{
    void a();
}
interface I5 extends I1,I0{
}
interface I8<T>{
    String g(T t);
}
interface I7 extends I8<String>{
    String g(String t);
}

class Main {

    public static void main(String[] args) throws Exception {

        I1 a=()->System.out.println("a");
        a.a();
        a.d();
        I2 b=()->System.out.println("b");
        b.a();
        I3 c=x->x+1;
        System.out.println(c.f(1));
        I4<String> d=String::length;
        System.out.println(d.g("abc"));
        I5 e=()->System.out.println("e");
        e.a();
        I7 i7=y->"k"+y;
        System.out.println(i7.g("z"));

    }

}
"#,
        expected_output: "a\nd\nb\n2\n3\ne\nkz\n",
    },
    PositiveCase {
        name: "issue141_generic_arrays_ok",
        source: r#"
import java.util.*;

import java.io.*;

class T{}
class A<T>{
    T[] a;
    @SuppressWarnings("unchecked") A(int n){
        a=(T[])new Object[n];
    }
    void set(int i,T t){
        a[i]=t;
    }
    T get(int i){
        return a[i];
    }
}

class Main {

    public static void main(String[] args) throws Exception {

        A<String> a=new A<>(2);
        a.set(1,"q");
        System.out.println(a.get(1));
        List<String>[] l=new List[2];
        l[0]=List.of("x");
        System.out.println(l[0]);
        List<?>[] w=new List<?>[1];
        System.out.println(w.length);
        T t=new T();
        T[] ts=new T[2];
        System.out.println(ts.length);
        String[] arr=List.of("b").toArray(new String[0]);
        System.out.println(arr[0]);

    }

}
"#,
        expected_output: "q\n[x]\n1\n2\nb\n",
    },
    PositiveCase {
        name: "issue141_instanceof_generics_ok",
        source: r#"
import java.util.*;

import java.io.*;

class B<T>{}
class C<T> extends B<T>{}

class Main {

    public static void main(String[] args) throws Exception {

        Object o=new ArrayList<>(List.of("a"));
        System.out.println((o instanceof List<?> l&&l.size()==1)+""+(o instanceof List)+(o instanceof Map<?,?> m));
        List<String> s=new ArrayList<>();
        System.out.println(s instanceof ArrayList<String>);
        Collection<String> k=s;
        if(k instanceof List<String> z) System.out.println(z.size());
        B<String> b=new C<>();
        System.out.println(b instanceof C<String>);

    }

}
"#,
        expected_output: "truetruefalse\ntrue\n0\ntrue\n",
    },
    PositiveCase {
        name: "issue141_labels_ok",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        a: {
            int y=1;
            System.out.println(y);
        }
        b: for(int i=0;i<1;i++) continue b;
        c: System.out.println("c");
        d: ;
        e: {
            class L{
                int f(){
                    return 2;
                }
            }
            System.out.println(new L().f());
        }

    }

}
"#,
        expected_output: "1\nc\n2\n",
    },
    PositiveCase {
        name: "issue141_modifiers_ok",
        source: r#"
import java.io.*;

abstract class A{
    protected abstract int f();
    public abstract String toString();
    private static abstract class P{}
}
final class B extends A{
    public static final int K=3;
    protected final int f(){
        return 1;
    }
    public String toString(){
        return "";
    }
    static final class C{
        static final int g(){
            return 2;
        }
    }
    static abstract class E{
        abstract int h();
    }
    static final class D extends E{
        public final synchronized int h(){
            return 4;
        }
    }
    private transient volatile int q;
}
interface I{
    public abstract void a();
    public static final int Z=1;
    abstract void b();
    public default void c(){}
}

class Main {

    public static void main(String[] args) throws Exception {

        System.out.println(new B().f()+B.C.g()+B.K+new B.D().h());

    }

}
"#,
        expected_output: "10\n",
    },
    PositiveCase {
        name: "issue141_null_overloads",
        source: r#"
import java.util.*;

import java.io.*;

class A{
    A(Object o){
        System.out.println("Ao");
    }
    A(Exception e){
        System.out.println("Ae");
    }
}
class X{}
class Y extends X{}

class Main {

    static void f(Object o){
        System.out.println("o");
    }
    static void f(String o){
        System.out.println("s");
    }
    static void g(X o){
        System.out.println("X");
    }
    static void g(Y o){
        System.out.println("Y");
    }
    static void h(String s,int i){
        System.out.println("si");
    }
    static void h(Integer s,String i){
        System.out.println("is");
    }
    static void k(int i){
        System.out.println("i");
    }
    static void k(Integer i){
        System.out.println("I");
    }
    static <T> void m(T t){
        System.out.println("t");
    }
    static void m(String t){
        System.out.println("ms");
    }
    static void p(Collection<String> c){
        System.out.println("c");
    }
    static void p(List<String> c){
        System.out.println("l");
    }
    static void q(Object a,Integer b){
        System.out.println("oi");
    }
    static void q(String a,Integer b){
        System.out.println("si");
    }
    static void r(int[] a){
        System.out.println("arr");
    }
    static void r(Object a){
        System.out.println("obj");
    }

    public static void main(String[] args) throws Exception {

        f(null);
        g(null);
        h(null,1);
        k(null);
        new A(null);
        m(null);
        m("x");
        m(1);
        f((String)null);
        p(null);
        q("a",null);
        System.out.println(String.valueOf((Object)null));
        r(null);

    }

}
"#,
        expected_output: "s\nY\nsi\nI\nAe\nms\nms\nt\ns\nl\nsi\nnull\narr\n",
    },
    PositiveCase {
        name: "issue141_patterns",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        Object o=5,s="ab";
        if(!(o instanceof Integer i)||i>3) System.out.println("a");
        if(o instanceof Integer i&&i>3) System.out.println("b"+i);
        if(!(o instanceof Integer i)||!(s instanceof String t)){
            System.out.println("no");
            return;
        }
        System.out.println(i+t);
        boolean b=o instanceof Integer k&&k>1||s instanceof String k2&&k2.isEmpty();
        System.out.println(b);
        int r=!(o instanceof Integer q)?0:q+1;
        System.out.println(r);
        if(!(!(o instanceof Integer z)||z<0)) System.out.println(z);
        System.out.println((o instanceof String w&&w.isEmpty())||(o instanceof Integer w2&&w2==5));
        boolean c=o instanceof Integer v;
        int v=3;
        System.out.println(c+""+v);
        if(!(o instanceof Integer x1&&x1>1)) System.out.println("no");
        else System.out.println(x1);

    }

}
"#,
        expected_output: "a\nb5\n5ab\ntrue\n6\n5\ntrue\ntrue3\n5\n",
    },
    PositiveCase {
        name: "issue141_private_static_ok",
        source: r#"
import java.io.*;

enum E{
    A;
    private static int k=2;
    int f(){
        return E.k+k;
    }
}
record R(int a){
    private static int q=6;
    static int z(){
        return R.q;
    }
}

class Main {

    private static int c=1;
    static class N{
        private static int p=3;
        int g(){
            return c+Main.c;
        }
    }

    public static void main(String[] args) throws Exception {

        System.out.println(c+Main.c+new N().g()+N.p+E.A.f()+R.z());
        Main.c=4;
        System.out.println(c);
        N.p++;
        System.out.println(N.p);

    }

}
"#,
        expected_output: "17\n4\n4\n",
    },
    PositiveCase {
        name: "issue141_wildcards_ok",
        source: r#"
import java.util.*;

import java.io.*;

class Main {

    static void f(List<? super Integer> l){
        l.add(5);
        System.out.println(l);
    }
    static void g(List<?> l){
        List<String> k=new ArrayList<>();
        k.add("s");
        l.clear();
        System.out.println(l+""+k);
    }

    public static void main(String[] args) throws Exception {

        List<? super Integer> a=new ArrayList<Number>();
        a.add(1);
        System.out.println(a);
        List<? extends Number> b=new ArrayList<>(List.of(1,2));
        b.add(null);
        b.remove(0);
        System.out.println(b+""+b.contains(2));
        f(a);
        List<List<? extends Number>> n=new ArrayList<>();
        n.add(List.of(1.5));
        System.out.println(n);
        List<List<?>> m=new ArrayList<>();
        m.add(List.of("x"));
        System.out.println(m);
        Map<String,? extends Number> q=Map.of("a",1);
        System.out.println(q.get("a"));
        List<Class<?>> cs=new ArrayList<>();
        cs.add(String.class);
        System.out.println(cs.size());
        g(new ArrayList<>(List.of("a")));
        {
            List<Integer> b2=new ArrayList<>();
            b2.add(4);
            System.out.println(b2);
        }

    }

}
"#,
        expected_output: "[1]\n[2, null]true\n[1, 5]\n[[1.5]]\n[[x]]\n1\n1\n[][s]\n[4]\n",
    },
    PositiveCase {
        name: "issue145_cmp_anon",
        source: r#"
import java.util.*;

import java.math.*;

interface Rank<T> extends Comparator<T> {
    default int twice(T a,T b){
        return compare(a,b)*2;
    }
}

class Main {
    public static void main(String[] args) {
        Rank<Integer> r=new Rank<Integer>(){
            public int compare(Integer a,Integer b){
                return b-a;
            }
        };
        List<Integer> l=new ArrayList<>(List.of(1,3,2));
        l.sort(r);
        System.out.println(l);
        System.out.println(r.twice(1,2));
        System.out.println(l.stream().sorted(r.reversed()).toList());
        System.out.println(l.stream().max(r).get());
    }
}
"#,
        expected_output: "[3, 2, 1]\n2\n[1, 2, 3]\n1\n",
    },
    PositiveCase {
        name: "issue145_cmp_basic",
        source: r#"
import java.util.*;

import java.math.*;

interface Rank<T> extends Comparator<T> {
    default String name(){
        return "rank";
    }
}

class ByLen implements Rank<String> {
    public int compare(String a,String b){
        return a.length()-b.length();
    }
    public String name(){
        return "len";
    }
}

class Main {
    public static void main(String[] args) {
        ByLen c=new ByLen();
        System.out.println(c.compare("a","bbb"));
        List<String> l=new ArrayList<>(List.of("ccc","a","bb"));
        l.sort(c);
        System.out.println(l);

        Rank<String> r=(a,b)->b.compareTo(a);
        l.sort(r);
        System.out.println(l);
        Collections.sort(l,c);
        System.out.println(l);
        l.sort(c.reversed());
        System.out.println(l);

        System.out.println(r.name());
        Comparator<String> up=r;
        System.out.println(up.compare("a","b"));
    }
}
"#,
        expected_output: "-2\n[a, bb, ccc]\n[ccc, bb, a]\n[a, bb, ccc]\n[ccc, bb, a]\nrank\n1\n",
    },
    PositiveCase {
        name: "issue145_cmp_concrete",
        source: r#"
import java.util.*;

import java.math.*;

interface StrCmp extends Comparator<String> {
}

class Main {
    public static void main(String[] args) {
        StrCmp c=(a,b)->a.length()-b.length();
        TreeSet<String> s=new TreeSet<>(c);
        s.add("bbb");
        s.add("a");
        s.add("cc");
        System.out.println(s);
        TreeMap<String,Integer> t=new TreeMap<>(c);
        t.put("zz",1);
        t.put("y",2);
        System.out.println(t);
        System.out.println(c.thenComparing(Comparator.naturalOrder()).compare("ab","aa"));

        PriorityQueue<String> q=new PriorityQueue<>(c);
        q.add("xxx");
        q.add("x");
        System.out.println(q.poll());
    }
}
"#,
        expected_output: "[a, cc, bbb]\n{y=2, zz=1}\n1\nx\n",
    },
    PositiveCase {
        name: "issue145_cmp_def",
        source: r#"
import java.util.*;

import java.math.*;

interface K<T> extends Comparator<T> {
    int key(T t);
    @Override default int compare(T a,T b){
        return key(a)-key(b);
    }
    default Comparator<T> desc(){
        return reversed();
    }
}

class K2 implements K<String> {
    public int key(String s){
        return -s.length();
    }
}

class Main {
    public static void main(String[] args) {
        K<String> k=s->s.length();
        List<String> l=new ArrayList<>(List.of("ccc","a","bb"));
        l.sort(k);
        System.out.println(l);
        l.sort(k.reversed());
        System.out.println(l);
        System.out.println(k.desc().compare("a","bb"));
        K2 z=new K2();
        l.sort(z);
        System.out.println(l);
        Collections.sort(l,z.desc());
        System.out.println(l);
    }
}
"#,
        expected_output: "[a, bb, ccc]\n[ccc, bb, a]\n1\n[ccc, bb, a]\n[a, bb, ccc]\n",
    },
    PositiveCase {
        name: "issue145_exc_over",
        source: r#"
import java.util.*;

import java.math.*;

class A{
    void f(Exception e){
        System.out.println("A.E");
    }
}
class B extends A{
    void f(RuntimeException e){
        System.out.println("B.R");
    }
    @Override void f(Exception e){
        System.out.println("B.E");
    }
}

class C{
    C(String s,Throwable t){
        System.out.println("ST");
    }
    C(String s,Exception t){
        System.out.println("SE");
    }
}

class Main {
    static String k(Throwable t){
        return "T";
    }
    static String k(Object o){
        return "O";
    }
    public static void main(String[] args){
        A a=new B();
        a.f(new RuntimeException());
        B b=new B();
        b.f(new RuntimeException());
        b.f(new Exception());
        new C("a",new Error());
        new C("a",new ArithmeticException());
        new C("a",null);
        System.out.println(k(new Error())+k("s")+k(null));
        try{
            Object o=null;
            o.toString();
        }catch(Exception e){
            b.f(e);
        }
        try{
            int[] z=new int[1];
            z[2]=1;
        }catch(ArrayIndexOutOfBoundsException e){
            b.f(e);
        }
    }
}
"#,
        expected_output: "B.E\nB.R\nB.E\nST\nSE\nSE\nTOT\nB.E\nB.R\n",
    },
    PositiveCase {
        name: "issue145_exc_types",
        source: r#"
import java.util.*;

import java.util.function.*;

import java.math.*;

class My extends IllegalArgumentException{
    My(){
        super("my");
    }
}

class Main {
    static void f(Exception e){
        System.out.println("E");
    }
    static void f(IllegalArgumentException e){
        System.out.println("IAE");
    }

    public static void main(String[] args) {
        Exception e=new RuntimeException("r");
        RuntimeException r=(RuntimeException)e;
        System.out.println(r.getMessage());
        Throwable t=new Exception("w",r);
        System.out.println(t.getCause()==r);
        List<Exception> l=List.of(new RuntimeException("a"),new java.io.IOException("b"));
        for(Exception x:l) System.out.println(x);
        Exception[] a={new IllegalStateException("s"),e};
        System.out.println(a.length);
        try{
            throw r;
        }catch(IllegalStateException|ArithmeticException x){
            System.out.println("no");
        }catch(RuntimeException x){
            System.out.println("yes");
        }

        boolean b=args.length==0;
        var v=b?new IllegalStateException("i"):new IllegalArgumentException("j");
        RuntimeException w=v;
        System.out.println(w.getMessage());
        Supplier<RuntimeException> s=()->new IllegalStateException("k");
        try{
            throw s.get();
        }catch(RuntimeException x){
            System.out.println(x.getMessage());
        }
        Optional<Throwable> o=Optional.of(e);
        System.out.println(o.get().getMessage());
        Map<String,Exception> m=new HashMap<>();
        m.put("a",new ArithmeticException("z"));
        System.out.println(m.get("a").getMessage());
        Object ob=e;
        if(ob instanceof RuntimeException q) System.out.println(q.getMessage());
        if(e instanceof IllegalStateException) System.out.println("bad");
        My my=new My();
        IllegalArgumentException ia=my;
        System.out.println(ia.getMessage());
        f(my);
        f(e);
        List<RuntimeException> rl=new ArrayList<>();
        rl.add(my);
        List<? extends Exception> we=rl;
        System.out.println(we.size());
        switch(ob){
            case IllegalStateException i->System.out.println("I");
            case RuntimeException i->System.out.println("R");
            default->System.out.println("D");
        }
    }
}
"#,
        expected_output: "r\ntrue\njava.lang.RuntimeException: a\njava.io.IOException: b\n2\nyes\ni\nk\nr\nz\nr\nmy\nIAE\nE\n1\nR\n",
    },
    PositiveCase {
        name: "issue145_fn_ext",
        source: r#"
import java.util.*;

import java.util.function.*;

import java.math.*;

interface Conv<A,B> extends Function<A,B> {}

interface Task extends Runnable {}

interface Src<T> extends Supplier<T> {}

interface Chk<T> extends Predicate<T> {}

interface Out<T> extends Consumer<T> {}

interface Bi extends BinaryOperator<Integer> {}

class Main {
    public static void main(String[] args) {
        Conv<String,Integer> c=s->s.length();
        System.out.println(c.apply("abc"));
        Function<String,Integer> f=c;
        System.out.println(f.apply("ab"));
        System.out.println(List.of("a","bb").stream().map(c).toList());
        System.out.println(c.andThen(x->x*2).apply("abcd"));

        Task t=()->System.out.println("run");
        t.run();
        Runnable r=t;
        r.run();
        Src<String> s=()->"src";
        System.out.println(s.get());
        Supplier<String> q=s;
        System.out.println(q.get());
        Chk<Integer> k=x->x>1;
        System.out.println(k.test(2)+" "+k.negate().test(2));
        System.out.println(List.of(1,2,3).stream().filter(k).toList());

        Out<String> o=x->System.out.println("<"+x+">");
        o.accept("a");
        List.of("p","q").forEach(o);
        Bi b=(x,y)->x*y;
        System.out.println(b.apply(3,4));
    }
}
"#,
        expected_output: "3\n2\n[1, 2]\n8\nrun\nrun\nsrc\nsrc\ntrue false\n[2, 3]\n<a>\n<p>\n<q>\n12\n",
    },
    PositiveCase {
        name: "issue145_fn_prim",
        source: r#"
import java.util.*;

import java.util.function.*;

import java.math.*;

interface P extends IntPredicate {}
interface Op extends IntBinaryOperator {}
interface Up extends UnaryOperator<String> {}
interface L extends ToIntFunction<String> {}
interface BP extends BiPredicate<String,String> {}

interface ListFn extends Function<List<String>,Integer> {}
class LF implements ListFn {
    public Integer apply(List<String> l){
        return l.size();
    }
}

interface Two extends BiConsumer<String,Integer> {}
class Dbl implements D {
    public double applyAsDouble(int i){
        return i/2.0;
    }
}
interface D extends IntToDoubleFunction {}

interface Job extends java.util.concurrent.Callable<String> {}

class Main {
    public static void main(String[] args) {
        P p=x->x%2==0;
        System.out.println(p.test(4));
        Op o=(a,b)->a-b;
        System.out.println(o.applyAsInt(5,3));
        Up u=s->s+"!";
        System.out.println(u.apply("a"));
        UnaryOperator<String> uu=u;
        System.out.println(uu.apply("b"));
        L l=s->s.length();
        System.out.println(l.applyAsInt("abc"));
        System.out.println(List.of("aa","b").stream().mapToInt(l).sum());
        BP bp=(x,y)->x.equals(y);
        System.out.println(bp.test("a","a"));
        Function<List<String>,Integer> f=new LF();
        System.out.println(f.apply(List.of("x","y")));

        Two t=(a,b)->System.out.println(a+b);
        t.accept("q",1);
        Map.of("k",2).forEach(t);
        System.out.println(new Dbl().applyAsDouble(3));
        try{
            Job j=()->{
                throw new Exception("e");
            };
            j.call();
        }catch(Exception e){
            System.out.println(e.getMessage());
        }
    }
}
"#,
        expected_output: "true\n2\na!\nb!\n3\n3\ntrue\n2\nq1\nk2\n1.5\ne\n",
    },
    PositiveCase {
        name: "issue145_modpow",
        source: r#"
import java.math.*;

class Main {
    public static void main(String[] args) {
        BigInteger a=BigInteger.valueOf(3), n=BigInteger.valueOf(11);
        System.out.println(a.modPow(BigInteger.valueOf(-1),n));
        System.out.println(a.modPow(BigInteger.valueOf(-3),n));
        System.out.println(BigInteger.valueOf(-7).modPow(BigInteger.valueOf(-2),BigInteger.valueOf(26)));
        System.out.println(new BigInteger("123456789012345678901").modPow(new BigInteger("-5"),new BigInteger("1000000000000000000007")));

        System.out.println(a.modPow(BigInteger.valueOf(-1),BigInteger.ONE));
        try{
            BigInteger.valueOf(4).modPow(BigInteger.valueOf(-1),BigInteger.valueOf(8));
        }catch(ArithmeticException e){
            System.out.println(e.getMessage());
        }
        try{
            a.modPow(BigInteger.valueOf(-1),BigInteger.ZERO);
        }catch(ArithmeticException e){
            System.out.println(e.getMessage());
        }
        System.out.println(a.modInverse(n));
        try{
            BigInteger.TWO.modInverse(BigInteger.valueOf(4));
        }catch(ArithmeticException e){
            System.out.println(e.getMessage());
        }
    }
}
"#,
        expected_output: "4\n9\n17\n754306828936016055276\n0\nBigInteger not invertible.\nBigInteger: modulus not positive\n4\nBigInteger not invertible.\n",
    },
    PositiveCase {
        name: "issue145_ov_exc",
        source: r#"
import java.math.*;

class My extends IllegalArgumentException{}

class Main {
    static void f(Exception e){
        System.out.println("E");
    }
    static void f(RuntimeException e){
        System.out.println("R");
    }
    static void f(IllegalArgumentException e){
        System.out.println("IAE");
    }

    public static void main(String[] args) {
        f(new RuntimeException());
        f(new Exception());
        f(new ArithmeticException());
        f(new NumberFormatException());
        f(new My());
        f(new java.io.IOException());
    }
}
"#,
        expected_output: "R\nE\nR\nIAE\nIAE\nE\n",
    },
    PositiveCase {
        name: "issue145_ov_null",
        source: r#"
import java.math.*;

class B{}
class D extends B{}
class C{
    C(Exception e){
        System.out.println("C-E");
    }
    C(RuntimeException e){
        System.out.println("C-R");
    }
}

interface I{}
class J implements I{}

class Main {
    static void f(Exception e){
        System.out.println("E");
    }
    static void f(RuntimeException e){
        System.out.println("R");
    }

    static void g(RuntimeException e){
        System.out.println("R");
    }
    static void g(Throwable e){
        System.out.println("T");
    }

    static void h(B b){
        System.out.println("B");
    }
    static void h(D d){
        System.out.println("D");
    }

    static void k(Object b){
        System.out.println("O");
    }
    static void k(IllegalArgumentException d){
        System.out.println("IAE");
    }

    static void q(I b){
        System.out.println("I");
    }
    static void q(J d){
        System.out.println("J");
    }

    static void p(Exception e,int i){
        System.out.println("pE");
    }
    static void p(ArithmeticException e,int i){
        System.out.println("pA");
    }

    public static void main(String[] args) {
        f(null);
        g(null);
        h(null);
        k(null);
        q(null);
        new C(null);
        p(null,1);
    }
}
"#,
        expected_output: "R\nR\nD\nIAE\nJ\nC-R\npA\n",
    },
    PositiveCase {
        name: "issue145_qual_super",
        source: r#"
import java.util.function.*;

import java.math.*;

class Outer{
    interface In{
        default String n(){
            return "in";
        }
    }
    static class Ba{
        int v=3;
    }
}

class K extends Outer.Ba implements Outer.In, java.util.function.Supplier<String>, java.lang.Comparable<K> {
    public String get(){
        return n()+v;
    }
    public int compareTo(K o){
        return 0;
    }
}
record R(int a) implements java.lang.Comparable<R> {
    public int compareTo(R o){
        return a-o.a;
    }
}
enum E implements Outer.In {
    A }
class Ex extends java.io.IOException {}

class Main {
    public static void main(String[] args){
        System.out.println(new K().get()+E.A.n());
        System.out.println(new R(3).compareTo(new R(1)));
        try{
            throw new Ex();
        }catch(java.io.IOException e){
            System.out.println(e);
        }
    }
}
"#,
        expected_output: "in3in\n2\nEx\n",
    },
    PositiveCase {
        name: "issue145_strictfp",
        source: r#"
import java.math.*;

strictfp class S{
    strictfp double f(double a){
        return a/3;
    }
}

strictfp interface SI{
}

class Main {
    static strictfp double g(){
        return 0.1+0.2;
    }
    public strictfp static void main(String[] a){
        System.out.println(new S().f(1));
        System.out.println(g());
    }
}
"#,
        expected_output: "0.3333333333333333\n0.30000000000000004\n",
    },
    PositiveCase {
        name: "issue146_dia_ok",
        source: r#"
import java.util.*;

import java.math.*;

interface Box<T>{
    T get();
}

abstract class Ab<T>{
    abstract T v();
    protected int w(){
        return 1;
    }
}

class Main {
    public static void main(String[] args) {
        Box<String> b=new Box<>(){
            int n=1;
            public String get(){
                return h()+n;
            }
            private String h(){
                return "h";
            }
            public String toString(){
                return "T";
            }
        };
        System.out.println(b.get()+b);
        Box<String> c=new Box<String>(){
            public String get(){
                return e();
            }
            String e(){
                return "e";
            }
        };
        System.out.println(c.get());
        Comparator<String> k=new Comparator<>(){
            public int compare(String x,String y){
                return y.compareTo(x);
            }
        };
        System.out.println(k.compare("a","b"));
        Ab<Integer> q=new Ab<>(){
            Integer v(){
                return 5;
            }
            protected int w(){
                return 6;
            }
        };
        System.out.println(q.v()+q.w());
    }
}
"#,
        expected_output: "h1T\ne\n1\n11\n",
    },
    PositiveCase {
        name: "issue146_fin_ok",
        source: r#"
import java.math.*;

class Main {
    static int find(int n){
        final int r;
        for(int i=0;i<10;i++){
            if(i==n){
                r=i*2;
                return r;
            }
        }
        return -1;
    }
    public static void main(String[] args) {
        final int x;
        int i=0;
        while(true){
            i++;
            if(i==3){
                x=i;
                break;
            }
        }
        System.out.println(x);

        for(int k=0;k<2;k++){
            final int y;
            if(k==0) y=1;
            else y=2;
            System.out.println(y);
        }

        final int z;
        for(;;){
            if(i>2){
                z=9;
                break;
            }
            i++;
        }
        System.out.println(z);

        final int w;
        o: while(true){
            for(int j=0;j<3;j++){
                if(j==1){
                    w=j;
                    break o;
                }
            }
        }
        System.out.println(w);

        final int v;
        do{
            v=4;
            break;
        }while(true);
        System.out.println(v);

        for(int s:new int[]{1,2}){
            final int u;
            if(s==1){
                u=3;
                System.out.println(u);
            }
        }

        System.out.println(find(5));
        Runnable r=()->{
            final int q;
            q=1;
            System.out.println(q);
        };
        for(int n=0;n<2;n++) r.run();
    }
}
"#,
        expected_output: "3\n1\n2\n9\n1\n4\n3\n10\n1\n1\n",
    },
    PositiveCase {
        name: "issue146_fin_ok2",
        source: r#"
import java.math.*;

class Main {
    public static void main(String[] args) {
        final int x;
        int i=0;
        while(i<5){
            i++;
            if(i==2){
                x=i;
                System.out.println(x);
                break;
            }
        }

        final String s;
        try{
            int k=0;
            while(true){
                if(k++>3){
                    s="d";
                    throw new RuntimeException(s);
                }
            }
        }catch(RuntimeException e){
            System.out.println(e.getMessage());
        }

        final int t;
        for(int j=0;j<3;j++){
            switch(j){
                case 0: continue;
                default: }
            t=j;
            System.out.println(t);
            break;
        }
    }
}
"#,
        expected_output: "2\nd\n1\n",
    },
    PositiveCase {
        name: "issue146_lambda_throws",
        source: r#"
import java.util.*;

import java.math.*;

import java.util.concurrent.*;

interface Rd{
    int read(int n) throws java.io.IOException;
}
interface Bd{
    void run() throws Exception;
}

class Main {
    static void bad() throws Exception {
        throw new Exception("bad");
    }
    static void tryIt(Bd b){
        try{
            b.run();
        }catch(Exception e){
            System.out.println("try "+e.getMessage());
        }
    }
    public static void main(String[] args) {
        Callable<String> c=()->{
            throw new Exception("e");
        };
        try{
            c.call();
        }catch(Exception e){
            System.out.println(e.getMessage());
        }
        Rd r=n->{
            if(n>0) throw new java.io.IOException("n"+n);
            return n;
        };
        try{
            System.out.println(r.read(0));
            r.read(3);
        }catch(java.io.IOException e){
            System.out.println(e.getMessage());
        }
        tryIt(()->{
            throw new Exception("t");
        });
        tryIt(Main::bad);
        Runnable q=()->{
            try{
                bad();
            }catch(Exception e){
                System.out.println("in");
            }
        };
        q.run();
        try(var x=new AutoCloseable(){
            public void close() throws Exception {
                throw new Exception("cl");
            }
        }){
            System.out.println("b2");
        }catch(Exception e){
            System.out.println(e.getMessage());
        }

        try{
            List.of(1).forEach(i->{
                throw new IllegalStateException("fe");
            });
        }catch(RuntimeException e){
            System.out.println(e.getMessage());
        }
    }
}
"#,
        expected_output: "e\n0\nn3\ntry t\ntry bad\nin\nb2\ncl\nfe\n",
    },
    PositiveCase {
        name: "issue146_ok_cmpto",
        source: r#"
import java.math.*;

class Foo implements Comparable<Foo> {
    int v;
    Foo(int v){
        this.v=v;
    }
    public int compareTo(Foo o){
        return (v-o.v)*10;
    }
}

class Bar implements Comparable<String> {
    public int compareTo(String o){
        return 5;
    }
}

class Main {
    public static void main(String[] a){
        Comparable<Foo> c=new Foo(3);
        System.out.println(c.compareTo(new Foo(1)));
        Comparable<String> d=new Bar();
        System.out.println(d.compareTo("x"));
        System.out.println(new Bar().compareTo("y"));
        Comparable<String> s="b";
        System.out.println(s.compareTo("a"));
    }
}
"#,
        expected_output: "20\n5\n5\n1\n",
    },
    PositiveCase {
        name: "issue146_ok_compact",
        source: r#"
import java.math.*;

class Outer {
    private static class In {
        int v = 3;
    }
    private enum E {
        A }
}

void main() {
    var x = new Outer.In();
    System.out.println(x.v);
    System.out.println(Outer.E.A);
}
"#,
        expected_output: "3\nA\n",
    },
    PositiveCase {
        name: "issue146_ok_dia",
        source: r#"
import java.util.*;

import java.util.function.*;

import java.math.*;

abstract class Q<T>{
    T t;
    Q(T t){
        this.t=t;
    }
    protected abstract T m(T x);
    T go(){
        return m(t);
    }
    String d(){
        return "";
    }
}
interface Par<T>{
    T id(T x);
    default void z(){}
}
interface Kid<T> extends Par<T>{}

class Main {
    public static void main(String[] args) {
        Iterator<Integer> it=new Iterator<>(){
            int i=0;
            public boolean hasNext(){
                return i<2;
            }
            public Integer next(){
                return i++;
            }
            @Override public String toString(){
                return "it";
            }
        };
        while(it.hasNext()) System.out.println(it.next());
        System.out.println(it);
        Q<String> q=new Q<>("a"){
            @Override protected String m(String s){
                return s+hid();
            }
            private String hid(){
                return "!";
            }
            public boolean equals(Object o){
                return true;
            }
            public int hashCode(){
                return 7;
            }
            String d(){
                return "d";
            }
        };
        System.out.println(q.go()+q.hashCode()+q.d()+q.equals(1));
        Function<String,Integer> f=new Function<>(){
            private int k=2;
            public Integer apply(String s){
                return s.length()*k;
            }
        };
        System.out.println(f.apply("abc"));
        Comparable<String> c=new Comparable<>(){
            public int compareTo(String s){
                return 5;
            }
        };
        System.out.println(c.compareTo(""));
        Kid<Integer> kd=new Kid<>(){
            public Integer id(Integer x){
                return x+1;
            }
            public void z(){
                System.out.println("z");
            }
        };
        System.out.println(kd.id(1));
        kd.z();
        Object ob=new Object(){
            int extra(){
                return 1;
            }
        };
        var an=new Object(){
            int extra(){
                return 8;
            }
        };
        System.out.println(an.extra());
    }
}
"#,
        expected_output: "0\n1\nit\na!7dtrue\n6\n5\n2\nz\n8\n",
    },
    PositiveCase {
        name: "issue146_ok_do",
        source: r#"
import java.math.*;

class Main {
    public static void main(String[] args) {
        int x;
        int i=0;
        do{
            x=i;
            if(i==1) break;
            i++;
        }while(i<3);
        System.out.println(x);
        int y;
        do{
            if(i>5){
                y=2;
                break;
            }
            i++;
        }while(true);
        System.out.println(y);
        int z;
        do{
            i--;
            if(i>3) continue;
            z=1;
        }while(false);
        int v;
        do{
            if(i<100){
                v=6;
                break;
            }
            return;
        }while(i>0);
        System.out.println(v);
        final String s;
        do{
            s="k";
        }while(false);
        System.out.println(s);
    }
}
"#,
        expected_output: "1\n2\n6\nk\n",
    },
    PositiveCase {
        name: "issue146_ok_fin",
        source: r#"
import java.util.*;

import java.math.*;

class F{
    final int v;
    static final int S;
    static{
        int t=0;
        for(int i=0;i<3;i++) t+=i;
        S=t;
    }
    F(int v){
        this.v=v;
    }
    F(){
        this(5);
    }
    F(String s){
        if(s.isEmpty()){
            v=1;
        }else{
            this.v=2;
        }
    }
}
enum E{
    A(1),B(2);
    final int n;
    E(int n){
        this.n=n;
    }
}
class G{
    final int x;
    final int w;
    {
        w=3;
    }
    G(int x){
        this.x=x+w;
    }
    void t(){
        int v=1;
        v=2;
        int x=1;
        x=2;
    }
}

class Main {
    public static void main(String[] args) {
        final int a;
        switch(args.length){
            case 0: a=1;
            break;
            case 1: a=2;
            break;
            default: a=3;
        }
        System.out.println(a);
        final int b;
        switch(args.length){
            case 0->b=5;
            default->b=6;
        }
        System.out.println(b);
        final int c=switch(args.length){
            case 0->{
                final int t;
                t=4;
                yield t;
            }
            default->1;
        };
        System.out.println(c);

        final int d;
        boolean f=args.length==0;
        if(f){
            d=1;
        }else{
            d=2;
        }
        System.out.println(d);
        final int e;
        if(f && (e=3)>0) System.out.println(e);
        final int g;
        if(!f) return;
        else g=2;
        System.out.println(g);
        final int h;
        lab:{
            if(f){
                h=7;
                break lab;
            }
            h=8;
        }
        System.out.println(h);

        final int i;
        try{
            i=Integer.parseInt("12");
            System.out.println(i);
        }catch(NumberFormatException x){
            System.out.println("bad");
        }
        final int j;
        try{
            System.out.print("");
        }finally{
            j=1;
        }
        System.out.println(j);
        final int k;
        for(int q=0;;q++){
            if(q<2) continue;
            k=q;
            break;
        }
        System.out.println(k);

        {
            final int z;
            z=1;
            System.out.println(z);
        }
        {
            final int z;
            z=2;
            System.out.println(z);
        }
        final int[] arr;
        arr=new int[2];
        arr[0]=1;
        arr[0]=2;
        System.out.println(arr[0]);
        final int o=f?1:2;
        System.out.println(o);
        final int p;
        p=f?1:2;
        System.out.println(p);
        for(final String s:List.of("u","v")){
            final String w;
            w=s+s;
            System.out.println(w);
        }

        System.out.println(new F(1).v+new F().v+new F("s").v+" "+F.S+E.B.n+new G(2).x);
        final int y;
        do{
            if(f){
                y=9;
                break;
            }
            return;
        }while(true);
        System.out.println(y);

        final int m1;
        if(f) m1=1;
        else throw new IllegalStateException();
        System.out.println(m1);
        final int aa,bb;
        aa=1;
        bb=aa+1;
        System.out.println(aa+bb);
        final Runnable rr;
        rr=()->System.out.println("rr");
        rr.run();
    }
}
"#,
        expected_output: "1\n5\n4\n1\n3\n2\n7\n12\n1\n2\n1\n2\n2\n1\n1\nuu\nvv\n8 325\n9\n1\n3\nrr\n",
    },
    PositiveCase {
        name: "issue146_ok_opt",
        source: r#"
import java.util.*;

import java.util.function.*;

import java.math.*;

class My extends Exception{
    My(String s){
        super(s);
    }
}

class Main {
    static int g(Optional<Integer> o) throws My {
        return o.orElseThrow(()->new My("g"));
    }
    public static void main(String[] args) {
        Optional<Integer> e=Optional.empty();
        try{
            e.orElseThrow();
        }catch(NoSuchElementException x){
            System.out.println("n");
        }
        try{
            e.orElseThrow(IllegalStateException::new);
        }catch(IllegalStateException x){
            System.out.println("i");
        }
        try{
            e.orElseThrow(java.io.IOException::new);
        }catch(java.io.IOException x){
            System.out.println("io");
        }
        try{
            System.out.println(g(e));
        }catch(My x){
            System.out.println("my "+x.getMessage());
        }
        Supplier<RuntimeException> s=()->new RuntimeException("s");
        try{
            e.orElseThrow(s);
        }catch(RuntimeException x){
            System.out.println(x.getMessage());
        }
    }
}
"#,
        expected_output: "n\ni\nio\nmy g\ns\n",
    },
    PositiveCase {
        name: "issue146_ok_pnc",
        source: r#"
import java.math.*;

class Outer{
    private static class In{
        static int v=1;
    }
    static class Pub{
        Outer.In mk(){
            return new Outer.In();
        }
        class Deep{
            int g(){
                return Outer.In.v;
            }
        }
    }
    private interface Sh{
        int a();
    }
    static int run(){
        Outer.Sh s=()->3;
        return s.a();
    }
    private static class N{
        Outer.N next;
    }
}

class Other{
    static class In2{
        static int v=2;
    }
    String Outer="f";
    int n(){
        return Outer.length();
    }
}
interface I2{
    class In3{
        static int v=4;
    }
}

class Main {
    private static class H{
        private enum C{
            X}
    }
    static class P{
        int z=1;
    }
    public static void main(String[] args){
        System.out.println(new Outer.Pub().new Deep().g()+Outer.run());
        System.out.println(Other.In2.v+I2.In3.v+new Other().n());
        System.out.println(Main.H.C.X+" "+new Main.P().z);
        Object o=new Outer.Pub().mk();
        System.out.println(o!=null);
    }
}
"#,
        expected_output: "4\n7\nX 1\ntrue\n",
    },
    PositiveCase {
        name: "issue146_ok_thr1",
        source: r#"
import java.math.*;

interface Act<E extends Exception>{
    void run() throws E;
}
class IOAct implements Act<java.io.IOException>{
    public void run() throws java.io.IOException {
        throw new java.io.IOException("ioact");
    }
}

class X2{
    @SuppressWarnings("unchecked") static <E extends Throwable> void sn(Throwable t) throws E {
        throw (E) t;
    }
}

class Y<E extends Exception>{
    void a() throws E {}
    void b() throws E {
        a();
        this.a();
    }
    void c(){
        try{
            a();
        }catch(Exception e){}
    }
}
class Z extends Y<RuntimeException>{
    void d(){
        a();
    }
}

interface Res<T,E extends Exception>{
    T get() throws E;
}
class W{
    static <E extends Exception> void run2(Act<E> a) throws E {
        a.run();
    }
}

class Main {
    @SuppressWarnings("unchecked") static <E extends Throwable> void sneaky(Throwable t) throws E {
        throw (E) t;
    }
    static <E extends Exception> void wrap(Act<E> a) throws E {
        a.run();
    }
    static <T,E extends Exception> T call(Res<T,E> r) throws E {
        return r.get();
    }

    public static void main(String[] args) {
        try{
            new IOAct().run();
        }catch(java.io.IOException e){
            System.out.println(e.getMessage());
        }
        Act<java.io.IOException> a=()->{
            throw new java.io.IOException("q");
        };
        try{
            a.run();
        }catch(java.io.IOException e){
            System.out.println("io "+e.getMessage());
        }

        try{
            sneaky(new java.io.IOException("s"));
        }catch(Exception e){
            System.out.println(e.getMessage());
        }
        try{
            X2.<RuntimeException>sn(new Exception("t"));
        }catch(Exception e){
            System.out.println(e.getMessage());
        }

        Y<java.io.IOException> y=new Y<>();
        try{
            y.b();
            y.a();
        }catch(java.io.IOException e){
        }
        y.c();
        new Y<IllegalStateException>().a();
        new Z().a();
        System.out.println("end");
        wrap(()->System.out.println("w"));
        try{
            Integer v=call(()->{
                if(args.length==0) throw new java.io.IOException("cc");
                return 1;
            });
        }catch(Exception e){
            System.out.println(e.getMessage());
        }
        W.run2(()->{
        });
    }
}
"#,
        expected_output: "ioact\nio q\ns\nt\nend\nw\ncc\n",
    },
    PositiveCase {
        name: "issue146_ok_thr2",
        source: r#"
import java.math.*;

class R implements AutoCloseable{
    public void close(){
        System.out.println("close");
    }
}
class A{
    void g() throws java.io.IOException {
        throw new java.io.IOException("A.g");
    }
}
class B extends A{
    @Override void g() throws java.io.IOException {
        super.g();
    }
    void s(){
        try{
            super.g();
        }catch(java.io.IOException e){}
    }
}

class Main {
    static void f(int i) throws Exception {
        Exception e=new Exception("f"+i);
        throw e;
    }
    static RuntimeException mk(){
        return new RuntimeException("mk");
    }
    static void h(){
        throw new IllegalArgumentException("h");
    }

    static void k() throws java.io.IOException {
        try{
            throw new java.io.FileNotFoundException("x");
        }catch(Exception e){
            throw e;
        }
    }

    public static void main(String[] args) {
        try{
            f(1);
        }catch(Exception e){
            System.out.println("m "+e.getMessage());
        }
        try{
            new B().g();
        }catch(java.io.IOException e){
            System.out.println("g "+e.getMessage());
        }
        RuntimeException r=new IllegalStateException("rr");
        try{
            throw r;
        }catch(IllegalStateException e){
            System.out.println(e.getMessage());
        }
        try{
            throw mk();
        }catch(RuntimeException e){
            System.out.println(e.getMessage());
        }

        try{
            try{
                h();
            }catch(RuntimeException e){
                throw e;
            }finally{
                System.out.println("fin");
            }
        }catch(IllegalArgumentException e){
            System.out.println(e.getMessage());
        }
        try(R x=new R()){
            throw new IllegalStateException("body");
        }catch(IllegalStateException e){
            System.out.println(e.getMessage());
        }
        Error er=new AssertionError("ae");
        try{
            throw er;
        }catch(Error e){
            System.out.println(e.getMessage());
        }

        try{
            k();
        }catch(Exception e){
            System.out.println(e.getClass().getSimpleName());
        }
        try{
            Throwable t=new Exception("w");
            throw new RuntimeException(t);
        }catch(RuntimeException e){
            System.out.println(e.getCause().getMessage());
        }
    }
}
"#,
        expected_output: "m f1\ng A.g\nrr\nmk\nfin\nh\nclose\nbody\nae\nFileNotFoundException\nw\n",
    },
    PositiveCase {
        name: "issue146_ok_wild",
        source: r#"
import java.util.*;

import java.util.function.*;

import java.math.*;

class S{
    Map<String,? extends Number> m=new HashMap<String,Integer>();
    List<Integer> n=new ArrayList<>();
    List<Integer> g(List<?> l){
        List<Integer> r=new ArrayList<>();
        r.add(l.size());
        return r;
    }
    static List<? extends Number> all(){
        return List.of(1,2);
    }
    static List<? super Integer> sink(){
        return new ArrayList<Number>();
    }
    static List<Integer> of(){
        return new ArrayList<>();
    }
}

class Main {
    public static void main(String[] args) {
        Map<String,List<?>> a=new HashMap<>();
        a.put("k",List.of(1));
        System.out.println(a);
        Map<String,? super Integer> b=new HashMap<String,Number>();
        b.put("z",1);
        System.out.println(b);
        List<List<? extends Number>> c=new ArrayList<>();
        c.add(List.of(1,2.0));
        System.out.println(c);
        List<? super Integer> d=new ArrayList<Object>();
        d.add(3);
        System.out.println(d);
        S s=new S();
        s.m.put("q",null);
        System.out.println(s.m);
        s.n.add(1);
        System.out.println(s.n);
        System.out.println(s.g(List.of("a")).size());
        List<Number> z=new ArrayList<>(S.all());
        z.add(9);
        System.out.println(z);
        Map<String,Class<?>> t=new TreeMap<>();
        t.put("i",Integer.class);
        System.out.println(t);
        S.sink().add(4);
        Function<? super String,? extends Number> fn=String::length;
        System.out.println(fn.apply("abc"));
        S.of().add(1);
    }
}
"#,
        expected_output: "{k=[1]}\n{z=1}\n[[1, 2.0]]\n[3]\n{q=null}\n[1]\n1\n[1, 2, 9]\n{i=class java.lang.Integer}\n3\n",
    },
    PositiveCase {
        name: "issue146_pnc_ok",
        source: r#"
import java.math.*;

class Outer{
    private static class In{
        private int v=3;
        static int S=7;
    }
    private enum E{
        A,B}
    private record R(int a){}
    static In mk(){
        return new In();
    }
    static int get(In i){
        return i.v;
    }
    static class Sib{
        int g(){
            return new Outer.In().v+Outer.In.S;
        }
    }
    static Object e(){
        return Outer.E.B;
    }
    static Object r(){
        return new Outer.R(4);
    }
    protected static class P{}
    static class Q{
        int z=1;
    }
}

class Main {
    private static class Node{
        int v;
        Node(int v){
            this.v=v;
        }
    }
    private enum Color{
        RED}
    static class U{
        Main.Node n=new Main.Node(5);
    }
    public static void main(String[] args){
        System.out.println(Outer.get(Outer.mk()));
        System.out.println(new Outer.Sib().g());
        System.out.println(Outer.e()+" "+Outer.r());
        System.out.println(new Main.Node(2).v+" "+Main.Color.RED+" "+new U().n.v);
        System.out.println(new Outer.Q().z);
        var h=Outer.mk();
        System.out.println(h!=null);
        System.out.println(new Outer.P()!=null);
    }
}
"#,
        expected_output: "3\n10\nB R[a=4]\n2 RED 5\n1\ntrue\ntrue\n",
    },
    PositiveCase {
        name: "issue146_thr_ok",
        source: r#"
import java.math.*;

class X{
    static <E extends Exception> void f(E e) throws E {
        throw e;
    }
    static <E extends Exception> void g() throws E {}
    <E extends Throwable> void h(E e) throws E {
        throw e;
    }
}

interface Act<E extends Exception>{
    void run() throws E;
}

class R{
    static <E extends Exception> void ex(Act<E> a) throws E {
        a.run();
    }
}

class Main {
    public static void main(String[] args) {
        try{
            X.f(new java.io.IOException("a"));
        }catch(java.io.IOException e){
            System.out.println(e.getMessage());
        }
        try{
            X.f(new IllegalStateException("b"));
        }catch(IllegalStateException e){
            System.out.println(e.getMessage());
        }

        X.g();
        X.<RuntimeException>g();
        Act<RuntimeException> a=()->System.out.println("run");
        a.run();
        R.ex(a);
        R.ex(()->System.out.println("lam"));
        try{
            R.ex(()->{
                if(true) throw new IllegalStateException("c");
            });
        }catch(IllegalStateException e){
            System.out.println(e.getMessage());
        }

        try{
            R.ex(()->{
                throw new Exception("x");
            });
        }catch(Exception e){
            System.out.println(e.getMessage());
        }
        if(args.length>5) X.f(new RuntimeException());
        try{
            new X().h(new Exception("z"));
        }catch(Exception e){
            System.out.println(e.getMessage());
        }
    }
}
"#,
        expected_output: "a\nb\nrun\nrun\nlam\nc\nx\nz\n",
    },
    PositiveCase {
        name: "issue146_thr_orelse",
        source: r#"
import java.util.*;

import java.math.*;

class Main {
    public static void main(String[] args) {
        Optional<String> o=Optional.of("v");
        System.out.println(o.orElseThrow(()->new IllegalStateException("n")));
        try{
            Optional.empty().orElseThrow(()->new Exception("chk"));
        }catch(Exception e){
            System.out.println(e.getMessage());
        }
    }
}
"#,
        expected_output: "v\nchk\n",
    },
    PositiveCase {
        name: "issue146_wild_ok",
        source: r#"
import java.util.*;

import java.math.*;

class H{
    List<? extends Number> l=new ArrayList<Integer>(List.of(1,2));
    List<? super Integer> s=new ArrayList<Number>();
}

class Main {
    static List<? extends Number> g(){
        return List.of(1,2.5);
    }
    public static void main(String[] a){
        H h=new H();
        h.s.add(3);
        System.out.println(h.s);
        h.l.add(null);
        System.out.println(h.l);
        h.l.remove(0);
        for(Number n:h.l) System.out.println(n);
        for(Number n:g()) System.out.println(n.intValue());
        System.out.println(g().get(1)+" "+g().contains(1)+" "+g().size());
        h.l.clear();
        System.out.println(h.l.isEmpty());
    }
}
"#,
        expected_output: "[3]\n[1, 2, null]\n2\nnull\n1\n2\n2.5 true 2\ntrue\n",
    },
    PositiveCase {
        name: "issue149_bdstr",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        for(String s:new String[]{"1E+3","0.0000001","0.000001","123E-10","0E+3","-1.50E+5","12345","0.00","1E-7","100"}){
            BigDecimal b=new BigDecimal(s);
            System.out.println(b+" "+b.toPlainString()+" "+b.stripTrailingZeros()+" "+b.scale()+" "+b.multiply(b)+" "+b.add(BigDecimal.ONE)+" "+b.setScale(2,RoundingMode.HALF_UP)+" "+b.doubleValue()+" "+b.intValue()+" "+b.negate()+" "+b.precision());
        }
        System.out.println(new BigDecimal("1E+3").equals(new BigDecimal("1000"))+" "+new BigDecimal("1000").divide(new BigDecimal("8"))+" "+new BigDecimal("1E+3").divide(new BigDecimal("8"))+" "+String.format("%s %.2f",new BigDecimal("1E+3"),new BigDecimal("1E+3"))+" "+new BigDecimal("1E+2").compareTo(new BigDecimal("100"))+BigDecimal.valueOf(1e10)+" "+new BigDecimal("5E+1").remainder(new BigDecimal("7"))+" "+new BigDecimal("1E+3").max(BigDecimal.ONE));
    }
}
"#,
        expected_output: "1E+3 1000 1E+3 -3 1E+6 1001 1000.00 1000.0 1000 -1E+3 1\n1E-7 0.0000001 1E-7 7 1E-14 1.0000001 0.00 1.0E-7 0 -1E-7 1\n0.000001 0.000001 0.000001 6 1E-12 1.000001 0.00 1.0E-6 0 -0.000001 1\n1.23E-8 0.0000000123 1.23E-8 10 1.5129E-16 1.0000000123 0.00 1.23E-8 0 -1.23E-8 3\n0E+3 0 0 -3 0E+6 1 0.00 0.0 0 0E+3 1\n-1.50E+5 -150000 -1.5E+5 -3 2.2500E+10 -149999 -150000.00 -150000.0 -150000 1.50E+5 3\n12345 12345 12345 0 152399025 12346 12345.00 12345.0 12345 -12345 5\n0.00 0.00 0 2 0.0000 1.00 0.00 0.0 0 0.00 1\n1E-7 0.0000001 1E-7 7 1E-14 1.0000001 0.00 1.0E-7 0 -1E-7 1\n100 100 1E+2 0 10000 101 100.00 100.0 100 -100 3\nfalse 125 125 1E+3 1000.00 01.0E+10 1 1E+3\n",
    },
    PositiveCase {
        name: "issue149_enumname",
        source: r#"
import java.math.*;

import java.time.*;

enum Op{
    A{
        void f(){}
    }, B, C{
        void f(){}
    };
    void f(){}
}
class W{
    enum In{
        X{}, Y }
}

class Main {
    public static void main(String[] args) {
        for(Op o:Op.values()) System.out.println(o.getClass().getName()+"|"+o.getClass().getSimpleName()+"|"+o.getDeclaringClass()+"|"+o.getClass());
        class Lc{}
        System.out.println(new Lc().getClass().getSimpleName()+new Lc().getClass().getName()+" "+W.In.X.getClass()+new Object(){}
        .getClass().getSimpleName()+"|"+(Op.A.getClass()==Op.class));
    }
}
"#,
        expected_output: "Op$1||class Op|class Op$1\nOp|Op|class Op|class Op\nOp$2||class Op|class Op$2\nLcMain$1Lc class W$In$1|false\n",
    },
    PositiveCase {
        name: "issue149_hash_o",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        Set<Object> s=new HashSet<>();
        for(int i=1;i<9;i++){
            s.add(LocalDate.of(2020,i,i*3));
            s.add(new BigDecimal("1."+i));
            s.add(BigInteger.valueOf(i).pow(20));
            s.add(LocalTime.of(i,i*2));
            s.add(Duration.ofSeconds(i*77));
            s.add(LocalDateTime.of(2021,i,1,i,0,5));
            s.add(BigInteger.valueOf(-i));
            s.add(new BigDecimal("-99999999999999999999."+i));
            s.add(YearMonth.of(2020,i));
        }
        System.out.println(s);
        System.out.println(List.of(LocalDate.of(2020,1,2),new BigDecimal("-1.5"),BigInteger.TEN).hashCode());
        System.out.println(Objects.hash(LocalDate.of(2020,1,2),LocalTime.NOON));
    }
}
"#,
        expected_output: "[-1, 1099511627776, 2021-07-01T07:00:05, 1152921504606846976, 1, -2, PT6M25S, 2021-03-01T03:00:05, -3, -4, -5, -6, -7, 2021-01-01T01:00:05, -8, 05:10, 1048576, 1.7, 1.3, 04:08, -99999999999999999999.2, 95367431640625, PT2M34S, PT8M59S, -99999999999999999999.6, 01:02, 2020-08-24, 08:16, 2020-06-18, 1.8, 2020-04-12, 1.4, PT5M8S, 2020-02-06, -99999999999999999999.3, -99999999999999999999.7, 2021-05-01T05:00:05, 2021-06-01T06:00:05, -99999999999999999999.8, 2021-02-01T02:00:05, 3486784401, 2021-08-01T08:00:05, 02:04, PT1M17S, PT7M42S, 2021-04-01T04:00:05, 1.5, 1.1, 07:14, -99999999999999999999.4, 2020-01, 2020-02, 2020-03, 2020-04, 2020-05, 2020-06, 2020-07, 2020-08, PT3M51S, 06:12, PT10M16S, 2020-07-21, 79792266297612001, 2020-05-15, 1.6, 03:06, 1.2, 2020-03-09, -99999999999999999999.1, 2020-01-03, 3656158440062976, -99999999999999999999.5]\n-319269893\n1347195657\n",
    },
    PositiveCase {
        name: "issue149_k_ops",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        Map<String,Integer> m=new HashMap<>(Map.of("a",1,"b",2));
        Set<String> k=m.keySet();
        Set<Map.Entry<String,Integer>> es=m.entrySet();
        m.put("c",3);
        System.out.println(k+" "+es+k.size()+es.size());
        k.remove("a");
        System.out.println(m+" "+es+k);
        m.put("b",7);
        System.out.println(es);
        k.retainAll(Set.of("b"));
        System.out.println(m+""+es);
        Iterator<String> i=k.iterator();
        i.next();
        i.remove();
        System.out.println(m+""+k+es.isEmpty());
        m.put("q",1);
        for(var e:es) e.setValue(5);
        System.out.println(m+""+k.contains("q")+k.equals(Set.of("q"))+k.hashCode());
        es.removeIf(e->e.getValue()==5);
        System.out.println(m);
        System.out.println(k.stream().count());
    }
}
"#,
        expected_output: "[a, b, c] [a=1, b=2, c=3]33\n{b=2, c=3} [b=2, c=3][b, c]\n[b=7, c=3]\n{b=7}[b=7]\n{}[]true\n{q=5}truetrue113\n{}\n0\n",
    },
    PositiveCase {
        name: "issue149_perf",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

class Main {
    static List<Integer> ms(List<Integer> l){
        if(l.size()<2) return l;
        int h=l.size()/2;
        List<Integer> a=ms(l.subList(0,h)),b=ms(l.subList(h,l.size())),r=new ArrayList<>();
        int i=0,j=0;
        while(i<a.size()&&j<b.size()) r.add(a.get(i)<=b.get(j)?a.get(i++):b.get(j++));
        while(i<a.size()) r.add(a.get(i++));
        while(j<b.size()) r.add(b.get(j++));
        return r;
    }
    public static void main(String[] args) {
        List<Integer> l=new ArrayList<>();
        for(int i=0;i<4000;i++) l.add(i);
        List<Integer> s=l.subList(100,3900);
        long t=0;
        for(int i=0;i<s.size();i++){
            t+=s.get(i);
            s.set(i,i);
        }
        for(int x:s) t+=x;
        System.out.println(t);
        Map<Integer,Integer> m=new HashMap<>();
        for(int i=0;i<4000;i++){
            m.put(i,i);
        }
        for(int v:m.values()){
            t+=v;
        }
        var u=Collections.unmodifiableList(l);
        for(int i=0;i<4000;i++){
            t+=u.get(i)+u.size();
        }
        for(Integer k:new ArrayList<>(m.keySet())) m.keySet().remove(k);
        System.out.println(t+""+m);
        for(int i=0;i<4000;i++) t+=Collections.unmodifiableList(List.of(i,2)).get(0);
        System.out.println(t);
        System.out.println(ms(l.subList(0,512)).size());
    }
}
"#,
        expected_output: "14816200\n46432200{}\n54430200\n512\n",
    },
    PositiveCase {
        name: "issue149_rec_acc",
        source: r#"
import java.math.*;

import java.time.*;

record R(String s){
    public String s(){
        return "<"+s+">";
    }
}

class Main {
    public static void main(String[] args) {
        R r=new R("a");
        if(r instanceof R(String s)) System.out.println(s);
        System.out.println(r+" "+r.equals(new R("a")));
    }
}
"#,
        expected_output: "<a>\nR[s=a] true\n",
    },
    PositiveCase {
        name: "issue149_recacc",
        source: r#"
import java.math.*;

import java.time.*;

record R(String s,Q q){
    public String s(){
        System.out.println("acc");
        return "<"+s+">";
    }
}
record Q(int n){
    public int n(){
        return n*10;
    }
}
record G<T>(T t){
    @Override public T t(){
        System.out.println("g");
        return t;
    }
}
record Pl(int x){
    int dbl(){
        return x*2;
    }
}

class Main {
    public static void main(String[] args) {
        R r=new R("a",new Q(3));
        if(r instanceof R(String s,Q(int n))) System.out.println(s+n);
        System.out.println(switch((Object)r){
            case R(var q,var z) when q.length()>2->q+z;
            default->"no";
        });
        G<String> g=new G<>("k");
        if(g instanceof G<String>(var t)) System.out.println(t.length()+t);
        if(new Pl(1) instanceof Pl(int x)) System.out.println(x);
    }
}
"#,
        expected_output: "acc\n<a>30\nacc\n<a>Q[n=3]\ng\n1k\n1\n",
    },
    PositiveCase {
        name: "issue149_rev",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        List<Integer> l=new ArrayList<>(List.of(1,2,3));
        List<Integer> r=l.reversed();
        l.add(4);
        System.out.println(r);
        r.add(0);
        r.set(0,40);
        System.out.println(l+""+r);
        r.removeFirst();
        r.addFirst(7);
        System.out.println(l+""+r.getFirst()+r.reversed());
        try{
            List.of(1).reversed().add(1);
        }catch(RuntimeException e){
            System.out.println(e.getClass().getSimpleName()+" "+e.getMessage());
        }
        LinkedHashSet<Integer> h=new LinkedHashSet<>(List.of(1,2));
        var hr=h.reversed();
        h.add(3);
        System.out.println(hr);
        LinkedHashMap<Integer,Integer> lm=new LinkedHashMap<>();
        lm.put(1,1);
        var mr=lm.reversed();
        lm.put(2,2);
        System.out.println(mr);
    }
}
"#,
        expected_output: "[4, 3, 2, 1]\n[0, 1, 2, 3, 40][40, 3, 2, 1, 0]\n[0, 1, 2, 3, 7]7[0, 1, 2, 3, 7]\nUnsupportedOperationException null\n[3, 2, 1]\n{2=2, 1=1}\n",
    },
    PositiveCase {
        name: "issue149_sub_iter",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        List<Integer> l=new ArrayList<>(List.of(4,3,2,1));
        List<Integer> s=l.subList(1,4);
        ListIterator<Integer> i=s.listIterator();
        while(i.hasNext()){
            int x=i.next();
            if(x==2) i.remove();
            else i.set(x*10);
        }
        System.out.println(l+""+s);
        s.sort(null);
        System.out.println(l);
        for(int x:s) System.out.print(x+" ");
        System.out.println(s.indexOf(30)+" "+s.contains(4)+s.equals(List.of(10,30))+l.subList(0,0)+s.stream().map(x->x+1).toList());
        List<Integer> a=Arrays.asList(5,4,3);
        a.subList(0,2).sort(null);
        System.out.println(a);
        try{
            a.subList(0,1).add(1);
        }catch(RuntimeException e){
            System.out.println(e.getClass().getSimpleName()+" "+e.getMessage());
        }
        try{
            List.of(1,2).subList(0,1).set(0,1);
        }catch(RuntimeException e){
            System.out.println(e.getClass().getSimpleName()+" "+e.getMessage());
        }
    }
}
"#,
        expected_output: "[4, 30, 10][30, 10]\n[4, 10, 30]\n10 30 1 falsetrue[][11, 31]\n[4, 5, 3]\nUnsupportedOperationException null\nUnsupportedOperationException null\n",
    },
    PositiveCase {
        name: "issue149_sub_ops",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        List<Integer> l=new ArrayList<>(List.of(1,2,3,4,5,6));
        List<Integer> s=l.subList(1,5);
        s.set(0,9);
        System.out.println(l);
        l.set(2,8);
        System.out.println(s);
        s.add(7);
        System.out.println(l+""+s);
        s.remove(Integer.valueOf(8));
        s.remove(0);
        System.out.println(l+""+s);
        Collections.sort(s,Collections.reverseOrder());
        System.out.println(l);
        List<Integer> t=s.subList(0,2);
        t.set(0,100);
        t.add(200);
        System.out.println(l+""+s+t);
        t.clear();
        System.out.println(l+""+s+t);
        s.replaceAll(x->x*2);
        s.removeIf(x->x>10);
        System.out.println(l+""+s);
        Collections.swap(s.subList(0,1),0,0);
        l.add(1);
        try{
            System.out.println(s);
        }catch(RuntimeException e){
            System.out.println(e.getClass().getSimpleName()+" "+e.getMessage());
        }
        try{
            s.size();
        }catch(RuntimeException e){
            System.out.println(e.getClass().getSimpleName()+" "+e.getMessage());
        }
        l.subList(0,2).clear();
        System.out.println(l);
    }
}
"#,
        expected_output: "[1, 9, 3, 4, 5, 6]\n[9, 8, 4, 5]\n[1, 9, 8, 4, 5, 7, 6][9, 8, 4, 5, 7]\n[1, 4, 5, 7, 6][4, 5, 7]\n[1, 7, 5, 4, 6]\n[1, 100, 5, 200, 4, 6][100, 5, 200, 4][100, 5, 200]\n[1, 4, 6][4][]\n[1, 8, 6][8]\nConcurrentModificationException null\nConcurrentModificationException null\n[6, 1]\n",
    },
    PositiveCase {
        name: "issue149_tree",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        TreeMap<Integer,String> t=new TreeMap<>(Map.of(1,"a",2,"b",3,"c",5,"e"));
        var h=t.headMap(3);
        var tl=t.tailMap(3);
        var d=t.descendingMap();
        var sm=t.subMap(2,true,3,true);
        t.put(4,"d");
        t.put(0,"z");
        System.out.println(h+""+tl+d+sm);
        h.put(-1,"y");
        System.out.println(t+""+d);
        try{
            h.put(9,"q");
        }catch(RuntimeException e){
            System.out.println(e.getClass().getSimpleName()+" "+e.getMessage());
        }
        System.out.println(t);
        h.remove(1);
        tl.clear();
        System.out.println(t+""+h+tl+d+sm);
        d.put(8,"h");
        System.out.println(t+""+tl+d.firstKey());
        h.keySet().remove(0);
        h.values().remove("b");
        System.out.println(t+""+h);
        d.descendingMap().put(6,"f");
        System.out.println(t);
        var dk=t.descendingKeySet();
        t.put(7,"g");
        System.out.println(dk);
        t.headMap(7).headMap(6).clear();
        System.out.println(t);
        h.merge(-5,"m",String::concat);
        System.out.println(t+""+h.size()+h.isEmpty());
    }
}
"#,
        expected_output: "{0=z, 1=a, 2=b}{3=c, 4=d, 5=e}{5=e, 4=d, 3=c, 2=b, 1=a, 0=z}{2=b, 3=c}\n{-1=y, 0=z, 1=a, 2=b, 3=c, 4=d, 5=e}{5=e, 4=d, 3=c, 2=b, 1=a, 0=z, -1=y}\nIllegalArgumentException key out of range\n{-1=y, 0=z, 1=a, 2=b, 3=c, 4=d, 5=e}\n{-1=y, 0=z, 2=b}{-1=y, 0=z, 2=b}{}{2=b, 0=z, -1=y}{2=b}\n{-1=y, 0=z, 2=b, 8=h}{8=h}8\n{-1=y, 8=h}{-1=y}\n{-1=y, 6=f, 8=h}\n[8, 7, 6, -1]\n{6=f, 7=g, 8=h}\n{-5=m, 6=f, 7=g, 8=h}1false\n",
    },
    PositiveCase {
        name: "issue149_tset",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        TreeSet<Integer> t=new TreeSet<>(List.of(1,3,5,7));
        SortedSet<Integer> h=t.headSet(5);
        var tl=t.tailSet(5);
        var d=t.descendingSet();
        t.add(4);
        t.add(9);
        System.out.println(h+""+tl+d);
        h.add(2);
        tl.remove(7);
        System.out.println(t+""+d);
        try{
            h.add(8);
        }catch(RuntimeException e){
            System.out.println(e.getClass().getSimpleName()+" "+e.getMessage());
        }
        d.pollFirst();
        h.clear();
        System.out.println(t+""+h+tl+d);
        t.subSet(4,6).removeIf(x->x==5);
        System.out.println(t+""+tl);
        d.addAll(List.of(1,2));
        System.out.println(t+""+h+h.last());
        Iterator<Integer> i=h.iterator();
        i.next();
        i.remove();
        System.out.println(t);
        System.out.println(new TreeSet<>(h)+""+h.equals(Set.of(2)));
    }
}
"#,
        expected_output: "[1, 3, 4][5, 7, 9][9, 7, 5, 4, 3, 1]\n[1, 2, 3, 4, 5, 9][9, 5, 4, 3, 2, 1]\nIllegalArgumentException key out of range\n[5][][5][5]\n[][]\n[1, 2][1, 2]2\n[2]\n[2]true\n",
    },
    PositiveCase {
        name: "issue149_unm",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

class Bag{
    private final List<String> xs=new ArrayList<>();
    List<String> items(){
        return Collections.unmodifiableList(xs);
    }
    void add(String s){
        xs.add(s);
    }
}

class Main {
    public static void main(String[] args) {
        List<Integer> l=new ArrayList<>();
        List<Integer> u=Collections.unmodifiableList(l);
        for(int i=0;i<3;i++) l.add(i);
        System.out.println(u+""+u.size()+u.get(1));
        try{
            u.add(1);
        }catch(RuntimeException e){
            System.out.println(e.getClass().getSimpleName()+" "+e.getMessage());
        }
        try{
            u.set(0,1);
        }catch(RuntimeException e){
            System.out.println(e.getClass().getSimpleName()+" "+e.getMessage());
        }
        Map<String,Integer> m=new HashMap<>();
        Map<String,Integer> um=Collections.unmodifiableMap(m);
        m.put("a",1);
        System.out.println(um+""+um.get("a")+um.keySet()+um.containsKey("a")+um.size());
        try{
            um.put("a",1);
        }catch(RuntimeException e){
            System.out.println(e.getClass().getSimpleName()+" "+e.getMessage());
        }
        Set<Integer> s=new TreeSet<>();
        Set<Integer> us=Collections.unmodifiableSet(s);
        s.add(3);
        System.out.println(us+""+us.contains(3));
        try{
            us.add(1);
        }catch(RuntimeException e){
            System.out.println(e.getClass().getSimpleName()+" "+e.getMessage());
        }
        Bag b=new Bag();
        List<String> it=b.items();
        b.add("x");
        System.out.println(it+" "+b.items().size());
        l.clear();
        System.out.println(u.isEmpty());
        for(int x:u) System.out.println(x);
        l.add(1);
        u.forEach(System.out::println);
        System.out.println(u.stream().count()+u.toString()+u.equals(l)+l.equals(u));
    }
}
"#,
        expected_output: "[0, 1, 2]31\nUnsupportedOperationException null\nUnsupportedOperationException null\n{a=1}1[a]true1\nUnsupportedOperationException null\n[3]true\nUnsupportedOperationException null\n[x] 1\ntrue\n1\n1[1]truetrue\n",
    },
    PositiveCase {
        name: "issue149_v_cme",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        Map<String,Integer> m=new HashMap<>(Map.of("a",1,"b",2,"c",3));
        try{
            for(int x:m.values()) m.remove("b");
        }catch(RuntimeException e){
            System.out.println(e.getClass().getSimpleName()+" "+e.getMessage());
        }
        try{
            for(String x:m.keySet()) m.put(x+"1",1);
        }catch(RuntimeException e){
            System.out.println(e.getClass().getSimpleName()+" "+e.getMessage());
        }
        for(String x:m.keySet()) m.put(x,0);
        System.out.println(m);
        try{
            for(var e:m.entrySet()) m.clear();
        }catch(RuntimeException e){
            System.out.println(e.getClass().getSimpleName()+" "+e.getMessage());
        }
    }
}
"#,
        expected_output: "ConcurrentModificationException null\nConcurrentModificationException null\n{a1=0, a=0, c=0}\nConcurrentModificationException null\n",
    },
    PositiveCase {
        name: "issue149_v_iter",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        Map<String,Integer> m=new TreeMap<>(Map.of("a",1,"b",2,"c",2,"d",4));
        Iterator<Integer> i=m.values().iterator();
        while(i.hasNext()) if(i.next()==2) i.remove();
        System.out.println(m);
        for(int x:m.values()) System.out.print(x);
        System.out.println();
        m.values().forEach(System.out::println);
        int[] s={0};
        for(Integer x:m.values()) s[0]+=x;
        System.out.println(s[0]);
        System.out.println(Collections.max(m.values())+" "+new ArrayList<>(m.values())+m.values().toArray().length);
        System.out.println(new ArrayList<>(m.values()).equals(List.of(1,4))+" "+String.valueOf(m.values()));
        List<Integer> l=new ArrayList<>(m.values());
        l.add(5);
        l.addAll(m.values());
        l.removeAll(m.values());
        System.out.println(l+" "+m);
        System.out.println(m.values().stream().sorted(Comparator.reverseOrder()).toList());
        System.out.println(m.values().containsAll(List.of(1,4)));
    }
}
"#,
        expected_output: "{a=1, d=4}\n14\n1\n4\n5\n4 [1, 4]2\ntrue [1, 4]\n[5] {a=1, d=4}\n[4, 1]\ntrue\n",
    },
    PositiveCase {
        name: "issue149_v_obj",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

class A{
    int v;
    A(int v){
        this.v=v;
    }
    public boolean equals(Object o){
        return o instanceof A a && a.v==v;
    }
    public int hashCode(){
        return v;
    }
    public String toString(){
        return "A"+v;
    }
}

class Main {
    public static void main(String[] args) {
        A x=new A(1),y=new A(1);
        Map<Integer,A> m=new TreeMap<>();
        m.put(1,x);
        m.put(2,y);
        m.put(3,x);
        System.out.println(m.values().remove(new A(1))+" "+m);
        m.values().remove(y);
        System.out.println(m);
        for(A a:m.values()) a.v++;
        System.out.println(m);
    }
}
"#,
        expected_output: "true {2=A1, 3=A1}\n{3=A1}\n{3=A2}\n",
    },
    PositiveCase {
        name: "issue149_v_ops",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        Map<String,Integer> m=new TreeMap<>(Map.of("a",1,"b",2,"c",2,"d",4));
        System.out.println(m.values().remove(2)+" "+m);
        m.values().removeIf(x->x>3);
        System.out.println(m);
        m.values().retainAll(List.of(1));
        System.out.println(m);
        Collection<Integer> v=m.values();
        m.put("z",9);
        System.out.println(v+" "+v.size()+v.contains(9));
        m.put("z",10);
        System.out.println(v+""+v.stream().mapToInt(x->x).sum());
        try{
            v.add(3);
        }catch(RuntimeException e){
            System.out.println(e.getClass().getSimpleName()+" "+e.getMessage());
        }
        try{
            m.keySet().add("q");
        }catch(RuntimeException e){
            System.out.println(e.getClass().getSimpleName()+" "+e.getMessage());
        }
        System.out.println(m);
        v.clear();
        System.out.println(m+""+v+v.isEmpty());
    }
}
"#,
        expected_output: "true {a=1, c=2, d=4}\n{a=1, c=2}\n{a=1}\n[1, 9] 2true\n[1, 10]11\nUnsupportedOperationException null\nUnsupportedOperationException null\n{a=1, z=10}\n{}[]true\n",
    },
    PositiveCase {
        name: "issue149_view_mod_self",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        List<Integer> l=new ArrayList<>(List.of(1,2,3,4));
        l.addAll(l.subList(0,2));
        System.out.println(l);
        l.removeAll(new ArrayList<>(l.subList(0,1)));
        System.out.println(l);
        Map<Integer,Integer> m=new HashMap<>(Map.of(1,2,2,3));
        m.keySet().removeAll(m.values());
        System.out.println(m);
        List<List<Integer>> parts=new ArrayList<>();
        for(int i=0;i<l.size();i+=2) parts.add(l.subList(i,Math.min(i+2,l.size())));
        System.out.println(parts);
        l.set(0,99);
        System.out.println(parts.get(0));
        System.out.println(parts);
    }
}
"#,
        expected_output: "[1, 2, 3, 4, 1, 2]\n[2, 3, 4, 2]\n{1=2}\n[[2, 3], [4, 2]]\n[99, 3]\n[[99, 3], [4, 2]]\n",
    },
    PositiveCase {
        name: "issue150_ac_all",
        source: r#"
import java.io.*;

import java.time.temporal.*;

import java.util.*;

import java.math.*;

import java.time.*;

class Res implements AutoCloseable{
    String n;
    Res(String n){
        this.n=n;
    }
    @Override public void close(){
        System.out.println("close "+n);
    }
}

class Main {
    static void use(AutoCloseable a){
        try(a){
            System.out.println("u");
        }catch(Exception e){
            System.out.println("ex "+e.getMessage());
        }
    }
    public static void main(String[] args) {
        AutoCloseable r=()->System.out.println("c");
        try(r){
            System.out.println("b");
        } catch(Exception e){}
        List<AutoCloseable> l=new ArrayList<>();
        l.add(r);
        l.add(new Res("x"));
        for(AutoCloseable a:l) try(a){
            System.out.println("in");
        }catch(Exception e){
            System.out.println(e.getMessage());
        }
        use(()->{
            throw new Exception("boom");
        });
        use(new Res("y"));
        Object o=new Res("z");
        System.out.println((o instanceof AutoCloseable)+" "+(o instanceof java.io.Closeable));
        try(Res q=new Res("w");var z=new Res("v")){
            System.out.println(q.n+z.n);
        }
        AutoCloseable n=null;
        try(n){
            System.out.println("null ok");
        }catch(Exception e){}
    }
}
"#,
        expected_output: "b\nc\nin\nc\nin\nclose x\nu\nex boom\nu\nclose y\ntrue false\nwv\nclose v\nclose w\nnull ok\n",
    },
    PositiveCase {
        name: "issue150_ac_cl",
        source: r#"
import java.io.*;

import java.time.temporal.*;

import java.math.*;

import java.time.*;

class C2 implements Closeable{
    public void close() throws IOException{
        throw new IOException("io");
    }
}

class Main {
    public static void main(String[] args) {
        Closeable c=()->System.out.println("cc");
        try(c){
            System.out.println("x");
        }catch(IOException e){}
        try(C2 d=new C2()){
            System.out.println("y");
        }catch(IOException e){
            System.out.println(e.getMessage());
        }
        AutoCloseable up=new C2();
        try{
            up.close();
        }catch(Exception e){
            System.out.println(e.getClass().getSimpleName()+" "+e.getMessage());
        }
    }
}
"#,
        expected_output: "x\ncc\ny\nio\nIOException io\n",
    },
    PositiveCase {
        name: "issue150_ar_len",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        int[][] j={{1},{2,3}};
        System.out.println(Arrays.stream(j).mapToInt(r->r.length).sum());
    }
}
"#,
        expected_output: "3\n",
    },
    PositiveCase {
        name: "issue150_arr2",
        source: r#"
import java.io.*;

import java.time.temporal.*;

import java.util.*;

import java.util.stream.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        int[][] j={{1},{2,3}};
        System.out.println(Arrays.stream(j).mapToInt(r->r.length).sum());
        System.out.println(Arrays.stream(j).flatMapToInt(Arrays::stream).sum());
        System.out.println(Arrays.stream(j).map(r->r[0]).toList());
        String[][] s={{"a","b"},{"c"}};
        System.out.println(Arrays.stream(s).flatMap(Arrays::stream).collect(Collectors.joining()));
        System.out.println(Arrays.stream(j).map(Arrays::toString).toList());
        for(int[] r:Arrays.stream(j).filter(r->r.length>1).toList()) System.out.println(r[1]);
    }
}
"#,
        expected_output: "3\n6\n[1, 2]\nabc\n[[1], [2, 3]]\n3\n",
    },
    PositiveCase {
        name: "issue150_bi_dr",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        System.out.println(BigInteger.TEN.divideAndRemainder(BigInteger.valueOf(3))[1]);
    }
}
"#,
        expected_output: "1\n",
    },
    PositiveCase {
        name: "issue150_biint",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        BigInteger f=BigInteger.ONE;
        for(int i=1;i<=25;i++) f=f.multiply(BigInteger.valueOf(i));
        System.out.println(f+" "+f.mod(BigInteger.valueOf(1000007))+" "+f.toString(16)+" "+f.bitLength()+" "+f.gcd(BigInteger.valueOf(48))+" "+BigInteger.TWO.pow(70).subtract(BigInteger.TEN).negate()+" "+BigInteger.valueOf(17).isProbablePrime(10)+" "+f.divideAndRemainder(BigInteger.valueOf(7919))[1]+" "+f.sqrt()+" "+BigInteger.valueOf(6).and(BigInteger.valueOf(3))+BigInteger.valueOf(6).shiftLeft(3)+" "+f.longValue()+" "+new BigInteger("ff",16)+f.signum());
    }
}
"#,
        expected_output: "15511210043330985984000000 913534 cd4a0619fb0907bc00000 84 48 -1180591620717411303414 true 5806 3938427356614 248 7034535277573963776 2551\n",
    },
    PositiveCase {
        name: "issue150_date2",
        source: r#"
import java.io.*;

import java.time.temporal.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        LocalDate d=LocalDate.of(2024,2,14);
        System.out.println(d.until(LocalDate.of(2025,3,1))+" "+d.until(LocalDate.of(2025,3,1),ChronoUnit.DAYS)+" "+d.with(TemporalAdjusters.lastDayOfMonth())+" "+d.with(TemporalAdjusters.firstDayOfNextMonth())+" "+d.with(java.time.temporal.TemporalAdjusters.firstDayOfYear())+d.with(TemporalAdjusters.lastDayOfYear())+d.with(TemporalAdjusters.firstDayOfMonth()));
        for(DayOfWeek w:DayOfWeek.values()) System.out.println(d.with(TemporalAdjusters.next(w))+" "+d.with(TemporalAdjusters.nextOrSame(w))+" "+d.with(TemporalAdjusters.previous(w))+" "+d.with(TemporalAdjusters.previousOrSame(w))+" "+d.with(TemporalAdjusters.firstInMonth(w))+" "+d.with(TemporalAdjusters.lastInMonth(w)));
        TemporalAdjuster ta=TemporalAdjusters.next(DayOfWeek.MONDAY);
        System.out.println(d.with(ta).getDayOfWeek());
        System.out.println(d.hashCode()+" "+LocalTime.of(1,2,3).hashCode()+" "+d.atTime(1,2).hashCode()+" "+Duration.ofSeconds(-5,3).hashCode()+" "+Period.of(1,2,3).hashCode()+" "+YearMonth.of(2020,2).hashCode()+" "+Year.of(2020).hashCode());
    }
}
"#,
        expected_output: "P1Y15D 381 2024-02-29 2024-03-01 2024-01-012024-12-312024-02-01\n2024-02-19 2024-02-19 2024-02-12 2024-02-12 2024-02-05 2024-02-26\n2024-02-20 2024-02-20 2024-02-13 2024-02-13 2024-02-06 2024-02-27\n2024-02-21 2024-02-14 2024-02-07 2024-02-14 2024-02-07 2024-02-28\n2024-02-15 2024-02-15 2024-02-08 2024-02-08 2024-02-01 2024-02-29\n2024-02-16 2024-02-16 2024-02-09 2024-02-09 2024-02-02 2024-02-23\n2024-02-17 2024-02-17 2024-02-10 2024-02-10 2024-02-03 2024-02-24\n2024-02-18 2024-02-18 2024-02-11 2024-02-11 2024-02-04 2024-02-25\nMONDAY\n4145294 -736645790 561517548 157 197121 268437476 2020\n",
    },
    PositiveCase {
        name: "issue150_dur",
        source: r#"
import java.io.*;

import java.time.temporal.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        System.out.println(Duration.ofSeconds(-5,3)+" "+Duration.ofSeconds(5000000000L)+" "+Duration.ofMillis(-1)+" "+Duration.ofMillis(1500)+" "+Duration.ofNanos(-1)+" "+Duration.ofDays(2)+" "+Duration.ofHours(-3)+" "+Duration.ofMinutes(90)+" "+Duration.ofSeconds(1,2000000000L).toMillis()+" "+Duration.ofMillis(-1500).toMillis()+" "+Duration.ofMillis(-1500).getSeconds());
    }
}
"#,
        expected_output: "PT-4.999999997S PT1388888H53M20S PT-0.001S PT1.5S PT-0.000000001S PT48H PT-3H PT1H30M 3000 -1500 -2\n",
    },
    PositiveCase {
        name: "issue150_fmt_alt",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        System.out.println(String.format("%#x %#o",255,8));
    }
}
"#,
        expected_output: "0xff 010\n",
    },
    PositiveCase {
        name: "issue150_hash_date",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        System.out.println(LocalDate.of(2020,1,1).hashCode());
        System.out.println(LocalTime.of(1,2,3).hashCode());
        System.out.println(LocalDateTime.of(2020,1,1,1,2).hashCode());
        System.out.println(Duration.ofSeconds(5).hashCode());
        System.out.println(new BigInteger("12345678901234567890").hashCode());
        System.out.println(DayOfWeek.MONDAY);
    }
}
"#,
        expected_output: "4137025\n-736645790\n561541923\n5\n-1436577082\nMONDAY\n",
    },
    PositiveCase {
        name: "issue150_init_arr",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        int[][] j={{1},{2,3},{}};
        int s=0;
        for(int[] r:j) for(int v:r) s+=v;
        System.out.println(s+" "+j[2].length);
        int[][][] c=new int[2][3][];
        System.out.println(c[1][2]);
        char[][] g=new char[2][2];
        System.out.println((int)g[0][0]);
        String[][] t={{"a"},null};
        System.out.println(t[1]==null);
        boolean[] b=new boolean[1];
        b[0]|=true;
        System.out.println(b[0]);
        System.out.println(Arrays.stream(j).mapToInt(r->r.length).sum());
        System.out.println(Arrays.asList(1,2).toArray().length);
        List<int[]> l=new ArrayList<>();
        l.add(new int[]{4});
        System.out.println(l.get(0)[0]++ +l.get(0)[0]);
        int[] x={3,1,2};
        Arrays.sort(x,0,2);
        System.out.println(Arrays.toString(x)+Arrays.stream(x).max().getAsInt());
    }
}
"#,
        expected_output: "6 0\nnull\n0\ntrue\ntrue\n3\n2\n9\n[1, 3, 2]3\n",
    },
    PositiveCase {
        name: "issue150_mc",
        source: r#"
import java.io.*;

import java.time.temporal.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        BigDecimal a=new BigDecimal("1.10"),b=new BigDecimal("3");
        MathContext mc=new MathContext(5);
        System.out.println(a.divide(b,mc)+" "+a.divide(b,MathContext.DECIMAL32)+" "+a.divide(b,MathContext.DECIMAL128)+" "+new BigDecimal("6").divide(b,mc)+" "+new BigDecimal("600").divide(b,mc)+" "+new BigDecimal("1000").divide(new BigDecimal("8"),mc)+" "+new BigDecimal("2E+3").divide(b,mc));
        System.out.println(new BigDecimal("123456.789").round(mc)+" "+new BigDecimal("99999.9").round(mc)+" "+new BigDecimal("0.000123456").round(new MathContext(3,RoundingMode.DOWN))+" "+a.multiply(b,new MathContext(1))+" "+a.add(b,new MathContext(2)));
        System.out.println(mc+" "+mc.getPrecision()+" "+MathContext.DECIMAL64.getRoundingMode()+" "+BigDecimal.ZERO.divide(b,mc)+" "+new BigDecimal("1").divide(new BigDecimal("0.0003"),mc));
        try{
            a.divide(BigDecimal.ZERO,mc);
        }catch(Exception e){
            System.out.println(e.getClass().getSimpleName()+" "+e.getMessage());
        }
        System.out.println(a.unscaledValue()+" "+new BigDecimal("-12.9").toBigInteger()+" "+a.movePointLeft(3)+" "+a.movePointRight(1)+" "+a.movePointRight(4)+" "+b.movePointLeft(0)+" "+a.hashCode()+" "+a.negate().hashCode()+" "+new BigDecimal("123456789012345678901").hashCode());
        BigInteger[] qr=BigInteger.valueOf(-17).divideAndRemainder(BigInteger.valueOf(5));
        System.out.println(qr[0]+" "+qr[1]+" "+qr.length);
        try{
            BigInteger.ONE.divideAndRemainder(BigInteger.ZERO);
        }catch(Exception e){
            System.out.println(e.getClass().getSimpleName()+" "+e.getMessage());
        }
        System.out.println(BigInteger.valueOf(-17).hashCode()+" "+new BigInteger("123456789012345678901").hashCode());
    }
}
"#,
        expected_output: "0.36667 0.3666667 0.3666666666666666666666666666666667 2 200 125 666.67\n1.2346E+5 1.0000E+5 0.000123 3 4.1\nprecision=5 roundingMode=HALF_UP 5 HALF_EVEN 0 3333.3\nArithmeticException Division by zero\n110 -12 0.00110 11.0 11000 3 3412 -3408 1337890790\n-3 -2 2\nArithmeticException BigInteger divide by zero\n-17 -1480862886\n",
    },
    PositiveCase {
        name: "issue150_misc2",
        source: r#"
import java.io.*;

import java.time.temporal.*;

import java.util.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        System.out.println(new StringBuilder("a").appendCodePoint(66).appendCodePoint(0x1F600).append("z"));
        System.out.println(String.format("%#x %#o %#X %#x|%#8x|%-#8x|%#08x",255,8,255,10L,1,2,3));
        System.out.println(System.getProperty("nope")+System.getProperty("nope","d")+System.getenv("NOPE_X"));
        System.out.println(System.getProperty("line.separator").length());
        System.out.println(Arrays.toString(Month.values()));
    }
}
"#,
        expected_output: "aB😀z\n0xff 010 0XFF 0xa|     0x1|0x2     |0x000003\nnulldnull\n1\n[JANUARY, FEBRUARY, MARCH, APRIL, MAY, JUNE, JULY, AUGUST, SEPTEMBER, OCTOBER, NOVEMBER, DECEMBER]\n",
    },
    PositiveCase {
        name: "issue150_mr_bound",
        source: r#"
import java.io.*;

import java.time.temporal.*;

import java.util.*;

import java.util.function.*;

import java.util.stream.*;

import java.math.*;

import java.time.*;

class Pr{
    String p;
    Pr(String p){
        this.p=p;
        System.out.println("new "+p);
    }
    void show(String s){
        System.out.println(p+s);
    }
    void go(){
        System.out.println("go"+p);
    }
}

class Main {
    static String nul(){
        return null;
    }
    static String mk(){
        System.out.println("mk");
        return "hello";
    }
    public static void main(String[] args) {
        Supplier<String> s="abc"::toUpperCase;
        System.out.println(s.get());
        Function<String,Boolean> f=mk()::startsWith;
        System.out.println(f.apply("h")+""+f.apply("x"));
        Consumer<String> c=new Pr("p")::show;
        c.accept("1");
        List.of("a","b").forEach(new Pr("q")::show);
        System.out.println(Stream.of(1,2,3).filter(List.of(1,3)::contains).toList());
        try{
            Supplier<Integer> z=nul()::length;
        }catch(Exception e){
            System.out.println(e.getClass().getSimpleName()+" "+e.getMessage());
        }
        List<Supplier<String>> l=new ArrayList<>();
        for(int i=0;i<3;i++) l.add(String.valueOf(i)::trim);
        for(var x:l) System.out.print(x.get());
        System.out.println();
        Runnable r=(new Pr("w"))::go;
        r.run();
        Predicate<String> p=Set.of("a")::contains;
        System.out.println(p.test("a"));
        System.out.println(Stream.of("x","y").map("k"::concat).toList());
        Pr[] ar={new Pr("arr")};
        Runnable r2=ar[0]::go;
        ar[0]=null;
        r2.run();
    }
}
"#,
        expected_output: "ABC\nmk\ntruefalse\nnew p\np1\nnew q\nqa\nqb\n[1, 3]\nNullPointerException null\n012\nnew w\ngow\ntrue\n[kx, ky]\nnew arr\ngoarr\n",
    },
    PositiveCase {
        name: "issue150_mr_sup",
        source: r#"
import java.util.function.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        Supplier<String> b="abc"::toUpperCase;
        System.out.println(b.get());
    }
}
"#,
        expected_output: "ABC\n",
    },
    PositiveCase {
        name: "issue150_mref",
        source: r#"
import java.util.*;

import java.util.function.*;

import java.math.*;

import java.time.*;

class W{
    String s;
    W(String s){
        this.s=s;
    }
}

class Main {
    public static void main(String[] args) {
        Function<String,Integer> f=Integer::parseInt;
        Supplier<List<String>> s=ArrayList::new;
        Function<Integer,int[]> mk=int[]::new;
        BiFunction<String,String,Boolean> eq=String::equals;
        UnaryOperator<String> up=String::toUpperCase;
        System.out.println(f.andThen(x->x+1).compose((String q)->q+"0").apply("1")+""+s.get()+mk.apply(3).length+eq.apply("a","a")+up.apply("q"));
        IntBinaryOperator m=Math::max;
        System.out.println(m.applyAsInt(2,3));
        Predicate<String> p=String::isEmpty;
        System.out.println(p.negate().and(x->x.length()>1).or(x->false).test("ab")+" "+Predicate.not(p).test("")+" "+Predicate.isEqual("a").test("a"));
        ToIntFunction<String> tl=String::length;
        System.out.println(tl.applyAsInt("abc"));
        BinaryOperator<Integer> mx=BinaryOperator.maxBy(Comparator.naturalOrder());
        System.out.println(mx.apply(1,2));
        Function<String,W> c=W::new;
        System.out.println(c.apply("w").s);
        Supplier<String> bd="abc"::toUpperCase;
        System.out.println(bd.get());
    }
}
"#,
        expected_output: "11[]3trueQ\n3\ntrue false true\n3\n2\nw\nABC\n",
    },
    PositiveCase {
        name: "issue150_op_fm",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        Optional<String> o=Optional.of("x");
        System.out.println(o.flatMap(s->Optional.<String>empty()).orElse("e")+1);
    }
}
"#,
        expected_output: "e1\n",
    },
    PositiveCase {
        name: "issue150_opt",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        Optional<String> o=Optional.of("x");
        System.out.println(o.map(String::length).filter(n->n>1).or(()->Optional.of(7)).get()+o.flatMap(s->Optional.<String>empty()).orElse("e")+o.isEmpty()+o.stream().count()+Optional.ofNullable((String)null).map(String::length));
        o.ifPresentOrElse(System.out::println,()->{});
        try{
            Optional.empty().get();
        }catch(NoSuchElementException e){
            System.out.println(e.getMessage());
        }
        try{
            Optional.empty().orElseThrow();
        }catch(NoSuchElementException e){
            System.out.println(e.getMessage());
        }
        OptionalInt i=OptionalInt.of(3);
        System.out.println(i+" "+i.orElse(1)+OptionalDouble.empty());
    }
}
"#,
        expected_output: "7efalse1Optional.empty\nx\nNo value present\nNo value present\nOptionalInt[3] 3OptionalDouble.empty\n",
    },
    PositiveCase {
        name: "issue150_sb_cp",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        System.out.println(new StringBuilder().appendCodePoint(65));
    }
}
"#,
        expected_output: "A\n",
    },
    PositiveCase {
        name: "issue150_sy_prop",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        System.out.println(System.getProperty("nope")+System.getProperty("nope","d"));
    }
}
"#,
        expected_output: "nulld\n",
    },
    PositiveCase {
        name: "issue150_tyargs",
        source: r#"
import java.io.*;

import java.time.temporal.*;

import java.util.*;

import java.util.stream.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        Optional<String> o=Optional.of("x");
        System.out.println(o.flatMap(s->Optional.<String>empty()).orElse("e")+1);
        System.out.println(Optional.<Integer>empty().map(x->x+1).orElse(5)+1);
        System.out.println(Collections.<String>emptyList().size());
        List<String> l=o.isPresent()?List.<String>of():null;
        System.out.println(l);
        System.out.println(Stream.<Integer>empty().mapToInt(x->x).sum());
        System.out.println(Stream.of(1,2).flatMap(x->x>1?Stream.of(x):Stream.<Integer>empty()).map(x->x*2).toList());
        Map<String,List<Integer>> m=Map.<String,List<Integer>>of();
        System.out.println(m);
        var v=Optional.<List<String>>empty();
        System.out.println(v.map(x->x.get(0).length()).isPresent());
    }
}
"#,
        expected_output: "e1\n6\n0\n[]\n0\n[4]\n{}\nfalse\n",
    },
    PositiveCase {
        name: "issue151_cmp",
        source: r#"
import java.math.*;

import java.time.*;

interface I1{}
enum E implements I1{
    A,B}
class P1{}
class P2 extends P1{}

class Main {
    static <T extends P1> boolean g(T a,P2 b){
        return a==b;
    }
    public static void main(String[] args) {
        E e=E.A;
        Object o=e;
        I1 i=e;
        System.out.println((e==E.A)+" "+(o==E.A)+" "+(i==E.A)+" "+(e!=E.B)+" "+(e==null));
        P1 p=new P1();
        P2 q=new P2();
        P1 r=q;
        System.out.println((p==q)+" "+(r==q));
        I1 z=null;
        System.out.println(z==p);
        System.out.println(g(q,q));
        if(q instanceof P2 w && w==r) System.out.println("w");
    }
}
"#,
        expected_output: "true true true true false\nfalse true\nfalse\ntrue\nw\n",
    },
    PositiveCase {
        name: "issue151_decl",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        boolean a=true;
        if(a){
            int x=1;
            System.out.println(x);
        } else {
            int y;
        }
        if(a) a=false;
        else ;
        for(int i=0,j=5;i<j;i++,j--) System.out.println(i+j);
        var p=1;
        var q=2;
        int s=1,t=2;
        l: for(;;){
            break l;
        } while(a) {
            class Z{}
        }
        do {
            int u=3;
            System.out.println(u);
        } while(a);
        for(var e:List.of(1)) System.out.println(e);
        System.out.println(p+q+s+t);
    }
}
"#,
        expected_output: "1\n5\n5\n5\n3\n1\n6\n",
    },
    PositiveCase {
        name: "issue151_enumc",
        source: r#"
import java.math.*;

import java.time.*;

enum E{
    A(1),B;
    final int v;
    private E(int v){
        this.v=v;
    }
    E(){
        this(9);
    }
}
interface I{
    private int p(){
        return 3;
    }
    private static int q(){
        return 4;
    }
    default int d(){
        return p();
    }
    static void s(){
        System.out.println(q());
    }
}
class Gx<T>{
    static class Ex extends Exception{}
}
class M1 implements Comparable<M1>,I{
    public int compareTo(M1 o){
        return 0;
    }
}

class Main {
    public static void main(String[] args) {
        System.out.println(E.A.v+E.B.v);
        I.s();
        System.out.println(new I(){}
        .d());
    }
}
"#,
        expected_output: "10\n4\n3\n",
    },
    PositiveCase {
        name: "issue151_enumc2",
        source: r#"
import java.math.*;

import java.time.*;

enum Op{
    ADD("+"){
        int ap(int x){
            return x+n;
        }
    },NEG{
        int ap(int x){
            return -x;
        }
    },MUL("*",5){
        int ap(int x){
            return x*n;
        }
    };
    final String s;
    final int n;
    Op(){
        this("neg");
        System.out.println("d");
    }
    Op(String s){
        this(s,s.length());
    }
    Op(String s,int n){
        this.s=s;
        this.n=n;
    }
    abstract int ap(int x);
}
enum Lv{
    LO,HI(5),V(1,2,3);
    int v=7;
    Lv(){
    }
    Lv(int x){
        v=x;
    }
    Lv(int... x){
        v+=x.length;
    }
}

class Main {
    public static void main(String[] args) {
        for(Op o:Op.values()) System.out.println(o+" "+o.s+" "+o.n+" "+o.ap(3)+" "+o.ordinal()+" "+o.getDeclaringClass().getSimpleName());
        System.out.println(Lv.valueOf("HI").v+Lv.LO.v+Lv.V.v+" "+Lv.HI.compareTo(Lv.LO));
    }
}
"#,
        expected_output: "d\nADD + 1 4 0 Op\nNEG neg 3 -3 1 Op\nMUL * 5 15 2 Op\n22 1\n",
    },
    PositiveCase {
        name: "issue151_fi",
        source: r#"
import java.util.*;

import java.util.function.*;

import java.math.*;

import java.time.*;

@FunctionalInterface interface F1{
    int ap(int x);
    default int tw(int x){
        return ap(ap(x));
    }
    static void z(){}
    boolean equals(Object o);
    String toString();
    private void p(){}
}
@FunctionalInterface interface F2<T>{
    int go(T t);
}
@FunctionalInterface interface F3 extends Runnable{}
@FunctionalInterface interface Cmp extends Comparator<Integer>{}
interface Ba{
    int v();
}
@FunctionalInterface interface F4 extends Ba{}
@FunctionalInterface interface F5 extends Ba{
    int v();
}

class Main {
    public static void main(String[] args) {
        F1 f=x->x+1;
        System.out.println(f.ap(1)+" "+f.tw(2));
        F2<String> g=String::length;
        System.out.println(g.go("abc"));
        F3 h=()->System.out.println("h");
        h.run();
        F4 j=()->5;
        System.out.println(j.v());
    }
}
"#,
        expected_output: "2 4\n3\nh\n5\n",
    },
    PositiveCase {
        name: "issue151_fi_obj",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

interface F{
    int ap(int x);
    boolean equals(Object o);
    String toString();
    int hashCode();
}
class Im implements F{
    public int ap(int x){
        return 0;
    }
    public String toString(){
        return "Im";
    }
}

class Main {
    public static void main(String[] args) {
        F f=new Im();
        F g=x->x;
        System.out.println(f.equals(f)+" "+f+" "+(f.hashCode()==f.hashCode())+" "+g.ap(1)+" "+g.equals(f));
        List<F> l=List.of(f,g);
        System.out.println(l.contains(g)+" "+l.indexOf(g));
    }
}
"#,
        expected_output: "true Im true 1 false\ntrue 1\n",
    },
    PositiveCase {
        name: "issue151_gen",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

class Box<T>{
    T v;
    Box(T v){
        this.v=v;
    }
    boolean same(T o){
        return o instanceof T t && t.equals(v);
    }
    static class Ex extends RuntimeException{
    }
}

class Main {
    public static void main(String[] args) {
        List<?>[] a=new List<?>[2];
        List<String>[] b=new List[2];
        b[0]=List.of("x");
        Map<?,?>[] m=new Map<?,?>[1];
        Box<?>[] c=new Box<?>[3];
        System.out.println(a.length+b[0].get(0)+m.length+c.length);
        List<List<?>> l=new ArrayList<List<?>>();
        l.add(List.of(1));
        Map<String,List<? extends Number>> mm=new HashMap<String,List<? extends Number>>();
        mm.put("k",List.of(1));
        Box<Class<?>> bx=new Box<Class<?>>(String.class);
        System.out.println(l+""+mm+bx.v+Box.class.getSimpleName());
        Object o="s";
        System.out.println(o instanceof Box<?>);
        System.out.println(new Box<>("u").same("u"));
    }
}
"#,
        expected_output: "2x13\n[[1]]{k=[1]}class java.lang.StringBox\nfalse\ntrue\n",
    },
    PositiveCase {
        name: "issue151_lam",
        source: r#"
import java.util.function.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        BiFunction<Integer,Integer,Integer> f=(Integer a,Integer b)->a+b, g=(a,b)->a*b, h=(var a,var b)->a-b, k=(final var a,final var b)->a;
        System.out.println(f.apply(2,3)+" "+g.apply(2,3)+" "+h.apply(2,3)+" "+k.apply(2,3));
        BinaryOperator<int[]> z=(int[] a,int[] b)->a;
        System.out.println(z.apply(new int[]{1},null)[0]);
        Runnable[] rs={()->System.out.println("r")};
        rs[0].run();
        int x=((Supplier<Integer>)()->1).get();
        System.out.println(x);
    }
}
"#,
        expected_output: "5 6 -1 2\n1\nr\n1\n",
    },
    PositiveCase {
        name: "issue151_misc",
        source: r#"
import java.math.*;

import java.time.*;

class R implements AutoCloseable{
    int n;
    public void close(){
        System.out.println("cl");
    }
}

class Main {
    public static void main(String[] args) {
        Integer i=5;
        String s="k";
        synchronized(i){
            System.out.println("i");
        }
        synchronized(s){
            System.out.println("s");
        }
        synchronized(Main.class){
            System.out.println("c");
        }
        synchronized(new int[1]){
            System.out.println("a");
        }
        Object n=null;
        try{
            synchronized(n){}
        }catch(NullPointerException e){
            System.out.println("npe");
        }
        System.out.println(1_000+0x1_F+0b1_0+1_0.2_5+0_7+1_0L+1__0+0xF_FL+1_0e1_0);
        try{
            throw new IllegalStateException("q");
        }catch(IllegalStateException|IllegalArgumentException e){
            System.out.println(e.getMessage());
        }catch(RuntimeException e){
            e=null;
        }
        try(R r=new R();final R r2=new R()){
            r.n=5;
            System.out.println(r.n+r2.n);
            Runnable q=()->System.out.println(r.n);
            q.run();
        }
    }
}
"#,
        expected_output: "i\ns\nc\na\nnpe\n1.0000000132525E11\nq\n5\n5\ncl\ncl\n",
    },
    PositiveCase {
        name: "issue151_rec",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

record A(int a,int b){
    A(int a,int b){
        if(a>4){
            this.a=0;
        } else {
            this.a=a;
        }
        this.b=b;
    }
    A(int q){
        this(q,q+1);
    }
    A(){
        int z=3;
        this(z);
    }
}
record B(int x){
    public B{
        if(x<0) throw new IllegalArgumentException();
        x=x*2;
        Runnable r=()->{
            return;
        };
        r.run();
    }
    B(String s){
        this(Integer.parseInt(s));
    }
    @Override public int x(){
        return x+100;
    }
    int x(int y){
        return y;
    }
}
record C(int... v){
    C(int... v){
        this.v=v.clone();
    }
}
record D<T>(T t){
    public T t(){
        return t;
    }
}
record E(List<String> l){
    E{
        l=List.copyOf(l);
    }
    public List<String> l(){
        return l;
    }
}
record F(int n){
    static int c;
    F{
        if(n<0) n=0;
        var o=new Object(){
            int n2;
            void s(){
                this.n2=1;
            }
        };
        o.s();
    }
}
record G(int a,String b){
    G(String b,int a){
        this(a,b);
    }
}
interface I2{
    record H(int x){
        public H{
            System.out.println("H"+x);
        }
    }
}
record Lz(Integer a){
    public Integer a(){
        return a;
    }
}

class Main {
    public static void main(String[] args) {
        System.out.println(new A(1,2)+" "+new A(5)+" "+new B(3).x()+" "+new B("4")+" "+new C(new int[]{1,2}).v().length+" "+new C(1,2,3).v().length+" "+new D<>("q").t()+" "+new E(List.of("a")).l()+" "+new F(-1)+" "+new G(1,"b"));
        new I2.H(3);
        System.out.println(new Lz(3).a());
    }
}
"#,
        expected_output: "A[a=1, b=2] A[a=0, b=6] 106 B[x=8] 2 3 q [a] F[n=0] G[a=1, b=b]\nH3\n3\n",
    },
    PositiveCase {
        name: "issue151_rec_acc",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    public record Q(int a){
        public Q{
        }
    }
    private record W(int a){
        W{
        }
        private int h(){
            return 1;
        }
    }
    private record Z(int a){
        private Z(int a){
            this.a=a;
        }
    }
    protected record Y(int a){
        protected Y{
        }
    }
    public static void main(String[] args) {
        System.out.println(new Main.Q(1)+""+new Main.W(2)+new Main.Z(3));
    }
}
"#,
        expected_output: "Q[a=1]W[a=2]Z[a=3]\n",
    },
    PositiveCase {
        name: "issue151_rp",
        source: r#"
import java.math.*;

import java.time.*;

record R1(int a,String b,R2 c){}
record R2(long v){}
record G1<T>(T t){}
sealed interface Sh{}
record Ci(int r) implements Sh{}
record Sq(int r) implements Sh{}

class Main {
    public static void main(String[] args) {
        Object o=new R1(1,"a",new R2(2L));
        if(o instanceof R1(int a,String b,R2(long c))) System.out.println(a+b+c);
        if(o instanceof R1(var a,Object b,var c)) System.out.println(a+""+b+c);
        G1<Integer> g=new G1<>(5);
        if(g instanceof G1<Integer>(Integer v)) System.out.println(v);
        if(g instanceof G1(var v)) System.out.println(v+1);
        Object x=new G1<>("s");
        if(x instanceof G1<?>(String s)) System.out.println(s);
        record L(Sh s){}
        L l=new L(new Ci(3));
        switch(l){
            case L(Ci(int r))->System.out.println("ci"+r);
            case L(Sq q)->System.out.println(q);
        }
    }
}
"#,
        expected_output: "1a2\n1aR2[v=2]\n5\n6\ns\nci3\n",
    },
    PositiveCase {
        name: "issue151_seal",
        source: r#"
import java.math.*;

import java.time.*;

sealed interface S permits A1,B1,K{}
final class A1 implements S{}
non-sealed class B1 implements S{}
class B2 extends B1{}
enum K implements S{
    V}
class O{
    sealed interface S2 permits O.P,O.R{}
    static final class P implements S2{}
    record R() implements S2{}
}
sealed interface U{}
enum T implements U{
    X}
sealed abstract class V permits V1{}
sealed class V1 extends V permits V2{}
final class V2 extends V1{}

class Main {
    public static void main(String[] args) {
        S s=new A1();
        System.out.println(switch(s){
            case A1 a->"A";
            case B1 b->"B";
            case K k->"K";
        });
        O.S2 q=new O.P();
        System.out.println(q instanceof O.P);
        T t=T.X;
        System.out.println(t instanceof U);
    }
}
"#,
        expected_output: "A\ntrue\ntrue\n",
    },
    PositiveCase {
        name: "issue151_sw",
        source: r#"
import java.util.function.*;

import java.math.*;

import java.time.*;

class Main {
    static boolean k2(){
        return true;
    }
    static int f(int x){
        switch(x){
            case 2: return 3;
            default: return switch(x){
                case 1->1;
                default->0;
            };
        }
    }
    public static void main(String[] args) {
        int k=2;
        switch(k){
            case 1: case 2: System.out.println("a");
            break;
            default: }
        switch(k){
            case 1->System.out.println("x");
            case 2->{
                System.out.println("y");
            }
            default->throw new RuntimeException();
        }
        int v=switch(k){
            case 1: yield 5;
            default: int z=k;
            yield z+1;
        };
        System.out.println(v+f(2));
        Runnable r=switch(k){
            case 2->()->{
                if(k2()) return;
                System.out.println("no");
            };
            default->()->{};
        };
        r.run();
        Supplier<Integer> s=()->{
            return switch(k){
                case 2->{
                    int q=switch(3){
                        case 3->{
                            yield 7;
                        }
                        default->0;
                    };
                    yield q;
                }
                default->1;
            };
        };
        System.out.println(s.get());
        int w=switch(k){
            case 2->{
                var c=new Object(){
                    int g(){
                        return 9;
                    }
                };
                yield c.g();
            }
            default->0;
        };
        System.out.println(w);
    }
}
"#,
        expected_output: "a\ny\n6\n7\n9\n",
    },
    PositiveCase {
        name: "issue151_sw_null",
        source: r#"
import java.util.*;

import java.util.function.*;

import java.math.*;

import java.time.*;

class Main {
    static void f(Integer p){
        System.out.println(switch(p){
            case null->"fn";
            case 3->"three";
            default->"o";
        });
    }
    public static void main(String[] args) {
        Integer i=null;
        switch(i){
            case null->System.out.println("n");
            default->System.out.println("d");
        }
        String s=null;
        System.out.println(switch(s){
            case null->"N";
            case "a"->"A";
            default->"D";
        });
        List<Integer> l=new ArrayList<>();
        l.add(null);
        switch(l.get(0)){
            case null->System.out.println("n2");
            default->{}
        }
        f(null);
        f(3);
        Integer[] a={null};
        switch(a[0]){
            case null->System.out.println("n3");
            default->{}
        }
        for(Integer x:l) switch(x){
            case null->System.out.println("n4");
            default->{}
        }
        var m=new HashMap<String,Integer>();
        switch(m.get("q")){
            case null->System.out.println("n5");
            case 1->{}
            default->{}
        }
        var y=i;
        switch(y){
            case null->System.out.println("n6");
            default->{}
        }
        Function<Integer,String> g=q->switch(q){
            case null->"ln";
            default->"ld";
        };
        System.out.println(g.apply(null));
        Character c=null;
        switch(c){
            case null,default->System.out.println("n7");
        }
    }
}
"#,
        expected_output: "n\nN\nn2\nfn\nthree\nn3\nn4\nn5\nn6\nln\nn7\n",
    },
    PositiveCase {
        name: "issue151_sw_pat",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    static void return0(){}
    public static void main(String[] args) {
        for(Object o:new Object[]{1,"s",2.0,'c'}) {
            switch(o){
                case String s: System.out.println("S"+s);
                break;
                case Integer i when i>5: System.out.println("big");
                case Double _: System.out.println("falls");
                break;
                case Integer i: System.out.println("I"+i);
                return0();
                break;
                default: System.out.println("d");
            }
        }
    }
}
"#,
        expected_output: "I1\nSs\nfalls\nd\n",
    },
    PositiveCase {
        name: "issue155_clsfq",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

class Main {
    static class X{}
    public static void main(String[] args) {
        System.out.println(java.io.IOException.class.getName());
        System.out.println(Map.Entry.class.getSimpleName());
        System.out.println(Main.X.class.getSimpleName());
    }
}
"#,
        expected_output: "java.io.IOException\nEntry\nX\n",
    },
    PositiveCase {
        name: "issue155_ctxkw",
        source: r#"
import java.util.*;

import java.util.function.*;

import java.util.stream.*;

import java.math.*;

import java.time.*;

class R{
    int v;
    void f(int x){
        v=x;
    }
    public String toString(){
        return "R"+v;
    }
}
record Q(int record){
}
sealed interface S permits T1,T2{}
final class T1 implements S{}
non-sealed class T2 implements S{}
sealed abstract class U permits V{}
final class V extends U{}

class Main {
    static int rec(int record){
        return record;
    }
    static void each(){
        for(String record:List.of("b")) System.out.println(record);
        System.out.println(Stream.of(1,2).filter(record->record>1).toList());
    }
    public static void main(String[] args) {
        R record=new R();
        record.f(3);
        System.out.println(record.v);
        record.v=4;
        record.v++;
        R r2=record;
        System.out.println(record.v+r2.v);
        System.out.println(record);
        record=null;
        int[] sealed={1};
        sealed[0]=2;
        int permits=1;
        permits++;
        System.out.println(sealed[0]+permits);
        System.out.println(new Q(5).record()+rec(1));
        for(Q q:List.of(new Q(1))){
            var record1=q;
        }
        for(String record2:List.of("a")) System.out.println(record2);
        Function<Integer,Integer> f=sealed1->sealed1+1;
        System.out.println(f.apply(1));
        List<Integer> l=Stream.of(1,2).filter(x->x>1).toList();
        System.out.println(l);
        S s=new T1();
        record Lc(int a){}
        System.out.println(new Lc(1)+""+(s instanceof T1));
        each();
    }
}
"#,
        expected_output: "3\n10\nR5\n4\n6\na\n2\n[2]\nLc[a=1]true\nb\n[2]\n",
    },
    PositiveCase {
        name: "issue155_date",
        source: r#"
import java.time.format.*;

import java.util.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        LocalDate d=LocalDate.of(2026,4,1);
        for(Locale l:new Locale[]{Locale.JAPANESE,Locale.ENGLISH,Locale.JAPAN,Locale.US}) System.out.println(d.format(DateTimeFormatter.ofPattern("yyyy年M月d日(E) EEEE MMM MMMM",l)));
        LocalDateTime t=LocalDateTime.of(2026,4,5,15,7);
        System.out.println(t.format(DateTimeFormatter.ofPattern("a h:mm E",Locale.JAPAN)));
        System.out.println(t.format(DateTimeFormatter.ofPattern("h:mm a",Locale.ENGLISH)));
        System.out.println(DateTimeFormatter.ofPattern("E").withLocale(Locale.JAPANESE).format(d));
        DateTimeFormatter sm=DateTimeFormatter.ofPattern("yyyy/MM/dd"),st=DateTimeFormatter.ofPattern("uuuu/MM/dd").withResolverStyle(ResolverStyle.STRICT),yy=sm.withResolverStyle(ResolverStyle.STRICT);
        try{
            System.out.println(LocalDate.parse("2026/02/28",sm));
        }catch(Exception e){
            System.out.println(e.getClass().getSimpleName());
        }
        try{
            System.out.println(LocalDate.parse("2026/02/28",st));
        }catch(Exception e){
            System.out.println(e.getClass().getSimpleName());
        }
        try{
            System.out.println(LocalDate.parse("2026/02/28",yy));
        }catch(Exception e){
            System.out.println(e.getClass().getSimpleName());
        }
        try{
            System.out.println(LocalDate.parse("2026/02/30",sm));
        }catch(Exception e){
            System.out.println(e.getClass().getSimpleName());
        }
        try{
            System.out.println(LocalDate.parse("2026/02/30",st));
        }catch(Exception e){
            System.out.println(e.getClass().getSimpleName());
        }
        try{
            System.out.println(LocalDate.parse("2026/02/30",yy));
        }catch(Exception e){
            System.out.println(e.getClass().getSimpleName());
        }
        try{
            System.out.println(LocalDate.parse("2024/02/30",sm));
        }catch(Exception e){
            System.out.println(e.getClass().getSimpleName());
        }
        try{
            System.out.println(LocalDate.parse("2024/02/30",st));
        }catch(Exception e){
            System.out.println(e.getClass().getSimpleName());
        }
        try{
            System.out.println(LocalDate.parse("2024/02/30",yy));
        }catch(Exception e){
            System.out.println(e.getClass().getSimpleName());
        }
        try{
            System.out.println(LocalDate.parse("2026/04/31",sm));
        }catch(Exception e){
            System.out.println(e.getClass().getSimpleName());
        }
        try{
            System.out.println(LocalDate.parse("2026/04/31",st));
        }catch(Exception e){
            System.out.println(e.getClass().getSimpleName());
        }
        try{
            System.out.println(LocalDate.parse("2026/04/31",yy));
        }catch(Exception e){
            System.out.println(e.getClass().getSimpleName());
        }
        try{
            System.out.println(LocalDate.parse("2026/04/32",sm));
        }catch(Exception e){
            System.out.println(e.getClass().getSimpleName());
        }
        try{
            System.out.println(LocalDate.parse("2026/04/32",st));
        }catch(Exception e){
            System.out.println(e.getClass().getSimpleName());
        }
        try{
            System.out.println(LocalDate.parse("2026/04/32",yy));
        }catch(Exception e){
            System.out.println(e.getClass().getSimpleName());
        }
        try{
            System.out.println(LocalDate.parse("2026/13/01",sm));
        }catch(Exception e){
            System.out.println(e.getClass().getSimpleName());
        }
        try{
            System.out.println(LocalDate.parse("2026/13/01",st));
        }catch(Exception e){
            System.out.println(e.getClass().getSimpleName());
        }
        try{
            System.out.println(LocalDate.parse("2026/13/01",yy));
        }catch(Exception e){
            System.out.println(e.getClass().getSimpleName());
        }
        try{
            System.out.println(LocalDate.parse("2026-02-30"));
        }catch(Exception e){
            System.out.println(e.getClass().getSimpleName());
        }
        try{
            System.out.println(LocalDate.parse("2026-02-30",DateTimeFormatter.ISO_LOCAL_DATE));
        }catch(Exception e){
            System.out.println(e.getClass().getSimpleName());
        }
        try{
            System.out.println(LocalDate.parse("20260228",DateTimeFormatter.BASIC_ISO_DATE));
        }catch(Exception e){
            System.out.println(e.getClass().getSimpleName());
        }
        System.out.println(d.format(DateTimeFormatter.ISO_LOCAL_DATE));
        try{
            System.out.println(LocalDateTime.parse("2026-02-30T10:00"));
        }catch(Exception e){
            System.out.println(e.getClass().getSimpleName());
        }
    }
}
"#,
        expected_output: "2026年4月1日(水) 水曜日 4月 4月\n2026年4月1日(Wed) Wednesday Apr April\n2026年4月1日(水) 水曜日 4月 4月\n2026年4月1日(Wed) Wednesday Apr April\n午後 3:07 日\n3:07 PM\n水\n2026-02-28\n2026-02-28\nDateTimeParseException\n2026-02-28\nDateTimeParseException\nDateTimeParseException\n2024-02-29\nDateTimeParseException\nDateTimeParseException\n2026-04-30\nDateTimeParseException\nDateTimeParseException\nDateTimeParseException\nDateTimeParseException\nDateTimeParseException\nDateTimeParseException\nDateTimeParseException\nDateTimeParseException\nDateTimeParseException\nDateTimeParseException\n2026-02-28\n2026-04-01\nDateTimeParseException\n",
    },
    PositiveCase {
        name: "issue155_isinst",
        source: r#"
import java.math.*;

import java.time.*;

interface I{}
class A implements I{}
class B extends A{}
class Ex extends IllegalStateException{}

class Main {
    public static void main(String[] args) {
        System.out.println(String.class.isInstance("a"));
        System.out.println(Integer.class.isInstance("a"));
        System.out.println(Object.class.isInstance(1));
        System.out.println(Object.class.isInstance(null));
        System.out.println(Number.class.isInstance(1.5));
        System.out.println(A.class.isInstance(new B()));
        System.out.println(B.class.isInstance(new A()));
        System.out.println(I.class.isInstance(new B()));
        System.out.println(Exception.class.isInstance(new IllegalStateException()));
        System.out.println(RuntimeException.class.isInstance(new Ex()));
        System.out.println(Error.class.isInstance(new Ex()));
        System.out.println(Ex.class.isInstance(new Ex()));
        Class<? extends Exception> k=java.io.IOException.class;
        System.out.println(k.isInstance(new java.io.FileNotFoundException("x")));
        System.out.println(k.isInstance(new RuntimeException()));
    }
}
"#,
        expected_output: "true\nfalse\ntrue\nfalse\ntrue\ntrue\nfalse\ntrue\ntrue\ntrue\nfalse\ntrue\ntrue\nfalse\n",
    },
    PositiveCase {
        name: "issue155_logger",
        source: r#"
import java.util.logging.*;

import java.math.*;

import java.time.*;

class Main {
    private static final Logger LG=Logger.getLogger(Main.class.getName());
    public static void main(String[] args) {
        Logger root=Logger.getLogger("");
        for(Handler h:root.getHandlers()) root.removeHandler(h);
        root.addHandler(new Handler(){
            @Override public void publish(LogRecord r){
                if(!isLoggable(r)) return;
                System.out.println("["+r.getLevel()+"] "+r.getMessage()+" "+r.getLoggerName()+" "+r.getThrown());
            }
            @Override public void flush(){}
            @Override public void close(){}
        });
        LG.info("i");
        LG.warning("w");
        LG.severe("s");
        LG.fine("f");
        LG.log(Level.WARNING,"x",new RuntimeException("e"));
        LG.log(Level.INFO,"y");
        LG.setLevel(Level.WARNING);
        LG.info("no");
        LG.warning("yes");
        System.out.println(LG.isLoggable(Level.INFO));
        System.out.println(LG.getName());
        System.out.println(LG.getLevel());
        System.out.println(Logger.getLogger("a")==Logger.getLogger("a"));
        System.out.println(Level.INFO.intValue());
        System.out.println(LG==Logger.getLogger(Main.class.getName()));
        LG.setUseParentHandlers(false);
        LG.severe("none");
    }
}
"#,
        expected_output: "[INFO] i Main null\n[WARNING] w Main null\n[SEVERE] s Main null\n[WARNING] x Main java.lang.RuntimeException: e\n[INFO] y Main null\n[WARNING] yes Main null\nfalse\nMain\nWARNING\ntrue\n800\ntrue\n",
    },
    PositiveCase {
        name: "issue155_logname",
        source: r#"
import java.math.*;

import java.time.*;

enum Level{
    LOW,HIGH }
class Logger{
    void log(Level l,String s){
        System.out.println(l+s);
    }
}
record Handler(){}

class Main {
    public static void main(String[] args) {
        Logger l=new Logger();
        l.log(Level.HIGH,"m");
        System.out.println(new Handler());
    }
}
"#,
        expected_output: "HIGHm\nHandler[]\n",
    },
    PositiveCase {
        name: "issue155_main_new",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    class In{
        int n;
    }
    static class St{
        int v=4;
    }
    public static void main(String[] args) {
        Main m=new Main();
        Main.In i=m.new In();
        i.n++;
        System.out.println(i.n+new St().v);
        System.out.println(new Main().new In().n);
    }
}
"#,
        expected_output: "5\n0\n",
    },
    PositiveCase {
        name: "issue155_mref",
        source: r#"
import java.util.*;

import java.util.function.*;

import java.util.stream.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        Function<String,StringBuilder> f=StringBuilder::new;
        Supplier<StringBuilder> s=StringBuilder::new;
        System.out.println(f.apply("abc").reverse());
        System.out.println(s.get().append(1));
        List<Integer> l=List.of(1,2,3);
        System.out.println(l.stream().mapToLong(Integer::longValue).sum());
        System.out.println(l.stream().mapToDouble(Integer::doubleValue).sum());
        System.out.println(Stream.of(1.5,2.5).mapToInt(Double::intValue).sum());
        System.out.println(l.stream().mapToInt(Integer::intValue).sum());
        System.out.println(Stream.of(1L,2L).mapToInt(Long::intValue).sum());
        System.out.println(l.stream().map(Integer::valueOf).toList());
        Map<String,Long> m=new TreeMap<>(Map.of("a",1L,"b",5L));
        System.out.println(m.entrySet().stream().max(Comparator.comparingLong(Map.Entry<String,Long>::getValue)).get().getKey());
        System.out.println(m.entrySet().stream().map(Map.Entry<String,Long>::getKey).toList());
        Supplier<List<String>> q=ArrayList<String>::new;
        System.out.println(q.get());
        int a=1,b=2,c=3;
        System.out.println(a<b);
        System.out.println((a<b)==(c>b));
    }
}
"#,
        expected_output: "cba\n1\n6\n6.0\n3\n6\n3\n[1, 2, 3]\nb\n[a, b]\n[]\ntrue\ntrue\n",
    },
    PositiveCase {
        name: "issue155_pst",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

class Ag extends Exception{
    Ag(String m){
        super(m);
    }
    @Override public void printStackTrace(){
        System.out.println("custom "+getMessage());
        super.printStackTrace();
    }
    @Override public Throwable getCause(){
        return new Error("c");
    }
    @Override public String getLocalizedMessage(){
        return "loc";
    }
}

class Main {
    public static void main(String[] args) {
        try{
            throw new Ag("m");
        }catch(Ag e){
            e.printStackTrace();
        }
        try{
            throw new Ag("m");
        }catch(Exception e){
            e.printStackTrace();
            System.out.println(e.getCause()+" "+e.getLocalizedMessage()+" "+e);
        }
        Throwable t=new Ag("q");
        t.printStackTrace();
        new Exception("plain").printStackTrace();
    }
}
"#,
        expected_output: "custom m\ncustom m\njava.lang.Error: c loc Ag: loc\ncustom q\n",
    },
    PositiveCase {
        name: "issue155_rec_str",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

enum C{
    A("x"),B("y"){
        public String toString(){
            return "bb";
        }
    };
    final String s;
    C(String s){
        this.s=s;
    }
}
record M(int a){
    public String toString(){
        return a+"円";
    }
}
class K{
    public String toString(){
        return "K!";
    }
}
class Bad{
    public String toString(){
        throw new IllegalStateException("x");
    }
}
record R(String n,C c,M m,List<C> l,Optional<M> o,K k,M z,double d){}
record N(M m,N n){}
record G<T>(T t){}

class Main {
    public static void main(String[] args) {
        R r=new R("p",C.A,new M(3),List.of(C.B),Optional.of(new M(1)),new K(),null,1.5);
        System.out.println(r);
        System.out.println(""+r);
        System.out.println(r.toString());
        System.out.println(String.valueOf(r));
        System.out.println(List.of(r));
        System.out.println(Map.of(1,r));
        System.out.println(new N(r.m(),new N(null,null)));
        System.out.println(new G<>(new M(2)));
        System.out.printf("%s %s%n",r,new G<>(C.A));
        StringBuilder b=new StringBuilder();
        b.append(new G<>(new K()));
        System.out.println(b);
        try{
            System.out.println(new G<>(new Bad()));
        }catch(Exception e){
            System.out.println(e.getClass().getSimpleName());
        }
    }
}
"#,
        expected_output: "R[n=p, c=A, m=3円, l=[bb], o=Optional[1円], k=K!, z=null, d=1.5]\nR[n=p, c=A, m=3円, l=[bb], o=Optional[1円], k=K!, z=null, d=1.5]\nR[n=p, c=A, m=3円, l=[bb], o=Optional[1円], k=K!, z=null, d=1.5]\nR[n=p, c=A, m=3円, l=[bb], o=Optional[1円], k=K!, z=null, d=1.5]\n[R[n=p, c=A, m=3円, l=[bb], o=Optional[1円], k=K!, z=null, d=1.5]]\n{1=R[n=p, c=A, m=3円, l=[bb], o=Optional[1円], k=K!, z=null, d=1.5]}\nN[m=3円, n=N[m=null, n=null]]\nG[t=2円]\nR[n=p, c=A, m=3円, l=[bb], o=Optional[1円], k=K!, z=null, d=1.5] G[t=A]\nG[t=K!]\nIllegalStateException\n",
    },
    PositiveCase {
        name: "issue155_retry",
        source: r#"
import java.util.concurrent.Callable;

import java.math.*;

import java.time.*;

class Main {
    static int n;
    static <V> V run(Callable<V> c,Class<? extends Exception> k) throws Exception{
        for(int i=0;i<5;i++){
            try{
                return c.call();
            }catch(Exception e){
                if(!k.isInstance(e)) throw e;
                System.out.println(e.getMessage());
            }
        }
        return null;
    }
    public static void main(String[] args) {
        try{
            System.out.println(run(()->{
                if(++n<3) throw new java.io.IOException("x"+n);
                return "ok"+n;
            },java.io.IOException.class));
        }catch(Exception e){
            System.out.println(e.getClass().getSimpleName());
        }
        try{
            run(()->{
                throw new IllegalStateException("q");
            },java.io.IOException.class);
        }catch(Exception e){
            System.out.println(e.getClass().getSimpleName());
        }
    }
}
"#,
        expected_output: "x1\nx2\nok3\nIllegalStateException\n",
    },
    PositiveCase {
        name: "issue157_basic",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        StringBuffer s=new StringBuffer("Hello");
        s.append(" ").append(1).append('c').append(2.5).append(true).append((Object)null);
        System.out.println(s);
        System.out.println(s.length());
        System.out.println(s.charAt(1));
        System.out.println(s.indexOf("l"));
        System.out.println(s.lastIndexOf("l"));
        System.out.println(s.substring(2));
        System.out.println(s.substring(1,3));
        s.insert(0,"[").replace(1,3,"XY").deleteCharAt(0).delete(0,1).setCharAt(0,'z');
        System.out.println(s);
        System.out.println(s.reverse());
        System.out.println(s.toString().equals("a"));
        System.out.println(s.equals(s));
        System.out.println(s.isEmpty());
        s.setLength(2);
        System.out.println(s);
        System.out.println(new StringBuffer().append("a").compareTo(new StringBuffer("b")));
        System.out.println(new StringBuffer(16).length());
        System.out.println("x"+new StringBuffer("y"));
        try{
            s.deleteCharAt(9);
        }catch(StringIndexOutOfBoundsException e){
            System.out.println("範囲外");
        }
        StringBuffer z=null;
        try{
            z.append("a");
        }catch(NullPointerException e){
            System.out.println("null");
        }
    }
}
"#,
        expected_output: "Hello 1c2.5truenull\n19\ne\n2\n18\nllo 1c2.5truenull\nel\nzllo 1c2.5truenull\nlluneurt5.2c1 ollz\nfalse\ntrue\nfalse\nll\n-1\n0\nxy\n範囲外\nnull\n",
    },
    PositiveCase {
        name: "issue157_own",
        source: r#"
import java.util.function.*;

import java.math.*;

import java.time.*;

class StringBuffer{
    int n;
    StringBuffer(int n){
        this.n=n;
    }
    int size(){
        return n;
    }
    public String toString(){
        return "own"+n;
    }
}

class Main {
    public static void main(String[] args) {
        StringBuffer b=new StringBuffer(3);
        System.out.println(b.size());
        System.out.println(b);
        System.out.println(b instanceof StringBuffer);
        Function<Integer,StringBuffer> f=StringBuffer::new;
        System.out.println(f.apply(5).size());
        System.out.println(new StringBuilder("k").append(b));
    }
}
"#,
        expected_output: "3\nown3\ntrue\n5\nkown3\n",
    },
    PositiveCase {
        name: "issue157_usage",
        source: r#"
import java.util.*;

import java.util.function.*;

import java.math.*;

import java.time.*;

class Main {
    static StringBuffer f=new StringBuffer("f");
    static void add(StringBuffer s,int i){
        s.append(i).append(",");
    }
    static StringBuffer make(String s){
        return new StringBuffer(s).append(1);
    }
    public static void main(String[] args) {
        StringBuffer a=new StringBuffer();
        for(int i=0;i<3;i++) add(a,i);
        System.out.println(a);
        System.out.println(f.append("!"));
        System.out.println(make("q").reverse());
        final StringBuffer[] arr={new StringBuffer("p"),new StringBuffer("r")};
        arr[0].append(arr[1]);
        System.out.println(arr[0]);
        List<StringBuffer> l=new ArrayList<>();
        l.add(a);
        for(StringBuffer b:l) b.append("-");
        System.out.println(l);
        System.out.println(a);
        Function<String,StringBuffer> g=StringBuffer::new;
        Supplier<StringBuffer> h=StringBuffer::new;
        System.out.println(g.apply("abc").reverse());
        System.out.println(h.get().append(1));
        var v=new StringBuffer("v");
        System.out.println(v.append(v));
        StringBuilder sb=new StringBuilder("b");
        sb.append(new StringBuffer("f"));
        System.out.println(sb+" "+new String(new StringBuffer("n"))+"abc".contentEquals(new StringBuffer("abc")));
    }
}
"#,
        expected_output: "0,1,2,\nf!\n1q\npr\n[0,1,2,-]\n0,1,2,-\ncba\n1\nvv\nbf ntrue\n",
    },
    PositiveCase {
        name: "issue162_boxed",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        BitSet b=new BitSet(64);
        Integer i=3;
        Boolean t=true;
        b.set(i);
        b.set(i,t);
        b.set(1,i);
        b.set('a');
        byte y=5;
        b.set(y,Integer.valueOf(7));
        System.out.println(b);
        Integer z=null;
        try{
            b.set(z);
        }catch(NullPointerException e){
            System.out.println("NPE");
        }
        BitSet c=new BitSet();
        c.set(1);
        c.set(200);
        c.clear(200);
        BitSet d=new BitSet();
        d.set(1);
        System.out.println(c.equals(d));
        System.out.println(d.equals(c));
        c.or(b);
        c.and(b);
        c.xor(d);
        c.andNot(d);
        System.out.println(c);
        System.out.println(b.get(1,4).cardinality());
    }
}
"#,
        expected_output: "{1, 2, 3, 5, 6, 97}\nNPE\ntrue\ntrue\n{2, 3, 5, 6, 97}\n3\n",
    },
    PositiveCase {
        name: "issue162_error",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        BitSet b=new BitSet();
        try{
            b.set(-1);
            System.out.println("ok");
        }catch(RuntimeException e){
            System.out.println(e);
        }
        try{
            b.set(3,1);
            System.out.println("ok");
        }catch(RuntimeException e){
            System.out.println(e);
        }
        try{
            b.set(-1,2);
            System.out.println("ok");
        }catch(RuntimeException e){
            System.out.println(e);
        }
        try{
            b.set(1,-2);
            System.out.println("ok");
        }catch(RuntimeException e){
            System.out.println(e);
        }
        try{
            b.flip(-1);
            System.out.println("ok");
        }catch(RuntimeException e){
            System.out.println(e);
        }
        try{
            b.flip(4,2);
            System.out.println("ok");
        }catch(RuntimeException e){
            System.out.println(e);
        }
        try{
            b.clear(-3);
            System.out.println("ok");
        }catch(RuntimeException e){
            System.out.println(e);
        }
        try{
            b.clear(5,1);
            System.out.println("ok");
        }catch(RuntimeException e){
            System.out.println(e);
        }
        try{
            b.get(-1);
            System.out.println("ok");
        }catch(RuntimeException e){
            System.out.println(e);
        }
        try{
            b.get(2,1);
            System.out.println("ok");
        }catch(RuntimeException e){
            System.out.println(e);
        }
        try{
            b.set(-1,true);
            System.out.println("ok");
        }catch(RuntimeException e){
            System.out.println(e);
        }
        try{
            b.set(3,1,true);
            System.out.println("ok");
        }catch(RuntimeException e){
            System.out.println(e);
        }
        try{
            b.nextSetBit(-1);
            System.out.println("ok");
        }catch(RuntimeException e){
            System.out.println(e);
        }
        System.out.println(b);
    }
}
"#,
        expected_output: "java.lang.IndexOutOfBoundsException: bitIndex < 0: -1\njava.lang.IndexOutOfBoundsException: fromIndex: 3 > toIndex: 1\njava.lang.IndexOutOfBoundsException: fromIndex < 0: -1\njava.lang.IndexOutOfBoundsException: toIndex < 0: -2\njava.lang.IndexOutOfBoundsException: bitIndex < 0: -1\njava.lang.IndexOutOfBoundsException: fromIndex: 4 > toIndex: 2\njava.lang.IndexOutOfBoundsException: bitIndex < 0: -3\njava.lang.IndexOutOfBoundsException: fromIndex: 5 > toIndex: 1\njava.lang.IndexOutOfBoundsException: bitIndex < 0: -1\njava.lang.IndexOutOfBoundsException: fromIndex: 2 > toIndex: 1\njava.lang.IndexOutOfBoundsException: bitIndex < 0: -1\njava.lang.IndexOutOfBoundsException: fromIndex: 3 > toIndex: 1\njava.lang.IndexOutOfBoundsException: fromIndex < 0: -1\n{}\n",
    },
    PositiveCase {
        name: "issue162_range",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        BitSet b=new BitSet();
        b.set(5,8);
        System.out.println(b);
        b.set(0,4,true);
        System.out.println(b);
        b.set(1,3,false);
        System.out.println(b);
        b.flip(1,3);
        System.out.println(b);
        b.flip(2,10);
        System.out.println(b);
        System.out.println(b.length());
        b.clear(0,2);
        System.out.println(b);
        System.out.println(b.cardinality());
        b.clear(8,100);
        System.out.println(b);
        System.out.println(b.length());
        b.set(3,3);
        b.flip(4,4);
        b.clear(2,2);
        System.out.println(b);
        b.set(1);
        b.set(2,false);
        b.set(6,true);
        b.flip(7);
        b.flip(7);
        b.clear(5);
        System.out.println(b);
        System.out.println(b.get(1));
        System.out.println(b.get(99));
        System.out.println(b.get(0,4));
        System.out.println(b.get(1,7));
        System.out.println(b.get(3,3));
        System.out.println(b.get(4,200));
        System.out.println(b);
        System.out.println(b.equals(b.get(0,99)));
        b.clear();
        System.out.println(b);
        System.out.println(b.isEmpty());
        int i=1,j=4;
        b.set(i,j);
        b.set(i,j==4);
        System.out.println(b);
    }
}
"#,
        expected_output: "{5, 6, 7}\n{0, 1, 2, 3, 5, 6, 7}\n{0, 3, 5, 6, 7}\n{0, 1, 2, 3, 5, 6, 7}\n{0, 1, 4, 8, 9}\n10\n{4, 8, 9}\n3\n{4}\n5\n{4}\n{1, 4, 6}\ntrue\nfalse\n{1}\n{0, 3, 5}\n{}\n{0, 2}\n{1, 4, 6}\ntrue\n{}\ntrue\n{1, 2, 3}\n",
    },
    PositiveCase {
        name: "issue162_sieve",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        int n=50;
        BitSet p=new BitSet(n+1);
        p.set(2,n+1);
        for(int i=2;i*i<=n;i++) if(p.get(i)) for(int j=i*i;j<=n;j+=i) p.clear(j);
        System.out.println(p);
        System.out.println(p.cardinality());
        for(int i=p.nextSetBit(0);i>=0;i=p.nextSetBit(i+1)) System.out.print(i+" ");
        System.out.println();
    }
}
"#,
        expected_output: "{2, 3, 5, 7, 11, 13, 17, 19, 23, 29, 31, 37, 41, 43, 47}\n15\n2 3 5 7 11 13 17 19 23 29 31 37 41 43 47 \n",
    },
    PositiveCase {
        name: "issue166_logger",
        source: r#"
import java.util.logging.*;

static final Logger LOG = Logger.getLogger("app");

class Out extends Handler {

    @Override public void publish(LogRecord r) {
        IO.println(r.getLevel() + " " + r.getMessage() + " " + r.getLoggerName() + " " + r.getThrown());
    }

    @Override public void flush() {}

    @Override public void close() {}

}

static void work() {
    LOG.warning("static");
    LOG.log(Level.SEVERE, "x", new RuntimeException("e"));
}

void main() {

    LOG.setUseParentHandlers(false);

    LOG.addHandler(new Out());

    LOG.info("start");
    LOG.fine("hidden");
    work();

    LOG.setLevel(Level.ALL);
    LOG.fine("shown");

    IO.println(LOG.getHandlers().length + " " + LOG.isLoggable(Level.FINEST) + " " + (LOG == Logger.getLogger("app")));

}
"#,
        expected_output: "INFO start app null\nWARNING static app null\nSEVERE x app java.lang.RuntimeException: e\nFINE shown app null\n1 true true\n",
    },
    PositiveCase {
        name: "issue166_others",
        source: r#"
import java.math.*;

import java.util.concurrent.atomic.*;

import java.util.logging.*;

import java.time.*;

import java.time.temporal.*;

static AtomicInteger make() {
    return new AtomicInteger(3);
}

static Object[] all() {
    return new Object[] { new AtomicInteger(1), new AtomicLong(2), new AtomicBoolean(true), new MathContext(3) };
}

static class Res implements AutoCloseable {
    public void close() {
        IO.println("close");
    }
}

static void res() {
    try (var r = new Res()) {
        IO.println("body");
    }
}

void main() {

    IO.println(make().incrementAndGet());

    for (Object o : all()) IO.println(o + " " + o.getClass().getSimpleName());

    IO.println(new BigDecimal("1.23456").round(new MathContext(3)) + " " + BigDecimal.ONE.divide(new BigDecimal(3), MathContext.DECIMAL32));

    IO.println(LocalDate.of(2026, 1, 31).with(TemporalAdjusters.firstDayOfNextMonth()));

    res();

}
"#,
        expected_output: "4\n1 AtomicInteger\n2 AtomicLong\ntrue AtomicBoolean\nprecision=3 roundingMode=HALF_UP MathContext\n1.23 0.3333333\n2026-02-01\nbody\nclose\n",
    },
    PositiveCase {
        name: "issue169_boxed_null",
        source: r#"
class Main {

    static Integer si = null;
    static Double sd = null;
    static Boolean sb = null;
    static Character sc = null;
    static Long sl = null;

    static Short ss = null;
    static Byte sy = null;
    static Float sf = null;

    Integer n = null;
    Double d = null;
    int s = (n != null) ? n : 0;

    static class P {
        Integer a = 1;
        Boolean b = true;
        final Integer c;
        P(Integer c) {
            this.c = c;
        }
        P() {
            c = null;
        }
        void clear() {
            a = null;
            this.b = null;
        }
    }

    static class Q {
        static Integer count = null;
    }

    enum Level {
        LOW(null), HIGH(3);
        final Integer v;
        Level(Integer v) {
            this.v = v;
        }
    }

    interface K {
        Integer NONE = null;
    }

    static class Box<T> {
        T v = null;
    }

    public static void main(String[] args) {

        System.out.println(si + " " + sd + " " + sb + " " + sc + " " + sl + " " + ss + " " + sy + " " + sf);

        var m = new Main();
        System.out.println(m.n + " " + m.d + " " + m.s);

        m.n = 5;
        System.out.println(m.n + 1);
        m.n = null;
        System.out.println(m.n == null);

        var p = new P(null);
        System.out.println(p.a + " " + p.c);
        p.clear();
        System.out.println(p.a + " " + p.b + " " + new P().c);

        p.a = null;
        System.out.println(p.a);
        p.a = 7;
        System.out.println(p.a);

        si = 4;
        System.out.println(si);
        si = null;
        System.out.println(si);

        Q.count = 2;
        Q.count++;
        System.out.println(Q.count);
        Q.count = null;
        System.out.println(Q.count);

        System.out.println(Level.LOW.v + " " + Level.HIGH.v + " " + K.NONE + " " + new Box<Integer>().v);

        try {
            int x = p.b ? 1 : 2;
        } catch (NullPointerException e) {
            System.out.println("NPE1");
        }

        try {
            int x = m.n;
        } catch (NullPointerException e) {
            System.out.println("NPE2");
        }

        try {
            si++;
        } catch (NullPointerException e) {
            System.out.println("NPE3");
        }

    }

}
"#,
        expected_output: "null null null null null null null null\nnull null 0\n6\ntrue\n1 null\nnull null null\nnull\n7\n4\nnull\n3\nnull\nnull 3 null null\nNPE1\nNPE2\nNPE3\n",
    },
    PositiveCase {
        name: "issue169_boxed_null_compact",
        source: r#"
Integer n = null;

Boolean ok = null;

static Double d = null;

void main() {
    IO.println(n + " " + ok + " " + d);
    n = 1;
    IO.println(n);
    n = null;
    IO.println(n);
}
"#,
        expected_output: "null null null\n1\nnull\n",
    },
    PositiveCase {
        name: "issue169_boxed_null_unbox",
        source: r#"
class Main {

    Integer n = null;

    int v = n;

    public static void main(String[] args) {
        try {
            new Main();
        } catch (NullPointerException e) {
            System.out.println("NPE");
        }
    }

}
"#,
        expected_output: "NPE\n",
    },
    PositiveCase {
        name: "issue169_inner_other",
        source: r#"
class App {

    class Ap {
    }

    public static void main(String[] a) {
        System.out.println("app");
    }

}

class Main {

    class In {
        int x;
    }

    public static void main(String[] a) {
        In i = null;
        System.out.println(i);
    }

}
"#,
        expected_output: "null\n",
    },
    PositiveCase {
        name: "issue169_inner_unused",
        source: r#"
class Main {

    static int total = 5;

    static {
        total++;
    }

    class Item {
        int v;
        Item(int v) {
            this.v = v;
        }
        int twice() {
            return v * 2;
        }
        class Deep {
            int q = v;
        }
    }

    static class Shelf {
        int size() {
            return 3;
        }
    }

    public static void main(String[] args) {
        System.out.println(total + " " + new Shelf().size());
    }

}
"#,
        expected_output: "6 3\n",
    },
    PositiveCase {
        name: "issue169_iter_list",
        source: r#"
import java.util.*;

class Main {

    public static void main(String[] args) {

        {
            List<Integer> n = new ArrayList<>(List.of(1, 2, 3, 4));

            try {
                var a = n.iterator();
                var b = n.iterator();
                a.next();
                a.remove();
                System.out.println(n);
                System.out.println(b.next());
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            List<Integer> n = new ArrayList<>(List.of(1, 2, 3, 4));

            try {
                var it = n.iterator();
                n.add(5);
                System.out.println(it.hasNext());
                it.next();
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            List<Integer> n = new ArrayList<>(List.of(1, 2, 3, 4));

            try {
                var it = n.iterator();
                while (it.hasNext()) {
                    int x = it.next();
                    if (x == 2) n.remove(Integer.valueOf(x));
                }
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            List<Integer> n = new ArrayList<>(List.of(1, 2, 3, 4));

            try {
                var it = n.iterator();
                while (it.hasNext()) {
                    int x = it.next();
                    if (x == 3) n.remove(0);
                }
                System.out.println("quiet " + n);
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            List<Integer> n = new ArrayList<>(List.of(1, 2, 3, 4));

            try {
                var it = n.iterator();
                it.next();
                n.set(1, 9);
                System.out.println(it.next());
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            List<Integer> n = new ArrayList<>(List.of(1, 2, 3, 4));

            try {
                var it = n.iterator();
                it.next();
                n.removeAll(List.of(3));
                it.next();
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            List<Integer> n = new ArrayList<>(List.of(1, 2, 3, 4));

            try {
                var it = n.iterator();
                it.next();
                n.addAll(List.of(3));
                it.remove();
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            List<Integer> n = new ArrayList<>(List.of(1, 2, 3, 4));

            try {
                var it = n.iterator();
                it.next();
                n.clear();
                it.next();
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            List<Integer> n = new ArrayList<>(List.of(1, 2, 3, 4));

            try {
                var it = n.iterator();
                it.next();
                n.removeIf(x -> x == 4);
                it.next();
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            List<Integer> n = new ArrayList<>(List.of(1, 2, 3, 4));

            try {
                var it = n.iterator();
                it.next();
                n.addFirst(0);
                it.next();
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            List<Integer> n = new ArrayList<>(List.of(1, 2, 3, 4));

            try {
                var it = n.iterator();
                it.next();
                n.removeLast();
                it.next();
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            List<Integer> n = new ArrayList<>(List.of(1, 2, 3, 4));

            try {
                var it = n.iterator();
                it.next();
                n.remove(Integer.valueOf(99));
                n.removeAll(List.of(77));
                System.out.println(it.next());
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            List<Integer> n = new ArrayList<>(List.of(1, 2, 3, 4));

            try {
                var it = n.listIterator();
                it.next();
                it.set(8);
                it.add(7);
                it.next();
                it.remove();
                System.out.println(n + " " + it.previous());
                n.add(1);
                it.previous();
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            List<Integer> n = new ArrayList<>(List.of(1, 2, 3, 4));

            try {
                var it = n.listIterator();
                it.next();
                n.add(1);
                it.set(3);
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            List<Integer> n = new ArrayList<>(List.of(1, 2, 3, 4));

            try {
                var it = n.listIterator();
                it.next();
                n.add(1);
                it.add(3);
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            List<Integer> n = new ArrayList<>(List.of(1, 2, 3, 4));

            try {
                Iterator<Integer> it = n.iterator();
                it.next();
                it.forEachRemaining(x -> {
                    if (x == 2) n.add(6);
                });
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            List<Integer> n = new ArrayList<>(List.of(1, 2, 3, 4));

            try {
                for (int x : n) if (x == 1) n.removeAll(List.of(2));
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            List<Integer> n = new ArrayList<>(List.of(1, 2, 3, 4));

            try {
                for (int x : n) if (x == 1) n.addFirst(2);
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            List<Integer> n = new ArrayList<>(List.of(1, 2, 3, 4));

            try {
                for (int x : n) {
                    n.remove(Integer.valueOf(99));
                    n.removeIf(y -> y > 50);
                }
                System.out.println("ok");
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            List<Integer> n = new ArrayList<>(List.of(1, 2, 3, 4));

            try {
                for (int x : n) if (x == 1) n.removeIf(y -> y == 2);
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            List<Integer> n = new LinkedList<>(List.of(1, 2, 3, 4));

            try {
                var a = n.iterator();
                var b = n.iterator();
                a.next();
                a.remove();
                System.out.println(n);
                System.out.println(b.next());
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            List<Integer> n = new LinkedList<>(List.of(1, 2, 3, 4));

            try {
                var it = n.iterator();
                n.add(5);
                System.out.println(it.hasNext());
                it.next();
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            List<Integer> n = new LinkedList<>(List.of(1, 2, 3, 4));

            try {
                var it = n.iterator();
                while (it.hasNext()) {
                    int x = it.next();
                    if (x == 2) n.remove(Integer.valueOf(x));
                }
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            List<Integer> n = new LinkedList<>(List.of(1, 2, 3, 4));

            try {
                var it = n.iterator();
                while (it.hasNext()) {
                    int x = it.next();
                    if (x == 3) n.remove(0);
                }
                System.out.println("quiet " + n);
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            List<Integer> n = new LinkedList<>(List.of(1, 2, 3, 4));

            try {
                var it = n.iterator();
                it.next();
                n.set(1, 9);
                System.out.println(it.next());
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            List<Integer> n = new LinkedList<>(List.of(1, 2, 3, 4));

            try {
                var it = n.iterator();
                it.next();
                n.removeAll(List.of(3));
                it.next();
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            List<Integer> n = new LinkedList<>(List.of(1, 2, 3, 4));

            try {
                var it = n.iterator();
                it.next();
                n.addAll(List.of(3));
                it.remove();
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            List<Integer> n = new LinkedList<>(List.of(1, 2, 3, 4));

            try {
                var it = n.iterator();
                it.next();
                n.clear();
                it.next();
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            List<Integer> n = new LinkedList<>(List.of(1, 2, 3, 4));

            try {
                var it = n.iterator();
                it.next();
                n.removeIf(x -> x == 4);
                it.next();
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            List<Integer> n = new LinkedList<>(List.of(1, 2, 3, 4));

            try {
                var it = n.iterator();
                it.next();
                n.addFirst(0);
                it.next();
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            List<Integer> n = new LinkedList<>(List.of(1, 2, 3, 4));

            try {
                var it = n.iterator();
                it.next();
                n.removeLast();
                it.next();
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            List<Integer> n = new LinkedList<>(List.of(1, 2, 3, 4));

            try {
                var it = n.iterator();
                it.next();
                n.remove(Integer.valueOf(99));
                n.removeAll(List.of(77));
                System.out.println(it.next());
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            List<Integer> n = new LinkedList<>(List.of(1, 2, 3, 4));

            try {
                var it = n.listIterator();
                it.next();
                it.set(8);
                it.add(7);
                it.next();
                it.remove();
                System.out.println(n + " " + it.previous());
                n.add(1);
                it.previous();
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            List<Integer> n = new LinkedList<>(List.of(1, 2, 3, 4));

            try {
                var it = n.listIterator();
                it.next();
                n.add(1);
                it.set(3);
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            List<Integer> n = new LinkedList<>(List.of(1, 2, 3, 4));

            try {
                var it = n.listIterator();
                it.next();
                n.add(1);
                it.add(3);
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            List<Integer> n = new LinkedList<>(List.of(1, 2, 3, 4));

            try {
                Iterator<Integer> it = n.iterator();
                it.next();
                it.forEachRemaining(x -> {
                    if (x == 2) n.add(6);
                });
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            List<Integer> n = new LinkedList<>(List.of(1, 2, 3, 4));

            try {
                for (int x : n) if (x == 1) n.removeAll(List.of(2));
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            List<Integer> n = new LinkedList<>(List.of(1, 2, 3, 4));

            try {
                for (int x : n) if (x == 1) n.addFirst(2);
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            List<Integer> n = new LinkedList<>(List.of(1, 2, 3, 4));

            try {
                for (int x : n) {
                    n.remove(Integer.valueOf(99));
                    n.removeIf(y -> y > 50);
                }
                System.out.println("ok");
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            List<Integer> n = new LinkedList<>(List.of(1, 2, 3, 4));

            try {
                for (int x : n) if (x == 1) n.removeIf(y -> y == 2);
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

    }

}
"#,
        expected_output: "[2, 3, 4]\nCME [2, 3, 4]\ntrue\nCME [1, 2, 3, 4, 5]\nCME [1, 3, 4]\nquiet [2, 3, 4]\n9\nCME [1, 2, 4]\nCME [1, 2, 3, 4, 3]\nCME []\nCME [1, 2, 3]\nCME [0, 1, 2, 3, 4]\nCME [1, 2, 3]\n2\n[8, 7, 3, 4] 7\nCME [8, 7, 3, 4, 1]\nCME [1, 2, 3, 4, 1]\nCME [1, 2, 3, 4, 1]\nCME [1, 2, 3, 4, 6]\nCME [1, 3, 4]\nCME [2, 1, 2, 3, 4]\nok\nCME [1, 3, 4]\n[2, 3, 4]\nCME [2, 3, 4]\ntrue\nCME [1, 2, 3, 4, 5]\nCME [1, 3, 4]\nquiet [2, 3, 4]\n9\nCME [1, 2, 4]\nCME [1, 2, 3, 4, 3]\nCME []\nCME [1, 2, 3]\nCME [0, 1, 2, 3, 4]\nCME [1, 2, 3]\n2\n[8, 7, 3, 4] 7\nCME [8, 7, 3, 4, 1]\nCME [1, 2, 3, 4, 1]\nCME [1, 2, 3, 4, 1]\nCME [1, 2, 3, 4, 6]\nCME [1, 3, 4]\nCME [2, 1, 2, 3, 4]\nok\nCME [1, 3, 4]\n",
    },
    PositiveCase {
        name: "issue169_iter_map",
        source: r#"
import java.util.*;

class Main {

    public static void main(String[] args) {

        {
            Map<String, Integer> n = new HashMap<>();
            n.put("a", 1);
            n.put("b", 2);
            n.put("c", 3);

            try {
                var it = n.entrySet().iterator();
                it.next();
                n.put("d", 4);
                it.next();
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            Map<String, Integer> n = new HashMap<>();
            n.put("a", 1);
            n.put("b", 2);
            n.put("c", 3);

            try {
                Iterator<String> it = n.keySet().iterator();
                it.next();
                n.put("b", 9);
                System.out.println(it.next() + " " + n);
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            Map<String, Integer> n = new HashMap<>();
            n.put("a", 1);
            n.put("b", 2);
            n.put("c", 3);

            try {
                var it = n.keySet().iterator();
                while (it.hasNext()) if (it.next().equals("b")) it.remove();
                System.out.println(n);
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            Map<String, Integer> n = new HashMap<>();
            n.put("a", 1);
            n.put("b", 2);
            n.put("c", 3);

            try {
                Iterator<Map.Entry<String, Integer>> it = n.entrySet().iterator();
                while (it.hasNext()) {
                    Map.Entry<String, Integer> e = it.next();
                    if (e.getValue() > 1) it.remove();
                    else e.setValue(8);
                }
                System.out.println(n);
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            Map<String, Integer> n = new HashMap<>();
            n.put("a", 1);
            n.put("b", 2);
            n.put("c", 3);

            try {
                var it = n.values().iterator();
                while (it.hasNext()) if (it.next() < 3) it.remove();
                System.out.println(n);
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            Map<String, Integer> n = new HashMap<>();
            n.put("a", 1);
            n.put("b", 2);
            n.put("c", 3);

            try {
                var it = n.keySet().iterator();
                it.next();
                n.remove("c");
                it.next();
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            Map<String, Integer> n = new HashMap<>();
            n.put("a", 1);
            n.put("b", 2);
            n.put("c", 3);

            try {
                var it = n.values().iterator();
                it.next();
                n.remove("c");
                it.next();
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            Map<String, Integer> n = new HashMap<>();
            n.put("a", 1);
            n.put("b", 2);
            n.put("c", 3);

            try {
                var it = n.keySet().iterator();
                n.clear();
                System.out.println(it.hasNext());
                it.next();
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            Map<String, Integer> n = new LinkedHashMap<>();
            n.put("a", 1);
            n.put("b", 2);
            n.put("c", 3);

            try {
                var it = n.entrySet().iterator();
                it.next();
                n.put("d", 4);
                it.next();
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            Map<String, Integer> n = new LinkedHashMap<>();
            n.put("a", 1);
            n.put("b", 2);
            n.put("c", 3);

            try {
                Iterator<String> it = n.keySet().iterator();
                it.next();
                n.put("b", 9);
                System.out.println(it.next() + " " + n);
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            Map<String, Integer> n = new LinkedHashMap<>();
            n.put("a", 1);
            n.put("b", 2);
            n.put("c", 3);

            try {
                var it = n.keySet().iterator();
                while (it.hasNext()) if (it.next().equals("b")) it.remove();
                System.out.println(n);
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            Map<String, Integer> n = new LinkedHashMap<>();
            n.put("a", 1);
            n.put("b", 2);
            n.put("c", 3);

            try {
                Iterator<Map.Entry<String, Integer>> it = n.entrySet().iterator();
                while (it.hasNext()) {
                    Map.Entry<String, Integer> e = it.next();
                    if (e.getValue() > 1) it.remove();
                    else e.setValue(8);
                }
                System.out.println(n);
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            Map<String, Integer> n = new LinkedHashMap<>();
            n.put("a", 1);
            n.put("b", 2);
            n.put("c", 3);

            try {
                var it = n.values().iterator();
                while (it.hasNext()) if (it.next() < 3) it.remove();
                System.out.println(n);
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            Map<String, Integer> n = new LinkedHashMap<>();
            n.put("a", 1);
            n.put("b", 2);
            n.put("c", 3);

            try {
                var it = n.keySet().iterator();
                it.next();
                n.remove("c");
                it.next();
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            Map<String, Integer> n = new LinkedHashMap<>();
            n.put("a", 1);
            n.put("b", 2);
            n.put("c", 3);

            try {
                var it = n.values().iterator();
                it.next();
                n.remove("c");
                it.next();
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            Map<String, Integer> n = new LinkedHashMap<>();
            n.put("a", 1);
            n.put("b", 2);
            n.put("c", 3);

            try {
                var it = n.keySet().iterator();
                n.clear();
                System.out.println(it.hasNext());
                it.next();
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            Map<String, Integer> n = new TreeMap<>();
            n.put("a", 1);
            n.put("b", 2);
            n.put("c", 3);

            try {
                var it = n.entrySet().iterator();
                it.next();
                n.put("d", 4);
                it.next();
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            Map<String, Integer> n = new TreeMap<>();
            n.put("a", 1);
            n.put("b", 2);
            n.put("c", 3);

            try {
                Iterator<String> it = n.keySet().iterator();
                it.next();
                n.put("b", 9);
                System.out.println(it.next() + " " + n);
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            Map<String, Integer> n = new TreeMap<>();
            n.put("a", 1);
            n.put("b", 2);
            n.put("c", 3);

            try {
                var it = n.keySet().iterator();
                while (it.hasNext()) if (it.next().equals("b")) it.remove();
                System.out.println(n);
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            Map<String, Integer> n = new TreeMap<>();
            n.put("a", 1);
            n.put("b", 2);
            n.put("c", 3);

            try {
                Iterator<Map.Entry<String, Integer>> it = n.entrySet().iterator();
                while (it.hasNext()) {
                    Map.Entry<String, Integer> e = it.next();
                    if (e.getValue() > 1) it.remove();
                    else e.setValue(8);
                }
                System.out.println(n);
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            Map<String, Integer> n = new TreeMap<>();
            n.put("a", 1);
            n.put("b", 2);
            n.put("c", 3);

            try {
                var it = n.values().iterator();
                while (it.hasNext()) if (it.next() < 3) it.remove();
                System.out.println(n);
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            Map<String, Integer> n = new TreeMap<>();
            n.put("a", 1);
            n.put("b", 2);
            n.put("c", 3);

            try {
                var it = n.keySet().iterator();
                it.next();
                n.remove("c");
                it.next();
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            Map<String, Integer> n = new TreeMap<>();
            n.put("a", 1);
            n.put("b", 2);
            n.put("c", 3);

            try {
                var it = n.values().iterator();
                it.next();
                n.remove("c");
                it.next();
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            Map<String, Integer> n = new TreeMap<>();
            n.put("a", 1);
            n.put("b", 2);
            n.put("c", 3);

            try {
                var it = n.keySet().iterator();
                n.clear();
                System.out.println(it.hasNext());
                it.next();
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

    }

}
"#,
        expected_output: "CME {a=1, b=2, c=3, d=4}\nb {a=1, b=9, c=3}\n{a=1, c=3}\n{a=8}\n{c=3}\nCME {a=1, b=2}\nCME {a=1, b=2}\ntrue\nCME {}\nCME {a=1, b=2, c=3, d=4}\nb {a=1, b=9, c=3}\n{a=1, c=3}\n{a=8}\n{c=3}\nCME {a=1, b=2}\nCME {a=1, b=2}\ntrue\nCME {}\nCME {a=1, b=2, c=3, d=4}\nb {a=1, b=9, c=3}\n{a=1, c=3}\n{a=8}\n{c=3}\nCME {a=1, b=2}\nCME {a=1, b=2}\ntrue\nCME {}\n",
    },
    PositiveCase {
        name: "issue169_iter_set",
        source: r#"
import java.util.*;

class Main {

    public static void main(String[] args) {

        {
            Set<Integer> n = new HashSet<>(List.of(1, 2, 3, 4));

            try {
                var a = n.iterator();
                var b = n.iterator();
                a.next();
                a.remove();
                System.out.println(a.next());
                b.next();
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            Set<Integer> n = new HashSet<>(List.of(1, 2, 3, 4));

            try {
                var it = n.iterator();
                it.next();
                n.add(5);
                it.next();
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            Set<Integer> n = new HashSet<>(List.of(1, 2, 3, 4));

            try {
                var it = n.iterator();
                it.next();
                n.add(1);
                n.remove(99);
                System.out.println(it.next());
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            Set<Integer> n = new HashSet<>(List.of(1, 2, 3, 4));

            try {
                var it = n.iterator();
                while (it.hasNext()) if (it.next() % 2 == 0) it.remove();
                System.out.println(n);
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            Set<Integer> n = new HashSet<>(List.of(1, 2, 3, 4));

            try {
                var it = n.iterator();
                it.next();
                n.add(5);
                it.remove();
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            Set<Integer> n = new HashSet<>(List.of(1, 2, 3, 4));

            try {
                var it = n.iterator();
                it.next();
                it.remove();
                try {
                    it.remove();
                } catch (IllegalStateException e) {
                    System.out.println("ISE");
                }
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            Set<Integer> n = new TreeSet<>(List.of(1, 2, 3, 4));

            try {
                var a = n.iterator();
                var b = n.iterator();
                a.next();
                a.remove();
                System.out.println(a.next());
                b.next();
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            Set<Integer> n = new TreeSet<>(List.of(1, 2, 3, 4));

            try {
                var it = n.iterator();
                it.next();
                n.add(5);
                it.next();
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            Set<Integer> n = new TreeSet<>(List.of(1, 2, 3, 4));

            try {
                var it = n.iterator();
                it.next();
                n.add(1);
                n.remove(99);
                System.out.println(it.next());
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            Set<Integer> n = new TreeSet<>(List.of(1, 2, 3, 4));

            try {
                var it = n.iterator();
                while (it.hasNext()) if (it.next() % 2 == 0) it.remove();
                System.out.println(n);
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            Set<Integer> n = new TreeSet<>(List.of(1, 2, 3, 4));

            try {
                var it = n.iterator();
                it.next();
                n.add(5);
                it.remove();
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        {
            Set<Integer> n = new TreeSet<>(List.of(1, 2, 3, 4));

            try {
                var it = n.iterator();
                it.next();
                it.remove();
                try {
                    it.remove();
                } catch (IllegalStateException e) {
                    System.out.println("ISE");
                }
            } catch (ConcurrentModificationException e) {
                System.out.println("CME " + n);
            }

        }

        List<Integer> base = new ArrayList<>(List.of(1, 2, 3, 4));
        List<Integer> sub = base.subList(1, 4);

        var it = sub.iterator();
        while (it.hasNext()) if (it.next() == 3) it.remove();
        System.out.println(base + " " + sub);

        Collection<Integer> c = new ArrayList<>(List.of(1, 2));
        Iterator<Integer> ci = c.iterator();
        c.add(3);

        try {
            ci.next();
        } catch (ConcurrentModificationException e) {
            System.out.println("CME c");
        }

        TreeSet<Integer> t = new TreeSet<>(List.of(1, 2, 3));
        var ti = t.descendingSet().iterator();
        ti.next();
        ti.remove();
        System.out.println(ti.next() + " " + t);

    }

}
"#,
        expected_output: "2\nCME [2, 3, 4]\nCME [1, 2, 3, 4, 5]\n2\n[1, 3]\nCME [1, 2, 3, 4, 5]\nISE\n2\nCME [2, 3, 4]\nCME [1, 2, 3, 4, 5]\n2\n[1, 3]\nCME [1, 2, 3, 4, 5]\nISE\n[1, 2, 4] [2, 4]\nCME c\n2 [1, 2]\n",
    },
    PositiveCase {
        name: "issue169_iter_uncaught",
        source: r#"
import java.util.*;

class Main {

    public static void main(String[] args) {

        List<String> n = new ArrayList<>(List.of("a", "b", "c"));

        Iterator<String> it = n.iterator();

        try {
            while (it.hasNext()) {
                String s = it.next();
                System.out.println(s);
                if (s.equals("a")) n.remove(s);
            }
        }
        catch (ConcurrentModificationException e) {
            System.out.println("caught " + e.getMessage());
        }

    }

}
"#,
        expected_output: "a\ncaught null\n",
    },
    PositiveCase {
        name: "issue169_iter_userclass",
        source: r#"
import java.util.*;

class Main {

    static class Bag implements Iterable<String> {
        private final List<String> l = new ArrayList<>();
        void add(String s) {
            l.add(s);
        }
        public Iterator<String> iterator() {
            return l.iterator();
        }
    }

    public static void main(String[] args) {

        Bag b = new Bag();
        b.add("x");
        b.add("y");
        for (String s : b) System.out.println(s);

        var it = b.iterator();
        it.next();
        b.add("z");
        try {
            it.next();
        } catch (ConcurrentModificationException e) {
            System.out.println("CME");
        }

    }

}
"#,
        expected_output: "x\ny\nCME\n",
    },
    PositiveCase {
        name: "issue169_public_compact",
        source: r#"
public class Dog {
    public String name;
    public Dog(String name) {
        this.name = name;
    }
}

public record P(int x) {}

public enum E {
    A, B }

public interface I {
    int f();
}

public abstract class Base {
    abstract int g();
}

public static class S {
    int s = 9;
}

void main() {

    IO.println(new Dog("pochi").name + new P(1) + E.B);

    I i = () -> 3;
    IO.println(i.f());

    IO.println(new Base() {
        int g() {
            return 4;
        }
    }.g() + new S().s);

}
"#,
        expected_output: "pochiP[x=1]B\n3\n13\n",
    },
    PositiveCase {
        name: "issue171_cast_type_param",
        source: r#"
import java.util.*;

class Main {

    @SuppressWarnings("unchecked") static <T> T conv(Object o, Class<T> t) {
        if (t == String.class) return (T) String.valueOf(o);
        return (T) Integer.valueOf((String) o);
    }

    @SuppressWarnings("unchecked") static <T> T text() {
        return (T) "abc";
    }

    @SuppressWarnings("unchecked") static <T> T num() {
        Integer x = 5;
        return (T) x;
    }

    @SuppressWarnings("unchecked") static <T> T list() {
        List<String> p = new ArrayList<>(List.of("a"));
        return (T) p;
    }

    @SuppressWarnings("unchecked") static <T> T arr() {
        return (T) new int[3];
    }

    @SuppressWarnings("unchecked") static <T> T map() {
        Map<String, Integer> m = new TreeMap<>();
        m.put("k", 1);
        return (T) m;
    }

    @SuppressWarnings("unchecked") static <T> T flag() {
        Boolean b = true;
        return (T) b;
    }

    @SuppressWarnings("unchecked") static <T> T first(Object[] a) {
        return (T) a[0];
    }

    @SuppressWarnings("unchecked") static <T extends Number> T half(int n) {
        Integer x = n / 2;
        return (T) x;
    }

    static class Box<T> {
        @SuppressWarnings("unchecked") T get() {
            String s = "hello";
            return (T) s;
        }
    }

    public static void main(String[] args) {

        System.out.println(conv("5", String.class) + "/" + conv("5", Integer.class));

        String s = Main.<String>text();
        System.out.println(s);
        int i = Main.<Integer>num();
        System.out.println(i + 1);

        List<String> l = Main.<List<String>>list();
        System.out.println(l.get(0));
        System.out.println(new Box<String>().get().length());

        System.out.println(Main.<Integer>half(10));
        int[] a = Main.<int[]>arr();
        System.out.println(a.length);
        System.out.println(Main.<Map<String, Integer>>map());

        Boolean b = Main.<Boolean>flag();
        System.out.println(b);
        System.out.println(first(new Object[] {"x", 1}).getClass().getSimpleName());

    }

}
"#,
        expected_output: "5/5\nabc\n6\na\n5\n5\n3\n{k=1}\ntrue\nString\n",
    },
    PositiveCase {
        name: "issue171_compact_modifiers",
        source: r#"
private static class A {
    int x = 1;
}

protected class B {
    int y = 2;
}

private record R(int z) {}

private enum E {
    Q }

static interface I {
    int f();
}

void main() {
    I i = () -> 5;
    IO.println(new A().x + new B().y + " " + new R(3) + E.Q + i.f());
}
"#,
        expected_output: "3 R[z=3]Q5\n",
    },
    PositiveCase {
        name: "issue171_local_annotation",
        source: r#"
import java.util.function.*;

class Main {

    public static void main(String[] args) {

        @FunctionalInterface
        interface Calc {
            int f(int a, int b);
            default int twice(int a) {
                return f(a, a);
            }
        }

        Calc add = (a, b) -> a + b;
        System.out.println(add.f(1, 2) + " " + add.twice(4));

        @FunctionalInterface interface Conv<F, T> {
            T to(F from);
        }

        Conv<String, Integer> c = Integer::parseInt;
        System.out.println(c.to("12") + 1);

        @Deprecated class Old {
            int x = 1;
        }
        System.out.println(new Old().x);

        for (int i = 0; i < 1; i++) {
            @FunctionalInterface interface G {
                void go();
            }
            G g = () -> System.out.println("go");
            g.go();
        }

    }

}
"#,
        expected_output: "3 8\n13\n1\ngo\n",
    },
    PositiveCase {
        name: "issue171_local_private",
        source: r#"
class Main {

    private int secret = 9;

    void inst() {
        class Q {
            private int k = secret;
            class W {
                int z = k + secret;
            }
            int go() {
                return new W().z;
            }
        }
        System.out.println(new Q().go());
    }

    public static void main(String[] args) {

        class O {
            private String f = "o";
            class I {
                private int n = 2;
                void g() {
                    System.out.println(f + O.this.f);
                    hid();
                }
            }
            private void hid() {
                System.out.println("hid");
            }
            void h() {
                I i = new I();
                i.g();
                System.out.println(i.n);
            }
        }

        new O().h();

        class S {
            private final String n;
            private S(B b) {
                n = b.name;
            }
            static class B {
                private String name;
                B name(String s) {
                    name = s;
                    return this;
                }
                S build() {
                    return new S(this);
                }
            }
        }

        S s = new S.B().name("x").build();
        System.out.println(s.n);

        class A {
            private int x = 1;
        }
        class C {
            private int y = new A().x;
        }
        System.out.println(new C().y);

        new Main().inst();
        Runnable r = () -> {
            class L {
                private int v = 6;
                class M {
                    int w = v;
                }
            }
            System.out.println(new L().v);
        };
        r.run();

    }

}
"#,
        expected_output: "oo\nhid\n2\nx\n1\n18\n6\n",
    },
    PositiveCase {
        name: "issue171_local_private_other",
        source: r#"
class Helper {

    int run() {

        class Node {
            private int v;
            private Node next;
            static class Maker {
                static int zero() {
                    return 0;
                }
            }
            Node(int v) {
                this.v = v;
            }
        }

        Node a = new Node(1);
        a.next = new Node(2 + Node.Maker.zero());
        return a.v + a.next.v;

    }

}

record R(int n) {
    int f() {
        class T {
            private int q = n;
            class U {
                int g() {
                    return q;
                }
            }
        }
        return new T().new U().g();
    }
}

class Main {
    public static void main(String[] args) {
        System.out.println(new Helper().run() + " " + new R(7).f());
    }
}
"#,
        expected_output: "3 7\n",
    },
    PositiveCase {
        name: "issue171_nested_same_main",
        source: r#"
class Main {

    private static class Tool {
        static int f() {
            return 1;
        }
    }

    protected static class Other {
    }

    public static void main(String[] args) {
        System.out.println(Tool.f());
    }

}

class App {
}
"#,
        expected_output: "1\n",
    },
    PositiveCase {
        name: "issue173_call_main",
        source: r#"
import java.util.function.*;

class App {

    static int runs = 0;

    public static void main(String[] args) {
        runs++;
        System.out.println("app " + args.length + (args.length > 0 ? args[0] : ""));
    }

}

class Main {

    public static void main(String[] args) {

        App.main(args);
        App.main(new String[] {"x"});
        App.main(null == null ? new String[0] : args);
        System.out.println(App.runs);

        Consumer<String[]> c = App::main;
        c.accept(new String[] {"y", "z"});
        if (depth++ < 2) Main.main(args);

    }

    static int depth = 0;

}
"#,
        expected_output: "app 0\napp 1x\napp 0\n3\napp 2y\napp 0\napp 1x\napp 0\n7\napp 2y\napp 0\napp 1x\napp 0\n11\napp 2y\n",
    },
    PositiveCase {
        name: "issue173_call_main_body",
        source: r#"
class App {

    interface Greeter {
        String greet(String n);
    }

    public static void main(String[] args) {

        Greeter g = new Greeter() {
            public String greet(String n) {
                return "hi " + n;
            }
        };
        Greeter h = n -> "yo " + n;

        class Local {
            int v = 3;
        }
        record R(int a) {}
        enum E {
            X }

        System.out.println(g.greet("a") + h.greet("b") + new Local().v + new R(1) + E.X);

    }

}

class Main {
    public static void main(String[] args) {
        App.main(new String[0]);
        App.main(null);
        try {
            Bad.main(args);
        } catch (Exception e) {
            System.out.println(e.getMessage());
        }
    }
}

class Bad {
    public static void main(String[] args) throws Exception {
        throw new Exception("bad");
    }
}
"#,
        expected_output: "hi ayo b3R[a=1]X\nhi ayo b3R[a=1]X\nbad\n",
    },
    PositiveCase {
        name: "issue173_call_main_last",
        source: r#"
class Main {
    public static void main(String[] args) {
        System.out.println("m");
        App.main(args);
    }
}

class App {
    public static void main(String... args) {
        System.out.println("app");
    }
}

class Sub {
    public static void main(String[] args) {
        System.out.println("sub");
    }
}
"#,
        expected_output: "m\napp\n",
    },
    PositiveCase {
        name: "issue173_entry_live",
        source: r#"
import java.util.*;

class Main {

    record K(int i) {
        public int hashCode() {
            return i * 31;
        }
    }

    public static void main(String[] args) {

        {
            Map<String, Integer> n = new HashMap<>();
            n.put("a", 1);
            n.put("b", 2);
            n.put("c", 3);

            for (Map.Entry<String, Integer> e : n.entrySet()) {
                if (e.getKey().equals("b")) {
                    n.put("a", 10);
                    n.put("b", 20);
                    n.put("c", 30);
                }
                System.out.print(e.getValue() + " " + e + ";");
            }
            System.out.println(n);

            Iterator<Map.Entry<String, Integer>> it = n.entrySet().iterator();
            Map.Entry<String, Integer> f = it.next();
            n.merge(f.getKey(), 5, Integer::sum);
            System.out.println(f.getValue() + " " + f.setValue(7) + " " + f.getValue() + n.get(f.getKey()));

            n.put(f.getKey(), null);
            System.out.println(f.getValue());
            n.replaceAll((k, v) -> 1);
            System.out.println(f.getValue() + " " + it.next());
            n.remove(f.getKey());
            System.out.println(f.getValue() + " " + f.getKey());
        }

        {
            Map<String, Integer> n = new LinkedHashMap<>();
            n.put("a", 1);
            n.put("b", 2);
            n.put("c", 3);

            for (Map.Entry<String, Integer> e : n.entrySet()) {
                if (e.getKey().equals("b")) {
                    n.put("a", 10);
                    n.put("b", 20);
                    n.put("c", 30);
                }
                System.out.print(e.getValue() + " " + e + ";");
            }
            System.out.println(n);

            Iterator<Map.Entry<String, Integer>> it = n.entrySet().iterator();
            Map.Entry<String, Integer> f = it.next();
            n.merge(f.getKey(), 5, Integer::sum);
            System.out.println(f.getValue() + " " + f.setValue(7) + " " + f.getValue() + n.get(f.getKey()));

            n.put(f.getKey(), null);
            System.out.println(f.getValue());
            n.replaceAll((k, v) -> 1);
            System.out.println(f.getValue() + " " + it.next());
            n.remove(f.getKey());
            System.out.println(f.getValue() + " " + f.getKey());
        }

        {
            Map<String, Integer> n = new TreeMap<>();
            n.put("a", 1);
            n.put("b", 2);
            n.put("c", 3);

            for (Map.Entry<String, Integer> e : n.entrySet()) {
                if (e.getKey().equals("b")) {
                    n.put("a", 10);
                    n.put("b", 20);
                    n.put("c", 30);
                }
                System.out.print(e.getValue() + " " + e + ";");
            }
            System.out.println(n);

            Iterator<Map.Entry<String, Integer>> it = n.entrySet().iterator();
            Map.Entry<String, Integer> f = it.next();
            n.merge(f.getKey(), 5, Integer::sum);
            System.out.println(f.getValue() + " " + f.setValue(7) + " " + f.getValue() + n.get(f.getKey()));

            n.put(f.getKey(), null);
            System.out.println(f.getValue());
            n.replaceAll((k, v) -> 1);
            System.out.println(f.getValue() + " " + it.next());
            n.remove(f.getKey());
            System.out.println(f.getValue() + " " + f.getKey());
        }

        {
            Map<String, Integer> n = new TreeMap<>(Comparator.reverseOrder());
            n.put("a", 1);
            n.put("b", 2);
            n.put("c", 3);

            for (Map.Entry<String, Integer> e : n.entrySet()) {
                if (e.getKey().equals("b")) {
                    n.put("a", 10);
                    n.put("b", 20);
                    n.put("c", 30);
                }
                System.out.print(e.getValue() + " " + e + ";");
            }
            System.out.println(n);

            Iterator<Map.Entry<String, Integer>> it = n.entrySet().iterator();
            Map.Entry<String, Integer> f = it.next();
            n.merge(f.getKey(), 5, Integer::sum);
            System.out.println(f.getValue() + " " + f.setValue(7) + " " + f.getValue() + n.get(f.getKey()));

            n.put(f.getKey(), null);
            System.out.println(f.getValue());
            n.replaceAll((k, v) -> 1);
            System.out.println(f.getValue() + " " + it.next());
            n.remove(f.getKey());
            System.out.println(f.getValue() + " " + f.getKey());
        }

        Map<K, String> m = new HashMap<>();
        m.put(new K(1), "x");
        m.put(new K(2), "y");

        for (var e : m.entrySet()) {
            m.put(new K(2), "z");
            m.put(new K(1), "w");
            System.out.println(e.getKey().i() + e.getValue());
        }

        for (var e : Map.of("q", 1).entrySet()) System.out.println(e.getValue());

    }

}
"#,
        expected_output: "1 a=1;20 b=20;30 c=30;{a=10, b=20, c=30}\n15 15 77\nnull\n1 b=1\n1 a\n1 a=1;20 b=20;30 c=30;{a=10, b=20, c=30}\n15 15 77\nnull\n1 b=1\n1 a\n1 a=1;20 b=20;30 c=30;{a=10, b=20, c=30}\n15 15 77\nnull\n1 b=1\n1 a\n3 c=3;20 b=20;10 a=10;{c=30, b=20, a=10}\n35 35 77\nnull\n1 b=1\n1 c\n2z\n1w\n1\n",
    },
    PositiveCase {
        name: "issue173_nested_builder",
        source: r#"
class Pizza {
    private final String s;
    private Pizza(Builder b) {
        s = b.s;
    }
    static Builder builder() {
        return new Builder();
    }
    static class Builder {
        private String s = "";
        Builder size(String s) {
            this.s = s;
            return this;
        }
        Pizza build() {
            return new Pizza(this);
        }
    }
    public String toString() {
        return "Pizza " + s;
    }
}

class Car {
    private final int w;
    private Car(Builder b) {
        w = b.w;
    }
    static class Builder {
        private int w;
        public Builder wheels(int w) {
            this.w = w;
            return this;
        }
        public Car build() {
            return new Car(this);
        }
    }
    public String toString() {
        return "Car " + w;
    }
}

class Main {
    static int Builder = 5;
    public static void main(String[] args) {
        System.out.println(Pizza.builder().size("L").build());
        System.out.println(new Car.Builder().wheels(4).build() + " " + Builder);
        Car.Builder b = new Car.Builder();
        System.out.println(b.wheels(3).build());
    }
}
"#,
        expected_output: "Pizza L\nCar 4 5\nCar 3\n",
    },
    PositiveCase {
        name: "issue173_nested_compact",
        source: r#"
class A {
    static class Node {
        int v = 1;
    }
    int f() {
        return new Node().v;
    }
}

class B {
    class Node {
        int v = 2;
    }
    int f() {
        return new Node().v;
    }
}

record Node(int v) {}

void main() {
    IO.println(new A().f() + " " + new B().f() + " " + new Node(3) + " " + new A.Node().v + " " + new A.Node().getClass().getName());
    var b = new B();
    B.Node n = b.new Node();
    IO.println(n.v);
}
"#,
        expected_output: "1 2 Node[v=3] 1 Main$A$Node\n2\n",
    },
    PositiveCase {
        name: "issue173_nested_exception",
        source: r#"
class A {
    static class Failure extends RuntimeException {
        Failure(String m) {
            super(m);
        }
    }
    static void run() {
        throw new Failure("a");
    }
}

class B {
    static class Failure extends Exception {
        Failure(String m) {
            super(m);
        }
    }
    static void run() throws Failure {
        throw new Failure("b");
    }
}

class Main {
    public static void main(String[] args) {

        try {
            A.run();
        } catch (A.Failure e) {
            System.out.println(e.getMessage() + " " + e);
        }

        try {
            B.run();
        } catch (B.Failure e) {
            System.out.println(e.getMessage() + " " + e);
        }
    }
}
"#,
        expected_output: "a A$Failure: a\nb B$Failure: b\n",
    },
    PositiveCase {
        name: "issue173_nested_generic_outer",
        source: r#"
import java.util.*;

class LinkedQ<T> implements Iterable<T> {

    private class Node {
        T v;
        Node next;
        Node(T v) {
            this.v = v;
        }
    }

    private class Iter implements Iterator<T> {
        Node cur = head;
        public boolean hasNext() {
            return cur != null;
        }
        public T next() {
            T v = cur.v;
            cur = cur.next;
            return v;
        }
    }

    private Node head, tail;
    void add(T v) {
        Node n = new Node(v);
        if (head == null) head = tail = n;
        else {
            tail.next = n;
            tail = n;
        }
    }

    public Iterator<T> iterator() {
        return new Iter();
    }

}

class Table<K, V> implements Iterable<K> {

    static class Node<K, V> {
        final K k;
        V v;
        Node<K, V> next;
        Node(K k, V v, Node<K, V> next) {
            this.k = k;
            this.v = v;
            this.next = next;
        }
    }

    @SuppressWarnings("unchecked") private final Node<K, V>[] b = (Node<K, V>[]) new Node[4];

    void put(K k, V v) {
        int i = Math.floorMod(k.hashCode(), 4);
        for (Node<K, V> n = b[i]; n != null; n = n.next) if (n.k.equals(k)) {
            n.v = v;
            return;
        }
        b[i] = new Node<>(k, v, b[i]);
    }

    V get(K k) {
        for (Node<K, V> n = b[Math.floorMod(k.hashCode(), 4)]; n != null; n = n.next) if (n.k.equals(k)) return n.v;
        return null;
    }

    class Iter implements Iterator<K> {
        int i = 0;
        Node<K, V> n = b[0];
        void skip() {
            while (n == null && ++i < 4) n = b[i];
        }
        public boolean hasNext() {
            skip();
            return n != null;
        }
        public K next() {
            skip();
            K k = n.k;
            n = n.next;
            return k;
        }
    }

    public Iterator<K> iterator() {
        return new Iter();
    }

}

class Main {
    public static void main(String[] args) {

        LinkedQ<String> q = new LinkedQ<>();
        q.add("x");
        q.add("yy");
        for (String s : q) System.out.print(s.length() + " ");
        System.out.println();

        Table<Integer, String> t = new Table<>();
        for (int i = 0; i < 6; i++) t.put(i, "v" + i);
        t.put(3, "new");
        System.out.println(t.get(3) + t.get(5) + t.get(9));
        int sum = 0;
        for (int k : t) sum += k;
        System.out.println(sum);

        Table.Node<String, Integer> n = new Table.Node<>("k", 1, null);
        System.out.println(n.k + n.v);

    }
}
"#,
        expected_output: "1 2 \nnewv5null\n15\nk1\n",
    },
    PositiveCase {
        name: "issue173_nested_inherit",
        source: r#"
class Base {
    static class Item {
        String n() {
            return "base";
        }
    }
    Item make() {
        return new Item();
    }
}

class Child extends Base {
    Item mine() {
        return new Item();
    }
}

class Other {
    static class Item {
        String n() {
            return "other";
        }
    }
    static class Deep {
        static class Item {
            String n() {
                return "deep";
            }
        }
        Item get() {
            return new Item();
        }
    }
    Item get() {
        return new Item();
    }
}

class Main {

    static class Item {
        String n() {
            return "main";
        }
    }

    public static void main(String[] args) {

        System.out.println(new Child().mine().n() + " " + new Child().make().n() + " " + new Other().get().n() + " " + new Other.Deep().get().n() + " " + new Item().n());

        System.out.println(new Other.Deep.Item().n() + " " + new Child.Item().n() + " " + new Other.Deep.Item().getClass().getName());

        class Tmp {
            Item i = new Item();
        }
        System.out.println(new Tmp().i.n());

        {
            class Item {
                String n() {
                    return "local";
                }
            }
            System.out.println(new Item().n());
        }

        System.out.println(new Item().n());

    }

}
"#,
        expected_output: "base base other deep main\ndeep base Other$Deep$Item\nmain\nlocal\nmain\n",
    },
    PositiveCase {
        name: "issue173_nested_kinds",
        source: r#"
import java.util.*;

interface Shape {
    record Point(int x, int y) {}
    enum Kind {
        ROUND, SQUARE }
    Kind kind();
    default Kind same() {
        return Kind.ROUND;
    }

}

class Game {
    record Point(int score) {
        static Point zero() {
            return new Point(0);
        }
    }
    enum Kind {
        WIN, LOSE;
        Kind flip() {
            return this == WIN ? LOSE : WIN;
        }
    }
    interface Rule {
        boolean ok(Point p);
    }
}

class Chart {
    interface Rule {
        String name();
    }
    static class Point implements Rule {
        public String name() {
            return "chart";
        }
    }
}

class Point {
    public String toString() {
        return "top";
    }
}

class Main {

    static String show(Object o) {
        return switch (o) {
            case Game.Point(int s) -> "game " + s;
            case Chart.Point p -> p.name();
            case Point p -> p.toString();
            default -> "?";
        };
    }

    public static void main(String[] args) {

        System.out.println(new Game.Point(3) + " " + Game.Point.zero() + " " + new Point() + " " + new Chart.Point().name());

        System.out.println(show(new Game.Point(5)) + show(new Chart.Point()) + show(new Point()));

        Game.Kind k = Game.Kind.WIN;
        System.out.println(k.flip() + " " + Shape.Kind.valueOf("SQUARE") + " " + Arrays.toString(Game.Kind.values()));

        switch (k) {
            case WIN -> System.out.println("win");
            case LOSE -> System.out.println("lose");
        }

        Game.Rule r = p -> p.score() > 1;
        System.out.println(r.ok(new Game.Point(2)));

        Map<Shape.Kind, Integer> m = new EnumMap<>(Shape.Kind.class);
        m.put(Shape.Kind.SQUARE, 1);
        System.out.println(m);

        System.out.println(new Game.Point(1).equals(new Game.Point(1)) + " " + Game.Point.class.getSimpleName() + " " + Chart.Point.class.getName());

    }

}
"#,
        expected_output: "Point[score=3] Point[score=0] top chart\ngame 5charttop\nLOSE SQUARE [WIN, LOSE]\nwin\ntrue\n{SQUARE=1}\ntrue Point Chart$Point\n",
    },
    PositiveCase {
        name: "issue173_nested_local_exception",
        source: r#"
class Main {

    static void a() {
        class Oops extends RuntimeException {
            Oops(String m) {
                super(m);
            }
        }
        try {
            throw new Oops("a");
        } catch (Oops e) {
            System.out.println("a " + e.getMessage());
        }
    }

    static void b() {
        class Oops extends RuntimeException {
            Oops(String m) {
                super(m);
            }
        }
        try {
            throw new Oops("b");
        } catch (Oops e) {
            System.out.println("b " + e.getMessage());
        }
    }

    public static void main(String[] args) {
        a();
        b();
    }

}
"#,
        expected_output: "a a\nb b\n",
    },
    PositiveCase {
        name: "issue173_nested_node",
        source: r#"
import java.util.*;

import java.util.function.*;

class MyList<T> {

    private static class Node<T> {
        T value;
        Node<T> next;
        Node(T value) {
            this.value = value;
        }
    }

    private Node<T> head;
    private int size;

    void add(T v) {
        Node<T> n = new Node<>(v);
        if (head == null) head = n;
        else {
            Node<T> c = head;
            while (c.next != null) c = c.next;
            c.next = n;
        }
        size++;
    }

    @Override public String toString() {
        StringBuilder sb = new StringBuilder("[");
        for (Node<T> n = head; n != null; n = n.next) sb.append(n.value).append(n.next == null ? "" : ", ");
        return sb.append("]").toString();
    }

}

class MyStack {

    class Node {
        int value;
        Node below;
        Node(int value, Node below) {
            this.value = value;
            this.below = below;
            count++;
        }
    }

    private Node top;
    int count;

    void push(int v) {
        top = new Node(v, top);
    }

    int pop() {
        int v = top.value;
        top = top.below;
        return v;
    }

}

class Tree {

    static class Node {
        int key;
        Node left, right;
        Node(int key) {
            this.key = key;
        }
        boolean isLeaf() {
            return left == null && right == null;
        }
    }

    Node root;

    void insert(int k) {
        root = insertAt(root, k);
    }

    private static Node insertAt(Node n, int k) {
        if (n == null) return new Node(k);
        if (k < n.key) n.left = insertAt(n.left, k);
        else n.right = insertAt(n.right, k);
        return n;
    }

    static void walk(Node n, StringBuilder sb) {
        if (n == null) return;
        walk(n.left, sb);
        sb.append(n.key).append(n.isLeaf() ? "* " : " ");
        walk(n.right, sb);
    }

}

class Main {

    public static void main(String[] args) {

        MyList<String> l = new MyList<>();
        l.add("a");
        l.add("b");
        System.out.println(l);

        MyStack s = new MyStack();
        s.push(1);
        s.push(2);
        System.out.println(s.pop() + s.pop() * 10 + " " + s.count);

        Tree t = new Tree();
        for (int k : new int[] {5, 2, 8, 9}) t.insert(k);
        StringBuilder sb = new StringBuilder();
        Tree.walk(t.root, sb);
        System.out.println(sb);

        Tree.Node n = t.root;
        System.out.println(n.key + " " + new Tree.Node(3).key + " " + n.getClass().getName() + " " + n.getClass().getSimpleName());

        MyStack.Node m = new MyStack().new Node(7, null);
        System.out.println(m.value);
        MyStack.Node m2 = s.new Node(8, m);
        System.out.println(m2.below.value + " " + s.count);

        Object o = n;
        System.out.println(o instanceof Tree.Node);
        System.out.println(o instanceof MyStack.Node x ? x.value : -1);

        Function<Integer, Tree.Node> f = Tree.Node::new;
        System.out.println(f.apply(4).key);
        List<Tree.Node> ns = new ArrayList<>();
        ns.add(n);
        for (Tree.Node q : ns) System.out.println(q.key);

    }

}
"#,
        expected_output: "[a, b]\n12 2\n2* 5 8 9* \n5 3 Tree$Node Node\n7\n7 3\ntrue\n-1\n4\n5\n",
    },
    PositiveCase {
        name: "issue173_var_iterator",
        source: r#"
import java.util.*;

import java.util.function.*;

class Main {

    public static void main(String[] args) {

        Map<String, Integer> m = new TreeMap<>(Map.of("a", 1, "b", 2));

        var it = m.entrySet().iterator();
        while (it.hasNext()) {
            var e = it.next();
            if (e.getValue() == 1) e.setValue(5);
            else it.remove();
        }
        System.out.println(m);

        var l = new ArrayList<>(List.of(1, 2, 3));
        var li = l.iterator();
        int sum = 0;
        while (li.hasNext()) sum += li.next() * 2;
        System.out.println(sum);

        var fr = l.iterator();
        fr.next();
        fr.forEachRemaining(x -> {
            if (x == 2) System.out.println(x + 1);
        });

        var si = Set.of("abc").iterator();
        System.out.println(si.next().length());
        var ki = m.keySet().iterator();
        System.out.println(ki.next() + m);

        var vi = m.values().iterator();
        System.out.println(vi.next() + 1);
        var lit = l.listIterator();
        while (lit.hasNext()) {
            var v = lit.next();
            lit.set(v * v);
        }
        System.out.println(l + " " + (lit.previous() + 1));

        Iterator<Map.Entry<String, Integer>> ex = m.entrySet().iterator();
        var e = ex.next();
        e.setValue(9);
        System.out.println(e.getKey().toUpperCase() + m);

        Iterator<String> st = List.of("x", "yy").iterator();
        String s = st.next();
        System.out.println(s + st.next().length());
        Iterator<Object> os = new ArrayList<Object>(List.of("o", 1)).iterator();
        System.out.println(os.next() + "" + os.next());

        List<Integer> nu = new ArrayList<>();
        nu.add(null);
        var ni = nu.iterator();
        Integer z = ni.next();
        System.out.println(z);
        var n2 = nu.iterator();
        try {
            int q = n2.next();
            System.out.println(q);
        } catch (NullPointerException ex2) {
            System.out.println("NPE");
        }

        Iterator<Integer> big = List.of(1000, 1000).iterator();
        System.out.println(big.next().equals(big.next()));
        var copy = l.iterator();
        var c2 = copy;
        System.out.println(c2.next() + 1);

        var lam = new ArrayList<Supplier<String>>(List.of(() -> "sup")).iterator();
        System.out.println(lam.next().get());

    }

}
"#,
        expected_output: "{a=5}\n12\n3\n3\na{a=5}\n6\n[1, 4, 9] 10\nA{a=9}\nx2\no1\nnull\nNPE\ntrue\n2\nsup\n",
    },
    PositiveCase {
        name: "issue178_enum_record",
        source: r#"
enum Op {
    ADD, SUB;
    int apply(int a) {
        return apply(this, a, 1);
    }
    private static int apply(Op o, int a, int b) {
        return o == ADD ? a + b : a - b;
    }
}

record P(int x) {
    P move(int d) {
        return move(this, d);
    }
    private static P move(P p, int d) {
        return new P(p.x + d);
    }
}

interface Shape {
    double area();
    default String info() {
        return info(this, "s");
    }
    static String info(Shape s, String p) {
        return p + s.area();
    }
}

class Sq implements Shape {
    public double area() {
        return 4;
    }
}

class Main {
    public static void main(String[] args) {
        System.out.println(Op.ADD.apply(3) + Op.SUB.apply(3) + " " + new P(1).move(4) + new Sq().info() + Shape.info(new Sq(), "t"));
    }
}
"#,
        expected_output: "6 P[x=5]s4.0t4.0\n",
    },
    PositiveCase {
        name: "issue178_generic_tree",
        source: r#"
class Tree<T extends Comparable<T>> {

    static class Node<T> {
        T v;
        Node<T> l, r;
        Node(T v) {
            this.v = v;
        }
    }

    Node<T> root;

    void add(T v) {
        root = add(root, v);
    }

    private static <T extends Comparable<T>> Node<T> add(Node<T> n, T v) {
        if (n == null) return new Node<>(v);
        if (v.compareTo(n.v) < 0) n.l = add(n.l, v);
        else n.r = add(n.r, v);
        return n;
    }

    int size() {
        return size(root);
    }

    private static <T> int size(Node<T> n) {
        return n == null ? 0 : size(n.l) + 1 + size(n.r);
    }

}

class Main {
    public static void main(String[] args) {
        Tree<String> t = new Tree<>();
        t.add("b");
        t.add("a");
        t.add("c");
        System.out.println(t.size() + t.root.l.v);
    }
}
"#,
        expected_output: "3a\n",
    },
    PositiveCase {
        name: "issue178_mixed",
        source: r#"
import java.util.function.*;

class Vec {

    final int x;
    Vec(int x) {
        this.x = x;
    }

    Vec plus(Vec o) {
        return plus(this, o);
    }
    static Vec plus(Vec a, Vec b) {
        return new Vec(a.x + b.x);
    }

    static String show(Object o) {
        return "obj";
    }
    String show(String s) {
        return "str" + x;
    }
    static String show(int... v) {
        return "ints" + v.length;
    }
    String show(int i) {
        return "int" + i + show(1, 2);
    }

    class In {
        String go() {
            return show("a") + show(2.5) + plus(new Vec(1)).x;
        }
    }

    static class SIn {
        int go() {
            return plus(new Vec(1), new Vec(2)).x;
        }
    }

    Supplier<Vec> lazy() {
        return () -> plus(this, this);
    }
    Runnable anon() {
        return new Runnable() {
            public void run() {
                System.out.println(show("q") + show('c', 'd') + plus(Vec.this, new Vec(9)).x);
            }
        };
    }

}

class Sub extends Vec {
    Sub(int x) {
        super(x);
    }
    String t() {
        return show("z") + show(true) + plus(this).x + plus(this, this).x;
    }
}

class Main {

    static int twice(int x) {
        return x * 2;
    }
    String twice(String s) {
        return s + s;
    }

    public static void main(String[] args) {

        Vec a = new Vec(3), b = new Vec(4);
        System.out.println(a.plus(b).x + " " + Vec.plus(a, a).x + " " + a.plus(b, b).x);

        System.out.println(a.show("s") + a.show(1) + a.show(1.5) + Vec.show(1, 2, 3));

        System.out.println(a.new In().go() + new Vec.SIn().go() + a.lazy().get().x + new Sub(6).t());
        a.anon().run();

        System.out.println(twice(4) + new Main().twice("m") + new Main().twice(5));

    }

}
"#,
        expected_output: "7 6 8\nstr3int1ints2objints3\nstr3obj436str6obj1212\nstr3ints212\n8mm10\n",
    },
    PositiveCase {
        name: "issue178_person",
        source: r#"
import java.util.*;

class Person implements Comparable<Person> {

    String n;
    int a;
    Person(String n, int a) {
        this.n = n;
        this.a = a;
    }

    public int compareTo(Person o) {
        return compare(this, o);
    }
    static int compare(Person x, Person y) {
        return Integer.compare(x.a, y.a);
    }
    int compare(Person o) {
        return compare(this, o);
    }

    boolean equals(Person p) {
        return p.n.equals(n);
    }
    static boolean equals(Person p, Person q) {
        return p.equals(q);
    }

}

class Main {
    public static void main(String[] args) {
        List<Person> l = new ArrayList<>(List.of(new Person("b", 2), new Person("a", 1)));
        Collections.sort(l);
        System.out.println(l.get(0).n + l.get(0).compare(l.get(1)) + Person.compare(l.get(1), l.get(0)) + Person.equals(l.get(0), l.get(1)));
    }
}
"#,
        expected_output: "a-11false\n",
    },
    PositiveCase {
        name: "issue178_private_overload",
        source: r#"
class Counter {
    private int n;
    public void add(int k) {
        n = add(n, k);
    }
    private int add(int a, int b) {
        return a + b;
    }
    int n() {
        return n;
    }
}

class Bank {
    private double b;
    public boolean pay(double x) {
        return pay(x, "cash");
    }
    private boolean pay(double x, String how) {
        b += x;
        System.out.println(how + b);
        return true;
    }
    static String f(int i) {
        return "int";
    }
    private static String f(long l) {
        return "long";
    }
}

class Main {
    public static void main(String[] args) {
        Counter c = new Counter();
        c.add(3);
        c.add(4);
        System.out.println(c.n());
        System.out.println(new Bank().pay(2.5));
    }
}
"#,
        expected_output: "7\ncash2.5\ntrue\n",
    },
    PositiveCase {
        name: "issue178_tree",
        source: r#"
class Tree {

    static class Node {
        int key;
        Node left, right;
        Node(int key) {
            this.key = key;
        }
    }

    private Node root;

    void insert(int k) {
        root = insert(root, k);
    }

    private static Node insert(Node n, int k) {
        if (n == null) return new Node(k);
        if (k < n.key) n.left = insert(n.left, k);
        else n.right = insert(n.right, k);
        return n;
    }

    int height() {
        return height(root);
    }

    private static int height(Node n) {
        return n == null ? 0 : 1 + Math.max(height(n.left), height(n.right));
    }

    boolean contains(int k) {
        return this.contains(root, k);
    }

    private boolean contains(Node n, int k) {
        return n != null && (n.key == k || contains(k < n.key ? n.left : n.right, k));
    }

    public String toString() {
        return toString(root);
    }

    private static String toString(Node n) {
        return n == null ? "" : toString(n.left) + n.key + " " + toString(n.right);
    }

}

class Main {
    public static void main(String[] args) {
        Tree t = new Tree();
        for (int k : new int[] {5, 2, 8, 1}) t.insert(k);
        System.out.println(t + "" + t.height() + t.contains(8) + t.contains(7));
        System.out.println(t.toString());
    }
}
"#,
        expected_output: "1 2 5 8 3truefalse\n1 2 5 8 \n",
    },
    PositiveCase {
        name: "issue181_abstract_class",
        source: r#"
abstract class Animal {
    private final String name;
    Animal(String name) {
        this.name = name;
    }
    String name() {
        return name;
    }
    abstract String cry();
}

class Dog extends Animal {
    Dog(String n) {
        super(n);
    }
    String cry() {
        return "wan";
    }
}

class Cat extends Animal {
    Cat(String n) {
        super(n);
    }
    String cry() {
        return "nya";
    }
}

abstract class Handler<T extends Animal> {
    final void run(T t) {
        before(t);
        handle(t);
    }
    void before(T t) {
        System.out.println("before " + t.name());
    }
    abstract void handle(T t);
}

class DogHandler extends Handler<Dog> {
    @Override void handle(Dog d) {
        System.out.println(d.cry());
    }
}

class LoudDogHandler extends DogHandler {
    @Override void before(Dog d) {
        super.before(d);
        System.out.println("loud");
    }
    @Override void handle(Dog d) {
        super.handle(d);
        super.handle(d);
    }
}

class Main {
    public static void main(String[] args) {
        Handler<Dog> h = new DogHandler();
        h.run(new Dog("x"));
        h = new LoudDogHandler();
        h.run(new Dog("y"));
        new Handler<Cat>() {
            @Override void handle(Cat c) {
                System.out.println("anon " + c.cry());
            }
        }.run(new Cat("z"));
    }
}
"#,
        expected_output: "before x\nwan\nbefore y\nloud\nwan\nwan\nbefore z\nanon nya\n",
    },
    PositiveCase {
        name: "issue181_base_impl",
        source: r#"
import java.util.*;

abstract class Animal {
    private final String name;
    Animal(String name) {
        this.name = name;
    }
    String name() {
        return name;
    }
    abstract String cry();
}

class Dog extends Animal {
    Dog(String n) {
        super(n);
    }
    String cry() {
        return "wan";
    }
}

class Cat extends Animal {
    Cat(String n) {
        super(n);
    }
    String cry() {
        return "nya";
    }
}

interface Feeder<T extends Animal> {
    void feed(T t);
}

class DogBase {
    public void feed(Dog d) {
        System.out.println("feed " + d.name());
    }
}

class DogFeeder extends DogBase implements Feeder<Dog> {
}

class Group<T extends Animal> implements Feeder<T> {
    List<T> l = new ArrayList<>();
    public void feed(T t) {
        l.add(t);
    }
}

class Puppy extends Dog {
    Puppy() {
        super("p");
    }
}

class PuppyGroup<T extends Dog> implements Feeder<T> {
    public void feed(T t) {
        System.out.println(t.cry() + t.name());
    }
}

enum Kind implements Feeder<Cat> {
    A {
        public void feed(Cat c) {
            System.out.println("A" + c.name());
        }
    }, B;
    public void feed(Cat c) {
        System.out.println("B" + c.name());
    }
}

record Rec(String p) implements Feeder<Dog> {
    public void feed(Dog d) {
        System.out.println(p + d.name());
    }
}

class Main {
    public static void main(String[] args) {
        Feeder<Dog> f = new DogFeeder();
        f.feed(new Dog("a"));
        Group<Dog> g = new Group<>();
        g.feed(new Dog("b"));
        System.out.println(g.l.size());
        Feeder<Puppy> pf = new PuppyGroup<>();
        pf.feed(new Puppy());
        for (Feeder<Cat> k : Kind.values()) k.feed(new Cat("c"));
        f = new Rec("r");
        f.feed(new Dog("d"));
        f = d -> System.out.println("l" + d.name());
        f.feed(new Dog("e"));
        f = new Feeder<>() {
            public void feed(Dog d) {
                System.out.println("n" + d.cry());
            }
        };
        f.feed(new Dog("f"));
    }
}
"#,
        expected_output: "feed a\n1\nwanp\nAc\nBc\nrd\nle\nnwan\n",
    },
    PositiveCase {
        name: "issue181_intersection",
        source: r#"
import java.util.*;

abstract class Animal {
    private final String name;
    Animal(String name) {
        this.name = name;
    }
    String name() {
        return name;
    }
    abstract String cry();
}

class Dog extends Animal {
    Dog(String n) {
        super(n);
    }
    String cry() {
        return "wan";
    }
}

class Cat extends Animal {
    Cat(String n) {
        super(n);
    }
    String cry() {
        return "nya";
    }
}

interface Walker {
    int legs();
    default String walk() {
        return "walk" + legs();
    }
}

class Horse extends Animal implements Walker, Comparable<Horse> {
    int age;
    Horse(String n, int age) {
        super(n);
        this.age = age;
    }
    String cry() {
        return "hin";
    }
    public int legs() {
        return 4;
    }
    public int compareTo(Horse o) {
        return Integer.compare(age, o.age);
    }
}

class Stable<T extends Animal & Walker> {
    private final List<T> l = new ArrayList<>();
    void add(T t) {
        l.add(t);
    }
    String all() {
        StringBuilder sb = new StringBuilder();
        for (T t : l) sb.append(t.name()).append(t.legs()).append(t.walk());
        return sb.toString();
    }
    T first() {
        return l.get(0);
    }
}

interface Race<T extends Animal & Walker> {
    T winner(T a, T b);
}

class AgeRace implements Race<Horse> {
    @Override public Horse winner(Horse a, Horse b) {
        return a.age < b.age ? a : b;
    }
}

class Main {
    static <T extends Animal & Walker> String show(T t) {
        return t.cry() + t.legs();
    }

    static <T extends Animal & Comparable<T>> T oldest(List<T> l) {
        T best = l.get(0);
        for (T t : l) if (t.compareTo(best) > 0) best = t;
        return best;
    }

    static <T extends Number & Comparable<T>> T maxOf(T a, T b) {
        return a.compareTo(b) > 0 ? a : b;
    }
    public static void main(String[] args) {
        Stable<Horse> s = new Stable<>();
        s.add(new Horse("h", 3));
        System.out.println(s.all() + s.first().age);
        System.out.println(show(new Horse("i", 5)) + oldest(List.of(new Horse("j", 1), new Horse("k", 9), new Horse("m", 4))).name());
        Race<Horse> r = new AgeRace();
        System.out.println(r.winner(new Horse("n", 2), new Horse("o", 1)).name());
        System.out.println(maxOf(3, 7) + " " + maxOf(2.5, 1.5));
    }
}
"#,
        expected_output: "h4walk43\nhin4k\no\n7 2.5\n",
    },
    PositiveCase {
        name: "issue181_shelter",
        source: r#"
import java.util.*;

abstract class Animal {
    private final String name;
    Animal(String name) {
        this.name = name;
    }
    String name() {
        return name;
    }
    abstract String cry();
}

class Dog extends Animal {
    Dog(String n) {
        super(n);
    }
    String cry() {
        return "wan";
    }
}

class Cat extends Animal {
    Cat(String n) {
        super(n);
    }
    String cry() {
        return "nya";
    }
}

interface Shelter<T extends Animal> {
    void add(T a);
    int count();
    T find(String n);
    default void addAll(List<T> l) {
        for (T t : l) add(t);
    }
}

class DogShelter implements Shelter<Dog> {
    private final List<Dog> l = new ArrayList<>();
    public void add(Dog d) {
        l.add(d);
    }
    public int count() {
        return l.size();
    }
    @Override public Dog find(String n) {
        for (Dog d : l) if (d.name().equals(n)) return d;
        return null;
    }
}

class CatShelter implements Shelter<Cat> {
    private final Map<String, Cat> m = new HashMap<>();
    @Override public void add(Cat c) {
        m.put(c.name(), c);
    }
    @Override public int count() {
        return m.size();
    }
    @Override public Cat find(String n) {
        return m.get(n);
    }
}

class Main {
    public static void main(String[] args) {
        Shelter<Dog> s = new DogShelter();
        s.add(new Dog("a"));
        s.addAll(List.of(new Dog("b"), new Dog("c")));
        System.out.println(s.count() + s.find("b").cry());
        CatShelter c = new CatShelter();
        c.add(new Cat("t"));
        System.out.println(c.count() + c.find("t").cry());
        Shelter<? extends Animal> any = c;
        System.out.println(any.find("t").name());
    }
}
"#,
        expected_output: "3wan\n1nya\nt\n",
    },
    PositiveCase {
        name: "issue181_through_middle",
        source: r#"
import java.util.*;

abstract class Animal {
    private final String name;
    Animal(String name) {
        this.name = name;
    }
    String name() {
        return name;
    }
    abstract String cry();
}

class Dog extends Animal {
    Dog(String n) {
        super(n);
    }
    String cry() {
        return "wan";
    }
}

class Cat extends Animal {
    Cat(String n) {
        super(n);
    }
    String cry() {
        return "nya";
    }
}

interface Repo<T extends Animal, K> {
    void save(T t, K key);
    T load(K key);
}

abstract class MemoryRepo<E extends Animal> implements Repo<E, String> {
    protected Map<String, E> m = new TreeMap<>();
    @Override public void save(E e, String key) {
        m.put(key, e);
    }
    @Override public E load(String key) {
        return m.get(key);
    }
}

class DogRepo extends MemoryRepo<Dog> {
    @Override public void save(Dog d, String key) {
        System.out.println("save " + key);
        super.save(d, key);
    }
    void save(Cat c, String key) {
        System.out.println("cat");
    }
}

class PlainRepo extends MemoryRepo<Cat> {
}

interface DogOnly extends Repo<Dog, Integer> {
}

class DogList implements DogOnly {
    List<Dog> l = new ArrayList<>();
    public void save(Dog d, Integer i) {
        l.add(i, d);
    }
    public Dog load(Integer i) {
        return l.get(i);
    }
}

class Main {
    public static void main(String[] args) {
        Repo<Dog, String> r = new DogRepo();
        r.save(new Dog("d"), "k");
        System.out.println(r.load("k").cry());
        new DogRepo().save(new Cat("c"), "q");
        Repo<Cat, String> p = new PlainRepo();
        p.save(new Cat("c"), "k");
        System.out.println(p.load("k").name());
        DogOnly o = new DogList();
        o.save(new Dog("i"), 0);
        Repo<Dog, Integer> ri = o;
        System.out.println(ri.load(0).name());
    }
}
"#,
        expected_output: "save k\nwan\ncat\nc\ni\n",
    },
    PositiveCase {
        name: "issue182_arrays_and_lists",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

import java.time.format.*;

import java.time.temporal.*;

class Main {

    public static void main(String[] args) {

        int[] a = {5, 3, 9, 1};
        int[][] g = {{1, 2}, {3}};
        String[] s = {"b", "a"};
        Integer[] w = {3, 1, 2};
        double[] d = new double[2];

        int[] b = Arrays.copyOf(a, 5);
        Arrays.fill(b, 4, 5, 7);
        Arrays.fill(d, 1);
        System.out.println(Arrays.toString(b) + Arrays.toString(d) + Arrays.equals(a, a.clone()) + Arrays.deepToString(g) + Arrays.toString(Arrays.copyOfRange(a, 1, 3)) + Arrays.hashCode(a) + Arrays.stream(a).sum() + Arrays.stream(a, 1, 3).sum());

        Arrays.sort(a);
        Arrays.sort(s);
        Arrays.sort(w, Collections.reverseOrder());
        Arrays.sort(b, 0, 3);
        System.out.println(Arrays.binarySearch(a, 9) + Arrays.toString(s) + Arrays.toString(w) + Arrays.toString(b) + Arrays.asList(1, 2) + Arrays.asList(s) + Arrays.asList());

        List<Integer> l = new ArrayList<>(List.of(4, 2, 8));
        l.add(1);
        l.add(0, 9);
        l.addAll(List.of(7));
        l.addAll(1, List.of(6));
        l.remove(0);
        l.remove(Integer.valueOf(8));
        l.set(0, 5);
        l.sort(null);
        l.sort(Comparator.reverseOrder());
        System.out.println(l + " " + l.indexOf(7) + l.subList(0, 2) + l.toArray(new Integer[0]).length + l.toArray().length + l.equals(List.of()) + l.getFirst());

        Collections.sort(l);
        Collections.sort(l, Comparator.reverseOrder());
        Collections.swap(l, 0, 1);
        Collections.reverse(l);
        Collections.addAll(l, 10, 11);
        System.out.println(l + " " + Collections.max(l) + Collections.max(l, Comparator.reverseOrder()) + Collections.min(l) + Collections.frequency(l, 1) + Collections.nCopies(2, "x") + Collections.emptyList() + Collections.unmodifiableList(l).size());
        Collections.shuffle(l);
        Collections.shuffle(l, new Random(1));

        Map<String, Integer> m = new TreeMap<>();
        m.put("a", 1);
        m.putIfAbsent("b", 2);
        m.merge("a", 5, Integer::sum);
        m.remove("b", 3);
        m.replace("b", 4);
        System.out.println(m + " " + m.getOrDefault("z", 0) + m.get(3 > 2 ? "a" : "b") + m.containsValue(4) + m.computeIfAbsent("q", k -> 8));
        Set<Integer> st = new HashSet<>(l);
        System.out.println(st.contains(1) + " " + st.removeAll(List.of(1)) + st.retainAll(Set.of(2, 4)) + st);

        Deque<String> q = new ArrayDeque<>();
        q.push("a");
        q.addLast("b");
        q.offerFirst("c");
        System.out.println(q.peekFirst() + q.pollLast() + q.pop() + q.size());
        Stack<Integer> k = new Stack<>();
        k.push(1);
        System.out.println(k.search(1) + " " + k.peek());
        ArrayList<Integer> al = new ArrayList<>();
        al.ensureCapacity(10);
        System.out.println(al.isEmpty());
        Random r = new Random(3);
        System.out.println(r.nextInt() + " " + r.nextInt(5) + " " + r.nextInt(3, 9));

    }

}
"#,
        expected_output: "[5, 3, 9, 1, 7][1.0, 1.0]true[[1, 2], [3]][3, 9]10756391812\n3[a, b][3, 2, 1][3, 5, 9, 1, 7][1, 2][a, b][]\n[7, 5, 4, 2, 1] 0[7, 5]55false7\n[1, 2, 4, 7, 5, 10, 11] 11111[x, x][]7\n{a=6, b=4} 06true8\ntrue truetrue[2, 4]\ncbc1\n1 1\ntrue\n-1155099828 0 3\n",
    },
    PositiveCase {
        name: "issue182_dates_and_decimals",
        source: r#"
import java.math.*;

import java.time.*;

import java.time.format.*;

import java.time.temporal.*;

class Main {

    public static void main(String[] args) {

        LocalDate d = LocalDate.of(2025, 1, 31);
        LocalDate e = LocalDate.of(2025, Month.MARCH, 1);
        LocalTime t = LocalTime.of(9, 5);
        long n = 3;
        int i = 2;

        System.out.println(d.plusDays(i).plusDays(n).minusMonths(1).plusYears(1) + " " + d.isBefore(e) + d.isAfter(e) + d.isEqual(d) + d.equals(e) + d.compareTo(e) + " " + d.withDayOfMonth(3) + " " + d.until(e) + d.until(e, ChronoUnit.DAYS) + d.format(DateTimeFormatter.ofPattern("yyyy/MM/dd")) + d.atStartOfDay() + d.atTime(1, 2) + d.atTime(t) + d.atTime(1, 2, 3) + d.getDayOfWeek() + d.lengthOfMonth());

        System.out.println(t + " " + LocalTime.of(1, 2, 3) + " " + LocalTime.of(1, 2, 3, 4) + " " + t.plusHours(n).plusMinutes(i) + t.isBefore(LocalTime.NOON) + LocalDate.parse("2025-02-03") + LocalDate.parse("03/02/2025", DateTimeFormatter.ofPattern("dd/MM/yyyy")) + LocalDateTime.of(2025, 1, 2, 3, 4) + LocalDateTime.of(2025, 1, 2, 3, 4, 5) + LocalDateTime.of(d, t) + LocalDateTime.of(2025, Month.MAY, 2, 3, 4) + LocalDateTime.of(d, t).isBefore(LocalDateTime.of(e, t)) + LocalDateTime.of(d, t).toLocalDate());

        System.out.println(Duration.ofMinutes(90) + " " + Duration.between(t, LocalTime.NOON).toMinutes() + " " + Period.of(1, 2, 3) + Period.between(d, e) + " " + ChronoUnit.DAYS.between(d, e) + " " + DayOfWeek.of(1).plus(2) + Month.of(2).length(true) + LocalDate.ofEpochDay(0));

        BigDecimal a = new BigDecimal("10.25"), b = BigDecimal.valueOf(3);
        BigInteger x = BigInteger.valueOf(12), y = BigInteger.TWO;

        System.out.println(a.add(b) + " " + a.subtract(b) + " " + a.multiply(b) + " " + a.divide(b, 2, RoundingMode.HALF_UP) + " " + a.divide(b, RoundingMode.DOWN) + " " + a.divide(BigDecimal.TWO) + " " + a.setScale(1, RoundingMode.HALF_EVEN) + " " + a.setScale(3) + " " + a.compareTo(b) + " " + a.max(b) + " " + a.pow(i) + " " + a.negate() + a.equals("x") + " " + BigDecimal.valueOf(2.5) + BigDecimal.valueOf(25, 1) + a.movePointLeft(1) + a.toBigInteger());

        System.out.println(x.add(y) + " " + x.mod(BigInteger.TEN) + " " + x.pow(3) + " " + x.gcd(y) + " " + x.modPow(y, BigInteger.TEN) + " " + x.shiftLeft(2) + x.testBit(2) + " " + x.toString(2) + " " + x.compareTo(y) + x.signum() + x.isProbablePrime(5));

    }

}
"#,
        expected_output: "2026-01-05 truefalsetruefalse-2 2025-01-03 P1M1D292025/01/312025-01-31T00:002025-01-31T01:022025-01-31T09:052025-01-31T01:02:03FRIDAY31\n09:05 01:02:03 01:02:03.000000004 12:07true2025-02-032025-02-032025-01-02T03:042025-01-02T03:04:052025-01-31T09:052025-05-02T03:04true2025-01-31\nPT1H30M 175 P1Y2M3DP1M1D 29 WEDNESDAY291970-01-01\n13.25 7.25 30.75 3.42 3.41 5.125 10.2 10.250 1 10.25 105.0625 -10.25false 2.52.51.02510\n14 2 1728 2 4 48true 1100 11false\n",
    },
    PositiveCase {
        name: "issue182_exceptions",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

import java.time.format.*;

import java.time.temporal.*;

class App extends RuntimeException {
    App(String m) {
        super(m, null);
    }
}

class Main {

    public static void main(String[] args) {

        RuntimeException cause = new RuntimeException();
        Object o = 5;
        String none = null;

        Throwable[] all = { new Exception(), new Exception("a"), new Exception("a", cause), new Exception(cause), new IllegalArgumentException("b", new App("x")), new IllegalStateException(new App("y")), new RuntimeException(none), new RuntimeException("c", null), new ArrayIndexOutOfBoundsException(3), new IndexOutOfBoundsException(4), new AssertionError(o), new AssertionError("d", cause), new AssertionError(1.5), new NullPointerException("e"), new NumberFormatException("f"), new java.io.IOException("g", cause), new java.io.UncheckedIOException("h", new java.io.IOException("i")), new NoSuchElementException("j"), new UnsupportedOperationException("k"), new ArithmeticException("l"), new InputMismatchException("m"), new Error("n"), new StackOverflowError() };

        for (Throwable t : all) System.out.println(t + " / " + t.getCause());

    }

}
"#,
        expected_output: "java.lang.Exception / null\njava.lang.Exception: a / null\njava.lang.Exception: a / java.lang.RuntimeException\njava.lang.Exception: java.lang.RuntimeException / java.lang.RuntimeException\njava.lang.IllegalArgumentException: b / App: x\njava.lang.IllegalStateException: App: y / App: y\njava.lang.RuntimeException / null\njava.lang.RuntimeException: c / null\njava.lang.ArrayIndexOutOfBoundsException: Array index out of range: 3 / null\njava.lang.IndexOutOfBoundsException: Index out of range: 4 / null\njava.lang.AssertionError: 5 / null\njava.lang.AssertionError: d / java.lang.RuntimeException\njava.lang.AssertionError: 1.5 / null\njava.lang.NullPointerException: e / null\njava.lang.NumberFormatException: f / null\njava.io.IOException: g / java.lang.RuntimeException\njava.io.UncheckedIOException: h / java.io.IOException: i\njava.util.NoSuchElementException: j / null\njava.lang.UnsupportedOperationException: k / null\njava.lang.ArithmeticException: l / null\njava.util.InputMismatchException: m / null\njava.lang.Error: n / null\njava.lang.StackOverflowError / null\n",
    },
    PositiveCase {
        name: "issue182_locale",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

import java.time.format.*;

import java.time.temporal.*;

class Main {

    public static void main(String[] args) {

        System.out.println(String.format(Locale.US, "%.1f", 2.0) + String.format(Locale.ROOT, "%d", 2) + String.format(Locale.JAPAN, "%,d", 1234) + String.format(Locale.US, "x"));
        System.out.printf(Locale.US, "%5.2f|%s%n", 1.234, "z");

        System.out.println(Math.log(5L) + " " + Math.log10(1000L) + " " + Math.cos(0f) + " " + Math.exp('a' - 97) + " " + Math.log('a'));

    }

}
"#,
        expected_output: "2.021,234x\n 1.23|z\n1.6094379124341003 3.0 1.0 1.0 4.574710978503383\n",
    },
    PositiveCase {
        name: "issue182_numbers",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

import java.time.format.*;

import java.time.temporal.*;

class Main {

    public static void main(String[] args) {

        char c = 'a';
        long big = 5L;
        short sh = 3;
        byte by = 2;
        Integer boxed = 7;
        float f = 1.5f;

        System.out.println(Math.max(c, 1) + " " + Math.max(big, 2) + " " + Math.max(1, 2.5) + " " + Math.max(sh, by) + " " + Math.abs(f) + " " + Math.sqrt(c) + " " + Math.pow(boxed, 2) + " " + Math.floorMod(-7L, 3) + " " + Math.round(f) + " " + Math.log(big) + " " + Math.hypot(3, 4) + " " + Math.clamp(12L, 1, 10));

        System.out.println(Integer.compare(c, boxed) + " " + Integer.parseInt("ff", 16) + " " + Integer.toBinaryString(c) + " " + Integer.toString(10, 2) + " " + Integer.valueOf("12") + " " + Integer.valueOf(3) + " " + Integer.sum(sh, by) + " " + Integer.toHexString(255) + " " + Integer.bitCount(7) + " " + Long.parseLong("9") + " " + Long.compare(1, big) + " " + Double.compare(1, 2.5) + " " + Double.parseDouble("2.5") + " " + Double.isNaN(0.0 / 0) + " " + Double.toString(3) + " " + Boolean.parseBoolean("true"));

        System.out.println(Character.isDigit(c) + " " + Character.isLetter(65) + " " + Character.getNumericValue('7') + " " + Character.toUpperCase(c) + " " + Character.toString(97) + " " + Character.toString(c) + " " + Character.isUpperCase("Ab".charAt(0)) + " " + Character.forDigit(11, 16) + " " + Character.digit('f', 16));

        Object o = 3;
        Comparable<Integer> cmp = 4;
        System.out.println(Objects.equals(1, null) + " " + Objects.hash() + " " + Objects.hash(1, "a", 2.0) + " " + Objects.requireNonNull(o) + " " + Objects.requireNonNull(o, "msg") + " " + Objects.requireNonNullElse(null, 5) + " " + Objects.toString(null, "none") + " " + cmp.compareTo(3) + " " + boxed.compareTo(9) + " " + boxed.equals(7));

    }

}
"#,
        expected_output: "97 5 2.5 3 1.5 9.848857801796104 49.0 2 2 1.6094379124341003 5.0 10\n1 255 1100001 1010 12 3 5 ff 3 9 -1 -1 2.5 true 3.0 true\nfalse true 7 A a a true b 15\nfalse 1 1073775583 3 3 5 none 1 -1 true\n",
    },
    PositiveCase {
        name: "issue182_text",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

import java.time.format.*;

import java.time.temporal.*;

class Main {

    public static void main(String[] args) {

        StringBuilder sb = new StringBuilder("hello");
        char[] cs = {'x', 'y'};
        char c = 'l';
        String n = null;

        sb.append(1).append('c').append(2.5).append(true).append(cs).append(n).append("abcdef", 1, 3).append(new StringBuilder("sb")).insert(0, 'a').insert(1, 12).insert(2, "zz").insert(0, 1.5).insert(0, true);

        System.out.println(sb);
        sb.setCharAt(0, 'Q');
        sb.deleteCharAt(1).delete(0, 2).replace(0, 1, "R").reverse();
        sb.setLength(5);
        System.out.println(sb + " " + sb.indexOf("e") + " " + sb.indexOf("e", 1) + " " + sb.length() + " " + sb.charAt(c - 'l') + " " + sb.substring(1) + " " + sb.substring(1, 2));

        String s = "Hello, World";
        System.out.println(s.indexOf('o') + " " + s.indexOf("o", 5) + " " + " " + s.lastIndexOf('o', 6) + " " + s.replace('l', 'L') + " " + s.contentEquals(sb) + " " + s.split(",").length + " " + s.split(",", 2).length + " " + s.startsWith("World", 7) + " " + s.repeat(1) + " " + s.toUpperCase() + " " + s.substring('b' - 'a') + " " + s.charAt(c - 'j') + " " + s.regionMatches(true, 0, "HELLO", 0, 5) + " " + s.compareTo("Hello") + " " + s.concat("!") + " " + s.formatted());

        System.out.println(String.join("-", "a", "b", "c") + String.join("-", List.of("d", "e")) + String.join("-") + String.join("/", new String[]{"f", "g"}) + String.valueOf(cs) + String.valueOf(3) + String.valueOf('c') + String.valueOf(o()) + String.format("%d%s", 1, "x") + String.format("plain") + String.format(Locale.US, "%.1f", 2.0) + "%s-%d".formatted("z", 3) + String.valueOf(cs, 0, 1));

    }

    static Object o() {
        return "obj";
    }

}
"#,
        expected_output: "true1.5a1zz2hello1c2.5truexynullbcsb\nbscbl -1 -1 5 b scbl s\n4 8  4 HeLLo, WorLd false 2 2 true Hello, World HELLO, WORLD ello, World l true 7 Hello, World! Hello, World\na-b-cd-ef/gxy3cobj1xplain2.0z-3x\n",
    },
    PositiveCase {
        name: "issue183_callable_catch",
        source: r#"
import java.io.IOException;

import java.util.concurrent.Callable;

class Main {

    public static void main(String[] args) {

        Callable<String> c = () -> "x";

        try {
            System.out.println(c.call());
        } catch (IOException e) {
            System.out.println("io");
        } catch (Exception e) {
            System.out.println("ex");
        }

        Callable<Integer> f = () -> {
            throw new IOException("bad");
        };

        try {
            System.out.println(f.call());
        } catch (IOException e) {
            System.out.println("io " + e.getMessage());
        } catch (Exception e) {
            System.out.println("ex");
        }

        try {
            run(c);
            run(f);
        } catch (Exception e) {
            System.out.println(e);
        }

    }

    static <T> void run(Callable<T> c) throws Exception {
        System.out.println(c.call());
    }

}
"#,
        expected_output: "x\nio bad\nx\njava.io.IOException: bad\n",
    },
    PositiveCase {
        name: "issue183_compact_fields",
        source: r#"
String a = "x";

int b = 1;

void main() {
    int a = 2;
    IO.println(a + b);
    f();
}

void f() {
    String b = a;
    IO.println(b);
}
"#,
        expected_output: "3\nx\n",
    },
    PositiveCase {
        name: "issue183_constructor_modifiers",
        source: r#"
class A {
    public A() {
        System.out.print("a");
    }
}

class B {
    protected B() {
        System.out.print("b");
    }
    private B(int x) {
        System.out.print(x);
    }
    static B of() {
        return new B(3);
    }
}

class C {
    C() {
        System.out.println("c");
    }
    final void f() {
    }
    static final int N = 1;
}

enum E {
    X;
    private E() {
    }
}

record R(int x) {
    public R {
        if (x < 0) x = 0;
    }
    public R(String s) {
        this(s.length());
    }
}

class Main {

    public static void main(String[] args) {

        new A();
        new B();
        B.of();
        new C().f();
        System.out.println(E.X + " " + new R(-1) + new R("abc") + C.N);

    }

}
"#,
        expected_output: "ab3c\nX R[x=0]R[x=3]1\n",
    },
    PositiveCase {
        name: "issue183_enum_constants",
        source: r#"
enum A {
    X, Y }

enum B {
    X, Y, }

enum C {
    X, Y;
}

enum D {
    X(1), Y(2) {
        @Override int f() {
            return 9;
        }
    };
    private final int v;
    private D(int v) {
        this.v = v;
    }
    int f() {
        return v;
    }
}

enum E {
    ;
    static int f() {
        return 3;
    }
}

class Main {

    public static void main(String[] args) {

        System.out.println(A.Y + " " + B.X + " " + C.values().length + " " + D.X.f() + D.Y.f() + " " + E.f());

    }

}
"#,
        expected_output: "Y X 2 19 3\n",
    },
    PositiveCase {
        name: "issue183_other_static_methods",
        source: r#"
import java.util.*;

import java.util.regex.Pattern;

import java.util.stream.*;

class Main {

    public static void main(String[] args) {

        String s = "a1";
        List<Integer> l = List.of(1, 2);
        System.out.println(Pattern.matches("[a-z]\\d", s) + " " + Pattern.compile(Pattern.quote(s)).matcher("xa1").find());

        System.out.println(Stream.of(s, "b").collect(Collectors.joining(",", "<", ">")) + IntStream.range(0, 3).sum() + Stream.iterate(1, x -> x * 2).limit(4).toList() + Map.of("k", 1) + Map.entry("a", 2) + Set.of(3) + List.copyOf(l) + Optional.ofNullable(s).orElse("z"));

    }

}
"#,
        expected_output: "true true\n<a1,b>3[1, 2, 4, 8]{k=1}a=2[3][1, 2]a1\n",
    },
    PositiveCase {
        name: "issue183_override_standard",
        source: r#"
import java.io.*;

import java.util.*;

abstract class Base implements AutoCloseable, Comparable<Base> {
    int v;
    Base(int v) {
        this.v = v;
    }
}

class A extends Base {
    A(int v) {
        super(v);
    }
    @Override public void close() {
        System.out.println("close " + v);
    }
    @Override public int compareTo(Base o) {
        return Integer.compare(v, o.v);
    }
}

interface Res extends Closeable {
    @Override void close();
}

class B implements Res {
    @Override public void close() {
        System.out.println("B");
    }
}

record R(int x) implements Comparable<R> {
    @Override public int compareTo(R o) {
        return o.x - x;
    }
}

class C {
    public void close() {
        System.out.println("C");
    }
    public int compareTo(C o) {
        return 7;
    }
}

class Main {

    public static void main(String[] args) {

        try (A a = new A(1); B b = new B()) {
            System.out.println(a.compareTo(new A(2)));
        }

        List<R> l = new ArrayList<>(List.of(new R(1), new R(2)));
        Collections.sort(l);
        System.out.println(l);

        new C().close();
        System.out.println(new C().compareTo(new C()));

        try (AutoCloseable c = new AutoCloseable() {
            @Override public void close() {
                System.out.println("anon");
            }
        }) {
            System.out.println("in");
        } catch (Exception e) {
        }

    }

}
"#,
        expected_output: "-1\nB\nclose 1\n[R[x=2], R[x=1]]\nC\n7\nin\nanon\n",
    },
    PositiveCase {
        name: "issue183_strip_indent",
        source: r#"
class Main {

    public static void main(String[] args) {

        String s = """
                a
                  b
                c
                """.stripIndent();

        System.out.print("[" + s + "]");

        String[] all = {"  a\n    b\n  c\n", "  a\n b", "  a\n  b\n  ", "", "   ", "\n", "  a  \n\n    b", "    a\n  ", "\u3000\u3000あ\n\u3000い"};

        for (String t : all) System.out.println("[" + t.stripIndent().replace("\n", "|") + "]");

    }

}
"#,
        expected_output: "[a\n  b\nc\n][  a|    b|  c|]\n[ a|b]\n[a|b|]\n[]\n[]\n[|]\n[a||  b]\n[  a|]\n[　あ|い]\n",
    },
    PositiveCase {
        name: "issue183_time_imports",
        source: r#"
import java.time.*;

import java.time.format.ResolverStyle;

import java.time.temporal.ChronoUnit;

import java.util.OptionalLong;

import java.util.OptionalInt;

import java.util.concurrent.Callable;

import java.io.Closeable;

class Main {

    public static void main(String[] args) throws Exception {

        Instant i = Instant.ofEpochSecond(0);
        System.out.println(i + " " + Year.of(2024).isLeap() + " " + YearMonth.of(2024, 2) + " " + ResolverStyle.STRICT + " " + ChronoUnit.DAYS.between(java.time.LocalDate.of(2025, 1, 1), java.time.LocalDate.of(2025, 1, 5)));

        OptionalLong l = java.util.stream.LongStream.of(3, 1).max();
        OptionalInt n = OptionalInt.empty();
        System.out.println(l.getAsLong() + " " + n.isPresent());

        Closeable c = () -> System.out.println("closed");
        Callable<String> s = () -> "s";
        c.close();
        System.out.println(s.call());

    }

}
"#,
        expected_output: "1970-01-01T00:00:00Z true 2024-02 STRICT 4\n3 false\nclosed\ns\n",
    },
    PositiveCase {
        name: "issue186_abstract_classes",
        source: r#"
import java.util.*;

import java.util.function.*;

import java.util.stream.*;

import java.time.*;

import java.time.temporal.ChronoUnit;

abstract class F implements IntUnaryOperator {
    int twice(int x) {
        return applyAsInt(applyAsInt(x));
    }
}

class G extends F {
    public int applyAsInt(int x) {
        return x * 3;
    }
}

abstract class Conv<T> implements Function<String, T> {
    T all(String... s) {
        T r = null;
        for (String x : s) r = apply(x);
        return r;
    }
}

class Len extends Conv<Integer> {
    @Override public Integer apply(String s) {
        return s.length();
    }
}

abstract class Base implements Runnable {
    public void run() {
        System.out.println("base");
    }
}

abstract class Mid extends Base implements Runnable {
    void go() {
        run();
    }
}

class Leaf extends Mid {
}

class Main {

    public static void main(String[] args) throws Exception {

        F f = new G();
        System.out.println(f.twice(2) + " " + f.applyAsInt(1));
        IntUnaryOperator op = f;
        System.out.println(op.applyAsInt(5));
        Conv<Integer> c = new Len();
        System.out.println(c.all("a", "bcd") + c.apply("xy") + " " + Stream.of("p", "qq").map(c).toList());

        Mid m = new Leaf();
        m.go();
        m.run();
        Runnable r = m;
        r.run();
        new F() {
            public int applyAsInt(int x) {
                return x + 1;
            }
        }.twice(0);

    }

}
"#,
        expected_output: "18 3\n15\n5 [1, 2]\nbase\nbase\nbase\n",
    },
    PositiveCase {
        name: "issue186_enum_comparator",
        source: r#"
import java.util.*;

import java.util.function.*;

import java.time.*;

import java.time.temporal.ChronoUnit;

enum By implements Comparator<String> {
    LEN {
        public int compare(String a, String b) {
            return a.length() - b.length();
        }
    }, NAT {
        public int compare(String a, String b) {
            return a.compareTo(b);
        }
    }
}

enum Kind implements Supplier<String> {
    A {
        @Override public String get() {
            return "a!";
        }
    }, B {
        @Override public String get() {
            return "b!";
        }
    }
}

class Main {

    public static void main(String[] args) throws Exception {

        List<String> l = new ArrayList<>(List.of("ccc", "a", "bb"));
        l.sort(By.LEN);
        System.out.println(l);
        l.sort(By.NAT.reversed());
        System.out.println(l);

        By b = By.NAT;
        System.out.println(b.compare("a", "b") + " " + l.stream().max(By.LEN).get());
        for (Kind k : Kind.values()) System.out.println(k.get());
        Supplier<String> s = Kind.B;
        System.out.println(s.get());

    }

}
"#,
        expected_output: "[a, bb, ccc]\n[ccc, bb, a]\n-1 ccc\na!\nb!\nb!\n",
    },
    PositiveCase {
        name: "issue186_enum_operator",
        source: r#"
import java.util.function.*;

import java.util.stream.*;

import java.time.*;

import java.time.temporal.ChronoUnit;

enum Op implements IntBinaryOperator {
    ADD("+") {
        @Override public int applyAsInt(int a, int b) {
            return a + b;
        }
    }, MUL("*") {
        public int applyAsInt(int a, int b) {
            return a * b;
        }
    };
    final String s;
    Op(String s) {
        this.s = s;
    }
    int twice(int a) {
        return applyAsInt(a, a);
    }
}

enum Plain implements IntUnaryOperator {
    NEG;
    public int applyAsInt(int x) {
        return -x;
    }
}

class Main {

    public static void main(String[] args) throws Exception {

        for (Op o : Op.values()) System.out.println(o + o.s + o.applyAsInt(3, 4) + o.twice(5));

        IntBinaryOperator f = Op.MUL;
        System.out.println(f.applyAsInt(6, 7) + " " + IntStream.of(1, 2, 3).reduce(0, Op.ADD) + " " + Op.valueOf("ADD").applyAsInt(1, 1) + Plain.NEG.applyAsInt(4) + IntStream.of(1, 2).map(Plain.NEG).sum());

    }

}
"#,
        expected_output: "ADD+710\nMUL*1225\n42 6 2-4-3\n",
    },
    PositiveCase {
        name: "issue187_collections_object",
        source: r#"
import java.util.*;

import java.time.*;

import java.time.temporal.ChronoUnit;

class A {
    final int v;
    A(int v) {
        this.v = v;
    }
    @Override public boolean equals(Object o) {
        return o instanceof A a && a.v == v;
    }
    @Override public int hashCode() {
        return v;
    }
}

class Main {

    public static void main(String[] args) throws Exception {

        Object o = "a";
        List<Integer> l = new ArrayList<>(List.of(1, 2));
        List<String> t = new ArrayList<>(List.of("a", "b"));
        System.out.println(l.contains("a") + " " + l.indexOf("x") + " " + t.contains(o) + " " + t.contains(1) + " " + t.remove(o) + t + l.remove("1") + l);

        Set<String> s = new HashSet<>(List.of("a", "b"));
        System.out.println(s.contains(o) + " " + s.contains(1) + " " + s.remove(o) + s + s.remove('b'));
        Set<A> as = new HashSet<>(List.of(new A(1)));
        Object oa = new A(1);
        System.out.println(as.contains(oa) + " " + as.contains("1") + " " + List.of(new A(2)).contains(new A(2)));

        Map<String, Integer> m = new HashMap<>(Map.of("a", 1));
        System.out.println(m.get(o) + " " + m.get(1) + " " + m.containsKey(o) + m.containsKey('a') + m.containsValue("1") + m.getOrDefault(2, 9) + m.remove(3) + m.remove(o) + m);
        Deque<Integer> d = new ArrayDeque<>(List.of(1));
        System.out.println(d.contains("1"));

    }

}
"#,
        expected_output: "false -1 true false true[b]false[1, 2]\ntrue false true[b]false\ntrue false true\n1 null truefalsefalse9null1{}\nfalse\n",
    },
    PositiveCase {
        name: "issue187_equals_object",
        source: r#"
import java.time.*;

import java.time.temporal.ChronoUnit;

class P {
    final Object v;
    P(Object v) {
        this.v = v;
    }
    @Override public boolean equals(Object o) {
        return o instanceof P p && "x".equals(p.v);
    }
    @Override public int hashCode() {
        return 1;
    }
}

class Main {

    public static void main(String[] args) throws Exception {

        Object o = "a";
        Integer n = null;
        String s = "b";
        System.out.println("a".equals(o) + " " + "a".equals(1) + " " + "1".equals(1) + " " + s.equals(new int[0]) + " " + "a".equals(null) + " " + "a".equals(n) + " " + "a".equals('a') + " " + "a".equals(new StringBuilder("a")) + " " + new P(3).equals(new P("x")));

        String z = null;
        try {
            System.out.println(z.equals(o));
        } catch (NullPointerException e) {
            System.out.println("npe");
        }

    }

}
"#,
        expected_output: "true false false false false false false false true\nnpe\n",
    },
    PositiveCase {
        name: "issue188_class_argument",
        source: r#"
import java.util.*;

import java.util.function.*;

import java.time.*;

import java.time.temporal.ChronoUnit;

class A {
    int a = 1;
}

class U {
    static <T> T make(Class<T> c, Supplier<T> f) {
        System.out.println(c.getSimpleName());
        return f.get();
    }
    static <T> void with(Class<T> c, T v, Consumer<T> f) {
        f.accept(v);
    }
    <T> T first(List<?> l, Class<T> c) {
        for (Object o : l) if (c.isInstance(o)) return c.cast(o);
        return null;
    }
    static <T> List<T> filter(List<?> l, Class<T> c) {
        List<T> r = new ArrayList<>();
        for (Object o : l) if (c.isInstance(o)) r.add(c.cast(o));
        return r;
    }
}

class Main {

    public static void main(String[] args) throws Exception {

        A x = U.make(A.class, A::new);
        System.out.println(x.a + U.make(A.class, () -> new A()).a);
        U.with(A.class, x, y -> System.out.println(y.a + 1));
        List<Object> l = List.of(1, "abc", 2, x);

        for (Integer i : U.filter(l, Integer.class)) System.out.println(i + 1);
        System.out.println(new U().first(l, String.class).length() + " " + new U().first(l, A.class).a + " " + new U().first(l, Double.class));

        Object o = "s";
        String s = String.class.cast(o);
        System.out.println(s + Integer.class.cast(null));
        try {
            Integer.class.cast(o);
        } catch (ClassCastException e) {
            System.out.println(e.getMessage());
        }

    }

}
"#,
        expected_output: "A\nA\n2\n2\n2\n3\n3 1 null\nsnull\nCannot cast java.lang.String to java.lang.Integer\n",
    },
    PositiveCase {
        name: "issue188_event_bus",
        source: r#"
import java.util.*;

import java.time.*;

import java.time.temporal.ChronoUnit;

abstract class Event {
    final int t;
    Event(int t) {
        this.t = t;
    }
}

class Click extends Event {
    final String b;
    Click(int t, String b) {
        super(t);
        this.b = b;
    }
}

class Key extends Event {
    final char c;
    Key(int t, char c) {
        super(t);
        this.c = c;
    }
}

interface Listener<E extends Event> {
    void on(E e);
}

class Bus {
    private final Map<Class<?>, List<Listener<? extends Event>>> m = new HashMap<>();
    <E extends Event> void sub(Class<E> c, Listener<E> l) {
        m.computeIfAbsent(c, k -> new ArrayList<>()).add(l);
    }
    @SuppressWarnings("unchecked") <E extends Event> void pub(E e) {
        for (Listener<? extends Event> l : m.getOrDefault(e.getClass(), List.of())) ((Listener<E>) l).on(e);
    }
}

class Log implements Listener<Click> {
    int n;
    @Override public void on(Click c) {
        n++;
        System.out.println("log " + c.b + c.t);
    }
}

class Main {

    public static void main(String[] args) throws Exception {

        Bus b = new Bus();
        Log g = new Log();
        b.sub(Click.class, g);
        b.sub(Key.class, k -> System.out.println("key " + k.c));
        b.sub(Click.class, c -> System.out.println("again " + c.b));

        b.pub(new Click(1, "OK"));
        b.pub(new Key(2, 'x'));
        System.out.println(g.n);

    }

}
"#,
        expected_output: "log OK1\nagain OK\nkey x\n1\n",
    },
    PositiveCase {
        name: "issue188_instance_generic_method",
        source: r#"
import java.util.*;

import java.util.function.*;

import java.time.*;

import java.time.temporal.ChronoUnit;

class Box<T> {
    final T v;
    Box(T v) {
        this.v = v;
    }
    <R> Box<R> map(Function<? super T, ? extends R> f) {
        return new Box<>(f.apply(v));
    }
    <A, R> Box<R> zip(Box<A> o, BiFunction<T, A, R> f) {
        return new Box<>(f.apply(v, o.v));
    }
}

interface Act<E> {
    void on(E e);
}

class Runner {
    <E> void run(E e, Act<E> a) {
        a.on(e);
    }
    <E> void each(List<E> l, Act<E> a) {
        for (E e : l) a.on(e);
    }
}

class Main {

    public static void main(String[] args) throws Exception {

        Runner r = new Runner();
        r.run("abc", s -> System.out.println(s.length()));
        r.each(List.of(1, 2), i -> System.out.println(i * 2));
        Box<String> b = new Box<>("hey");
        System.out.println(b.map(String::length).v + b.map(s -> s + "!").v + b.zip(new Box<>(3), (s, n) -> s.repeat(n)).v.length());

    }

}
"#,
        expected_output: "3\n2\n4\n3hey!9\n",
    },
    PositiveCase {
        name: "issue189_day_and_month",
        source: r#"
import java.time.*;

import java.time.temporal.ChronoUnit;

class Main {

    public static void main(String[] args) throws Exception {

        LocalDate d = LocalDate.of(2024, 2, 29);
        System.out.println(d.getDayOfWeek().ordinal() + " " + d.getMonth().ordinal() + " " + d.getMonth().compareTo(Month.MAY) + " " + DayOfWeek.valueOf("FRIDAY") + Month.valueOf("MAY") + DayOfWeek.SUNDAY.compareTo(DayOfWeek.MONDAY));

        try {
            DayOfWeek.valueOf("Friday");
        } catch (IllegalArgumentException e) {
            System.out.println(e.getMessage());
        }

    }

}
"#,
        expected_output: "3 1 -3 FRIDAYMAY6\nNo enum constant java.time.DayOfWeek.Friday\n",
    },
    PositiveCase {
        name: "issue189_durations",
        source: r#"
import java.time.*;

import java.time.temporal.ChronoUnit;

class Main {

    public static void main(String[] args) throws Exception {

        Duration d = Duration.ofMinutes(135).plusSeconds(7).plusMillis(250);
        System.out.println(d + " " + d.toHours() + " " + d.toHoursPart() + ":" + d.toMinutesPart() + ":" + d.toSecondsPart() + "." + d.toMillisPart() + " " + d.toDaysPart() + " " + d.getNano());

        System.out.println(d.plusMinutes(5) + " " + d.minusHours(1) + " " + d.plusDays(2) + " " + d.multipliedBy(2) + " " + d.negated() + " " + d.compareTo(Duration.ofHours(1)) + Duration.ZERO.compareTo(d) + d.compareTo(d) + " " + Duration.ZERO + Duration.ZERO.isZero() + " " + d.minusNanos(1) + " " + d.toNanos());

        long ms = Duration.ofDays(100).toMillis();
        System.out.println(ms + " " + Instant.ofEpochMilli(1700000000123L).toEpochMilli() + " " + Instant.ofEpochSecond(5000000000L).getEpochSecond() + " " + Instant.ofEpochSecond(5000000000L) + " " + LocalDate.of(2024, 1, 1).toEpochDay() + " " + ChronoUnit.SECONDS.between(LocalDateTime.of(1900, 1, 1, 0, 0), LocalDateTime.of(2024, 1, 1, 0, 0)));

    }

}
"#,
        expected_output: "PT2H15M7.25S 2 2:15:7.250 0 250000000\nPT2H20M7.25S PT1H15M7.25S PT50H15M7.25S PT4H30M14.5S PT-2H-15M-7.25S 1-10 PT0Strue PT2H15M7.249999999S 8107250000000\n8640000000 1700000000123 5000000000 2128-06-11T08:53:20Z 19723 3913056000\n",
    },
    PositiveCase {
        name: "issue189_periods",
        source: r#"
import java.time.*;

import java.time.temporal.ChronoUnit;

class Main {

    public static void main(String[] args) throws Exception {

        Period p = Period.of(1, 14, 3);
        System.out.println(p.plusDays(4) + " " + p.minusMonths(2) + " " + p.plusYears(1) + " " + p.toTotalMonths() + " " + p.normalized() + " " + p.negated() + " " + p.multipliedBy(2) + " " + Period.ZERO + Period.ZERO.isZero());

        LocalDate d = LocalDate.of(2024, 1, 31);
        System.out.println(d.plus(p) + " " + d.plus(1, ChronoUnit.MONTHS) + " " + d.minus(2, ChronoUnit.WEEKS) + " " + d.plus(3, ChronoUnit.DAYS) + " " + d.minus(1, ChronoUnit.YEARS));

    }

}
"#,
        expected_output: "P1Y14M7D P1Y12M3D P2Y14M3D 26 P2Y2M3D P-1Y-14M-3D P2Y28M6D P0Dtrue\n2026-04-03 2024-02-29 2024-01-17 2024-02-03 2023-01-31\n",
    },
    PositiveCase {
        name: "issue189_strings_and_arrays",
        source: r#"
import java.util.*;

import java.time.*;

import java.time.temporal.ChronoUnit;

class Main {

    public static void main(String[] args) throws Exception {

        String s = "abcabc";
        System.out.println(s.indexOf(98) + " " + s.toUpperCase(Locale.ROOT) + "ABC".toLowerCase(Locale.ENGLISH) + s.contains(new StringBuilder("bc")) + s.replace(new StringBuilder("a"), new StringBuilder("X")) + s.replace("b", new StringBuilder("Y")));

        StringBuilder sb = new StringBuilder("abc");
        sb.insert(0, new char[]{'x', 'y'}).insert(1, 5);
        System.out.println(sb + " " + sb.subSequence(0, 2));
        Object[] a = {"p", 2, null};
        String[] b = {"q", "r"};

        System.out.println(String.format("%s %d %s", a) + String.format("%s-%s", b) + String.format("%s", new Object[]{"z"}) + String.format("%s%s", "t", "u"));
        System.out.printf("%s=%s%n", b);
        System.out.println(Arrays.deepHashCode(new int[][]{{1}, {2, 3}}) + " " + Arrays.deepHashCode(new String[][]{{"a", null}, {}}) + " " + Arrays.deepHashCode(new Integer[]{1, 2}));

    }

}
"#,
        expected_output: "1 ABCABCabctrueXbcXbcaYcaYc\nx5yabc x5\np 2 nullq-rztu\nq=r\n2979 123970 994\n",
    },
    PositiveCase {
        name: "issue193_char_index",
        source: r#"
import java.util.*;

class Main {

    static List<Integer> list() {
        return new ArrayList<>(List.of(3, 1, 2, 0));
    }

    static void show(Object... r) {
        System.out.println(Arrays.toString(r));
    }

    public static void main(String[] args) {

        List<String> l = new ArrayList<>();
        for (int i = 0; i < 100; i++) l.add("" + i);

        show(l.remove('A'));

    }

}
"#,
        expected_output: "[65]\n",
    },
    PositiveCase {
        name: "issue193_char_values",
        source: r#"
import java.util.*;

class Main {

    static List<Integer> list() {
        return new ArrayList<>(List.of(3, 1, 2, 0));
    }

    static void show(Object... r) {
        System.out.println(Arrays.toString(r));
    }

    public static void main(String[] args) {

        List<Character> l = new ArrayList<>(List.of('a', 'b', 'c', 'd', 'e', 'f'));

        var c = l.get(0);
        l.remove(c);
        show(l);

        for (Character x : List.of('b')) l.remove(x);

        l.remove(new ArrayDeque<>(List.of('c')).poll());
        show(l);

        Stack<Character> st = new Stack<>();
        st.push('d');
        l.remove(st.pop());
        show(l);

        Object o = 'e';
        if (o instanceof Character x) l.remove(x);
        show(l);

    }

}
"#,
        expected_output: "[[b, c, d, e, f]]\n[[d, e, f]]\n[[e, f]]\n[[f]]\n",
    },
    PositiveCase {
        name: "issue193_int_loops",
        source: r#"
import java.util.*;

import java.util.function.*;

import java.util.stream.*;

record Rec(int v) {}

class Main {

    static List<Integer> list() {
        return new ArrayList<>(List.of(3, 1, 2, 0));
    }

    static void show(Object... r) {
        System.out.println(Arrays.toString(r));
    }

    public static void main(String[] args) {

        for (int i : List.of(1)) {
            List<Integer> l = list();
            show(l.remove(i), l);
        }

        for (int i : new int[] {1}) {
            List<Integer> l = list();
            show(l.remove(i), l);
        }

        for (var i : new int[] {1}) {
            List<Integer> l = list();
            show(l.remove(i), l);
        }

        IntStream.range(1, 2).forEach(i -> {
            List<Integer> l = list();
            show(l.remove(i), l);
        });

        IntConsumer c = i -> {
            List<Integer> l = list();
            show(l.remove(i), l);
        };

        c.accept(1);

        if (new Rec(1) instanceof Rec(int v)) {
            List<Integer> k = list();
            show(k.remove(v), k);
        }

        if (new Rec(1) instanceof Rec(var v)) {
            List<Integer> k = list();
            show(k.remove(v), k);
        }

        for (int i = 3; i >= 0; i--) {
            List<Integer> k = list();
            if (k.get(i) == 1) show(k.remove(i), k);
        }

    }

}
"#,
        expected_output: "[1, [3, 2, 0]]\n[1, [3, 2, 0]]\n[1, [3, 2, 0]]\n[1, [3, 2, 0]]\n[1, [3, 2, 0]]\n[1, [3, 2, 0]]\n[1, [3, 2, 0]]\n[1, [3, 2, 0]]\n",
    },
    PositiveCase {
        name: "issue193_int_values",
        source: r#"
import java.util.*;

import java.util.function.*;

import java.util.stream.*;

class B {
    int value = 1;
    int get() {
        return value;
    }
}

record Rec(int v) {}

interface Cust {
    int f(int x);
}

enum Day {
    MON, TUE }

class Main {

    static int S = 1;

    static int sget() {
        return 1;
    }

    static List<Integer> list() {
        return new ArrayList<>(List.of(3, 1, 2, 0));
    }

    static void show(Object... r) {
        System.out.println(Arrays.toString(r));
    }

    public static void main(String[] args) {

        int i = 1;
        var v = 1;
        Integer a = 1;
        int[] arr = {1};
        Rec rec = new Rec(1);
        List<Integer> one = List.of(1);

        OptionalInt oi = OptionalInt.of(1);
        IntSupplier is = () -> 1;
        IntBinaryOperator op = Integer::sum;
        ToIntFunction<String> ti = String::length;

        byte by = 1;
        short sh = 1;
        Cust cust = x -> x;
        Scanner sc = new Scanner("1");

        List<Integer> l0 = list();
        show(l0.remove(i), l0);

        List<Integer> l1 = list();
        show(l1.remove(v), l1);

        List<Integer> l2 = list();
        show(l2.remove(1), l2);

        List<Integer> l3 = list();
        show(l3.remove(i + 0), l3);

        List<Integer> l4 = list();
        show(l4.remove(a + 0), l4);

        List<Integer> l5 = list();
        show(l5.remove((int) a), l5);

        List<Integer> l6 = list();
        show(l6.remove(a.intValue()), l6);

        List<Integer> l7 = list();
        show(l7.remove(Integer.parseInt("1")), l7);

        List<Integer> l8 = list();
        show(l8.remove(new B().value), l8);

        List<Integer> l9 = list();
        show(l9.remove(new B().get()), l9);

        List<Integer> l10 = list();
        show(l10.remove(S), l10);

        List<Integer> l11 = list();
        show(l11.remove(sget()), l11);

        List<Integer> l12 = list();
        show(l12.remove(arr[0]), l12);

        List<Integer> l13 = list();
        show(l13.remove(rec.v()), l13);

        List<Integer> l14 = list();
        show(l14.remove(list().size() - 3), l14);

        List<Integer> l15 = list();
        show(l15.remove(list().indexOf(1)), l15);

        List<Integer> l16 = list();
        show(l16.remove(one.size()), l16);

        List<Integer> l17 = list();
        show(l17.remove("a".length()), l17);

        List<Integer> l18 = list();
        show(l18.remove(oi.getAsInt()), l18);

        List<Integer> l19 = list();
        show(l19.remove(oi.orElse(1)), l19);

        List<Integer> l20 = list();
        show(l20.remove(is.getAsInt()), l20);

        List<Integer> l21 = list();
        show(l21.remove(op.applyAsInt(1, 0)), l21);

        List<Integer> l22 = list();
        show(l22.remove(ti.applyAsInt("a")), l22);

        List<Integer> l23 = list();
        show(l23.remove(IntStream.of(1).sum()), l23);

        List<Integer> l24 = list();
        show(l24.remove(Math.max(1, 0)), l24);

        List<Integer> l25 = list();
        show(l25.remove(-(-a)), l25);

        List<Integer> l26 = list();
        show(l26.remove(one.size() > 0 ? 1 : 0), l26);

        List<Integer> l27 = list();
        show(l27.remove(new int[] {1}.length), l27);

        List<Integer> l28 = list();
        show(l28.remove(Stream.of(1).mapToInt(x -> x).sum()), l28);

        List<Integer> l29 = list();
        show(l29.remove(by), l29);

        List<Integer> l30 = list();
        show(l30.remove(sh), l30);

        List<Integer> l31 = list();
        show(l31.remove("x".compareTo("w")), l31);

        List<Integer> l32 = list();
        show(l32.remove(cust.f(1)), l32);

        List<Integer> l33 = list();
        show(l33.remove(a > 0 ? a : 0), l33);

        List<Integer> l34 = list();
        show(l34.remove(IntStream.of(1, 2).min().getAsInt()), l34);

        List<Integer> l35 = list();
        show(l35.remove(one.hashCode() * 0 + 1), l35);

        List<Integer> l36 = list();
        show(l36.remove(Collections.frequency(one, 1)), l36);

        List<Integer> l37 = list();
        show(l37.remove(Day.TUE.ordinal()), l37);

        List<Integer> l38 = list();
        show(l38.remove(sc.nextInt()), l38);

        List<Integer> l39 = list();
        show(l39.remove(new Random(1).nextInt(1)), l39);

    }

}
"#,
        expected_output: "[1, [3, 2, 0]]\n[1, [3, 2, 0]]\n[1, [3, 2, 0]]\n[1, [3, 2, 0]]\n[1, [3, 2, 0]]\n[1, [3, 2, 0]]\n[1, [3, 2, 0]]\n[1, [3, 2, 0]]\n[1, [3, 2, 0]]\n[1, [3, 2, 0]]\n[1, [3, 2, 0]]\n[1, [3, 2, 0]]\n[1, [3, 2, 0]]\n[1, [3, 2, 0]]\n[1, [3, 2, 0]]\n[1, [3, 2, 0]]\n[1, [3, 2, 0]]\n[1, [3, 2, 0]]\n[1, [3, 2, 0]]\n[1, [3, 2, 0]]\n[1, [3, 2, 0]]\n[1, [3, 2, 0]]\n[1, [3, 2, 0]]\n[1, [3, 2, 0]]\n[1, [3, 2, 0]]\n[1, [3, 2, 0]]\n[1, [3, 2, 0]]\n[1, [3, 2, 0]]\n[1, [3, 2, 0]]\n[1, [3, 2, 0]]\n[1, [3, 2, 0]]\n[1, [3, 2, 0]]\n[1, [3, 2, 0]]\n[1, [3, 2, 0]]\n[1, [3, 2, 0]]\n[1, [3, 2, 0]]\n[1, [3, 2, 0]]\n[1, [3, 2, 0]]\n[1, [3, 2, 0]]\n[3, [1, 2, 0]]\n",
    },
    PositiveCase {
        name: "issue193_integer_library",
        source: r#"
import java.util.*;

import java.util.function.*;

import java.util.stream.*;

class Main {

    static List<Integer> list() {
        return new ArrayList<>(List.of(3, 1, 2, 0));
    }

    static void show(Object... r) {
        System.out.println(Arrays.toString(r));
    }

    public static void main(String[] args) {

        Map<String, Integer> m = new HashMap<>(Map.of("a", 1));
        Map<String, Integer> m2 = new HashMap<>(m);

        Queue<Integer> q = new ArrayDeque<>(List.of(1));
        Stack<Integer> st = new Stack<>();
        st.push(1);

        TreeSet<Integer> ts = new TreeSet<>(Set.of(1));
        TreeMap<Integer, Integer> tm = new TreeMap<>(Map.of(1, 1));

        Iterator<Integer> it = List.of(1).iterator();
        PriorityQueue<Integer> pq = new PriorityQueue<>(List.of(1));

        LinkedList<Integer> ll = new LinkedList<>(List.of(1));
        Vector<Integer> vec = new Vector<>(List.of(1));

        Supplier<Integer> sup = () -> 1;
        Function<Integer, Integer> fn = x -> x;
        UnaryOperator<Integer> un = x -> x;
        BinaryOperator<Integer> bi = Integer::sum;

        List<Integer> l0 = list();
        show(l0.remove(m.get("a")), l0);

        List<Integer> l1 = list();
        show(l1.remove(m.getOrDefault("b", 1)), l1);

        List<Integer> l2 = list();
        show(l2.remove(q.peek()), l2);

        List<Integer> l3 = list();
        show(l3.remove(q.poll()), l3);

        List<Integer> l4 = list();
        show(l4.remove(st.peek()), l4);

        List<Integer> l5 = list();
        show(l5.remove(st.pop()), l5);

        List<Integer> l6 = list();
        show(l6.remove(list().remove(1)), l6);

        List<Integer> l7 = list();
        show(l7.remove(list().getFirst()), l7);

        List<Integer> l8 = list();
        show(l8.remove(Collections.max(List.of(1, 0))), l8);

        List<Integer> l9 = list();
        show(l9.remove(Collections.min(List.of(1, 2))), l9);

        List<Integer> l10 = list();
        show(l10.remove(Optional.of(1).get()), l10);

        List<Integer> l11 = list();
        show(l11.remove(Optional.of(1).orElse(2)), l11);

        List<Integer> l12 = list();
        show(l12.remove(Optional.of(1).orElseThrow()), l12);

        List<Integer> l13 = list();
        show(l13.remove(Stream.of(1, 0).reduce(0, Integer::sum)), l13);

        List<Integer> l14 = list();
        show(l14.remove(ts.first()), l14);

        List<Integer> l15 = list();
        show(l15.remove(ts.last()), l15);

        List<Integer> l16 = list();
        show(l16.remove(ts.floor(1)), l16);

        List<Integer> l17 = list();
        show(l17.remove(tm.firstKey()), l17);

        List<Integer> l18 = list();
        show(l18.remove(tm.lastKey()), l18);

        List<Integer> l19 = list();
        show(l19.remove(tm.firstEntry().getKey()), l19);

        List<Integer> l20 = list();
        show(l20.remove(tm.firstEntry().getValue()), l20);

        List<Integer> l21 = list();
        show(l21.remove(it.next()), l21);

        List<Integer> l22 = list();
        show(l22.remove(pq.peek()), l22);

        List<Integer> l23 = list();
        show(l23.remove(pq.poll()), l23);

        List<Integer> l24 = list();
        show(l24.remove(m.remove("a")), l24);

        List<Integer> l25 = list();
        show(l25.remove(ll.removeFirst()), l25);

        List<Integer> l26 = list();
        show(l26.remove(sup.get()), l26);

        List<Integer> l27 = list();
        show(l27.remove(fn.apply(1)), l27);

        List<Integer> l28 = list();
        show(l28.remove(un.apply(1)), l28);

        List<Integer> l29 = list();
        show(l29.remove(bi.apply(1, 0)), l29);

        List<Integer> l30 = list();
        show(l30.remove(Objects.requireNonNull(sup.get())), l30);

        List<Integer> l31 = list();
        show(l31.remove(Stream.of(1).max(Comparator.naturalOrder()).get()), l31);

        List<Integer> l32 = list();
        show(l32.remove(vec.get(0)), l32);

        List<Integer> l33 = list();
        show(l33.remove(m2.values().iterator().next()), l33);

        List<Integer> l34 = list();
        show(l34.remove(m2.merge("a", 0, Integer::sum)), l34);

        List<Integer> l35 = list();
        show(l35.remove(Stream.of(1).toList().get(0)), l35);

        List<Integer> l36 = list();
        show(l36.remove(Stream.of(1).findFirst().get()), l36);

    }

}
"#,
        expected_output: "[true, [3, 2, 0]]\n[true, [3, 2, 0]]\n[true, [3, 2, 0]]\n[true, [3, 2, 0]]\n[true, [3, 2, 0]]\n[true, [3, 2, 0]]\n[true, [3, 2, 0]]\n[true, [1, 2, 0]]\n[true, [3, 2, 0]]\n[true, [3, 2, 0]]\n[true, [3, 2, 0]]\n[true, [3, 2, 0]]\n[true, [3, 2, 0]]\n[true, [3, 2, 0]]\n[true, [3, 2, 0]]\n[true, [3, 2, 0]]\n[true, [3, 2, 0]]\n[true, [3, 2, 0]]\n[true, [3, 2, 0]]\n[true, [3, 2, 0]]\n[true, [3, 2, 0]]\n[true, [3, 2, 0]]\n[true, [3, 2, 0]]\n[true, [3, 2, 0]]\n[true, [3, 2, 0]]\n[true, [3, 2, 0]]\n[true, [3, 2, 0]]\n[true, [3, 2, 0]]\n[true, [3, 2, 0]]\n[true, [3, 2, 0]]\n[true, [3, 2, 0]]\n[true, [3, 2, 0]]\n[true, [3, 2, 0]]\n[true, [3, 2, 0]]\n[true, [3, 2, 0]]\n[true, [3, 2, 0]]\n[true, [3, 2, 0]]\n",
    },
    PositiveCase {
        name: "issue193_integer_loops",
        source: r#"
import java.util.*;

import java.util.stream.*;

class Main {

    static List<Integer> list() {
        return new ArrayList<>(List.of(3, 1, 2, 0));
    }

    static void show(Object... r) {
        System.out.println(Arrays.toString(r));
    }

    public static void main(String[] args) {

        List<Integer> l = list();

        for (Integer x : List.of(1, 2)) l.remove(x);

        show(l);

        l = list();

        for (var x : List.of(1)) l.remove(x);

        show(l);

        List<Integer> m = list();

        List.of(1).forEach(x -> m.remove(x));

        List.of(2).forEach(m::remove);

        Stream.of(3).forEach(x -> m.remove(x));

        show(m);

        for (Integer x : new Integer[] {0}) m.remove(x);

        show(m);

        for (Map.Entry<Integer, Integer> e : Map.of(1, 2).entrySet()) {
            List<Integer> n = list();
            n.remove(e.getKey());
            n.remove(e.getValue());
            show(n);
        }

    }

}
"#,
        expected_output: "[[3, 0]]\n[[3, 2, 0]]\n[[0]]\n[[]]\n[[3, 0]]\n",
    },
    PositiveCase {
        name: "issue193_integer_members",
        source: r#"
import java.util.*;

class Box {
    Integer value = 1;
    List<Integer> list = List.of(1);
    Integer get() {
        return value;
    }
}

record Rec(Integer v) {}

class G<T> {
    T t;
    G(T t) {
        this.t = t;
    }
    T get() {
        return t;
    }
}

class Main {

    static Integer S = 1;

    static Integer sget() {
        return 1;
    }

    static <T> T id(T t) {
        return t;
    }

    static List<Integer> list() {
        return new ArrayList<>(List.of(3, 1, 2, 0));
    }

    static void show(Object... r) {
        System.out.println(Arrays.toString(r));
    }

    public static void main(String[] args) {

        Rec rec = new Rec(1);
        Integer[] arr = {1};

        List<Integer> l0 = list();
        show(l0.remove(new Box().value), l0);

        List<Integer> l1 = list();
        show(l1.remove(new Box().get()), l1);

        List<Integer> l2 = list();
        show(l2.remove(sget()), l2);

        List<Integer> l3 = list();
        show(l3.remove(S), l3);

        List<Integer> l4 = list();
        show(l4.remove(new Box().list.get(0)), l4);

        List<Integer> l5 = list();
        show(l5.remove(rec.v()), l5);

        List<Integer> l6 = list();
        show(l6.remove(id(1)), l6);

        List<Integer> l7 = list();
        show(l7.remove(arr[0]), l7);

        List<Integer> l8 = list();
        show(l8.remove(new G<>(1).t), l8);

        List<Integer> l9 = list();
        show(l9.remove(new G<>(1).get()), l9);

    }

}
"#,
        expected_output: "[true, [3, 2, 0]]\n[true, [3, 2, 0]]\n[true, [3, 2, 0]]\n[true, [3, 2, 0]]\n[true, [3, 2, 0]]\n[true, [3, 2, 0]]\n[true, [3, 2, 0]]\n[true, [3, 2, 0]]\n[true, [3, 2, 0]]\n[true, [3, 2, 0]]\n",
    },
    PositiveCase {
        name: "issue193_integer_patterns",
        source: r#"
import java.util.*;

record Rec(Integer v) {}

class Main {

    static List<Integer> list() {
        return new ArrayList<>(List.of(3, 1, 2, 0));
    }

    static void show(Object... r) {
        System.out.println(Arrays.toString(r));
    }

    public static void main(String[] args) {

        Object o = 1;

        List<Integer> l = list();

        if (o instanceof Integer i) show(l.remove(i), l);

        switch (o) {
            case Integer i -> {
                List<Integer> k = list();
                show(k.remove(i), k);
            }
            default -> {}
        }

        List<Integer> n = list();

        switch (o) {
            case Integer i when i > 0 -> show(n.remove(i), n);
            default -> {}
        }

        if (new Rec(1) instanceof Rec(Integer v)) {
            List<Integer> k = list();
            show(k.remove(v), k);
        }

        if (new Rec(1) instanceof Rec(var v)) {
            List<Integer> k = list();
            show(k.remove(v), k);
        }

    }

}
"#,
        expected_output: "[true, [3, 2, 0]]\n[true, [3, 2, 0]]\n[true, [3, 2, 0]]\n[true, [3, 2, 0]]\n[true, [3, 2, 0]]\n",
    },
    PositiveCase {
        name: "issue193_integer_variables",
        source: r#"
import java.util.*;

class Main {

    static List<Integer> list() {
        return new ArrayList<>(List.of(3, 1, 2, 0));
    }

    static void show(Object... r) {
        System.out.println(Arrays.toString(r));
    }

    public static void main(String[] args) {

        Integer a = 1;
        var b = Integer.valueOf(1);
        var c = list().get(1);
        final Integer d = a;

        Integer ternary = a > 0 ? a : null;

        List<Integer> l0 = list();
        show(l0.remove(a), l0);

        List<Integer> l1 = list();
        show(l1.remove(b), l1);

        List<Integer> l2 = list();
        show(l2.remove(c), l2);

        List<Integer> l3 = list();
        show(l3.remove(d), l3);

        List<Integer> l4 = list();
        show(l4.remove(a++), l4);

        List<Integer> l5 = list();
        show(l5.remove(a -= 1), l5);

        List<Integer> l6 = list();
        show(l6.remove(a = 1), l6);

        List<Integer> l7 = list();
        show(l7.remove((Integer) 1), l7);

        List<Integer> l8 = list();
        show(l8.remove((Object) 1), l8);

        List<Integer> l9 = list();
        show(l9.remove(Integer.valueOf(1)), l9);

        List<Integer> l10 = list();
        show(l10.remove(ternary), l10);

    }

}
"#,
        expected_output: "[true, [3, 2, 0]]\n[true, [3, 2, 0]]\n[true, [3, 2, 0]]\n[true, [3, 2, 0]]\n[true, [3, 2, 0]]\n[true, [3, 2, 0]]\n[true, [3, 2, 0]]\n[true, [3, 2, 0]]\n[true, [3, 2, 0]]\n[true, [3, 2, 0]]\n[true, [3, 2, 0]]\n",
    },
    PositiveCase {
        name: "issue193_other_lists",
        source: r#"
import java.util.*;

class MyList extends ArrayList<Integer> {}

class Main {

    static List<Integer> list() {
        return new ArrayList<>(List.of(3, 1, 2, 0));
    }

    static void show(Object... r) {
        System.out.println(Arrays.toString(r));
    }

    public static void main(String[] args) {

        List<Character> cs = new ArrayList<>(List.of('a', 'b'));
        Character c = 'a';
        cs.remove(c);
        show(cs);

        cs.remove(Character.valueOf('b'));
        show(cs);

        List<Long> ls = new ArrayList<>(List.of(5L, 6L));
        ls.remove(5L);
        show(ls);
        ls.remove(0);
        show(ls);

        List<String> ss = new ArrayList<>(List.of("a", "b"));
        Integer i = 1;
        show(ss.remove(i), ss);

        LinkedList<Integer> ll = new LinkedList<>(list());
        for (Integer x : List.of(1)) ll.remove(x);
        show(ll);

        ArrayList<Integer> al = new ArrayList<>(list());
        for (Integer x : List.of(1)) al.remove(x);
        show(al);

        List<Integer> nul = new ArrayList<>(Arrays.asList(1, null, 2));
        Integer z = null;
        nul.remove(z);
        show(nul);

        MyList my = new MyList();
        my.addAll(list());
        for (Integer x : List.of(1)) my.remove(x);
        my.remove(0);
        show(my);

    }

}
"#,
        expected_output: "[[b]]\n[[]]\n[[6]]\n[[]]\n[false, [a, b]]\n[[3, 2, 0]]\n[[3, 2, 0]]\n[[1, 2]]\n[[2, 0]]\n",
    },
    PositiveCase {
        name: "issue193_var_null",
        source: r#"
import java.util.*;

class Main {

    static void f(int i) {
        System.out.println("int");
    }

    static void f(Integer i) {
        System.out.println("Integer");
    }

    static void f(Object i) {
        System.out.println("Object");
    }

    static List<Integer> list() {
        return new ArrayList<>(List.of(3, 1, 2, 0));
    }

    static void show(Object... r) {
        System.out.println(Arrays.toString(r));
    }

    public static void main(String[] args) {

        var x = List.of(1).get(0);
        var y = Map.of("a", 1000).get("a");
        int z = x + 1;
        x++;

        show(x, y, z, x == 2, y.equals(1000), x.compareTo(3));
        f(x);
        f(z);
        f(y);

        Object o = 5;
        if (o instanceof Integer i) {
            f(i);
            show(i == 5, i + 1);
        }

        x = null;
        show(x);

    }

}
"#,
        expected_output: "[2, 1000, 2, true, true, -1]\nInteger\nint\nInteger\nInteger\n[true, 6]\n[null]\n",
    },
    PositiveCase {
        name: "issue195_varargs_overload",
        source: r#"
class Main {

    static void f(Object o) {
        System.out.println("Object");
    }

    static void f(Object... o) {
        System.out.println("varargs");
    }

    static void g(int a) {
        System.out.println("int");
    }

    static void g(int... a) {
        System.out.println("ints" + a.length);
    }

    static void call() {
        f("a");
        f("a", "b");
        f();
        g(1);
        g(1, 2);
        g();
        g(new int[] {1});
    }

    public static void main(String[] args) {
        call();
    }

}
"#,
        expected_output: "Object\nvarargs\nvarargs\nint\nints2\nints0\nints1\n",
    },
    PositiveCase {
        name: "issue195_varargs_places",
        source: r#"
import java.util.function.*;

class Util {

    static int max(int first, int... rest) {
        int m = first;
        for (int r : rest) m = Math.max(m, r);
        return m;
    }

    static int twice(int a) {
        return max(a) * 2;
    }

    int instance(int a) {
        return max(a, 1) + count("x");
    }

    private int count(String... s) {
        return s.length;
    }

    static final int BASE = max(7);

    Util() {
        System.out.println("new " + max(3) + count("a"));
    }

}

interface Shape {

    static int total(int... v) {
        return v.length;
    }

    static int one() {
        return total(1);
    }

    default int two() {
        return total(1, 2);
    }

}

record Rec(int a) {

    static Rec of(int... v) {
        return new Rec(v[0]);
    }

    static Rec make() {
        return of(9);
    }

}

enum Level {

    LOW, HIGH;

    static int size(Level... l) {
        return l.length;
    }

    static int check() {
        return size(LOW);
    }

}

class Child extends Util {

    static int inherited() {
        return max(5);
    }

}

class Main {

    static class Inner {
        static int go() {
            return add(1);
        }
    }

    static int add(int... v) {
        return v.length;
    }

    static int lambda() {
        Supplier<Integer> s = () -> add(1);
        return s.get();
    }

    public static void main(String[] args) {

        System.out.println(Util.twice(4) + " " + new Util().instance(5) + " " + Util.BASE);

        System.out.println(Shape.one() + " " + new Shape() {}
        .two() + " " + Rec.make() + " " + Level.check());

        System.out.println(Child.inherited() + " " + Inner.go() + " " + lambda());

    }

}
"#,
        expected_output: "new 31\n8 6 7\n1 2 Rec[a=9] 1\n5 1 1\n",
    },
    PositiveCase {
        name: "issue195_varargs_static",
        source: r#"
import java.util.*;

class Main {

    static void before() {
        show("a");
        show(1, 2);
        show();
        sum(1);
        show((Object) null);
        show(new Object[] {1, 2});
    }

    static void show(Object... r) {
        System.out.println(r.length + Arrays.toString(r));
    }

    static int sum(int... v) {
        int s = 0;
        for (int i : v) s += i;
        System.out.println(s);
        return s;
    }

    static void names(String first, String... rest) {
        System.out.println(first + rest.length);
    }

    static <T> List<T> listOf(T... items) {
        return new ArrayList<>(Arrays.asList(items));
    }

    static int recurse(int... v) {
        return v.length == 0 ? 0 : v[0] + recurse(Arrays.copyOfRange(v, 1, v.length));
    }

    static void after() {
        show("b");
        show('c', 2.5, null);
        sum(1, 2, 3);
        sum(new int[] {4, 5});
        System.out.println(listOf("z") + " " + listOf(1, 2));
        System.out.println(recurse(1, 2, 3));
    }

    static long wide(long... v) {
        return v.length;
    }

    static String mix(String f, Object... a) {
        return String.format(f, a);
    }

    static void more() {
        System.out.println(wide(1) + wide(1, 2L));
        System.out.println(mix("%s-%d", "k", 3));
        System.out.println(mix("plain"));
    }

    public static void main(String[] args) {
        before();
        after();
        more();
        show("m");
    }

}
"#,
        expected_output: "1[a]\n2[1, 2]\n0[]\n1\n1[null]\n2[1, 2]\n1[b]\n3[c, 2.5, null]\n6\n9\n[z] [1, 2]\n6\n3\nk-3\nplain\n1[m]\n",
    },
    PositiveCase {
        name: "issue195_varargs_super",
        source: r#"
interface Logger2 {

    default int log(String f, Object... a) {
        System.out.println(f + a.length);
        return a.length;
    }

}

class Impl implements Logger2 {

    public int log(String f, Object... a) {
        return Logger2.super.log(f) + Logger2.super.log(f, 1) + Logger2.super.log(f, a);
    }

}

class Outer {

    static class In {

        static int n(int... v) {
            return v.length;
        }

        static <T> T first(T... v) {
            return v[0];
        }

    }

}

class Main {

    public static void main(String[] args) {

        System.out.println(new Impl().log("x", 1, 2, 3));

        System.out.println(Outer.In.n() + Outer.In.n(1) + Outer.In.n(1, 2) + Outer.In.n(new int[] {1, 2, 3}));

        String s = Outer.In.first("a", "b");

        System.out.println(s.length() + Outer.In.first("abc").length());

    }

}
"#,
        expected_output: "x0\nx1\nx3\n4\n6\n4\n",
    },
    PositiveCase {
        name: "issue196_chrono_types",
        source: r#"
import java.time.*;

import java.time.temporal.*;

class Main {

    public static void main(String[] args) {

        System.out.println(ChronoUnit.MONTHS.between(YearMonth.of(2024, 1), YearMonth.of(2025, 3)) + " " + ChronoUnit.YEARS.between(YearMonth.of(2024, 3), YearMonth.of(2026, 1)));

        System.out.println(ChronoUnit.YEARS.between(Year.of(2020), Year.of(2025)) + " " + ChronoUnit.DECADES.between(Year.of(2020), Year.of(2001)));

        LocalDateTime a = LocalDateTime.of(2024, 1, 31, 10, 0), b = LocalDateTime.of(2026, 1, 31, 9, 59);

        System.out.println(ChronoUnit.YEARS.between(a, b) + " " + ChronoUnit.MONTHS.between(a, b) + " " + ChronoUnit.MONTHS.between(b, a) + " " + ChronoUnit.DAYS.between(a, b));

        ZoneId z = ZoneId.of("Asia/Tokyo");

        System.out.println(ChronoUnit.MONTHS.between(ZonedDateTime.of(a, z), ZonedDateTime.of(b, z)) + " " + ChronoUnit.HOURS.between(ZonedDateTime.of(a, z), ZonedDateTime.of(b, z)));

        System.out.println(ChronoUnit.MONTHS.between(LocalDate.of(2024, 3, 31), LocalDate.of(2024, 2, 29)) + " " + ChronoUnit.MONTHS.between(LocalDate.of(2024, 1, 31), LocalDate.of(2024, 2, 29)));

        System.out.println(ChronoUnit.MILLIS.between(LocalTime.of(1, 0, 0, 999_999_999), LocalTime.of(1, 0, 2)) + " " + ChronoUnit.DAYS.between(Instant.ofEpochSecond(0), Instant.ofEpochSecond(200000)));

        System.out.println(a.plus(2, ChronoUnit.HOURS) + " " + a.minus(1, ChronoUnit.HALF_DAYS) + " " + a.plus(1, ChronoUnit.MONTHS) + " " + a.plus(3, ChronoUnit.WEEKS));

        System.out.println(LocalTime.of(23, 0).plus(90, ChronoUnit.MINUTES) + " " + LocalTime.of(1, 0).minus(5, ChronoUnit.SECONDS));

        try {
            ChronoUnit.HOURS.between(LocalDate.of(2024, 1, 1), LocalDate.of(2024, 1, 2));
        } catch (DateTimeException e) {
            System.out.println(e.getMessage());
        }

        try {
            LocalTime.of(1, 0).plus(1, ChronoUnit.DAYS);
        } catch (DateTimeException e) {
            System.out.println(e);
        }

    }

}
"#,
        expected_output: "14 1\n5 -1\n1 23 -23 730\n23 17543\n-1 0\n1000 2\n2024-01-31T12:00 2024-01-30T22:00 2024-02-29T10:00 2024-02-21T10:00\n00:30 00:59:55\nUnsupported unit: Hours\njava.time.temporal.UnsupportedTemporalTypeException: Unsupported unit: Days\n",
    },
    PositiveCase {
        name: "issue196_chrono_unit",
        source: r#"
import java.time.*;

import java.time.temporal.*;

import java.util.*;

class Main {

    public static void main(String[] args) {

        for (ChronoUnit u : List.of(ChronoUnit.DAYS, ChronoUnit.HOURS, ChronoUnit.MINUTES, ChronoUnit.SECONDS, ChronoUnit.WEEKS, ChronoUnit.MONTHS, ChronoUnit.YEARS)) System.out.println(u + " " + u.name());

        System.out.println("単位: " + ChronoUnit.DAYS + String.format(" %s", ChronoUnit.MILLIS) + String.valueOf(ChronoUnit.DECADES) + ChronoUnit.DAYS.toString() + List.of(ChronoUnit.NANOS));

        LocalDateTime a = LocalDateTime.of(2000, 1, 31, 10, 0), b = LocalDateTime.of(2125, 3, 1, 9, 59, 30, 5000);

        for (ChronoUnit u : new ChronoUnit[] {ChronoUnit.HALF_DAYS, ChronoUnit.DAYS, ChronoUnit.WEEKS, ChronoUnit.HOURS, ChronoUnit.DECADES, ChronoUnit.CENTURIES, ChronoUnit.MICROS}) System.out.println(u + " " + u.between(a, b) + " " + u.between(b, a));

        System.out.println(ChronoUnit.NANOS.between(LocalTime.of(1, 0), LocalTime.of(1, 1)));

        System.out.println(LocalDate.of(2024, 2, 29).plus(1, ChronoUnit.DECADES) + " " + LocalDate.of(2024, 2, 29).minus(1, ChronoUnit.CENTURIES));

        try {
            LocalDate.of(2024, 1, 1).plus(1, ChronoUnit.HOURS);
        } catch (UnsupportedTemporalTypeException e) {
            System.out.println(e.getMessage());
        }

        Map<ChronoUnit, Integer> m = new HashMap<>();
        m.put(ChronoUnit.DAYS, 1);
        System.out.println(m + " " + m.get(ChronoUnit.DAYS) + (ChronoUnit.DAYS == ChronoUnit.HOURS));

    }

}
"#,
        expected_output: "Days DAYS\nHours HOURS\nMinutes MINUTES\nSeconds SECONDS\nWeeks WEEKS\nMonths MONTHS\nYears YEARS\n単位: Days MillisDecadesDays[Nanos]\nHalfDays 91369 -91369\nDays 45684 -45684\nWeeks 6526 -6526\nHours 1096439 -1096439\nDecades 12 -12\nCenturies 1 -1\nMicros 3947183970000005 -3947183970000005\n60000000000\n2034-02-28 1924-02-29\nUnsupported unit: Hours\n{Days=1} 1false\n",
    },
    PositiveCase {
        name: "issue200_display_name",
        source: r#"
import java.text.NumberFormat;

import java.time.*;

import java.time.format.*;

import java.util.*;

import java.util.concurrent.*;

class Main {

    public static void main(String[] args) {

        System.out.println(DayOfWeek.MONDAY.getDisplayName(TextStyle.SHORT, Locale.JAPANESE) + " " + Month.MARCH.getDisplayName(TextStyle.FULL, Locale.US));

        for (TextStyle s : TextStyle.values()) {

            for (Locale l : new Locale[] {Locale.JAPANESE, Locale.JAPAN, Locale.US, Locale.ENGLISH, Locale.UK, Locale.ROOT, Locale.CANADA}) {

                StringBuilder text = new StringBuilder(s + " " + l + ":");

                for (DayOfWeek d : DayOfWeek.values()) text.append(d.getDisplayName(s, l)).append(',');

                for (Month m : Month.values()) text.append(m.getDisplayName(s, l)).append(',');

                System.out.println(text);

            }

        }

        LocalDate date = LocalDate.of(2026, 12, 23);

        System.out.println(date.getDayOfWeek().getDisplayName(TextStyle.FULL, Locale.JAPAN) + date.getMonth().getDisplayName(TextStyle.SHORT, Locale.ENGLISH));

    }

}
"#,
        expected_output: "月 March\nFULL ja:月曜日,火曜日,水曜日,木曜日,金曜日,土曜日,日曜日,1月,2月,3月,4月,5月,6月,7月,8月,9月,10月,11月,12月,\nFULL ja_JP:月曜日,火曜日,水曜日,木曜日,金曜日,土曜日,日曜日,1月,2月,3月,4月,5月,6月,7月,8月,9月,10月,11月,12月,\nFULL en_US:Monday,Tuesday,Wednesday,Thursday,Friday,Saturday,Sunday,January,February,March,April,May,June,July,August,September,October,November,December,\nFULL en:Monday,Tuesday,Wednesday,Thursday,Friday,Saturday,Sunday,January,February,March,April,May,June,July,August,September,October,November,December,\nFULL en_GB:Monday,Tuesday,Wednesday,Thursday,Friday,Saturday,Sunday,January,February,March,April,May,June,July,August,September,October,November,December,\nFULL :Mon,Tue,Wed,Thu,Fri,Sat,Sun,Jan,Feb,Mar,Apr,May,Jun,Jul,Aug,Sep,Oct,Nov,Dec,\nFULL en_CA:Monday,Tuesday,Wednesday,Thursday,Friday,Saturday,Sunday,January,February,March,April,May,June,July,August,September,October,November,December,\nFULL_STANDALONE ja:月曜日,火曜日,水曜日,木曜日,金曜日,土曜日,日曜日,1月,2月,3月,4月,5月,6月,7月,8月,9月,10月,11月,12月,\nFULL_STANDALONE ja_JP:月曜日,火曜日,水曜日,木曜日,金曜日,土曜日,日曜日,1月,2月,3月,4月,5月,6月,7月,8月,9月,10月,11月,12月,\nFULL_STANDALONE en_US:Monday,Tuesday,Wednesday,Thursday,Friday,Saturday,Sunday,January,February,March,April,May,June,July,August,September,October,November,December,\nFULL_STANDALONE en:Monday,Tuesday,Wednesday,Thursday,Friday,Saturday,Sunday,January,February,March,April,May,June,July,August,September,October,November,December,\nFULL_STANDALONE en_GB:Monday,Tuesday,Wednesday,Thursday,Friday,Saturday,Sunday,January,February,March,April,May,June,July,August,September,October,November,December,\nFULL_STANDALONE :Mon,Tue,Wed,Thu,Fri,Sat,Sun,Jan,Feb,Mar,Apr,May,Jun,Jul,Aug,Sep,Oct,Nov,Dec,\nFULL_STANDALONE en_CA:Monday,Tuesday,Wednesday,Thursday,Friday,Saturday,Sunday,January,February,March,April,May,June,July,August,September,October,November,December,\nSHORT ja:月,火,水,木,金,土,日,1月,2月,3月,4月,5月,6月,7月,8月,9月,10月,11月,12月,\nSHORT ja_JP:月,火,水,木,金,土,日,1月,2月,3月,4月,5月,6月,7月,8月,9月,10月,11月,12月,\nSHORT en_US:Mon,Tue,Wed,Thu,Fri,Sat,Sun,Jan,Feb,Mar,Apr,May,Jun,Jul,Aug,Sep,Oct,Nov,Dec,\nSHORT en:Mon,Tue,Wed,Thu,Fri,Sat,Sun,Jan,Feb,Mar,Apr,May,Jun,Jul,Aug,Sep,Oct,Nov,Dec,\nSHORT en_GB:Mon,Tue,Wed,Thu,Fri,Sat,Sun,Jan,Feb,Mar,Apr,May,Jun,Jul,Aug,Sept,Oct,Nov,Dec,\nSHORT :Mon,Tue,Wed,Thu,Fri,Sat,Sun,Jan,Feb,Mar,Apr,May,Jun,Jul,Aug,Sep,Oct,Nov,Dec,\nSHORT en_CA:Mon,Tue,Wed,Thu,Fri,Sat,Sun,Jan,Feb,Mar,Apr,May,Jun,Jul,Aug,Sep,Oct,Nov,Dec,\nSHORT_STANDALONE ja:月,火,水,木,金,土,日,1月,2月,3月,4月,5月,6月,7月,8月,9月,10月,11月,12月,\nSHORT_STANDALONE ja_JP:月,火,水,木,金,土,日,1月,2月,3月,4月,5月,6月,7月,8月,9月,10月,11月,12月,\nSHORT_STANDALONE en_US:Mon,Tue,Wed,Thu,Fri,Sat,Sun,Jan,Feb,Mar,Apr,May,Jun,Jul,Aug,Sep,Oct,Nov,Dec,\nSHORT_STANDALONE en:Mon,Tue,Wed,Thu,Fri,Sat,Sun,Jan,Feb,Mar,Apr,May,Jun,Jul,Aug,Sep,Oct,Nov,Dec,\nSHORT_STANDALONE en_GB:Mon,Tue,Wed,Thu,Fri,Sat,Sun,Jan,Feb,Mar,Apr,May,Jun,Jul,Aug,Sept,Oct,Nov,Dec,\nSHORT_STANDALONE :Mon,Tue,Wed,Thu,Fri,Sat,Sun,Jan,Feb,Mar,Apr,May,Jun,Jul,Aug,Sep,Oct,Nov,Dec,\nSHORT_STANDALONE en_CA:Mon,Tue,Wed,Thu,Fri,Sat,Sun,Jan,Feb,Mar,Apr,May,Jun,Jul,Aug,Sep,Oct,Nov,Dec,\nNARROW ja:月,火,水,木,金,土,日,1,2,3,4,5,6,7,8,9,10,11,12,\nNARROW ja_JP:月,火,水,木,金,土,日,1,2,3,4,5,6,7,8,9,10,11,12,\nNARROW en_US:M,T,W,T,F,S,S,J,F,M,A,M,J,J,A,S,O,N,D,\nNARROW en:M,T,W,T,F,S,S,J,F,M,A,M,J,J,A,S,O,N,D,\nNARROW en_GB:M,T,W,T,F,S,S,J,F,M,A,M,J,J,A,S,O,N,D,\nNARROW :M,T,W,T,F,S,S,1,2,3,4,5,6,7,8,9,10,11,12,\nNARROW en_CA:M,T,W,T,F,S,S,J,F,M,A,M,J,J,A,S,O,N,D,\nNARROW_STANDALONE ja:月,火,水,木,金,土,日,1,2,3,4,5,6,7,8,9,10,11,12,\nNARROW_STANDALONE ja_JP:月,火,水,木,金,土,日,1,2,3,4,5,6,7,8,9,10,11,12,\nNARROW_STANDALONE en_US:M,T,W,T,F,S,S,J,F,M,A,M,J,J,A,S,O,N,D,\nNARROW_STANDALONE en:M,T,W,T,F,S,S,J,F,M,A,M,J,J,A,S,O,N,D,\nNARROW_STANDALONE en_GB:M,T,W,T,F,S,S,J,F,M,A,M,J,J,A,S,O,N,D,\nNARROW_STANDALONE :M,T,W,T,F,S,S,1,2,3,4,5,6,7,8,9,10,11,12,\nNARROW_STANDALONE en_CA:M,T,W,T,F,S,S,J,F,M,A,M,J,J,A,S,O,N,D,\n水曜日Dec\n",
    },
    PositiveCase {
        name: "issue200_narrow_get_class",
        source: r#"
import java.text.NumberFormat;

import java.time.*;

import java.time.format.*;

import java.util.*;

import java.util.concurrent.*;

class Main {

    public static void main(String[] args) {

        Short s = 1;
        Byte b = 2;

        System.out.println(s.getClass() + " " + b.getClass().getSimpleName() + " " + Short.valueOf((short) 1).getClass() + " " + Byte.valueOf((byte) 1).getClass());

        List.of(1, 2).forEach(x -> System.out.println(x.getClass()));

        var v = Integer.valueOf(1);

        System.out.println(v.getClass());

    }

}
"#,
        expected_output: "class java.lang.Short Byte class java.lang.Short class java.lang.Byte\nclass java.lang.Integer\nclass java.lang.Integer\nclass java.lang.Integer\n",
    },
    PositiveCase {
        name: "issue200_text_style",
        source: r#"
import java.text.NumberFormat;

import java.time.*;

import java.time.format.*;

import java.util.*;

import java.util.concurrent.*;

class Main {

    public static void main(String[] args) {

        System.out.println(java.time.format.TextStyle.FULL + " " + TextStyle.valueOf("SHORT") + " " + TextStyle.NARROW.name() + " " + TextStyle.SHORT.ordinal() + " " + Arrays.toString(TextStyle.values()));

        java.time.format.TextStyle q = java.time.format.TextStyle.SHORT_STANDALONE;

        System.out.println((q == TextStyle.SHORT_STANDALONE) + " " + q.equals(TextStyle.FULL) + " " + q.compareTo(TextStyle.FULL) + " " + q.getClass());

        try {
            TextStyle.valueOf("LONG");
        } catch (IllegalArgumentException e) {
            System.out.println(e.getMessage());
        }

        System.out.println(java.time.temporal.ChronoUnit.DAYS + " " + java.nio.charset.StandardCharsets.UTF_8 + " " + java.math.RoundingMode.HALF_UP + " " + java.time.DayOfWeek.MONDAY);

        System.out.println(java.time.temporal.ChronoUnit.HOURS.getClass().getName() + " " + q.getClass().getName());

    }

}
"#,
        expected_output: "FULL SHORT NARROW 2 [FULL, FULL_STANDALONE, SHORT, SHORT_STANDALONE, NARROW, NARROW_STANDALONE]\ntrue false 3 class java.time.format.TextStyle\nNo enum constant java.time.format.TextStyle.LONG\nDays UTF-8 HALF_UP MONDAY\njava.time.temporal.ChronoUnit java.time.format.TextStyle\n",
    },
    PositiveCase {
        name: "issue200_wrapper_get_class",
        source: r#"
import java.text.NumberFormat;

import java.time.*;

import java.time.format.*;

import java.util.*;

import java.util.concurrent.*;

class Main {

    static Double field = 2.0;

    Character own = 'z';

    static Integer boxed(int v) {
        return v;
    }

    public static void main(String[] args) {

        Integer i = 5;
        Long l = 5L;
        Double d = 1.5;
        Float f = 1f;
        Character c = 'c';
        Boolean b = true;

        System.out.println(i.getClass().getSimpleName() + l.getClass().getSimpleName() + d.getClass().getSimpleName() + f.getClass().getSimpleName() + c.getClass().getSimpleName() + b.getClass().getSimpleName());

        System.out.println(Integer.valueOf(1).getClass() + " " + Double.valueOf(1).getClass().getName() + " " + Boolean.valueOf(true).getClass() + " " + Long.valueOf(3).getClass() + " " + Character.valueOf('x').getClass());

        List<Integer> list = List.of(1);
        Map<String, Double> map = Map.of("a", 1.0);
        Integer[] array = {1, 2};

        System.out.println(list.get(0).getClass() + " " + map.get("a").getClass() + " " + array[1].getClass() + " " + ((Integer) 3).getClass());

        for (Long x : List.of(1L)) System.out.println(x.getClass() == Long.class);

        System.out.println(boxed(4).getClass() + " " + field.getClass() + " " + new Main().own.getClass() + " " + i.getClass().equals(Integer.class));

        Integer none = null;

        try {
            none.getClass();
        } catch (NullPointerException e) {
            System.out.println("NPE");
        }

        Object o = i;
        Number n = d;

        System.out.println(o.getClass() + " " + n.getClass().getSimpleName());

    }

}
"#,
        expected_output: "IntegerLongDoubleFloatCharacterBoolean\nclass java.lang.Integer java.lang.Double class java.lang.Boolean class java.lang.Long class java.lang.Character\nclass java.lang.Integer class java.lang.Double class java.lang.Integer class java.lang.Integer\ntrue\nclass java.lang.Integer class java.lang.Double class java.lang.Character true\nNPE\nclass java.lang.Integer Double\n",
    },
    PositiveCase {
        name: "issue199_cme_compute",
        source: r#"
import java.text.NumberFormat;

import java.time.*;

import java.time.format.*;

import java.util.*;

import java.util.concurrent.*;

class Main {

    static void run(String name, Runnable r) {

        try {
            r.run();
            System.out.println(name + " ok");
        } catch (ConcurrentModificationException e) {
            System.out.println(name + " CME " + e.getMessage());
        }

    }

    public static void main(String[] args) {

        for (Map<String, Integer> m : List.of(new HashMap<String, Integer>(), new LinkedHashMap<String, Integer>(), new TreeMap<String, Integer>(), new Hashtable<String, Integer>())) {

            m.put("a", 1);

            run("absent put", () -> m.computeIfAbsent("x", k -> {
                m.put("b", 2);
                return 1;
            }));

            run("absent null", () -> m.computeIfAbsent("y", k -> {
                m.put("c", 2);
                return null;
            }));

            run("absent update", () -> m.computeIfAbsent("z", k -> {
                m.put("a", 5);
                return 1;
            }));

            run("absent present", () -> m.computeIfAbsent("a", k -> {
                m.put("d", 2);
                return 1;
            }));

            run("compute remove", () -> m.compute("a", (k, v) -> {
                m.remove("b");
                return 1;
            }));

            run("compute remove missing", () -> m.compute("a", (k, v) -> {
                m.remove("none");
                return 7;
            }));

            run("compute new", () -> m.compute("n", (k, v) -> {
                m.put("e", 1);
                return 1;
            }));

            run("present", () -> m.computeIfPresent("a", (k, v) -> {
                m.put("f", 1);
                return v;
            }));

            run("present missing", () -> m.computeIfPresent("none", (k, v) -> {
                m.put("g", 1);
                return v;
            }));

            run("merge", () -> m.merge("a", 1, (p, q) -> {
                m.put("h", 1);
                return p + q;
            }));

            run("merge new", () -> m.merge("w", 1, (p, q) -> {
                m.put("i", 1);
                return p + q;
            }));

            run("clear", () -> m.computeIfAbsent("q", k -> {
                m.clear();
                return 1;
            }));

            System.out.println(m);

        }

        Map<String, List<String>> groups = new TreeMap<>();

        for (String s : "one two three four five".split(" ")) groups.computeIfAbsent(s.substring(0, 1), k -> new ArrayList<>()).add(s);

        System.out.println(groups);

    }

}
"#,
        expected_output: "absent put CME null\nabsent null CME null\nabsent update ok\nabsent present ok\ncompute remove CME null\ncompute remove missing ok\ncompute new CME null\npresent CME null\npresent missing ok\nmerge CME null\nmerge new ok\nclear CME null\n{}\nabsent put CME null\nabsent null CME null\nabsent update ok\nabsent present ok\ncompute remove CME null\ncompute remove missing ok\ncompute new CME null\npresent CME null\npresent missing ok\nmerge CME null\nmerge new ok\nclear CME null\n{}\nabsent put CME null\nabsent null CME null\nabsent update ok\nabsent present ok\ncompute remove CME null\ncompute remove missing ok\ncompute new CME null\npresent CME null\npresent missing ok\nmerge CME null\nmerge new ok\nclear CME null\n{}\nabsent put CME null\nabsent null CME null\nabsent update ok\nabsent present ok\ncompute remove CME null\ncompute remove missing ok\ncompute new CME null\npresent CME null\npresent missing ok\nmerge CME null\nmerge new ok\nclear CME null\n{}\n{f=[four, five], o=[one], t=[two, three]}\n",
    },
    PositiveCase {
        name: "issue199_cme_fib",
        source: r#"
import java.text.NumberFormat;

import java.time.*;

import java.time.format.*;

import java.util.*;

import java.util.concurrent.*;

class Main {

    static void run(String name, Runnable r) {

        try {
            r.run();
            System.out.println(name + " ok");
        } catch (ConcurrentModificationException e) {
            System.out.println(name + " CME " + e.getMessage());
        }

    }

    static final Map<Integer, Long> memo = new HashMap<>();

    static final Map<Integer, Long> sorted = new TreeMap<>();

    static final Map<Integer, Long> cache = new HashMap<>();

    static long fib(int n) {
        if (n < 2) return n;
        return memo.computeIfAbsent(n, k -> fib(k - 1) + fib(k - 2));
    }

    static long tree(int n) {
        if (n < 2) return n;
        return sorted.computeIfAbsent(n, k -> tree(k - 1) + tree(k - 2));
    }

    static long safe(int n) {

        if (n < 2) return n;

        Long known = cache.get(n);

        if (known != null) return known;

        long v = safe(n - 1) + safe(n - 2);

        cache.put(n, v);

        return v;

    }

    public static void main(String[] args) {

        run("fib1", () -> System.out.println(fib(1)));

        run("fib2", () -> System.out.println(fib(2)));

        memo.clear();

        run("fib30", () -> System.out.println(fib(30)));

        run("tree", () -> System.out.println(tree(10)));

        System.out.println(safe(50));

    }

}
"#,
        expected_output: "1\nfib1 ok\n1\nfib2 ok\nfib30 CME null\ntree CME null\n12586269025\n",
    },
    PositiveCase {
        name: "issue199_cme_foreach",
        source: r#"
import java.text.NumberFormat;

import java.time.*;

import java.time.format.*;

import java.util.*;

import java.util.concurrent.*;

class Main {

    static void run(String name, Runnable r) {

        try {
            r.run();
            System.out.println(name + " ok");
        } catch (ConcurrentModificationException e) {
            System.out.println(name + " CME " + e.getMessage());
        }

    }

    public static void main(String[] args) {

        Map<String, Integer> h = new HashMap<>(Map.of("a", 1, "b", 2, "c", 3));

        run("hash", () -> h.forEach((k, v) -> {
            System.out.println(k);
            h.remove("b");
        }));

        run("update", () -> h.forEach((k, v) -> h.put(k, v + 1)));

        System.out.println(h);

        Map<String, Integer> t = new TreeMap<>(Map.of("a", 1, "b", 2));

        run("tree", () -> t.forEach((k, v) -> {
            System.out.println(k);
            t.put("c", 3);
        }));

        run("tree last", () -> t.forEach((k, v) -> {
            if (k.equals("c")) t.put("d", 4);
        }));

        run("replaceAll", () -> h.replaceAll((k, v) -> {
            h.put("z", 0);
            return v;
        }));

        run("replaceAll ok", () -> h.replaceAll((k, v) -> v * 2));

        Set<Integer> s = new TreeSet<>(Set.of(1, 2, 3));

        run("set", () -> s.forEach(x -> {
            System.out.println(x);
            s.remove(3);
        }));

        run("set last", () -> s.forEach(x -> {
            if (x == 2) s.add(9);
        }));

        Set<Integer> u = new HashSet<>(Set.of(1, 2));

        run("hash set", () -> u.forEach(x -> u.add(x + 10)));

        System.out.println(h + " " + t + " " + s);

    }

}
"#,
        expected_output: "a\nc\nhash CME null\nupdate ok\n{a=2, c=4}\na\ntree CME null\ntree last CME null\nreplaceAll CME null\nreplaceAll ok ok\n1\nset CME null\nset last ok\nhash set CME null\n{a=4, z=0, c=8} {a=1, b=2, c=3, d=4} [1, 2, 9]\n",
    },
    PositiveCase {
        name: "issue199_concurrent_map",
        source: r#"
import java.text.NumberFormat;

import java.time.*;

import java.time.format.*;

import java.util.*;

import java.util.concurrent.*;

import java.util.function.*;

class Main {

    public static void main(String[] args) {

        Map<String, Integer> m = new ConcurrentHashMap<>(Map.of("a", 1, "b", 2, "c", 3));

        for (String k : m.keySet()) if (!k.equals("b")) m.remove(k);

        System.out.println(m + " " + m.getClass().getSimpleName() + " " + m.getClass().getName());

        m.forEach((k, v) -> m.remove(k));

        System.out.println(m.size());

        ConcurrentHashMap<String, Integer> n = new ConcurrentHashMap<>();

        n.merge("x", 1, Integer::sum);
        n.merge("x", 1, Integer::sum);

        Supplier<Map<String, Integer>> make = ConcurrentHashMap::new;

        Map<String, Integer> made = make.get();
        made.put("k", 1);

        System.out.println(n + " " + made + " " + new ConcurrentHashMap<String, Integer>(32).isEmpty() + " " + n.equals(Map.of("x", 2)));

    }

}
"#,
        expected_output: "{b=2} ConcurrentHashMap java.util.concurrent.ConcurrentHashMap\n0\n{x=2} {k=1} true true\n",
    },
    PositiveCase {
        name: "issue199_deep_lambda",
        source: r#"
import java.text.NumberFormat;

import java.time.*;

import java.time.format.*;

import java.util.*;

import java.util.concurrent.*;

class Main {

    static int sum(int n) {
        return n == 0 ? 0 : Optional.of(n).map(k -> k + sum(k - 1)).get();
    }

    static int count(int n) {
        return n == 0 ? 0 : new HashMap<Integer, Integer>().computeIfAbsent(n, k -> 1 + count(k - 1));
    }

    static String text(int n) {
        StringBuilder b = new StringBuilder("x");
        if (n > 0) List.of(n - 1).forEach(k -> b.append(text(k)));
        return b.toString();
    }

    static int endless(int n) {
        return new TreeMap<Integer, Integer>().computeIfAbsent(n, k -> endless(k + 1));
    }

    static int sort(int n) {
        List<Integer> l = new ArrayList<>(List.of(1, 2));
        l.sort((a, b) -> sort(n + 1));
        return n;
    }

    public String toString() {
        return "" + List.of(1).stream().map(x -> this.toString()).toList();
    }

    public static void main(String[] args) {

        System.out.println(sum(150) + " " + count(150) + " " + text(150).length());

        for (Runnable r : List.<Runnable>of(() -> endless(1), () -> sort(1), () -> System.out.println(new Main()))) {

            try {
                r.run();
                System.out.println("no");
            } catch (StackOverflowError e) {
                System.out.println("SOE");
            }

        }

        System.out.println(sum(100));

    }

}
"#,
        expected_output: "11325 150 151\nSOE\nSOE\nSOE\n5050\n",
    },
    PositiveCase {
        name: "issue199_locale_text",
        source: r#"
import java.text.NumberFormat;

import java.time.*;

import java.time.format.*;

import java.util.*;

import java.util.concurrent.*;

class Main {

    static final Locale US = Locale.US;

    public static void main(String[] args) {

        System.out.println(Locale.JAPAN + " " + Locale.US + " " + Locale.JAPANESE + " " + Locale.ROOT + "|" + Locale.ENGLISH);

        System.out.println(List.of(Locale.CHINA, Locale.KOREA, Locale.FRANCE, Locale.GERMANY, Locale.ITALY, Locale.UK, Locale.CANADA, Locale.CANADA_FRENCH, Locale.TAIWAN, Locale.PRC));

        System.out.println(List.of(Locale.CHINESE, Locale.KOREAN, Locale.FRENCH, Locale.GERMAN, Locale.ITALIAN, Locale.SIMPLIFIED_CHINESE, Locale.TRADITIONAL_CHINESE));

        Locale l = Locale.JAPAN;

        System.out.println(l.getLanguage() + " " + l.getCountry() + " " + l.toLanguageTag() + " " + l.toString().length() + " [" + Locale.ROOT.getLanguage() + Locale.JAPANESE.getCountry() + "]");

        System.out.println(l.equals(Locale.of("ja", "JP")) + " " + Locale.of("EN", "gb") + " " + Locale.of("fr") + " " + Locale.forLanguageTag("fr-FR") + " " + new Locale("en", "US"));

        Object o = l;

        System.out.println((o instanceof Locale) + " " + (o instanceof String) + " " + o + " " + l.getClass().getName());

        Map<Locale, String> names = new HashMap<>();

        names.put(Locale.JAPAN, "日本");
        names.put(Locale.of("ja", "JP"), "にほん");

        System.out.println(names);

        System.out.println(String.format(l, "%,d", 1234567) + " " + "abc".toUpperCase(l) + " " + String.format(US, "%.1f", 2.25) + " " + String.format(Locale.of("en"), "%s", l));

        System.out.printf(l, "%05d%n", 42);

        System.out.println(LocalDate.of(2024, 1, 1).format(DateTimeFormatter.ofPattern("E MMM", l)) + LocalDate.of(2024, 1, 1).format(DateTimeFormatter.ofPattern("EEEE MMMM").withLocale(US)));

    }

}
"#,
        expected_output: "ja_JP en_US ja |en\n[zh_CN, ko_KR, fr_FR, de_DE, it_IT, en_GB, en_CA, fr_CA, zh_TW, zh_CN]\n[zh, ko, fr, de, it, zh_CN, zh_TW]\nja JP ja-JP 5 []\ntrue en_GB fr fr_FR en_US\ntrue false ja_JP java.util.Locale\n{ja_JP=にほん}\n1,234,567 ABC 2.3 ja_JP\n00042\n月 1月Monday January\n",
    },
    PositiveCase {
        name: "issue199_number_format_locale",
        source: r#"
import java.text.NumberFormat;

import java.time.*;

import java.time.format.*;

import java.util.*;

import java.util.concurrent.*;

class Main {

    public static void main(String[] args) {

        for (Locale l : List.of(Locale.JAPAN, Locale.US, Locale.UK)) {

            NumberFormat c = NumberFormat.getCurrencyInstance(l);

            System.out.println(c.format(1234567) + " " + c.format(-1234.5) + " " + c.format(2.5) + " " + c.format(0.125));

        }

        System.out.println(NumberFormat.getInstance(Locale.US).format(1234.5678) + " " + NumberFormat.getPercentInstance(Locale.JAPAN).format(0.125) + " " + NumberFormat.getPercentInstance(Locale.US).format(0.135) + " " + NumberFormat.getIntegerInstance(Locale.US).format(2.5) + " " + NumberFormat.getIntegerInstance(Locale.US).format(-3.5));

    }

}
"#,
        expected_output: "￥1,234,567 -￥1,234 ￥2 ￥0\n$1,234,567.00 -$1,234.50 $2.50 $0.12\n£1,234,567.00 -£1,234.50 £2.50 £0.12\n1,234.568 12% 14% 2 -4\n",
    },
    PositiveCase {
        name: "issue205_foreach_dfs",
        source: r#"
import java.util.*;import java.util.function.*;import java.util.stream.*;
class Main {
static List<List<Integer>> g = new ArrayList<>(); static boolean[] seen; static int cnt = 0;
static void dfs(int v) { seen[v] = true; cnt++; g.get(v).forEach(u -> { if (!seen[u]) dfs(u); }); }
public static void main(String[] a) { int n = 1000; for (int i = 0; i < n; i++) g.add(new ArrayList<>());
 for (int i = 0; i + 1 < n; i++) { g.get(i).add(i + 1); g.get(i+1).add(i); if (i%3==0) g.get(i).add(i/2); } seen = new boolean[n]; dfs(0); IO.println(cnt); }
}
"#,
        expected_output: "1000\n",
    },
    PositiveCase {
        name: "issue205_stream_optional_tostring",
        source: r#"
import java.util.*;import java.util.function.*;import java.util.stream.*;
class Main {
record Node(int v, List<Node> kids) {}
static int total(Node n) { return n.v() + n.kids().stream().mapToInt(Main::total).sum(); }
static int depth(Node n) { return 1 + n.kids().stream().map(k -> depth(k)).max(Comparator.naturalOrder()).orElse(0); }
static List<Integer> flat(Node n) { return Stream.concat(Stream.of(n.v()), n.kids().stream().flatMap(k -> flat(k).stream())).toList(); }
static boolean has(Node n, int x) { return n.v()==x || n.kids().stream().anyMatch(k -> has(k,x)); }
static Map<Integer,Long> cnt(Node n) { Map<Integer,Long> m = new TreeMap<>(); m.merge(n.v()%5,1L,Long::sum); n.kids().stream().map(Main::cnt).forEach(c -> c.forEach((k,v)->m.merge(k,v,Long::sum))); return m; }
static void walk(Node n, StringBuilder sb) { sb.append(n.v()%10); new LinkedHashSet<>(n.kids()).forEach(k -> walk(k, sb)); }
static class N { int v; N next; N(int v, N x){this.v=v;next=x;} public String toString(){ return v%10 + (next==null?"":""+next);} 
 Optional<N> nx(){return Optional.ofNullable(next);} int len(){ return 1+nx().map(N::len).orElse(0);} int len2(){ int[] r={1}; nx().ifPresent(x->r[0]+=x.len2()); return r[0]; } int len3(){ return next==null?1:1+Optional.<Integer>empty().orElseGet(()->next.len3());}
 @Override public boolean equals(Object o){ return o instanceof N x && v==x.v && Objects.equals(next,x.next);} @Override public int hashCode(){ return Objects.hash(v,next);} }
public static void main(String[] a) { Node n = new Node(0, List.of(new Node(7,List.of()))); N l=null,l2=null; for (int i=1;i<900;i++) { n = new Node(i, i%2==0? List.of(n): List.of(new Node(1,List.of()), n, new Node(2,List.of()))); l=new N(i,l); l2=new N(i,l2);} 
 IO.println(total(n)); IO.println(depth(n)); IO.println(flat(n).hashCode()); IO.println(has(n,0)); IO.println(has(n,-1)); IO.println(cnt(n)); var sb=new StringBuilder(); walk(n,sb); IO.println(sb.toString().hashCode()); IO.println(l); System.out.println(l.toString().length()+" "+l.len()+" "+l.len2()+" "+l.len3()+" "+l.equals(l2)+" "+(l.hashCode()==l2.hashCode())+" "+l.hashCode()); }
}
"#,
        expected_output: "405907\n901\n-108826710\ntrue\nfalse\n{0=180, 1=630, 2=631, 3=180, 4=180}\n88202167\n98765432109876543210987654321098765432109876543210987654321098765432109876543210987654321098765432109876543210987654321098765432109876543210987654321098765432109876543210987654321098765432109876543210987654321098765432109876543210987654321098765432109876543210987654321098765432109876543210987654321098765432109876543210987654321098765432109876543210987654321098765432109876543210987654321098765432109876543210987654321098765432109876543210987654321098765432109876543210987654321098765432109876543210987654321098765432109876543210987654321098765432109876543210987654321098765432109876543210987654321098765432109876543210987654321098765432109876543210987654321098765432109876543210987654321098765432109876543210987654321098765432109876543210987654321098765432109876543210987654321098765432109876543210987654321098765432109876543210987654321098765432109876543210987654321098765432109876543210987654321\n899 899 899 899 true true 13404989\n",
    },
    PositiveCase {
        name: "issue205_exceptions",
        source: r#"
import java.util.*;import java.util.function.*;import java.util.stream.*;
class Main {
static IntUnaryOperator f; static int d=0; static Runnable r; static Supplier<Integer> s;
static void rec(int n){ d=n; List.of(1).forEach(x -> rec(n+1)); }
static int rs(int n){ return Stream.of(n).mapToInt(x->rs(x+1)).sum(); }
static int part(int n){ if(n==0) throw new IllegalStateException("bottom"); int[] a={0}; List.of(1,2).forEach(x -> { if(x==1){ try { part(n-1); } catch(IllegalStateException e){ if(n%200==0) throw e; a[0]++; } } else a[0]+=10; }); return a[0]; }
static int fin=0; static void fi(int n){ if(n==0) throw new RuntimeException("x"); List.of(1).forEach(x->{ try{ fi(n-1);} finally{ fin++; } }); }
static void cme(int n){ List<Integer> l=new ArrayList<>(List.of(1,2,3)); if(n==0){ l.forEach(x->l.add(1)); return;} List.of(1).forEach(x->cme(n-1)); }
public static void main(String[] a) { f = n -> f.applyAsInt(n + 1) + 1; try { f.applyAsInt(0); } catch (StackOverflowError e) { IO.println("SO"); }
 r=()->r.run(); try{ r.run(); } catch(StackOverflowError e){ IO.println("SO2 "+e.getMessage()); } s=()->s.get()+1; try{ s.get(); } catch(Throwable e){ IO.println(e); }
 try { rec(0); } catch(StackOverflowError e){ IO.println("SO3 "+(d>1500)); } try { rs(0); } catch(StackOverflowError e){ IO.println("SO4"); }
 for (int n : new int[]{1,150,199,200,201,399,400,650}) { try { IO.println(n+" "+part(n)); } catch(IllegalStateException e){ IO.println(n+" "+e.getMessage()); } }
 try{ fi(700);}catch(RuntimeException e){ IO.println(e.getMessage()+fin);} try{ cme(500);}catch(ConcurrentModificationException e){ IO.println("CME"); }
 try { cmeSet(500);} catch(ConcurrentModificationException e){ IO.println("CME2"); } last(500); last2(300); IO.println("after "+fin); }
static void cmeSet(int n){ if(n==0){ Set<Integer> l=new HashSet<>(List.of(1,2,3)); l.forEach(x->l.add(x+10)); return;} Set.of(1).forEach(x->cmeSet(n-1)); }
static void last(int n){ if(n==0){ IO.println("bottom"); return;} Set<Integer> l=new TreeSet<>(List.of(1)); l.forEach(x->{ last(n-1); if(n<3) l.add(x); }); }
static void last2(int n){ if(n==0) return; Map<String,Integer> m=new HashMap<>(Map.of("a",1)); m.forEach((k,v)->{ last2(n-1); m.put(k,v+1); }); if(m.get("a")!=2) IO.println("bad"); }
}
"#,
        expected_output: "SO\nSO2 null\njava.lang.StackOverflowError\nSO3 true\nSO4\n1 11\n150 10\n199 10\n200 10\n201 10\n399 10\n400 10\n650 10\nx700\nCME\nCME2\nbottom\nafter 700\n",
    },
    PositiveCase {
        name: "issue206_locale",
        source: r#"
import java.text.*;import java.time.*;import java.time.format.*;import java.util.*;
class Main {
  static String fmt(Locale l, String f, Object... a){ try { return String.format(l,f,a); } catch(Exception e){ return e.toString(); } }
  static String tf(Object t, DateTimeFormatter f){ try { return t instanceof LocalDate d ? d.format(f) : t instanceof LocalTime m ? m.format(f) : t instanceof LocalDateTime x ? x.format(f) : ""; } catch(Exception e){ return e.toString(); } }
  static void all(){
    LocalDateTime d=LocalDateTime.of(2025,9,3,15,4,5,123456789), n=LocalDateTime.of(2024,12,29,0,9,0);
    IO.println(Locale.getDefault()+" "+Locale.getDefault().getDisplayLanguage()+"/"+Locale.getDefault().getDisplayCountry()+"/"+Locale.getDefault().getDisplayName()+"/"+Locale.JAPAN.getDisplayName(Locale.ENGLISH));
    for (Locale l : new Locale[]{Locale.US,Locale.CHINA,Locale.TAIWAN,Locale.of("fr"),Locale.of("","JP"),Locale.ROOT}) IO.println(l.getDisplayName()+"|"+l.getDisplayLanguage()+"|"+l.getDisplayCountry()+"|"+l.getDisplayLanguage(Locale.JAPAN));
    for (LocalDateTime x : new LocalDateTime[]{d,n}) { for (String f : "A a B b h p k I l N L C r Y y m d e j F D H M S R T".split(" ")) System.out.print(String.format("%t"+f+"|%<T"+f+"; ",x)); IO.println();
      for (String p : new String[]{"E EEEE EEEEE MMM MMMM MMMMM LLL L a","yyyy-MM-dd HH:mm:ss.SSS","y yy M d h:m:s S SSSSSS","yyyy年M月d日(E) ah時"}) IO.println(tf(x,DateTimeFormatter.ofPattern(p)));
      for (FormatStyle s : FormatStyle.values()) { IO.println(s+" "+tf(x.toLocalDate(),DateTimeFormatter.ofLocalizedDate(s))+" | "+tf(x,DateTimeFormatter.ofLocalizedTime(s))+" | "+tf(x,DateTimeFormatter.ofLocalizedDateTime(s))+" | "+tf(x,DateTimeFormatter.ofLocalizedDateTime(FormatStyle.LONG,FormatStyle.SHORT))); } }
    System.out.printf("%tA %tB %s%n", d, d.toLocalDate(), "z"); System.out.printf("%tY/%<tm/%<td%n", d); System.out.printf("%1$tF [%1$-12tA][%1$12tB] %2$s%n", d, "k"); IO.println("%tA".formatted(DayOfWeek.MONDAY)+"%tb".formatted(Month.MAY));
    IO.println(NumberFormat.getCurrencyInstance().format(1234.5)+NumberFormat.getCurrencyInstance().format(-3)+NumberFormat.getInstance().format(1234.5678)+NumberFormat.getPercentInstance().format(0.25));
    IO.println(DayOfWeek.MONDAY.getDisplayName(TextStyle.FULL,Locale.getDefault())+Month.SEPTEMBER.getDisplayName(TextStyle.SHORT,Locale.getDefault()));
  }
  public static void main(String[] args){
    all();
    LocalDateTime d=LocalDateTime.of(2025,9,3,15,4,5,123456789);
    for (Locale l : new Locale[]{Locale.JAPAN,Locale.US,Locale.UK,Locale.CANADA,Locale.ROOT,Locale.ENGLISH,Locale.of("en","AU")}) { IO.println(l+fmt(l,"%tA %tB %tb %tp %tr %,d %s %%tA",d,d,d,d,d,1234,"x")+" "+tf(d,DateTimeFormatter.ofPattern("E MMM a",l))+" "+NumberFormat.getCurrencyInstance(l).format(1234.5));
      for (FormatStyle s : FormatStyle.values()) IO.println(tf(d.toLocalDate(),DateTimeFormatter.ofLocalizedDate(s).withLocale(l))+"|"+(s.ordinal()>1?tf(d,DateTimeFormatter.ofLocalizedTime(s).withLocale(l))+"|"+tf(d,DateTimeFormatter.ofLocalizedDateTime(s).withLocale(l)):"")); }
    String f="%tA"; Locale us=Locale.US; IO.println(String.format(us,f,d)); System.out.printf(us,"%tB%n",d); System.out.format(us,"%ta%n",d);
    for (Object o : new Object[]{LocalDate.of(2025,12,3),LocalTime.of(1,2,3),5,"x",DayOfWeek.MONDAY,Month.MAY}) for (String g : "%tA %tH %tB %tY %tQ %ts".split(" ")) IO.println(o+" "+g+" "+fmt(Locale.US,g,o));
    for (String g : "%t %tG %tx %t5 %-20tA| %20tB|".split(" ")) IO.println(g+" => "+fmt(Locale.JAPAN,g,d)); IO.println(fmt(Locale.US,"%tA %tY",null,null));
    for (String p : "HH hh a mm ss SSS yyyy-HH".split(" ")) IO.println(tf(LocalDate.of(2025,1,2),DateTimeFormatter.ofPattern(p))); for (String p : "y u MM d E MMM".split(" ")) IO.println(tf(LocalTime.of(1,2),DateTimeFormatter.ofPattern(p)));
    String[][] ps={{"MMM d, y","Dec 3, 2025"},{"y年M月d日(E)","2025年12月3日(水)"},{"y年M月d日EEEE","2025年12月3日水曜日"},{"y年M月d日(E)","2025年12月3日(木)"},{"y MMM d","2025 12月 3"},{"EEEE, MMMM d, y","Wednesday, December 3, 2025"}};
    for (String[] p : ps) for (Locale l : new Locale[]{Locale.JAPAN,Locale.US}) { try { IO.println(LocalDate.parse(p[1],DateTimeFormatter.ofPattern(p[0],l))); } catch(DateTimeParseException e){ IO.println("NG "+p[1]+l); } }
    for (String[] p : new String[][]{{"h:mm a","3:04 PM"},{"ah:mm","午後3:04"},{"h:mm a","3:04 pm"}}) for (Locale l : new Locale[]{Locale.JAPAN,Locale.US,Locale.UK}) { try { IO.println(LocalTime.parse(p[1],DateTimeFormatter.ofPattern(p[0],l))); } catch(DateTimeParseException e){ IO.println("NG "+p[1]+l); } }
    IO.println(LocalDate.of(5,1,2).format(DateTimeFormatter.ofPattern("y yy yyy yyyy u"))+LocalDate.parse("2025/12/23",DateTimeFormatter.ofLocalizedDate(FormatStyle.MEDIUM).withLocale(Locale.JAPAN)));
    IO.println(FormatStyle.valueOf("LONG").compareTo(FormatStyle.SHORT)+FormatStyle.FULL.name());
    DateTimeFormatter e=DateTimeFormatter.ofPattern("E"); Locale.setDefault(Locale.US); IO.println(d.format(e)); all(); Locale.setDefault(Locale.JAPAN); all(); Locale.setDefault(Locale.UK); all();
  }
}
"#,
        expected_output: "ja_JP 日本語/日本/日本語 (日本)/Japanese (Japan)\n英語 (アメリカ合衆国)|英語|アメリカ合衆国|英語\n中国語 (中国)|中国語|中国|中国語\n中国語 (台湾)|中国語|台湾|中国語\nフランス語|フランス語||フランス語\n日本||日本|\n|||\n水曜日|水曜日; 水|水; 9月|9月; 9月|9月; 9月|9月; 午後|午後; 15|15; 03|03; 3|3; 123456789|123456789; 123|123; 20|20; 03:04:05 午後|03:04:05 午後; 2025|2025; 25|25; 09|09; 03|03; 3|3; 246|246; 2025-09-03|2025-09-03; 09/03/25|09/03/25; 15|15; 04|04; 05|05; 15:04|15:04; 15:04:05|15:04:05; \n水 水曜日 水 9月 9月 9 9月 9 午後\n2025-09-03 15:04:05.123\n2025 25 9 3 3:4:5 1 123456\n2025年9月3日(水) 午後3時\nFULL 2025年9月3日水曜日 | java.time.DateTimeException: Unable to extract ZoneId from temporal 2025-09-03T15:04:05.123456789 | java.time.DateTimeException: Unable to extract ZoneId from temporal 2025-09-03T15:04:05.123456789 | 2025年9月3日 15:04\nLONG 2025年9月3日 | java.time.DateTimeException: Unable to extract ZoneId from temporal 2025-09-03T15:04:05.123456789 | java.time.DateTimeException: Unable to extract ZoneId from temporal 2025-09-03T15:04:05.123456789 | 2025年9月3日 15:04\nMEDIUM 2025/09/03 | 15:04:05 | 2025/09/03 15:04:05 | 2025年9月3日 15:04\nSHORT 2025/09/03 | 15:04 | 2025/09/03 15:04 | 2025年9月3日 15:04\n日曜日|日曜日; 日|日; 12月|12月; 12月|12月; 12月|12月; 午前|午前; 0|0; 12|12; 12|12; 000000000|000000000; 000|000; 20|20; 12:09:00 午前|12:09:00 午前; 2024|2024; 24|24; 12|12; 29|29; 29|29; 364|364; 2024-12-29|2024-12-29; 12/29/24|12/29/24; 00|00; 09|09; 00|00; 00:09|00:09; 00:09:00|00:09:00; \n日 日曜日 日 12月 12月 12 12月 12 午前\n2024-12-29 00:09:00.000\n2024 24 12 29 12:9:0 0 000000\n2024年12月29日(日) 午前12時\nFULL 2024年12月29日日曜日 | java.time.DateTimeException: Unable to extract ZoneId from temporal 2024-12-29T00:09 | java.time.DateTimeException: Unable to extract ZoneId from temporal 2024-12-29T00:09 | 2024年12月29日 0:09\nLONG 2024年12月29日 | java.time.DateTimeException: Unable to extract ZoneId from temporal 2024-12-29T00:09 | java.time.DateTimeException: Unable to extract ZoneId from temporal 2024-12-29T00:09 | 2024年12月29日 0:09\nMEDIUM 2024/12/29 | 0:09:00 | 2024/12/29 0:09:00 | 2024年12月29日 0:09\nSHORT 2024/12/29 | 0:09 | 2024/12/29 0:09 | 2024年12月29日 0:09\n水曜日 9月 z\n2025/09/03\n2025-09-03 [水曜日         ][          9月] k\n月曜日5月\n￥1,234-￥31,234.56825%\n月曜日9月\nja_JP水曜日 9月 9月 午後 03:04:05 午後 1,234 x %tA 水 9月 午後 ￥1,234\n2025年9月3日水曜日|\n2025年9月3日|\n2025/09/03|15:04:05|2025/09/03 15:04:05\n2025/09/03|15:04|2025/09/03 15:04\nen_USWednesday September Sep pm 03:04:05 PM 1,234 x %tA Wed Sep PM $1,234.50\nWednesday, September 3, 2025|\nSeptember 3, 2025|\nSep 3, 2025|3:04:05 PM|Sep 3, 2025, 3:04:05 PM\n9/3/25|3:04 PM|9/3/25, 3:04 PM\nen_GBWednesday September Sept pm 03:04:05 PM 1,234 x %tA Wed Sept pm £1,234.50\nWednesday, 3 September 2025|\n3 September 2025|\n3 Sept 2025|15:04:05|3 Sept 2025, 15:04:05\n03/09/2025|15:04|03/09/2025, 15:04\nen_CAWednesday September Sep p.m. 03:04:05 P.M. 1,234 x %tA Wed Sep p.m. $1,234.50\nWednesday, September 3, 2025|\nSeptember 3, 2025|\nSep 3, 2025|3:04:05 p.m.|Sep 3, 2025, 3:04:05 p.m.\n2025-09-03|3:04 p.m.|2025-09-03, 3:04 p.m.\nWed Sep Sep pm 03:04:05 PM 1,234 x %tA Wed Sep PM ¤ 1,234.50\n2025 Sep 3, Wed|\n2025 Sep 3|\n2025 Sep 3|15:04:05|2025 Sep 3 15:04:05\n2025-09-03|15:04|2025-09-03 15:04\nenWednesday September Sep pm 03:04:05 PM 1,234 x %tA Wed Sep PM ¤1,234.50\nWednesday, September 3, 2025|\nSeptember 3, 2025|\nSep 3, 2025|3:04:05 PM|Sep 3, 2025, 3:04:05 PM\n9/3/25|3:04 PM|9/3/25, 3:04 PM\nen_AUWednesday September Sept pm 03:04:05 PM 1,234 x %tA Wed Sept pm $1,234.50\nWednesday, 3 September 2025|\n3 September 2025|\n3 Sept 2025|3:04:05 pm|3 Sept 2025, 3:04:05 pm\n3/9/25|3:04 pm|3/9/25, 3:04 pm\nWednesday\nSeptember\nWed\n2025-12-03 %tA Wednesday\n2025-12-03 %tH java.util.IllegalFormatConversionException: H != java.time.LocalDate\n2025-12-03 %tB December\n2025-12-03 %tY 2025\n2025-12-03 %tQ java.util.IllegalFormatConversionException: Q != java.time.LocalDate\n2025-12-03 %ts java.util.IllegalFormatConversionException: s != java.time.LocalDate\n01:02:03 %tA java.util.IllegalFormatConversionException: A != java.time.LocalTime\n01:02:03 %tH 01\n01:02:03 %tB java.util.IllegalFormatConversionException: B != java.time.LocalTime\n01:02:03 %tY java.util.IllegalFormatConversionException: Y != java.time.LocalTime\n01:02:03 %tQ java.util.IllegalFormatConversionException: Q != java.time.LocalTime\n01:02:03 %ts java.util.IllegalFormatConversionException: s != java.time.LocalTime\n5 %tA java.util.IllegalFormatConversionException: A != java.lang.Integer\n5 %tH java.util.IllegalFormatConversionException: H != java.lang.Integer\n5 %tB java.util.IllegalFormatConversionException: B != java.lang.Integer\n5 %tY java.util.IllegalFormatConversionException: Y != java.lang.Integer\n5 %tQ java.util.IllegalFormatConversionException: Q != java.lang.Integer\n5 %ts java.util.IllegalFormatConversionException: s != java.lang.Integer\nx %tA java.util.IllegalFormatConversionException: A != java.lang.String\nx %tH java.util.IllegalFormatConversionException: H != java.lang.String\nx %tB java.util.IllegalFormatConversionException: B != java.lang.String\nx %tY java.util.IllegalFormatConversionException: Y != java.lang.String\nx %tQ java.util.IllegalFormatConversionException: Q != java.lang.String\nx %ts java.util.IllegalFormatConversionException: s != java.lang.String\nMONDAY %tA Monday\nMONDAY %tH java.util.IllegalFormatConversionException: H != java.time.DayOfWeek\nMONDAY %tB java.util.IllegalFormatConversionException: B != java.time.DayOfWeek\nMONDAY %tY java.util.IllegalFormatConversionException: Y != java.time.DayOfWeek\nMONDAY %tQ java.util.IllegalFormatConversionException: Q != java.time.DayOfWeek\nMONDAY %ts java.util.IllegalFormatConversionException: s != java.time.DayOfWeek\nMAY %tA java.util.IllegalFormatConversionException: A != java.time.Month\nMAY %tH java.util.IllegalFormatConversionException: H != java.time.Month\nMAY %tB May\nMAY %tY java.util.IllegalFormatConversionException: Y != java.time.Month\nMAY %tQ java.util.IllegalFormatConversionException: Q != java.time.Month\nMAY %ts java.util.IllegalFormatConversionException: s != java.time.Month\n%t => java.util.UnknownFormatConversionException: Conversion = 't'\n%tG => java.util.UnknownFormatConversionException: Conversion = 'tG'\n%tx => java.util.UnknownFormatConversionException: Conversion = 'tx'\n%t5 => java.util.UnknownFormatConversionException: Conversion = 't'\n%-20tA| => 水曜日                 |\n%20tB| =>                   9月|\nnull null\njava.time.temporal.UnsupportedTemporalTypeException: Unsupported field: HourOfDay\njava.time.temporal.UnsupportedTemporalTypeException: Unsupported field: ClockHourOfAmPm\njava.time.temporal.UnsupportedTemporalTypeException: Unsupported field: AmPmOfDay\njava.time.temporal.UnsupportedTemporalTypeException: Unsupported field: MinuteOfHour\njava.time.temporal.UnsupportedTemporalTypeException: Unsupported field: SecondOfMinute\njava.time.temporal.UnsupportedTemporalTypeException: Unsupported field: NanoOfSecond\njava.time.temporal.UnsupportedTemporalTypeException: Unsupported field: HourOfDay\njava.time.temporal.UnsupportedTemporalTypeException: Unsupported field: YearOfEra\njava.time.temporal.UnsupportedTemporalTypeException: Unsupported field: Year\njava.time.temporal.UnsupportedTemporalTypeException: Unsupported field: MonthOfYear\njava.time.temporal.UnsupportedTemporalTypeException: Unsupported field: DayOfMonth\njava.time.temporal.UnsupportedTemporalTypeException: Unsupported field: DayOfWeek\njava.time.temporal.UnsupportedTemporalTypeException: Unsupported field: MonthOfYear\nNG Dec 3, 2025ja_JP\n2025-12-03\n2025-12-03\nNG 2025年12月3日(水)en_US\n2025-12-03\nNG 2025年12月3日水曜日en_US\nNG 2025年12月3日(木)ja_JP\nNG 2025年12月3日(木)en_US\n2025-12-03\nNG 2025 12月 3en_US\nNG Wednesday, December 3, 2025ja_JP\n2025-12-03\nNG 3:04 PMja_JP\n15:04\nNG 3:04 PMen_GB\n15:04\nNG 午後3:04en_US\nNG 午後3:04en_GB\nNG 3:04 pmja_JP\nNG 3:04 pmen_US\n15:04\n5 05 005 0005 52025-12-23\n-2FULL\n水\nen_US English/United States/English (United States)/Japanese (Japan)\nEnglish (United States)|English|United States|英語\nChinese (China)|Chinese|China|中国語\nChinese (Taiwan)|Chinese|Taiwan|中国語\nFrench|French||フランス語\nJapan||Japan|\n|||\nWednesday|WEDNESDAY; Wed|WED; September|SEPTEMBER; Sep|SEP; Sep|SEP; pm|PM; 15|15; 03|03; 3|3; 123456789|123456789; 123|123; 20|20; 03:04:05 PM|03:04:05 PM; 2025|2025; 25|25; 09|09; 03|03; 3|3; 246|246; 2025-09-03|2025-09-03; 09/03/25|09/03/25; 15|15; 04|04; 05|05; 15:04|15:04; 15:04:05|15:04:05; \nWed Wednesday W Sep September S Sep 9 PM\n2025-09-03 15:04:05.123\n2025 25 9 3 3:4:5 1 123456\n2025年9月3日(Wed) PM3時\nFULL Wednesday, September 3, 2025 | java.time.DateTimeException: Unable to extract ZoneId from temporal 2025-09-03T15:04:05.123456789 | java.time.DateTimeException: Unable to extract ZoneId from temporal 2025-09-03T15:04:05.123456789 | September 3, 2025, 3:04 PM\nLONG September 3, 2025 | java.time.DateTimeException: Unable to extract ZoneId from temporal 2025-09-03T15:04:05.123456789 | java.time.DateTimeException: Unable to extract ZoneId from temporal 2025-09-03T15:04:05.123456789 | September 3, 2025, 3:04 PM\nMEDIUM Sep 3, 2025 | 3:04:05 PM | Sep 3, 2025, 3:04:05 PM | September 3, 2025, 3:04 PM\nSHORT 9/3/25 | 3:04 PM | 9/3/25, 3:04 PM | September 3, 2025, 3:04 PM\nSunday|SUNDAY; Sun|SUN; December|DECEMBER; Dec|DEC; Dec|DEC; am|AM; 0|0; 12|12; 12|12; 000000000|000000000; 000|000; 20|20; 12:09:00 AM|12:09:00 AM; 2024|2024; 24|24; 12|12; 29|29; 29|29; 364|364; 2024-12-29|2024-12-29; 12/29/24|12/29/24; 00|00; 09|09; 00|00; 00:09|00:09; 00:09:00|00:09:00; \nSun Sunday S Dec December D Dec 12 AM\n2024-12-29 00:09:00.000\n2024 24 12 29 12:9:0 0 000000\n2024年12月29日(Sun) AM12時\nFULL Sunday, December 29, 2024 | java.time.DateTimeException: Unable to extract ZoneId from temporal 2024-12-29T00:09 | java.time.DateTimeException: Unable to extract ZoneId from temporal 2024-12-29T00:09 | December 29, 2024, 12:09 AM\nLONG December 29, 2024 | java.time.DateTimeException: Unable to extract ZoneId from temporal 2024-12-29T00:09 | java.time.DateTimeException: Unable to extract ZoneId from temporal 2024-12-29T00:09 | December 29, 2024, 12:09 AM\nMEDIUM Dec 29, 2024 | 12:09:00 AM | Dec 29, 2024, 12:09:00 AM | December 29, 2024, 12:09 AM\nSHORT 12/29/24 | 12:09 AM | 12/29/24, 12:09 AM | December 29, 2024, 12:09 AM\nWednesday September z\n2025/09/03\n2025-09-03 [Wednesday   ][   September] k\nMondayMay\n$1,234.50-$3.001,234.56825%\nMondaySep\nja_JP 日本語/日本/日本語 (日本)/Japanese (Japan)\n英語 (アメリカ合衆国)|英語|アメリカ合衆国|英語\n中国語 (中国)|中国語|中国|中国語\n中国語 (台湾)|中国語|台湾|中国語\nフランス語|フランス語||フランス語\n日本||日本|\n|||\n水曜日|水曜日; 水|水; 9月|9月; 9月|9月; 9月|9月; 午後|午後; 15|15; 03|03; 3|3; 123456789|123456789; 123|123; 20|20; 03:04:05 午後|03:04:05 午後; 2025|2025; 25|25; 09|09; 03|03; 3|3; 246|246; 2025-09-03|2025-09-03; 09/03/25|09/03/25; 15|15; 04|04; 05|05; 15:04|15:04; 15:04:05|15:04:05; \n水 水曜日 水 9月 9月 9 9月 9 午後\n2025-09-03 15:04:05.123\n2025 25 9 3 3:4:5 1 123456\n2025年9月3日(水) 午後3時\nFULL 2025年9月3日水曜日 | java.time.DateTimeException: Unable to extract ZoneId from temporal 2025-09-03T15:04:05.123456789 | java.time.DateTimeException: Unable to extract ZoneId from temporal 2025-09-03T15:04:05.123456789 | 2025年9月3日 15:04\nLONG 2025年9月3日 | java.time.DateTimeException: Unable to extract ZoneId from temporal 2025-09-03T15:04:05.123456789 | java.time.DateTimeException: Unable to extract ZoneId from temporal 2025-09-03T15:04:05.123456789 | 2025年9月3日 15:04\nMEDIUM 2025/09/03 | 15:04:05 | 2025/09/03 15:04:05 | 2025年9月3日 15:04\nSHORT 2025/09/03 | 15:04 | 2025/09/03 15:04 | 2025年9月3日 15:04\n日曜日|日曜日; 日|日; 12月|12月; 12月|12月; 12月|12月; 午前|午前; 0|0; 12|12; 12|12; 000000000|000000000; 000|000; 20|20; 12:09:00 午前|12:09:00 午前; 2024|2024; 24|24; 12|12; 29|29; 29|29; 364|364; 2024-12-29|2024-12-29; 12/29/24|12/29/24; 00|00; 09|09; 00|00; 00:09|00:09; 00:09:00|00:09:00; \n日 日曜日 日 12月 12月 12 12月 12 午前\n2024-12-29 00:09:00.000\n2024 24 12 29 12:9:0 0 000000\n2024年12月29日(日) 午前12時\nFULL 2024年12月29日日曜日 | java.time.DateTimeException: Unable to extract ZoneId from temporal 2024-12-29T00:09 | java.time.DateTimeException: Unable to extract ZoneId from temporal 2024-12-29T00:09 | 2024年12月29日 0:09\nLONG 2024年12月29日 | java.time.DateTimeException: Unable to extract ZoneId from temporal 2024-12-29T00:09 | java.time.DateTimeException: Unable to extract ZoneId from temporal 2024-12-29T00:09 | 2024年12月29日 0:09\nMEDIUM 2024/12/29 | 0:09:00 | 2024/12/29 0:09:00 | 2024年12月29日 0:09\nSHORT 2024/12/29 | 0:09 | 2024/12/29 0:09 | 2024年12月29日 0:09\n水曜日 9月 z\n2025/09/03\n2025-09-03 [水曜日         ][          9月] k\n月曜日5月\n￥1,234-￥31,234.56825%\n月曜日9月\nen_GB English/United Kingdom/English (United Kingdom)/Japanese (Japan)\nEnglish (United States)|English|United States|英語\nChinese (China)|Chinese|China|中国語\nChinese (Taiwan)|Chinese|Taiwan|中国語\nFrench|French||フランス語\nJapan||Japan|\n|||\nWednesday|WEDNESDAY; Wed|WED; September|SEPTEMBER; Sept|SEPT; Sept|SEPT; pm|PM; 15|15; 03|03; 3|3; 123456789|123456789; 123|123; 20|20; 03:04:05 PM|03:04:05 PM; 2025|2025; 25|25; 09|09; 03|03; 3|3; 246|246; 2025-09-03|2025-09-03; 09/03/25|09/03/25; 15|15; 04|04; 05|05; 15:04|15:04; 15:04:05|15:04:05; \nWed Wednesday W Sept September S Sept 9 pm\n2025-09-03 15:04:05.123\n2025 25 9 3 3:4:5 1 123456\n2025年9月3日(Wed) pm3時\nFULL Wednesday, 3 September 2025 | java.time.DateTimeException: Unable to extract ZoneId from temporal 2025-09-03T15:04:05.123456789 | java.time.DateTimeException: Unable to extract ZoneId from temporal 2025-09-03T15:04:05.123456789 | 3 September 2025, 15:04\nLONG 3 September 2025 | java.time.DateTimeException: Unable to extract ZoneId from temporal 2025-09-03T15:04:05.123456789 | java.time.DateTimeException: Unable to extract ZoneId from temporal 2025-09-03T15:04:05.123456789 | 3 September 2025, 15:04\nMEDIUM 3 Sept 2025 | 15:04:05 | 3 Sept 2025, 15:04:05 | 3 September 2025, 15:04\nSHORT 03/09/2025 | 15:04 | 03/09/2025, 15:04 | 3 September 2025, 15:04\nSunday|SUNDAY; Sun|SUN; December|DECEMBER; Dec|DEC; Dec|DEC; am|AM; 0|0; 12|12; 12|12; 000000000|000000000; 000|000; 20|20; 12:09:00 AM|12:09:00 AM; 2024|2024; 24|24; 12|12; 29|29; 29|29; 364|364; 2024-12-29|2024-12-29; 12/29/24|12/29/24; 00|00; 09|09; 00|00; 00:09|00:09; 00:09:00|00:09:00; \nSun Sunday S Dec December D Dec 12 am\n2024-12-29 00:09:00.000\n2024 24 12 29 12:9:0 0 000000\n2024年12月29日(Sun) am12時\nFULL Sunday, 29 December 2024 | java.time.DateTimeException: Unable to extract ZoneId from temporal 2024-12-29T00:09 | java.time.DateTimeException: Unable to extract ZoneId from temporal 2024-12-29T00:09 | 29 December 2024, 00:09\nLONG 29 December 2024 | java.time.DateTimeException: Unable to extract ZoneId from temporal 2024-12-29T00:09 | java.time.DateTimeException: Unable to extract ZoneId from temporal 2024-12-29T00:09 | 29 December 2024, 00:09\nMEDIUM 29 Dec 2024 | 00:09:00 | 29 Dec 2024, 00:09:00 | 29 December 2024, 00:09\nSHORT 29/12/2024 | 00:09 | 29/12/2024, 00:09 | 29 December 2024, 00:09\nWednesday September z\n2025/09/03\n2025-09-03 [Wednesday   ][   September] k\nMondayMay\n£1,234.50-£3.001,234.56825%\nMondaySept\n",
    },
];

/// 異常系コーパス:
/// すべて JDK 25 でも Demitasse でもコンパイルエラーにならなければならない（False Negative 防止）。
const NEGATIVE_CASES: &[NegativeCase] = &[
    NegativeCase {
        name: "private_access_other_top_level_class",
        source: r#"
class Secret { private int x = 1; }
public class Main {
    public static void main(String[] args) {
        System.out.println(new Secret().x);
    }
}
"#,
    },
    NegativeCase {
        name: "uninitialized_local_simple",
        source: r#"
void main() {
    int x;
    IO.println(x);
}
"#,
    },
    NegativeCase {
        name: "uninitialized_local_if_without_else",
        source: r#"
void main() {
    int x;
    boolean cond = true;
    if (cond) { x = 1; }
    IO.println(x);
}
"#,
    },
    NegativeCase {
        name: "uninitialized_local_while_true_partial_break",
        source: r#"
void main() {
    int x;
    int i = 0;
    while (true) {
        if (i == 0) { break; }
        x = 1;
        break;
    }
    IO.println(x);
}
"#,
    },
    NegativeCase {
        name: "uninitialized_local_non_const_while",
        source: r#"
void main() {
    int x;
    boolean cond = true;
    while (cond) { x = 1; break; }
    IO.println(x);
}
"#,
    },
    NegativeCase {
        name: "catch_parent_before_child",
        source: r#"
void main() {
    try { int x = 1 / 0; }
    catch (Exception e) {}
    catch (ArithmeticException e) {}
}
"#,
    },
    NegativeCase {
        name: "duplicate_switch_case",
        source: r#"
void main() {
    int x = 1;
    switch (x) {
        case 1: break;
        case 1: break;
    }
}
"#,
    },
    NegativeCase {
        name: "non_exhaustive_switch_expr_enum",
        source: r#"
enum Color { RED, GREEN }
void main() {
    Color c = Color.RED;
    int v = switch (c) {
        case RED -> 1;
    };
    IO.println(v);
}
"#,
    },
    NegativeCase {
        name: "unimplemented_abstract_method",
        source: r#"
abstract class Base { abstract void f(); }
class Sub extends Base {}
void main() { IO.println(new Sub()); }
"#,
    },
    NegativeCase {
        name: "lambda_mutates_outer_local",
        source: r#"
void main() {
    int x = 0;
    Runnable r = () -> { x = 1; };
    r.run();
}
"#,
    },
    NegativeCase {
        name: "primitive_type_argument",
        source: r#"
import java.util.*;
void main() {
    List<int> list = new ArrayList<>();
    IO.println(list);
}
"#,
    },
    NegativeCase {
        name: "non_static_field_from_static_main",
        source: r#"
public class Main {
    int count = 0;
    public static void main(String[] args) {
        System.out.println(count);
    }
}
"#,
    },
    NegativeCase {
        name: "issue77_compact_static_method_new_non_static_class",
        source: r#"
class P { int v = 1; }
static P make() { return new P(); }
void main() { IO.println(make().v); }
"#,
    },
    NegativeCase {
        name: "issue81_compact_static_throw_new_non_static_ex",
        source: r#"
class MyEx extends RuntimeException { MyEx(String m) { super(m); } }
static void f() { throw new MyEx("x"); }
void main() { f(); }
"#,
    },
    NegativeCase {
        name: "issue81_compact_static_field_new_non_static_class",
        source: r#"
class P { int v = 1; }
static P p = new P();
void main() { IO.println(p.v); }
"#,
    },
    NegativeCase {
        name: "issue98_boolean_plus_assign",
        source: r#"
void main() { boolean b = true; b += 1; }
"#,
    },
    NegativeCase {
        name: "issue98_increment_non_variable",
        source: r#"
void main() { final int[] a = { 1 }; ++(a[0] + 1); }
"#,
    },
    NegativeCase {
        name: "issue98_int_or_assign_double",
        source: r#"
void main() { int x = 1; x |= 1.5; }
"#,
    },
    NegativeCase {
        name: "issue98_string_array_increment",
        source: r#"
void main() { String[] a = { "x" }; a[0]++; }
"#,
    },
    NegativeCase {
        name: "issue98_string_minus_assign",
        source: r#"
void main() { String s = "a"; s -= "b"; }
"#,
    },
    NegativeCase {
        name: "issue94_catch_order_custom_parent",
        source: r#"
class My extends RuntimeException { } class Sub extends My { } void main() { try { throw new Sub(); } catch (My e) { } catch (Sub e) { } }
"#,
    },
    NegativeCase {
        name: "issue94_catch_unknown_type",
        source: r#"
void main() { try { IO.println(1); } catch (NoSuchThing e) { } }
"#,
    },
    NegativeCase {
        name: "issue94_override_typo",
        source: r#"
class E extends RuntimeException { @Override public String getMesage() { return "x"; } } void main() { }
"#,
    },
    NegativeCase {
        name: "issue94_super_message_not_string",
        source: r#"
class E extends RuntimeException { E(int n) { super(n); } } void main() { throw new E(1); }
"#,
    },
    NegativeCase {
        name: "issue94_throw_non_throwable",
        source: r#"
class NotEx { } void main() { throw new NotEx(); }
"#,
    },
    NegativeCase {
        name: "issue94_unhandled_custom_checked",
        source: r#"
class E extends Exception { } void f() { throw new E(); } void main() { try { f(); } catch (RuntimeException e) { } }
"#,
    },
    NegativeCase {
        name: "issue94_unknown_method_on_caught_exception",
        source: r#"
class E extends Exception { E(String m) { super(m); } } void main() { try { throw new E("a"); } catch (E e) { IO.println(e.getCode()); } }
"#,
    },
    NegativeCase {
        name: "issue96_double_sum_to_int",
        source: r#"
void main() { int n = Stream.of(1, 2).mapToDouble(x -> x).sum(); IO.println(n); }
"#,
    },
    NegativeCase {
        name: "issue96_max_long_to_int",
        source: r#"
void main() { long big = 5L; int n = Math.max(big, 1); IO.println(n); }
"#,
    },
    NegativeCase {
        name: "issue96_round_long_to_int",
        source: r#"
void main() { int n = Math.round(2.5); IO.println(n); }
"#,
    },
    NegativeCase {
        name: "issue97_anon_assign_inside",
        source: r#"
import java.util.*;import java.util.function.*;import java.util.stream.*;
interface G { int g();
} void main() { int k = 1;
G g = new G() { public int g() { k = 3;
return k;
} };
IO.println(g.g());
}
"#,
    },
    NegativeCase {
        name: "issue97_anon_ctor_wrong_arg",
        source: r#"
import java.util.*;import java.util.function.*;import java.util.stream.*;
abstract class H { H(String s) {} abstract int g();
} void main() { H h = new H(1) { int g() { return 1;
} };
IO.println(h.g());
}
"#,
    },
    NegativeCase {
        name: "issue97_anon_increment_inside",
        source: r#"
import java.util.*;import java.util.function.*;import java.util.stream.*;
interface G { int g();
} void main() { int k = 1;
G g = new G() { public int g() { return ++k;
} };
IO.println(g.g());
}
"#,
    },
    NegativeCase {
        name: "issue97_anon_reassigned_after",
        source: r#"
import java.util.*;import java.util.function.*;import java.util.stream.*;
interface G { int g();
} void main() { int k = 1;
G g = new G() { public int g() { return k;
} };
k = 2;
IO.println(g.g());
}
"#,
    },
    NegativeCase {
        name: "issue97_anon_reassigned_before",
        source: r#"
import java.util.*;import java.util.function.*;import java.util.stream.*;
interface G { int g();
} void main() { int k = 1;
k++;
G g = new G() { public int g() { return k;
} };
IO.println(g.g());
}
"#,
    },
    NegativeCase {
        name: "issue97_comparator_not_implemented",
        source: r#"
import java.util.*;import java.util.function.*;import java.util.stream.*;
class C implements Comparator<String> { public int cmp(String a, String b) { return 0;
} } void main() { IO.println(new C().cmp("a", "b"));
}
"#,
    },
    NegativeCase {
        name: "issue97_comparator_wrong_type",
        source: r#"
import java.util.*;import java.util.function.*;import java.util.stream.*;
class C implements Comparator<String> { public int compare(String a, String b) { return 0;
} } void main() { List<Integer> l = new ArrayList<>(List.of(1));
l.sort(new C());
IO.println(l);
}
"#,
    },
    NegativeCase {
        name: "issue97_lambda_arg_wrong_count",
        source: r#"
import java.util.*;import java.util.function.*;import java.util.stream.*;
static int apply(Function<Integer, Integer> f) { return f.apply(1);
} void main() { IO.println(apply((a, b) -> a + b));
}
"#,
    },
    NegativeCase {
        name: "issue97_lambda_arg_wrong_return",
        source: r#"
import java.util.*;import java.util.function.*;import java.util.stream.*;
static int apply(Function<Integer, Integer> f) { return f.apply(1);
} void main() { IO.println(apply(x -> "a" + x));
}
"#,
    },
    NegativeCase {
        name: "issue97_missing_import",
        source: r#"
class Main {
    public static void main(String[] args) {
        IntPredicate p = x -> x > 1;
        System.out.println(p.test(1));
    }
}
"#,
    },
    NegativeCase {
        name: "issue97_not_implementing_runnable",
        source: r#"
import java.util.*;import java.util.function.*;import java.util.stream.*;
class R { public void run() {} } void main() { Runnable r = new R();
r.run();
}
"#,
    },
    NegativeCase {
        name: "issue97_unknown_this_method",
        source: r#"
import java.util.*;import java.util.function.*;import java.util.stream.*;
class A { void m() {} void go() { Runnable r = this::zz;
r.run();
} } void main() { new A().go();
}
"#,
    },
    NegativeCase {
        name: "issue91_after_break",
        source: r#"
void main() {
    for (int i = 0; i < 3; i++) {
        break;
        IO.println(i);
    }
}
"#,
    },
    NegativeCase {
        name: "issue91_after_infinite_loop",
        source: r#"
void main() {
    while (true) {
        IO.println(1);
    }
    IO.println(2);
}
"#,
    },
    NegativeCase {
        name: "issue91_array_cast_to_string",
        source: r#"
void main() {
    Object[] o = {"a"};
    String s = (String[]) o;
    IO.println(s);
}
"#,
    },
    NegativeCase {
        name: "issue91_blank_static_unassigned",
        source: r#"
class M {
    static final int N;
    static {
        IO.println("x");
    }
}
void main() {
    IO.println(M.N);
}
"#,
    },
    NegativeCase {
        name: "issue91_char_from_variable",
        source: r#"
void main() {
    int n = 1;
    char c = n + 1;
    IO.println(c);
}
"#,
    },
    NegativeCase {
        name: "issue91_char_overflow",
        source: r#"
void main() {
    char c = 'a' + 70000;
    IO.println(c);
}
"#,
    },
    NegativeCase {
        name: "issue91_do_while_break",
        source: r#"
static int f() {
    int i = 0;
    do {
        i++;
        if (i > 3) break;
    } while (true);
}
void main() {
    IO.println(f());
}
"#,
    },
    NegativeCase {
        name: "issue91_empty_last_case",
        source: r#"
static int f(int m) {
    switch (m) {
        case 1: return 1;
        case 2: }
}
void main() {
    IO.println(f(1));
}
"#,
    },
    NegativeCase {
        name: "issue91_enum_blank_static",
        source: r#"
enum E {
    A;
    static final int X;
    static {
    }
}
void main() {
    IO.println(E.X);
}
"#,
    },
    NegativeCase {
        name: "issue91_int_literal_after_minus",
        source: r#"
void main() {
    int m = 5 - 2147483648;
    IO.println(m);
}
"#,
    },
    NegativeCase {
        name: "issue91_int_literal_overflow",
        source: r#"
void main() {
    int m = 2147483648;
    IO.println(m);
}
"#,
    },
    NegativeCase {
        name: "issue91_labeled_break_no_return",
        source: r#"
static int f() {
    lp: while (true) {
        while (true) {
            break lp;
        }
    }
}
void main() {
    IO.println(f());
}
"#,
    },
    NegativeCase {
        name: "issue91_nested_instance_method",
        source: r#"
class O {
    static class N {
        int f() {
            return 1;
        }
    }
}
void main() {
    IO.println(O.N.f());
}
"#,
    },
    NegativeCase {
        name: "issue91_nested_pattern_not_exhaustive",
        source: r#"
sealed interface T permits Num, Neg {}

record Num(int v) implements T {}

record Neg(T t) implements T {}

static int ev(T t) {

    return switch (t) {

        case Num(int v) -> v;

        case Neg(Num(int n)) -> -n;

    };

}

void main() {
    IO.println(ev(new Num(1)));
}
"#,
    },
    NegativeCase {
        name: "issue91_old_switch_expr_not_exhaustive",
        source: r#"
void main() {
    String s = switch (2) {
        case 1: yield "a";
    };
    IO.println(s);
}
"#,
    },
    NegativeCase {
        name: "issue91_old_switch_expr_type",
        source: r#"
void main() {
    int s = switch (2) {
        case 1: yield "a";
        default: yield 3;
    };
    IO.println(s);
}
"#,
    },
    NegativeCase {
        name: "issue91_override_final",
        source: r#"
class A {
    final int g() {
        return 1;
    }
}
class B extends A {
    int g() {
        return 2;
    }
}
void main() {
    IO.println(new B().g());
}
"#,
    },
    NegativeCase {
        name: "issue91_partial_record_pattern",
        source: r#"
record Box(Object o) {}

static int ev(Box b) {

    switch (b) {

        case Box(String s): return 1;

    }

}

void main() {
    IO.println(ev(new Box("a")));
}
"#,
    },
    NegativeCase {
        name: "issue91_pattern_after_plain_if",
        source: r#"
class P {
    int x;
}
void main() {
    Object o = "a";
    if (!(o instanceof P p)) {
        IO.println("n");
    }
    IO.println(p.x);
}
"#,
    },
    NegativeCase {
        name: "issue91_pattern_in_negated_then",
        source: r#"
class P {
    int x;
}
void main() {
    Object o = "a";
    if (!(o instanceof P p)) {
        IO.println(p.x);
        return;
    }
    IO.println(1);
}
"#,
    },
    NegativeCase {
        name: "issue91_sealed_missing_record",
        source: r#"
sealed interface S {}
record A(int n) implements S {}
record B(int n) implements S {}
static int f(S s) {
    return switch (s) {
        case A(int n) -> n;
    };
}
void main() {
    IO.println(f(new A(1)));
}
"#,
    },
    NegativeCase {
        name: "issue91_static_final_in_method",
        source: r#"
class M {
    static final int N;
    static {
        N = 3;
    }
    static void s() {
        N = 4;
    }
}
void main() {
    M.s();
}
"#,
    },
    NegativeCase {
        name: "issue91_static_final_reassigned",
        source: r#"
class M {
    static final int N = 1;
    static {
        N = 3;
    }
}
void main() {
    IO.println(M.N);
}
"#,
    },
    NegativeCase {
        name: "issue91_static_import_unknown",
        source: r#"
import static java.lang.Math.*;
void main() {
    IO.println(maxx(1, 2));
}
"#,
    },
    NegativeCase {
        name: "issue91_switch_without_default",
        source: r#"
static int f(int m) {
    switch (m) {
        case 1: return 1;
    }
}
void main() {
    IO.println(f(1));
}
"#,
    },
    NegativeCase {
        name: "issue91_ternary_unrelated",
        source: r#"
interface A {}
class D implements A {}
class K {}
void main() {
    A a = 1 > 0 ? new D() : new K();
    IO.println(a);
}
"#,
    },
    NegativeCase {
        name: "issue91_this_in_static",
        source: r#"
static String g(int x) {
    return "a";
}
static void s() {
    this.t();
}
void t() {}
void main() {
    s();
}
"#,
    },
    NegativeCase {
        name: "issue92_bounded_member",
        source: r#"
interface E {
    int id();
}
record U(int id) implements E {}
class R<T extends E> {
    T t;
}
void main() {
    R<U> r = new R<>();
    r.t = new U(1);
    IO.println(r.t.name());
}
"#,
    },
    NegativeCase {
        name: "issue92_compare_to_string",
        source: r#"
void main() {
    Integer a = 1;
    IO.println(a.compareTo("x"));
}
"#,
    },
    NegativeCase {
        name: "issue92_field_type_param",
        source: r#"
class Box<T> {
    T v;
    void set(T t) {
        v = t;
    }
}
void main() {
    Box<Integer> b = new Box<>();
    b.set("x");
    IO.println(b.v);
}
"#,
    },
    NegativeCase {
        name: "issue92_grouping_values",
        source: r#"
import java.util.*;
import java.util.stream.*;
void main() {
    Map<Integer, List<Integer>> g = Stream.of("a").collect(Collectors.groupingBy(String::length));
    IO.println(g);
}
"#,
    },
    NegativeCase {
        name: "issue92_int_eq_null",
        source: r#"
static int f(int x) {
    return x;
}
void main() {
    IO.println(f(1) == null);
}
"#,
    },
    NegativeCase {
        name: "issue92_map_of_lists",
        source: r#"
import java.util.*;
void main() {
    Map<String, List<Integer>> m = new HashMap<>();
    m.put("a", List.of("x"));
    IO.println(m);
}
"#,
    },
    NegativeCase {
        name: "issue92_mixed_list_loop",
        source: r#"
import java.util.*;
interface S {
}
record A() implements S {}
void main() {
    for (A a : List.of(new A(), "x")) IO.println(a);
}
"#,
    },
    NegativeCase {
        name: "issue92_nested_list_add",
        source: r#"
import java.util.*;
void main() {
    List<List<Integer>> l = new ArrayList<>();
    l.add(new ArrayList<>());
    l.get(0).add("s");
    IO.println(l);
}
"#,
    },
    NegativeCase {
        name: "issue92_node_next",
        source: r#"
class N<T> {
    T v;
    N<T> next;
    N(T v) {
        this.v = v;
    }
}
void main() {
    N<String> n = new N<>("a");
    n.next = new N<>("b");
    int k = n.next.v;
    IO.println(k);
}
"#,
    },
    NegativeCase {
        name: "issue92_null_for_int",
        source: r#"
static int f(int x) {
    return null;
}
void main() {
    IO.println(f(1));
}
"#,
    },
    NegativeCase {
        name: "issue92_optional_int",
        source: r#"
import java.util.*;
void main() {
    OptionalInt o = Optional.of("x");
    IO.println(o);
}
"#,
    },
    NegativeCase {
        name: "issue92_priority_queue_init",
        source: r#"
import java.util.*;
void main() {
    PriorityQueue<Integer> q = new LinkedList<>();
    IO.println(q);
}
"#,
    },
    NegativeCase {
        name: "issue92_queue_of_arrays",
        source: r#"
import java.util.*;
void main() {
    Queue<int[]> q = new ArrayDeque<>();
    q.add(new int[]{1});
    String s = q.poll();
    IO.println(s);
}
"#,
    },
    NegativeCase {
        name: "issue92_record_component",
        source: r#"
record P<A, B>(A a, B b) {}
void main() {
    P<Integer, String> p = new P<>(1, "x");
    int n = p.b();
    IO.println(n);
}
"#,
    },
    NegativeCase {
        name: "issue93_abstract_method_in_class",
        source: r#"
class A {
    abstract void f();
}
void main() {
}
"#,
    },
    NegativeCase {
        name: "issue93_after_break",
        source: r#"
void main() {
    while (true) {
        break;
        IO.println("x");
    }
}
"#,
    },
    NegativeCase {
        name: "issue93_arraylist_from_list_of",
        source: r#"
import java.util.*;
void main() {
    ArrayList<Integer> l = List.of(1, 2);
    IO.println(l);
}
"#,
    },
    NegativeCase {
        name: "issue93_assigned_only_in_try",
        source: r#"
void main() {
    int n;
    try {
        n = Integer.parseInt("abc");
    } catch (NumberFormatException e) {
        IO.println("bad");
    }
    IO.println(n);
}
"#,
    },
    NegativeCase {
        name: "issue93_count_to_int",
        source: r#"
import java.util.*;
void main() {
    int c = List.of(1, 2).stream().count();
    IO.println(c);
}
"#,
    },
    NegativeCase {
        name: "issue93_double_from_int",
        source: r#"
void main() {
    Double d = 1;
    IO.println(d);
}
"#,
    },
    NegativeCase {
        name: "issue93_duplicate_field",
        source: r#"
class A {
    int x;
    int x;
}
void main() {
    new A();
}
"#,
    },
    NegativeCase {
        name: "issue93_eq_statement",
        source: r#"
void main() {
    int x = 1;
    x == 2;
    IO.println(x);
}
"#,
    },
    NegativeCase {
        name: "issue93_extends_interface",
        source: r#"
interface I {}
class B extends I {}
void main() {
}
"#,
    },
    NegativeCase {
        name: "issue93_final_assigned_twice_in_try",
        source: r#"
void main() {
    final int n;
    try {
        n = Integer.parseInt("1");
    } catch (NumberFormatException e) {
        n = 0;
    }
    IO.println(n);
}
"#,
    },
    NegativeCase {
        name: "issue93_final_field_in_method",
        source: r#"
class C {
    final int n;
    C() {
        n = 1;
    }
    void set(int v) {
        this.n = v;
    }
}
void main() {
    new C().set(2);
}
"#,
    },
    NegativeCase {
        name: "issue93_final_field_update",
        source: r#"
class C {
    private final int n = 0;
    void inc() {
        n++;
    }
}
void main() {
    new C().inc();
}
"#,
    },
    NegativeCase {
        name: "issue93_final_param",
        source: r#"
static void f(final int x) {
    x = 3;
}
void main() {
    f(1);
}
"#,
    },
    NegativeCase {
        name: "issue93_implements_class",
        source: r#"
class K {}
class B implements K {}
void main() {
}
"#,
    },
    NegativeCase {
        name: "issue93_inherited_private_field",
        source: r#"
class Animal {
    private String name = "a";
}
class Dog extends Animal {
    String bark() {
        return name;
    }
}
void main() {
    IO.println(new Dog().bark());
}
"#,
    },
    NegativeCase {
        name: "issue93_instance_method_by_class",
        source: r#"
class A {
    void f() {}
}
void main() {
    A.f();
}
"#,
    },
    NegativeCase {
        name: "issue93_interface_body",
        source: r#"
interface I {
    void f() {
        IO.println("f");
    }
}
void main() {
}
"#,
    },
    NegativeCase {
        name: "issue93_invariant_list",
        source: r#"
import java.util.*;
class Animal {}
class Dog extends Animal {}
static void f(List<Animal> l) {
    IO.println(l.size());
}
void main() {
    List<Dog> d = new ArrayList<>();
    f(d);
}
"#,
    },
    NegativeCase {
        name: "issue93_lambda_arity",
        source: r#"
import java.util.function.*;
void main() {
    Function<Integer, Integer> f = (x, y) -> x;
    IO.println(f.apply(1));
}
"#,
    },
    NegativeCase {
        name: "issue93_lambda_no_return",
        source: r#"
import java.util.function.*;
void main() {
    Function<Integer, Integer> f = x -> {
        int y = x + 1;
    };
    IO.println(f.apply(1));
}
"#,
    },
    NegativeCase {
        name: "issue93_method_on_int",
        source: r#"
void main() {
    int a = 5;
    IO.println(a.toString());
}
"#,
    },
    NegativeCase {
        name: "issue93_missing_compare_to",
        source: r#"
class A implements Comparable<A> {
}
void main() {
    new A();
}
"#,
    },
    NegativeCase {
        name: "issue93_missing_enum_constant",
        source: r#"
enum E {
    A }
void main() {
    E e = E.C;
    IO.println(e);
}
"#,
    },
    NegativeCase {
        name: "issue93_override_equals",
        source: r#"
class A {
    @Override public boolean equals(A o) {
        return true;
    }
}
void main() {
}
"#,
    },
    NegativeCase {
        name: "issue93_private_constructor",
        source: r#"
class S {
    private S() {}
    static S get() {
        return new S();
    }
}
class Main {
    public static void main(String[] a) {
        new S();
    }
}
"#,
    },
    NegativeCase {
        name: "issue93_queue_offer",
        source: r#"
import java.util.*;
void main() {
    Queue<Integer> q = new LinkedList<>();
    q.offer("a");
    IO.println(q);
}
"#,
    },
    NegativeCase {
        name: "issue93_record_field_assign",
        source: r#"
record P(int x) {
    void s() {
        this.x = 2;
    }
}
void main() {
    new P(1).s();
}
"#,
    },
    NegativeCase {
        name: "issue93_record_instance_field",
        source: r#"
record P(int x) {
    int y;
}
void main() {
    new P(1);
}
"#,
    },
    NegativeCase {
        name: "issue93_sealed_switch_stmt",
        source: r#"
sealed interface S {}
record C() implements S {}
record R() implements S {}
void main() {
    S s = new R();
    switch (s) {
        case C c -> IO.println("c");
    }
}
"#,
    },
    NegativeCase {
        name: "issue93_sort_not_comparable",
        source: r#"
import java.util.*;
class A {
}
void main() {
    List<A> l = new ArrayList<>();
    l.add(new A());
    Collections.sort(l);
}
"#,
    },
    NegativeCase {
        name: "issue93_throw_string",
        source: r#"
void main() {
    throw "err";
}
"#,
    },
    NegativeCase {
        name: "issue93_two_defaults",
        source: r#"
interface A {
    default void f() {
    }
}
interface B {
    default void f() {
    }
}
class C implements A, B {}
void main() {
    new C().f();
}
"#,
    },
    NegativeCase {
        name: "issue93_unrelated_cast",
        source: r#"
class A {}
class B {}
void main() {
    A a = new A();
    B b = (B) a;
    IO.println(b);
}
"#,
    },
    NegativeCase {
        name: "issue93_unrelated_instanceof",
        source: r#"
void main() {
    String s = "a";
    IO.println(s instanceof Integer);
}
"#,
    },
    NegativeCase {
        name: "issue93_value_statement",
        source: r#"
void main() {
    int x = 1;
    x + 1;
    IO.println(x);
}
"#,
    },
    NegativeCase {
        name: "issue95_days_not_covered",
        source: r#"
import java.time.*;
static int f(DayOfWeek d) {
    return switch (d) {
        case MONDAY -> 1;
        case SUNDAY -> 2;
    };
}
void main() {
    IO.println(f(DayOfWeek.MONDAY));
}
"#,
    },
    NegativeCase {
        name: "issue95_duplicate_day_label",
        source: r#"
import java.time.*;
static int f(DayOfWeek d) {
    return switch (d) {
        case MONDAY -> 1;
        case MONDAY -> 2;
        default -> 3;
    };
}
void main() {
    IO.println(f(DayOfWeek.MONDAY));
}
"#,
    },
    NegativeCase {
        name: "issue95_int_stream_of_strings",
        source: r#"
import java.util.stream.*;
void main() {
    IO.println(IntStream.of(new String[]{"a"}).sum());
}
"#,
    },
    NegativeCase {
        name: "issue95_io_format",
        source: r#"
void main() {
    IO.format("%d", 1);
}
"#,
    },
    NegativeCase {
        name: "issue95_millis_to_int",
        source: r#"
void main() {
    int t = System.currentTimeMillis();
    IO.println(t);
}
"#,
    },
    NegativeCase {
        name: "issue95_plus_int_to_date",
        source: r#"
import java.time.*;
void main() {
    IO.println(LocalDate.of(2025, 1, 1).plus(3));
}
"#,
    },
    NegativeCase {
        name: "issue95_set_all_wrong_type",
        source: r#"
import java.util.*;
void main() {
    int[] a = new int[2];
    Arrays.setAll(a, i -> "x");
    IO.println(a[0]);
}
"#,
    },
    NegativeCase {
        name: "issue95_to_int_exact_string",
        source: r#"
void main() {
    int x = Math.toIntExact("a");
    IO.println(x);
}
"#,
    },
    NegativeCase {
        name: "issue95_unknown_day_label",
        source: r#"
import java.time.*;
void main() {
    switch (LocalDate.of(2025, 1, 1).getDayOfWeek()) {
        case HOLIDAY: IO.println("h");
        break;
        default: IO.println("d");
    }
}
"#,
    },
    NegativeCase {
        name: "issue84_next_long_to_int",
        source: r#"
import java.util.*;

void main() {
    int x = new Random(1).nextLong();
    IO.println(x);
}
"#,
    },
    NegativeCase {
        name: "issue84_random_long_bound",
        source: r#"
import java.util.*;

void main() {
    IO.println(new Random(1).nextInt(3L));
}
"#,
    },
    NegativeCase {
        name: "issue84_random_string_bound",
        source: r#"
import java.util.*;

void main() {
    IO.println(new Random(1).nextInt("a"));
}
"#,
    },
    NegativeCase {
        name: "issue84_random_too_many_args",
        source: r#"
import java.util.*;

void main() {
    IO.println(new Random(1).nextInt(1, 2, 3));
}
"#,
    },
    NegativeCase {
        name: "issue86_average_to_int",
        source: r#"
import java.util.stream.*;

void main() {
    int o = IntStream.of(1).average();
    IO.println(o);
}
"#,
    },
    NegativeCase {
        name: "issue86_class_to_string",
        source: r#"
void main() {
    String s = "a".getClass();
    IO.println(s);
}
"#,
    },
    NegativeCase {
        name: "issue86_optional_int_to_optional",
        source: r#"
import java.util.stream.*;

import java.util.*;

void main() {
    Optional<Integer> o = IntStream.of(1).max();
    IO.println(o);
}
"#,
    },
    NegativeCase {
        name: "issue87_anonymous_run",
        source: r#"
void main() {
    Runnable r = new Runnable() {
        void run() {
        }
    };
    r.run();
}
"#,
    },
    NegativeCase {
        name: "issue87_byte_argument",
        source: r#"
static void f(byte x) {
    IO.println(x);
}
void main() {
    f(1);
}
"#,
    },
    NegativeCase {
        name: "issue87_byte_array_literal",
        source: r#"
void main() {
    byte[] a = {1, 200};
    IO.println(a[1]);
}
"#,
    },
    NegativeCase {
        name: "issue87_byte_array_store",
        source: r#"
void main() {
    int x = 1;
    byte[] a = new byte[2];
    a[0] = x;
    IO.println(a[0]);
}
"#,
    },
    NegativeCase {
        name: "issue87_byte_field",
        source: r#"
class A {
    byte b;
}
void main() {
    A a = new A();
    a.b = 300;
}
"#,
    },
    NegativeCase {
        name: "issue87_byte_out_of_range",
        source: r#"
void main() {
    byte b = 200;
    IO.println(b);
}
"#,
    },
    NegativeCase {
        name: "issue87_byte_plus_one",
        source: r#"
void main() {
    byte b = 1;
    b = b + 1;
    IO.println(b);
}
"#,
    },
    NegativeCase {
        name: "issue87_char_to_short",
        source: r#"
void main() {
    char c = 'a';
    short s = c;
    IO.println(s);
}
"#,
    },
    NegativeCase {
        name: "issue87_default_ctor_without_super",
        source: r#"
class A {
    A(int x) {}
}
class B extends A {
}
void main() {
}
"#,
    },
    NegativeCase {
        name: "issue87_explicit_ctor_without_super",
        source: r#"
class A {
    A(int x) {}
}
class B extends A {
    B() {
    }
}
void main() {
    new B();
}
"#,
    },
    NegativeCase {
        name: "issue87_extra_throws",
        source: r#"
class A {
    void f() {}
}
class B extends A {
    void f() throws Exception {}
}
void main() {
}
"#,
    },
    NegativeCase {
        name: "issue87_final_field_default_ctor",
        source: r#"
class P {
    final int x;
}
void main() {
    new P();
}
"#,
    },
    NegativeCase {
        name: "issue87_final_field_early_return",
        source: r#"
class P {
    final int x;
    P(int k) {
        if (k > 0) return;
        x = 1;
    }
}
void main() {
    new P(1);
}
"#,
    },
    NegativeCase {
        name: "issue87_final_field_maybe_unassigned",
        source: r#"
class P {
    final int x;
    P(boolean b) {
        if (b) x = 1;
    }
}
void main() {
    new P(true);
}
"#,
    },
    NegativeCase {
        name: "issue87_final_field_twice",
        source: r#"
class P {
    final int x;
    P() {
        x = 1;
        x = 2;
    }
}
void main() {
    new P();
}
"#,
    },
    NegativeCase {
        name: "issue87_final_field_unassigned",
        source: r#"
class P {
    final int x;
    P() {
    }
}
void main() {
    new P();
}
"#,
    },
    NegativeCase {
        name: "issue87_int_array_to_byte",
        source: r#"
void main() {
    int[] a = {1};
    byte b = a[0];
    IO.println(b);
}
"#,
    },
    NegativeCase {
        name: "issue87_int_to_byte",
        source: r#"
void main() {
    int x = 5;
    byte b = x;
    IO.println(b);
}
"#,
    },
    NegativeCase {
        name: "issue87_never_thrown_io",
        source: r#"
import java.io.*;

void main() {
    try {
        IO.println(1);
    } catch (IOException e) {}
}
"#,
    },
    NegativeCase {
        name: "issue87_never_thrown_user",
        source: r#"
class My extends Exception {}
void main() {
    try {
        IO.println(1);
    } catch (My e) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue87_package_compare_to",
        source: r#"
class A implements Comparable<A> {
    int compareTo(A o) {
        return 0;
    }
}
void main() {
    new A();
}
"#,
    },
    NegativeCase {
        name: "issue87_package_to_string",
        source: r#"
class A {
    String toString() {
        return "a";
    }
}
void main() {
    IO.println(new A());
}
"#,
    },
    NegativeCase {
        name: "issue87_return_int_as_byte",
        source: r#"
static byte f(int x) {
    return x;
}
void main() {
    IO.println(f(1));
}
"#,
    },
    NegativeCase {
        name: "issue87_return_type_mismatch",
        source: r#"
class A {
    int f() {
        return 1;
    }
}
class B extends A {
    String f() {
        return "";
    }
}
void main() {
    new B().f();
}
"#,
    },
    NegativeCase {
        name: "issue87_static_vs_instance",
        source: r#"
class A {
    static void f() {}
}
class B extends A {
    void f() {}
}
void main() {
}
"#,
    },
    NegativeCase {
        name: "issue87_super_ctor_throws",
        source: r#"
class A {
    A() throws Exception {
    }
}
class B extends A {
}
void main() {
}
"#,
    },
    NegativeCase {
        name: "issue87_weaker_class_method",
        source: r#"
class A {
    public void f() {}
}
class B extends A {
    void f() {}
}
void main() {
    new B().f();
}
"#,
    },
    NegativeCase {
        name: "issue87_weaker_interface_method",
        source: r#"
interface I {
    void f();
}
class C implements I {
    void f() {}
}
void main() {
    new C().f();
}
"#,
    },
    NegativeCase {
        name: "issue85_arraycopy_argument_count",
        source: r#"
class Main {

    public static void main(String[] args) {

        System.arraycopy(new int[1], 0, new int[1], 0);

    }

}
"#,
    },
    NegativeCase {
        name: "issue85_boolean_value_of_int",
        source: r#"
class Main {

    public static void main(String[] args) {

        Boolean b = Boolean.valueOf(1);

    }

}
"#,
    },
    NegativeCase {
        name: "issue85_character_value_of_string",
        source: r#"
class Main {

    public static void main(String[] args) {

        Character c = Character.valueOf("x");

    }

}
"#,
    },
    NegativeCase {
        name: "issue85_duplicate_local_class",
        source: r#"
class Main {

    public static void main(String[] args) {

        class L {
        }
        class L {
        }

    }

}
"#,
    },
    NegativeCase {
        name: "issue85_extends_final_class",
        source: r#"
class Main {

    public static void main(String[] args) {

        final class A {
        }
        class B extends A {
        }
        new B();

    }

}
"#,
    },
    NegativeCase {
        name: "issue85_for_each_element_type",
        source: r#"
import java.util.*;

class A implements Iterable<Integer> {
    public Iterator<Integer> iterator() {
        return List.of(1).iterator();
    }
}

class Main {

    public static void main(String[] args) {

        for (String x : new A()) System.out.println(x);

    }

}
"#,
    },
    NegativeCase {
        name: "issue85_for_each_over_non_iterable",
        source: r#"
class A {
}

class Main {

    public static void main(String[] args) {

        for (int x : new A()) System.out.println(x);

    }

}
"#,
    },
    NegativeCase {
        name: "issue85_iterable_element_type",
        source: r#"
import java.util.*;

class Main {

    public static void main(String[] args) {

        Iterable<String> it = List.of(1);

    }

}
"#,
    },
    NegativeCase {
        name: "issue85_iterator_method_without_iterable",
        source: r#"
import java.util.*;

class A {
    public Iterator<Integer> iterator() {
        return List.of(1).iterator();
    }
}

class Main {

    public static void main(String[] args) {

        for (int x : new A()) System.out.println(x);

    }

}
"#,
    },
    NegativeCase {
        name: "issue85_lambda_param_type_mismatch",
        source: r#"
import java.util.function.*;

class Main {

    public static void main(String[] args) {

        Function<int[], Integer> f = (String p) -> 1;

    }

}
"#,
    },
    NegativeCase {
        name: "issue85_local_class_before_declaration",
        source: r#"
class Main {

    public static void main(String[] args) {

        new L();
        class L {
        }

    }

}
"#,
    },
    NegativeCase {
        name: "issue85_local_class_captures_reassigned_variable",
        source: r#"
class Main {

    public static void main(String[] args) {

        int a = 1;
        class L {
            int g() {
                return a;
            }
        }
        a = 2;
        System.out.println(new L().g());

    }

}
"#,
    },
    NegativeCase {
        name: "issue85_local_class_out_of_scope",
        source: r#"
class Main {

    public static void main(String[] args) {

        {
            class L {
            }
        }
        new L();

    }

}
"#,
    },
    NegativeCase {
        name: "issue85_local_record_captures_variable",
        source: r#"
class Main {

    public static void main(String[] args) {

        int a = 1;
        record R(int x) {
            int g() {
                return a;
            }
        }
        System.out.println(new R(1).g());

    }

}
"#,
    },
    NegativeCase {
        name: "issue85_map_entry_value_type",
        source: r#"
import java.util.*;

class Main {

    public static void main(String[] args) {

        Map.Entry<String, Integer> e = Map.entry("a", "b");

    }

}
"#,
    },
    NegativeCase {
        name: "issue85_missing_iterator_method",
        source: r#"
class A implements Iterable<Integer> {
}

class Main {

    public static void main(String[] args) {

        for (int x : new A()) System.out.println(x);

    }

}
"#,
    },
    NegativeCase {
        name: "issue85_replace_all_result_type",
        source: r#"
import java.util.*;

class Main {

    public static void main(String[] args) {

        Map<String, Integer> m = new HashMap<>();
        m.replaceAll((k, v) -> "x");

    }

}
"#,
    },
    NegativeCase {
        name: "issue85_set_value_type",
        source: r#"
import java.util.*;

class Main {

    public static void main(String[] args) {

        Map.Entry<String, Integer> e = Map.entry("a", 1);
        e.setValue("s");

    }

}
"#,
    },
    NegativeCase {
        name: "issue88_access_order_type",
        source: r#"
import java.util.*;

class Main {

    public static void main(String[] args) {

        Map<Integer, Integer> m = new LinkedHashMap<>(16, 0.75f, 1);

    }

}
"#,
    },
    NegativeCase {
        name: "issue88_collection_add_type",
        source: r#"
import java.util.*;

class Main {

    public static void main(String[] args) {

        Collection<Integer> c = new HashSet<>();
        c.add("x");

    }

}
"#,
    },
    NegativeCase {
        name: "issue88_collection_element_type",
        source: r#"
import java.util.*;

class Main {

    public static void main(String[] args) {

        Collection<String> c = new ArrayList<Integer>();

    }

}
"#,
    },
    NegativeCase {
        name: "issue88_collection_for_each_type",
        source: r#"
import java.util.*;

class Main {

    public static void main(String[] args) {

        Collection<Integer> c = Set.of(1);
        for (String s : c) {}

    }

}
"#,
    },
    NegativeCase {
        name: "issue88_collection_get",
        source: r#"
import java.util.*;

class Main {

    public static void main(String[] args) {

        Collection<Integer> c = List.of(1);
        c.get(0);

    }

}
"#,
    },
    NegativeCase {
        name: "issue88_collection_to_list",
        source: r#"
import java.util.*;

class Main {

    public static void main(String[] args) {

        Collection<Integer> c = List.of(1);
        List<Integer> l = c;

    }

}
"#,
    },
    NegativeCase {
        name: "issue88_floor_entry_key_type",
        source: r#"
import java.util.*;

class Main {

    public static void main(String[] args) {

        TreeMap<Integer, Integer> m = new TreeMap<>();
        m.floorEntry("x");

    }

}
"#,
    },
    NegativeCase {
        name: "issue88_map_as_collection",
        source: r#"
import java.util.*;

class Main {

    static void f(Collection<?> c) {}

    public static void main(String[] args) {

        f(Map.of(1, 2));

    }

}
"#,
    },
    NegativeCase {
        name: "issue88_map_put_string_value",
        source: r#"
import java.util.*;

class Main {

    public static void main(String[] args) {

        Map<String, Integer> m = new HashMap<>();
        m.put("a", "b");

    }

}
"#,
    },
    NegativeCase {
        name: "issue88_null_to_int",
        source: r#"
class Main {

    public static void main(String[] args) {

        int x = null;

    }

}
"#,
    },
    NegativeCase {
        name: "issue88_outer_this_in_static_nested",
        source: r#"
class O {
    int v;
    static class I {
        int f() {
            return O.this.v;
        }
    }
}

class Main {

    public static void main(String[] args) {

    }

}
"#,
    },
    NegativeCase {
        name: "issue88_super_field_in_static_method",
        source: r#"
class A {
    static int x;
}

class Main {

    public static void main(String[] args) {

        System.out.println(super.x);

    }

}
"#,
    },
    NegativeCase {
        name: "issue88_super_field_in_static_subclass_method",
        source: r#"
class A {
    int x;
}
class B extends A {
    static int f() {
        return super.x;
    }
}

class Main {

    public static void main(String[] args) {

    }

}
"#,
    },
    NegativeCase {
        name: "issue88_super_field_without_parent",
        source: r#"
class A {
    void f() {
        System.out.println(super.x);
    }
}

class Main {

    public static void main(String[] args) {

    }

}
"#,
    },
    NegativeCase {
        name: "issue88_super_final_field",
        source: r#"
class A {
    final int x = 1;
}
class B extends A {
    void f() {
        super.x = 2;
    }
}

class Main {

    public static void main(String[] args) {

    }

}
"#,
    },
    NegativeCase {
        name: "issue88_super_private_field",
        source: r#"
class A {
    private int x;
}
class B extends A {
    int f() {
        return super.x;
    }
}

class Main {

    public static void main(String[] args) {

    }

}
"#,
    },
    NegativeCase {
        name: "issue88_unknown_annotation",
        source: r#"
class Main {

    public static void main(String[] args) {

        @Overide int x = 1;

    }

}
"#,
    },
    NegativeCase {
        name: "issue88_unknown_annotation_on_method",
        source: r#"
class A {
    @SuppresWarnings("x") void f() {}
}

class Main {

    public static void main(String[] args) {

    }

}
"#,
    },
    NegativeCase {
        name: "issue88_unknown_entry_comparator",
        source: r#"
import java.util.*;

class Main {

    public static void main(String[] args) {

        List<Map.Entry<String, Integer>> l = new ArrayList<>();
        l.sort(Map.Entry.comparingByFoo());

    }

}
"#,
    },
    NegativeCase {
        name: "issue88_unrelated_class_this",
        source: r#"
class A {
    int x;
}
class B {
    int f() {
        return A.this.x;
    }
}

class Main {

    public static void main(String[] args) {

    }

}
"#,
    },
    NegativeCase {
        name: "issue89_array_hash_code_argument",
        source: r#"
import java.util.*;

class Main {

    public static void main(String[] args) {

        Arrays.hashCode(1);

    }

}
"#,
    },
    NegativeCase {
        name: "issue89_byte_from_short_max",
        source: r#"
class Main {

    public static void main(String[] args) {

        byte b = Short.MAX_VALUE;

    }

}
"#,
    },
    NegativeCase {
        name: "issue89_character_digit_argument",
        source: r#"
class Main {

    public static void main(String[] args) {

        Character.digit("a", 10);

    }

}
"#,
    },
    NegativeCase {
        name: "issue89_collecting_and_then_result",
        source: r#"
import java.util.*;

import java.util.stream.*;

class Main {

    public static void main(String[] args) {

        String s = Stream.of("a").collect(Collectors.collectingAndThen(Collectors.toList(), List::size));

    }

}
"#,
    },
    NegativeCase {
        name: "issue89_flat_map_to_int_result",
        source: r#"
import java.util.*;

import java.util.stream.*;

class Main {

    public static void main(String[] args) {

        Stream.of("a").flatMapToInt(s -> s);

    }

}
"#,
    },
    NegativeCase {
        name: "issue89_hashtable_key_type",
        source: r#"
import java.util.*;

class Main {

    public static void main(String[] args) {

        Hashtable<String, Integer> h = new Hashtable<>();
        h.put(1, 1);

    }

}
"#,
    },
    NegativeCase {
        name: "issue89_index_of_from_type",
        source: r#"
class Main {

    public static void main(String[] args) {

        "a".indexOf("a", "b");

    }

}
"#,
    },
    NegativeCase {
        name: "issue89_int_stream_iterate_seed",
        source: r#"
import java.util.stream.*;

class Main {

    public static void main(String[] args) {

        IntStream.iterate("a", x -> x);

    }

}
"#,
    },
    NegativeCase {
        name: "issue89_integer_reverse_argument",
        source: r#"
class Main {

    public static void main(String[] args) {

        Integer.reverse("a");

    }

}
"#,
    },
    NegativeCase {
        name: "issue89_object_element_to_int",
        source: r#"
import java.util.*;

class Main {

    public static void main(String[] args) {

        Object[] o = List.of(1).toArray();
        int x = o[0];

    }

}
"#,
    },
    NegativeCase {
        name: "issue89_parse_short_argument",
        source: r#"
class Main {

    public static void main(String[] args) {

        Short.parseShort(1);

    }

}
"#,
    },
    NegativeCase {
        name: "issue89_region_matches_argument_count",
        source: r#"
class Main {

    public static void main(String[] args) {

        "a".regionMatches(0, "a", 0);

    }

}
"#,
    },
    NegativeCase {
        name: "issue89_rotate_distance_type",
        source: r#"
import java.util.*;

class Main {

    public static void main(String[] args) {

        Collections.rotate(List.of(1), "x");

    }

}
"#,
    },
    NegativeCase {
        name: "issue89_starts_with_offset_type",
        source: r#"
class Main {

    public static void main(String[] args) {

        "a".startsWith("a", "b");

    }

}
"#,
    },
    NegativeCase {
        name: "issue89_to_array_assignment_type",
        source: r#"
import java.util.*;

class Main {

    public static void main(String[] args) {

        Integer[] a = List.of("a").toArray(new Integer[0]).clone();
        int[] b = List.of("x").toArray(new String[0]);

    }

}
"#,
    },
    NegativeCase {
        name: "issue89_to_array_element_type",
        source: r#"
import java.util.*;

class Main {

    public static void main(String[] args) {

        String[] a = List.of(1).toArray(new Integer[0]);

    }

}
"#,
    },
    NegativeCase {
        name: "issue89_to_collection_result_type",
        source: r#"
import java.util.*;

import java.util.stream.*;

class Main {

    public static void main(String[] args) {

        List<String> l = Stream.of("a").collect(Collectors.toCollection(TreeSet::new));

    }

}
"#,
    },
    NegativeCase {
        name: "issue89_unhandled_io_exception",
        source: r#"
class Main {

    public static void main(String[] args) {

        int c = System.in.read();

    }

}
"#,
    },
    NegativeCase {
        name: "issue115_octal_long_with_eight",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        long l=0128L;

    }

}
"#,
    },
    NegativeCase {
        name: "issue115_octal_too_large",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        int i=040000000000;

    }

}
"#,
    },
    NegativeCase {
        name: "issue115_octal_with_nine",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        int i=09;

    }

}
"#,
    },
    NegativeCase {
        name: "issue115_overload_no_match",
        source: r#"
import java.io.*;

class Main {

    static void f(int a){}
    static void f(Integer b){}

    public static void main(String[] args) throws Exception {

        f("a");

    }

}
"#,
    },
    NegativeCase {
        name: "issue115_reverse_order_argument",
        source: r#"
import java.util.*;

import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        Collections.reverseOrder("a");

    }

}
"#,
    },
    NegativeCase {
        name: "issue115_stream_element_type",
        source: r#"
import java.util.stream.*;

import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        Stream<String> s=Stream.of(1);
        Stream<Integer> t=s;

    }

}
"#,
    },
    NegativeCase {
        name: "issue115_summary_statistics_sum_is_long",
        source: r#"
import java.util.stream.*;

import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        int s=IntStream.of(1).summaryStatistics().getSum();

    }

}
"#,
    },
    NegativeCase {
        name: "issue117_dup_ctor",
        source: r#"
import java.io.*;

class A{
    A(String a){}
    A(String b){}
}

class Main {

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue117_dup_iface",
        source: r#"
import java.io.*;

interface A{
    void f(String a);
    int f(String b);
}

class Main {

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue117_dup_param",
        source: r#"
import java.io.*;

class A{
    void f(int a){}
    void f(int b){}
}

class Main {

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue117_dup_ret",
        source: r#"
import java.io.*;

class A{
    int f(){
        return 1;
    }
    void f(){}
}

class Main {

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue117_for_false",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        for(;false;){
            int x;
        }

    }

}
"#,
    },
    NegativeCase {
        name: "issue117_iface_private",
        source: r#"
import java.io.*;

interface I{
    private int x=1;
}

class Main {

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue117_lam_body",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        int x=1;
        Runnable r=()->{
            int x=2;
        };

    }

}
"#,
    },
    NegativeCase {
        name: "issue117_lam_for",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        int x=1;
        Runnable r=()->{
            for(int x=0;x<1;x++){}
        };

    }

}
"#,
    },
    NegativeCase {
        name: "issue117_lam_methodparam",
        source: r#"
import java.util.function.*;

import java.io.*;

class A{
    void f(int n){
        Function<Integer,Integer> g=n->n;
    }
}

class Main {

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue117_lam_nested",
        source: r#"
import java.util.function.*;

import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        Function<Integer,Runnable> f=a->()->{
            int a=1;
        };

    }

}
"#,
    },
    NegativeCase {
        name: "issue117_lam_param",
        source: r#"
import java.util.function.*;

import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        int x=1;
        Function<Integer,Integer> f=x->x;

    }

}
"#,
    },
    NegativeCase {
        name: "issue117_obj_arr",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        Object[] a={()->1};

    }

}
"#,
    },
    NegativeCase {
        name: "issue117_obj_int",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        Object o=1;
        int n=o.intValue();

    }

}
"#,
    },
    NegativeCase {
        name: "issue117_obj_lam",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        Object o=()->{};

    }

}
"#,
    },
    NegativeCase {
        name: "issue117_obj_lambda",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        Object o="a";
        Runnable r=()->System.out.println(o.length());

    }

}
"#,
    },
    NegativeCase {
        name: "issue117_obj_len",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        Object o="a";
        System.out.println(o.length());

    }

}
"#,
    },
    NegativeCase {
        name: "issue117_obj_param",
        source: r#"
import java.io.*;

class A{
    int f(Object o){
        return o.length();
    }
}

class Main {

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue117_obj_ref",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        Object o=String::length;

    }

}
"#,
    },
    NegativeCase {
        name: "issue117_obj_size",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        Object o="a";
        o.size();

    }

}
"#,
    },
    NegativeCase {
        name: "issue117_static_t",
        source: r#"
import java.io.*;

class A<T>{
    static T t;
}

class Main {

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue117_sw_bool",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        boolean d=true;
        switch(d){
            default: }

    }

}
"#,
    },
    NegativeCase {
        name: "issue117_sw_double",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        double d=1;
        switch(d){
            default: }

    }

}
"#,
    },
    NegativeCase {
        name: "issue117_sw_float",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        float d=1;
        int r=switch(d){
            default -> 1;
        };

    }

}
"#,
    },
    NegativeCase {
        name: "issue117_var_lam",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        var f=()->1;

    }

}
"#,
    },
    NegativeCase {
        name: "issue117_void_1",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        Runnable r=()->1;

    }

}
"#,
    },
    NegativeCase {
        name: "issue117_void_foreach",
        source: r#"
import java.util.*;

import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        List.of(1).forEach(x->x+1);

    }

}
"#,
    },
    NegativeCase {
        name: "issue117_void_s",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        Runnable r=()->"a";

    }

}
"#,
    },
    NegativeCase {
        name: "issue117_while_false",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        while(false){
            int q=1;
        }

    }

}
"#,
    },
    NegativeCase {
        name: "issue118_atomic_final",
        source: r#"
import java.io.*;

import java.util.concurrent.*;
import java.util.concurrent.atomic.*;

class Main {

    public static void main(String[] args) throws Exception {

        String s=new AtomicInteger(1);

    }

}
"#,
    },
    NegativeCase {
        name: "issue118_atomic_import",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        AtomicInteger a=null;

    }

}
"#,
    },
    NegativeCase {
        name: "issue118_sleep_unhandled",
        source: r#"
import java.io.*;

class A{
    void f(){
        Thread.sleep(1);
    }
}

class Main {

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue118_sort_type",
        source: r#"
import java.util.*;

import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        Integer[] a={1};
        Arrays.sort(a,"0",1);

    }

}
"#,
    },
    NegativeCase {
        name: "issue118_supp_type",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        new Exception().addSuppressed("a");

    }

}
"#,
    },
    NegativeCase {
        name: "issue118_try_close",
        source: r#"
import java.io.*;

class R implements AutoCloseable{
    public void close() throws Exception {}
}
class A{
    void f(){
        try(R r=new R()){
        }
    }
}

class Main {

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue124_iface_missing",
        source: r#"
import java.io.*;

interface I{
    void m(int a);
}
class J implements I{
    public void m(Integer a){}
}

class Main {

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue124_null_prim",
        source: r#"
import java.io.*;

class A{
    static void g(int a){}
}

class Main {

    public static void main(String[] args) throws Exception {

        A.g(null);

    }

}
"#,
    },
    NegativeCase {
        name: "issue124_null_vararg",
        source: r#"
import java.io.*;

class A{
    void g(String s,int a){}
    void g(int s,int b){}
}

class Main {

    public static void main(String[] args) throws Exception {

        new A().g("s",null);

    }

}
"#,
    },
    NegativeCase {
        name: "issue124_ov_prim",
        source: r#"
import java.io.*;

class A{
    void g(int a){}
}
class B extends A{
    @Override void g(Integer a){}
}

class Main {

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue124_prim_generic",
        source: r#"
import java.io.*;

abstract class C2<T>{
    abstract void p(T t);
}
class E extends C2<Integer>{
    void p(int t){}
}

class Main {

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue116_anonymous_type_parameter_in_static",
        source: r#"
import java.io.*;

interface Src<T>{
    T get();
}
class Q<T>{
    static Object w(){
        return new Src<T>(){
            public T get(){
                return null;
            }
        };
    }
}

class Main {

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue116_catch_wrong_package",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        try {
            System.out.println(1);
        } catch (java.util.IOException e) {
        }

    }

}
"#,
    },
    NegativeCase {
        name: "issue116_clone_unhandled",
        source: r#"
import java.io.*;

class D implements Cloneable{
    Object copy(){
        return super.clone();
    }
}

class Main {

    public static void main(String[] args) throws Exception {

        System.out.println(new D().copy());

    }

}
"#,
    },
    NegativeCase {
        name: "issue116_super_unknown_method",
        source: r#"
import java.io.*;

class D{
    void f(){
        super.foo();
    }
}

class Main {

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue116_type_parameter_in_static",
        source: r#"
import java.io.*;

class Box<T>{
    static Object f(Object o){
        return (T) o;
    }
}

class Main {

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue125_cast_kind",
        source: r#"
import java.util.*;

import java.io.*;

class ML extends ArrayList<Integer>{}

class Main {

    public static void main(String[] args) throws Exception {

        List<Integer> l=new ArrayList<>();
        String s=(String)l;

    }

}
"#,
    },
    NegativeCase {
        name: "issue125_down",
        source: r#"
import java.util.*;

import java.io.*;

class ML extends ArrayList<Integer>{}

class Main {

    public static void main(String[] args) throws Exception {

        ML l=new ArrayList<Integer>();

    }

}
"#,
    },
    NegativeCase {
        name: "issue125_elem",
        source: r#"
import java.util.*;

import java.io.*;

class ML extends ArrayList<Integer>{}

class Main {

    public static void main(String[] args) throws Exception {

        List<String> l=new ML();

    }

}
"#,
    },
    NegativeCase {
        name: "issue125_kind",
        source: r#"
import java.util.*;

import java.io.*;

class ML extends ArrayList<Integer>{}

class Main {

    public static void main(String[] args) throws Exception {

        Set<Integer> l=new ML();

    }

}
"#,
    },
    NegativeCase {
        name: "issue125_map_kind",
        source: r#"
import java.util.*;

import java.io.*;

class MM extends HashMap<String,Integer>{}

class Main {

    public static void main(String[] args) throws Exception {

        Map<String,String> l=new MM();

    }

}
"#,
    },
    NegativeCase {
        name: "issue125_own",
        source: r#"
import java.util.*;

import java.io.*;

class ML extends ArrayList<Integer>{
    void twice(){}
}

class Main {

    public static void main(String[] args) throws Exception {

        List<Integer> l=new ML();
        l.twice();

    }

}
"#,
    },
    NegativeCase {
        name: "issue125_set_to_list",
        source: r#"
import java.util.*;

import java.io.*;

class LS extends HashSet<Integer>{}

class Main {

    public static void main(String[] args) throws Exception {

        List<Integer> l=new LS();

    }

}
"#,
    },
    NegativeCase {
        name: "issue128_null_ctor",
        source: r#"
import java.io.*;

class A{
    A(int x){}
}

class Main {

    public static void main(String[] args) throws Exception {

        new A(null);

    }

}
"#,
    },
    NegativeCase {
        name: "issue128_null_int",
        source: r#"
import java.io.*;

class Main {

    static void t(int x){}

    public static void main(String[] args) throws Exception {

        t(null);

    }

}
"#,
    },
    NegativeCase {
        name: "issue128_null_varargs",
        source: r#"
import java.io.*;

class A{
    static void v(int... x){}
}

class Main {

    public static void main(String[] args) throws Exception {

        A.v(1,null,"x");

    }

}
"#,
    },
    NegativeCase {
        name: "issue130_lambda_null_to_int",
        source: r#"
import java.io.*;

interface Op{
    int go(int a);
}

class Main {

    public static void main(String[] args) throws Exception {

        Op f=x->null;
        System.out.println(f.go(1));

    }

}
"#,
    },
    NegativeCase {
        name: "issue130_to_int_null",
        source: r#"
import java.util.function.*;

import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        ToIntFunction<String> f=s->null;

    }

}
"#,
    },
    NegativeCase {
        name: "issue131_int_array_null",
        source: r#"
import java.io.*;

class A{
    int[] a={1,null};
}

class Main {

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue131_int_element_null",
        source: r#"
import java.io.*;

class A{
    int[] a={1};
}

class Main {

    public static void main(String[] args) throws Exception {

        new A().a[0]=null;

    }

}
"#,
    },
    NegativeCase {
        name: "issue131_static_double_array_null",
        source: r#"
import java.io.*;

class A{
    static double[] a={null};
}

class Main {

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue134_assert_does_not_initialize",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        int x;
        assert (x=1)>0;
        System.out.println(x);

    }

}
"#,
    },
    NegativeCase {
        name: "issue134_assert_not_boolean",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        assert 1;

    }

}
"#,
    },
    NegativeCase {
        name: "issue134_assert_uninitialized",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        int x;
        assert x>1;

    }

}
"#,
    },
    NegativeCase {
        name: "issue134_assert_void_message",
        source: r#"
import java.io.*;

class Main {

    static void f(){}

    public static void main(String[] args) throws Exception {

        assert true:f();

    }

}
"#,
    },
    NegativeCase {
        name: "issue134_clone_with_args",
        source: r#"
import java.io.*;

class A{
    @Override public A clone(int x){
        return this;
    }
}

class Main {

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue134_map_remove_type",
        source: r#"
import java.util.*;

import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        Map<String,Integer> m=new HashMap<>();
        m.replace("a",1,"b");

    }

}
"#,
    },
    NegativeCase {
        name: "issue134_record_super",
        source: r#"
import java.io.*;

record R(int x){
    R(int x){
        super();
        this.x=x;
    }
}

class Main {

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue134_wildcard_lambda_type",
        source: r#"
import java.util.*;

import java.util.function.*;

import java.io.*;

class Main {

    static <T,R> List<R> conv(List<T> l,Function<? super T,? extends R> f){
        return null;
    }

    public static void main(String[] args) throws Exception {

        conv(List.of("a"),x->x*2);

    }

}
"#,
    },
    NegativeCase {
        name: "issue135_bound_class",
        source: r#"
import java.io.*;

class A<T extends Number>{}
class B<T extends Animal>{}
class C1<T extends Comparable<T>>{}
interface Pet{}
class Animal{}
class Dog extends Animal implements Pet{}
class Cat extends Animal{}
sealed interface Sh permits Ci,Sq{}
record Ci(int r) implements Sh{}
record Sq(int s) implements Sh{}
enum E{
    X,Y}

class Main {

    public static void main(String[] args) throws Exception {

        B<String> a=null;

    }

}
"#,
    },
    NegativeCase {
        name: "issue135_bound_class2",
        source: r#"
import java.io.*;

class A<T extends Number>{}
class B<T extends Animal>{}
class C1<T extends Comparable<T>>{}
interface Pet{}
class Animal{}
class Dog extends Animal implements Pet{}
class Cat extends Animal{}
sealed interface Sh permits Ci,Sq{}
record Ci(int r) implements Sh{}
record Sq(int s) implements Sh{}
enum E{
    X,Y}

class Main {

    public static void main(String[] args) throws Exception {

        var a=new B<Pet>();

    }

}
"#,
    },
    NegativeCase {
        name: "issue135_bound_cmp",
        source: r#"
import java.io.*;

class A<T extends Number>{}
class B<T extends Animal>{}
class C1<T extends Comparable<T>>{}
interface Pet{}
class Animal{}
class Dog extends Animal implements Pet{}
class Cat extends Animal{}
sealed interface Sh permits Ci,Sq{}
record Ci(int r) implements Sh{}
record Sq(int s) implements Sh{}
enum E{
    X,Y}

class Main {

    public static void main(String[] args) throws Exception {

        C1<Dog> a=null;

    }

}
"#,
    },
    NegativeCase {
        name: "issue135_bound_field",
        source: r#"
import java.io.*;

class A<T extends Number>{}
class B<T extends Animal>{}
class C1<T extends Comparable<T>>{}
interface Pet{}
class Animal{}
class Dog extends Animal implements Pet{}
class Cat extends Animal{}
sealed interface Sh permits Ci,Sq{}
record Ci(int r) implements Sh{}
record Sq(int s) implements Sh{}
enum E{
    X,Y}
class Q{
    A<String> a;
}

class Main {

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue135_bound_local",
        source: r#"
import java.io.*;

class A<T extends Number>{}
class B<T extends Animal>{}
class C1<T extends Comparable<T>>{}
interface Pet{}
class Animal{}
class Dog extends Animal implements Pet{}
class Cat extends Animal{}
sealed interface Sh permits Ci,Sq{}
record Ci(int r) implements Sh{}
record Sq(int s) implements Sh{}
enum E{
    X,Y}

class Main {

    public static void main(String[] args) throws Exception {

        A<String> a=null;

    }

}
"#,
    },
    NegativeCase {
        name: "issue135_bound_new",
        source: r#"
import java.io.*;

class A<T extends Number>{}
class B<T extends Animal>{}
class C1<T extends Comparable<T>>{}
interface Pet{}
class Animal{}
class Dog extends Animal implements Pet{}
class Cat extends Animal{}
sealed interface Sh permits Ci,Sq{}
record Ci(int r) implements Sh{}
record Sq(int s) implements Sh{}
enum E{
    X,Y}

class Main {

    public static void main(String[] args) throws Exception {

        var a=new A<String>();

    }

}
"#,
    },
    NegativeCase {
        name: "issue135_bound_param",
        source: r#"
import java.io.*;

class A<T extends Number>{}
class B<T extends Animal>{}
class C1<T extends Comparable<T>>{}
interface Pet{}
class Animal{}
class Dog extends Animal implements Pet{}
class Cat extends Animal{}
sealed interface Sh permits Ci,Sq{}
record Ci(int r) implements Sh{}
record Sq(int s) implements Sh{}
enum E{
    X,Y}
class Q{
    void f(A<Boolean> a){}
}

class Main {

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue135_bound_ret",
        source: r#"
import java.io.*;

class A<T extends Number>{}
class B<T extends Animal>{}
class C1<T extends Comparable<T>>{}
interface Pet{}
class Animal{}
class Dog extends Animal implements Pet{}
class Cat extends Animal{}
sealed interface Sh permits Ci,Sq{}
record Ci(int r) implements Sh{}
record Sq(int s) implements Sh{}
enum E{
    X,Y}
class Q{
    A<String> f(){
        return null;
    }
}

class Main {

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue135_bound_super",
        source: r#"
import java.io.*;

class A<T extends Number>{}
class B<T extends Animal>{}
class C1<T extends Comparable<T>>{}
interface Pet{}
class Animal{}
class Dog extends Animal implements Pet{}
class Cat extends Animal{}
sealed interface Sh permits Ci,Sq{}
record Ci(int r) implements Sh{}
record Sq(int s) implements Sh{}
enum E{
    X,Y}
class Q extends A<String>{}

class Main {

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue135_dominated00",
        source: r#"
import java.io.*;

interface Pet{}
class Animal{}
class Dog extends Animal implements Pet{}
class Cat extends Animal{}
sealed interface Sh permits Ci,Sq{}
record Ci(int r) implements Sh{}
record Sq(int s) implements Sh{}
enum E{
    X,Y}

class Main {

    public static void main(String[] args) throws Exception {

        Object v=1;
        {
            Object r=switch(v){
                case Object x->1;
                case String s->2;
            };
            System.out.println(r);
        }

    }

}
"#,
    },
    NegativeCase {
        name: "issue135_dominated01",
        source: r#"
import java.io.*;

interface Pet{}
class Animal{}
class Dog extends Animal implements Pet{}
class Cat extends Animal{}
sealed interface Sh permits Ci,Sq{}
record Ci(int r) implements Sh{}
record Sq(int s) implements Sh{}
enum E{
    X,Y}

class Main {

    public static void main(String[] args) throws Exception {

        Object v=1;
        {
            Object r=switch(v){
                case Number n->1;
                case Integer i->2;
                default->3;
            };
            System.out.println(r);
        }

    }

}
"#,
    },
    NegativeCase {
        name: "issue135_dominated02",
        source: r#"
import java.io.*;

interface Pet{}
class Animal{}
class Dog extends Animal implements Pet{}
class Cat extends Animal{}
sealed interface Sh permits Ci,Sq{}
record Ci(int r) implements Sh{}
record Sq(int s) implements Sh{}
enum E{
    X,Y}

class Main {

    public static void main(String[] args) throws Exception {

        Object v=1;
        {
            Object r=switch(v){
                case CharSequence n->1;
                case String i->2;
                default->3;
            };
            System.out.println(r);
        }

    }

}
"#,
    },
    NegativeCase {
        name: "issue135_dominated03",
        source: r#"
import java.io.*;

interface Pet{}
class Animal{}
class Dog extends Animal implements Pet{}
class Cat extends Animal{}
sealed interface Sh permits Ci,Sq{}
record Ci(int r) implements Sh{}
record Sq(int s) implements Sh{}
enum E{
    X,Y}

class Main {

    public static void main(String[] args) throws Exception {

        Animal v=new Dog();
        {
            Object r=switch(v){
                case Animal n->1;
                case Dog i->2;
            };
            System.out.println(r);
        }

    }

}
"#,
    },
    NegativeCase {
        name: "issue135_dominated04",
        source: r#"
import java.io.*;

interface Pet{}
class Animal{}
class Dog extends Animal implements Pet{}
class Cat extends Animal{}
sealed interface Sh permits Ci,Sq{}
record Ci(int r) implements Sh{}
record Sq(int s) implements Sh{}
enum E{
    X,Y}

class Main {

    public static void main(String[] args) throws Exception {

        Integer v=1;
        {
            Object r=switch(v){
                case Integer n->1;
                case 1->2;
            };
            System.out.println(r);
        }

    }

}
"#,
    },
    NegativeCase {
        name: "issue135_dominated05",
        source: r#"
import java.io.*;

interface Pet{}
class Animal{}
class Dog extends Animal implements Pet{}
class Cat extends Animal{}
sealed interface Sh permits Ci,Sq{}
record Ci(int r) implements Sh{}
record Sq(int s) implements Sh{}
enum E{
    X,Y}

class Main {

    public static void main(String[] args) throws Exception {

        String v="";
        {
            Object r=switch(v){
                case String n->1;
                case "a"->2;
            };
            System.out.println(r);
        }

    }

}
"#,
    },
    NegativeCase {
        name: "issue135_dominated06",
        source: r#"
import java.io.*;

interface Pet{}
class Animal{}
class Dog extends Animal implements Pet{}
class Cat extends Animal{}
sealed interface Sh permits Ci,Sq{}
record Ci(int r) implements Sh{}
record Sq(int s) implements Sh{}
enum E{
    X,Y}

class Main {

    public static void main(String[] args) throws Exception {

        E v=E.X;
        {
            Object r=switch(v){
                case E n->1;
                case X->2;
            };
            System.out.println(r);
        }

    }

}
"#,
    },
    NegativeCase {
        name: "issue135_dominated07",
        source: r#"
import java.io.*;

interface Pet{}
class Animal{}
class Dog extends Animal implements Pet{}
class Cat extends Animal{}
sealed interface Sh permits Ci,Sq{}
record Ci(int r) implements Sh{}
record Sq(int s) implements Sh{}
enum E{
    X,Y}

class Main {

    public static void main(String[] args) throws Exception {

        Object v=1;
        {
            Object r=switch(v){
                case Number n->1;
                case Integer i when i>1->2;
                default->3;
            };
            System.out.println(r);
        }

    }

}
"#,
    },
    NegativeCase {
        name: "issue135_dominated08",
        source: r#"
import java.io.*;

interface Pet{}
class Animal{}
class Dog extends Animal implements Pet{}
class Cat extends Animal{}
sealed interface Sh permits Ci,Sq{}
record Ci(int r) implements Sh{}
record Sq(int s) implements Sh{}
enum E{
    X,Y}

class Main {

    public static void main(String[] args) throws Exception {

        Object v=1;
        {
            Object r=switch(v){
                case Ci q->1;
                case Ci(int r)->2;
                default->3;
            };
            System.out.println(r);
        }

    }

}
"#,
    },
    NegativeCase {
        name: "issue135_dominated09",
        source: r#"
import java.io.*;

interface Pet{}
class Animal{}
class Dog extends Animal implements Pet{}
class Cat extends Animal{}
sealed interface Sh permits Ci,Sq{}
record Ci(int r) implements Sh{}
record Sq(int s) implements Sh{}
enum E{
    X,Y}

class Main {

    public static void main(String[] args) throws Exception {

        Object v=1;
        {
            Object r=switch(v){
                case String s->1;
                case String t->2;
                default->3;
            };
            System.out.println(r);
        }

    }

}
"#,
    },
    NegativeCase {
        name: "issue135_dominated10",
        source: r#"
import java.io.*;

interface Pet{}
class Animal{}
class Dog extends Animal implements Pet{}
class Cat extends Animal{}
sealed interface Sh permits Ci,Sq{}
record Ci(int r) implements Sh{}
record Sq(int s) implements Sh{}
enum E{
    X,Y}

class Main {

    public static void main(String[] args) throws Exception {

        Object v=1;
        {
            Object r=switch(v){
                default->1;
                case String s->2;
            };
            System.out.println(r);
        }

    }

}
"#,
    },
    NegativeCase {
        name: "issue135_dominated11",
        source: r#"
import java.io.*;

interface Pet{}
class Animal{}
class Dog extends Animal implements Pet{}
class Cat extends Animal{}
sealed interface Sh permits Ci,Sq{}
record Ci(int r) implements Sh{}
record Sq(int s) implements Sh{}
enum E{
    X,Y}

class Main {

    public static void main(String[] args) throws Exception {

        RuntimeException v=null;
        {
            Object r=switch(v){
                case RuntimeException q->1;
                case IllegalArgumentException s->2;
            };
            System.out.println(r);
        }

    }

}
"#,
    },
    NegativeCase {
        name: "issue135_dominated12",
        source: r#"
import java.io.*;

interface Pet{}
class Animal{}
class Dog extends Animal implements Pet{}
class Cat extends Animal{}
sealed interface Sh permits Ci,Sq{}
record Ci(int r) implements Sh{}
record Sq(int s) implements Sh{}
enum E{
    X,Y}

class Main {

    public static void main(String[] args) throws Exception {

        Object v=1;
        {
            Object r=switch(v){
                case Pet p->1;
                case Dog q->2;
                default->3;
            };
            System.out.println(r);
        }

    }

}
"#,
    },
    NegativeCase {
        name: "issue135_dominated13",
        source: r#"
import java.io.*;

interface Pet{}
class Animal{}
class Dog extends Animal implements Pet{}
class Cat extends Animal{}
sealed interface Sh permits Ci,Sq{}
record Ci(int r) implements Sh{}
record Sq(int s) implements Sh{}
enum E{
    X,Y}

class Main {

    public static void main(String[] args) throws Exception {

        Object v=1;
        {
            Object r=switch(v){
                case Comparable<?> p->1;
                case String q->2;
                default->3;
            };
            System.out.println(r);
        }

    }

}
"#,
    },
    NegativeCase {
        name: "issue135_dominated14",
        source: r#"
import java.io.*;

interface Pet{}
class Animal{}
class Dog extends Animal implements Pet{}
class Cat extends Animal{}
sealed interface Sh permits Ci,Sq{}
record Ci(int r) implements Sh{}
record Sq(int s) implements Sh{}
enum E{
    X,Y}

class Main {

    public static void main(String[] args) throws Exception {

        Object v=1;
        {
            Object r=switch(v){
                case Integer i when true->1;
                case Integer j->2;
                default->3;
            };
            System.out.println(r);
        }

    }

}
"#,
    },
    NegativeCase {
        name: "issue135_dominated15",
        source: r#"
import java.util.*;

import java.io.*;

interface Pet{}
class Animal{}
class Dog extends Animal implements Pet{}
class Cat extends Animal{}
sealed interface Sh permits Ci,Sq{}
record Ci(int r) implements Sh{}
record Sq(int s) implements Sh{}
enum E{
    X,Y}

class Main {

    public static void main(String[] args) throws Exception {

        Object v=1;
        {
            Object r=switch(v){
                case Collection<?> i->1;
                case List<?> j->2;
                default->3;
            };
            System.out.println(r);
        }

    }

}
"#,
    },
    NegativeCase {
        name: "issue135_dominated_stmt",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        Object v=1;
        switch(v){
            case Number n: break;
            case Integer i: break;
            default: }

    }

}
"#,
    },
    NegativeCase {
        name: "issue135_geninv_cls",
        source: r#"
import java.util.*;

import java.io.*;

interface Pet{}
class Animal{}
class Dog extends Animal implements Pet{}
class Cat extends Animal{}
sealed interface Sh permits Ci,Sq{}
record Ci(int r) implements Sh{}
record Sq(int s) implements Sh{}
enum E{
    X,Y}

class Main {

    public static void main(String[] args) throws Exception {

        List<Animal> l=new ArrayList<Dog>();

    }

}
"#,
    },
    NegativeCase {
        name: "issue135_geninv_field",
        source: r#"
import java.util.*;

import java.io.*;

class F{
    List<Object> l=new ArrayList<String>();
}

class Main {

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue135_geninv_list",
        source: r#"
import java.util.*;

import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        List<Object> l=new ArrayList<String>();

    }

}
"#,
    },
    NegativeCase {
        name: "issue135_geninv_map",
        source: r#"
import java.util.*;

import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        Map<String,Object> l=new HashMap<String,Integer>();

    }

}
"#,
    },
    NegativeCase {
        name: "issue135_geninv_nested",
        source: r#"
import java.util.*;

import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        List<List<Object>> l=new ArrayList<List<String>>();

    }

}
"#,
    },
    NegativeCase {
        name: "issue135_geninv_num",
        source: r#"
import java.util.*;

import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        List<Number> l=new ArrayList<Integer>();

    }

}
"#,
    },
    NegativeCase {
        name: "issue135_geninv_set",
        source: r#"
import java.util.*;

import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        Set<Object> l=new HashSet<String>();

    }

}
"#,
    },
    NegativeCase {
        name: "issue135_inner_no_outer",
        source: r#"
import java.io.*;

class Outer{
    class In{}
}

class Main {

    public static void main(String[] args) throws Exception {

        new Outer.In();

    }

}
"#,
    },
    NegativeCase {
        name: "issue135_inner_no_outer_main",
        source: r#"
import java.io.*;

class Main {

    class Mine{}

    public static void main(String[] args) throws Exception {

        new Mine();

    }

}
"#,
    },
    NegativeCase {
        name: "issue135_inner_no_outer_other",
        source: r#"
import java.io.*;

class Outer{
    class In{}
}
class Z{
    Object f(){
        return new Outer.In();
    }
}

class Main {

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue135_inner_no_outer_static",
        source: r#"
import java.io.*;

class Outer{
    class In{}
    static In f(){
        return new In();
    }
}

class Main {

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue135_number_not_exhaustive",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        Object v=1;
        int x=switch(v){
            case Number n->1;
        };

    }

}
"#,
    },
    NegativeCase {
        name: "issue135_primitive_case",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        Object v=1;
        {
            Object r=switch(v){
                case int i->1;
                default->2;
            };
            System.out.println(r);
        }

    }

}
"#,
    },
    NegativeCase {
        name: "issue135_primitive_case_int",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        int v=1;
        {
            Object r=switch(v){
                case int i->1;
            };
            System.out.println(r);
        }

    }

}
"#,
    },
    NegativeCase {
        name: "issue135_primitive_instanceof",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        Object v=1;
        if(v instanceof int i) System.out.println(i);

    }

}
"#,
    },
    NegativeCase {
        name: "issue135_primitive_instanceof2",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        Object v=1;
        System.out.println(v instanceof int);

    }

}
"#,
    },
    NegativeCase {
        name: "issue135_private_super",
        source: r#"
import java.io.*;

class A{
    private A(){}
}
class B extends A{}

class Main {

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue135_private_super_ctor",
        source: r#"
import java.io.*;

class A{
    private A(){}
}
class B extends A{
    B(){
    }
}

class Main {

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue135_private_super_explicit",
        source: r#"
import java.io.*;

class A{
    private A(int x){}
}
class B extends A{
    B(){
        super(1);
    }
}

class Main {

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue135_switch_no_yield",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        int x=switch(1){
            default->{
            }
        };

    }

}
"#,
    },
    NegativeCase {
        name: "issue135_switch_no_yield_if",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        int k=1;
        int x=switch(k){
            case 1->1;
            default->{
                if(k>1) yield 2;
            }
        };

    }

}
"#,
    },
    NegativeCase {
        name: "issue135_switch_no_yield_old",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        int k=1;
        int x=switch(k){
            case 1: yield 1;
            default: System.out.println();
        };

    }

}
"#,
    },
    NegativeCase {
        name: "issue135_text_block_one_line",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        String s="""abc""";

    }

}
"#,
    },
    NegativeCase {
        name: "issue135_text_block_one_line2",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        String s="""  abc
  """;

    }

}
"#,
    },
    NegativeCase {
        name: "issue139_bigint_radix_type",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        new java.math.BigInteger("1","2");

    }

}
"#,
    },
    NegativeCase {
        name: "issue140_array_3d_elem",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        int[][][] a=new int[2][2][2];
        a[0][0]=1;

    }

}
"#,
    },
    NegativeCase {
        name: "issue140_array_3d_size",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        int[][][] a=new int[2]["a"][2];

    }

}
"#,
    },
    NegativeCase {
        name: "issue140_array_3d_type",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        int[][][] a=new int[2][2];

    }

}
"#,
    },
    NegativeCase {
        name: "issue140_bigint_shift_type",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        new java.math.BigInteger("1").shiftLeft("a");

    }

}
"#,
    },
    NegativeCase {
        name: "issue140_enum_static_instance",
        source: r#"
import java.io.*;

enum E{
    A;
    static int k=f();
    int f(){
        return 1;
    }
}

class Main {

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue140_hexfloat_no_exp",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        double d=0x1.8;

    }

}
"#,
    },
    NegativeCase {
        name: "issue140_label_block_break",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        a:{
            break;
        }

    }

}
"#,
    },
    NegativeCase {
        name: "issue140_label_block_continue",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        a:{
            for(;;){
                continue a;
            }
        }

    }

}
"#,
    },
    NegativeCase {
        name: "issue140_label_duplicate",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        a: for(;;){
            a: for(;;){
                break a;
            }
        }

    }

}
"#,
    },
    NegativeCase {
        name: "issue140_label_lambda",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        a: for(;;){
            Runnable r=()->{
                break a;
            };
        }

    }

}
"#,
    },
    NegativeCase {
        name: "issue140_label_missing",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        for(;;){
            break foo;
        }

    }

}
"#,
    },
    NegativeCase {
        name: "issue140_label_missing_continue",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        for(;;){
            continue foo;
        }

    }

}
"#,
    },
    NegativeCase {
        name: "issue140_label_uninit",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        int x;
        a:{
            if(args.length>0) break a;
            x=1;
        }
        System.out.println(x);

    }

}
"#,
    },
    NegativeCase {
        name: "issue140_list_of_null_type",
        source: r#"
import java.util.*;

import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        List<Integer> l=List.of(null,"a");

    }

}
"#,
    },
    NegativeCase {
        name: "issue140_pattern_after_break",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        Object x=1;
        while(!(x instanceof Integer i)){
            break;
        }
        System.out.println(i);

    }

}
"#,
    },
    NegativeCase {
        name: "issue140_pattern_do_true",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        Object x=1;
        do{
            x="";
        }while(x instanceof Integer i);
        System.out.println(i);

    }

}
"#,
    },
    NegativeCase {
        name: "issue140_pattern_in_body",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        Object x=1;
        while(!(x instanceof Integer i)){
            System.out.println(i);
        }

    }

}
"#,
    },
    NegativeCase {
        name: "issue140_pattern_true_after",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        Object x=1;
        while(x instanceof Integer i){
            x="";
        }
        System.out.println(i);

    }

}
"#,
    },
    NegativeCase {
        name: "issue140_static_block_instance",
        source: r#"
import java.io.*;

enum E{
    A;
    static int k;
    static{
        k=f();
    }
    int f(){
        return 1;
    }
}

class Main {

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue140_static_field_instance",
        source: r#"
import java.io.*;

class E{
    static int k=f();
    int f(){
        return 1;
    }
}

class Main {

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue140_static_field_this",
        source: r#"
import java.io.*;

class E{
    static E k=this;
}

class Main {

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue141_abstract_body",
        source: r#"
import java.io.*;

abstract class A{
    abstract void f(){}
}

class Main {

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue141_abstract_body_enum",
        source: r#"
import java.io.*;

enum E{
    A{
        void f(){}
    };
    abstract void f(){}
}

class Main {

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue141_abstract_final_class",
        source: r#"
import java.io.*;

abstract final class A{}

class Main {

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue141_abstract_final_method",
        source: r#"
import java.io.*;

abstract class A{
    abstract final void f();
}

class Main {

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue141_abstract_private_method",
        source: r#"
import java.io.*;

abstract class A{
    private abstract void f();
}

class Main {

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue141_abstract_static_method",
        source: r#"
import java.io.*;

abstract class A{
    static abstract void f();
}

class Main {

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue141_ambiguous_null",
        source: r#"
import java.io.*;

class Main {

    static void f(String s){}
    static void f(Integer i){}

    public static void main(String[] args) throws Exception {

        f(null);

    }

}
"#,
    },
    NegativeCase {
        name: "issue141_ambiguous_null_ctor",
        source: r#"
import java.io.*;

class A{
    A(String s){}
    A(Integer i){}
}

class Main {

    public static void main(String[] args) throws Exception {

        new A(null);

    }

}
"#,
    },
    NegativeCase {
        name: "issue141_ambiguous_null_method",
        source: r#"
import java.util.*;

import java.io.*;

class A{
    void f(String s){}
    void f(List<String> i){}
}

class Main {

    public static void main(String[] args) throws Exception {

        new A().f(null);

    }

}
"#,
    },
    NegativeCase {
        name: "issue141_break_label_pattern",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        Object x=1;
        a: while(!(x instanceof Integer i)){
            break a;
        }
        System.out.println(i);

    }

}
"#,
    },
    NegativeCase {
        name: "issue141_case_final_runtime",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        final int k=args.length;
        int r=switch(1){
            case k -> 1;
            default -> 2;
        };

    }

}
"#,
    },
    NegativeCase {
        name: "issue141_case_local",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        int k=1;
        switch(1){
            case k: System.out.println(1);
        }

    }

}
"#,
    },
    NegativeCase {
        name: "issue141_case_method",
        source: r#"
import java.io.*;

class Main {

    static int f(){
        return 1;
    }

    public static void main(String[] args) throws Exception {

        switch(1){
            case f(): System.out.println(1);
        }

    }

}
"#,
    },
    NegativeCase {
        name: "issue141_case_static_nonfinal",
        source: r#"
import java.io.*;

class Main {

    static int K=1;

    public static void main(String[] args) throws Exception {

        switch(1){
            case K: System.out.println(1);
        }

    }

}
"#,
    },
    NegativeCase {
        name: "issue141_case_string_var",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        String k="a";
        switch("a"){
            case k: System.out.println(1);
        }

    }

}
"#,
    },
    NegativeCase {
        name: "issue141_ctor_cycle",
        source: r#"
import java.io.*;

class A{
    A(){
        this(1);
    }
    A(int x){
        this();
    }
}

class Main {

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue141_ctor_cycle_inner",
        source: r#"
import java.io.*;

class A{
    class B{
        B(){
            this(1);
        }
        B(int x){
            this();
        }
    }
}

class Main {

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue141_ctor_self",
        source: r#"
import java.io.*;

class A{
    A(){
        this();
    }
}

class Main {

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue141_erasure",
        source: r#"
import java.util.*;

import java.io.*;

class Main {

    static void f(List<String> a){}
    static void f(List<Integer> a){}

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue141_erasure_class",
        source: r#"
import java.util.*;

import java.io.*;

class A{
    void f(Map<String,Integer> a,int x){}
    int f(Map<Integer,String> b,int y){
        return 1;
    }
}

class Main {

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue141_erasure_ctor",
        source: r#"
import java.util.*;

import java.io.*;

class A{
    A(List<String> a){}
    A(List<Integer> a){}
}

class Main {

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue141_final_loop_do",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        final int x;
        int n=0;
        do{
            x=1;
            n++;
        }while(n<2);

    }

}
"#,
    },
    NegativeCase {
        name: "issue141_final_loop_field",
        source: r#"
import java.io.*;

class A{
    final int y;
    A(int n){
        y=0;
    }
    A(){
        int n=0;
        while(n<2){
            y=n;
            n++;
        }
    }
}

class Main {

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue141_final_loop_for",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        final int x;
        for(int i=0;i<2;i++) x=i;

    }

}
"#,
    },
    NegativeCase {
        name: "issue141_final_loop_foreach",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        final int x;
        for(int i:new int[]{1}){
            x=i;
        }

    }

}
"#,
    },
    NegativeCase {
        name: "issue141_final_loop_while",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        final int x;
        int n=0;
        while(n<2){
            x=1;
            n++;
        }

    }

}
"#,
    },
    NegativeCase {
        name: "issue141_generic_array",
        source: r#"
import java.io.*;

class A<T>{
    T[] a=new T[3];
}

class Main {

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue141_generic_array_method",
        source: r#"
import java.io.*;

class Main {

    static <T> T[] f(){
        return new T[2];
    }

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue141_instanceof_generic",
        source: r#"
import java.util.*;

import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        Object o=1;
        boolean b=o instanceof List<String>;

    }

}
"#,
    },
    NegativeCase {
        name: "issue141_instanceof_generic_bind",
        source: r#"
import java.util.*;

import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        Object o=1;
        if(o instanceof Map<String,Integer> m) System.out.println(m);

    }

}
"#,
    },
    NegativeCase {
        name: "issue141_label_decl",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        x: int y=1;

    }

}
"#,
    },
    NegativeCase {
        name: "issue141_lambda_no_abstract",
        source: r#"
import java.io.*;

interface I1{
    default void a(){}
}

class Main {

    public static void main(String[] args) throws Exception {

        I1 f=()->{};

    }

}
"#,
    },
    NegativeCase {
        name: "issue141_lambda_two_abstract",
        source: r#"
import java.io.*;

interface I1{
    void a();
    void b();
}

class Main {

    public static void main(String[] args) throws Exception {

        I1 f=()->{};

    }

}
"#,
    },
    NegativeCase {
        name: "issue141_lambda_two_arg",
        source: r#"
import java.io.*;

interface I1{
    void a();
    void b();
}

class Main {

    static void f(I1 i){}

    public static void main(String[] args) throws Exception {

        f(()->{});

    }

}
"#,
    },
    NegativeCase {
        name: "issue141_lambda_two_inherited",
        source: r#"
import java.io.*;

interface I1{
    void a();
}
interface I2 extends I1{
    void b();
}

class Main {

    public static void main(String[] args) throws Exception {

        I2 f=()->{};

    }

}
"#,
    },
    NegativeCase {
        name: "issue141_method_in_args",
        source: r#"
import java.io.*;

class A{
    int f(){
        return 1;
    }
    A(){
        this(f());
    }
    A(int a){}
}

class Main {

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue141_mref_two_abstract",
        source: r#"
import java.io.*;

interface I1{
    void a();
    void b();
}

class Main {

    public static void main(String[] args) throws Exception {

        I1 f=System.out::println;

    }

}
"#,
    },
    NegativeCase {
        name: "issue141_multi_catch_sub",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        try{
            System.out.println(1);
        }catch(RuntimeException | IllegalArgumentException e){}

    }

}
"#,
    },
    NegativeCase {
        name: "issue141_multi_catch_user",
        source: r#"
import java.io.*;

class X extends RuntimeException{}
class Y extends X{}

class Main {

    public static void main(String[] args) throws Exception {

        try{
            System.out.println(1);
        }catch(X | Y e){}

    }

}
"#,
    },
    NegativeCase {
        name: "issue141_pattern_not_and",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        Object o=1;
        boolean b=!(o instanceof Integer i) && i>0;

    }

}
"#,
    },
    NegativeCase {
        name: "issue141_pattern_or",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        Object o=1;
        if(o instanceof Integer i || i>0) System.out.println(1);

    }

}
"#,
    },
    NegativeCase {
        name: "issue141_pattern_or_body",
        source: r#"
import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        Object o=1;
        if(o instanceof Integer i || o==null) System.out.println(i);

    }

}
"#,
    },
    NegativeCase {
        name: "issue141_private_static",
        source: r#"
import java.io.*;

class E{
    private static int c=1;
}

class Main {

    public static void main(String[] args) throws Exception {

        System.out.println(E.c);

    }

}
"#,
    },
    NegativeCase {
        name: "issue141_private_static_assign",
        source: r#"
import java.io.*;

class E{
    private static int c=1;
}

class Main {

    public static void main(String[] args) throws Exception {

        E.c=2;

    }

}
"#,
    },
    NegativeCase {
        name: "issue141_private_static_enum",
        source: r#"
import java.io.*;

enum E{
    A;
    private static int c=1;
}

class Main {

    public static void main(String[] args) throws Exception {

        System.out.println(E.c);

    }

}
"#,
    },
    NegativeCase {
        name: "issue141_repeated_modifier",
        source: r#"
import java.io.*;

class A{
    static static int x;
}

class Main {

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue141_this_before_super",
        source: r#"
import java.io.*;

class A{
    int y;
    A(){
        System.out.println(y);
        super();
    }
}

class Main {

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue141_this_before_this",
        source: r#"
import java.io.*;

class A{
    int y;
    A(){
        int x=this.y;
        this(1);
    }
    A(int a){}
}

class Main {

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue141_this_in_args",
        source: r#"
import java.io.*;

class A{
    int y;
    A(){
        this(y);
    }
    A(int a){}
}

class Main {

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue141_this_passed_super",
        source: r#"
import java.io.*;

class B{
    B(Object o){}
}
class A extends B{
    A(){
        super(this);
    }
}

class Main {

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue141_throws_class",
        source: r#"
import java.io.*;

class A{}
class B{
    void f() throws A{}
}

class Main {

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue141_throws_string",
        source: r#"
import java.io.*;

class Main {

    static void f() throws String{}

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue141_two_access",
        source: r#"
import java.io.*;

class A{
    private public int x;
}

class Main {

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue141_wildcard_add",
        source: r#"
import java.util.*;

import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        List<? extends Number> l=new ArrayList<Integer>();
        l.add(1);

    }

}
"#,
    },
    NegativeCase {
        name: "issue141_wildcard_add_param",
        source: r#"
import java.util.*;

import java.io.*;

class Main {

    static void f(List<? extends Number> l){
        l.add(1);
    }

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue141_wildcard_add_unbounded",
        source: r#"
import java.util.*;

import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        List<?> l=new ArrayList<String>();
        l.add("a");

    }

}
"#,
    },
    NegativeCase {
        name: "issue141_wildcard_set",
        source: r#"
import java.util.*;

import java.io.*;

class Main {

    public static void main(String[] args) throws Exception {

        Set<? extends Number> l=new HashSet<Integer>();
        l.add(1);

    }

}
"#,
    },
    NegativeCase {
        name: "issue145_cmp_assign",
        source: r#"
import java.util.*;

import java.math.*;

interface StrCmp extends Comparator<String> {}

class Main {
    public static void main(String[] args) {
        StrCmp c=(a,b)->0;
        Comparator<Integer> d=c;
    }
}
"#,
    },
    NegativeCase {
        name: "issue145_cmp_badarg",
        source: r#"
import java.util.*;

import java.math.*;

interface StrCmp extends Comparator<String> {}

class Main {
    public static void main(String[] args) {
        StrCmp c=(a,b)->0;
        c.compare(1,2);
    }
}
"#,
    },
    NegativeCase {
        name: "issue145_cmp_down",
        source: r#"
import java.util.*;

import java.math.*;

interface StrCmp extends Comparator<String> {}

class Main {
    public static void main(String[] args) {
        Comparator<String> d=(a,b)->0;
        StrCmp c=d;
    }
}
"#,
    },
    NegativeCase {
        name: "issue145_cmp_noimpl",
        source: r#"
import java.util.*;

import java.math.*;

interface Rank<T> extends Comparator<T> {}

class A implements Rank<String> {}

class Main {
    public static void main(String[] args) {
        System.out.println(new A());
    }
}
"#,
    },
    NegativeCase {
        name: "issue145_cmp_two",
        source: r#"
import java.util.*;

import java.math.*;

interface Rank<T> extends Comparator<T> {
    int other();
}

class Main {
    public static void main(String[] args) {
        Rank<String> c=(a,b)->0;
    }
}
"#,
    },
    NegativeCase {
        name: "issue145_exc_cause",
        source: r#"
import java.math.*;

class Main {
    public static void main(String[] args) {
        Exception e=new Exception();
        Exception c=e.getCause();
    }
}
"#,
    },
    NegativeCase {
        name: "issue145_exc_down",
        source: r#"
import java.math.*;

class Main {
    public static void main(String[] args) {
        Exception e=new Exception();
        RuntimeException r=e;
    }
}
"#,
    },
    NegativeCase {
        name: "issue145_exc_dup",
        source: r#"
import java.math.*;

class Main {
    static void f(RuntimeException e){}
    static void f(RuntimeException x){}
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue145_exc_none",
        source: r#"
import java.math.*;

class Main {
    static void f(RuntimeException e){}
    public static void main(String[] args) {
        f(new Exception());
    }
}
"#,
    },
    NegativeCase {
        name: "issue145_ov_null_amb",
        source: r#"
import java.math.*;

class Main {
    static void f(IllegalArgumentException e){}
    static void f(ArithmeticException e){}
    public static void main(String[] args) {
        f(null);
    }
}
"#,
    },
    NegativeCase {
        name: "issue145_ov_null_amb2",
        source: r#"
import java.math.*;

class Main {
    static void f(String e){}
    static void f(RuntimeException e){}
    public static void main(String[] args) {
        f(null);
    }
}
"#,
    },
    NegativeCase {
        name: "issue145_strictfp_abs",
        source: r#"
import java.math.*;

abstract class A{
    abstract strictfp void f();
}

class Main {
    public static void main(String[] a){
    }
}
"#,
    },
    NegativeCase {
        name: "issue145_strictfp_ctor",
        source: r#"
import java.math.*;

class Main {
    strictfp Main(){}
    public static void main(String[] a){
    }
}
"#,
    },
    NegativeCase {
        name: "issue145_strictfp_field",
        source: r#"
import java.math.*;

class Main {
    strictfp int x;
    public static void main(String[] a){
    }
}
"#,
    },
    NegativeCase {
        name: "issue145_strictfp_id",
        source: r#"
import java.math.*;

class Main {
    public static void main(String[] a){
        int strictfp=1;
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_dia_cmp",
        source: r#"
import java.util.*;

import java.math.*;

class Main {
    public static void main(String[] args) {
        Comparator<String> b=new Comparator<>(){
            public int compare(String a,String c){
                return 0;
            }
            int extra(){
                return 1;
            }
        };
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_dia_new",
        source: r#"
import java.math.*;

interface Box<T>{
    T get();
}

class Main {
    public static void main(String[] args) {
        Box<String> b=new Box<>(){
            public String get(){
                return "a";
            }
            public void extra(){}
        };
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_dia_ovl",
        source: r#"
import java.math.*;

interface Box<T>{
    T get();
}

class Main {
    public static void main(String[] args) {
        Box<String> b=new Box<>(){
            public String get(){
                return "a";
            }
            public String get(int i){
                return "";
            }
        };
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_dia_pkg",
        source: r#"
import java.math.*;

interface Box<T>{
    T get();
}

class Main {
    public static void main(String[] args) {
        Box<String> b=new Box<>(){
            public String get(){
                return "a";
            }
            int extra(){
                return 1;
            }
        };
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_fin_cond",
        source: r#"
import java.math.*;

class Main {
    public static void main(String[] args) {
        final int x;
        int i=0;
        while((i++<2) && ((x=i)>0)){
        }
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_fin_cont",
        source: r#"
import java.math.*;

class Main {
    public static void main(String[] args) {
        final int x;
        int i=0;
        while(i<3){
            i++;
            if(i==1){
                x=1;
                continue;
            }
            break;
        }
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_fin_do",
        source: r#"
import java.math.*;

class Main {
    public static void main(String[] args) {
        final int x;
        int i=0;
        do{
            if(i==1) x=1;
            i++;
        }while(i<3);
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_fin_field",
        source: r#"
import java.math.*;

class A{
    final int x;
    A(){
        for(int i=0;i<2;i++){
            if(i==5) x=1;
        }
    }
}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_fin_for",
        source: r#"
import java.math.*;

class Main {
    public static void main(String[] args) {
        final int x;
        for(int i=0;i<2;i++){
            if(i==1) x=i;
        }
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_fin_foreach",
        source: r#"
import java.math.*;

class Main {
    public static void main(String[] args) {
        final int x;
        for(String s:args){
            if(s.isEmpty()) x=1;
        }
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_fin_label",
        source: r#"
import java.math.*;

class Main {
    public static void main(String[] args) {
        final int x;
        o: for(int i=0;i<2;i++){
            for(int j=0;j<2;j++){
                if(j==1){
                    x=1;
                    continue o;
                }
            }
        }
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_fin_nested",
        source: r#"
import java.math.*;

class Main {
    public static void main(String[] args) {
        final int x;
        for(int i=0;i<2;i++){
            for(int j=0;j<2;j++){
                if(j==1) x=1;
            }
            break;
        }
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_fin_switch",
        source: r#"
import java.math.*;

class Main {
    public static void main(String[] args) {
        final int x;
        for(int i=0;i<3;i++){
            switch(i){
                case 1: x=2;
                break;
                default: break;
            }
        }
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_fin_try",
        source: r#"
import java.math.*;

class Main {
    public static void main(String[] args) {
        final int x;
        for(int i=0;i<2;i++){
            try{
                x=1;
            }finally{
            }
        }
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_fin_twice",
        source: r#"
import java.math.*;

class Main {
    public static void main(String[] args) {
        boolean a=args.length==0;
        final int x;
        if(a) x=1;
        x=2;
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_fin_upd",
        source: r#"
import java.math.*;

class Main {
    public static void main(String[] args) {
        final int x;
        for(int i=0;i<2;x=i){
            i++;
        }
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_fin_while",
        source: r#"
import java.math.*;

class Main {
    public static void main(String[] args) {
        boolean a=args.length==0;
        final int x;
        int i=0;
        while(i<2){
            if(a) x=1;
            i++;
        }
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_ng_actsub",
        source: r#"
import java.math.*;

interface Act<E extends Exception>{
    void run() throws E;
}
interface B extends Act<java.io.IOException>{}

class Main {
    public static void main(String[] args) {
        B b=()->{};
        b.run();
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_ng_dobreak",
        source: r#"
import java.math.*;

class Main {
    public static void main(String[] args) {
        int x;
        int i=0;
        do{
            if(i==1) break;
            x=1;
            i++;
        }while(i<3);
        System.out.println(x);
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_ng_finfield2",
        source: r#"
import java.math.*;

class A{
    final int x;
    A(boolean b){
        if(b) this.x=1;
        x=2;
    }
}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_ng_finfinally",
        source: r#"
import java.math.*;

class Main {
    public static void main(String[] args) {
        final int x;
        try{
            x=1;
        }finally{
            x=2;
        }
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_ng_finlam",
        source: r#"
import java.math.*;

class Main {
    public static void main(String[] args) {
        Runnable r=()->{
            final int q;
            if(args.length==0) q=1;
            q=2;
        };
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_ng_finstatic",
        source: r#"
import java.math.*;

class A{
    static final int X;
    static{
        for(int i=0;i<2;i++) X=i;
    }
}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_ng_finswitch2",
        source: r#"
import java.math.*;

class Main {
    public static void main(String[] args) {
        final int a;
        switch(args.length){
            case 0: a=1;
            case 1: a=2;
            break;
            default: a=3;
        }
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_ng_fintry",
        source: r#"
import java.math.*;

class Main {
    public static void main(String[] args) {
        final int x;
        try{
            x=Integer.parseInt("1");
        }catch(Exception e){
            x=2;
        }
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_ng_fintryloop",
        source: r#"
import java.math.*;

class Main {
    public static void main(String[] args) {
        final int l;
        while(true){
            try{
                l=Integer.parseInt("3");
                break;
            }finally{
                System.out.println("f");
            }
        }
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_ng_lameach",
        source: r#"
import java.util.*;

import java.math.*;

class Main {
    public static void main(String[] args) {
        try{
            List.of(1).forEach(i->{
                Thread.sleep(1);
            });
        }catch(Exception e){}
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_ng_lamrun",
        source: r#"
import java.math.*;

class Main {
    public static void main(String[] args) {
        try{
            Runnable r=()->{
                throw new Exception("x");
            };
            r.run();
        }catch(Exception e){}
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_ng_lamsup",
        source: r#"
import java.util.function.*;

import java.math.*;

class Main {
    public static void main(String[] args) {
        Supplier<String> r=()->{
            throw new Exception("x");
        };
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_ng_lamwrong",
        source: r#"
import java.math.*;

interface Rd{
    int read() throws java.io.IOException;
}

class Main {
    public static void main(String[] args) {
        try{
            Rd r=()->{
                throw new Exception();
            };
        }catch(Exception e){}
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_ng_orelse_my",
        source: r#"
import java.util.*;

import java.math.*;

class My extends Exception{}

class Main {
    public static void main(String[] args) {
        Optional<Integer> e=Optional.empty();
        e.orElseThrow(()->new My());
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_ng_orelse_ref",
        source: r#"
import java.util.*;

import java.math.*;

class Main {
    public static void main(String[] args) {
        Optional<Integer> e=Optional.empty();
        e.orElseThrow(java.io.IOException::new);
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_ng_super",
        source: r#"
import java.math.*;

class A{
    void g() throws java.io.IOException {}
}
class B extends A{
    void h(){
        super.g();
    }
}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_ng_throwcall",
        source: r#"
import java.math.*;

class Main {
    static Exception mk(){
        return new RuntimeException();
    }
    public static void main(String[] args) {
        throw mk();
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_ng_throwcause",
        source: r#"
import java.math.*;

class Main {
    public static void main(String[] args) {
        try{
            int i=1;
        }catch(RuntimeException e){
            throw e.getCause();
        }
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_ng_throwvar",
        source: r#"
import java.math.*;

class Main {
    public static void main(String[] args) {
        Exception e=new RuntimeException("x");
        throw e;
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_ng_wildoffer",
        source: r#"
import java.util.*;

import java.math.*;

class Main {
    static Queue<? extends Number> q(){
        return new LinkedList<Integer>();
    }
    public static void main(String[] args) {
        q().offer(1);
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_pnc_call",
        source: r#"
import java.math.*;

class Outer{
    private static class In{
        static void f(){}
    }
}

class Main {
    public static void main(String[] args) {
        Outer.In.f();
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_pnc_deep",
        source: r#"
import java.math.*;

class Outer{
    static class A{
        private static class B{}
    }
}

class Main {
    public static void main(String[] args) {
        Outer.A.B x=null;
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_pnc_enum",
        source: r#"
import java.math.*;

class Outer{
    private enum E{
        A}
}

class Main {
    public static void main(String[] args) {
        System.out.println(Outer.E.A);
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_pnc_ext",
        source: r#"
import java.math.*;

class Outer{
    private static class In{}
}

class K extends Outer.In{}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_pnc_generic",
        source: r#"
import java.util.*;

import java.math.*;

class Outer{
    private static class In{}
}

class Main {
    public static void main(String[] args) {
        List<Outer.In> l=new ArrayList<>();
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_pnc_iface",
        source: r#"
import java.math.*;

class Outer{
    private interface I{}
}

class K implements Outer.I{}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_pnc_inst",
        source: r#"
import java.math.*;

class Outer{
    private static class In{}
}

class Main {
    public static void main(String[] args) {
        Object o=1;
        System.out.println(o instanceof Outer.In);
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_pnc_new",
        source: r#"
import java.math.*;

class Outer{
    private static class In{}
}

class Main {
    public static void main(String[] args) {
        var x=new Outer.In();
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_pnc_param",
        source: r#"
import java.math.*;

class Outer{
    private static class In{}
}

class Main {
    static void f(Outer.In x){}
    public static void main(String[] a){}
}
"#,
    },
    NegativeCase {
        name: "issue146_pnc_rec",
        source: r#"
import java.math.*;

class Outer{
    private record R(int a){}
}

class Main {
    public static void main(String[] args) {
        System.out.println(new Outer.R(1));
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_pnc_static",
        source: r#"
import java.math.*;

class Outer{
    private static class In{
        static int V=1;
    }
}

class Main {
    public static void main(String[] args) {
        System.out.println(Outer.In.V);
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_pnc_type",
        source: r#"
import java.math.*;

class Outer{
    private static class In{}
}

class Main {
    public static void main(String[] args) {
        Outer.In x=null;
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_thr_act",
        source: r#"
import java.math.*;

class X{
    static <E extends Exception> void f(E e) throws E {
        throw e;
    }
    static <E extends Exception> void g() throws E {}
    <E extends Throwable> void h(E e) throws E {
        throw e;
    }
}

interface Act<E extends Exception>{
    void run() throws E;
}

class R{
    static <E extends Exception> void ex(Act<E> a) throws E {
        a.run();
    }
}

class Main {
    public static void main(String[] args) {
        Act<Exception> a=()->{};
        a.run();
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_thr_act2",
        source: r#"
import java.math.*;

class X{
    static <E extends Exception> void f(E e) throws E {
        throw e;
    }
    static <E extends Exception> void g() throws E {}
    <E extends Throwable> void h(E e) throws E {
        throw e;
    }
}

interface Act<E extends Exception>{
    void run() throws E;
}

class R{
    static <E extends Exception> void ex(Act<E> a) throws E {
        a.run();
    }
}

class Main {
    public static void main(String[] args) {
        Act<java.io.IOException> a=()->{
            throw new java.io.IOException("q");
        };
        R.ex(a);
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_thr_chk",
        source: r#"
import java.math.*;

class X{
    static <E extends Exception> void f(E e) throws E {
        throw e;
    }
    static <E extends Exception> void g() throws E {}
    <E extends Throwable> void h(E e) throws E {
        throw e;
    }
}

interface Act<E extends Exception>{
    void run() throws E;
}

class R{
    static <E extends Exception> void ex(Act<E> a) throws E {
        a.run();
    }
}

class Main {
    public static void main(String[] args) {
        X.f(new Exception("a"));
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_thr_in",
        source: r#"
import java.math.*;

class Y<E extends Exception>{
    void a() throws E {}
    void b(){
        a();
    }
}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_thr_inst",
        source: r#"
import java.math.*;

class X{
    static <E extends Exception> void f(E e) throws E {
        throw e;
    }
    static <E extends Exception> void g() throws E {}
    <E extends Throwable> void h(E e) throws E {
        throw e;
    }
}

interface Act<E extends Exception>{
    void run() throws E;
}

class R{
    static <E extends Exception> void ex(Act<E> a) throws E {
        a.run();
    }
}

class Main {
    public static void main(String[] args) {
        new X().h(new Throwable());
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_thr_io",
        source: r#"
import java.math.*;

class X{
    static <E extends Exception> void f(E e) throws E {
        throw e;
    }
    static <E extends Exception> void g() throws E {}
    <E extends Throwable> void h(E e) throws E {
        throw e;
    }
}

interface Act<E extends Exception>{
    void run() throws E;
}

class R{
    static <E extends Exception> void ex(Act<E> a) throws E {
        a.run();
    }
}

class Main {
    public static void main(String[] args) {
        X.f(new java.io.IOException("a"));
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_thr_lam",
        source: r#"
import java.math.*;

class X{
    static <E extends Exception> void f(E e) throws E {
        throw e;
    }
    static <E extends Exception> void g() throws E {}
    <E extends Throwable> void h(E e) throws E {
        throw e;
    }
}

interface Act<E extends Exception>{
    void run() throws E;
}

class R{
    static <E extends Exception> void ex(Act<E> a) throws E {
        a.run();
    }
}

class Main {
    public static void main(String[] args) {
        R.ex(()->{
            throw new Exception("x");
        });
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_thr_orelse",
        source: r#"
import java.util.*;

import java.math.*;

class Main {
    public static void main(String[] args) {
        Optional<String> o=Optional.of("v");
        System.out.println(o.orElseThrow(()->new Exception("n")));
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_thr_var",
        source: r#"
import java.math.*;

class X{
    static <E extends Exception> void f(E e) throws E {
        throw e;
    }
    static <E extends Exception> void g() throws E {}
    <E extends Throwable> void h(E e) throws E {
        throw e;
    }
}

interface Act<E extends Exception>{
    void run() throws E;
}

class R{
    static <E extends Exception> void ex(Act<E> a) throws E {
        a.run();
    }
}

class Main {
    public static void main(String[] args) {
        Exception e=new RuntimeException();
        X.f(e);
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_wild_field",
        source: r#"
import java.util.*;

import java.math.*;

class H{
    List<? extends Number> l=new ArrayList<Integer>();
}

class Main {
    public static void main(String[] a){
        new H().l.add(1);
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_wild_map",
        source: r#"
import java.util.*;

import java.math.*;

class Main {
    static Map<String,? extends Number> l=new HashMap<String,Integer>();
    public static void main(String[] a){
        l.put("a",1);
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_wild_ret",
        source: r#"
import java.util.*;

import java.math.*;

class Main {
    static List<? extends Number> g(){
        return new ArrayList<Integer>();
    }
    public static void main(String[] a){
        g().add(1);
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_wild_set",
        source: r#"
import java.util.*;

import java.math.*;

class Main {
    static List<? extends Number> g(){
        return new ArrayList<Integer>();
    }
    public static void main(String[] a){
        g().set(0,1);
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_wild_this",
        source: r#"
import java.util.*;

import java.math.*;

class Main {
    static List<? extends Number> l=new ArrayList<Integer>();
    public static void main(String[] a){
        l.add(1);
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_wild_unb",
        source: r#"
import java.util.*;

import java.math.*;

class Main {
    List<?> l=new ArrayList<Integer>();
    void f(){
        this.l.add("a");
    }
    public static void main(String[] a){
    }
}
"#,
    },
    NegativeCase {
        name: "issue146_wild_var",
        source: r#"
import java.util.*;

import java.math.*;

class Main {
    static List<? extends Number> g(){
        return new ArrayList<Integer>();
    }
    public static void main(String[] a){
        var v=g();
        v.add(1);
    }
}
"#,
    },
    NegativeCase {
        name: "issue149_values_get",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        Map<String,Integer> m=new HashMap<>();
        m.put("a",1);
        System.out.println(m.values().get(0));
    }
}
"#,
    },
    NegativeCase {
        name: "issue149_values_list",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        Map<String,Integer> m=new HashMap<>();
        List<Integer> l=m.values();
    }
}
"#,
    },
    NegativeCase {
        name: "issue149_values_set",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        Map<String,Integer> m=new HashMap<>();
        Set<Integer> l=m.values();
    }
}
"#,
    },
    NegativeCase {
        name: "issue150_ac_arg",
        source: r#"
import java.io.*;

import java.time.temporal.*;

import java.math.*;

import java.time.*;

class Main {
    static void use(AutoCloseable a){}
    public static void main(String[] args) {
        use(1);
    }
}
"#,
    },
    NegativeCase {
        name: "issue150_ac_no",
        source: r#"
import java.io.*;

import java.time.temporal.*;

import java.math.*;

import java.time.*;

class R implements AutoCloseable{
}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue150_ac_res",
        source: r#"
import java.io.*;

import java.time.temporal.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        String s="a";
        try(s){}
    }
}
"#,
    },
    NegativeCase {
        name: "issue150_ac_ty",
        source: r#"
import java.io.*;

import java.time.temporal.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        AutoCloseable a="x";
    }
}
"#,
    },
    NegativeCase {
        name: "issue150_ac_unc",
        source: r#"
import java.io.*;

import java.time.temporal.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        AutoCloseable a=()->{};
        a.close();
    }
}
"#,
    },
    NegativeCase {
        name: "issue150_ac_unc2",
        source: r#"
import java.io.*;

import java.time.temporal.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        AutoCloseable a=()->{};
        try(a){}
    }
}
"#,
    },
    NegativeCase {
        name: "issue150_ac_weak",
        source: r#"
import java.io.*;

import java.time.temporal.*;

import java.math.*;

import java.time.*;

class R implements AutoCloseable{
    void close(){}
}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue150_arr_s",
        source: r#"
import java.io.*;

import java.time.temporal.*;

import java.util.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        int s=Arrays.stream(new int[][]{{1}}).mapToInt(r->r).sum();
    }
}
"#,
    },
    NegativeCase {
        name: "issue150_concat0",
        source: r#"
import java.io.*;

import java.time.temporal.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        String s="a".concat();
    }
}
"#,
    },
    NegativeCase {
        name: "issue150_dr_ty",
        source: r#"
import java.io.*;

import java.time.temporal.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        BigInteger q=BigInteger.TEN.divideAndRemainder(BigInteger.ONE);
    }
}
"#,
    },
    NegativeCase {
        name: "issue150_gp",
        source: r#"
import java.io.*;

import java.time.temporal.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        int x=System.getProperty("a");
    }
}
"#,
    },
    NegativeCase {
        name: "issue150_mc_ty",
        source: r#"
import java.io.*;

import java.time.temporal.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        BigDecimal a=BigDecimal.ONE;
        String s=a.round(new MathContext(2));
    }
}
"#,
    },
    NegativeCase {
        name: "issue150_mr_ar",
        source: r#"
import java.io.*;

import java.time.temporal.*;

import java.util.function.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        Supplier<String> s="abc"::concat;
    }
}
"#,
    },
    NegativeCase {
        name: "issue150_mr_no",
        source: r#"
import java.io.*;

import java.time.temporal.*;

import java.util.function.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        Supplier<Integer> s="abc"::foo;
    }
}
"#,
    },
    NegativeCase {
        name: "issue150_mr_ty",
        source: r#"
import java.io.*;

import java.time.temporal.*;

import java.util.function.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        Supplier<Integer> s="abc"::toUpperCase;
    }
}
"#,
    },
    NegativeCase {
        name: "issue150_ty_emp",
        source: r#"
import java.io.*;

import java.time.temporal.*;

import java.util.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        Optional<Integer> o=Optional.<String>empty();
    }
}
"#,
    },
    NegativeCase {
        name: "issue150_with_ty",
        source: r#"
import java.io.*;

import java.time.temporal.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        LocalDate d=LocalDate.now().with("x");
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_arr",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        List<String>[] a=new List<String>[2];
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_arr2",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        Map<String,Integer>[] a=new HashMap<String,Integer>[2];
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_arr3",
        source: r#"
import java.math.*;

import java.time.*;

class Box<T>{}

class Main {
    public static void main(String[] args) {
        Object a=new Box<String>[2];
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_arr4",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        List<String>[] a=new List<>[2];
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_cmpc",
        source: r#"
import java.math.*;

import java.time.*;

class A{}
class B{}

class Main {
    public static void main(String[] args) {
        if(new A()!=new B()){}
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_cmpe",
        source: r#"
import java.math.*;

import java.time.*;

enum E{
    A}
enum F{
    A}

class Main {
    public static void main(String[] args) {
        if(E.A==F.A){}
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_cmps",
        source: r#"
import java.math.*;

import java.time.*;

class A{}

class Main {
    public static void main(String[] args) {
        if(new A()=="a"){}
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_d_cls",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        if(true) class A{}
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_d_do",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        do int x=1;
        while(true);
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_d_each",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        for(int i:new int[1]) int x=i;
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_d_else",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        if(true);
        else int x;
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_d_for",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        for(;;) String s;
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_d_if",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        if(true) int x=1;
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_d_while",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        while(true) int x=1;
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_enprot",
        source: r#"
import java.math.*;

import java.time.*;

enum E{
    A;
    protected E(){}
}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_enpub",
        source: r#"
import java.math.*;

import java.time.*;

enum E{
    A;
    public E(){}
}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_enumbl",
        source: r#"
import java.math.*;

import java.time.*;

enum E{
    A,B(1);
    final int v;
    E(){
    }
    E(int v){
        this.v=v;
    }
}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_enumct",
        source: r#"
import java.math.*;

import java.time.*;

enum E{
    A("x");
    E(int a){}
    E(int a,int b){}
}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_fi0",
        source: r#"
import java.util.function.*;

import java.math.*;

import java.time.*;

@FunctionalInterface interface I{}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_fi2",
        source: r#"
import java.util.function.*;

import java.math.*;

import java.time.*;

@FunctionalInterface interface I{
    void f();
    void g();
}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_fic",
        source: r#"
import java.util.function.*;

import java.math.*;

import java.time.*;

@FunctionalInterface class I{}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_fid",
        source: r#"
import java.util.function.*;

import java.math.*;

import java.time.*;

@FunctionalInterface interface I{
    default void f(){}
    boolean equals(Object o);
}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_fiin",
        source: r#"
import java.util.function.*;

import java.math.*;

import java.time.*;

interface J{
    void a();
}
@FunctionalInterface interface I extends J{
    void b();
}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_fim",
        source: r#"
import java.util.function.*;

import java.math.*;

import java.time.*;

class I{
    @FunctionalInterface void f(){}
}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_gexc",
        source: r#"
import java.math.*;

import java.time.*;

class A<T> extends Exception{}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_gexc2",
        source: r#"
import java.math.*;

import java.time.*;

class B extends RuntimeException{}
class A<T> extends B{}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_idef",
        source: r#"
import java.math.*;

import java.time.*;

interface I{
    default void f();
}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_impl",
        source: r#"
import java.math.*;

import java.time.*;

interface I{}
class A implements I,I{}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_impl2",
        source: r#"
import java.math.*;

import java.time.*;

interface I{}
interface A extends I,I{}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_impl3",
        source: r#"
import java.math.*;

import java.time.*;

class A implements Runnable,Runnable{
    public void run(){}
}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_ipriv",
        source: r#"
import java.math.*;

import java.time.*;

interface I{
    private void f();
}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_istat",
        source: r#"
import java.math.*;

import java.time.*;

interface I{
    static void f();
}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_lam",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        int x=()->1;
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_lam2",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        String s=()->"a";
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_lam3",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        Runnable[] r=()->{};
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_lam4",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        boolean b=String::isEmpty;
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_mc",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        try{
            throw new RuntimeException();
        }catch(IllegalStateException|IllegalArgumentException e){
            e=null;
        }
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_mix",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        switch(1){
            case 1: break;
            case 2->{}
        }
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_mix2",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        int i=switch(1){
            case 1->2;
            default: yield 3;
        };
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_mixl",
        source: r#"
import java.util.function.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        BiFunction<Integer,Integer,Integer> f=(int a,b)->1;
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_mixl2",
        source: r#"
import java.util.function.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        BiFunction<Integer,Integer,Integer> f=(a,Integer b)->1;
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_mixl3",
        source: r#"
import java.util.function.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        BiFunction<Integer,Integer,Integer> f=(var a,b)->1;
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_mixl4",
        source: r#"
import java.util.function.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        BiFunction<Integer,Integer,Integer> f=(var a,Integer b)->1;
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_rec_accbox",
        source: r#"
import java.math.*;

import java.time.*;

record R(int a){
    public Integer a(){
        return 1;
    }
}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_rec_accpriv",
        source: r#"
import java.math.*;

import java.time.*;

record R(int a){
    int a(){
        return 1;
    }
}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_rec_accst",
        source: r#"
import java.math.*;

import java.time.*;

record R(int a){
    public static int a(){
        return 1;
    }
}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_rec_accthr",
        source: r#"
import java.math.*;

import java.time.*;

record R(int a){
    public int a() throws Exception{
        return 1;
    }
}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_rec_accty",
        source: r#"
import java.math.*;

import java.time.*;

record R(int a){
    public long a(){
        return 1;
    }
}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_rec_canthis",
        source: r#"
import java.math.*;

import java.time.*;

record R(int a){
    R(int a){
        this();
    }
    R(){
        this(1);
    }
}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_rec_compact",
        source: r#"
import java.math.*;

import java.time.*;

record R(int a){
    R{
        this.a=a;
    }
}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_rec_compret",
        source: r#"
import java.math.*;

import java.time.*;

record R(int a){
    R{
        return;
    }
}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_rec_compret2",
        source: r#"
import java.math.*;

import java.time.*;

record R(int a){
    R{
        if(a>0) return;
    }
}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_rec_ctor",
        source: r#"
import java.math.*;

import java.time.*;

record R(int a){
    R(int a){}
}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_rec_ctor2",
        source: r#"
import java.math.*;

import java.time.*;

record R(int a,int b){
    R(int a,int b){
        this.a=a;
    }
}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_rec_ctor3",
        source: r#"
import java.math.*;

import java.time.*;

record R(int a){
    R(int b){
        this.a=b;
    }
}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_rec_ctor4",
        source: r#"
import java.math.*;

import java.time.*;

record R(int a){
    R(String s){
    }
}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_rec_ctorthr",
        source: r#"
import java.math.*;

import java.time.*;

record R(int a){
    R(int a) throws Exception{
        this.a=a;
    }
}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_rec_ifas",
        source: r#"
import java.math.*;

import java.time.*;

record R(int a){
    R(int a){
        if(a>0) this.a=a;
    }
}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_rec_priv",
        source: r#"
import java.math.*;

import java.time.*;

record R(int a){
    private R{
    }
}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_rec_pub",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    public record R(int a){
        R{
        }
    }
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_rec_pub2",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    public record R(int a){
        R(int a){
            this.a=a;
        }
    }
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_rec_twice",
        source: r#"
import java.math.*;

import java.time.*;

record R(int a){
    R(int a){
        this.a=a;
        this.a=2;
    }
}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_rp",
        source: r#"
import java.math.*;

import java.time.*;

record R(int a){}

class Main {
    public static void main(String[] args) {
        Object o=1;
        if(o instanceof R(String a)){}
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_rp2",
        source: r#"
import java.math.*;

import java.time.*;

record R(String a){}

class Main {
    public static void main(String[] args) {
        R r=new R("a");
        switch(r){
            case R(Integer a)->{}
            default->{}
        }
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_rp3",
        source: r#"
import java.math.*;

import java.time.*;

record R(int a){}

class Main {
    public static void main(String[] args) {
        R r=new R(1);
        if(r instanceof R(long a)){}
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_sealc",
        source: r#"
import java.math.*;

import java.time.*;

sealed class S{}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_seali",
        source: r#"
import java.math.*;

import java.time.*;

sealed interface S permits B{}
sealed interface A extends S{}
final class B implements A{}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_sealn",
        source: r#"
import java.math.*;

import java.time.*;

sealed interface S{}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_sealns",
        source: r#"
import java.math.*;

import java.time.*;

non-sealed class A{}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_sealns2",
        source: r#"
import java.math.*;

import java.time.*;

interface I{}
non-sealed class A implements I{}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_sealp",
        source: r#"
import java.math.*;

import java.time.*;

sealed interface S permits A{}
final class A{}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_sealx",
        source: r#"
import java.math.*;

import java.time.*;

sealed interface S permits Zed{}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_sw_arrow",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        switch(1){
            case 1->int x=1;
            default->{}
        }
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_sw_arrow2",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        switch(1){
            case 1->return;
            default->{}
        }
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_sw_ft",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        Object o=1;
        switch(o){
            case String s: System.out.println();
            case Integer i: break;
            default: }
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_sw_ft2",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        Object o=1;
        switch(o){
            case String s: case Integer i: break;
            default: }
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_sw_ft3",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        Object o=1;
        switch(o){
            case String s: default: System.out.println();
        }
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_sw_null",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        switch(1){
            case null->{}
            default->{}
        }
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_sw_null2",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        int k=1;
        String s=switch(k){
            case null->"a";
            default->"b";
        };
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_sw_ret",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        int x=switch(1){
            case 1->{
                return;
            }
            default->1;
        };
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_sw_ret2",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        int x=switch(1){
            case 1: for(;;){
                return;
            }
            default: yield 1;
        };
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_sync",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        synchronized(1){}
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_sync2",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        int x=1;
        synchronized(x){}
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_sync3",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        synchronized(null){}
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_tcls",
        source: r#"
import java.math.*;

import java.time.*;

class A<T>{
    Object f(){
        return T.class;
    }
}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_tinst",
        source: r#"
import java.math.*;

import java.time.*;

class A<T>{
    boolean f(Object o){
        return o instanceof T;
    }
}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_tinst2",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    static <T> boolean f(Object o){
        return o instanceof T t;
    }
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_twr",
        source: r#"
import java.math.*;

import java.time.*;

class R implements AutoCloseable{
    public void close(){}
}

class Main {
    public static void main(String[] args) {
        try(R r=new R()){
            r=null;
        }
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_us",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        int x=1_;
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_us2",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        int x=0x_1;
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_us3",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        double x=1_.5;
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_us4",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        double x=1._5;
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_us5",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        long x=1_L;
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_us6",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        int x=0b1_;
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_us7",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        double x=1e_5;
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_var2",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        var a=1,b=2;
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_var3",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        for(var i=0,j=1;i<j;i++){}
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_wild",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        List<?> l=new ArrayList<?>();
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_wild2",
        source: r#"
import java.math.*;

import java.time.*;

class Box<T>{}

class Main {
    public static void main(String[] args) {
        Object o=new Box<? extends Number>();
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_wild3",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        Map<String,?> l=new HashMap<String,?>();
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_yield_l",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        int x=switch(1){
            default->{
                Runnable r=()->{
                    yield 1;
                };
                yield 2;
            }
        };
    }
}
"#,
    },
    NegativeCase {
        name: "issue151_yield_o",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        yield 1;
    }
}
"#,
    },
    NegativeCase {
        name: "issue155_dow",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        DayOfWeek2 d=null;
    }
}
"#,
    },
    NegativeCase {
        name: "issue155_exw",
        source: r#"
import java.math.*;

import java.time.*;

class A extends Exception{
    String getMessage(){
        return "";
    }
}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue155_exw2",
        source: r#"
import java.math.*;

import java.time.*;

class A extends Exception{
    public String getMessage() throws java.io.IOException{
        return "";
    }
}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue155_hnd",
        source: r#"
import java.util.logging.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        Handler h=new Handler(){
            public void publish(LogRecord r){}
        };
    }
}
"#,
    },
    NegativeCase {
        name: "issue155_isi",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        int x=String.class.isInstance("a");
    }
}
"#,
    },
    NegativeCase {
        name: "issue155_kw1",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        int sealed=1;
        int sealed=2;
    }
}
"#,
    },
    NegativeCase {
        name: "issue155_kw2",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        record Q{}
    }
}
"#,
    },
    NegativeCase {
        name: "issue155_lg",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        Logger l=null;
    }
}
"#,
    },
    NegativeCase {
        name: "issue155_lg2",
        source: r#"
import java.util.logging.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        Logger l=new Logger("x");
    }
}
"#,
    },
    NegativeCase {
        name: "issue155_lg3",
        source: r#"
import java.util.logging.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        Logger.getLogger("x").info(1);
    }
}
"#,
    },
    NegativeCase {
        name: "issue155_mr1",
        source: r#"
import java.util.function.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        Function<Integer,StringBuilder> f=StringBuilder::foo;
    }
}
"#,
    },
    NegativeCase {
        name: "issue155_mr2",
        source: r#"
import java.util.stream.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        Stream.of("a").mapToLong(Integer::longValue).sum();
    }
}
"#,
    },
    NegativeCase {
        name: "issue155_mr3",
        source: r#"
import java.util.*;

import java.util.function.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        Function<Map.Entry<String,Long>,String> f=Map.Entry<String,Long>::getValue;
    }
}
"#,
    },
    NegativeCase {
        name: "issue155_pst2",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

class A{
    @Override public void printStackTrace(){}
}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue155_pst3",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

class A extends Exception{
    @Override void printStackTrace(){}
}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue157_assign",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        StringBuffer s="a";
    }
}
"#,
    },
    NegativeCase {
        name: "issue157_nomethod",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        new StringBuffer("a").foo();
    }
}
"#,
    },
    NegativeCase {
        name: "issue157_ownno",
        source: r#"
import java.math.*;

import java.time.*;

class StringBuffer{
    int n;
    StringBuffer(int n){
        this.n=n;
    }
}

class Main {
    public static void main(String[] args) {
        StringBuffer s=new StringBuffer("a");
    }
}
"#,
    },
    NegativeCase {
        name: "issue157_plus",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        StringBuffer s=new StringBuffer();
        s+="a";
    }
}
"#,
    },
    NegativeCase {
        name: "issue157_tostr",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        String t=new StringBuffer("a");
    }
}
"#,
    },
    NegativeCase {
        name: "issue157_uninit",
        source: r#"
import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        StringBuffer s;
        s.append(1);
    }
}
"#,
    },
    NegativeCase {
        name: "issue162_boolfirst",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        new BitSet().set(true,1);
    }
}
"#,
    },
    NegativeCase {
        name: "issue162_clr",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        new BitSet().clear(1,true);
    }
}
"#,
    },
    NegativeCase {
        name: "issue162_getret",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        boolean x=new BitSet().get(1,2);
    }
}
"#,
    },
    NegativeCase {
        name: "issue162_noarg",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        new BitSet().set();
    }
}
"#,
    },
    NegativeCase {
        name: "issue162_setint",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        new BitSet().set(1,2,3);
    }
}
"#,
    },
    NegativeCase {
        name: "issue162_str",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        new BitSet().set("a");
    }
}
"#,
    },
    NegativeCase {
        name: "issue162_three",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

class Main {
    public static void main(String[] args) {
        new BitSet().flip(1,2,3);
    }
}
"#,
    },
    NegativeCase {
        name: "issue166_abstract",
        source: r#"
import java.util.logging.*;

void main() {
    Handler h = new Handler();
}
"#,
    },
    NegativeCase {
        name: "issue166_inner",
        source: r#"
class A {}

static void f() {
    new A();
}

void main() {
    f();
}
"#,
    },
    NegativeCase {
        name: "issue166_level",
        source: r#"
import java.util.logging.*;

void main() {
    Level l = new Level();
}
"#,
    },
    NegativeCase {
        name: "issue166_noimport",
        source: r#"
void main() {
    Logger l = Logger.getLogger("a");
}
"#,
    },
    NegativeCase {
        name: "issue169_inner_static_new",
        source: r#"
class Main {

    class C {
        int f() {
            return 1;
        }
    }

    public static void main(String[] args) {
        System.out.println(new C().f());
    }

}
"#,
    },
    NegativeCase {
        name: "issue169_prim_null",
        source: r#"
class Main {

    int n = null;

    public static void main(String[] args) {
    }

}
"#,
    },
    NegativeCase {
        name: "issue169_prim_null_assign",
        source: r#"
class Main {

    static class P {
        int a;
    }

    public static void main(String[] args) {
        new P().a = null;
    }

}
"#,
    },
    NegativeCase {
        name: "issue169_prim_null_static",
        source: r#"
class Main {

    static boolean b = null;

    public static void main(String[] args) {
    }

}
"#,
    },
    NegativeCase {
        name: "issue171_cast_bound",
        source: r#"
class Main {

    static <T extends Number> T f() {
        return (T) "a";
    }

    public static void main(String[] args) {
    }

}
"#,
    },
    NegativeCase {
        name: "issue171_cast_int",
        source: r#"
class Main {

    static <T> T f() {
        return (T) 5;
    }

    public static void main(String[] args) {
    }

}
"#,
    },
    NegativeCase {
        name: "issue171_dup_app",
        source: r#"
class App {
    public static void main(String[] a) {}
}

class App {
    public static void main(String[] a) {}
}

class Main {
    public static void main(String[] a) {}
}
"#,
    },
    NegativeCase {
        name: "issue171_dup_compact",
        source: r#"
class A {}

class A {}

void main() {}
"#,
    },
    NegativeCase {
        name: "issue171_dup_kind",
        source: r#"
record A(int x) {}

enum A {
    B }

class Main {
    public static void main(String[] a) {}
}
"#,
    },
    NegativeCase {
        name: "issue171_dup_main",
        source: r#"
class Main {
    public static void main(String a) {}
}

class Main {
    public static void main(String[] a) {}
}
"#,
    },
    NegativeCase {
        name: "issue171_local_functional",
        source: r#"
import java.util.function.*;

class Main {

    public static void main(String[] args) {

        @FunctionalInterface interface C {
            int f();
            int g();
        }

    }

}
"#,
    },
    NegativeCase {
        name: "issue171_private_other",
        source: r#"
class A {
    private int x;
    class I {
        private int y;
    }
}

class Main {
    public static void main(String[] a) {
        System.out.println(new A().x);
    }
}
"#,
    },
    NegativeCase {
        name: "issue171_private_other_local",
        source: r#"
class A {
    private int x;
}

class Main {
    public static void main(String[] a) {
        class L {
            int f() {
                return new A().x;
            }
        }
        System.out.println(new L().f());
    }
}
"#,
    },
    NegativeCase {
        name: "issue171_top_private",
        source: r#"
private class Dog {}

class Main {
    public static void main(String[] a) {}
}
"#,
    },
    NegativeCase {
        name: "issue171_top_private_record",
        source: r#"
private record Dog(int x) {}

class Main {
    public static void main(String[] a) {}
}
"#,
    },
    NegativeCase {
        name: "issue171_top_protected",
        source: r#"
protected interface Dog {}

class Main {
    public static void main(String[] a) {}
}
"#,
    },
    NegativeCase {
        name: "issue171_top_static",
        source: r#"
static class Dog {}

class Main {
    public static void main(String[] a) {}
}
"#,
    },
    NegativeCase {
        name: "issue173_call_main_args",
        source: r#"
class App {
    public static void main(String[] a) {}
}

class Main {
    public static void main(String[] a) {
        App.main(1);
    }
}
"#,
    },
    NegativeCase {
        name: "issue173_call_main_body_error",
        source: r#"
class App {
    public static void main(String[] a) {
        int x = "s";
    }
}

class Main {
    public static void main(String[] a) {
        App.main(a);
    }
}
"#,
    },
    NegativeCase {
        name: "issue173_call_main_missing",
        source: r#"
class App {
    static void run() {}
}

class Main {
    public static void main(String[] a) {
        App.main(a);
    }
}
"#,
    },
    NegativeCase {
        name: "issue173_nested_dup",
        source: r#"
class A {
    static class Node {}
    static class Node {}
}

class B {
    static class Node {}
}

class Main {
    public static void main(String[] a) {}
}
"#,
    },
    NegativeCase {
        name: "issue173_nested_mixed",
        source: r#"
class A {
    static class Node {}
    static Node f() {
        return new Node();
    }
}

class B {
    static class Node {}
}

class Main {
    public static void main(String[] a) {
        B.Node n = A.f();
    }
}
"#,
    },
    NegativeCase {
        name: "issue173_nested_out_of_scope",
        source: r#"
class A {
    static class Node {}
}

class B {
    static class Node {}
}

class Main {
    public static void main(String[] a) {
        Node n = null;
    }
}
"#,
    },
    NegativeCase {
        name: "issue173_nested_private",
        source: r#"
class A {
    private static class Node {}
}

class B {
    static class Node {}
}

class Main {
    public static void main(String[] a) {
        new A.Node();
    }
}
"#,
    },
    NegativeCase {
        name: "issue173_var_iterator_method",
        source: r#"
import java.util.*;

class Main {

    public static void main(String[] args) {

        var it = List.of(1).iterator();
        it.next().length();

    }

}
"#,
    },
    NegativeCase {
        name: "issue173_var_iterator_type",
        source: r#"
import java.util.*;

class Main {

    public static void main(String[] args) {

        var it = List.of("a").iterator();
        int x = it.next();

    }

}
"#,
    },
    NegativeCase {
        name: "issue178_enum_private",
        source: r#"
enum E {
    A;
    private int f() {
        return 1;
    }
}

class Main {
    public static void main(String[] a) {
        E.A.f();
    }
}
"#,
    },
    NegativeCase {
        name: "issue178_instance_from_class_name",
        source: r#"
class T {
    void f(int a) {}
    static void f(String s) {}
}

class Main {
    public static void main(String[] a) {
        T.f(1);
    }
}
"#,
    },
    NegativeCase {
        name: "issue178_instance_from_static",
        source: r#"
class Main {
    void f(int a) {}
    static void f(String s) {}

    public static void main(String[] a) {
        f(1);
    }
}
"#,
    },
    NegativeCase {
        name: "issue178_no_match",
        source: r#"
class T {
    void f(int a) {}
    static void f(String s) {}
    void g() {
        f(true);
    }
}

class Main {
    public static void main(String[] a) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue178_private_hidden",
        source: r#"
class T {
    public void f(int a) {}
    private void f(String s) {}
}

class Main {
    public static void main(String[] a) {
        new T().f("x");
    }
}
"#,
    },
    NegativeCase {
        name: "issue178_private_only",
        source: r#"
class T {
    private void f(int a) {}
    private static void f(String s) {}
}

class Main {
    public static void main(String[] a) {
        new T().f(1);
    }
}
"#,
    },
    NegativeCase {
        name: "issue178_private_static_hidden",
        source: r#"
class T {
    public void f(int a) {}
    private static void f(String s) {}
}

class Main {
    public static void main(String[] a) {
        new T().f("x");
    }
}
"#,
    },
    NegativeCase {
        name: "issue178_same_params",
        source: r#"
class T {
    void f(int a) {}
    static void f(int b) {}
}

class Main {
    public static void main(String[] a) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue181_bound_missing_one",
        source: r#"
abstract class Animal {
    private final String name;
    Animal(String name) {
        this.name = name;
    }
    String name() {
        return name;
    }
    abstract String cry();
}

class Dog extends Animal {
    Dog(String n) {
        super(n);
    }
    String cry() {
        return "wan";
    }
}

class Cat extends Animal {
    Cat(String n) {
        super(n);
    }
    String cry() {
        return "nya";
    }
}

interface Walker {
    int legs();
}

class Stable<T extends Animal & Walker> {
}

class Main {
    public static void main(String[] args) {
        Stable<Dog> s = new Stable<>();
    }
}
"#,
    },
    NegativeCase {
        name: "issue181_method_bound",
        source: r#"
abstract class Animal {
    private final String name;
    Animal(String name) {
        this.name = name;
    }
    String name() {
        return name;
    }
    abstract String cry();
}

class Dog extends Animal {
    Dog(String n) {
        super(n);
    }
    String cry() {
        return "wan";
    }
}

class Cat extends Animal {
    Cat(String n) {
        super(n);
    }
    String cry() {
        return "nya";
    }
}

interface Walker {
    int legs();
}

class Main {
    static <T extends Animal & Walker> void show(T t) {
    }
    public static void main(String[] args) {
        show(new Dog("d"));
    }
}
"#,
    },
    NegativeCase {
        name: "issue181_unknown_member",
        source: r#"
abstract class Animal {
    private final String name;
    Animal(String name) {
        this.name = name;
    }
    String name() {
        return name;
    }
    abstract String cry();
}

class Dog extends Animal {
    Dog(String n) {
        super(n);
    }
    String cry() {
        return "wan";
    }
}

class Cat extends Animal {
    Cat(String n) {
        super(n);
    }
    String cry() {
        return "nya";
    }
}

interface Walker {
    int legs();
}

class Stable<T extends Animal & Walker> {
    void f(T t) {
        t.fly();
    }
}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue181_weaker_access",
        source: r#"
abstract class Animal {
    private final String name;
    Animal(String name) {
        this.name = name;
    }
    String name() {
        return name;
    }
    abstract String cry();
}

class Dog extends Animal {
    Dog(String n) {
        super(n);
    }
    String cry() {
        return "wan";
    }
}

class Cat extends Animal {
    Cat(String n) {
        super(n);
    }
    String cry() {
        return "nya";
    }
}

interface Shelter<T extends Animal> {
    void add(T a);
}

class DogShelter implements Shelter<Dog> {
    void add(Dog d) {
    }
}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue181_wrong_arg",
        source: r#"
abstract class Animal {
    private final String name;
    Animal(String name) {
        this.name = name;
    }
    String name() {
        return name;
    }
    abstract String cry();
}

class Dog extends Animal {
    Dog(String n) {
        super(n);
    }
    String cry() {
        return "wan";
    }
}

class Cat extends Animal {
    Cat(String n) {
        super(n);
    }
    String cry() {
        return "nya";
    }
}

interface Shelter<T extends Animal> {
    void add(T a);
}

class DogShelter implements Shelter<Dog> {
    public void add(Dog d) {
    }
}

class Main {
    public static void main(String[] args) {
        Shelter<Dog> s = new DogShelter();
        s.add(new Cat("c"));
    }
}
"#,
    },
    NegativeCase {
        name: "issue181_wrong_override",
        source: r#"
abstract class Animal {
    private final String name;
    Animal(String name) {
        this.name = name;
    }
    String name() {
        return name;
    }
    abstract String cry();
}

class Dog extends Animal {
    Dog(String n) {
        super(n);
    }
    String cry() {
        return "wan";
    }
}

class Cat extends Animal {
    Cat(String n) {
        super(n);
    }
    String cry() {
        return "nya";
    }
}

interface Shelter<T extends Animal> {
    void add(T a);
}

class DogShelter implements Shelter<Dog> {
    public void add(Dog d) {
    }
    @Override public void add(Cat c) {
    }
}

class Main {
    public static void main(String[] args) {
    }
}
"#,
    },
    NegativeCase {
        name: "issue182_array_equals",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

import java.time.format.*;

import java.time.temporal.*;

class Main {

    public static void main(String[] args) {

        boolean b = Arrays.equals(new int[1]);

    }

}
"#,
    },
    NegativeCase {
        name: "issue182_array_fill",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

import java.time.format.*;

import java.time.temporal.*;

class Main {

    public static void main(String[] args) {

        int[] a = new int[2];
        Arrays.fill(a);

    }

}
"#,
    },
    NegativeCase {
        name: "issue182_compare_count",
        source: r#"
import java.math.*;

import java.time.*;

import java.time.format.*;

import java.time.temporal.*;

class Main {

    public static void main(String[] args) {

        int c = Integer.compare(1);

    }

}
"#,
    },
    NegativeCase {
        name: "issue182_date_before",
        source: r#"
import java.math.*;

import java.time.*;

import java.time.format.*;

import java.time.temporal.*;

class Main {

    public static void main(String[] args) {

        boolean b = LocalDate.now().isBefore("2025-01-01");

    }

}
"#,
    },
    NegativeCase {
        name: "issue182_date_of",
        source: r#"
import java.math.*;

import java.time.*;

import java.time.format.*;

import java.time.temporal.*;

class Main {

    public static void main(String[] args) {

        LocalDate d = LocalDate.of(2025, 1);

    }

}
"#,
    },
    NegativeCase {
        name: "issue182_date_plus",
        source: r#"
import java.math.*;

import java.time.*;

import java.time.format.*;

import java.time.temporal.*;

class Main {

    public static void main(String[] args) {

        LocalDate d = LocalDate.now().plusDays("1");

    }

}
"#,
    },
    NegativeCase {
        name: "issue182_date_text",
        source: r#"
import java.math.*;

import java.time.*;

import java.time.format.*;

import java.time.temporal.*;

class Main {

    public static void main(String[] args) {

        LocalDate d = LocalDate.of("2025", 1, 1);

    }

}
"#,
    },
    NegativeCase {
        name: "issue182_date_time_of",
        source: r#"
import java.math.*;

import java.time.*;

import java.time.format.*;

import java.time.temporal.*;

class Main {

    public static void main(String[] args) {

        LocalTime t = LocalTime.of(1);

    }

}
"#,
    },
    NegativeCase {
        name: "issue182_decimal_int",
        source: r#"
import java.math.*;

import java.time.*;

import java.time.format.*;

import java.time.temporal.*;

class Main {

    public static void main(String[] args) {

        BigDecimal d = BigDecimal.ONE.add(1);

    }

}
"#,
    },
    NegativeCase {
        name: "issue182_decimal_scale",
        source: r#"
import java.math.*;

import java.time.*;

import java.time.format.*;

import java.time.temporal.*;

class Main {

    public static void main(String[] args) {

        BigDecimal d = BigDecimal.ONE.setScale("2", RoundingMode.UP);

    }

}
"#,
    },
    NegativeCase {
        name: "issue182_ensure",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

import java.time.format.*;

import java.time.temporal.*;

class Main {

    public static void main(String[] args) {

        ArrayList<Integer> l = new ArrayList<>();
        l.ensureCapacity("1");

    }

}
"#,
    },
    NegativeCase {
        name: "issue182_equals_count",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

import java.time.format.*;

import java.time.temporal.*;

class Main {

    public static void main(String[] args) {

        boolean b = Objects.equals(1);

    }

}
"#,
    },
    NegativeCase {
        name: "issue182_exception_count",
        source: r#"
import java.math.*;

import java.time.*;

import java.time.format.*;

import java.time.temporal.*;

class Main {

    public static void main(String[] args) {

        throw new RuntimeException("a", null, 1);

    }

}
"#,
    },
    NegativeCase {
        name: "issue182_exception_int",
        source: r#"
import java.math.*;

import java.time.*;

import java.time.format.*;

import java.time.temporal.*;

class Main {

    public static void main(String[] args) {

        throw new IllegalStateException(1);

    }

}
"#,
    },
    NegativeCase {
        name: "issue182_exception_no_cause",
        source: r#"
import java.math.*;

import java.time.*;

import java.time.format.*;

import java.time.temporal.*;

class Main {

    public static void main(String[] args) {

        throw new ArithmeticException("a", new Exception());

    }

}
"#,
    },
    NegativeCase {
        name: "issue182_exception_two",
        source: r#"
import java.math.*;

import java.time.*;

import java.time.format.*;

import java.time.temporal.*;

class Main {

    public static void main(String[] args) {

        throw new IllegalArgumentException("a", 1);

    }

}
"#,
    },
    NegativeCase {
        name: "issue182_integer_int",
        source: r#"
import java.math.*;

import java.time.*;

import java.time.format.*;

import java.time.temporal.*;

class Main {

    public static void main(String[] args) {

        BigInteger d = BigInteger.ONE.add(1);

    }

}
"#,
    },
    NegativeCase {
        name: "issue182_is_digit",
        source: r#"
import java.math.*;

import java.time.*;

import java.time.format.*;

import java.time.temporal.*;

class Main {

    public static void main(String[] args) {

        boolean b = Character.isDigit("5");

    }

}
"#,
    },
    NegativeCase {
        name: "issue182_join",
        source: r#"
import java.math.*;

import java.time.*;

import java.time.format.*;

import java.time.temporal.*;

class Main {

    public static void main(String[] args) {

        String s = String.join("-", 1, 2);

    }

}
"#,
    },
    NegativeCase {
        name: "issue182_list_sublist",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

import java.time.format.*;

import java.time.temporal.*;

class Main {

    public static void main(String[] args) {

        List<Integer> l = List.of(1).subList(0);

    }

}
"#,
    },
    NegativeCase {
        name: "issue182_math_count",
        source: r#"
import java.math.*;

import java.time.*;

import java.time.format.*;

import java.time.temporal.*;

class Main {

    public static void main(String[] args) {

        double d = Math.log(1, 2);

    }

}
"#,
    },
    NegativeCase {
        name: "issue182_math_type",
        source: r#"
import java.math.*;

import java.time.*;

import java.time.format.*;

import java.time.temporal.*;

class Main {

    public static void main(String[] args) {

        int d = Math.floorMod("7", 2);

    }

}
"#,
    },
    NegativeCase {
        name: "issue182_max_count",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

import java.time.format.*;

import java.time.temporal.*;

class Main {

    public static void main(String[] args) {

        int m = Collections.max();

    }

}
"#,
    },
    NegativeCase {
        name: "issue182_remove_all",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

import java.time.format.*;

import java.time.temporal.*;

class Main {

    public static void main(String[] args) {

        Set<Integer> s = new HashSet<>();
        s.removeAll(s, 1);

    }

}
"#,
    },
    NegativeCase {
        name: "issue182_require",
        source: r#"
import java.util.*;

import java.math.*;

import java.time.*;

import java.time.format.*;

import java.time.temporal.*;

class Main {

    public static void main(String[] args) {

        Object o = Objects.requireNonNull();

    }

}
"#,
    },
    NegativeCase {
        name: "issue182_sb_delete",
        source: r#"
import java.math.*;

import java.time.*;

import java.time.format.*;

import java.time.temporal.*;

class Main {

    public static void main(String[] args) {

        StringBuilder s = new StringBuilder("abc").delete(1);

    }

}
"#,
    },
    NegativeCase {
        name: "issue182_sb_insert",
        source: r#"
import java.math.*;

import java.time.*;

import java.time.format.*;

import java.time.temporal.*;

class Main {

    public static void main(String[] args) {

        StringBuilder s = new StringBuilder().insert("0", "a");

    }

}
"#,
    },
    NegativeCase {
        name: "issue182_sb_reverse",
        source: r#"
import java.math.*;

import java.time.*;

import java.time.format.*;

import java.time.temporal.*;

class Main {

    public static void main(String[] args) {

        StringBuilder s = new StringBuilder("abc").reverse(1);

    }

}
"#,
    },
    NegativeCase {
        name: "issue182_to_binary",
        source: r#"
import java.math.*;

import java.time.*;

import java.time.format.*;

import java.time.temporal.*;

class Main {

    public static void main(String[] args) {

        String s = Integer.toBinaryString("5");

    }

}
"#,
    },
    NegativeCase {
        name: "issue182_upper",
        source: r#"
import java.math.*;

import java.time.*;

import java.time.format.*;

import java.time.temporal.*;

class Main {

    public static void main(String[] args) {

        char c = Character.toUpperCase("a");

    }

}
"#,
    },
    NegativeCase {
        name: "issue183_callable_import",
        source: r#"
class Main {

    public static void main(String[] args) {

        Callable<String> c = () -> "x";
        System.out.println(c != null);

    }

}
"#,
    },
    NegativeCase {
        name: "issue183_callable_unhandled",
        source: r#"
import java.util.concurrent.Callable;

class Main {

    public static void main(String[] args) {

        Callable<String> c = () -> "x";
        System.out.println(c.call());

    }

}
"#,
    },
    NegativeCase {
        name: "issue183_closeable_import",
        source: r#"
class A implements Closeable {
    public void close() {
    }
}

class Main {

    public static void main(String[] args) {

    }

}
"#,
    },
    NegativeCase {
        name: "issue183_compact_duplicate",
        source: r#"
int a = 1;

String a = "b";

void main() {
    IO.println("x");
}
"#,
    },
    NegativeCase {
        name: "issue183_comparator_import",
        source: r#"
class A implements Comparator<String> {
    public int compare(String a, String b) {
        return 0;
    }
}

class Main {

    public static void main(String[] args) {

    }

}
"#,
    },
    NegativeCase {
        name: "issue183_constructor_abstract",
        source: r#"
class A {
    abstract A() {
    }
}

class Main {

    public static void main(String[] args) {

    }

}
"#,
    },
    NegativeCase {
        name: "issue183_constructor_enum_static",
        source: r#"
enum E {
    X;
    static E() {
    }
}

class Main {

    public static void main(String[] args) {

    }

}
"#,
    },
    NegativeCase {
        name: "issue183_constructor_final",
        source: r#"
class A {
    final A() {
    }
}

class Main {

    public static void main(String[] args) {

    }

}
"#,
    },
    NegativeCase {
        name: "issue183_constructor_record_final",
        source: r#"
record R(int x) {
    final R {
    }
}

class Main {

    public static void main(String[] args) {

    }

}
"#,
    },
    NegativeCase {
        name: "issue183_constructor_static",
        source: r#"
class A {
    static A() {
    }
}

class Main {

    public static void main(String[] args) {

    }

}
"#,
    },
    NegativeCase {
        name: "issue183_enum_semicolon_field",
        source: r#"
enum E {
    A(1), B(2)
    private final int x;
    E(int x) {
        this.x = x;
    }
}

class Main {

    public static void main(String[] args) {

    }

}
"#,
    },
    NegativeCase {
        name: "issue183_enum_semicolon_method",
        source: r#"
enum E {
    A, B
    int f() {
        return 0;
    }
}

class Main {

    public static void main(String[] args) {

    }

}
"#,
    },
    NegativeCase {
        name: "issue183_instant_import",
        source: r#"
class Main {

    public static void main(String[] args) {

        Instant i = null;
        System.out.println(i);

    }

}
"#,
    },
    NegativeCase {
        name: "issue183_optional_import",
        source: r#"
import java.time.*;

class Main {

    public static void main(String[] args) {

        OptionalLong l = OptionalLong.of(3);
        System.out.println(l);

    }

}
"#,
    },
    NegativeCase {
        name: "issue183_override_close",
        source: r#"
class A {
    @Override public void close() {
    }
}

class Main {

    public static void main(String[] args) {

    }

}
"#,
    },
    NegativeCase {
        name: "issue183_override_close_args",
        source: r#"
class A implements AutoCloseable {
    public void close() {
    }
    @Override public void close(int x) {
    }
}

class Main {

    public static void main(String[] args) {

    }

}
"#,
    },
    NegativeCase {
        name: "issue183_override_compare",
        source: r#"
class A {
    @Override public int compareTo(A o) {
        return 0;
    }
}

class Main {

    public static void main(String[] args) {

    }

}
"#,
    },
    NegativeCase {
        name: "issue183_resolver_import",
        source: r#"
class Main {

    public static void main(String[] args) {

        System.out.println(ResolverStyle.STRICT);

    }

}
"#,
    },
    NegativeCase {
        name: "issue183_supplier_catch",
        source: r#"
import java.io.IOException;

import java.util.function.Supplier;

class Main {

    public static void main(String[] args) {

        Supplier<String> c = () -> "x";
        try {
            System.out.println(c.get());
        } catch (IOException e) {
        }

    }

}
"#,
    },
    NegativeCase {
        name: "issue186_abstract_not_implemented",
        source: r#"
import java.util.function.*;

import java.time.*;

import java.time.temporal.ChronoUnit;

abstract class F implements IntUnaryOperator {
}

class G extends F {
}

class Main {

    public static void main(String[] args) throws Exception {

    }

}
"#,
    },
    NegativeCase {
        name: "issue186_enum_wrong_args",
        source: r#"
import java.util.function.*;

import java.time.*;

import java.time.temporal.ChronoUnit;

enum Op implements IntBinaryOperator {
    ADD {
        public int applyAsInt(int a, int b) {
            return a + b;
        }
    }
}

class Main {

    public static void main(String[] args) throws Exception {

        System.out.println(Op.ADD.applyAsInt("1", 2));

    }

}
"#,
    },
    NegativeCase {
        name: "issue187_add_wrong",
        source: r#"
import java.util.*;

import java.time.*;

import java.time.temporal.ChronoUnit;

class Main {

    public static void main(String[] args) throws Exception {

        List<Integer> l = new ArrayList<>();
        l.add("a");

    }

}
"#,
    },
    NegativeCase {
        name: "issue187_contains_lambda",
        source: r#"
import java.util.*;

import java.time.*;

import java.time.temporal.ChronoUnit;

class Main {

    public static void main(String[] args) throws Exception {

        List<Integer> l = List.of(1);
        System.out.println(l.contains(x -> true));

    }

}
"#,
    },
    NegativeCase {
        name: "issue187_map_replace",
        source: r#"
import java.util.*;

import java.time.*;

import java.time.temporal.ChronoUnit;

class Main {

    public static void main(String[] args) throws Exception {

        Map<String, Integer> m = new HashMap<>();
        m.replace("a", "b", 1);

    }

}
"#,
    },
    NegativeCase {
        name: "issue187_put_wrong",
        source: r#"
import java.util.*;

import java.time.*;

import java.time.temporal.ChronoUnit;

class Main {

    public static void main(String[] args) throws Exception {

        Map<String, Integer> m = new HashMap<>();
        m.put(1, 1);

    }

}
"#,
    },
    NegativeCase {
        name: "issue187_string_contains",
        source: r#"
import java.time.*;

import java.time.temporal.ChronoUnit;

class Main {

    public static void main(String[] args) throws Exception {

        System.out.println("abc".contains(1));

    }

}
"#,
    },
    NegativeCase {
        name: "issue187_string_equals_ignore_case",
        source: r#"
import java.time.*;

import java.time.temporal.ChronoUnit;

class Main {

    public static void main(String[] args) throws Exception {

        Object o = "a";
        System.out.println("a".equalsIgnoreCase(o));

    }

}
"#,
    },
    NegativeCase {
        name: "issue187_tree_floor",
        source: r#"
import java.util.*;

import java.time.*;

import java.time.temporal.ChronoUnit;

class Main {

    public static void main(String[] args) throws Exception {

        TreeMap<Integer, Integer> m = new TreeMap<>();
        m.floorEntry("x");

    }

}
"#,
    },
    NegativeCase {
        name: "issue188_cast_no_args",
        source: r#"
import java.time.*;

import java.time.temporal.ChronoUnit;

class Main {

    public static void main(String[] args) throws Exception {

        String s = String.class.cast();

    }

}
"#,
    },
    NegativeCase {
        name: "issue188_event_wrong_field",
        source: r#"
import java.util.*;

import java.time.*;

import java.time.temporal.ChronoUnit;

abstract class Event {
    final int t;
    Event(int t) {
        this.t = t;
    }
}

class Click extends Event {
    final String b;
    Click(int t, String b) {
        super(t);
        this.b = b;
    }
}

class Key extends Event {
    final char c;
    Key(int t, char c) {
        super(t);
        this.c = c;
    }
}

interface Listener<E extends Event> {
    void on(E e);
}

class Bus {
    <E extends Event> void sub(Class<E> c, Listener<E> l) {
    }
}

class Main {

    public static void main(String[] args) throws Exception {

        new Bus().sub(Key.class, k -> System.out.println(k.b));

    }

}
"#,
    },
    NegativeCase {
        name: "issue188_make_wrong_type",
        source: r#"
import java.time.*;

import java.time.temporal.ChronoUnit;

class U {
    static <T> T make(Class<T> c) {
        return null;
    }
}

class Main {

    public static void main(String[] args) throws Exception {

        Integer i = U.make(String.class);

    }

}
"#,
    },
    NegativeCase {
        name: "issue189_between_to_int",
        source: r#"
import java.time.*;

import java.time.temporal.ChronoUnit;

class Main {

    public static void main(String[] args) throws Exception {

        LocalDate d = LocalDate.of(2024, 1, 1);
        int m = ChronoUnit.DAYS.between(d, d);

    }

}
"#,
    },
    NegativeCase {
        name: "issue189_day_value_of",
        source: r#"
import java.time.*;

import java.time.temporal.ChronoUnit;

class Main {

    public static void main(String[] args) throws Exception {

        DayOfWeek d = DayOfWeek.valueOf(1);

    }

}
"#,
    },
    NegativeCase {
        name: "issue189_duration_text",
        source: r#"
import java.time.*;

import java.time.temporal.ChronoUnit;

class Main {

    public static void main(String[] args) throws Exception {

        Duration d = Duration.ZERO.plusMinutes("1");

    }

}
"#,
    },
    NegativeCase {
        name: "issue189_long_to_int",
        source: r#"
import java.time.*;

import java.time.temporal.ChronoUnit;

class Main {

    public static void main(String[] args) throws Exception {

        int m = Duration.ofHours(1).toMinutes();

    }

}
"#,
    },
    NegativeCase {
        name: "issue189_period_type",
        source: r#"
import java.time.*;

import java.time.temporal.ChronoUnit;

class Main {

    public static void main(String[] args) throws Exception {

        Duration d = Period.ZERO;

    }

}
"#,
    },
    NegativeCase {
        name: "issue193_removed_index_as_boolean",
        source: r#"
import java.util.*;

class Main {

    public static void main(String[] args) {

        List<Integer> numbers = new ArrayList<>(List.of(1, 2, 3));

        int index = 1;

        boolean removed = numbers.remove(index);

    }

}
"#,
    },
    NegativeCase {
        name: "issue193_removed_value_as_int",
        source: r#"
import java.util.*;

class Main {

    public static void main(String[] args) {

        List<Integer> numbers = new ArrayList<>(List.of(1, 2, 3));

        for (Integer n : List.of(2)) {

            int removed = numbers.remove(n);

        }

    }

}
"#,
    },
    NegativeCase {
        name: "issue195_varargs_missing_first",
        source: r#"
class Main {

    static void f(String a, int... v) {
    }

    static void g() {
        f();
    }

    public static void main(String[] args) {
        g();
    }

}
"#,
    },
    NegativeCase {
        name: "issue195_varargs_type",
        source: r#"
class Main {

    static void f(int... v) {
    }

    static void g() {
        f("a");
    }

    public static void main(String[] args) {
        g();
    }

}
"#,
    },
    NegativeCase {
        name: "issue196_unit_as_string",
        source: r#"
import java.time.*;

import java.time.temporal.ChronoUnit;

class Main {

    public static void main(String[] args) {

        LocalTime t = LocalTime.of(1, 0).plus(1, "HOURS");

    }

}
"#,
    },
    NegativeCase {
        name: "issue196_unknown_unit",
        source: r#"
import java.time.temporal.ChronoUnit;

class Main {

    public static void main(String[] args) {

        System.out.println(ChronoUnit.DAY);

    }

}
"#,
    },
    NegativeCase {
        name: "issue200_boolean_get_class",
        source: r#"
import java.text.NumberFormat;

import java.time.*;

import java.time.format.*;

import java.util.concurrent.*;

class Main {

    public static void main(String[] args) {

        boolean b = true;
        System.out.println(b.getClass());

    }

}
"#,
    },
    NegativeCase {
        name: "issue200_display_one_arg",
        source: r#"
import java.text.NumberFormat;

import java.time.*;

import java.time.format.*;

import java.util.concurrent.*;

class Main {

    public static void main(String[] args) {

        System.out.println(Month.MAY.getDisplayName(TextStyle.FULL));

    }

}
"#,
    },
    NegativeCase {
        name: "issue200_display_swapped",
        source: r#"
import java.text.NumberFormat;

import java.time.*;

import java.time.format.*;

import java.util.*;

import java.util.concurrent.*;

class Main {

    public static void main(String[] args) {

        System.out.println(DayOfWeek.MONDAY.getDisplayName(Locale.JAPAN, TextStyle.FULL));

    }

}
"#,
    },
    NegativeCase {
        name: "issue200_double_array_get_class",
        source: r#"
import java.text.NumberFormat;

import java.time.*;

import java.time.format.*;

import java.util.concurrent.*;

class Main {

    public static void main(String[] args) {

        double[] d = {1};
        System.out.println(d[0].getClass());

    }

}
"#,
    },
    NegativeCase {
        name: "issue200_int_expr_get_class",
        source: r#"
import java.text.NumberFormat;

import java.time.*;

import java.time.format.*;

import java.util.concurrent.*;

class Main {

    public static void main(String[] args) {

        Integer i = 5;
        System.out.println((i + 1).getClass());

    }

}
"#,
    },
    NegativeCase {
        name: "issue200_int_get_class",
        source: r#"
import java.text.NumberFormat;

import java.time.*;

import java.time.format.*;

import java.util.concurrent.*;

class Main {

    public static void main(String[] args) {

        int i = 5;
        System.out.println(i.getClass());

    }

}
"#,
    },
    NegativeCase {
        name: "issue200_lambda_int_get_class",
        source: r#"
import java.text.NumberFormat;

import java.time.*;

import java.time.format.*;

import java.util.concurrent.*;

class Main {

    public static void main(String[] args) {

        java.util.stream.IntStream.range(0, 2).forEach(x -> System.out.println(x.getClass()));

    }

}
"#,
    },
    NegativeCase {
        name: "issue200_short_get_class",
        source: r#"
import java.text.NumberFormat;

import java.time.*;

import java.time.format.*;

import java.util.concurrent.*;

class Main {

    public static void main(String[] args) {

        short s = 1;
        System.out.println(s.getClass());

    }

}
"#,
    },
    NegativeCase {
        name: "issue200_style_unknown",
        source: r#"
import java.text.NumberFormat;

import java.time.*;

import java.time.format.*;

import java.util.concurrent.*;

class Main {

    public static void main(String[] args) {

        System.out.println(TextStyle.LONG);

    }

}
"#,
    },
    NegativeCase {
        name: "issue200_unbox_method_get_class",
        source: r#"
import java.text.NumberFormat;

import java.time.*;

import java.time.format.*;

import java.util.concurrent.*;

class Main {

    public static void main(String[] args) {

        Integer i = 5;
        System.out.println(i.intValue().getClass());

    }

}
"#,
    },
    NegativeCase {
        name: "issue199_compute_bad_arity",
        source: r#"
import java.text.NumberFormat;

import java.time.*;

import java.time.format.*;

import java.util.*;

import java.util.concurrent.*;

class Main {

    public static void main(String[] args) {

        Map<String, Integer> m = new HashMap<>();
        m.computeIfAbsent("a", (k, v) -> 1);

    }

}
"#,
    },
    NegativeCase {
        name: "issue199_formatter_string_locale",
        source: r#"
import java.text.NumberFormat;

import java.time.*;

import java.time.format.*;

import java.util.concurrent.*;

class Main {

    public static void main(String[] args) {

        System.out.println(DateTimeFormatter.ofPattern("yyyy", "ja"));

    }

}
"#,
    },
    NegativeCase {
        name: "issue199_locale_from_string",
        source: r#"
import java.text.NumberFormat;

import java.time.*;

import java.time.format.*;

import java.util.*;

import java.util.concurrent.*;

class Main {

    public static void main(String[] args) {

        Locale l = "ja";
        System.out.println(l);

    }

}
"#,
    },
    NegativeCase {
        name: "issue199_locale_string_method",
        source: r#"
import java.text.NumberFormat;

import java.time.*;

import java.time.format.*;

import java.util.*;

import java.util.concurrent.*;

class Main {

    public static void main(String[] args) {

        System.out.println(Locale.JAPAN.length());

    }

}
"#,
    },
    NegativeCase {
        name: "issue199_locale_to_string",
        source: r#"
import java.text.NumberFormat;

import java.time.*;

import java.time.format.*;

import java.util.*;

import java.util.concurrent.*;

class Main {

    public static void main(String[] args) {

        String s = Locale.JAPAN;
        System.out.println(s);

    }

}
"#,
    },
    NegativeCase {
        name: "issue199_locale_unknown",
        source: r#"
import java.text.NumberFormat;

import java.time.*;

import java.time.format.*;

import java.util.*;

import java.util.concurrent.*;

class Main {

    public static void main(String[] args) {

        System.out.println(Locale.JP);

    }

}
"#,
    },
    NegativeCase {
        name: "issue206_style_constant",
        source: r#"
import java.time.*;
import java.time.format.*;
import java.util.*;

class Main {
    public static void main(String[] args) {
        System.out.println(FormatStyle.TINY);
    }
}
"#,
    },
    NegativeCase {
        name: "issue206_text_style",
        source: r#"
import java.time.*;
import java.time.format.*;
import java.util.*;

class Main {
    public static void main(String[] args) {
        DateTimeFormatter.ofLocalizedDate(TextStyle.FULL);
    }
}
"#,
    },
    NegativeCase {
        name: "issue206_no_style",
        source: r#"
import java.time.*;
import java.time.format.*;
import java.util.*;

class Main {
    public static void main(String[] args) {
        DateTimeFormatter.ofLocalizedDate();
    }
}
"#,
    },
    NegativeCase {
        name: "issue206_set_default",
        source: r#"
import java.time.*;
import java.time.format.*;
import java.util.*;

class Main {
    public static void main(String[] args) {
        Locale.setDefault("ja");
    }
}
"#,
    },
    NegativeCase {
        name: "issue206_display_name",
        source: r#"
import java.time.*;
import java.time.format.*;
import java.util.*;

class Main {
    public static void main(String[] args) {
        int n = Locale.JAPAN.getDisplayLanguage();
    }
}
"#,
    },
    NegativeCase {
        name: "issue206_set_default_value",
        source: r#"
import java.time.*;
import java.time.format.*;
import java.util.*;

class Main {
    public static void main(String[] args) {
        Locale l = Locale.setDefault(Locale.US);
    }
}
"#,
    },
];

/// ケースごとに JVM を起動するので、いくつかを並行して調べる
fn check_all<T: Sync>(cases: &[T], check: impl Fn(&T) + Sync) {
    let next = AtomicUsize::new(0);
    // 2つのテストが同時に動くので、CPU を半分ずつ使う
    let workers = std::thread::available_parallelism().map_or(1, |n| (n.get() / 2).max(1));
    std::thread::scope(|scope| {
        for _ in 0..workers {
            // デバッグビルドはスタックを多く使うので、深い再帰のケースのために大きくする
            let worker = std::thread::Builder::new().stack_size(256 << 20).spawn_scoped(scope, || {
                while let Some(case) = cases.get(next.fetch_add(1, Ordering::Relaxed)) {
                    check(case);
                }
            });
            worker.expect("テスト用のスレッドを作れませんでした");
        }
    });
}

#[test]
fn jdk_diff_positive_programs() {
    let use_jdk = require_jdk_or_check();
    check_all(POSITIVE_CASES, |case| {
        let esp_out = demitasse_compile_and_run(case.source).unwrap_or_else(|e| {
            panic!("[POSITIVE FAIL: {}] Demitasse failed:\n{}", case.name, e);
        });
        assert_eq!(
            esp_out, case.expected_output,
            "[POSITIVE OUTPUT MISMATCH: {}] Demitasse output != expected",
            case.name
        );

        if use_jdk {
            let jdk_out = jdk_compile_and_run(case.source).unwrap_or_else(|e| {
                panic!("[POSITIVE JDK FAIL: {}] JDK 25 failed:\n{}", case.name, e);
            });
            assert_eq!(
                esp_out, jdk_out,
                "[JDK DIFF MISMATCH: {}] Demitasse output != JDK 25 output",
                case.name
            );
        }
    });
}

#[test]
fn jdk_diff_negative_compile_errors() {
    let use_jdk = require_jdk_or_check();
    check_all(NEGATIVE_CASES, |case| {
        let esp_res = compile(case.source);
        assert!(
            esp_res.is_err(),
            "[NEGATIVE FAIL: {}] Demitasse unexpectedly compiled invalid Java code!",
            case.name
        );

        if use_jdk {
            let jdk_res = jdk_compile_and_run(case.source);
            assert!(
                jdk_res.is_err(),
                "[NEGATIVE JDK SANITY FAIL: {}] JDK 25 actually compiled this case (so it should NOT be in NEGATIVE_CASES)! Output: {:?}",
                case.name,
                jdk_res
            );
        }
    });
}
