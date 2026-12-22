import init, { EspressoSession } from "./pkg/espresso_wasm.js";

const SAMPLES = [
  {
    name: "Hello World (Java 25 Compact Source)",
    code: `void main() {
    var name = "Espresso";
    IO.println("Hello, " + name + "!");
    IO.println("Java 25 サブセットがブラウザで動いています。");
}
`,
  },
  {
    name: "FizzBuzz (for / if-else)",
    code: `void main() {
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
`,
  },
  {
    name: "対話入力 (IO.readln & parseInt)",
    code: `void main() {
    var name = IO.readln("お名前を入力してください: ");
    var ageStr = IO.readln("年齢を入力してください: ");
    int age = Integer.parseInt(ageStr);
    IO.println(name + "さんは来年で " + (age + 1) + " 歳ですね！");
}
`,
  },
  {
    name: "メソッド & 再帰 (フィボナッチ数列)",
    code: `void main() {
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
`,
  },
  {
    name: "配列・ソート & 2次元配列 (Arrays)",
    code: `void main() {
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
`,
  },
  {
    name: "String メソッド & switch アロー構文",
    code: `void main() {
    String csv = "  Java, Rust, Wasm  ";
    String[] langs = csv.trim().split(", ");
    for (int i = 0; i < langs.length; i++) {
        String lang = langs[i];
        switch (lang.toLowerCase()) {
            case "java" -> System.out.println(lang + " -> Espresso のターゲット言語！");
            case "rust", "wasm" -> System.out.println(lang + " -> Espresso の実装技術！");
            default -> System.out.println(lang);
        }
    }
}
`,
  },
  {
    name: "Math & char (おみくじ・文字コード)",
    code: `void main() {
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
`,
  },
  {
    name: "クラス・継承 & ポリモーフィズム (class / extends / super)",
    code: `class Animal {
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
`,
  },
  {
    name: "record & List & 拡張 for 文",
    code: `record Point(int x, int y) {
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
`,
  },
  {
    name: "例外処理 (try-catch-finally)",
    code: `void main() {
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
`,
  },
  {
    name: "interface / enum / switch 式",
    code: `enum Rank {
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
`,
  },
  {
    name: "複数ファイル構成 (Main.java + Student.java)",
    files: [
      {
        name: "Main.java",
        code: `import java.util.List;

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
`,
      },
      {
        name: "Student.java",
        code: `public class Student {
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
`,
      },
    ],
  },
  {
    name: "ラムダ・Stream API・Optional",
    code: `record Student(String name, int score) {}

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
`,
  },
  {
    name: "パターンマッチング・java.time・BigDecimal",
    code: `import java.math.BigDecimal;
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
`,
  },
  {
    name: "従来クラス形式 (public class Main)",
    code: `public class Main {
    public static void main(String[] args) {
        final double pi = 3.14159;
        var r = 5;
        var area = pi * r * r;
        IO.println("半径 " + r + " の円の面積 = " + area);
    }
}
`,
  },
  {
    name: "安全装置デモ (無限ループ検知)",
    code: `void main() {
    IO.println("無限ループを開始します...");
    int count = 0;
    while (true) {
        count++;
    }
}
`,
  },
];

const sampleSelect = document.getElementById("sample-select");
const maxStepsInput = document.getElementById("max-steps");
const runBtn = document.getElementById("run-btn");
const clearBtn = document.getElementById("clear-btn");
const wasmStatus = document.getElementById("wasm-status");
const execMeta = document.getElementById("exec-meta");
const editor = document.getElementById("code-editor");
const lineNumbers = document.getElementById("line-numbers");
const consoleOutput = document.getElementById("console-output");
const stdinForm = document.getElementById("stdin-form");
const stdinPrompt = document.getElementById("stdin-prompt");
const stdinInput = document.getElementById("stdin-input");
const stdinEofBtn = document.getElementById("stdin-eof");
let stdinEcho = "";
const fileTabsEl = document.getElementById("file-tabs");
const addFileBtn = document.getElementById("add-file-btn");

let files = [{ name: "Main.java", code: SAMPLES[0].code }];
let activeFileIndex = 0;
let activeSession = null;
let startTime = 0;

function renderFileTabs() {
  fileTabsEl.innerHTML = "";
  files.forEach((f, idx) => {
    const tab = document.createElement("div");
    tab.className = "file-tab" + (idx === activeFileIndex ? " active" : "");
    const label = document.createElement("span");
    label.textContent = f.name;
    tab.appendChild(label);
    tab.addEventListener("click", () => {
      files[activeFileIndex].code = editor.value;
      activeFileIndex = idx;
      editor.value = files[activeFileIndex].code;
      updateLineNumbers();
      renderFileTabs();
    });
    if (files.length > 1) {
      const closeBtn = document.createElement("button");
      closeBtn.className = "file-tab-close";
      closeBtn.textContent = "×";
      closeBtn.title = "ファイルを閉じる";
      closeBtn.addEventListener("click", (ev) => {
        ev.stopPropagation();
        files[activeFileIndex].code = editor.value;
        files.splice(idx, 1);
        if (activeFileIndex >= files.length) {
          activeFileIndex = files.length - 1;
        }
        editor.value = files[activeFileIndex].code;
        updateLineNumbers();
        renderFileTabs();
      });
      tab.appendChild(closeBtn);
    }
    fileTabsEl.appendChild(tab);
  });
}

addFileBtn.addEventListener("click", () => {
  const name = prompt("新しいファイル名（例: Helper.java）:", `Class${files.length + 1}.java`);
  if (!name || !name.trim()) return;
  const trimmed = name.trim();
  const className = trimmed.replace(/\.java$/, "");
  files[activeFileIndex].code = editor.value;
  files.push({
    name: trimmed.endsWith(".java") ? trimmed : trimmed + ".java",
    code: `public class ${className} {\n    \n}\n`,
  });
  activeFileIndex = files.length - 1;
  editor.value = files[activeFileIndex].code;
  updateLineNumbers();
  renderFileTabs();
});

function updateLineNumbers() {
  const count = editor.value.split("\n").length;
  let text = "";
  for (let i = 1; i <= count; i++) {
    text += i + (i < count ? "\n" : "");
  }
  lineNumbers.textContent = text;
}

editor.addEventListener("input", updateLineNumbers);
editor.addEventListener("scroll", () => {
  lineNumbers.scrollTop = editor.scrollTop;
});
editor.addEventListener("keydown", (e) => {
  if ((e.ctrlKey || e.metaKey) && e.key === "Enter") {
    e.preventDefault();
    if (!runBtn.disabled) {
      runProgram();
    }
  } else if (e.key === "Tab") {
    e.preventDefault();
    const start = editor.selectionStart;
    const end = editor.selectionEnd;
    editor.value =
      editor.value.substring(0, start) + "    " + editor.value.substring(end);
    editor.selectionStart = editor.selectionEnd = start + 4;
    updateLineNumbers();
  }
});

for (let i = 0; i < SAMPLES.length; i++) {
  const opt = document.createElement("option");
  opt.value = String(i);
  opt.textContent = SAMPLES[i].name;
  sampleSelect.appendChild(opt);
}

sampleSelect.addEventListener("change", () => {
  const idx = Number(sampleSelect.value);
  const sample = SAMPLES[idx];
  if (sample.files) {
    files = sample.files.map((f) => ({ name: f.name, code: f.code }));
  } else {
    files = [{ name: "Main.java", code: sample.code }];
  }
  activeFileIndex = 0;
  editor.value = files[0].code;
  updateLineNumbers();
  renderFileTabs();
});

editor.value = files[0].code;
updateLineNumbers();
renderFileTabs();

function clearConsole() {
  consoleOutput.textContent = "";
  execMeta.textContent = "";
  stdinForm.classList.add("hidden");
}

function appendText(text, className = "") {
  if (!text) return;
  if (className) {
    const span = document.createElement("span");
    span.className = className;
    span.textContent = text;
    consoleOutput.appendChild(span);
  } else {
    consoleOutput.appendChild(document.createTextNode(text));
  }
  consoleOutput.scrollTop = consoleOutput.scrollHeight;
}

function appendError(diag) {
  const div = document.createElement("div");
  div.className = "console-line-error";
  const filePart = diag.file ? `${diag.file}: ` : "";
  const loc = diag.line > 0 ? `${diag.line}行目 ${diag.column}列目: ` : "";
  div.textContent = `[${diag.label}] ${filePart}${loc}${diag.message}`;
  consoleOutput.appendChild(div);
  consoleOutput.scrollTop = consoleOutput.scrollHeight;
}

function handleResult(jsonStr) {
  const res = JSON.parse(jsonStr);
  if (res.output) {
    appendText(res.output);
  }

  if (res.status === "compile_error") {
    stdinForm.classList.add("hidden");
    for (const err of res.errors) {
      appendError(err);
    }
    execMeta.textContent = `コンパイルエラー (${res.errors.length}件)`;
    activeSession = null;
  } else if (res.status === "runtime_error") {
    stdinForm.classList.add("hidden");
    appendError(res.error);
    execMeta.textContent = "実行時エラーで停止";
    activeSession = null;
  } else if (res.status === "waiting_input") {
    // `Scanner` などには、プロンプトがない（`System.out.print` で先に表示されている）
    stdinPrompt.textContent = res.prompt ?? ">";
    stdinEcho = res.prompt ?? "";
    stdinForm.classList.remove("hidden");
    stdinInput.value = "";
    stdinInput.focus();
    execMeta.textContent = "入力待ち...";
  } else if (res.status === "finished") {
    stdinForm.classList.add("hidden");
    const elapsed = (performance.now() - startTime).toFixed(1);
    execMeta.textContent = `完了 (${res.steps.toLocaleString()} ステップ / ${elapsed} ms)`;
    activeSession = null;
  }
}

function runProgram() {
  if (activeSession) {
    activeSession.free();
    activeSession = null;
  }
  clearConsole();
  files[activeFileIndex].code = editor.value;
  const maxSteps = Number(maxStepsInput.value) || 1_000_000;
  startTime = performance.now();
  const seed = Math.floor(Math.random() * 0xffffffff) >>> 0;
  if (files.length === 1) {
    activeSession = new EspressoSession(files[0].code, maxSteps, seed);
  } else {
    const names = files.map((f) => f.name);
    const sources = files.map((f) => f.code);
    activeSession = EspressoSession.from_files(names, sources, maxSteps, seed);
  }
  handleResult(activeSession.run());
}

runBtn.addEventListener("click", runProgram);
clearBtn.addEventListener("click", clearConsole);

stdinForm.addEventListener("submit", (e) => {
  e.preventDefault();
  if (!activeSession) return;
  const line = stdinInput.value;
  appendText(stdinEcho + line + "\n", "console-line-input");
  stdinForm.classList.add("hidden");
  handleResult(activeSession.provide_input(line));
});

// 入力の終わり（`while (sc.hasNext())` などを終わらせる）。端末と同じ Ctrl+D でもよい
function endInput() {
  if (!activeSession) return;
  stdinForm.classList.add("hidden");
  handleResult(activeSession.provide_eof());
}
stdinEofBtn.addEventListener("click", endInput);
stdinInput.addEventListener("keydown", (e) => {
  if (e.ctrlKey && e.key === "d") {
    e.preventDefault();
    endInput();
  }
});

async function boot() {
  try {
    await init();
    wasmStatus.textContent = "Wasm 準備完了";
    wasmStatus.classList.add("ready");
    runBtn.disabled = false;
  } catch (err) {
    wasmStatus.textContent = "Wasm 読み込み失敗";
    wasmStatus.classList.add("error");
    appendError({
      label: "初期化エラー",
      line: 0,
      column: 0,
      message:
        "Wasm モジュール (./pkg/espresso_wasm.js) を読み込めませんでした。`wasm-pack build crates/espresso-wasm --target web --out-dir ../../web/pkg` を実行し、ローカル HTTP サーバ経由で開いてください。\n詳細: " +
        String(err),
    });
  }
}

boot();
