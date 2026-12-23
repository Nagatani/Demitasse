// プレイグラウンドのサンプル。
// - stdin: tools/site-check/check.mjs で確かめるときの入力
// - random: 実行するたびに出力が変わる / endless: JDK では終わらない（どちらも JDK と比べない）
export const SAMPLE_GROUPS = [
  {
    title: "はじめに",
    samples: [
      {
        id: "hello",
        title: "Hello World",
        files: [
          { name: "Main.java", code: String.raw`void main() {
    var name = "Demitasse";
    IO.println("Hello, " + name + "!");
    IO.println("Java 25 サブセットがブラウザで動いています。");
}
` },
        ],
      },
      {
        id: "main-class",
        title: "クラスを書く形（public class Main）",
        files: [
          { name: "Main.java", code: String.raw`public class Main {
    public static void main(String[] args) {
        final double pi = 3.14159;
        var r = 5;
        var area = pi * r * r;
        IO.println("半径 " + r + " の円の面積 = " + area);
    }
}
` },
        ],
      },
      {
        id: "variables",
        title: "変数と計算",
        files: [
          { name: "Main.java", code: String.raw`void main() {
    int apples = 3;
    int price = 120;
    int total = apples * price;
    IO.println("合計: " + total + "円");

    double average = 10 / 4;    // 整数どうしの割り算は、小数を切り捨てる
    double correct = 10 / 4.0;
    IO.println(average + " と " + correct);

    IO.println("7 を 3 で割った余り: " + 7 % 3);
    IO.println("int の最大値 + 1: " + (Integer.MAX_VALUE + 1));
}
` },
        ],
      },
      {
        id: "input",
        title: "キーボードからの入力",
        stdin: "花子\n19\n",
        files: [
          { name: "Main.java", code: String.raw`void main() {
    var name = IO.readln("お名前を入力してください: ");
    var ageStr = IO.readln("年齢を入力してください: ");
    int age = Integer.parseInt(ageStr);
    IO.println(name + "さんは来年で " + (age + 1) + " 歳ですね！");
}
` },
        ],
      },
      {
        id: "scanner",
        title: "Scanner での入力",
        stdin: "3\n10\n20\n40\n",
        files: [
          { name: "Main.java", code: String.raw`import java.util.Scanner;

public class Main {
    public static void main(String[] args) {
        Scanner sc = new Scanner(System.in);
        System.out.print("数をいくつ入力しますか: ");
        int n = sc.nextInt();
        int sum = 0;
        for (int i = 1; i <= n; i++) {
            System.out.print(i + "個目: ");
            sum += sc.nextInt();
        }
        System.out.println("合計は " + sum + "、平均は " + (double) sum / n + " です");
    }
}
` },
        ],
      },
    ],
  },
  {
    title: "条件分岐と繰り返し",
    samples: [
      {
        id: "fizzbuzz",
        title: "FizzBuzz",
        files: [
          { name: "Main.java", code: String.raw`void main() {
    for (int i = 1; i <= 20; i++) {
        if (i % 15 == 0) {
            IO.println("FizzBuzz");
        } else if (i % 3 == 0) {
            IO.println("Fizz");
        } else if (i % 5 == 0) {
            IO.println("Buzz");
        } else {
            IO.println(i);
        }
    }
}
` },
        ],
      },
      {
        id: "if-else",
        title: "if 文で成績判定",
        files: [
          { name: "Main.java", code: String.raw`void main() {
    int[] scores = { 95, 82, 67, 40 };
    for (int score : scores) {
        String grade;
        if (score >= 90) {
            grade = "秀";
        } else if (score >= 80) {
            grade = "優";
        } else if (score >= 60) {
            grade = "可";
        } else {
            grade = "不可";
        }
        IO.println(score + "点: " + grade);
    }
}
` },
        ],
      },
      {
        id: "switch",
        title: "switch 文と switch 式",
        files: [
          { name: "Main.java", code: String.raw`void main() {
    for (String day : List.of("月", "水", "土", "?")) {
        // switch 式は、値を返す
        String plan = switch (day) {
            case "月", "火", "水", "木", "金" -> "授業";
            case "土", "日" -> "休み";
            default -> {
                IO.println("知らない曜日です: " + day);
                yield "未定";
            }
        };
        IO.println(day + "曜日 -> " + plan);
    }
}
` },
        ],
      },
      {
        id: "times-table",
        title: "九九の表（二重ループ）",
        files: [
          { name: "Main.java", code: String.raw`void main() {
    for (int i = 1; i <= 9; i++) {
        for (int j = 1; j <= 9; j++) {
            System.out.printf("%3d", i * j);
        }
        System.out.println();
    }
}
` },
        ],
      },
      {
        id: "while",
        title: "while と do-while",
        files: [
          { name: "Main.java", code: String.raw`void main() {
    // 桁の合計
    int n = 9472;
    int sum = 0;
    while (n > 0) {
        sum += n % 10;
        n /= 10;
    }
    IO.println("各桁の合計: " + sum);

    // コラッツ予想
    int x = 6;
    int count = 0;
    do {
        System.out.print(x + " ");
        x = x % 2 == 0 ? x / 2 : x * 3 + 1;
        count++;
    } while (x != 1);
    IO.println("1 (" + count + "回)");
}
` },
        ],
      },
      {
        id: "labeled-break",
        title: "ラベル付き break",
        files: [
          { name: "Main.java", code: String.raw`void main() {
    int perimeter = 24;
    search:
    for (int a = 1; a < perimeter; a++) {
        for (int b = a; a + b < perimeter; b++) {
            int c = perimeter - a - b;
            if (a * a + b * b == c * c) {
                IO.println("周の長さが " + perimeter + " の直角三角形: " + a + ", " + b + ", " + c);
                break search;    // 外側のループも終わる
            }
        }
    }
}
` },
        ],
      },
    ],
  },
  {
    title: "配列・文字列・メソッド",
    samples: [
      {
        id: "arrays",
        title: "配列と2次元配列",
        files: [
          { name: "Main.java", code: String.raw`void main() {
    int[] scores = { 78, 92, 65, 88, 100 };
    IO.println("ソート前: " + Arrays.toString(scores));
    Arrays.sort(scores);
    IO.println("ソート後: " + Arrays.toString(scores));

    int[][] table = new int[3][3];
    for (int r = 0; r < table.length; r++) {
        for (int c = 0; c < table[r].length; c++) {
            table[r][c] = (r + 1) * (c + 1);
        }
    }
    IO.println("3x3 九九: " + Arrays.deepToString(table));
}
` },
        ],
      },
      {
        id: "strings",
        title: "文字列の操作",
        files: [
          { name: "Main.java", code: String.raw`void main() {
    String s = "Hello, Java";
    IO.println(s.length() + "文字");
    IO.println(s.toUpperCase());
    IO.println(s.substring(7) + " / " + s.charAt(0) + " / " + s.indexOf("Java"));
    IO.println(s.replace("Java", "World"));
    IO.println(String.join("-", s.split(", ")));
    IO.println("ab".repeat(3) + " " + "  余白  ".strip() + "|");

    // 文字列の比較は == ではなく equals
    String a = new String("java");
    String b = new String("java");
    IO.println((a == b) + " / " + a.equals(b));
}
` },
        ],
      },
      {
        id: "string-switch",
        title: "文字列の分割と switch",
        files: [
          { name: "Main.java", code: String.raw`void main() {
    String csv = "  Java, Rust, Wasm  ";
    String[] langs = csv.trim().split(", ");
    for (int i = 0; i < langs.length; i++) {
        String lang = langs[i];
        switch (lang.toLowerCase()) {
            case "java" -> System.out.println(lang + " -> Demitasse のターゲット言語！");
            case "rust", "wasm" -> System.out.println(lang + " -> Demitasse の実装技術！");
            default -> System.out.println(lang);
        }
    }
}
` },
        ],
      },
      {
        id: "string-builder",
        title: "StringBuilder で回文判定",
        files: [
          { name: "Main.java", code: String.raw`boolean isPalindrome(String text) {
    String reversed = new StringBuilder(text).reverse().toString();
    return text.equals(reversed);
}

void main() {
    for (String word : List.of("しんぶんし", "たけやぶやけた", "Java", "level")) {
        IO.println(word + ": " + (isPalindrome(word) ? "回文です" : "回文ではありません"));
    }
}
` },
        ],
      },
      {
        id: "text-block",
        title: "テキストブロックと書式",
        files: [
          { name: "Main.java", code: String.raw`void main() {
    String template = """
        +--------------+
        | %-8s %3d点 |
        +--------------+
        """;
    System.out.print(template.formatted("Alice", 95));
    System.out.print(template.formatted("Bob", 8));
    IO.println(String.format("%05d / %,d / %.3f / %x", 42, 1234567, Math.PI, 255));
}
` },
        ],
      },
      {
        id: "overload",
        title: "メソッドのオーバーロードと可変長引数",
        files: [
          { name: "Main.java", code: String.raw`int max(int a, int b) {
    return a > b ? a : b;
}

double max(double a, double b) {
    return a > b ? a : b;
}

int max(int first, int... rest) {
    int result = first;
    for (int n : rest) {
        result = max(result, n);
    }
    return result;
}

void main() {
    IO.println(max(3, 8));
    IO.println(max(2.5, 1.5));
    IO.println(max(4, 9, 2, 7));
}
` },
        ],
      },
      {
        id: "fibonacci",
        title: "再帰（フィボナッチ数列）",
        files: [
          { name: "Main.java", code: String.raw`void main() {
    for (int i = 0; i <= 10; i++) {
        IO.println("fib(" + i + ") = " + fib(i));
    }
}

int fib(int n) {
    if (n <= 1) {
        return n;
    }
    return fib(n - 1) + fib(n - 2);
}
` },
        ],
      },
      {
        id: "omikuji",
        title: "おみくじ（Math.random）",
        random: true,
        files: [
          { name: "Main.java", code: String.raw`void main() {
    int n = (int) (Math.random() * 4);
    switch (n) {
        case 0 -> IO.println("おみくじ: 大吉");
        case 1 -> IO.println("おみくじ: 中吉");
        case 2 -> IO.println("おみくじ: 小吉");
        default -> IO.println("おみくじ: 吉");
    }

    char ch = 'A';
    IO.println("文字 '" + ch + "' のコード = " + (int) ch);
    IO.println("半径 5 の円の面積 = " + Math.round(Math.PI * Math.pow(5, 2)));
}
` },
        ],
      },
    ],
  },
  {
    title: "クラスとオブジェクト",
    samples: [
      {
        id: "bank",
        title: "銀行口座（カプセル化）",
        files: [
          { name: "Main.java", code: String.raw`class BankAccount {
    private final String owner;
    private int balance;

    BankAccount(String owner, int balance) {
        this.owner = owner;
        this.balance = balance;
    }

    void deposit(int amount) {
        if (amount <= 0) {
            throw new IllegalArgumentException("入金額は正の数にしてください: " + amount);
        }
        balance += amount;
    }

    boolean withdraw(int amount) {
        if (amount > balance) {
            return false;
        }
        balance -= amount;
        return true;
    }

    @Override
    public String toString() {
        return owner + "さんの残高: " + balance + "円";
    }
}

public class Main {
    public static void main(String[] args) {
        BankAccount account = new BankAccount("田中", 1000);
        account.deposit(500);
        System.out.println(account);
        System.out.println("2000円の出金: " + (account.withdraw(2000) ? "成功" : "残高不足"));
        System.out.println("800円の出金: " + (account.withdraw(800) ? "成功" : "残高不足"));
        System.out.println(account);
    }
}
` },
        ],
      },
      {
        id: "static",
        title: "static フィールドとインスタンス",
        files: [
          { name: "Main.java", code: String.raw`class Ticket {
    private static int issued = 0;

    private final int number;

    Ticket() {
        issued++;
        number = issued;
    }

    int number() {
        return number;
    }

    static int issuedCount() {
        return issued;
    }
}

void main() {
    var first = new Ticket();
    var second = new Ticket();
    var third = new Ticket();
    IO.println("番号: " + first.number() + ", " + second.number() + ", " + third.number());
    IO.println("発行した枚数: " + Ticket.issuedCount());
}
` },
        ],
      },
      {
        id: "inheritance",
        title: "継承とポリモーフィズム",
        files: [
          { name: "Main.java", code: String.raw`class Animal {
    String name;

    Animal(String name) {
        this.name = name;
    }

    String speak() {
        return name + " が鳴いた";
    }
}

class Dog extends Animal {
    String breed;

    Dog(String name, String breed) {
        super(name);
        this.breed = breed;
    }

    @Override
    String speak() {
        return super.speak() + "「ワン！」(" + breed + ")";
    }
}

void main() {
    List<Animal> pets = new ArrayList<>();
    pets.add(new Animal("タマ"));
    pets.add(new Dog("ポチ", "柴犬"));

    for (var pet : pets) {
        IO.println(pet.speak());
    }
}
` },
        ],
      },
      {
        id: "abstract",
        title: "抽象クラスと図形の面積",
        files: [
          { name: "Main.java", code: String.raw`abstract class Shape {
    abstract double area();

    void show() {
        System.out.printf("%s の面積は %.2f%n", getClass().getSimpleName(), area());
    }
}

class Circle extends Shape {
    private final double radius;

    Circle(double radius) {
        this.radius = radius;
    }

    @Override
    double area() {
        return Math.PI * radius * radius;
    }
}

class Rectangle extends Shape {
    private final double width;
    private final double height;

    Rectangle(double width, double height) {
        this.width = width;
        this.height = height;
    }

    @Override
    double area() {
        return width * height;
    }
}

void main() {
    Shape[] shapes = { new Circle(2), new Rectangle(3, 4.5) };
    for (Shape shape : shapes) {
        shape.show();
    }
}
` },
        ],
      },
      {
        id: "inner-class",
        title: "内部クラスと匿名クラス",
        files: [
          { name: "Main.java", code: String.raw`interface Greeter {
    String greet(String name);
}

class Counter {
    private int count = 0;

    class Button {
        void press() {
            count++;    // 外側のクラスのフィールドを使える
        }
    }
}

void main() {
    Greeter polite = new Greeter() {
        @Override
        public String greet(String name) {
            return name + "様、いらっしゃいませ";
        }
    };
    IO.println(polite.greet("佐藤"));

    Counter counter = new Counter();
    Counter.Button button = counter.new Button();
    button.press();
    button.press();
    IO.println("押した回数: " + counter.count);
}
` },
        ],
      },
      {
        id: "generics",
        title: "ジェネリクスで作るスタック",
        files: [
          { name: "Main.java", code: String.raw`class Stack2<T> {
    private final List<T> items = new ArrayList<>();

    void push(T item) {
        items.add(item);
    }

    T pop() {
        if (items.isEmpty()) {
            throw new IllegalStateException("スタックが空です");
        }
        return items.remove(items.size() - 1);
    }
}

<T extends Comparable<T>> T largest(List<T> list) {
    T result = list.get(0);
    for (T item : list) {
        if (item.compareTo(result) > 0) {
            result = item;
        }
    }
    return result;
}

void main() {
    var stack = new Stack2<String>();
    stack.push("A");
    stack.push("B");
    IO.println(stack.pop() + stack.pop());
    IO.println(largest(List.of(3, 9, 4)) + " / " + largest(List.of("りんご", "みかん")));
}
` },
        ],
      },
    ],
  },
  {
    title: "record・enum・パターンマッチング",
    samples: [
      {
        id: "record",
        title: "record",
        files: [
          { name: "Main.java", code: String.raw`record Point(int x, int y) {
    double distanceFromOrigin() {
        return Math.sqrt(x * x + y * y);
    }
}

void main() {
    var points = List.of(new Point(3, 4), new Point(5, 12), new Point(8, 15));
    for (var p : points) {
        IO.println(p + " -> 原点からの距離 = " + p.distanceFromOrigin());
    }
}
` },
        ],
      },
      {
        id: "enum",
        title: "interface・enum・switch 式",
        files: [
          { name: "Main.java", code: String.raw`enum Rank {
    S("最高評価"), A("優秀"), B("良好");
    private final String label;
    Rank(String label) { this.label = label; }
    String label() { return label; }
}

interface Scorable {
    int score();
    default Rank rank() {
        return switch (score() / 10) {
            case 10, 9 -> Rank.S;
            case 8 -> Rank.A;
            default -> Rank.B;
        };
    }
}

record Exam(String student, int score) implements Scorable {}

void main() {
    var exams = List.of(new Exam("Alice", 95), new Exam("Bob", 82), new Exam("Carol", 70));
    Map<String, Integer> map = new HashMap<>();
    for (var e : exams) {
        map.put(e.student(), e.score());
        IO.println("%s: %d点 -> %s (%s)".formatted(e.student(), e.score(), e.rank(), e.rank().label()));
    }
    IO.println("Map: " + map);
}
` },
        ],
      },
      {
        id: "enum-method",
        title: "定数ごとに動作が違う enum",
        files: [
          { name: "Main.java", code: String.raw`enum Operation {
    ADD("+") {
        int apply(int a, int b) { return a + b; }
    },
    SUBTRACT("-") {
        int apply(int a, int b) { return a - b; }
    },
    MULTIPLY("×") {
        int apply(int a, int b) { return a * b; }
    };

    private final String symbol;

    Operation(String symbol) {
        this.symbol = symbol;
    }

    abstract int apply(int a, int b);
}

void main() {
    for (Operation op : Operation.values()) {
        IO.println("6 " + op.symbol + " 3 = " + op.apply(6, 3) + "  (" + op + ")");
    }
}
` },
        ],
      },
      {
        id: "sealed",
        title: "sealed と record パターン",
        files: [
          { name: "Main.java", code: String.raw`sealed interface Shape permits Circle, Square, Triangle {}
record Circle(double radius) implements Shape {}
record Square(double side) implements Shape {}
record Triangle(double base, double height) implements Shape {}

double area(Shape shape) {
    // すべての種類を書いているので、default は要らない
    return switch (shape) {
        case Circle(double r) -> Math.PI * r * r;
        case Square(double s) -> s * s;
        case Triangle(double b, double h) -> b * h / 2;
    };
}

void main() {
    for (Shape s : List.of(new Circle(1), new Square(2), new Triangle(3, 4))) {
        System.out.printf("%s -> %.2f%n", s, area(s));
    }
}
` },
        ],
      },
      {
        id: "pattern",
        title: "パターンマッチングと日付・金額",
        files: [
          { name: "Main.java", code: String.raw`import java.math.BigDecimal;
import java.math.RoundingMode;
import java.time.*;
import java.time.format.DateTimeFormatter;

record Item(String category, String name, int price) {}

String describe(Object obj) {
    return switch (obj) {
        case null -> "null";
        case String s when s.length() > 3 -> "長い文字列: " + s.toUpperCase();
        case String s -> "短い文字列: " + s;
        case Integer n when n > 0 -> "正の整数: " + n;
        case Item it -> "商品: " + it.name() + " (" + it.price() + "円)";
        default -> "その他";
    };
}

void main() {
    IO.println(describe("espresso"));
    IO.println(describe(42));
    IO.println(describe(new Item("drink", "Coffee", 450)));

    var price = new BigDecimal("1980");
    var tax = price.multiply(new BigDecimal("0.10")).setScale(0, RoundingMode.HALF_UP);
    IO.println("税込価格: " + price.add(tax) + "円");

    var date = LocalDate.of(2025, 12, 25);
    var fmt = DateTimeFormatter.ofPattern("yyyy年MM月dd日 (E)");
    IO.println("クリスマス: " + date.format(fmt));

    var items = List.of(
        new Item("drink", "Coffee", 450),
        new Item("drink", "Tea", 380),
        new Item("food", "Cake", 620)
    );
    var totals = items.stream()
        .collect(Collectors.groupingBy(Item::category, Collectors.summingInt(Item::price)));
    IO.println("カテゴリ別合計: " + totals);
}
` },
        ],
      },
      {
        id: "operator-enum",
        title: "関数型インターフェースを実装した enum",
        files: [
          { name: "Main.java", code: String.raw`import java.util.function.IntBinaryOperator;

enum Op implements IntBinaryOperator {
    ADD("+") {
        public int applyAsInt(int a, int b) { return a + b; }
    },
    MULTIPLY("×") {
        public int applyAsInt(int a, int b) { return a * b; }
    };

    final String symbol;

    Op(String symbol) {
        this.symbol = symbol;
    }
}

int total(int[] values, IntBinaryOperator op) {
    int result = values[0];
    for (int i = 1; i < values.length; i++) {
        result = op.applyAsInt(result, values[i]);
    }
    return result;
}

void main() {
    int[] values = {2, 3, 4};
    for (Op op : Op.values()) {
        IO.println("2 " + op.symbol + " 3 " + op.symbol + " 4 = " + total(values, op));
    }
    // enum の代わりに、ラムダ式も渡せる
    IO.println("最大 = " + total(values, (a, b) -> a > b ? a : b));
}
` },
        ],
      },
    ],
  },
  {
    title: "コレクション",
    samples: [
      {
        id: "list",
        title: "ArrayList の基本",
        files: [
          { name: "Main.java", code: String.raw`void main() {
    List<String> todo = new ArrayList<>();
    todo.add("買い物");
    todo.add("宿題");
    todo.add("掃除");
    todo.add(1, "洗濯");
    IO.println(todo + " " + todo.size() + "件");

    todo.remove("宿題");
    todo.set(0, "夕食の買い物");
    for (int i = 0; i < todo.size(); i++) {
        IO.println((i + 1) + ". " + todo.get(i));
    }
    IO.println("掃除はある? " + todo.contains("掃除"));
}
` },
        ],
      },
      {
        id: "map",
        title: "HashMap で単語を数える",
        files: [
          { name: "Main.java", code: String.raw`void main() {
    String text = "red blue red green blue red";
    Map<String, Integer> counts = new HashMap<>();
    for (String word : text.split(" ")) {
        counts.put(word, counts.getOrDefault(word, 0) + 1);
    }
    for (var entry : counts.entrySet()) {
        IO.println(entry.getKey() + ": " + "*".repeat(entry.getValue()));
    }
    // TreeMap は、キーの順に並ぶ
    IO.println(new TreeMap<>(counts));
}
` },
        ],
      },
      {
        id: "set-queue",
        title: "Set・Deque・PriorityQueue",
        files: [
          { name: "Main.java", code: String.raw`void main() {
    Set<Integer> unique = new TreeSet<>(List.of(5, 3, 8));
    unique.add(3);
    unique.add(1);
    IO.println("Set（重複なし・昇順）: " + unique);

    Deque<String> deque = new ArrayDeque<>();
    deque.push("1枚目");
    deque.push("2枚目");
    IO.println("最後に入れたものから出る: " + deque.pop());

    Queue<Integer> queue = new PriorityQueue<>(Comparator.reverseOrder());
    queue.addAll(List.of(20, 50, 30));
    while (!queue.isEmpty()) {
        System.out.print(queue.poll() + " ");
    }
    System.out.println();
}
` },
        ],
      },
      {
        id: "sort",
        title: "Comparator で並べ替え",
        files: [
          { name: "Main.java", code: String.raw`record Student(String name, int grade, int score) {}

void main() {
    List<Student> students = new ArrayList<>(List.of(
        new Student("Carol", 2, 88),
        new Student("Alice", 1, 88),
        new Student("Bob", 2, 95)
    ));
    // 点数の高い順、同じなら名前の順
    students.sort(Comparator.comparingInt(Student::score).reversed().thenComparing(Student::name));
    for (var s : students) {
        IO.println(s);
    }
}
` },
        ],
      },
    ],
  },
  {
    title: "ラムダ式と Stream",
    samples: [
      {
        id: "lambda",
        title: "ラムダ式と関数型インターフェース",
        files: [
          { name: "Main.java", code: String.raw`void main() {
    Function<Integer, Integer> square = x -> x * x;
    BiFunction<Integer, Integer, Integer> add = (a, b) -> a + b;
    Predicate<String> isLong = s -> s.length() > 4;
    Supplier<String> greeting = () -> "こんにちは";

    IO.println(square.apply(7));
    IO.println(square.andThen(x -> x + 1).apply(7));
    IO.println(add.apply(2, 3));
    IO.println(isLong.test("espresso") + " / " + isLong.negate().test("espresso"));
    IO.println(greeting.get());

    List<String> names = new ArrayList<>(List.of("b", "c", "a"));
    names.sort(String::compareTo);
    names.forEach(IO::println);
}
` },
        ],
      },
      {
        id: "stream",
        title: "Stream と Optional",
        files: [
          { name: "Main.java", code: String.raw`record Student(String name, int score) {}

void main() {
    var students = List.of(
        new Student("Alice", 95),
        new Student("Bob", 72),
        new Student("Carol", 88),
        new Student("Dave", 60)
    );

    var passed = students.stream()
        .filter(s -> s.score() >= 70)
        .sorted(Comparator.comparingInt(Student::score).reversed())
        .map(s -> "%s(%d点)".formatted(s.name(), s.score()))
        .collect(Collectors.joining(", "));
    IO.println("合格者（高得点順）: " + passed);

    var top = students.stream()
        .max(Comparator.comparingInt(Student::score))
        .map(Student::name)
        .orElse("該当なし");
    IO.println("トップ: " + top);

    int evenSum = IntStream.rangeClosed(1, 10)
        .filter(n -> n % 2 == 0)
        .sum();
    IO.println("1〜10 の偶数の合計: " + evenSum);
}
` },
        ],
      },
      {
        id: "stream-group",
        title: "Stream でグループ分けと集計",
        files: [
          { name: "Main.java", code: String.raw`record Sale(String shop, String item, int amount) {}

void main() {
    var sales = List.of(
        new Sale("東京", "コーヒー", 450),
        new Sale("大阪", "紅茶", 400),
        new Sale("東京", "ケーキ", 600),
        new Sale("大阪", "コーヒー", 450)
    );

    Map<String, Integer> byShop = sales.stream()
        .collect(Collectors.groupingBy(Sale::shop, TreeMap::new, Collectors.summingInt(Sale::amount)));
    IO.println("店ごとの合計: " + byShop);

    Map<Boolean, List<String>> byPrice = sales.stream()
        .collect(Collectors.partitioningBy(s -> s.amount() >= 450,
            Collectors.mapping(Sale::item, Collectors.toList())));
    IO.println("450円以上: " + byPrice.get(true));
    IO.println("450円未満: " + byPrice.get(false));

    var stats = sales.stream().mapToInt(Sale::amount).summaryStatistics();
    IO.println("最大 " + stats.getMax() + " / 平均 " + stats.getAverage());
}
` },
        ],
      },
    ],
  },
  {
    title: "標準ライブラリ",
    samples: [
      {
        id: "dates",
        title: "日付と期間の計算",
        files: [
          { name: "Main.java", code: String.raw`import java.time.*;
import java.time.format.DateTimeFormatter;
import java.time.temporal.ChronoUnit;

void main() {
    LocalDate start = LocalDate.of(2025, 4, 7);
    LocalDate end = LocalDate.of(2025, 7, 25);
    DateTimeFormatter format = DateTimeFormatter.ofPattern("yyyy年M月d日");
    IO.println(start.format(format) + " から " + end.format(format));

    long days = ChronoUnit.DAYS.between(start, end);
    Period period = Period.between(start, end);
    IO.println(days + "日間（" + period.getMonths() + "か月と" + period.getDays() + "日）");

    // 毎週の授業の日を数える
    int count = 0;
    for (LocalDate d = start; !d.isAfter(end); d = d.plusWeeks(1)) {
        count++;
    }
    IO.println(start.getDayOfWeek() + " の授業は " + count + "回");

    Duration lesson = Duration.ofMinutes(100);
    Duration total = lesson.multipliedBy(count);
    IO.println("合計 " + total.toHours() + "時間" + total.toMinutesPart() + "分");
}
` },
        ],
      },
      {
        id: "money",
        title: "BigDecimal で金額の計算",
        files: [
          { name: "Main.java", code: String.raw`import java.math.BigDecimal;
import java.math.RoundingMode;

void main() {
    // double では、小数の計算に誤差が出る
    IO.println(0.1 + 0.2);
    IO.println(new BigDecimal("0.1").add(new BigDecimal("0.2")));

    BigDecimal price = new BigDecimal("1980");
    BigDecimal taxRate = new BigDecimal("0.10");
    BigDecimal tax = price.multiply(taxRate).setScale(0, RoundingMode.DOWN);
    IO.println("税込 " + price.add(tax) + "円");

    BigDecimal perPerson = price.add(tax).divide(new BigDecimal("7"), 2, RoundingMode.HALF_UP);
    IO.println("7人で割ると " + perPerson + "円");
}
` },
        ],
      },
      {
        id: "log-regex",
        title: "正規表現で取り出す",
        files: [
          { name: "Main.java", code: String.raw`import java.util.regex.*;

void main() {
    String log = """
            2025-04-07 login aoi
            2025-04-08 logout ren
            不正な行
            2025-04-09 login mio
            """;
    Pattern pattern = Pattern.compile("(\\d{4})-(\\d{2})-(\\d{2}) (\\w+) (\\w+)");
    for (String line : log.lines().toList()) {
        Matcher m = pattern.matcher(line);
        if (m.matches()) {
            IO.println(m.group(5) + " が " + m.group(2) + "/" + m.group(3) + " に " + m.group(4));
        } else {
            IO.println("読めない行: " + line);
        }
    }
    IO.println("090-1234-5678".replaceAll("\\d{4}$", "****"));
}
` },
        ],
      },
    ],
  },
  {
    title: "例外処理",
    samples: [
      {
        id: "try-catch",
        title: "try-catch-finally",
        files: [
          { name: "Main.java", code: String.raw`void main() {
    var inputs = List.of("42", "abc", "100");
    for (var s : inputs) {
        try {
            int n = Integer.parseInt(s);
            IO.println(s + " -> 2倍すると " + (n * 2));
        } catch (NumberFormatException e) {
            IO.println("変換エラー: " + e.getMessage());
        } finally {
            IO.println("---");
        }
    }
}
` },
        ],
      },
      {
        id: "custom-exception",
        title: "自作の例外",
        files: [
          { name: "Main.java", code: String.raw`class InsufficientStockException extends Exception {
    private final int shortage;

    InsufficientStockException(String item, int shortage) {
        super(item + "が" + shortage + "個足りません");
        this.shortage = shortage;
    }

    int shortage() {
        return shortage;
    }
}

void order(String item, int stock, int count) throws InsufficientStockException {
    if (count > stock) {
        throw new InsufficientStockException(item, count - stock);
    }
    IO.println(item + "を" + count + "個注文しました");
}

void main() {
    try {
        order("ペン", 10, 3);
        order("ノート", 2, 5);
    } catch (InsufficientStockException e) {
        IO.println("注文エラー: " + e.getMessage() + "（あと" + e.shortage() + "個）");
    }
}
` },
        ],
      },
      {
        id: "try-resources",
        title: "try-with-resources",
        files: [
          { name: "Main.java", code: String.raw`class Resource implements AutoCloseable {
    private final String name;

    Resource(String name) {
        this.name = name;
        IO.println(name + " を開く");
    }

    @Override
    public void close() {
        IO.println(name + " を閉じる");
    }
}

void main() {
    try (var a = new Resource("A"); var b = new Resource("B")) {
        IO.println("処理中");
        throw new IllegalStateException("途中で失敗");
    } catch (IllegalStateException e) {
        IO.println("catch: " + e.getMessage());
    }
}
` },
        ],
      },
    ],
  },
  {
    title: "アルゴリズムと作品",
    samples: [
      {
        id: "primes",
        title: "素数（エラトステネスのふるい）",
        files: [
          { name: "Main.java", code: String.raw`void main() {
    int max = 100;
    boolean[] composite = new boolean[max + 1];
    for (int i = 2; i * i <= max; i++) {
        if (composite[i]) continue;
        for (int j = i * i; j <= max; j += i) {
            composite[j] = true;
        }
    }
    for (int i = 2; i <= max; i++) {
        if (!composite[i]) System.out.print(i + " ");
    }
    System.out.println();
}
` },
        ],
      },
      {
        id: "bubble-sort",
        title: "バブルソートの途中経過",
        files: [
          { name: "Main.java", code: String.raw`void main() {
    int[] a = { 5, 1, 4, 2, 3 };
    IO.println("開始:   " + Arrays.toString(a));
    for (int end = a.length - 1; end > 0; end--) {
        for (int i = 0; i < end; i++) {
            if (a[i] > a[i + 1]) {
                int tmp = a[i];
                a[i] = a[i + 1];
                a[i + 1] = tmp;
            }
        }
        IO.println((a.length - end) + "回目: " + Arrays.toString(a));
    }
}
` },
        ],
      },
      {
        id: "binary-search",
        title: "二分探索",
        files: [
          { name: "Main.java", code: String.raw`int binarySearch(int[] sorted, int target) {
    int low = 0;
    int high = sorted.length - 1;
    while (low <= high) {
        int mid = (low + high) / 2;
        IO.println("  " + low + "〜" + high + " の真ん中 " + mid + " 番目は " + sorted[mid]);
        if (sorted[mid] == target) return mid;
        if (sorted[mid] < target) {
            low = mid + 1;
        } else {
            high = mid - 1;
        }
    }
    return -1;
}

void main() {
    int[] data = { 2, 5, 8, 12, 16, 23, 38, 56, 72, 91 };
    IO.println("結果: " + binarySearch(data, 23));
    IO.println("結果: " + binarySearch(data, 40));
}
` },
        ],
      },
      {
        id: "hanoi",
        title: "ハノイの塔",
        files: [
          { name: "Main.java", code: String.raw`int moves = 0;

void hanoi(int n, String from, String to, String work) {
    if (n == 0) return;
    hanoi(n - 1, from, work, to);
    moves++;
    IO.println(moves + ". 円盤" + n + " を " + from + " から " + to + " へ");
    hanoi(n - 1, work, to, from);
}

void main() {
    hanoi(3, "A", "C", "B");
}
` },
        ],
      },
      {
        id: "maze",
        title: "迷路の最短経路（幅優先探索）",
        files: [
          { name: "Main.java", code: String.raw`record Pos(int row, int col) {}

void main() {
    String[] maze = {
        "S.#.....",
        ".##.###.",
        ".....#..",
        ".###.#.#",
        "...#...G"
    };
    int[][] distance = new int[maze.length][maze[0].length()];
    for (int[] row : distance) Arrays.fill(row, -1);

    Queue<Pos> queue = new ArrayDeque<>();
    queue.add(new Pos(0, 0));
    distance[0][0] = 0;
    int[][] directions = { { 1, 0 }, { -1, 0 }, { 0, 1 }, { 0, -1 } };

    while (!queue.isEmpty()) {
        Pos p = queue.remove();
        if (maze[p.row()].charAt(p.col()) == 'G') {
            IO.println("最短 " + distance[p.row()][p.col()] + " 歩でゴール");
            return;
        }
        for (int[] d : directions) {
            int r = p.row() + d[0];
            int c = p.col() + d[1];
            boolean inside = r >= 0 && r < maze.length && c >= 0 && c < maze[r].length();
            if (inside && maze[r].charAt(c) != '#' && distance[r][c] == -1) {
                distance[r][c] = distance[p.row()][p.col()] + 1;
                queue.add(new Pos(r, c));
            }
        }
    }
    IO.println("ゴールできません");
}
` },
        ],
      },
      {
        id: "life",
        title: "ライフゲーム",
        files: [
          { name: "Main.java", code: String.raw`void main() {
    boolean[][] cells = new boolean[7][7];
    int[][] glider = { { 0, 1 }, { 1, 2 }, { 2, 0 }, { 2, 1 }, { 2, 2 } };
    for (int[] g : glider) cells[g[0]][g[1]] = true;

    for (int generation = 0; generation < 4; generation++) {
        IO.println("第" + generation + "世代");
        for (boolean[] row : cells) {
            var line = new StringBuilder();
            for (boolean alive : row) line.append(alive ? "■" : "・");
            IO.println(line);
        }
        cells = next(cells);
    }
}

boolean[][] next(boolean[][] cells) {
    int size = cells.length;
    boolean[][] result = new boolean[size][size];
    for (int r = 0; r < size; r++) {
        for (int c = 0; c < size; c++) {
            int count = 0;
            for (int dr = -1; dr <= 1; dr++) {
                for (int dc = -1; dc <= 1; dc++) {
                    if (dr == 0 && dc == 0) continue;
                    if (cells[(r + dr + size) % size][(c + dc + size) % size]) count++;
                }
            }
            result[r][c] = count == 3 || (cells[r][c] && count == 2);
        }
    }
    return result;
}
` },
        ],
      },
      {
        id: "janken",
        title: "じゃんけん（入力と乱数）",
        stdin: "1\n",
        random: true,
        files: [
          { name: "Main.java", code: String.raw`import java.util.Random;
import java.util.Scanner;

public class Main {
    public static void main(String[] args) {
        String[] hands = { "グー", "チョキ", "パー" };
        Scanner sc = new Scanner(System.in);
        System.out.print("0:グー 1:チョキ 2:パー > ");
        int you = sc.nextInt();
        if (you < 0 || you > 2) {
            System.out.println("0〜2 で入力してください");
            return;
        }
        int com = new Random().nextInt(3);
        System.out.println("あなた: " + hands[you] + " / 相手: " + hands[com]);
        switch ((com - you + 3) % 3) {
            case 0 -> System.out.println("あいこです");
            case 1 -> System.out.println("あなたの勝ちです");
            default -> System.out.println("あなたの負けです");
        }
    }
}
` },
        ],
      },
      {
        id: "guess",
        title: "数当てゲーム（入力と乱数）",
        stdin: "50\n50\n50\n50\n50\n50\n50\n50\n50\n50\n",
        random: true,
        files: [
          { name: "Main.java", code: String.raw`void main() {
    int answer = (int) (Math.random() * 100) + 1;
    int tries = 0;
    IO.println("1〜100 の数を当ててください（10回まで）");
    while (tries < 10) {
        int guess = Integer.parseInt(IO.readln((tries + 1) + "回目: "));
        tries++;
        if (guess == answer) {
            IO.println("正解！ " + tries + "回で当たりました");
            return;
        }
        IO.println(guess < answer ? "もっと大きい数です" : "もっと小さい数です");
    }
    IO.println("残念。正解は " + answer + " でした");
}
` },
        ],
      },
    ],
  },
  {
    title: "複数ファイル",
    samples: [
      {
        id: "multi-file",
        title: "Main.java と Student.java",
        files: [
          { name: "Main.java", code: String.raw`import java.util.List;

public class Main {
    public static void main(String[] args) {
        var list = List.of(
            new Student("田中", 88),
            new Student("佐藤", 95),
            new Student("鈴木", 74)
        );
        for (var s : list) {
            IO.println(s.summary());
        }
    }
}
` },
          { name: "Student.java", code: String.raw`public class Student {
    String name;
    int score;

    public Student(String name, int score) {
        this.name = name;
        this.score = score;
    }

    public String summary() {
        return "%sさん: %d点".formatted(name, score);
    }
}
` },
        ],
      },
      {
        id: "multi-shop",
        title: "インターフェースを分けたレジ",
        files: [
          { name: "Main.java", code: String.raw`import java.util.List;

public class Main {
    public static void main(String[] args) {
        List<Discount> discounts = List.of(new NoDiscount(), new PercentDiscount(20));
        for (Discount d : discounts) {
            System.out.println(d.name() + ": " + d.apply(1500) + "円");
        }
    }
}
` },
          { name: "Discount.java", code: String.raw`public interface Discount {
    String name();

    int apply(int price);
}
` },
          { name: "NoDiscount.java", code: String.raw`public class NoDiscount implements Discount {
    @Override
    public String name() {
        return "割引なし";
    }

    @Override
    public int apply(int price) {
        return price;
    }
}
` },
          { name: "PercentDiscount.java", code: String.raw`public class PercentDiscount implements Discount {
    private final int percent;

    public PercentDiscount(int percent) {
        this.percent = percent;
    }

    @Override
    public String name() {
        return percent + "%引き";
    }

    @Override
    public int apply(int price) {
        return price * (100 - percent) / 100;
    }
}
` },
        ],
      },
    ],
  },
  {
    title: "エラーの表示",
    samples: [
      {
        id: "error-type",
        title: "型の間違い（コンパイルエラー）",
        files: [
          { name: "Main.java", code: String.raw`void main() {
    int count = "3";
    String name = 100;
    IO.println(count + name);
}
` },
        ],
      },
      {
        id: "error-file",
        title: "別のファイルにあるエラー",
        files: [
          { name: "Main.java", code: String.raw`public class Main {
    public static void main(String[] args) {
        System.out.println(new Calculator().divide(10, 0));
    }
}
` },
          { name: "Calculator.java", code: String.raw`public class Calculator {
    public int divide(int a, int b) {
        return a / b;
    }
}
` },
        ],
      },
      {
        id: "error-null",
        title: "null のメソッド呼び出し（実行時エラー）",
        files: [
          { name: "Main.java", code: String.raw`void main() {
    Map<String, String> phone = new HashMap<>();
    phone.put("田中", "03-0000-0000");
    String number = phone.get("鈴木");    // 登録がないので null
    IO.println(number.length());
}
` },
        ],
      },
      {
        id: "error-loop",
        title: "無限ループの停止",
        endless: true,
        files: [
          { name: "Main.java", code: String.raw`void main() {
    IO.println("無限ループを開始します...");
    int count = 0;
    while (true) {
        count++;
    }
}
` },
        ],
      },
    ],
  },
];
