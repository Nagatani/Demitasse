use demitasse_core::{compile, compile_files};
use demitasse_core::diagnostic::DiagnosticKind;
use demitasse_vm::{Vm, VmConfig, VmOutcome};

fn run_ok(src: &str) -> String {
    run_ok_with_inputs(src, &[])
}

fn run_ok_with_inputs(src: &str, inputs: &[&str]) -> String {
    let prog = compile(src).unwrap_or_else(|diags| {
        let msg: Vec<String> = diags.iter().map(|d| d.to_string()).collect();
        panic!("コンパイルに失敗しました:\n{}", msg.join("\n"));
    });
    let mut vm = Vm::new(prog, VmConfig::default());
    match vm.run_with_inputs(inputs) {
        VmOutcome::Finished { .. } => vm.take_output(),
        other => panic!("正常終了を期待しましたが {:?} になりました", other),
    }
}

#[test]
fn compact_source_file_hello() {
    let out = run_ok(
        r#"
        void main() {
            IO.println("Hello, Espresso!");
        }
        "#,
    );
    assert_eq!(out, "Hello, Espresso!\n");
}

#[test]
fn classic_main_class_compat() {
    let out = run_ok(
        r#"
        public class Main {
            public static void main(String[] args) {
                IO.print("Java ");
                IO.println(25);
                IO.println();
                IO.println("OK");
            }
        }
        "#,
    );
    assert_eq!(out, "Java 25\n\nOK\n");
}

#[test]
fn types_var_final_and_promotions() {
    let out = run_ok(
        r#"
        void main() {
            final int base = 10;
            var d = base + 2.5;
            var flag = d > 12;
            var msg = "result=" + d + ", flag=" + flag;
            String empty = null;
            IO.println(msg);
            IO.println(empty == null);
            IO.println(empty);
        }
        "#,
    );
    assert_eq!(out, "result=12.5, flag=true\ntrue\nnull\n");
}

#[test]
fn operators_compound_update_ternary_and_short_circuit() {
    let out = run_ok(
        r#"
        boolean sideEffect() {
            IO.println("SHOULD NOT RUN");
            return true;
        }

        void main() {
            int x = 10;
            x += 5;
            x -= 3;
            x *= 2;
            x /= 4;
            x %= 4;
            IO.println(x); // (10+5-3)*2/4%4 = 24/4%4 = 6%4 = 2

            int a = 5;
            IO.println(a++); // 5
            IO.println(a);   // 6
            IO.println(++a); // 7
            IO.println(a--); // 7
            IO.println(--a); // 5

            String s = "Hi";
            s += " ";
            s += 2026;
            IO.println(s);

            // Short-circuit
            boolean b1 = false && sideEffect();
            boolean b2 = true || sideEffect();
            IO.println(b1);
            IO.println(b2);

            // Ternary
            var label = (a == 5) ? "five" : "other";
            IO.println(label);
        }
        "#,
    );
    assert_eq!(out, "2\n5\n6\n7\n7\n5\nHi 2026\nfalse\ntrue\nfive\n");
}

#[test]
fn control_flow_loops_break_continue() {
    let out = run_ok(
        r#"
        void main() {
            int sum = 0;
            for (int i = 1; i <= 10; i++) {
                if (i % 2 == 0) {
                    continue;
                }
                if (i > 7) {
                    break;
                }
                sum += i;
            }
            IO.println(sum); // 1 + 3 + 5 + 7 = 16

            int w = 3;
            while (w > 0) {
                IO.print(w);
                w--;
            }
            IO.println();

            int dw = 0;
            do {
                dw++;
            } while (dw < 3);
            IO.println(dw);
        }
        "#,
    );
    assert_eq!(out, "16\n321\n3\n");
}

#[test]
fn methods_and_recursion() {
    let out = run_ok(
        r#"
        void main() {
            IO.println(fib(10));
            IO.println(add(3, 4.5));
        }

        int fib(int n) {
            if (n <= 1) {
                return n;
            }
            return fib(n - 1) + fib(n - 2);
        }

        double add(int a, double b) {
            return a + b;
        }
        "#,
    );
    assert_eq!(out, "55\n7.5\n");
}

#[test]
fn io_readln_and_parse_numbers() {
    let out = run_ok_with_inputs(
        r#"
        void main() {
            var name = IO.readln("名前: ");
            var age = Integer.parseInt(IO.readln("年齢: "));
            var height = Double.parseDouble(IO.readln());
            IO.println(name + "さんは来年で" + (age + 1) + "歳、身長" + height + "cm");
        }
        "#,
        &["太郎", "18", "172.5"],
    );
    assert_eq!(out, "名前: 年齢: 太郎さんは来年で19歳、身長172.5cm\n");
}

#[test]
fn infinite_loop_is_stopped_safely() {
    let prog = compile(
        r#"
        void main() {
            while (true) {
            }
        }
        "#,
    )
    .unwrap();
    let config = VmConfig {
        max_steps: 500,
        ..VmConfig::default()
    };
    let mut vm = Vm::new(prog, config);
    match vm.run() {
        VmOutcome::RuntimeError(diag) => {
            assert_eq!(diag.kind, DiagnosticKind::Runtime);
            assert_eq!(diag.exception.as_deref(), Some("StepLimitExceeded"));
            assert!(diag.message.contains("無限ループ"));
        }
        other => panic!("ステップ上限エラーを期待しましたが {:?} でした", other),
    }
}

#[test]
fn infinite_recursion_is_stopped_safely() {
    let prog = compile(
        r#"
        void boom(int n) {
            boom(n + 1);
        }
        void main() {
            boom(0);
        }
        "#,
    )
    .unwrap();
    let mut vm = Vm::new(prog, VmConfig::default());
    match vm.run() {
        VmOutcome::RuntimeError(diag) => {
            assert_eq!(diag.kind, DiagnosticKind::Runtime);
            assert!(diag.message.contains("無限再帰"));
        }
        other => panic!("再帰上限エラーを期待しましたが {:?} でした", other),
    }
}

#[test]
fn runtime_div_by_zero_and_parse_error() {
    let prog = compile(
        r#"
        void main() {
            int x = 10 / 0;
            IO.println(x);
        }
        "#,
    )
    .unwrap();
    let mut vm = Vm::new(prog, VmConfig::default());
    match vm.run() {
        VmOutcome::RuntimeError(diag) => {
            assert_eq!(diag.span.line, 3);
            assert!(diag.message.contains("0 で割る"));
        }
        other => panic!("ゼロ除算エラーを期待しましたが {:?} でした", other),
    }

    let prog2 = compile(
        r#"
        void main() {
            int n = Integer.parseInt("abc");
            IO.println(n);
        }
        "#,
    )
    .unwrap();
    let mut vm2 = Vm::new(prog2, VmConfig::default());
    match vm2.run() {
        VmOutcome::RuntimeError(diag) => {
            assert!(diag.message.contains("変換できません"));
        }
        other => panic!("NumberFormatException を期待しましたが {:?} でした", other),
    }
}

#[test]
fn compile_errors_have_clear_japanese_messages() {
    let err_final = compile(
        r#"
        void main() {
            final int x = 1;
            x = 2;
        }
        "#,
    )
    .unwrap_err();
    assert!(err_final[0].message.contains("final"));

    let err_type = compile(
        r#"
        void main() {
            int x = "hello";
        }
        "#,
    )
    .unwrap_err();
    assert!(err_type[0].message.contains("型が一致しません"));

    let err_var_null = compile(
        r#"
        void main() {
            var x = null;
        }
        "#,
    )
    .unwrap_err();
    assert!(err_var_null[0].message.contains("推論できません"));

    let err_break = compile(
        r#"
        void main() {
            break;
        }
        "#,
    )
    .unwrap_err();
    assert!(err_break[0].message.contains("break"));
}

#[test]
fn fizzbuzz_and_nested_scopes() {
    let out = run_ok(
        r#"
        void main() {
            for (int i = 1; i <= 15; i++) {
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
            // Same variable name `i` in a separate loop scope
            int count = 0;
            for (int i = 0; i < 3; i++) {
                count += i;
            }
            IO.println("count=" + count);
        }
        "#,
    );
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines[0], "1");
    assert_eq!(lines[2], "Fizz");
    assert_eq!(lines[4], "Buzz");
    assert_eq!(lines[14], "FizzBuzz");
    assert_eq!(lines[15], "count=3");
}

#[test]
fn do_while_continue_and_double_ops() {
    let out = run_ok(
        r#"
        void main() {
            int i = 0;
            int sum = 0;
            do {
                i++;
                if (i == 2) {
                    continue;
                }
                sum += i;
            } while (i < 4);
            IO.println(sum); // 1 + 3 + 4 = 8

            double x = 1.5;
            x++;
            x *= 2;
            IO.println(x); // 5.0
        }
        "#,
    );
    assert_eq!(out, "8\n5.0\n");
}

#[test]
fn char_type_casts_system_out_and_math() {
    let out = run_ok(
        r#"
        public class Main {
            public static void main(String[] args) {
                char c = 'A';
                int code = c;
                c++;
                char next = (char) (code + 2);
                System.out.print(c);
                System.out.println(next);
                System.out.println("code=" + code);

                System.out.println(Math.abs(-42));
                System.out.println(Math.max(3, 9));
                System.out.println(Math.min(2.5, 1.5));
                System.out.println((int) Math.sqrt(81));
                System.out.println((int) Math.pow(2, 10));
                System.out.println(Math.floor(3.9));
                System.out.println(Math.ceil(3.1));
                System.out.println(Math.round(3.5));
                System.out.println(Math.PI > 3.14 && Math.PI < 3.15);

                double r = Math.random();
                System.out.println(r >= 0.0 && r < 1.0);
            }
        }
        "#,
    );
    assert_eq!(
        out,
        "BC\ncode=65\n42\n9\n1.5\n9\n1024\n3.0\n4.0\n4\ntrue\ntrue\n"
    );
}

#[test]
fn arrays_1d_2d_and_arrays_utilities() {
    let out = run_ok(
        r#"
        void reverse(int[] arr) {
            int l = 0;
            int r = arr.length - 1;
            while (l < r) {
                int tmp = arr[l];
                arr[l] = arr[r];
                arr[r] = tmp;
                l++;
                r--;
            }
        }

        void main() {
            int[] nums = { 5, 2, 9, 1, 5 };
            nums[0] += 1;
            Arrays.sort(nums);
            IO.println(Arrays.toString(nums));
            reverse(nums);
            IO.println(Arrays.toString(nums));

            String[] names = new String[2];
            names[0] = "B";
            names[1] = "A";
            Arrays.sort(names);
            IO.println(Arrays.toString(names));

            int[][] grid = new int[2][3];
            for (int r = 0; r < grid.length; r++) {
                for (int c = 0; c < grid[r].length; c++) {
                    grid[r][c] = r * 10 + c;
                }
            }
            IO.println(Arrays.deepToString(grid));

            int[][] lit = { {1, 2}, {3, 4} };
            IO.println(lit[1][0]);
        }
        "#,
    );
    assert_eq!(
        out,
        "[1, 2, 5, 6, 9]\n[9, 6, 5, 2, 1]\n[A, B]\n[[0, 1, 2], [10, 11, 12]]\n3\n"
    );
}

#[test]
fn array_out_of_bounds_error() {
    let prog = compile(
        r#"
        void main() {
            int[] a = { 1, 2 };
            IO.println(a[5]);
        }
        "#,
    )
    .unwrap();
    let mut vm = Vm::new(prog, VmConfig::default());
    match vm.run() {
        VmOutcome::RuntimeError(diag) => {
            assert!(diag.message.contains("範囲外"));
        }
        other => panic!("範囲外エラーを期待しましたが {:?} でした", other),
    }
}

#[test]
fn string_methods_comprehensive() {
    let out = run_ok(
        r#"
        void main() {
            String s = "  Hello, Java 25!  ";
            String t = s.trim();
            IO.println(t);
            IO.println(t.length());
            IO.println(t.charAt(7));
            IO.println(t.substring(7));
            IO.println(t.substring(7, 11));
            IO.println(t.equals("Hello, Java 25!"));
            IO.println(t.equalsIgnoreCase("hello, java 25!"));
            IO.println(t.contains("Java"));
            IO.println(t.indexOf("Java"));
            IO.println(t.indexOf("Rust"));
            IO.println(t.replace("Java", "Espresso"));
            IO.println("abc".toUpperCase());
            IO.println("XYZ".toLowerCase());
            IO.println("".isEmpty());
            IO.println(t.isEmpty());

            String[] parts = "apple,banana,cherry".split(",");
            IO.println(parts.length);
            IO.println(Arrays.toString(parts));
        }
        "#,
    );
    assert_eq!(
        out,
        "Hello, Java 25!\n15\nJ\nJava 25!\nJava\ntrue\ntrue\ntrue\n7\n-1\nHello, Espresso 25!\nABC\nxyz\ntrue\nfalse\n3\n[apple, banana, cherry]\n"
    );
}

#[test]
fn switch_classic_and_arrow_syntax() {
    let out = run_ok(
        r#"
        void main() {
            // Classic switch with fallthrough & break
            for (int i = 1; i <= 4; i++) {
                switch (i) {
                    case 1:
                    case 2:
                        IO.println("small:" + i);
                        break;
                    case 3:
                        IO.print("three-");
                    default:
                        IO.println("other:" + i);
                }
            }

            // Arrow switch with String and multiple labels
            String[] days = { "Mon", "Sat", "Sun", "Wed" };
            for (int i = 0; i < days.length; i++) {
                switch (days[i]) {
                    case "Sat", "Sun" -> IO.println(days[i] + "=weekend");
                    case "Mon" -> {
                        IO.println("Monday!");
                    }
                    default -> IO.println(days[i] + "=weekday");
                }
            }
        }
        "#,
    );
    assert_eq!(
        out,
        "small:1\nsmall:2\nthree-other:3\nother:4\nMonday!\nSat=weekend\nSun=weekend\nWed=weekday\n"
    );
}

#[test]
fn list_arraylist_and_foreach_loops() {
    let out = run_ok(
        r#"
        void main() {
            List<String> fruits = new ArrayList<>();
            fruits.add("apple");
            fruits.add("banana");
            fruits.add(1, "orange");
            IO.println(fruits);
            IO.println(fruits.size());
            IO.println(fruits.contains("orange"));
            IO.println(fruits.set(0, "grape"));
            IO.println(fruits.remove(2));
            IO.println(fruits);

            var nums = List.of(10, 20, 30);
            int sum = 0;
            for (var n : nums) {
                sum += n;
            }
            IO.println(sum);

            int[] arr = { 1, 2, 3, 4 };
            int prod = 1;
            for (int x : arr) {
                if (x == 3) {
                    continue;
                }
                prod *= x;
            }
            IO.println(prod);

            fruits.clear();
            IO.println(fruits.isEmpty());
        }
        "#,
    );
    assert_eq!(
        out,
        "[apple, orange, banana]\n3\ntrue\napple\nbanana\n[grape, orange]\n60\n8\ntrue\n"
    );
}

#[test]
fn classes_inheritance_super_override_and_records() {
    let out = run_ok(
        r#"
        class Animal {
            String name;

            Animal(String name) {
                this.name = name;
            }

            String speak() {
                return name + " makes a sound";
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
                return super.speak() + " -> Woof! (" + breed + ")";
            }

            @Override
            public String toString() {
                return "Dog(" + name + ")";
            }
        }

        record Point(int x, int y) {
            int sum() {
                return x + y;
            }
        }

        void main() {
            Animal a = new Dog("Pochi", "Shiba");
            IO.println(a.speak());
            IO.println(a);

            var p1 = new Point(3, 4);
            var p2 = new Point(3, 4);
            IO.println(p1);
            IO.println(p1.x() + "," + p1.y() + " sum=" + p1.sum());
            IO.println(p1.equals(p2));

            List<Point> pts = new ArrayList<>();
            pts.add(p1);
            pts.add(new Point(10, 20));
            for (var p : pts) {
                IO.println(p.sum());
            }
        }
        "#,
    );
    assert_eq!(
        out,
        "Pochi makes a sound -> Woof! (Shiba)\nDog(Pochi)\nPoint[x=3, y=4]\n3,4 sum=7\ntrue\n7\n30\n"
    );
}

#[test]
fn try_catch_finally_handles_runtime_exceptions() {
    let out = run_ok(
        r#"
        int riskyDiv(int a, int b) {
            return a / b;
        }

        void main() {
            try {
                int x = riskyDiv(10, 0);
                IO.println(x);
            } catch (ArithmeticException e) {
                IO.println("caught arith");
                IO.println(e.getMessage().equals("/ by zero"));
            } finally {
                IO.println("finally1");
            }

            try {
                int n = Integer.parseInt("not-a-number");
                IO.println(n);
            } catch (ArithmeticException e) {
                IO.println("wrong catch");
            } catch (NumberFormatException e) {
                IO.println("caught number format");
            }

            try {
                int[] a = { 1, 2 };
                IO.println(a[10]);
            } catch (Exception e) {
                IO.println("caught generic");
            }
        }
        "#,
    );
    assert_eq!(
        out,
        "caught arith\ntrue\nfinally1\ncaught number format\ncaught generic\n"
    );
}

#[test]
fn numeric_types_formatting_string_extras_and_list_remove_value() {
    let out = run_ok(
        r#"
        void main() {
            int largeInt = 130;
            byte b = (byte) largeInt;
            long l = 100L;
            double d = 3.141592654d;
            IO.println(b);
            IO.println(l);
            IO.println("int=%d, f=%.2f".formatted(10, d));
            System.out.printf("pad=%04d%n", 7);
            System.err.println("err-ok");
            IO.println("  hi  ".strip());
            IO.println(String.valueOf(42) + "!");

            List<String> list = new ArrayList<>(List.of("A", "B", "C"));
            IO.println(list.remove("B"));
            IO.println(list);
        }
        "#,
    );
    assert_eq!(
        out,
        "-126\n100\nint=10, f=3.14\npad=0007\nhi\n42!\ntrue\n[A, C]\n"
    );
}

#[test]
fn top_level_vars_static_members_final_class_and_compact_record() {
    let out = run_ok(
        r#"
        String greeting = "Hello";

        public final class MathUtils {
            public static final double PI = 3.14;
            public static int count = 0;

            public static double circleArea(double r) {
                count++;
                return PI * r * r;
            }
        }

        record Box(int size) {
            public Box {
                if (size < 0) {
                    size = 0;
                }
            }
        }

        void main() {
            IO.println(greeting + "!");
            IO.println(MathUtils.PI);
            IO.println(MathUtils.circleArea(2.0));
            IO.println(MathUtils.count);
            var b = new Box(-5);
            IO.println(b);
        }
        "#,
    );
    assert_eq!(out, "Hello!\n3.14\n12.56\n1\nBox[size=0]\n");
}

#[test]
fn throw_throws_object_cast_and_instanceof() {
    let out = run_ok(
        r#"
        class Animal {
            String name;
            Animal(String name) { this.name = name; }
        }

        class Cat extends Animal {
            Cat(String name) { super(name); }
            String meow() { return name + ": meow"; }
        }

        void validate(int x) throws IllegalArgumentException {
            if (x < 0) {
                throw new IllegalArgumentException("negative: " + x);
            }
        }

        void main() {
            try {
                validate(-5);
            } catch (IllegalArgumentException e) {
                IO.println(e.getMessage());
            }

            Object obj = new Cat("Tama");
            IO.println(obj instanceof Animal);
            IO.println(obj instanceof Cat);
            IO.println(obj instanceof String);
            Cat c = (Cat) obj;
            IO.println(c.meow());

            try {
                String bad = (String) obj;
                IO.println(bad);
            } catch (ClassCastException e) {
                IO.println("cast failed");
            }
        }
        "#,
    );
    assert_eq!(
        out,
        "negative: -5\ntrue\ntrue\nfalse\nTama: meow\ncast failed\n"
    );
}

#[test]
fn set_and_map_collections() {
    let out = run_ok(
        r#"
        void main() {
            Set<String> tags = new HashSet<>();
            IO.println(tags.add("Java"));
            IO.println(tags.add("Rust"));
            IO.println(tags.add("Java"));
            IO.println(tags.size());
            IO.println(tags.contains("Rust"));
            tags.remove("Java");
            for (var t : tags) {
                IO.println("tag=" + t);
            }

            Map<String, Integer> scores = new HashMap<>();
            scores.put("Alice", 90);
            scores.put("Bob", 85);
            scores.put("Alice", 95);
            IO.println(scores.get("Alice"));
            IO.println(scores.getOrDefault("Charlie", 0));
            IO.println(scores.containsKey("Bob"));
            IO.println(scores.size());
            int total = 0;
            for (var k : scores.keySet()) {
                total += scores.get(k);
            }
            IO.println(total);

            var fixed = Map.of("x", 1, "y", 2);
            IO.println(fixed.get("x") + fixed.get("y"));
        }
        "#,
    );
    assert_eq!(
        out,
        "true\ntrue\nfalse\n2\ntrue\ntag=Rust\n95\n0\ntrue\n2\n180\n3\n"
    );
}

#[test]
fn enum_constants_fields_methods_values_and_switch() {
    let out = run_ok(
        r#"
        enum Signal {
            RED("止まれ"),
            YELLOW("注意"),
            GREEN("進め");

            private final String message;

            Signal(String message) {
                this.message = message;
            }

            String getMessage() {
                return message;
            }
        }

        void main() {
            for (var s : Signal.values()) {
                IO.println(s.ordinal() + ":" + s.name() + "=" + s.getMessage());
            }
            Signal cur = Signal.GREEN;
            switch (cur) {
                case RED -> IO.println("stop");
                case YELLOW -> IO.println("caution");
                case GREEN -> IO.println("go:" + cur);
            }
        }
        "#,
    );
    assert_eq!(
        out,
        "0:RED=止まれ\n1:YELLOW=注意\n2:GREEN=進め\ngo:GREEN\n"
    );
}

#[test]
fn interfaces_default_methods_and_abstract_classes() {
    let out = run_ok(
        r#"
        interface Shape {
            double area();
            default String describe() {
                return "area=" + area();
            }
        }

        abstract class NamedShape implements Shape {
            String name;
            NamedShape(String name) {
                this.name = name;
            }
            abstract String kind();
        }

        class Rect extends NamedShape {
            double w;
            double h;
            Rect(String name, double w, double h) {
                super(name);
                this.w = w;
                this.h = h;
            }
            @Override
            public double area() {
                return w * h;
            }
            @Override
            String kind() {
                return "Rect";
            }
        }

        record Circle(double r) implements Shape {
            @Override
            public double area() {
                return 3.0 * r * r;
            }
        }

        void main() {
            List<Shape> shapes = new ArrayList<>();
            shapes.add(new Rect("box", 3.0, 4.0));
            shapes.add(new Circle(2.0));
            for (var s : shapes) {
                IO.println(s.describe());
                IO.println(s instanceof Shape);
            }
            NamedShape ns = new Rect("r", 2.0, 5.0);
            IO.println(ns.kind() + ":" + ns.name + ":" + ns.area());
        }
        "#,
    );
    assert_eq!(
        out,
        "area=12.0\ntrue\narea=12.0\ntrue\nRect:r:10.0\n"
    );
}

#[test]
fn switch_expression_text_blocks_and_string_builder() {
    let out = run_ok(
        r#"
        String grade(int score) {
            return switch (score / 10) {
                case 10, 9 -> "A";
                case 8 -> "B";
                case 7 -> {
                    var msg = "C";
                    yield msg;
                }
                default -> "D";
            };
        }

        void main() {
            IO.println(grade(95));
            IO.println(grade(72));
            IO.println(grade(50));

            String block = """
                    line1
                    line2
                    """;
            IO.print(block);

            var sb = new StringBuilder("abc");
            sb.append("-").append(123);
            IO.println(sb.toString());
            IO.println(sb.length());
            IO.println(sb.reverse().toString());
        }
        "#,
    );
    assert_eq!(out, "A\nC\nD\nline1\nline2\nabc-123\n7\n321-cba\n");
}

#[test]
fn multi_file_compilation_across_classes() {
    let prog = compile_files(&[
        (
            "Student.java",
            r#"
            public class Student {
                String name;
                int score;
                Student(String name, int score) {
                    this.name = name;
                    this.score = score;
                }
                String summary() {
                    return name + ":" + score;
                }
            }
            "#,
        ),
        (
            "Main.java",
            r#"
            public class Main {
                public static void main(String[] args) {
                    var s = new Student("Taro", 92);
                    IO.println(s.summary());
                }
            }
            "#,
        ),
    ])
    .unwrap();
    let mut vm = Vm::new(prog, VmConfig::default());
    match vm.run() {
        VmOutcome::Finished { .. } => assert_eq!(vm.take_output(), "Taro:92\n"),
        other => panic!("unexpected outcome: {:?}", other),
    }
}

#[test]
fn constructor_overloading_and_this_chaining() {
    let out = run_ok(
        r#"
        class Book {
            String title;
            int price;

            Book(String title, int price) {
                this.title = title;
                this.price = price;
            }

            Book(String title) {
                this(title, 1000);
            }

            Book() {
                this("Untitled");
            }

            String info() {
                return title + ":" + price;
            }
        }

        void main() {
            var b1 = new Book("Java", 2500);
            var b2 = new Book("Rust");
            var b3 = new Book();
            IO.println(b1.info());
            IO.println(b2.info());
            IO.println(b3.info());
        }
        "#,
    );
    assert_eq!(out, "Java:2500\nRust:1000\nUntitled:1000\n");
}

#[test]
fn method_overloading_and_polymorphic_override() {
    let out = run_ok(
        r#"
        class Printer {
            String format(int x) {
                return "int:" + x;
            }
            String format(double x) {
                return "double:" + x;
            }
            String format(String s, int n) {
                return s.repeat(n);
            }
        }

        class FancyPrinter extends Printer {
            @Override
            String format(int x) {
                return "[" + x + "]";
            }
        }

        int add(int a, int b) {
            return a + b;
        }
        double add(double a, double b) {
            return a + b;
        }

        void main() {
            IO.println(add(2, 3));
            IO.println(add(1.5, 2.5));

            Printer p = new FancyPrinter();
            IO.println(p.format(42));
            IO.println(p.format(3.5));
            IO.println(p.format("ha", 3));
        }
        "#,
    );
    assert_eq!(out, "5\n4.0\n[42]\ndouble:3.5\nhahaha\n");
}

#[test]
fn lambdas_closures_method_refs_and_functional_interfaces() {
    let out = run_ok(
        r#"
        @FunctionalInterface
        interface Calc {
            int apply(int a, int b);
        }

        void main() {
            int factor = 10;
            Calc mulPlus = (a, b) -> a * b + factor;
            IO.println(mulPlus.apply(3, 4));

            Predicate<String> isEmpty = String::isEmpty;
            Predicate<String> nonEmpty = isEmpty.negate();
            IO.println(isEmpty.test(""));
            IO.println(nonEmpty.test("Java"));

            Function<String, Integer> parser = Integer::parseInt;
            Function<Integer, Integer> times2 = x -> x * 2;
            Function<String, Integer> parseAndDouble = parser.andThen(times2);
            IO.println(parseAndDouble.apply("21"));

            Consumer<String> printer = IO::println;
            printer.accept("via method ref");

            Supplier<String> sup = () -> "supplied";
            IO.println(sup.get());
        }
        "#,
    );
    assert_eq!(out, "22\ntrue\ntrue\n42\nvia method ref\nsupplied\n");
}

#[test]
fn optional_creation_retrieval_and_transformations() {
    let out = run_ok(
        r#"
        Optional<String> findUser(int id) {
            if (id == 1) {
                return Optional.of("Alice");
            }
            return Optional.empty();
        }

        void main() {
            var u1 = findUser(1);
            var u2 = findUser(99);
            IO.println(u1.isPresent());
            IO.println(u2.isEmpty());
            IO.println(u1.orElse("Guest"));
            IO.println(u2.orElseGet(() -> "Generated"));

            u1.ifPresent(name -> IO.println("Hello " + name));
            u2.ifPresentOrElse(
                name -> IO.println("Found " + name),
                () -> IO.println("Not found")
            );

            var upperLen = u1
                .filter(s -> s.length() > 3)
                .map(String::toUpperCase)
                .map(s -> s + "!")
                .orElse("NONE");
            IO.println(upperLen);

            var optNull = Optional.ofNullable(null);
            IO.println(optNull);
        }
        "#,
    );
    assert_eq!(
        out,
        "true\ntrue\nAlice\nGenerated\nHello Alice\nNot found\nALICE!\nOptional.empty\n"
    );
}

#[test]
fn stream_api_collectors_and_comparator() {
    let out = run_ok(
        r#"
        record Student(String name, int score) {}

        void main() {
            var nums = List.of(5, 2, 8, 2, 9, 1, 8, 3);
            var processed = nums.stream()
                .distinct()
                .filter(n -> n >= 3)
                .sorted()
                .map(n -> n * 10)
                .toList();
            IO.println(processed);

            int sum = IntStream.rangeClosed(1, 10)
                .filter(n -> n % 2 == 0)
                .sum();
            IO.println(sum);

            var students = List.of(
                new Student("Bob", 80),
                new Student("Alice", 95),
                new Student("Carol", 80)
            );
            var topNames = students.stream()
                .sorted(Comparator.comparingInt(Student::score).reversed()
                    .thenComparing(Comparator.comparing(Student::name)))
                .map(Student::name)
                .collect(Collectors.joining(", "));
            IO.println(topNames);

            IO.println(nums.stream().anyMatch(n -> n > 8));
            IO.println(nums.stream().allMatch(n -> n > 0));
            IO.println(nums.stream().reduce(0, (a, b) -> a + b));
        }
        "#,
    );
    assert_eq!(
        out,
        "[30, 50, 80, 90]\n30\nAlice, Bob, Carol\ntrue\ntrue\n38\n"
    );
}

#[test]
fn pattern_matching_instanceof_and_switch() {
    let out = run_ok(
        r#"
        record Circle(double r) {}
        record Rect(double w, double h) {}

        String describe(Object obj) {
            return switch (obj) {
                case null -> "null";
                case String s when s.length() > 3 -> "long:" + s.toUpperCase();
                case String s -> "short:" + s;
                case Integer n when n > 0 -> "pos:" + n;
                case Integer n -> "nonpos:" + n;
                case Circle c -> "circle:" + c.r();
                case Rect r -> "rect:" + (r.w() * r.h());
                default -> "other";
            };
        }

        void main() {
            Object a = "hello";
            if (a instanceof String s && s.length() == 5) {
                IO.println(s.toUpperCase());
            }
            Object b = 42;
            IO.println(b instanceof Integer n ? n * 2 : 0);

            IO.println(describe(null));
            IO.println(describe("hi"));
            IO.println(describe("espresso"));
            IO.println(describe(10));
            IO.println(describe(-3));
            IO.println(describe(new Circle(2.5)));
            IO.println(describe(new Rect(3.0, 4.0)));
        }
        "#,
    );
    assert_eq!(
        out,
        "HELLO\n84\nnull\nshort:hi\nlong:ESPRESSO\npos:10\nnonpos:-3\ncircle:2.5\nrect:12.0\n"
    );
}

#[test]
fn java_util_objects_collections_arrays_deque_random_uuid_joiner() {
    let out = run_ok(
        r#"
        import java.util.*;

        void main() {
            IO.println(Objects.equals("a", "a"));
            IO.println(Objects.equals(null, "a"));
            IO.println(Objects.isNull(null));
            IO.println(Objects.nonNull("x"));
            IO.println(Objects.requireNonNullElse(null, "fallback"));
            IO.println(Objects.toString(null, "N/A"));

            var list = new ArrayList<Integer>(Arrays.asList(5, 2, 8, 1, 2));
            Collections.sort(list);
            IO.println(list);
            Collections.reverse(list);
            IO.println(list);
            IO.println(Collections.min(list) + ":" + Collections.max(list) + ":" + Collections.frequency(list, 2));

            int[] arr = {10, 20, 30};
            int[] copy = Arrays.copyOf(arr, 5);
            IO.println(Arrays.toString(copy));
            IO.println(Arrays.equals(arr, Arrays.copyOfRange(copy, 0, 3)));

            Deque<String> dq = new ArrayDeque<>();
            dq.offer("first");
            dq.offer("second");
            dq.addFirst("zero");
            IO.println(dq.pollFirst() + "," + dq.pollLast() + "," + dq.peek());

            Map<String, Integer> map = new LinkedHashMap<>();
            map.put("a", 1);
            map.putIfAbsent("a", 99);
            map.computeIfAbsent("b", k -> k.length() * 10);
            map.merge("a", 5, (x, y) -> x + y);
            IO.println(map.get("a") + ":" + map.get("b"));

            Random r1 = new Random(12345);
            Random r2 = new Random(12345);
            IO.println(r1.nextInt(100) == r2.nextInt(100));

            UUID id = UUID.randomUUID();
            IO.println(id.toString().length() == 36);

            StringJoiner sj = new StringJoiner(", ", "[", "]");
            sj.add("Java").add("25").add("Espresso");
            IO.println(sj.toString());
        }
        "#,
    );
    assert_eq!(
        out,
        "true\nfalse\ntrue\ntrue\nfallback\nN/A\n[1, 2, 2, 5, 8]\n[8, 5, 2, 2, 1]\n1:8:2\n[10, 20, 30, 0, 0]\ntrue\nzero,second,first\n6:10\ntrue\ntrue\n[Java, 25, Espresso]\n"
    );
}

#[test]
fn java_math_bigdecimal_and_biginteger() {
    let out = run_ok(
        r#"
        import java.math.BigDecimal;
        import java.math.BigInteger;
        import java.math.RoundingMode;

        void main() {
            var a = new BigDecimal("0.1");
            var b = new BigDecimal("0.2");
            var sum = a.add(b);
            IO.println(sum);
            IO.println(sum.compareTo(new BigDecimal("0.3")) == 0);

            var price = new BigDecimal("1000");
            var tax = price.multiply(new BigDecimal("0.10")).setScale(0, RoundingMode.HALF_UP);
            IO.println(price.add(tax));

            var div = BigDecimal.ONE.divide(new BigDecimal("3"), 4, RoundingMode.HALF_UP);
            IO.println(div);
            IO.println(new BigDecimal("2.5").setScale(0, RoundingMode.HALF_EVEN));
            IO.println(new BigDecimal("3.5").setScale(0, RoundingMode.HALF_EVEN));

            var big = new BigInteger("123456789012345678901234567890");
            IO.println(big.multiply(BigInteger.TWO));
            IO.println(BigInteger.valueOf(2).pow(64));
            IO.println(BigInteger.valueOf(48).gcd(BigInteger.valueOf(18)));
        }
        "#,
    );
    assert_eq!(
        out,
        "0.3\ntrue\n1100\n0.3333\n2\n4\n246913578024691357802469135780\n18446744073709551616\n6\n"
    );
}

#[test]
fn java_time_comprehensive() {
    let out = run_ok(
        r#"
        import java.time.*;
        import java.time.format.DateTimeFormatter;
        import java.time.temporal.ChronoUnit;

        void main() {
            LocalDate d = LocalDate.of(2024, 2, 28);
            IO.println(d.isLeapYear());
            IO.println(d.plusDays(1));
            IO.println(d.plusDays(2));
            IO.println(d.getDayOfWeek());

            LocalTime t = LocalTime.of(14, 30, 5);
            IO.println(t.plusMinutes(45));

            LocalDateTime dt = d.atTime(t);
            DateTimeFormatter fmt = DateTimeFormatter.ofPattern("yyyy/MM/dd HH:mm:ss");
            IO.println(dt.format(fmt));

            LocalDate parsed = LocalDate.parse("2025-12-25");
            Period p = Period.between(LocalDate.of(2024, 2, 28), parsed);
            IO.println(p.getYears() + "y" + p.getMonths() + "m" + p.getDays() + "d");

            Duration dur = Duration.between(LocalTime.of(9, 0), LocalTime.of(17, 30));
            IO.println(dur.toHours() + "h/" + dur.toMinutes() + "m");

            IO.println(ChronoUnit.DAYS.between(LocalDate.of(2025, 1, 1), LocalDate.of(2025, 1, 31)));

            Instant inst = Instant.ofEpochSecond(0);
            IO.println(inst.plusSeconds(3661));
        }
        "#,
    );
    assert_eq!(
        out,
        "true\n2024-02-29\n2024-03-01\nWEDNESDAY\n15:15:05\n2024/02/28 14:30:05\n1y9m27d\n8h/510m\n30\n1970-01-01T01:01:01Z\n"
    );
}

#[test]
fn stream_collectors_and_java_lang_extras() {
    let out = run_ok(
        r#"
        import java.util.*;
        import java.util.stream.*;

        record Item(String cat, String name, int price) {}

        void main() {
            var items = List.of(
                new Item("fruit", "apple", 120),
                new Item("fruit", "banana", 80),
                new Item("drink", "tea", 150)
            );
            var counts = items.stream().collect(Collectors.groupingBy(Item::cat, Collectors.counting()));
            IO.println(counts.get("fruit") + ":" + counts.get("drink"));

            var totals = items.stream().collect(Collectors.groupingBy(Item::cat, Collectors.summingInt(Item::price)));
            IO.println(totals.get("fruit") + ":" + totals.get("drink"));

            var priceMap = items.stream().collect(Collectors.toMap(Item::name, Item::price));
            IO.println(priceMap.get("apple") + ":" + priceMap.get("tea"));

            String joined = items.stream().map(Item::name).collect(Collectors.joining(", ", "[", "]"));
            IO.println(joined);

            var seq = Stream.iterate(1, n -> n <= 5, n -> n + 1)
                .takeWhile(n -> n < 4)
                .toList();
            IO.println(seq);

            IO.println(String.join("-", "a", "b", "c"));
            IO.println(Character.isDigit('7') + ":" + Character.toUpperCase('a'));
            IO.println(Integer.toHexString(255) + ":" + Integer.toBinaryString(10));
            IO.println(Math.clamp(15, 0, 10));
        }
        "#,
    );
    assert_eq!(
        out,
        "2:1\n200:150\n120:150\n[apple, banana, tea]\n[1, 2, 3]\na-b-c\ntrue:A\nff:1010\n10\n"
    );
}

#[test]
fn java_util_regex_pattern_matcher_and_string_regex() {
    let out = run_ok(
        r##"
        import java.util.regex.*;
        import java.util.Arrays;

        void main() {
            IO.println("2025-12-21".matches("\\d{4}-\\d{2}-\\d{2}"));
            IO.println("hello123world456".replaceAll("\\d+", "#"));
            IO.println("2025-12-21".replaceFirst("(\\d{4})-(\\d{2})-(\\d{2})", "$2/$3/$1"));

            Pattern p = Pattern.compile("([a-z]+)=(\\d+)", Pattern.CASE_INSENSITIVE);
            Matcher m = p.matcher("Apple=120, Banana=80, Tea=150");
            while (m.find()) {
                IO.println(m.group(1) + ":" + m.group(2));
            }
            IO.println(Arrays.toString(Pattern.compile("[,\\s]+").split("a, b  c,d")));
        }
        "##,
    );
    assert_eq!(
        out,
        "true\nhello#world#\n12/21/2025\nApple:120\nBanana:80\nTea:150\n[a, b, c, d]\n"
    );
}

#[test]
fn java_util_scanner_base64_hexformat_bitset_stats() {
    let out = run_ok(
        r#"
        import java.util.*;
        import java.util.stream.IntStream;

        void main() {
            Scanner sc = new Scanner("Java 25 3.14 true");
            IO.println(sc.next() + ":" + sc.nextInt() + ":" + sc.nextDouble() + ":" + sc.nextBoolean());

            String encoded = Base64.getEncoder().encodeToString("Espresso!".getBytes());
            IO.println(encoded);
            String decoded = new String(Base64.getDecoder().decode(encoded));
            IO.println(decoded);

            var hex = HexFormat.ofDelimiter(":").withUpperCase();
            IO.println(hex.formatHex("AB".getBytes()));

            BitSet bs1 = new BitSet();
            bs1.set(1);
            bs1.set(3);
            bs1.set(5);
            BitSet bs2 = new BitSet();
            bs2.set(3);
            bs2.set(4);
            bs1.and(bs2);
            IO.println(bs1 + ":" + bs1.cardinality());

            var stats = IntStream.of(10, 20, 30, 40).summaryStatistics();
            IO.println(stats.getCount() + ":" + stats.getSum() + ":" + stats.getMin() + ":" + stats.getMax() + ":" + stats.getAverage());

            OptionalInt oi = OptionalInt.of(77);
            IO.println(oi.getAsInt() + ":" + OptionalInt.empty().orElse(-1));
        }
        "#,
    );
    assert_eq!(
        out,
        "Java:25:3.14:true\nRXNwcmVzc28h\nEspresso!\n41:42\n{3}:1\n4:100:10:40:25.0\n77:-1\n"
    );
}

#[test]
fn java_io_in_memory_and_charsets() {
    let out = run_ok(
        r#"
        import java.io.*;
        import java.nio.charset.StandardCharsets;

        void main() throws IOException {
            var sw = new StringWriter();
            var pw = new PrintWriter(sw);
            pw.println("line1");
            pw.println("line2");
            pw.print("line3");

            var br = new BufferedReader(new StringReader(sw.toString()));
            IO.println(br.readLine());
            IO.println(br.lines().toList());

            var baos = new ByteArrayOutputStream();
            baos.write("Hello".getBytes(StandardCharsets.UTF_8));
            baos.write(33);
            IO.println(baos.size() + ":" + baos.toString(StandardCharsets.UTF_8));

            var bais = new ByteArrayInputStream(baos.toByteArray());
            IO.println(bais.available() + ":" + new String(bais.readAllBytes(), StandardCharsets.UTF_8));
            IO.println(StandardCharsets.UTF_8.name());
        }
        "#,
    );
    assert_eq!(
        out,
        "line1\n[line2, line3]\n6:Hello!\n6:Hello!\nUTF-8\n"
    );
}

#[test]
fn java_text_and_time_complements() {
    let out = run_ok(
        r###"
        import java.text.*;
        import java.time.*;

        void main() {
            DecimalFormat df = new DecimalFormat("#,##0.00");
            IO.println(df.format(1234567.8));
            IO.println(NumberFormat.getPercentInstance().format(0.75));
            IO.println(NumberFormat.getCurrencyInstance().format(1980));

            Year y = Year.of(2024);
            IO.println(y.isLeap() + ":" + y.length() + ":" + y.plusYears(1));

            YearMonth ym = YearMonth.of(2024, 2);
            IO.println(ym + ":" + ym.lengthOfMonth() + ":" + ym.atEndOfMonth());

            MonthDay md = MonthDay.of(12, 25);
            IO.println(md.atYear(2025));

            ZonedDateTime zdt = ZonedDateTime.of(LocalDateTime.of(2025, 12, 21, 22, 30, 0), ZoneId.of("Asia/Tokyo"));
            IO.println(zdt);
            IO.println(zdt.toLocalDate() + " " + zdt.getZone().getId());
        }
        "###,
    );
    assert_eq!(
        out,
        "1,234,567.80\n75%\n￥1,980\ntrue:366:2025\n2024-02:29:2024-02-29\n2025-12-25\n2025-12-21T22:30+09:00[Asia/Tokyo]\n2025-12-21 Asia/Tokyo\n"
    );
}

#[test]
fn sealed_classes_interfaces_permits_and_non_sealed() {
    let out = run_ok(
        r#"
        sealed interface Shape permits Circle, Rect, Poly {
            double area();
        }
        record Circle(double r) implements Shape {
            public double area() { return 3.0 * r * r; }
        }
        final class Rect implements Shape {
            double w;
            double h;
            Rect(double w, double h) { this.w = w; this.h = h; }
            public double area() { return w * h; }
        }
        non-sealed class Poly implements Shape {
            public double area() { return 0.0; }
        }
        class Triangle extends Poly {
            double b;
            double h;
            Triangle(double b, double h) { this.b = b; this.h = h; }
            @Override
            public double area() { return b * h / 2.0; }
        }

        void main() {
            List<Shape> shapes = List.of(new Circle(2.0), new Rect(3.0, 4.0), new Triangle(6.0, 4.0));
            for (Shape s : shapes) {
                IO.println(s.area());
            }
        }
        "#,
    );
    assert_eq!(out, "12.0\n12.0\n12.0\n");

    // Verify permits violation produces a clear compile error
    let err = demitasse_core::compile(
        r#"
        sealed interface Expr permits Lit {}
        record Lit(int v) implements Expr {}
        record Bad(int v) implements Expr {}
        void main() {}
        "#,
    )
    .unwrap_err();
    assert!(
        err.iter().any(|d| d.message.contains("permits")),
        "expected permits error, got: {:?}",
        err
    );
}

#[test]
fn record_deconstruction_patterns_instanceof_and_switch() {
    let out = run_ok(
        r#"
        sealed interface Expr permits Num, Add, Mul {}
        record Num(int v) implements Expr {}
        record Add(Expr left, Expr right) implements Expr {}
        record Mul(Expr left, Expr right) implements Expr {}

        record Point(int x, int y) {}
        record Line(Point a, Point b) {}

        int eval(Expr e) {
            return switch (e) {
                case Num(int v) -> v;
                case Add(Expr l, Expr r) -> eval(l) + eval(r);
                case Mul(Expr l, Expr r) -> eval(l) * eval(r);
                default -> 0;
            };
        }

        void main() {
            Object obj = new Point(3, 4);
            if (obj instanceof Point(int x, int y)) {
                IO.println(x + "," + y);
            }
            Object line = new Line(new Point(1, 2), new Point(5, 6));
            if (line instanceof Line(Point(var x1, _), Point(var x2, int y2))) {
                IO.println(x1 + ":" + x2 + ":" + y2);
            }
            Expr tree = new Mul(new Add(new Num(2), new Num(3)), new Num(4));
            IO.println(eval(tree));
        }
        "#,
    );
    assert_eq!(out, "3,4\n1:5:6\n20\n");
}

#[test]
fn user_defined_generics_classes_records_interfaces_and_methods() {
    let out = run_ok(
        r#"
        class Box<T> {
            T value;
            Box(T value) { this.value = value; }
            T get() { return value; }
            void set(T value) { this.value = value; }
        }

        record Pair<A, B>(A first, B second) {}

        interface Transformer<T, R> {
            R transform(T input);
        }

        class StrLen implements Transformer<String, Integer> {
            @Override
            public Integer transform(String input) {
                return input.length();
            }
        }

        <T> T identity(T x) {
            return x;
        }

        <T> List<T> pairList(T a, T b) {
            return List.of(a, b);
        }

        void main() {
            Box<String> sb = new Box<>("hello");
            String s = sb.get();
            IO.println(s.toUpperCase());

            Box<Integer> ib = new Box<Integer>(10);
            int n = ib.get();
            IO.println(n + 5);

            var p = new Pair<>("age", 25);
            String k = p.first();
            int v = p.second();
            IO.println(k + "=" + v);

            Transformer<String, Integer> tr = new StrLen();
            int len = tr.transform("espresso");
            IO.println(len);

            String idS = identity("Java25");
            int idN = identity(99);
            IO.println(idS + ":" + idN);
            IO.println(pairList("x", "y"));
        }
        "#,
    );
    assert_eq!(out, "HELLO\n15\nage=25\n8\nJava25:99\n[x, y]\n");
}

#[test]
fn varargs_unnamed_variables_and_try_with_resources() {
    let out = run_ok(
        r#"
        import java.io.*;

        int sum(int... nums) {
            int total = 0;
            for (int n : nums) total += n;
            return total;
        }

        String joinWith(String sep, String... items) {
            return String.join(sep, items);
        }

        class MyResource {
            String label;
            MyResource(String label) { this.label = label; IO.println("open:" + label); }
            void close() { IO.println("close:" + label); }
        }

        void main() throws IOException {
            IO.println(sum());
            IO.println(sum(1, 2, 3, 4));
            int[] arr = {10, 20};
            IO.println(sum(arr));
            IO.println(joinWith("-", "a", "b", "c"));

            // Unnamed variables `_` (Java 22+)
            int _ = 1;
            var _ = "ignored";
            int count = 0;
            for (var _ : List.of("x", "y", "z")) {
                count++;
            }
            IO.println("count=" + count);

            try {
                Integer.parseInt("bad");
            } catch (NumberFormatException _) {
                IO.println("caught");
            }

            // try-with-resources (reverse close order)
            try (var r1 = new MyResource("A"); var r2 = new MyResource("B")) {
                IO.println("work");
            }
            try (var br = new BufferedReader(new StringReader("hello\nworld"))) {
                IO.println(br.readLine());
            }
        }
        "#,
    );
    assert_eq!(
        out,
        "0\n10\n30\na-b-c\ncount=3\ncaught\nopen:A\nopen:B\nwork\nclose:B\nclose:A\nhello\n"
    );
}

#[test]
fn bitwise_and_shift_operators() {
    let out = run_ok(
        r#"
        void main() {
            IO.println((0xF0 & 0x0F) + ":" + (0xF0 | 0x0F) + ":" + (0b1010 ^ 0b1100));
            IO.println(~0);
            IO.println((1 << 4) + ":" + (32 >> 2) + ":" + (-1 >>> 24));
            IO.println((true ^ false) + ":" + (true ^ true));
        }
        "#,
    );
    assert_eq!(out, "0:255:6\n-1\n16:8:255\ntrue:false\n");
}

#[test]
fn nested_generics_toarray_optional_stream_and_null_checks() {
    let out = run_ok(
        r#"
        import java.util.*;

        record User(String name) {}

        void main() {
            User u = null;
            IO.println(u == null);
            List<String> list = new ArrayList<>();
            IO.println(list != null);
            list.add("a");
            list.add("b");
            list.replaceAll(s -> s.toUpperCase());
            IO.println(list);

            var nested = new HashMap<String, List<Integer>>();
            nested.put("nums", List.of(1, 2, 3));
            IO.println(nested);

            String[] arr = list.stream().toArray(String[]::new);
            IO.println(Arrays.toString(arr));

            var opt = Optional.of("hello");
            IO.println(opt.orElseThrow());
            IO.println(opt.stream().toList());
            IO.println(Optional.empty().stream().toList());
            IO.println(new User("Alice").hashCode() == new User("Alice").hashCode());
        }
        "#,
    );
    assert_eq!(
        out,
        "true\ntrue\n[A, B]\n{nums=[1, 2, 3]}\n[A, B]\nhello\n[hello]\n[]\ntrue\n"
    );
}

#[test]
fn custom_exceptions_and_print_stack_trace() {
    let out = run_ok(
        r#"
        import java.util.Optional;

        class InsufficientFundsException extends Exception {
            InsufficientFundsException(String message) {
                super(message);
            }
        }

        void withdraw(int balance, int amount) throws InsufficientFundsException {
            if (amount > balance) {
                throw new InsufficientFundsException("残高不足: " + amount);
            }
        }

        void main() {
            try {
                withdraw(100, 500);
            } catch (InsufficientFundsException e) {
                IO.println("caught:" + e.getMessage());
                e.printStackTrace();
            }

            try {
                Optional.empty().orElseThrow(() -> new IllegalStateException("missing value"));
            } catch (Exception e) {
                IO.println("opt:" + e.getMessage());
            }
        }
        "#,
    );
    assert_eq!(
        out,
        "caught:残高不足: 500\nopt:missing value\n"
    );
}

#[test]
fn anonymous_classes_qualified_nested_types_and_enum_collections() {
    let out = run_ok(
        r#"
        import java.util.*;

        interface Greeter {
            String greet(String name);
        }

        class Outer {
            static class Inner {
                int val;
                Inner(int val) { this.val = val; }
                int get() { return val; }
            }
        }

        enum Color { RED, GREEN, BLUE }

        void main() {
            Greeter g = new Greeter() {
                @Override
                public String greet(String name) {
                    return "Hello, " + name + "!";
                }
            };
            IO.println(g.greet("Espresso"));

            Runnable r = new Runnable() {
                @Override
                public void run() {
                    IO.println("ran!");
                }
            };
            r.run();

            var words = new ArrayList<String>(List.of("bbb", "a", "cc"));
            words.sort(new Comparator<String>() {
                @Override
                public int compare(String a, String b) {
                    return a.length() - b.length();
                }
            });
            IO.println(words);

            Outer.Inner inner = new Outer.Inner(42);
            IO.println(inner.get());

            Set<Color> all = EnumSet.allOf(Color.class);
            IO.println(all.size());
            Map<Color, String> cmap = new EnumMap<>(Color.class);
            cmap.put(Color.RED, "赤");
            IO.println(cmap.get(Color.RED));
        }
        "#,
    );
    assert_eq!(out, "Hello, Espresso!\nran!\n[a, cc, bbb]\n42\n3\n赤\n");
}

#[test]
fn map_entry_arraylist_ref_and_nested_collections() {
    let out = run_ok(
        r#"
        import java.util.*;
        import java.util.function.Supplier;

        void main() {
            Map<String, Integer> scores = new LinkedHashMap<>();
            scores.put("Alice", 95);
            scores.put("Bob", 80);
            for (Map.Entry<String, Integer> e : scores.entrySet()) {
                String k = e.getKey();
                int v = e.getValue();
                IO.println(k + "=" + v);
            }

            Supplier<List<String>> mkList = ArrayList::new;
            List<String> created = mkList.get();
            created.add("ok");
            IO.println(created);

            List<List<String>> nested = List.of(List.of("a", "b"), List.of("c"));
            var flat = nested.stream().flatMap(l -> l.stream()).toList();
            IO.println(flat);
        }
        "#,
    );
    assert_eq!(out, "Alice=95\nBob=80\n[ok]\n[a, b, c]\n");
}

#[test]
fn enum_bodies_inner_classes_comparators_and_covariant_arrays() {
    let out = run_ok(
        r#"
        import java.util.*;

        interface Printable {
            String label();
        }

        enum Operation implements Printable {
            PLUS("+") {
                @Override
                public double apply(double x, double y) { return x + y; }
            },
            TIMES("*") {
                @Override
                public double apply(double x, double y) { return x * y; }
            };
            private final String sym;
            Operation(String sym) { this.sym = sym; }
            public abstract double apply(double x, double y);
            @Override
            public String label() { return sym; }
        }

        class Outer {
            private String msg = "hello-outer";
            public enum Color { RED, GREEN }
            public class Inner {
                public String read() { return msg; }
            }
        }

        class Student implements Printable {
            String name;
            int grade;
            Student(String name, int grade) { this.name = name; this.grade = grade; }
            String getName() { return name; }
            int getGrade() { return grade; }
            @Override
            public String label() { return name + ":" + grade; }
        }

        class Pool implements AutoCloseable {
            @Override
            public void close() { IO.println("closed"); }
        }

        public class Main {
            static String joinLabels(Printable[] items) {
                StringBuilder sb = new StringBuilder();
                for (int i = 0; i < items.length; i++) {
                    if (i > 0) sb.append(",");
                    sb.append(items[i].label());
                }
                return sb.toString();
            }

            static double sumNums(List<? extends Number> nums) {
                double t = 0.0;
                for (Number n : nums) t += n.doubleValue();
                return t;
            }

            public static void main(String[] args) {
                IO.println(Operation.PLUS.apply(6.0, 2.0) + " " + Operation.TIMES.apply(6.0, 2.0));
                Outer o = new Outer();
                Outer.Inner inner = o.new Inner();
                IO.println(inner.read() + " " + Outer.Color.values().length);

                Object obj = o;
                IO.println(obj.getClass());

                Student[] students = { new Student("Bob", 1), new Student("Alice", 2), new Student("Amy", 1) };
                IO.println(joinLabels(students));

                String[] names = {"Alice", "Bob", "Charlie"};
                Arrays.sort(names, new Comparator<String>() {
                    @Override
                    public int compare(String a, String b) { return b.compareTo(a); }
                });
                IO.println(Arrays.toString(names));

                List<Integer> ints = List.of(1, 2, 3);
                IO.println(sumNums(ints));

                List<Student> slist = new ArrayList<>(Arrays.asList(students));
                slist.sort(Comparator.comparing(Student::getGrade).thenComparing(Student::getName));
                IO.println(slist.get(0).getName() + "," + slist.get(1).getName() + "," + slist.get(2).getName());

                Optional<String> opt = Optional.<String>empty();
                IO.println(opt.orElse("empty"));

                try (Pool p = new Pool()) {
                    IO.println("in-try");
                }
            }
        }
        "#,
    );
    assert_eq!(
        out,
        "8.0 12.0\nhello-outer 2\nclass Outer\nBob:1,Alice:2,Amy:1\n[Charlie, Bob, Alice]\n6.0\nAmy,Bob,Alice\nempty\nin-try\nclosed\n"
    );
}

#[test]
fn extending_builtin_collections_list_set_and_map() {
    let out = run_ok(
        r#"
        import java.util.*;

        class MyStack extends ArrayList<String> {
            public void push(String item) { add(item); }
            public String pop() {
                if (isEmpty()) throw new EmptyStackException();
                return remove(size() - 1);
            }
            public String peek() {
                if (isEmpty()) throw new EmptyStackException();
                return get(size() - 1);
            }
        }

        class CountingList extends ArrayList<String> {
            private int addCount = 0;
            @Override
            public boolean add(String e) {
                addCount++;
                return super.add(e);
            }
            public int getAddCount() { return addCount; }
        }

        class MySet extends HashSet<String> {
            public boolean addUpper(String s) { return add(s.toUpperCase()); }
        }

        class MyMap extends HashMap<String, Integer> {
            public void increment(String k) { put(k, getOrDefault(k, 0) + 1); }
        }

        public class Main {
            public static void main(String[] args) {
                MyStack st = new MyStack();
                st.push("a");
                st.push("b");
                st.add(1, "x");
                IO.println(st.peek() + " " + st.pop() + " " + st.size() + " " + st);

                CountingList cl = new CountingList();
                cl.add("one");
                cl.add("two");
                IO.println(cl.getAddCount() + " " + cl.size() + " " + cl.get(0));

                MySet ms = new MySet();
                ms.addUpper("hi");
                IO.println(ms.contains("HI") + " " + ms.size());

                MyMap mm = new MyMap();
                mm.increment("k");
                mm.increment("k");
                IO.println(mm.get("k") + " " + mm.containsKey("k"));
            }
        }
        "#,
    );
    assert_eq!(out, "b b 2 [a, x]\n2 2 one\ntrue 1\n2 true\n");
}

#[test]
fn exercises_coverage_arrays_records_iterator_enums_and_stdlib() {
    let out = run_ok(
        r#"
        import java.util.*;

        interface A { default String tag() { return "A"; } }
        interface B extends A { @Override default String tag() { return "B"; } }
        interface C extends A { @Override default String tag() { return "C"; } }
        class D implements B, C {
            @Override
            public String tag() { return B.super.tag() + "+" + C.super.tag(); }
        }

        enum Priority {
            LOW, MEDIUM, HIGH;
            static int countAll() { return values().length; }
        }

        record Tile(double width, double height) {
            public static final double DEFAULT_SIZE = 1.0;
            public Tile(double side) { this(side, side); }
            public static class Helper {
                public static String label(Tile t) { return t.width() + "x" + t.height(); }
            }
        }

        public class Main {
            static int findPositive(int[] arr) {
                int i = 0;
                while (true) {
                    if (i >= arr.length) return -1;
                    if (arr[i] > 0) return arr[i];
                    i++;
                }
            }

            static int classify(String unit) {
                return switch (unit) {
                    case "A" -> 1;
                    case "B" -> 2;
                    default -> throw new IllegalArgumentException("bad:" + unit);
                };
            }

            static void record(String msg) {
                IO.println("rec:" + msg);
            }

            public static void main(String[] args) {
                // Comma-separated locals, array ++, jagged 2D array, arr.clone()
                int a = 1, b = 2;
                int[] counts = {10, 20};
                counts[0]++;
                int[] cloned = counts.clone();
                cloned[0] = 99;
                int[][] jagged = new int[2][];
                jagged[0] = new int[] {a, b};
                IO.println(counts[0] + " " + cloned[0] + " " + jagged[0][1]);

                // while(true) return analysis, Collection.equals
                IO.println(findPositive(new int[] {-1, 0, 7}) + " " + List.of(1, 2).equals(List.of(1, 2)));

                // Interface.super, contextual record(), switch expr throw, record aux ctor + nested class + local record
                IO.println(new D().tag());
                record("ok");
                Tile t = new Tile(3.0);
                record LocalPair(String k, int v) {}
                LocalPair lp = new LocalPair(Tile.Helper.label(t), classify("B"));
                IO.println(lp.k() + " " + lp.v());

                // Iterator with remove(), EnumSet.range/complementOf, Enum.compareTo & Arrays.sort(enum[])
                List<String> list = new ArrayList<>(Arrays.asList("a", "b", "c"));
                Iterator<String> it = list.iterator();
                while (it.hasNext()) {
                    if (it.next().equals("b")) it.remove();
                }
                IO.println(list);

                Priority[] ps = {Priority.HIGH, Priority.LOW, Priority.MEDIUM};
                Arrays.sort(ps);
                IO.println(ps[0] + "," + ps[1] + "," + ps[2] + " " + (Priority.LOW.compareTo(Priority.HIGH) < 0) + " " + Priority.countAll());
                Set<Priority> range = EnumSet.range(Priority.LOW, Priority.MEDIUM);
                Set<Priority> comp = EnumSet.complementOf(range);
                IO.println(range.size() + " " + comp.size());

                // TreeMap descendingMap/firstKey/lastKey, diamond var map, hashCode, Math.floorDiv/floorMod, Integer.bitCount
                var map = new HashMap<>();
                map.put("b", 2);
                map.put("a", 1);
                IO.println(map.firstKey() + " " + map.lastKey() + " " + map.descendingMap().size());
                IO.println(Integer.hashCode(42) + " " + Integer.bitCount(7) + " " + Math.floorDiv(-7, 3) + " " + Math.floorMod(-7, 3));
                IO.println(("abc".hashCode() == "abc".hashCode()) + " " + (Double.hashCode(1.5) == Double.hashCode(1.5)));

                // Exception type + getClass()
                List<Exception> errs = new ArrayList<>();
                try {
                    classify("Z");
                } catch (Exception e) {
                    errs.add(e);
                    IO.println(errs.size() + " " + (e.getClass() != null));
                }
            }
        }
        "#,
    );
    assert_eq!(
        out,
        "11 99 2\n7 true\nB+C\nrec:ok\n3.0x3.0 2\n[a, c]\nLOW,MEDIUM,HIGH true 3\n2 1\na b 2\n42 3 -3 2\ntrue true\n1 true\n"
    );
}

#[test]
fn string_split_uses_regex_and_java_semantics() {
    let out = run_ok(
        r#"
        void main() {
            String[] a = "1 2   3\t4".split("\\s+");
            IO.println(a.length + ":" + Arrays.toString(a));

            String[] b = "".split(",");
            IO.println(b.length + ":" + Arrays.toString(b));

            String[] c = "".split("");
            IO.println(c.length + ":" + Arrays.toString(c));

            String[] d = "abc".split("");
            IO.println(d.length + ":" + Arrays.toString(d));

            String[] e = "a,b,,".split(",");
            IO.println(e.length + ":" + Arrays.toString(e));

            String[] f = ",,,".split(",");
            IO.println(f.length + ":" + Arrays.toString(f));

            String[] g = "a,b,,".split(",", -1);
            IO.println(g.length + ":" + Arrays.toString(g));

            String[] h = "a,b,c".split(",", 2);
            IO.println(h.length + ":" + Arrays.toString(h));
        }
        "#,
    );
    assert_eq!(
        out,
        "4:[1, 2, 3, 4]\n1:[]\n1:[]\n3:[a, b, c]\n2:[a, b]\n0:[]\n4:[a, b, , ]\n2:[a, b,c]\n"
    );
}

#[test]
fn java_double_tostring_and_string_format_spec() {
    let out = run_ok(
        r#"
        void main() {
            IO.println(1e10);
            IO.println(1.0E-5);
            IO.println(12345678.0);
            IO.println(123456789012.345);
            IO.println(1e21);
            IO.println(Double.MAX_VALUE);
            IO.println(Double.MIN_VALUE);
            IO.println(0.001);
            IO.println(0.0009);
            IO.println(-0.0);
            IO.println(String.format("%,d|%e|%E|%.0f %.0f|%,.2f", 1234567, 12345.678, 0.00123, 0.5, 1.5, 1234567.895));
        }
        "#,
    );
    assert_eq!(
        out,
        "1.0E10\n1.0E-5\n1.2345678E7\n1.23456789012345E11\n1.0E21\n1.7976931348623157E308\n4.9E-324\n0.001\n9.0E-4\n-0.0\n1,234,567|1.234568e+04|1.230000E-03|1 2|1,234,567.90\n"
    );
}

#[test]
fn stderr_separation_system_exit_and_exception_field() {
    let prog = compile(
        r#"
        void main() {
            System.err.println("warn");
            IO.println("out");
            System.err.printf("code=%d%n", 7);
            System.exit(42);
            IO.println("never");
        }
        "#,
    )
    .expect("compile ok");
    let mut vm = Vm::new(prog, VmConfig::default());
    let outcome = vm.run();
    assert_eq!(vm.take_output(), "out\n");
    assert_eq!(vm.take_stderr(), "warn\ncode=7\n");
    match outcome {
        VmOutcome::Finished { exit_code, .. } => assert_eq!(exit_code, 42),
        other => panic!("expected Finished(42), got {:?}", other),
    }

    let prog2 = compile(
        r#"
        void main() {
            int x = 1 / 0;
            IO.println(x);
        }
        "#,
    )
    .expect("compile ok");
    let mut vm2 = Vm::new(prog2, VmConfig::default());
    match vm2.run() {
        VmOutcome::RuntimeError(diag) => {
            assert_eq!(diag.exception.as_deref(), Some("ArithmeticException"));
            assert!(diag.to_json().contains("\"exception\":\"ArithmeticException\""));
        }
        other => panic!("expected RuntimeError, got {:?}", other),
    }
}

#[test]
fn stdin_system_in_eof_and_crlf() {
    // 1. IO.readln() with CRLF, no trailing newline, and EOF -> null
    let prog1 = compile(
        r#"
        void main() {
            String line;
            while ((line = IO.readln()) != null) {
                IO.println(line.length() + ":" + line);
            }
        }
        "#,
    )
    .expect("compile ok");
    let mut vm1 = Vm::new(prog1, VmConfig::default());
    vm1.set_stdin("abc\r\ndef\nghi".to_string());
    assert!(matches!(vm1.run(), VmOutcome::Finished { .. }));
    assert_eq!(vm1.take_output(), "3:abc\n3:def\n3:ghi\n");

    // 2. Interactive provide_input with CRLF + provide_eof()
    let prog2 = compile(
        r#"
        void main() {
            String a = IO.readln();
            String b = IO.readln();
            IO.println(a.length() + ":" + a + ":" + (b == null));
        }
        "#,
    )
    .expect("compile ok");
    let mut vm2 = Vm::new(prog2, VmConfig::default());
    assert!(matches!(vm2.run(), VmOutcome::WaitingForInput { .. }));
    vm2.provide_input("hello\r\n".to_string());
    assert!(matches!(vm2.run(), VmOutcome::WaitingForInput { .. }));
    vm2.provide_eof();
    assert!(matches!(vm2.run(), VmOutcome::Finished { .. }));
    assert_eq!(vm2.take_output(), "5:hello:true\n");

    // 3. Scanner(System.in) and BufferedReader(new InputStreamReader(System.in))
    // JDK と同じく、Scanner が先に読み込んだ分は、BufferedReader では読めない
    let prog3 = compile(
        r#"
        import java.util.Scanner;
        import java.io.BufferedReader;
        import java.io.InputStreamReader;
        import java.io.IOException;

        void main() throws IOException {
            Scanner sc = new Scanner(System.in);
            int sum = 0;
            while (sc.hasNextInt()) {
                sum += sc.nextInt();
            }
            IO.println("sum=" + sum);

            BufferedReader br = new BufferedReader(new InputStreamReader(System.in));
            String line;
            int lines = 0;
            while ((line = br.readLine()) != null) {
                lines++;
            }
            IO.println("lines=" + lines);
        }
        "#,
    )
    .expect("compile ok");
    let mut vm3 = Vm::new(prog3, VmConfig::default());
    vm3.set_stdin("10 20\r\n30\r\n".to_string());
    assert!(matches!(vm3.run(), VmOutcome::Finished { .. }));
    assert_eq!(vm3.take_output(), "sum=60\nlines=0\n");
}

#[test]
fn javac_compat_labeled_loops_narrowing_fqn_unreachable_and_apis() {
    let out = run_ok(
        r#"
        import java.util.*;

        void main() {
            // Compound assignment implicit narrowing
            int x = 10;
            x /= 3.0;
            IO.println(x);
            x += 1.7;
            IO.println(x);

            // Constant narrowing for char
            char c = 65;
            IO.println(c);

            // Ternary boxing & numeric promotion
            Object o = true ? 1 : "s";
            IO.println(o);
            IO.println(true ? 1 : 2.0);

            // Labeled break & continue
            StringBuilder log = new StringBuilder();
            outer: for (int i = 0; i < 4; i++) {
                for (int j = 0; j < 4; j++) {
                    if (j == 1) continue outer;
                    if (i == 2) break outer;
                    log.append(i).append("-").append(j).append(",");
                }
            }
            IO.println(log.toString());

            // Fully qualified names
            int[] arr = {3, 1, 2};
            IO.println(java.util.Arrays.toString(arr));
            IO.println(java.lang.Math.max(5, 9));
            IO.println(arr.getClass());

            // Collections.reverseOrder(), String.chars(), StringBuilder.setLength/insert, Integer.hashCode, Objects.hash
            List<Integer> nums = new ArrayList<>(List.of(1, 3, 2));
            nums.sort(Collections.reverseOrder());
            IO.println(nums);
            IO.println("ABC".chars().sum());

            StringBuilder sb = new StringBuilder("hello");
            sb.insert(2, "XY");
            sb.setLength(4);
            IO.println(sb.toString());

            Integer boxed = 42;
            IO.println(boxed.hashCode() + " " + (Objects.hash("a", 1) == Objects.hash("a", 1)));
        }
        "#,
    );
    assert_eq!(
        out,
        "3\n4\nA\n1\n1.0\n0-0,1-0,\n[3, 1, 2]\n9\nclass [I\n[3, 2, 1]\n198\nheXY\n42 true\n"
    );

    // Unreachable statement should fail to compile
    let err = compile(
        r#"
        void main() {
            return;
            IO.println("unreachable");
        }
        "#,
    );
    assert!(err.is_err(), "unreachable statement should be a compile error");
}

#[test]
fn long_64bit_and_float_32bit_exact_semantics() {
    let out = run_ok(
        r#"
        import java.util.*;

        void main() {
            long a = 3_000_000_000L;
            IO.println(a);
            long f = 1;
            for (int i = 1; i <= 20; i++) f *= i;
            IO.println(f);
            IO.println(Long.MAX_VALUE);
            IO.println(Long.MIN_VALUE);
            IO.println(1L << 40);
            IO.println(Long.parseLong("123456789012"));
            IO.println(0.1f + 0.2f);
            IO.println((float) 1 / 3);

            // Summing ints into a long accumulator
            long s = 0;
            for (int x : List.of(2_000_000_000, 2_000_000_000)) {
                s += x;
            }
            IO.println(s);
        }
        "#,
    );
    assert_eq!(
        out,
        "3000000000\n2432902008176640000\n9223372036854775807\n-9223372036854775808\n1099511627776\n123456789012\n0.3\n0.33333334\n4000000000\n"
    );

    // Lossy narrowing long -> int must fail to compile (javac parity)
    let err = compile(
        r#"
        void main() {
            long a = 5;
            int b = a;
            IO.println(b);
        }
        "#,
    );
    assert!(err.is_err(), "long -> int without cast should fail to compile");
}

#[test]
fn hashmap_o1_performance_jdk_order_limits_and_stackoverflow_catch() {
    // 1. 20,000 puts + 20,000 gets on HashMap & 20,000 adds on HashSet + 200,000 array + f(5000) recursion
    let prog = compile(
        r#"
        import java.util.*;

        int sumRec(int n) {
            if (n <= 0) return 0;
            return 1 + sumRec(n - 1);
        }

        void main() {
            Map<Integer, Integer> map = new HashMap<>();
            for (int i = 0; i < 20000; i++) {
                map.put(i, i * 2);
            }
            int total = 0;
            for (int i = 0; i < 20000; i++) {
                total += map.get(i);
            }
            IO.println("map=" + map.size() + " total=" + total);

            Set<Integer> set = new HashSet<>();
            for (int i = 0; i < 20000; i++) {
                set.add(i);
            }
            IO.println("set=" + set.size() + " has19999=" + set.contains(19999));

            int[] big = new int[200_000];
            big[199_999] = 77;
            IO.println("big=" + big.length + ":" + big[199_999]);

            IO.println("rec=" + sumRec(5000));

            // JDK HashMap bucket order check (keys inserted in non-bucket order)
            Map<String, Integer> words = new HashMap<>();
            words.put("banana", 6);
            words.put("apple", 5);
            words.put("cherry", 6);
            words.put("date", 4);
            IO.println(words);
        }
        "#,
    )
    .expect("compile ok");
    let mut cfg = VmConfig::default();
    cfg.max_steps = 5_000_000;
    let mut vm = Vm::new(prog, cfg);
    let outcome = vm.run();
    assert!(matches!(outcome, VmOutcome::Finished { .. }), "got {:?}", outcome);
    let out = vm.take_output();
    assert!(out.contains("map=20000 total=399980000\n"), "out={}", out);
    assert!(out.contains("set=20000 has19999=true\n"), "out={}", out);
    assert!(out.contains("big=200000:77\n"), "out={}", out);
    assert!(out.contains("rec=5000\n"), "out={}", out);
    // In OpenJDK 16-bucket HashMap: banana(1), date(5), apple(10), cherry(11)
    assert!(out.contains("{banana=6, date=4, apple=5, cherry=6}\n"), "out={}", out);

    // 2. StackOverflowError is catchable when max_call_depth is exceeded
    let prog2 = compile(
        r#"
        int boom(int n) { return boom(n + 1); }
        void main() {
            try {
                boom(0);
            } catch (StackOverflowError e) {
                IO.println("caught-so");
            }
        }
        "#,
    )
    .expect("compile ok");
    let mut vm2 = Vm::new(prog2, VmConfig::default());
    vm2.set_limits(None, Some(64), None, None);
    assert!(matches!(vm2.run(), VmOutcome::Finished { .. }));
    assert_eq!(vm2.take_output(), "caught-so\n");
}

#[test]
fn endless_recursion_through_closures_is_catchable() {
    let program = compile(
        r#"
        static IntUnaryOperator f;
        void each(int n) { List.of(1).forEach(x -> each(n + 1)); }
        void main() {
            f = n -> f.applyAsInt(n + 1) + 1;
            Runnable[] tasks = {() -> f.applyAsInt(0), () -> each(0)};
            for (Runnable task : tasks) {
                try { task.run(); } catch (StackOverflowError e) { IO.println("caught"); }
            }
        }
        "#,
    )
    .expect("compile ok");
    let run_all = move || {
        for max_call_depth in [64, 5_000, 500_000] {
            let mut vm = Vm::new(program.clone(), VmConfig::default());
            vm.set_limits(Some(50_000_000), Some(max_call_depth), None, None);
            assert!(matches!(vm.run(), VmOutcome::Finished { .. }), "max_call_depth={max_call_depth}");
            assert_eq!(vm.take_output(), "caught\ncaught\n", "max_call_depth={max_call_depth}");
        }
    };
    // デバッグビルドはスタックを多く使うので、大きくする
    std::thread::Builder::new().stack_size(64 << 20).spawn(run_all).unwrap().join().unwrap();
}

/// 入れ子が深すぎる値の比較や表示も、catch できる例外になる
#[test]
fn too_deep_values_are_catchable() {
    let program = compile(
        r#"
        record Node(int v, Object next) {}
        Node make() { Node n = null; for (int i = 0; i < 100_000; i++) n = new Node(i, n); return n; }
        void attempt(Runnable r) { try { r.run(); IO.println("ok"); } catch (StackOverflowError e) { IO.println("caught"); } }
        void main() {
            Node a = make(), b = make();
            attempt(() -> a.equals(b));
            attempt(() -> a.hashCode());
            attempt(() -> a.toString());
            attempt(() -> new HashSet<>(List.of(a)));
            attempt(() -> a.equals(a));
            IO.println("end");
        }
        "#,
    )
    .expect("compile ok");
    let mut vm = Vm::new(program, VmConfig::default());
    vm.set_limits(Some(50_000_000), None, None, None);
    assert!(matches!(vm.run(), VmOutcome::Finished { .. }));
    assert_eq!(vm.take_output(), "caught\ncaught\ncaught\ncaught\nok\nend\n");
}

/// JDK の表記を確かめていない地域や時差は、違う結果にせず例外にする
#[test]
fn unsupported_locales_and_zones_are_reported() {
    let program = compile(
        r#"
        void attempt(Runnable r) { try { r.run(); } catch (RuntimeException e) { IO.println(e.getClass().getSimpleName()); } }
        void main() {
            attempt(() -> IO.println(String.format(Locale.of("fa"), "%.1f", 5.0)));
            attempt(() -> IO.println(String.format(Locale.of("fa"), "%s", 5)));
            attempt(() -> IO.println(java.text.NumberFormat.getInstance(Locale.of("fa")).format(5)));
            attempt(() -> IO.println(java.time.ZoneId.of("Asia/Nowhere")));
            attempt(() -> IO.println(java.time.LocalDateTime.of(1980, 1, 1, 0, 0).atZone(java.time.ZoneId.of("America/New_York"))));
            IO.println(String.format("%,.1f", 1234.5));
            attempt(() -> IO.println(java.time.ZoneId.of("America/Vancouver")));
            var summer = java.time.LocalDateTime.of(2025, 7, 1, 0, 0).atZone(java.time.ZoneId.of("America/New_York"));
            IO.println(summer.format(java.time.format.DateTimeFormatter.ofPattern("z", Locale.JAPAN)));
        }
        "#,
    )
    .expect("compile ok");
    let mut vm = Vm::new(program, VmConfig::default());
    // 環境から決まった地域なら、数の書式は止まらない
    assert!(vm.set_locale("fa-IR"));
    assert!(matches!(vm.run(), VmOutcome::Finished { .. }));
    let unsupported = "UnsupportedOperationException";
    let expected = format!("{unsupported}\n5\n{unsupported}\nZoneRulesException\n{unsupported}\n1,234.5\nZoneRulesException\nEDT\n");
    assert_eq!(vm.take_output(), expected);
}

#[test]
fn long_chains_of_objects_are_released() {
    let program = compile(
        r#"
        class Node { int v; Node next; Node(int v, Node next) { this.v = v; this.next = next; } }
        record Tree(List<Tree> kids) {}
        void main() {
            Node head = null;
            Tree tree = new Tree(List.of());
            for (int i = 0; i < 100_000; i++) { head = new Node(i, head); tree = new Tree(List.of(tree, new Tree(List.of()))); }
            int count = 0;
            for (Node n = head; n != null; n = n.next) count++;
            head = null;
            tree = null;
            IO.println(count);
        }
        "#,
    )
    .expect("compile ok");
    let mut vm = Vm::new(program, VmConfig::default());
    vm.set_limits(Some(50_000_000), None, None, None);
    assert!(matches!(vm.run(), VmOutcome::Finished { .. }));
    assert_eq!(vm.take_output(), "100000\n");
}

#[test]
fn default_locale_can_be_changed() {
    let program = compile(
        r#"
        import java.text.NumberFormat;
        import java.time.*;
        import java.time.format.*;
        void main() {
            var date = LocalDate.of(2025, 12, 23);
            IO.println(Locale.getDefault() + " " + date.format(DateTimeFormatter.ofPattern("E")) + " " + String.format("%tB", date)
                + " " + NumberFormat.getCurrencyInstance().format(1234.5));
        }
        "#,
    )
    .expect("compile ok");
    let cases = [
        (None, "ja_JP 火 12月 ￥1,234\n"),
        (Some("ja-JP"), "ja_JP 火 12月 ￥1,234\n"),
        (Some("en-US"), "en_US Tue December $1,234.50\n"),
        (Some("en_US.UTF-8"), "en_US Tue December $1,234.50\n"),
        (Some("en"), "en Tue December ¤1,234.50\n"),
    ];
    for (locale, expected) in cases {
        let mut vm = Vm::new(program.clone(), VmConfig::default());
        assert!(locale.is_none_or(|tag| vm.set_locale(tag)));
        assert!(matches!(vm.run(), VmOutcome::Finished { .. }));
        assert_eq!(vm.take_output(), expected, "{locale:?}");
    }
    let mut vm = Vm::new(program, VmConfig::default());
    for unreadable in ["", "C", "日本", "ja-"] {
        assert!(!vm.set_locale(unreadable), "{unreadable}");
    }
}

#[test]
fn char_literal_unicode_escapes() {
    let out = run_ok(
        r#"
        void main() {
            char a = '\u0041';
            char b = '\uu0042';
            char jp = '\u3042';
            IO.println("" + a + b + jp);
        }
        "#,
    );
    assert_eq!(out, "ABあ\n");
}

#[test]
fn scanner_eof_throws_no_such_element_exception() {
    let prog = compile(
        r#"
        import java.util.*;
        void main() {
            Scanner sc = new Scanner(System.in);
            IO.println(sc.nextInt());
            IO.println(sc.nextInt());
        }
        "#,
    )
    .expect("compile ok");
    let mut vm = Vm::new(prog, VmConfig::default());
    vm.set_stdin("5".to_string());
    match vm.run() {
        VmOutcome::RuntimeError(diag) => {
            assert_eq!(diag.exception.as_deref(), Some("NoSuchElementException"));
            assert_eq!(vm.take_output(), "5\n");
        }
        other => panic!("expected NoSuchElementException, got {:?}", other),
    }

    let out = run_ok(
        r#"
        import java.util.*;
        void main() {
            Scanner sc = new Scanner("3000000000 1.5 true");
            IO.println(sc.nextLong());
            IO.println(sc.nextDouble());
            IO.println(sc.nextBoolean());
            try {
                sc.nextDouble();
                IO.println("BAD");
            } catch (NoSuchElementException e) {
                IO.println("EOF-DOUBLE");
            }
            try {
                sc.nextLong();
                IO.println("BAD");
            } catch (NoSuchElementException e) {
                IO.println("EOF-LONG");
            }
            try {
                sc.nextBoolean();
                IO.println("BAD");
            } catch (NoSuchElementException e) {
                IO.println("EOF-BOOL");
            }
        }
        "#,
    );
    assert_eq!(out, "3000000000\n1.5\ntrue\nEOF-DOUBLE\nEOF-LONG\nEOF-BOOL\n");
}

#[test]
fn map_entryset_order_linkedhashmap_and_removeif() {
    let prog = compile(
        r#"
        import java.util.*;
        void main() {
            Map<Character, Integer> c = new HashMap<>();
            for (char ch : IO.readln().toCharArray()) {
                c.put(ch, c.getOrDefault(ch, 0) + 1);
            }
            StringBuilder sb = new StringBuilder();
            for (Map.Entry<Character, Integer> e : c.entrySet()) {
                if (sb.length() > 0) sb.append(",");
                sb.append(e.getKey()).append(":").append(e.getValue());
            }
            IO.println(sb.toString());

            Map<String, Integer> l = new LinkedHashMap<>();
            l.put("b", 1);
            l.put("a", 2);
            l.put("c", 3);
            l.put("d", 4);
            for (var e : l.entrySet()) IO.print(e.getKey());
            IO.println();

            l.entrySet().removeIf(e -> e.getValue() % 2 == 0);
            for (var e : l.entrySet()) IO.print(e.getKey());
            IO.println();
        }
        "#,
    )
    .expect("compile ok");
    let mut vm = Vm::new(prog, VmConfig::default());
    vm.set_stdin("mississippi banana".to_string());
    assert!(matches!(vm.run(), VmOutcome::Finished { .. }));
    assert_eq!(
        vm.take_output(),
        "p:2, :1,a:3,b:1,s:4,i:4,m:1,n:2\nbacd\nbc\n"
    );
}

#[test]
fn issue19_integer_cache_utf16_getsimplename_sb_indexof_and_exception_field() {
    let out = run_ok(
        r#"
        void main() {
            // Integer cache (-128..=127)
            Integer a = 127, b = 127;
            Integer c = 128, d = 128;
            Integer e = c;
            IO.println((a == b) + " " + (c == d) + " " + (c != d) + " " + (c == e) + " " + (c == 128) + " " + c.equals(d));

            // UTF-16 String length, substring, indexOf
            IO.println("a🍣b".length());
            IO.println("日本語テキスト🍣".length());
            IO.println("a🍣b".substring(1, 3));
            IO.println("a🍣b".indexOf("b"));

            // Array getClass().getSimpleName()
            IO.println(new int[0].getClass().getSimpleName());
            IO.println(new String[0][0].getClass().getSimpleName());

            // StringBuilder.indexOf / lastIndexOf
            StringBuilder sb = new StringBuilder("123123");
            IO.println(sb.indexOf("3") + " " + sb.indexOf("3", 3) + " " + sb.lastIndexOf("2"));
        }
        "#,
    );
    assert_eq!(
        out,
        "true false true true true true\n4\n9\n🍣\n3\nint[]\nString[][]\n2 5 4\n"
    );

    // NullPointerException in Diagnostic.exception for null String.length() and null array.length
    let p_npe1 = compile("void main() { String s = null; IO.println(s.length()); }").expect("compile ok");
    let mut vm1 = Vm::new(p_npe1, VmConfig::default());
    match vm1.run() {
        VmOutcome::RuntimeError(d) => assert_eq!(d.exception.as_deref(), Some("NullPointerException")),
        other => panic!("expected NullPointerException, got {:?}", other),
    }

    let p_npe2 = compile("void main() { int[] a = null; IO.println(a.length); }").expect("compile ok");
    let mut vm2 = Vm::new(p_npe2, VmConfig::default());
    match vm2.run() {
        VmOutcome::RuntimeError(d) => assert_eq!(d.exception.as_deref(), Some("NullPointerException")),
        other => panic!("expected NullPointerException, got {:?}", other),
    }

    // OutOfMemoryError in Diagnostic.exception for oversized array allocation
    let p_oom = compile("void main() { int[] a = new int[50000000]; IO.println(a.length); }").expect("compile ok");
    let mut vm3 = Vm::new(p_oom, VmConfig::default());
    match vm3.run() {
        VmOutcome::RuntimeError(d) => assert_eq!(d.exception.as_deref(), Some("OutOfMemoryError")),
        other => panic!("expected OutOfMemoryError, got {:?}", other),
    }
}

#[test]
fn checked_exceptions_compile_time_check() {
    // 1. BufferedReader.readLine() without try-catch or throws -> compile error
    let err1 = compile(
        r#"
        import java.io.*;
        public class Main {
            public static void main(String[] args) {
                BufferedReader br = new BufferedReader(new InputStreamReader(System.in));
                System.out.println(br.readLine());
            }
        }
        "#,
    );
    assert!(err1.is_err(), "unreported IOException should fail to compile");

    // 2. Method declaring `throws Exception` called without handling -> compile error
    let err2 = compile(
        r#"
        void f() throws Exception {
            throw new Exception("boom");
        }
        void main() {
            f();
        }
        "#,
    );
    assert!(err2.is_err(), "unreported Exception from throws method should fail to compile");

    // 3. Direct `throw new IOException(...)` without handling -> compile error
    let err3 = compile(
        r#"
        void main() {
            throw new IOException("disk");
        }
        "#,
    );
    assert!(err3.is_err(), "unreported throw new IOException should fail to compile");

    // 4. Custom checked exception vs custom unchecked exception
    let err4 = compile(
        r#"
        class MyChecked extends Exception {
            MyChecked(String m) { super(m); }
        }
        void main() {
            throw new MyChecked("nope");
        }
        "#,
    );
    assert!(err4.is_err(), "unreported custom checked exception should fail to compile");

    // 5. Properly handled via try-catch, throws, and unchecked exceptions compile & run
    let out = run_ok(
        r#"
        import java.io.*;
        class MyChecked extends Exception {
            MyChecked(String m) { super(m); }
        }
        class MyUnchecked extends RuntimeException {
            MyUnchecked(String m) { super(m); }
        }
        void risky() throws MyChecked {
            throw new MyChecked("ok-checked");
        }
        void main() throws IOException {
            BufferedReader br = new BufferedReader(new StringReader("hi\n"));
            IO.println(br.readLine());
            try {
                risky();
            } catch (MyChecked e) {
                IO.println("caught:" + e.getMessage());
            }
            try {
                throw new MyUnchecked("ok-unchecked");
            } catch (RuntimeException e) {
                IO.println("caught-rt:" + e.getMessage());
            }
        }
        "#,
    );
    assert_eq!(out, "hi\ncaught:ok-checked\ncaught-rt:ok-unchecked\n");
}

#[test]
fn superinstructions_loop_correctness_step_reduction_and_determinism() {
    let prog = compile(
        r#"
        int add1(int x) { return x + 1; }

        void main() {
            int s = 0;
            for (int i = 0; i < 100000; i++) {
                s += i % 7;
            }
            IO.println("int=" + s);

            long ls = 0L;
            long lim = 100000L;
            for (long i = 0L; i < lim; i++) {
                ls += i % 7L;
            }
            IO.println("long=" + ls);

            double ds = 0.0;
            for (int i = 0; i < 10000; i++) {
                ds += 0.5;
            }
            IO.println("double=" + ds);

            int[] arr = new int[1000];
            for (int i = 0; i < 1000; i++) {
                arr[i] = i;
            }
            int asum = 0;
            for (int i = 0; i < 1000; i++) {
                asum += arr[i];
            }
            IO.println("arr=" + asum);

            int m = 0;
            for (int i = 0; i < 10000; i++) {
                m = add1(m);
            }
            IO.println("calls=" + m);
        }
        "#,
    )
    .expect("compile ok");

    let mut cfg = VmConfig::default();
    cfg.max_steps = 5_000_000;
    let mut vm1 = Vm::new(prog.clone(), cfg.clone());
    let steps1 = match vm1.run() {
        VmOutcome::Finished { steps, .. } => steps,
        other => panic!("expected Finished, got {:?}", other),
    };
    let out1 = vm1.take_output();
    assert_eq!(out1, "int=299995\nlong=299995\ndouble=5000.0\narr=499500\ncalls=10000\n");

    // Verify step count was dramatically reduced by superinstructions (< 1.5M vs ~4M+ before)
    assert!(steps1 < 1_500_000, "expected < 1.5M steps, got {}", steps1);

    // Verify determinism: exact same step count on repeat run
    let mut vm2 = Vm::new(prog, cfg);
    let steps2 = match vm2.run() {
        VmOutcome::Finished { steps, .. } => steps,
        other => panic!("expected Finished, got {:?}", other),
    };
    assert_eq!(steps1, steps2);
}

#[test]
fn output_size_limit_stops_safely_with_output_limit_exceeded() {
    // 1. Infinite spam loop stopped cleanly at 64KB limit even with huge max_steps
    let prog = compile(
        r#"
        void main() {
            while (true) {
                IO.println("spam spam spam spam spam spam spam spam");
            }
        }
        "#,
    )
    .expect("compile ok");
    let mut vm = Vm::new(prog, VmConfig::default());
    vm.set_limits(Some(4_000_000_000), None, None, Some(65_536));
    match vm.run() {
        VmOutcome::RuntimeError(diag) => {
            assert_eq!(diag.exception.as_deref(), Some("OutputLimitExceeded"));
            let out = vm.take_output();
            assert_eq!(out.len(), 65_536);
            assert!(out.starts_with("spam spam"));
        }
        other => panic!("expected OutputLimitExceeded, got {:?}", other),
    }

    // 2. Multi-byte UTF-8 truncation respects char boundaries & counts stdout + stderr together
    let prog2 = compile(
        r#"
        void main() {
            IO.print("あいう");
            System.err.print("えお");
        }
        "#,
    )
    .expect("compile ok");
    let mut vm2 = Vm::new(prog2, VmConfig::default());
    vm2.set_max_output_bytes(11); // "あいう" = 9 bytes, "え" = 3 bytes -> 11 bytes leaves 2 bytes -> 0 chars of "えお"
    match vm2.run() {
        VmOutcome::RuntimeError(diag) => {
            assert_eq!(diag.exception.as_deref(), Some("OutputLimitExceeded"));
            assert_eq!(vm2.take_output(), "あいう");
            assert_eq!(vm2.take_stderr(), "");
        }
        other => panic!("expected OutputLimitExceeded, got {:?}", other),
    }
}

#[test]
fn issue28_new_string_ref_eq_surrogate_char_and_codepointcount() {
    let out = run_ok(
        r#"
        void main() {
            // 1. new String(...) reference identity vs literal & equals()
            String a = "hi";
            String b = new String("hi");
            String c = b;
            String d = new String("hi");
            IO.println((a == "hi") + " " + (a == b) + " " + (a != b) + " " + (b == c) + " " + (b == d) + " " + a.equals(b));

            // 2. Surrogate UTF-16 char units
            String s = "a🍣b";
            IO.println((int) s.charAt(1));
            IO.println((int) s.charAt(2));
            char hi = '\uD83C';
            char lo = '\uDF63';
            IO.println((int) hi + " " + (int) lo);
            IO.println(new String(new char[]{hi, lo}));

            // 3. codePointCount & codePointAt
            IO.println(s.codePointCount(0, s.length()));
            IO.println(s.codePointAt(1));
        }
        "#,
    );
    assert_eq!(
        out,
        "true false true true false true\n55356\n57187\n55356 57187\n🍣\n3\n127843\n"
    );
}

#[test]
fn issue31_string_runtime_concat_readln_intern_and_switch() {
    let prog = compile(
        r#"
        void main() {
            String a = "hi";
            String c = "h";
            String d = c + "i";
            String sameD = d;
            String folded = "h" + "i";
            String sb = new StringBuilder("h").append("i").toString();
            String sub = "xhiy".substring(1, 3);
            String cat = c.concat("i");
            String inp = IO.readln();

            IO.println(a == d);                           // false (runtime concat)
            IO.println(d == sameD);                       // true  (same ref)
            IO.println(a == folded);                      // true  (compile-time constant fold)
            IO.println(a == new String("hi").intern());   // true  (intern)
            IO.println(a == d.intern());                  // true  (intern)
            IO.println(a == sb);                          // false (StringBuilder.toString)
            IO.println(a == sub);                         // false (substring)
            IO.println(a == cat);                         // false (concat)
            IO.println(inp == "yes");                     // false (IO.readln)
            IO.println(inp.equals("yes"));                // true  (equals)
            IO.println(inp.intern() == "yes");            // true  (intern)

            // switch on non-interned runtime String still matches by value
            switch (d) {
                case "hi" -> IO.println("switch-ok");
                default -> IO.println("switch-bad");
            }
        }
        "#,
    )
    .expect("compile ok");
    let mut vm = Vm::new(prog, VmConfig::default());
    vm.set_stdin("yes\n".to_string());
    assert!(matches!(vm.run(), VmOutcome::Finished { .. }));
    assert_eq!(
        vm.take_output(),
        "false\ntrue\ntrue\ntrue\ntrue\nfalse\nfalse\nfalse\nfalse\ntrue\ntrue\nswitch-ok\n"
    );
}

#[test]
fn issue36_list_remove_integer_object_vs_int_index() {
    let out = run_ok(
        r#"
        import java.util.*;

        void removeVal(List<Integer> list, Integer val) {
            list.remove(val);
        }

        void main() {
            List<Integer> l = new ArrayList<>(List.of(10, 20, 30));
            l.remove(Integer.valueOf(10));
            IO.println(l);
            Integer t = 30;
            l.remove(t);
            IO.println(l);

            List<Integer> l2 = new ArrayList<>(List.of(1, 2, 3));
            l2.remove(Integer.valueOf(2));
            IO.println(l2);
            l2.remove(0); // primitive int -> remove by index 0
            IO.println(l2);

            List<Integer> l3 = new ArrayList<>(List.of(5, 6, 7));
            removeVal(l3, 6);
            IO.println(l3);
        }
        "#,
    );
    assert_eq!(out, "[20, 30]\n[20]\n[1, 3]\n[3]\n[5, 7]\n");
}

#[test]
fn issue39_printf_format_exceptions_and_negative_zero_padding() {
    // 1. Negative zero-padding puts zeros after the minus sign
    let out = run_ok(
        r#"
        void main() {
            System.out.printf("%08.3f|%05d%n", -3.14159, -42);
            try { String.format("%d", 1.5); } catch (IllegalFormatConversionException e) { IO.println("ifc-d-double"); }
            try { String.format("%d", "5"); } catch (IllegalFormatConversionException e) { IO.println("ifc-d-str"); }
            try { String.format("%.2f", 3); } catch (IllegalFormatConversionException e) { IO.println("ifc-f-int"); }
            try { String.format("%y", 5); } catch (UnknownFormatConversionException e) { IO.println("ufc"); }
        }
        "#,
    );
    assert_eq!(out, "-003.142|-0042\nifc-d-double\nifc-d-str\nifc-f-int\nufc\n");

    // 2. MissingFormatArgumentException outputs partial text before throwing
    let prog = compile(r#"void main() { System.out.printf("%d %d%n", 1); }"#).expect("compile ok");
    let mut vm = Vm::new(prog, VmConfig::default());
    match vm.run() {
        VmOutcome::RuntimeError(d) => {
            assert_eq!(d.exception.as_deref(), Some("MissingFormatArgumentException"));
            assert_eq!(vm.take_output(), "1 ");
        }
        other => panic!("expected MissingFormatArgumentException, got {:?}", other),
    }
}

#[test]
fn issue37_catchable_exceptions_and_null_unboxing_npe() {
    let out = run_ok(
        r#"
        import java.util.*;

        void main() {
            // 1. Array write out of bounds is catchable
            try {
                int[] a = new int[1];
                a[2] = 1;
            } catch (ArrayIndexOutOfBoundsException e) {
                IO.println("caught-array-set");
            }

            // 2. String.charAt out of bounds is catchable
            try {
                "abc".charAt(5);
            } catch (StringIndexOutOfBoundsException e) {
                IO.println("caught-charat");
            }

            // 3. String.substring and List.get out of bounds are catchable
            try {
                "abc".substring(5);
            } catch (StringIndexOutOfBoundsException e) {
                IO.println("caught-substr");
            }
            try {
                List<Integer> l = new ArrayList<>();
                l.get(0);
            } catch (IndexOutOfBoundsException e) {
                IO.println("caught-list-get");
            }

            // 4. Null string / array / list NPE is catchable
            try {
                String s = null;
                s.length();
            } catch (NullPointerException e) {
                IO.println("caught-null-str");
            }

            // 5. Map.get unboxing to primitive int throws catchable NPE
            Map<String, Integer> m = new HashMap<>();
            try {
                int v = m.get("x");
                IO.println(v);
            } catch (NullPointerException e) {
                IO.println("caught-map-unbox");
            }

            // 6. Boxed Integer variable stays null when not unboxed, throws NPE when unboxed
            Integer boxed = m.get("x");
            IO.println(boxed);
            IO.println(boxed == null);

            Integer x = null;
            try {
                int y = x + 1;
                IO.println(y);
            } catch (NullPointerException e) {
                IO.println("caught-arith-unbox");
            }
        }
        "#,
    );
    assert_eq!(
        out,
        "caught-array-set\ncaught-charat\ncaught-substr\ncaught-list-get\ncaught-null-str\ncaught-map-unbox\nnull\ntrue\ncaught-arith-unbox\n"
    );
}

#[test]
fn issue38_exception_getmessage_and_tostring_jdk_compat() {
    let out = run_ok(
        r#"
        class MyEx extends Exception {
            MyEx(String msg) { super(msg); }
        }

        void main() {
            try { int x = 1 / 0; IO.println(x); } catch (ArithmeticException e) {
                IO.println(e.getMessage());
                IO.println(e);
            }
            try { Integer.parseInt("x"); } catch (NumberFormatException e) {
                IO.println(e.getMessage());
                IO.println(e.toString());
            }
            try { int[] a = new int[1]; IO.println(a[2]); } catch (ArrayIndexOutOfBoundsException e) {
                IO.println(e.getMessage());
                IO.println(e);
            }
            try { throw new IllegalStateException("bad"); } catch (IllegalStateException e) {
                IO.println(e.getMessage());
                IO.println(e);
            }
            try { throw new RuntimeException(); } catch (RuntimeException e) {
                IO.println(e.getMessage());
                IO.println(e.getMessage() == null);
                IO.println(e);
            }
            try { throw new MyEx("oops"); } catch (MyEx e) {
                IO.println(e.getMessage());
                IO.println(e);
            }
        }
        "#,
    );
    assert_eq!(
        out,
        concat!(
            "/ by zero\n",
            "java.lang.ArithmeticException: / by zero\n",
            "For input string: \"x\"\n",
            "java.lang.NumberFormatException: For input string: \"x\"\n",
            "Index 2 out of bounds for length 1\n",
            "java.lang.ArrayIndexOutOfBoundsException: Index 2 out of bounds for length 1\n",
            "bad\n",
            "java.lang.IllegalStateException: bad\n",
            "null\n",
            "true\n",
            "java.lang.RuntimeException\n",
            "oops\n",
            "Main$MyEx: oops\n",
        )
    );

    // Uncaught exception still shows friendly Japanese diagnostic message
    let prog = compile(r#"void main() { int x = 1 / 0; IO.println(x); }"#).expect("compile ok");
    let mut vm = Vm::new(prog, VmConfig::default());
    match vm.run() {
        VmOutcome::RuntimeError(d) => {
            assert_eq!(d.exception.as_deref(), Some("ArithmeticException"));
            assert!(d.message.contains("0 で割る"));
        }
        other => panic!("expected ArithmeticException, got {:?}", other),
    }
}

#[test]
fn issue40_immutable_collections_and_concurrent_modification() {
    let out = run_ok(
        r#"
        import java.util.*;

        void main() {
            // 1. List.of is immutable (add and set throw UnsupportedOperationException)
            try { List.of(1, 2).add(3); } catch (UnsupportedOperationException e) { IO.println("list-of-add"); }
            try { List.of(1, 2).set(0, 9); } catch (UnsupportedOperationException e) { IO.println("list-of-set"); }

            // 2. Map.of and Set.of are immutable
            try { Map.of("a", 1).put("b", 2); } catch (UnsupportedOperationException e) { IO.println("map-of-put"); }
            try { Set.of(1, 2).add(3); } catch (UnsupportedOperationException e) { IO.println("set-of-add"); }

            // 3. Arrays.asList is fixed-size: set succeeds, add throws UnsupportedOperationException
            List<Integer> fixed = Arrays.asList(1, 2);
            fixed.set(0, 99);
            IO.println(fixed);
            try { fixed.add(3); } catch (UnsupportedOperationException e) { IO.println("aslist-add"); }

            // 4. Collections.unmodifiableList / Map / Set
            List<Integer> base = new ArrayList<>(List.of(1, 2));
            List<Integer> unmod = Collections.unmodifiableList(base);
            try { unmod.add(3); } catch (UnsupportedOperationException e) { IO.println("unmod-list"); }
            try { unmod.set(0, 5); } catch (UnsupportedOperationException e) { IO.println("unmod-list-set"); }

            // 5. stream().toList() is unmodifiable
            List<Integer> stList = List.of(1, 2, 3).stream().filter(x -> x > 1).toList();
            try { stList.add(4); } catch (UnsupportedOperationException e) { IO.println("stream-tolist"); }

            // 6. ConcurrentModificationException on remove during for-each
            List<Integer> l1 = new ArrayList<>(List.of(1, 2, 3, 4));
            try {
                for (int v : l1) {
                    if (v == 2) l1.remove(Integer.valueOf(v));
                }
            } catch (ConcurrentModificationException e) {
                IO.println("cme-remove");
            }

            // 7. ConcurrentModificationException on add during for-each (no infinite loop!)
            List<Integer> l2 = new ArrayList<>(List.of(1, 2));
            try {
                for (int v : l2) {
                    l2.add(v);
                }
            } catch (ConcurrentModificationException e) {
                IO.println("cme-add");
            }
        }
        "#,
    );
    assert_eq!(
        out,
        "list-of-add\nlist-of-set\nmap-of-put\nset-of-add\n[99, 2]\naslist-add\nunmod-list\nunmod-list-set\nstream-tolist\ncme-remove\ncme-add\n"
    );
}

#[test]
fn issue41_fqn_types_boxed_casts_new_object_and_object_methods() {
    let out = run_ok(
        r#"
        void main() {
            // 1. FQN in variable declarations & new expressions (no imports needed!)
            java.util.Map<String, Integer> m = new java.util.HashMap<>();
            m.put("a", 1);
            IO.println(m.get("a"));

            java.util.List<Integer> l = new java.util.ArrayList<>();
            l.add(42);
            IO.println(l);

            // 2. Object -> (Integer) cast (success and ClassCastException)
            Object o = 5;
            Integer i = (Integer) o;
            IO.println(i);
            Object os = "hello";
            try {
                Integer bad = (Integer) os;
                IO.println(bad);
            } catch (ClassCastException e) {
                IO.println("cast-fail");
            }

            // 3. new Object()
            Object obj1 = new Object();
            Object obj2 = new Object();
            IO.println(obj1.equals(obj1));
            IO.println(obj1.equals(obj2));
            IO.println(obj1.toString().startsWith("java.lang.Object@"));

            // 4. Object.toString() and Object.equals()
            Object ox = "x";
            IO.println(ox.toString());
            IO.println(ox.equals("x"));

            // 5. StringBuilder.equals() uses reference equality
            StringBuilder a = new StringBuilder("hi");
            StringBuilder b = new StringBuilder("hi");
            IO.println(a.equals(b));
            IO.println(a.equals(a));

            // 6. Exception instanceof RuntimeException
            try {
                int z = 1 / 0;
                IO.println(z);
            } catch (Exception e) {
                IO.println(e instanceof RuntimeException);
                IO.println(e instanceof ArithmeticException);
                IO.println(e instanceof NullPointerException);
            }
        }
        "#,
    );
    assert_eq!(
        out,
        "1\n[42]\n5\ncast-fail\ntrue\nfalse\ntrue\nx\ntrue\nfalse\ntrue\ntrue\ntrue\nfalse\n"
    );
}

#[test]
fn issue35_javac_strict_checks_fullwidth_public_class_imports_and_primitive_generics() {
    // 1. Full-width space U+3000 is rejected
    let err = compile("void main() {\n    IO.println(1);\u{3000}\n}\n").unwrap_err();
    assert!(
        err.iter().any(|d| d.message.contains("全角スペース")),
        "expected full-width space error, got: {:?}",
        err
    );

    // 2. public class filename mismatch is checked ONLY when filename is explicitly provided
    let pub_test_src = r#"
        public class Test {
            public static void main(String[] args) {
                IO.println("ok");
            }
        }
    "#;
    // Anonymous single-source compile() allows it
    assert!(compile(pub_test_src).is_ok());
    // Explicit filename mismatch fails
    let err = demitasse_core::compile_files(&[("Main.java", pub_test_src)]).unwrap_err();
    assert!(
        err.iter().any(|d| d.message.contains("Test.java")),
        "expected public class filename error, got: {:?}",
        err
    );
    // Matching explicit filename succeeds
    assert!(demitasse_core::compile_files(&[("Test.java", pub_test_src)]).is_ok());

    // 3. Missing import in class-based file fails; compact source file & imported class-based file succeed
    let class_missing_import = r#"
        public class Main {
            public static void main(String[] args) {
                Scanner sc = new Scanner(System.in);
                IO.println(sc.hasNext());
            }
        }
    "#;
    let err = compile(class_missing_import).unwrap_err();
    assert!(
        err.iter().any(|d| d.message.contains("import java.util.Scanner;")),
        "expected missing import error, got: {:?}",
        err
    );

    let class_with_import = r#"
        import java.util.Scanner;
        public class Main {
            public static void main(String[] args) {
                Scanner sc = new Scanner(System.in);
                IO.println(sc.hasNext());
            }
        }
    "#;
    assert!(compile(class_with_import).is_ok());

    // Compact source file implicitly imports java.base (no import needed)
    let compact_no_import = r#"
        void main() {
            Scanner sc = new Scanner(System.in);
            List<Integer> l = new ArrayList<>();
            IO.println(l.size());
        }
    "#;
    assert!(compile(compact_no_import).is_ok());

    // 4. Primitive type arguments (List<int>, Map<int, String>) are rejected; List<int[]> is allowed
    let err = compile("void main() { List<int> l = new ArrayList<>(); }").unwrap_err();
    assert!(
        err.iter().any(|d| d.message.contains("ラッパークラス")),
        "expected primitive type arg error, got: {:?}",
        err
    );
    let err = compile("void main() { Map<String, double> m = new HashMap<>(); }").unwrap_err();
    assert!(
        err.iter().any(|d| d.message.contains("ラッパークラス")),
        "expected primitive type arg error, got: {:?}",
        err
    );
    assert!(compile("void main() { List<int[]> a = new ArrayList<>(); IO.println(a.size()); }").is_ok());
}

#[test]
fn issue42_error_line_numbers_and_beginner_friendly_messages() {
    // 1. Missing semicolon reports the line where ';' is missing, not the next line
    let src_semi = "void main() {\n    int x = 1\n    IO.println(x);\n}\n";
    let err = compile(src_semi).unwrap_err();
    assert_eq!(err[0].span.line, 2, "expected missing ';' on line 2, got: {:?}", err);

    let src_last_semi = "void main() {\n    IO.println(1)\n}\n";
    let err = compile(src_last_semi).unwrap_err();
    assert_eq!(err[0].span.line, 2, "expected missing ';' on line 2, got: {:?}", err);

    // 2. Missing '}' at EOF reports the last token's line, not EOF+1
    let src_brace = "void main() {\n    if (true) {\n        IO.println(1);\n    }\n";
    let err = compile(src_brace).unwrap_err();
    assert_eq!(err[0].span.line, 4, "expected missing '}}' on line 4, got: {:?}", err);

    // 3. Calling non-static method from static main gives clear message
    let src_static = r#"
        public class Main {
            int add(int a, int b) { return a + b; }
            public static void main(String[] args) {
                IO.println(add(1, 2));
            }
        }
    "#;
    let err = compile(src_static).unwrap_err();
    assert!(
        err.iter().any(|d| d.message.contains("static でないメソッド 'add'")),
        "expected non-static method error, got: {:?}",
        err
    );

    // 4. System.out.printin typo suggests println
    let err = compile(r#"void main() { System.out.printin("a"); }"#).unwrap_err();
    assert!(
        err.iter().any(|d| d.message.contains("存在しません") && d.message.contains("println")),
        "expected typo suggestion for println, got: {:?}",
        err
    );

    // 5. Stray else gives clear message
    let err = compile("void main() { if (true) IO.println(1); IO.println(2); else IO.println(3); }").unwrap_err();
    assert!(
        err.iter().any(|d| d.message.contains("'else' に対応する 'if' がありません")),
        "expected stray else error, got: {:?}",
        err
    );

    // 6. Missing return type in top-level method and class method
    let err = compile("add(int a, int b) { return a + b; }\nvoid main() {}\n").unwrap_err();
    assert!(
        err.iter().any(|d| d.message.contains("戻り値の型")),
        "expected missing return type error, got: {:?}",
        err
    );
    let err = compile("public class Main { public static main(String[] args) {} }").unwrap_err();
    assert!(
        err.iter().any(|d| d.message.contains("戻り値の型")),
        "expected missing return type error in class, got: {:?}",
        err
    );

    // 7. List<Integer>.length displays List<Integer> and hints size(); String.length hints length(); array.length() hints length
    let err = compile("void main() { List<Integer> l = new ArrayList<>(); IO.println(l.length); }").unwrap_err();
    assert!(
        err.iter().any(|d| d.message.contains("List<Integer>") && d.message.contains("size()")),
        "expected List<Integer> size() hint, got: {:?}",
        err
    );
    let err = compile(r#"void main() { String s = "a"; IO.println(s.length); }"#).unwrap_err();
    assert!(
        err.iter().any(|d| d.message.contains("length()")),
        "expected String length() hint, got: {:?}",
        err
    );
    let err = compile("void main() { int[] a = {1}; IO.println(a.length()); }").unwrap_err();
    assert!(
        err.iter().any(|d| d.message.contains("括弧なし")),
        "expected array length hint, got: {:?}",
        err
    );
}

#[test]
fn issue51_mutable_map_copy_constructor() {
    let out = run_ok(
        r#"
        import java.util.*;

        void main() {
            Map<String, Integer> m = new HashMap<>(Map.of("a", 1));
            m.put("b", 2);
            m.remove("a");
            IO.println(m);

            Map<String, Integer> tm = new TreeMap<>(Map.of("b", 1, "a", 2));
            tm.put("c", 3);
            IO.println(tm.size());
            IO.println(tm.get("a") + "," + tm.get("b") + "," + tm.get("c"));

            // Original Map.of remains immutable
            Map<String, Integer> orig = Map.of("x", 10);
            Map<String, Integer> copy = new HashMap<>(orig);
            copy.put("y", 20);
            IO.println(copy.size());
            try {
                orig.put("z", 30);
            } catch (UnsupportedOperationException e) {
                IO.println("orig-immutable");
            }
        }
        "#,
    );
    assert_eq!(out, "{b=2}\n3\n2,1,3\n2\norig-immutable\n");
}

#[test]
fn issue52_foreach_remove_second_to_last_matches_jdk() {
    let out = run_ok(
        r#"
        import java.util.*;

        void main() {
            // 1. Removing first element -> CME
            List<Integer> l1 = new ArrayList<>(List.of(1, 2, 3));
            try {
                for (int v : l1) if (v == 1) l1.remove(Integer.valueOf(v));
                IO.println("no-cme-1");
            } catch (ConcurrentModificationException e) {
                IO.println("cme-1");
            }

            // 2. Removing second-to-last element -> NO CME (matches JDK ArrayList.Itr)
            List<Integer> l2 = new ArrayList<>(List.of(1, 2, 3));
            for (int v : l2) if (v == 2) l2.remove(Integer.valueOf(v));
            IO.println(l2);

            // 3. Removing last element -> CME (cursor=3 != size=2, next() checks modCount)
            List<Integer> l3 = new ArrayList<>(List.of(1, 2, 3));
            try {
                for (int v : l3) if (v == 3) l3.remove(Integer.valueOf(v));
                IO.println("no-cme-3");
            } catch (ConcurrentModificationException e) {
                IO.println("cme-3");
            }
        }
        "#,
    );
    assert_eq!(out, "cme-1\n[1, 3]\ncme-3\n");
}

#[test]
fn issue53_null_object_and_wrapper_methods_throw_npe() {
    let out = run_ok(
        r#"
        import java.util.*;

        void main() {
            Object o = null;
            try { o.toString(); } catch (NullPointerException e) { IO.println("obj-tostring"); }
            try { o.equals("x"); } catch (NullPointerException e) { IO.println("obj-equals"); }
            try { o.hashCode(); } catch (NullPointerException e) { IO.println("obj-hashcode"); }

            Integer i = null;
            try { i.toString(); } catch (NullPointerException e) { IO.println("int-tostring"); }
            try { i.equals(1); } catch (NullPointerException e) { IO.println("int-equals"); }
            try { i.hashCode(); } catch (NullPointerException e) { IO.println("int-hashcode"); }

            // Null-safe static helpers still work as in JDK
            IO.println(String.valueOf(o));
            IO.println("" + o);
            IO.println(Objects.equals(o, "x"));
            IO.println(Objects.hashCode(o));
        }
        "#,
    );
    assert_eq!(
        out,
        "obj-tostring\nobj-equals\nobj-hashcode\nint-tostring\nint-equals\nint-hashcode\nnull\nnull\nfalse\n0\n"
    );
}

#[test]
fn issue57_copyof_returns_immutable_collections() {
    let out = run_ok(
        r#"
        import java.util.*;

        void main() {
            try { List.copyOf(new ArrayList<>(List.of(1))).add(2); } catch (UnsupportedOperationException e) { IO.println("list-copyof-add"); }
            try { List.copyOf(List.of(1)).set(0, 2); } catch (UnsupportedOperationException e) { IO.println("list-copyof-set"); }
            try { Set.copyOf(new HashSet<>(Set.of(1))).add(2); } catch (UnsupportedOperationException e) { IO.println("set-copyof-add"); }
            try { Map.copyOf(new HashMap<>(Map.of("a", 1))).put("b", 2); } catch (UnsupportedOperationException e) { IO.println("map-copyof-put"); }

            // Copying from copyOf into mutable constructor works
            List<Integer> mutList = new ArrayList<>(List.copyOf(List.of(1)));
            mutList.add(2);
            IO.println(mutList);
            Map<String, Integer> mutMap = new HashMap<>(Map.copyOf(Map.of("a", 1)));
            mutMap.put("b", 2);
            IO.println(mutMap.size());
        }
        "#,
    );
    assert_eq!(
        out,
        "list-copyof-add\nlist-copyof-set\nset-copyof-add\nmap-copyof-put\n[1, 2]\n2\n"
    );
}

#[test]
fn issue59_collect_with_fqn_collectors() {
    let out = run_ok(
        r#"
        import java.util.*;

        void main() {
            List<Integer> l = List.of(3, 1).stream().sorted().collect(java.util.stream.Collectors.toList());
            IO.println(l);
            IO.println(List.of("a", "b").stream().collect(java.util.stream.Collectors.joining(",")));
        }
        "#,
    );
    assert_eq!(out, "[1, 3]\na,b\n");
}

#[test]
fn issue58_map_set_iteration_and_list_foreach_cme() {
    let out = run_ok(
        r#"
        import java.util.*;

        void main() {
            // 1. HashMap keySet remove first -> CME
            Map<String, Integer> m1 = new HashMap<>();
            m1.put("a", 1); m1.put("b", 2); m1.put("c", 3);
            try {
                for (String k : m1.keySet()) if (k.equals("a")) m1.remove(k);
                IO.println("no-cme-a");
            } catch (ConcurrentModificationException e) {
                IO.println("cme-a");
            }

            // 2. HashMap keySet remove second -> CME
            Map<String, Integer> m2 = new HashMap<>();
            m2.put("a", 1); m2.put("b", 2); m2.put("c", 3);
            try {
                for (String k : m2.keySet()) if (k.equals("b")) m2.remove(k);
                IO.println("no-cme-b");
            } catch (ConcurrentModificationException e) {
                IO.println("cme-b");
            }

            // 3. HashMap keySet remove last -> NO CME (matches JDK)
            Map<String, Integer> m3 = new HashMap<>();
            m3.put("a", 1); m3.put("b", 2); m3.put("c", 3);
            for (String k : m3.keySet()) if (k.equals("c")) m3.remove(k);
            IO.println(m3);

            // 4. HashMap entrySet add new key -> CME
            Map<String, Integer> m4 = new HashMap<>();
            m4.put("a", 1); m4.put("b", 2);
            try {
                for (var e : m4.entrySet()) if (e.getKey().equals("a")) m4.put("z", 9);
                IO.println("no-cme-put");
            } catch (ConcurrentModificationException e) {
                IO.println("cme-put");
            }

            // 5. HashMap entrySet update existing key -> NO CME
            Map<String, Integer> m5 = new HashMap<>();
            m5.put("a", 1); m5.put("b", 2);
            for (var e : m5.entrySet()) m5.put(e.getKey(), e.getValue() * 10);
            IO.println(m5.get("a") + "," + m5.get("b"));

            // 6. HashMap values remove -> CME
            Map<String, Integer> m6 = new HashMap<>();
            m6.put("a", 1); m6.put("b", 2); m6.put("c", 3);
            try {
                for (int v : m6.values()) if (v == 1) m6.remove("a");
                IO.println("no-cme-values");
            } catch (ConcurrentModificationException e) {
                IO.println("cme-values");
            }

            // 7. HashSet remove during for-each -> CME
            Set<Integer> s = new HashSet<>(Set.of(1, 2, 3));
            try {
                for (int v : s) if (v == 1) s.remove(1);
                IO.println("no-cme-set");
            } catch (ConcurrentModificationException e) {
                IO.println("cme-set");
            }

            // 8. LinkedHashMap / TreeMap keySet remove first -> CME
            Map<String, Integer> lm = new LinkedHashMap<>();
            lm.put("a", 1); lm.put("b", 2);
            try {
                for (String k : lm.keySet()) if (k.equals("a")) lm.remove(k);
                IO.println("no-cme-lhm");
            } catch (ConcurrentModificationException e) {
                IO.println("cme-lhm");
            }

            // 9. List.forEach remove -> CME
            List<Integer> l = new ArrayList<>(List.of(1, 2, 3));
            try {
                l.forEach(v -> { if (v == 2) l.remove(Integer.valueOf(v)); });
                IO.println("no-cme-foreach");
            } catch (ConcurrentModificationException e) {
                IO.println("cme-foreach");
            }
        }
        "#,
    );
    assert_eq!(
        out,
        "cme-a\ncme-b\n{a=1, b=2}\ncme-put\n10,20\ncme-values\ncme-set\ncme-lhm\ncme-foreach\n"
    );
}

#[test]
fn issue63_char_array_arrays_tostring_and_default_tostring() {
    let out = run_ok(
        r#"
        import java.util.*;

        record P(int x) {}
        enum Color { RED, GREEN }
        class Empty {}

        void main() {
            // 1. char[] output and String.valueOf / new String(cs, offset, count)
            char[] cs = {'h', 'i'};
            System.out.println(cs);
            System.out.print(cs);
            System.out.println();
            IO.println(String.valueOf(cs));
            IO.println(new String(cs));
            IO.println(new String(cs, 0, 1));
            IO.println(new String(cs, 1, 1));

            // 2. Arrays.toString calls toString() on record / enum elements
            P[] ps = {new P(1), new P(2)};
            IO.println(Arrays.toString(ps));
            IO.println(Arrays.toString(Color.values()));

            // 3. Default toString() for class without toString() uses ClassName@hex
            Empty e = new Empty();
            IO.println(e.toString().startsWith("Main$Empty@"));
            IO.println(("" + e).startsWith("Main$Empty@"));
        }
        "#,
    );
    assert_eq!(
        out,
        "hi\nhi\nhi\nhi\nh\ni\n[P[x=1], P[x=2]]\n[RED, GREEN]\ntrue\ntrue\n"
    );
}

#[test]
fn issue64_javac_static_checks() {
    // 1. Definite assignment: if without else / for loop -> compile error; if+else -> ok
    let err = compile("void main() { boolean cond = true; int x; if (cond) x = 1; IO.println(x); }").unwrap_err();
    assert!(err.iter().any(|d| d.message.contains("初期化")), "got: {:?}", err);

    let err = compile("void main() { int x; for (int i = 0; i < 3; i++) x = i; IO.println(x); }").unwrap_err();
    assert!(err.iter().any(|d| d.message.contains("初期化")), "got: {:?}", err);

    assert!(compile("void main() { boolean cond = true; int x; if (cond) x = 1; else x = 2; IO.println(x); }").is_ok());

    // 2. Unreachable catch order
    let err = compile("void main() { try { int a = 1 / 0; } catch (Exception e) {} catch (ArithmeticException e) {} }").unwrap_err();
    assert!(err.iter().any(|d| d.message.contains("既に捕捉")), "got: {:?}", err);

    // 3. Duplicate case labels
    let err = compile("void main() { int x = 1; switch (x) { case 1: break; case 1: break; } }").unwrap_err();
    assert!(err.iter().any(|d| d.message.contains("重複")), "got: {:?}", err);

    // 4. Switch expression exhaustiveness (int without default, enum missing constant)
    let err = compile(r#"void main() { int x = 1; String s = switch (x) { case 1 -> "a"; }; IO.println(s); }"#).unwrap_err();
    assert!(err.iter().any(|d| d.message.contains("default")), "got: {:?}", err);

    let err = compile("enum E { A, B } void main() { E e = E.A; int n = switch (e) { case A -> 1; }; IO.println(n); }").unwrap_err();
    assert!(err.iter().any(|d| d.message.contains("網羅")), "got: {:?}", err);

    assert!(compile("enum E { A, B } void main() { E e = E.A; int n = switch (e) { case A -> 1; case B -> 2; }; IO.println(n); }").is_ok());

    // 5. Unimplemented abstract methods in interface / abstract class
    let err = compile("interface I { void f(); } class C implements I {} void main() {}").unwrap_err();
    assert!(err.iter().any(|d| d.message.contains("抽象メソッド 'f'")), "got: {:?}", err);

    let err = compile("abstract class A { abstract int f(); } class B extends A {} void main() {}").unwrap_err();
    assert!(err.iter().any(|d| d.message.contains("抽象メソッド 'f'")), "got: {:?}", err);

    // 6. Effectively-final lambda capture & friendly outer-var assignment message
    let err = compile("void main() { int base = 10; base++; List.of(1, 2).forEach(v -> IO.println(v + base)); }").unwrap_err();
    assert!(err.iter().any(|d| d.message.contains("実質的に final")), "got: {:?}", err);

    let err = compile("void main() { int total = 0; List.of(1, 2).forEach(v -> total += v); }").unwrap_err();
    assert!(err.iter().any(|d| d.message.contains("ラムダ式の中からは")), "got: {:?}", err);

    // 7. Private field access from sibling top-level class fails in non-compact file, succeeds in compact file
    let err = compile(r#"
        class P { private int v = 42; }
        public class Main {
            public static void main(String[] args) {
                P p = new P();
                IO.println(p.v);
            }
        }
    "#).unwrap_err();
    assert!(err.iter().any(|d| d.message.contains("private")), "got: {:?}", err);

    assert!(compile("class P { private int v = 42; } void main() { P p = new P(); IO.println(p.v); }").is_ok());

    // 8. Non-static field referenced from static main gives clear message
    let err = compile(r#"
        public class Main {
            int count;
            public static void main(String[] args) {
                count++;
            }
        }
    "#).unwrap_err();
    assert!(err.iter().any(|d| d.message.contains("static でないフィールド 'count'")), "got: {:?}", err);
}

#[test]
fn issue65_stdlib_and_generic_lambda_inference() {
    // 1. PriorityQueue (min-heap, reverseOrder, custom Comparator on int[])
    let out = run_ok(r#"
import java.util.*;
void main() {
    PriorityQueue<Integer> pq = new PriorityQueue<>();
    pq.offer(3); pq.offer(1); pq.offer(2);
    IO.println(pq.peek() + "," + pq.poll() + "," + pq.poll() + "," + pq.poll() + "," + pq.isEmpty());

    PriorityQueue<Integer> maxPq = new PriorityQueue<>(Comparator.reverseOrder());
    maxPq.add(3); maxPq.add(1); maxPq.add(5);
    IO.println(maxPq.poll() + "," + maxPq.poll() + "," + maxPq.poll());

    PriorityQueue<int[]> arrPq = new PriorityQueue<>((a, b) -> a[0] - b[0]);
    arrPq.offer(new int[]{30, 1});
    arrPq.offer(new int[]{10, 2});
    arrPq.offer(new int[]{20, 3});
    int[] top = arrPq.poll();
    IO.println(top[0] + ":" + top[1]);
}
    "#);
    assert_eq!(out, "1,1,2,3,true\n5,3,1\n10:2\n");

    // 2. Comparator.reverseOrder() / naturalOrder() with List.sort & thenComparing
    let out = run_ok(r#"
import java.util.*;
void main() {
    List<String> l = new ArrayList<>(List.of("bb", "a", "cc", "aa"));
    l.sort(Comparator.comparing(String::length).thenComparing(Comparator.reverseOrder()));
    IO.println(l);
    l.sort(Comparator.naturalOrder());
    IO.println(l);
}
    "#);
    assert_eq!(out, "[a, cc, bb, aa]\n[a, aa, bb, cc]\n");

    // 3. TreeSet & TreeMap navigation methods + generic cast ((TreeSet<String>) ts).first()
    let out = run_ok(r#"
import java.util.*;
void main() {
    Set<String> ts = new TreeSet<>(List.of("cherry", "apple", "banana", "date"));
    IO.println(((TreeSet<String>) ts).first() + "," + ((TreeSet<String>) ts).last());
    TreeSet<String> t = (TreeSet<String>) ts;
    IO.println(t.ceiling("b") + "," + t.floor("c") + "," + t.higher("banana") + "," + t.lower("banana"));
    IO.println(t.headSet("cherry").size() + "," + t.tailSet("banana").size() + "," + t.subSet("banana", "date").size());
    IO.println(t.pollFirst() + "," + t.pollLast() + "," + t.size());

    TreeMap<Integer, String> tm = new TreeMap<>();
    tm.put(3, "c"); tm.put(1, "a"); tm.put(2, "b"); tm.put(4, "d");
    IO.println(tm.firstKey() + "," + tm.lastKey() + "," + tm.floorKey(2) + "," + tm.ceilingKey(3));
    IO.println(tm.higherKey(2) + "," + tm.lowerKey(2));
    IO.println(tm.firstEntry().getKey() + "=" + tm.firstEntry().getValue());
    IO.println(tm.lastEntry().getKey() + "=" + tm.lastEntry().getValue());
    IO.println(tm.headMap(3).size() + "," + tm.tailMap(2).size() + "," + tm.subMap(2, 4).size());
}
    "#);
    assert_eq!(
        out,
        "apple,date\nbanana,banana,cherry,apple\n2,3,2\napple,date,2\n1,4,2,3\n3,1\n1=a\n4=d\n2,3,2\n"
    );

    // 4. List.of(array), Arrays.asList(array), Integer[] with null
    let out = run_ok(r#"
import java.util.*;
void main() {
    String[] arr = {"x", "y", "z"};
    List<String> l1 = List.of(arr);
    List<String> l2 = Arrays.asList(arr);
    IO.println(l1 + " / " + l2);
    Integer[] is = {1, null, 3};
    IO.println(Arrays.toString(is));
}
    "#);
    assert_eq!(out, "[x, y, z] / [x, y, z]\n[1, null, 3]\n");

    // 5. Stream.of, Stream.iterate + limit, Integer::intValue, OptionalInt/Double getAsInt/getAsDouble, String::valueOf
    let out = run_ok(r#"
import java.util.*;
import java.util.stream.*;
void main() {
    IO.println(Stream.of(3, 1, 2).sorted().toList());
    IO.println(Stream.iterate(1, i -> i * 2).limit(5).toList());
    IO.println(Stream.iterate(1, i -> i < 10, i -> i + 3).toList());
    List<Integer> nums = List.of(10, 20, 30);
    IO.println(nums.stream().mapToInt(Integer::intValue).sum());
    int[] a = {4, 1, 9, 2};
    IO.println(Arrays.stream(a).max().getAsInt() + "," + Arrays.stream(a).min().getAsInt());
    IO.println(Arrays.stream(a).average().getAsDouble());
    IO.println(nums.stream().map(String::valueOf).collect(Collectors.joining("-")));
}
    "#);
    assert_eq!(out, "[1, 2, 3]\n[1, 2, 4, 8, 16]\n[1, 4, 7]\n60\n9,1\n4.0\n10-20-30\n");

    // 6. Integer.parseInt(s, radix), Integer.toString(n, radix), Long radix, String.CASE_INSENSITIVE_ORDER, StringTokenizer
    let out = run_ok(r#"
import java.util.*;
void main() {
    IO.println(Integer.parseInt("ff", 16) + "," + Integer.parseInt("101", 2) + "," + Integer.toString(255, 16));
    IO.println(Long.parseLong("ff", 16) + "," + Long.toString(255L, 16));
    String[] names = {"banana", "Apple", "cherry"};
    Arrays.sort(names, String.CASE_INSENSITIVE_ORDER);
    IO.println(Arrays.toString(names));

    StringTokenizer st = new StringTokenizer("hello   world\tjava");
    IO.println(st.countTokens());
    List<String> toks = new ArrayList<>();
    while (st.hasMoreTokens()) {
        toks.add(st.nextToken());
    }
    IO.println(toks);

    StringTokenizer st2 = new StringTokenizer("a,b;c", ",;");
    IO.println(st2.nextToken() + "|" + st2.nextToken() + "|" + st2.nextToken() + "|" + st2.hasMoreTokens());
}
    "#);
    assert_eq!(
        out,
        "255,5,ff\n255,ff\n[Apple, banana, cherry]\n3\n[hello, world, java]\na|b|c|false\n"
    );

    // 7. Generic class generic method lambda type inference: Box<Integer>.map(x -> x * 2)
    let out = run_ok(r#"
import java.util.function.Function;
class Box<T> {
    private final T value;
    Box(T value) { this.value = value; }
    T get() { return value; }
    <R> Box<R> map(Function<T, R> f) {
        return new Box<>(f.apply(value));
    }
}
void main() {
    Box<Integer> b = new Box<>(5);
    Box<Integer> d = b.map(x -> x * 2);
    IO.println(d.get());
}
    "#);
    assert_eq!(out, "10\n");
}

#[test]
fn issue69_private_nestmates_and_loop_definite_assignment() {
    // 1a. Same top-level class: static main accessing own private field via instance
    let out = run_ok(r#"
public class Main {
    private int x = 3;
    public static void main(String[] a) {
        Main m = new Main();
        System.out.println(m.x);
    }
}
    "#);
    assert_eq!(out, "3\n");

    // 1b. Outer Main accessing nested static class's private field & method
    let out = run_ok(r#"
public class Main {
    static class In {
        private int z = 5;
        private int twice() { return z * 2; }
    }
    public static void main(String[] a) {
        In in = new In();
        System.out.println(in.z + "," + in.twice());
    }
}
    "#);
    assert_eq!(out, "5,10\n");

    // 1c. Nested static class accessing outer Main's private static & instance fields
    let out = run_ok(r#"
public class Main {
    private static int k = 7;
    private int j = 1;
    static class In {
        int g(Main m) { return k + m.j; }
    }
    public static void main(String[] a) {
        System.out.println(new In().g(new Main()));
    }
}
    "#);
    assert_eq!(out, "8\n");

    // 1d. Negative case (must still fail): separate top-level class's private field/method
    let err = compile(r#"
class Secret {
    private int x = 1;
    private int f() { return 2; }
}
public class Main {
    public static void main(String[] a) {
        Secret s = new Secret();
        System.out.println(s.x);
    }
}
    "#).unwrap_err();
    assert!(err.iter().any(|d| d.message.contains("private フィールド 'Secret.x'")), "got: {:?}", err);

    // 2a. while (true) with definite assignment before break
    let out = run_ok(r#"
void main() {
    int x;
    while (true) { x = 3; break; }
    IO.println(x);

    int y;
    int i = 0;
    while (true) {
        i++;
        if (i > 2) { y = i; break; }
    }
    IO.println(y);

    int z;
    for (;;) { z = 1; break; }
    IO.println(z);

    int w;
    int k = 1;
    while (true) {
        switch (k) {
            case 1: break;
        }
        w = 42;
        break;
    }
    IO.println(w);
}
    "#);
    assert_eq!(out, "3\n3\n1\n42\n");

    // 2b. Negative case (must still fail): one break path leaves x unassigned
    let err = compile(r#"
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
    "#).unwrap_err();
    assert!(err.iter().any(|d| d.message.contains("初期化される前に参照")), "got: {:?}", err);

    // 2c. Negative case (must still fail): non-constant loop condition
    let err = compile(r#"
void main() {
    int x;
    boolean cond = true;
    while (cond) {
        x = 1;
        break;
    }
    IO.println(x);
}
    "#).unwrap_err();
    assert!(err.iter().any(|d| d.message.contains("初期化される前に参照")), "got: {:?}", err);
}

#[test]
fn issue70_compareto_collection_tostring_treemap_enum_and_multicatch() {
    // 1. Natural order sort & max/min using user-defined compareTo + l.sort(null)
    let out = run_ok(r#"
import java.util.*;
class P implements Comparable<P> {
    int v;
    P(int v) { this.v = v; }
    public int compareTo(P o) { return v - o.v; }
    public String toString() { return "P(" + v + ")"; }
}
record R(int v) implements Comparable<R> {
    public int compareTo(R o) { return v - o.v; }
}
void main() {
    List<P> l = new ArrayList<>();
    l.add(new P(3)); l.add(new P(9)); l.add(new P(1));
    Collections.sort(l);
    IO.println(l);
    IO.println(Collections.max(l).v + "," + Collections.min(l).v);

    List<P> l2 = new ArrayList<>(List.of(new P(5), new P(2), new P(8)));
    l2.sort(null);
    IO.println(l2);

    List<String> sl = new ArrayList<>(List.of("b", "c", "a"));
    sl.sort(null);
    IO.println(sl);

    P[] arr = { new P(4), new P(1), new P(3) };
    Arrays.sort(arr);
    IO.println(Arrays.toString(arr));

    IO.println(List.of(new P(7), new P(2), new P(5)).stream().sorted().toList());

    List<R> rl = new ArrayList<>(List.of(new R(3), new R(1), new R(2)));
    Collections.sort(rl);
    IO.println(rl);
}
    "#);
    assert_eq!(
        out,
        "[P(1), P(3), P(9)]\n9,1\n[P(2), P(5), P(8)]\n[a, b, c]\n[P(1), P(3), P(4)]\n[P(2), P(5), P(7)]\n[R[v=1], R[v=2], R[v=3]]\n"
    );

    // 2. Collection toString calls user toString() and enum name
    let out = run_ok(r#"
import java.util.*;
class P { public String toString() { return "p"; } }
enum C { A, B }
void main() {
    List<P> l = new ArrayList<>(); l.add(new P());
    IO.println(l);
    IO.println(List.of(new P()));
    Map<String, P> m = new HashMap<>(); m.put("k", new P());
    IO.println(m);
    List<C> lc = new ArrayList<>(); lc.add(C.A);
    IO.println(lc);
    IO.println(List.of(C.values()));
    IO.println(Arrays.asList(C.values()));
}
    "#);
    assert_eq!(out, "[p]\n[p]\n{k=p}\n[A]\n[A, B]\n[A, B]\n");

    // 3. TreeMap with enum keys sorts by enum ordinal order
    let out = run_ok(r#"
import java.util.*;
enum C { A, B, D }
void main() {
    Map<C, Integer> m = new TreeMap<>();
    m.put(C.D, 3);
    m.put(C.B, 1);
    m.put(C.A, 2);
    IO.println(m);
}
    "#);
    assert_eq!(out, "{A=2, B=1, D=3}\n");

    // 4. Multi-catch matches 1st, 2nd, and 3rd listed exception types
    let out = run_ok(r#"
void main() {
    try { Integer.parseInt("x"); }
    catch (ArithmeticException | NumberFormatException e) { IO.println("c1"); }

    try { int[] a = new int[1]; int x = a[5]; }
    catch (ArithmeticException | ArrayIndexOutOfBoundsException e) { IO.println("c2"); }

    try { Object o = "hi"; Integer n = (Integer) o; }
    catch (ArithmeticException | NullPointerException | ClassCastException e) { IO.println("c3"); }
}
    "#);
    assert_eq!(out, "c1\nc2\nc3\n");
}

#[test]
fn issue71_for_comma_func_collections_pq_tree_diamond_and_misc() {
    // 1. Comma-separated init and update in for loops
    let out = run_ok(r#"
void main() {
    int sum = 0;
    for (int i = 0, j = 5; i < j; i++, j--) {
        sum += i * 10 + j;
    }
    IO.println(sum);

    int a, b;
    int prod = 0;
    for (a = 1, b = 4; a < b; a++, b--) {
        prod += a * b;
    }
    IO.println(prod);
}
    "#);
    assert_eq!(out, "42\n10\n");

    // 2. Collections with functional interface type arguments
    let out = run_ok(r#"
import java.util.*;
import java.util.function.*;
void main() {
    List<Runnable> rs = new ArrayList<>();
    rs.add(() -> IO.println("a"));
    rs.get(0).run();
    for (Runnable r : rs) r.run();

    List<Supplier<String>> l = new ArrayList<>();
    l.add(() -> "s");
    IO.println(l.get(0).get());

    List<Function<Integer, Integer>> f = List.of(x -> x + 1);
    IO.println(f.get(0).apply(1));
}
    "#);
    assert_eq!(out, "a\na\ns\n2\n");

    // 3. PriorityQueue element type, record/int[] comparators, comparingInt, addAll
    let out = run_ok(r#"
import java.util.*;
record Item(String n) {}
void main() {
    PriorityQueue<String> pq = new PriorityQueue<>();
    pq.add("b"); pq.add("a");
    IO.println(pq.poll() + pq.poll());

    PriorityQueue<Item> q = new PriorityQueue<>(Comparator.comparing(Item::n));
    q.add(new Item("z")); q.add(new Item("m"));
    IO.println(q.poll().n());

    PriorityQueue<int[]> p = new PriorityQueue<>((a, b) -> a[0] - b[0]);
    p.add(new int[]{5, 1}); p.add(new int[]{2, 9});
    IO.println(p.poll()[0]);

    PriorityQueue<int[]> p2 = new PriorityQueue<>(Comparator.comparingInt(a -> a[0]));
    p2.add(new int[]{8, 1}); p2.add(new int[]{3, 7});
    IO.println(p2.poll()[0]);

    PriorityQueue<Integer> p3 = new PriorityQueue<>();
    p3.addAll(List.of(3, 9, 1));
    IO.println(p3.poll() + "," + p3.poll() + "," + p3.poll());
}
    "#);
    assert_eq!(out, "ab\nm\n2\n3\n1,3,9\n");

    // 4. TreeMap / TreeSet methods: pollFirstEntry, pollLastEntry, descendingMap, descendingSet, descendingIterator
    let out = run_ok(r#"
import java.util.*;
void main() {
    TreeMap<Integer, String> m = new TreeMap<>();
    m.put(1, "a"); m.put(3, "c"); m.put(2, "b");
    IO.println(m.descendingMap());
    var e1 = m.pollFirstEntry();
    IO.println(e1.getKey() + "=" + e1.getValue() + "," + m.size());
    IO.println(m.lastEntry().getKey());

    TreeSet<Integer> s = new TreeSet<>();
    s.add(1); s.add(3); s.add(2);
    IO.println(s.descendingSet());
    var it = s.descendingIterator();
    IO.println(it.next() + "," + it.next());
    IO.println(s.pollLast() + "," + s.size());
}
    "#);
    assert_eq!(out, "{3=c, 2=b, 1=a}\n1=a,2\n3\n[3, 2, 1]\n3,2\n3,2\n");

    // 5. Diamond operator type inference from constructor arg: new Box<>(5).map(x -> x * 2).v
    let out = run_ok(r#"
import java.util.function.Function;
class Box<T> {
    T v;
    Box(T v) { this.v = v; }
    <R> Box<R> map(Function<T, R> f) { return new Box<>(f.apply(v)); }
}
void main() {
    IO.println(new Box<>(5).map(x -> x * 2).v);
}
    "#);
    assert_eq!(out, "10\n");

    // 6a. IntStream.empty(), array.toString() & [I@hex format, compact getClass().getName()
    let out = run_ok(r#"
import java.util.stream.*;
class P {}
void main() {
    IO.println(IntStream.empty().count());
    int[] a = {1, 2};
    IO.println(a.toString().startsWith("[I@"));
    IO.println(("" + a).startsWith("[I@"));
    IO.println(String.valueOf((Object) a).startsWith("[I@"));
    P p = new P();
    IO.println(p.getClass().getName());
    IO.println(p.getClass().getSimpleName());
    IO.println(p.toString().startsWith("Main$P@"));
}
    "#);
    assert_eq!(out, "0\ntrue\ntrue\ntrue\nMain$P\nP\ntrue\n");

    // 6b. Separate top-level class alongside public class Main: P@hex (NOT Main$P@hex)
    let out = run_ok(r#"
class P {}
public class Main {
    public static void main(String[] args) {
        P p = new P();
        System.out.println(p.getClass().getName());
        System.out.println(p.toString().startsWith("P@"));
    }
}
    "#);
    assert_eq!(out, "P\ntrue\n");
}

#[test]
fn issue80_deep_recursion_with_high_call_depth() {
    let source = r#"
int depth(int n) {
    if (n <= 0) return 0;
    return 1 + depth(n - 1);
}
void main() {
    IO.println(depth(20000));
}
"#;
    let prog = compile(source).expect("compile failed");
    let mut vm = Vm::new(prog, VmConfig::default());
    vm.set_limits(Some(5_000_000), Some(500_000), None, None);
    let outcome = vm.run();
    assert!(matches!(outcome, VmOutcome::Finished { .. }), "unexpected outcome: {:?}", outcome);
    assert_eq!(vm.output(), "20000\n");
}








































/// Issue #114: 対話中の `System.in` で入力を待つ。`None` は入力の終わり
fn run_interactively(body: &str, inputs: &[Option<&str>]) -> (String, VmOutcome) {
    let source = format!(
        "import java.io.*; import java.util.*; import java.util.stream.*;
        class Main {{
            static int ask() {{ return new Scanner(System.in).nextInt(); }}
            public static void main(String[] args) throws IOException {{ {body} }}
        }}"
    );
    let mut vm = Vm::new(compile(&source).expect("コンパイルできる"), VmConfig::default());
    let mut inputs = inputs.iter();
    loop {
        match vm.run() {
            VmOutcome::WaitingForInput { .. } => match inputs.next().expect("入力が足りない") {
                Some(line) => vm.provide_input(line.to_string()),
                None => vm.provide_eof(),
            },
            outcome => {
                assert!(inputs.next().is_none(), "読まれていない入力がある: {}", vm.output());
                return (vm.output().to_string(), outcome);
            }
        }
    }
}

#[test]
fn test_issue114_interactive_system_in() {
    let cases: &[(&str, &[Option<&str>], &str)] = &[
        (
            "Scanner sc = new Scanner(System.in); int n = sc.nextInt(); int s = 0;
             for (int i = 0; i < n; i++) s += sc.nextInt();
             sc.nextLine(); System.out.println(s + sc.nextLine());",
            &[Some("2"), Some(""), Some("3 4"), Some("x y")],
            "7x y\n",
        ),
        (
            "Scanner sc = new Scanner(System.in); int s = 0; while (sc.hasNextInt()) s += sc.nextInt(); System.out.println(s);",
            &[Some("1 2"), Some("3"), None],
            "6\n",
        ),
        ("System.out.println(ask() + ask());", &[Some("5"), Some("6")], "11\n"),
        (
            "BufferedReader br = new BufferedReader(new InputStreamReader(System.in)); String s;
             while ((s = br.readLine()) != null) System.out.print(\"<\" + s + \">\");",
            &[Some("ab"), Some(""), None],
            "<ab><>",
        ),
        (
            "Scanner sc = new Scanner(new BufferedReader(new InputStreamReader(System.in))); System.out.println(sc.next());",
            &[Some("a b")],
            "a\n",
        ),
        (
            "System.out.print(System.in.read()); System.out.print(System.in.read()); System.out.print(System.in.read()); System.out.print(System.in.read());",
            &[Some("a"), None],
            "9710-1-1",
        ),
    ];
    for (body, inputs, expected) in cases {
        let (output, outcome) = run_interactively(body, inputs);
        assert!(matches!(outcome, VmOutcome::Finished { .. }), "{body}: {outcome:?}");
        assert_eq!(&output, expected, "{body}");
    }

    // ライブラリの中から呼ばれたラムダ式では待てない
    let (_, outcome) = run_interactively(
        "Scanner sc = new Scanner(System.in); System.out.println(IntStream.range(0, 2).map(i -> sc.nextInt()).sum());",
        &[],
    );
    assert!(matches!(outcome, VmOutcome::RuntimeError(d) if d.message.contains("対話入力を待てません")));
}

#[test]
fn types_in_other_files_win_over_library_types() {
    let run = |files: &[(&str, &str)]| {
        let program = compile_files(files).unwrap_or_else(|e| panic!("コンパイルに失敗しました: {e:?}"));
        let mut vm = Vm::new(program, VmConfig::default());
        assert!(matches!(vm.run_with_inputs(&[]), VmOutcome::Finished { .. }));
        vm.take_output()
    };
    let main = r#"
        public class Main {
            public static void main(String[] args) {
                System.out.println(DayOfWeek.SUN.label() + " " + DayOfWeek.values().length);
                Character[] party = { new Character("A"), new Character("B") };
                Character[] copy = new Character[] { party[1] };
                System.out.println(copy[0].name() + party.length);
            }
        }
    "#;
    let day = "public enum DayOfWeek { SUN, MON; public String label() { return name() + \"!\"; } }";
    let character = "public record Character(String name) {}";
    let output = run(&[("Main.java", main), ("DayOfWeek.java", day), ("Character.java", character)]);
    assert_eq!(output, "SUN! 2\nB2\n");

    // import したものは、ほかのファイルのクラスより優先する
    let main = r#"
        import java.time.DayOfWeek;
        public class Main {
            public static void main(String[] args) {
                DayOfWeek day = DayOfWeek.MONDAY;
                System.out.println(day.getValue());
            }
        }
    "#;
    assert!(matches!(compile_files(&[("Main.java", main)]), Ok(_)));

    // 宣言も import もなければ、今までどおりエラーにする
    let main = "public class Main { public static void main(String[] args) { DayOfWeek day = null; } }";
    assert!(compile_files(&[("Main.java", main), ("A.java", "class A {}")]).is_err());
}

/// 複数ファイルを実行し、最初のエラーの（ファイル名, 行番号）を返す
fn first_error_place(files: &[(&str, &str)]) -> (Option<String>, u32) {
    let error = match compile_files(files) {
        Err(errors) => errors[0].clone(),
        Ok(program) => match Vm::new(program, VmConfig::default()).run_with_inputs(&[]) {
            VmOutcome::RuntimeError(error) => error,
            other => panic!("エラーを期待しましたが {other:?} になりました"),
        },
    };
    (error.file, error.span.line)
}

#[test]
fn errors_in_multiple_files_have_file_names() {
    let call_f = "public class Main {\n    public static void main(String[] args) {\n        new B().f();\n    }\n}";
    let place = |main: &str, b: &str| first_error_place(&[("Main.java", main), ("B.java", b)]);
    let at = |file: &str, line: u32| (Some(file.to_string()), line);

    // B.java のエラー
    for (body, line) in [
        ("int x = \"a\";", 3),
        ("final int x = 1;\n        x = 2;", 4),
        ("int x;\n        int y = x;", 4),
        ("int x = 1 / 0;", 3),
        ("String s = null;\n        s.length();", 4),
        ("throw new IllegalStateException(\"a\");", 3),
        ("Runnable r = () -> {\n            int[] a = new int[1];\n            a[1] = 0;\n        };\n        r.run();", 5),
        ("java.util.List.of(1).forEach(n -> {\n            int x = n / 0;\n        });", 4),
        ("while (true) {}", 3),
        ("f();", 3),
    ] {
        let b = format!("class B {{\n    void f() {{\n        {body}\n    }}\n}}");
        assert_eq!(place(call_f, &b), at("B.java", line), "{body}");
    }
    let throws_custom = "class B {\n    void f() {\n        throw new E();\n    }\n}\nclass E extends RuntimeException {}";
    assert_eq!(place(call_f, throws_custom), at("B.java", 3));

    // Main.java のエラー。B.java は正しい
    let b = "class B {\n    void f() {}\n}";
    assert_eq!(place(&call_f.replace("new B()", "int x = \"a\";"), b), at("Main.java", 3));
    assert_eq!(place(&call_f.replace("new B().f()", "int x = 1 / 0"), b), at("Main.java", 3));
    assert_eq!(place(&call_f.replace(".f()", ".g()"), b), at("Main.java", 3));

    // どのファイルのエラーでもないものと、1ファイルだけのときは、ファイル名を付けない
    assert_eq!(first_error_place(&[("A.java", "class A {}"), ("B.java", b)]).0, None);
    assert_eq!(first_error_place(&[("Main.java", &call_f.replace("new B().f()", "int x = 1 / 0"))]), (None, 3));
}

#[test]
fn public_types_are_checked_only_without_compact_main() {
    // クラスを書かない形では、public な型も内部クラスなので、ファイル名と違っていてよい
    let types = "public class Dog {}\npublic record P(int x) {}\npublic enum E { A }\npublic interface I {}\n";
    assert!(compile_files(&[("Main.java", &format!("{types}void main() {{ IO.println(new P(1)); }}"))]).is_ok());

    let with_class = format!("{types}class Main {{ public static void main(String[] args) {{}} }}");
    let errors = compile_files(&[("Main.java", &with_class)]).unwrap_err();
    assert_eq!(errors.len(), 4, "{errors:?}");
    assert!(errors.iter().all(|e| e.to_string().contains("ファイル名")), "{errors:?}");
}

#[test]
fn nested_types_with_the_same_name_are_told_apart() {
    let a = "public class A {\n    static class Node { int v = 1; }\n    static Node make() { return new Node(); }\n}\n";
    let b = "public class B {\n    static class Node { int v = 2; }\n    static Node make() { return new Node(); }\n}\n";
    let main = |body: &str| format!("public class Main {{\n    public static void main(String[] args) {{\n{body}\n    }}\n}}\n");

    let ok = main("A.Node a = A.make(); B.Node b = new B.Node(); System.out.println(a.v + b.v);");
    assert!(compile_files(&[("A.java", a), ("B.java", b), ("Main.java", &ok)]).is_ok());

    // エラー文では、どちらの型かが分かるように、外側の名前を付ける
    let mixed = main("B.Node b = A.make();");
    let errors = compile_files(&[("A.java", a), ("B.java", b), ("Main.java", &mixed)]).unwrap_err();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].message.contains("B.Node") && errors[0].message.contains("A.Node"), "{errors:?}");
    assert_eq!(errors[0].file.as_deref(), Some("Main.java"));
}

#[test]
fn errors_in_a_called_main_are_reported_once() {
    let src = "class App { public static void main(String[] a) { int x = \"s\"; } }\n\
               class Main { public static void main(String[] a) { App.main(a); } }\n";
    let errors = compile(src).unwrap_err();
    assert_eq!(errors.len(), 1, "{errors:?}");
}

/// 1行ずつ入力を渡しても、文字コード付きの Reader や `System.in` をそのまま読むコードが動く（#245）
#[test]
fn streams_wait_for_interactive_input() {
    let (output, outcome) = run_interactively(
        "BufferedReader r = new BufferedReader(new InputStreamReader(System.in, \"UTF-8\"));
         PrintWriter w = new PrintWriter(new BufferedWriter(new OutputStreamWriter(System.out)), true);
         w.println(\"[\" + r.readLine() + \"]\"); w.println(\"[\" + r.readLine() + \"]\"); w.println(r.readLine());",
        &[Some("日本"), Some("b"), None],
    );
    assert!(matches!(outcome, VmOutcome::Finished { .. }), "{outcome:?}");
    assert_eq!(output, "[日本]\n[b]\nnull\n");

    let (output, outcome) = run_interactively(
        "InputStream in = System.in; int c; int sum = 0; while ((c = in.read()) != -1) { sum += c; } System.out.println(sum);",
        &[Some("a"), Some("b"), None],
    );
    assert!(matches!(outcome, VmOutcome::Finished { .. }), "{outcome:?}");
    assert_eq!(output, "215\n");
}

/// 入力を一括で渡したとき、先に作った `Scanner` が読み込んだ分は、ほかからは読めない（#253）
#[test]
fn given_input_is_read_once() {
    let run = |body: &str| {
        let source = format!(
            "import java.io.*; import java.util.*;
             class Main {{
                 static int read() {{ return new Scanner(System.in).nextInt(); }}
                 public static void main(String[] args) throws IOException {{ {body} }}
             }}"
        );
        let mut vm = Vm::new(compile(&source).expect("コンパイルできる"), VmConfig::default());
        vm.set_stdin("1\n2\n3\n".to_string());
        let outcome = vm.run();
        (vm.take_output(), if let VmOutcome::RuntimeError(e) = outcome { e.message } else { String::new() })
    };
    for body in ["System.out.println(read() + read());", "int sum = 0; for (int i = 0; i < 3; i++) { sum += read(); }"] {
        let (output, message) = run(body);
        assert_eq!(output, "");
        assert!(message.contains("使い回してください"), "{message}");
    }
    let (output, message) = run("Scanner s = new Scanner(System.in); System.out.println(s.nextInt()); s.close(); read();");
    assert_eq!(output, "1\n");
    assert!(message.contains("close()"), "{message}");

    let same = |body: &str, expected: &str| assert_eq!(run(body), (expected.to_string(), String::new()), "{body}");
    same("System.out.println(read()); System.out.println(IO.readln());", "1\nnull\n");
    same("System.out.println(IO.readln()); System.out.println(new Scanner(System.in).hasNextInt());", "1\nfalse\n");
    same("System.out.println(System.in.read()); System.out.println(read());", "49\n2\n");
    same("Scanner s = new Scanner(System.in); System.out.println(s.nextInt() + s.nextInt() + s.nextInt());", "6\n");
}

/// 1行ずつ入力を渡すときは、`Scanner` を何度作っても、次の行を読む（#253）
#[test]
fn interactive_input_is_read_line_by_line() {
    let (output, outcome) = run_interactively("System.out.println(ask() + ask() * 10);", &[Some("1"), Some("2")]);
    assert!(matches!(outcome, VmOutcome::Finished { .. }), "{outcome:?}");
    assert_eq!(output, "21\n");

    let (output, outcome) =
        run_interactively("Scanner s = new Scanner(System.in); System.out.println(s.nextInt()); s.close(); ask();", &[Some("1")]);
    assert!(matches!(outcome, VmOutcome::RuntimeError(_)), "{outcome:?}");
    assert_eq!(output, "1\n");
}

/// 対応していない文字コードは、存在しない名前とは違うメッセージにする（#254）
#[test]
fn unsupported_charsets_are_reported() {
    for (name, expected) in [("Shift_JIS", "対応していません"), ("EUC-JP", "対応していません"), ("NOPE", "存在しません")] {
        let source = format!("void main() throws Exception {{ \"あ\".getBytes(\"{name}\"); }}");
        let mut vm = Vm::new(compile(&source).expect("コンパイルできる"), VmConfig::default());
        let VmOutcome::RuntimeError(error) = vm.run() else { panic!("{name} が例外にならない") };
        assert!(error.message.contains(expected), "{}", error.message);
    }
}

/// Java で書いた標準ライブラリの中で例外が起きても、それを呼んだ、利用者のコードの行を表示する（#250）
#[test]
fn errors_in_java_libraries_point_at_the_caller() {
    let source = "void f(int n) {\n    if (n > 0) f(n - 1);\n    else Math.absExact(Integer.MIN_VALUE);\n}\nvoid main() {\n    f(2);\n}";
    let line = |program| match Vm::new(program, VmConfig::default()).run() {
        VmOutcome::RuntimeError(error) => (error.span.line, error.file),
        outcome => panic!("例外にならない: {outcome:?}"),
    };
    assert_eq!(line(compile(source).expect("コンパイルできる")), (3, None));

    let helper = "class Helper {\n    static int size(int n) { return Math.absExact(n); }\n}";
    let main = "class Main {\n    public static void main(String[] args) { Helper.size(Integer.MIN_VALUE); }\n}";
    let program = compile_files(&[("Main.java", main), ("Helper.java", helper)]).expect("コンパイルできる");
    assert_eq!(line(program), (2, Some("Helper.java".to_string())));
}

#[test]
fn threads_and_network_are_reported_as_unsupported() {
    let messages = |src: &str| -> Vec<String> { compile(src).unwrap_err().into_iter().map(|d| d.message).collect() };
    let thread = |name: &str| format!("Demitasse はスレッドなどの並行処理に対応していないので、'{name}' は使えません");
    let network = |name: &str| format!("Demitasse はネットワーク通信に対応していないので、'{name}' は使えません");

    // 同じ型のエラーは、1回だけ
    assert_eq!(messages("void main() { Thread t = new Thread(() -> IO.println(1)); t.start(); }"), [thread("Thread")]);
    assert_eq!(
        messages("import java.util.concurrent.*; void main() { ExecutorService e = Executors.newFixedThreadPool(2); e.shutdown(); }"),
        [thread("ExecutorService"), thread("Executors")]
    );
    assert_eq!(
        messages("import java.util.concurrent.*; void main() { try { IO.println(1); } catch (ExecutionException e) { } }"),
        [thread("ExecutionException")]
    );
    // 継承したときは、`start` などが見つからないというエラーを並べない
    assert_eq!(
        messages("class W extends Thread { @Override public void run() { setName(\"a\"); } } void main() { new W().start(); }"),
        [thread("Thread")]
    );
    assert_eq!(messages("void main() { new Thread() { public void run() { } }.start(); }"), [thread("Thread")]);
    assert_eq!(messages("void main() throws Exception { Object o = new Object(); o.wait(); }"), [thread("wait()")]);
    assert_eq!(messages("class Q { synchronized void a() { notifyAll(); } } void main() { new Q().notify(); }"), [
        thread("notify()"),
        thread("notifyAll()")
    ]);
    assert_eq!(
        messages("import java.net.*; void main() throws Exception { var s = new Socket(\"localhost\", 80); }"),
        [network("Socket")]
    );
    assert_eq!(
        messages("import java.net.http.*; void main() { var c = HttpClient.newHttpClient(); }"),
        [network("HttpClient")]
    );

    // 自分で宣言したクラスやメソッドは使える
    let own = r#"
        class Thread { void start() { IO.println("start"); } void wait(String s) { IO.println(s); } }
        class Socket { void notify(int n) { IO.println(n); } }
        void main() { var t = new Thread(); t.start(); t.wait("a"); new Socket().notify(3); }
    "#;
    assert_eq!(run_ok(own), "start\na\n3\n");
    // ふつうの書き間違いは、今までどおり
    assert_eq!(messages("void main() { Strin s = null; }"), ["未定義の型 'Strin' です"]);
}

#[test]
fn host_places_and_reads_files() {
    let vm_of = |source: &str| Vm::new(compile(source).expect("コンパイルに失敗しました"), VmConfig::default());
    let names = |vm: &Vm| vm.file_names().join(" ");
    let text = |vm: &Vm, path: &str| vm.read_file(path).map(|b| String::from_utf8(b).unwrap());
    let header = "import java.io.*; import java.nio.file.*;\n";

    let mut vm = vm_of(&format!(
        r#"{header}void main() throws IOException {{
            IO.println(Files.readString(Path.of("data/in.txt")) + Files.isDirectory(Path.of("data")));
            Files.delete(Path.of("old.txt"));
            Files.writeString(Path.of("over.txt"), "AB", StandardOpenOption.CREATE);
            Files.writeString(Path.of("log.txt"), "2", StandardOpenOption.APPEND);
            try (var out = new FileOutputStream("b.bin")) {{ out.write(255); out.write(0); }}
            Files.writeString(Path.of("/tmp/t.txt"), "t");
            Files.createDirectory(Path.of("empty"));
            Files.move(Path.of("data"), Path.of("moved"));
            var w = new BufferedWriter(new FileWriter("unflushed.txt"));
            w.write("x");
        }}"#
    ));
    for (path, content) in [("data/in.txt", "あ"), ("./old.txt", "o"), ("over.txt", "12345"), ("/work/x/../log.txt", "1")] {
        assert!(vm.write_file(path, content.into()), "{path}");
    }
    for path in ["", "/", "/work", "/tmp", ".", "data", "data/in.txt/x", "dir/"] {
        assert!(!vm.write_file(path, Vec::new()), "{path}");
    }
    assert_eq!(names(&vm), "data/in.txt log.txt old.txt over.txt");
    assert!(matches!(vm.run(), VmOutcome::Finished { .. }), "{}", vm.stderr());
    assert_eq!(vm.output(), "あtrue\n");
    assert_eq!(names(&vm), "/tmp/t.txt b.bin log.txt moved/in.txt over.txt unflushed.txt");
    assert_eq!(text(&vm, "over.txt").as_deref(), Some("AB345"));
    assert_eq!(text(&vm, "/work/log.txt").as_deref(), Some("12"));
    assert_eq!(text(&vm, "unflushed.txt").as_deref(), Some(""));
    assert_eq!(vm.read_file("b.bin"), Some(vec![255, 0]));
    assert_eq!((vm.read_file("empty"), vm.read_file("old.txt")), (None, None));
    // 実行を始めたあとは置けない
    assert!(!vm.write_file("late.txt", Vec::new()));

    // ファイルを使わないプログラムでは、置いたまま残る
    let mut vm = vm_of("void main() { IO.println(1); }");
    assert!(vm.write_file("a.txt", b"a".to_vec()));
    assert!(matches!(vm.run(), VmOutcome::Finished { .. }));
    assert_eq!((names(&vm), text(&vm, "a.txt")), ("a.txt".to_string(), Some("a".to_string())));

    // 途中で例外になっても、そこまでに書いたものを読める
    let mut vm = vm_of(&format!(r#"{header}void main() throws IOException {{ Files.writeString(Path.of("a"), "1"); Files.readString(Path.of("b")); }}"#));
    assert!(matches!(vm.run(), VmOutcome::RuntimeError(_)));
    assert_eq!(names(&vm), "a");
}
