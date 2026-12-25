// JDK 25 で実行した結果。tools/site-check/check.mjs --update で作る（手で書き換えない）
export const EXPECTED = {
  "compact": {
    "status": "finished",
    "output": "Hello\n",
    "error": ""
  },
  "int-math": {
    "status": "finished",
    "output": "3 -1\n-2147483648\n0.30000000000000004\n",
    "error": ""
  },
  "char-math": {
    "status": "finished",
    "output": "C\n68\nD\n",
    "error": ""
  },
  "switch-expr": {
    "status": "finished",
    "output": "28\n",
    "error": ""
  },
  "label": {
    "status": "finished",
    "output": "0,0\n1,0\n2,0\n",
    "error": ""
  },
  "text-block-f": {
    "status": "finished",
    "output": "1行目\n  2行目\n",
    "error": ""
  },
  "varargs": {
    "status": "finished",
    "output": "0 6\n",
    "error": ""
  },
  "printf": {
    "status": "finished",
    "output": "   42|ab   |003.1|1,234,567\n",
    "error": ""
  },
  "buffered-output": {
    "status": "finished",
    "output": "まとめて表示\n0A\n",
    "error": ""
  },
  "inherit": {
    "status": "finished",
    "output": "AB\n",
    "error": ""
  },
  "iface": {
    "status": "finished",
    "output": "Hi, Hana\n",
    "error": ""
  },
  "inner": {
    "status": "finished",
    "output": "20\n匿名\n",
    "error": ""
  },
  "generic": {
    "status": "finished",
    "output": "4\n",
    "error": ""
  },
  "enum-f": {
    "status": "finished",
    "output": "S 0 100\nM 1 150\nL 2 200\n-1\n",
    "error": ""
  },
  "record-f": {
    "status": "finished",
    "output": "Point[x=1, y=2] true\n",
    "error": ""
  },
  "sealed-f": {
    "status": "finished",
    "output": "タマ\n",
    "error": ""
  },
  "instanceof-f": {
    "status": "finished",
    "output": "TEXT\n",
    "error": ""
  },
  "enum-functional": {
    "status": "finished",
    "output": "ADD 7\nMUL 12\n120\n",
    "error": ""
  },
  "class-token": {
    "status": "finished",
    "output": "a 1\nbc 2\n",
    "error": ""
  },
  "list-f": {
    "status": "finished",
    "output": "[2, 3, 5] 1\n",
    "error": ""
  },
  "hashmap": {
    "status": "finished",
    "output": "{banana=6, date=4, apple=5, cherry=6}\n",
    "error": ""
  },
  "treemap": {
    "status": "finished",
    "output": "a {a=1, b=2}\n3\n",
    "error": ""
  },
  "immutable": {
    "status": "finished",
    "output": "変更できません: java.lang.UnsupportedOperationException\n",
    "error": ""
  },
  "cme": {
    "status": "runtime_error",
    "output": "",
    "exception": "ConcurrentModificationException",
    "error": "Exception in thread \"main\" java.util.ConcurrentModificationException\n"
  },
  "lambda-f": {
    "status": "finished",
    "output": "8 []\n",
    "error": ""
  },
  "stream-f": {
    "status": "finished",
    "output": "[java, rust, wasm]\n{2=1, 4=3}\n1+2+3+4+5\n",
    "error": ""
  },
  "optional-f": {
    "status": "finished",
    "output": "Optional[bb] BB\n",
    "error": ""
  },
  "list-remove": {
    "status": "finished",
    "output": "[1, 3]\n[3]\n",
    "error": ""
  },
  "object-arg": {
    "status": "finished",
    "output": "false\nnull\nfalse\n",
    "error": ""
  },
  "string-f": {
    "status": "finished",
    "output": "hell0, w0rldfalse\n4 -1 418\n",
    "error": ""
  },
  "stringbuffer": {
    "status": "finished",
    "output": "!olleH[ 7\n",
    "error": ""
  },
  "math-f": {
    "status": "finished",
    "output": "1.4142135623730951 3 2\n2 3.5 1024.0\n",
    "error": ""
  },
  "random-f": {
    "status": "finished",
    "output": "30 63 48 84 70 \n",
    "error": ""
  },
  "bigdecimal": {
    "status": "finished",
    "output": "0.3\n3.3333\n1267650600228229401496703205376\n",
    "error": ""
  },
  "date-f": {
    "status": "finished",
    "output": "2026-02-28 SATURDAY\n2026年1月31日(土)\n328日\n",
    "error": ""
  },
  "display-name": {
    "status": "finished",
    "output": "土\nSaturday\nja_JP ja\n",
    "error": ""
  },
  "localized-date": {
    "status": "finished",
    "output": "2025年12月23日火曜日\nTuesday, December 23, 2025\n2025/12/23 火曜日\n日本語\n",
    "error": ""
  },
  "zoned": {
    "status": "finished",
    "output": "2026-07-01T09:00+09:00[Asia/Tokyo]\n2026-06-30T20:00-04:00[America/New_York]\n2026-07-01 09:00 JST Asia/Tokyo +09:00\n",
    "error": ""
  },
  "locale-number": {
    "status": "finished",
    "output": "1.234.567,89\n1,234,567.89\n25 %\n",
    "error": ""
  },
  "regex": {
    "status": "finished",
    "output": "a / x\nbob / home\n",
    "error": ""
  },
  "scanner-f": {
    "status": "finished",
    "output": "3 + 4 = 7\n",
    "error": ""
  },
  "bitset": {
    "status": "finished",
    "output": "{5, 7} 2\n",
    "error": ""
  },
  "logger": {
    "status": "finished",
    "output": "INFO 開始\n",
    "error": ""
  },
  "duration-period": {
    "status": "finished",
    "output": "PT1H35M30S 1時間35分\ntrue\nP1Y1M15D 13\n",
    "error": ""
  },
  "try-f": {
    "status": "finished",
    "output": "For input string: \"abc\"\nfinally\n",
    "error": ""
  },
  "uncaught-zero": {
    "status": "runtime_error",
    "output": "",
    "exception": "ArithmeticException",
    "error": "Exception in thread \"main\" java.lang.ArithmeticException: / by zero\n"
  },
  "uncaught-index": {
    "status": "runtime_error",
    "output": "",
    "exception": "ArrayIndexOutOfBoundsException",
    "error": "Exception in thread \"main\" java.lang.ArrayIndexOutOfBoundsException: Index 3 out of bounds for length 3\n"
  },
  "uncaught-null": {
    "status": "runtime_error",
    "output": "",
    "exception": "NullPointerException",
    "error": "Exception in thread \"main\" java.lang.NullPointerException: Cannot invoke \"String.length()\" because \"<local1>\" is null\n"
  },
  "uncaught-custom": {
    "status": "runtime_error",
    "output": "",
    "exception": "AgeException",
    "error": "Exception in thread \"main\" Main$AgeException: 年齢が正しくありません: -1\n"
  },
  "deep-foreach": {
    "status": "finished",
    "output": "2000\n",
    "error": ""
  },
  "deep-record": {
    "status": "finished",
    "output": "true\nfalse\n",
    "error": ""
  },
  "stack-overflow": {
    "status": "finished",
    "output": "StackOverflowError\n",
    "error": ""
  },
  "print-stack": {
    "status": "finished",
    "output": "",
    "error": "java.lang.IllegalStateException: 失敗\n"
  },
  "exc-format": {
    "status": "runtime_error",
    "output": "",
    "exception": "IllegalFormatPrecisionException",
    "error": "Exception in thread \"main\" java.util.IllegalFormatPrecisionException: 2\n"
  },
  "ce-type": {
    "status": "compile_error",
    "output": "",
    "error": "Main.java:2: エラー: 不適合な型: Stringをintに変換できません:\n    int n = \"abc\";\n            ^\nエラー1個"
  },
  "ce-semicolon": {
    "status": "compile_error",
    "output": "",
    "error": "Main.java:2: エラー: ';'がありません\n    int n = 1\n             ^\nエラー1個"
  },
  "ce-undefined": {
    "status": "compile_error",
    "output": "",
    "error": "Main.java:2: エラー: シンボルを見つけられません\n    IO.println(total);\n               ^\n  シンボル:   変数 total\n  場所: クラス Main\nエラー1個"
  },
  "ce-init": {
    "status": "compile_error",
    "output": "",
    "error": "Main.java:4: エラー: 変数nは初期化されていない可能性があります\n    IO.println(n);\n               ^\nエラー1個"
  },
  "ce-final": {
    "status": "compile_error",
    "output": "",
    "error": "Main.java:3: エラー: final変数MAXに値を割り当てることはできません\n    MAX = 20;\n    ^\nエラー1個"
  },
  "ce-return": {
    "status": "compile_error",
    "output": "",
    "error": "Main.java:4: エラー: return文が指定されていません\n}\n^\nエラー1個"
  },
  "ce-unreachable": {
    "status": "compile_error",
    "output": "",
    "error": "Main.java:4: エラー: この文に制御が移ることはありません\n    IO.println(\"ここには来ない\");\n    ^\nエラー1個"
  },
  "ce-checked": {
    "status": "compile_error",
    "output": "",
    "error": "Main.java:7: エラー: 例外Exceptionは報告されません。スローするには、捕捉または宣言する必要があります\n        throw new Exception(\"失敗\");\n        ^\nエラー1個"
  },
  "ce-private": {
    "status": "compile_error",
    "output": "",
    "error": "Main.java:3: エラー: balanceはAccountでprivateアクセスされます\n        System.out.println(new Account().balance);\n                                        ^\nエラー1個"
  },
  "ce-abstract": {
    "status": "compile_error",
    "output": "",
    "error": "Main.java:3: エラー: Main.Squareはabstractでなく、Shape内のabstractメソッドarea()をオーバーライドしません\nclass Square implements Shape {}\n^\nエラー1個"
  },
  "ce-switch": {
    "status": "compile_error",
    "output": "",
    "error": "Main.java:5: エラー: switch式がすべての可能な入力値をカバーしていません\n    int n = switch (c) {\n            ^\nエラー1個"
  },
  "ce-long-int": {
    "status": "compile_error",
    "output": "",
    "error": "Main.java:5: エラー: 不適合な型: 精度が失われる可能性があるlongからintへの変換\n    int days = ChronoUnit.DAYS.between(LocalDate.of(2025, 1, 1), LocalDate.of(2025, 2, 1));\n                                      ^\nエラー1個"
  },
  "ce-bound": {
    "status": "compile_error",
    "output": "",
    "error": "Main.java:6: エラー: クラス Mainのメソッド halfは指定された型に適用できません。\n    IO.println(half(\"文字列\"));\n               ^\n  期待値: T\n  検出値:    String\n  理由: 推論変数Tには、不適合な境界があります\n    上限: Number\n    下限: String\n  Tが型変数の場合:\n    メソッド <T>half(T)で宣言されているT extends Number\nエラー1個"
  },
  "ce-infer": {
    "status": "compile_error",
    "output": "",
    "error": "Main.java:2: エラー: 不適合な型: 推論変数Tには、不適合な境界があります\n    Optional<String> o = Optional.of(1);\n                                    ^\n    等価制約: String\n    下限: Integer\n  Tが型変数の場合:\n    メソッド <T>of(T)で宣言されているT extends Object\nエラー1個"
  },
  "ce-forward": {
    "status": "compile_error",
    "output": "",
    "error": "Main.java:2: エラー: 前方参照が不正です\n    static int a = b + 1;\n                   ^\nエラー1個"
  },
  "diff-limit": {
    "status": "finished",
    "output": "4499998500000\n",
    "error": ""
  },
  "diff-arraystore": {
    "status": "runtime_error",
    "output": "",
    "exception": "ArrayStoreException",
    "error": "Exception in thread \"main\" java.lang.ArrayStoreException: java.lang.Integer\n"
  },
  "diff-sbclass": {
    "status": "finished",
    "output": "StringBuffer\n",
    "error": ""
  },
  "diff-infer": {
    "status": "compile_error",
    "output": "",
    "error": "Main.java:8: エラー: クラス Mainのメソッド replaceは指定された型に適用できません。\n    int old = replace(s, numbers);\n              ^\n  期待値: T,List<T>\n  検出値:    String,List<Integer>\n  理由: 推論変数Tには、不適合な境界があります\n    等価制約: Integer\n    下限: String\n  Tが型変数の場合:\n    メソッド <T>replace(T,List<T>)で宣言されているT extends Object\nエラー1個"
  },
  "ng-thread": {
    "status": "finished",
    "output": "別のスレッド\n",
    "error": ""
  },
  "ng-executor": {
    "status": "finished",
    "output": "実行\n",
    "error": ""
  },
  "ng-files": {
    "status": "finished",
    "output": "メモ\n",
    "error": ""
  },
  "ng-url": {
    "status": "finished",
    "output": "example.com\n",
    "error": ""
  },
  "ng-swing": {
    "status": "finished",
    "output": "1\n",
    "error": ""
  },
  "ng-reflection": {
    "status": "finished",
    "output": "String\n",
    "error": ""
  },
  "ng-date": {
    "status": "finished",
    "output": "0\n",
    "error": ""
  },
  "ng-enumeration": {
    "status": "finished",
    "output": "1\n2\n",
    "error": ""
  },
  "ng-gather": {
    "status": "finished",
    "output": "[1, 2]\n[3, 4]\n",
    "error": ""
  },
  "ng-stacktrace": {
    "status": "finished",
    "output": "true\n",
    "error": ""
  },
  "ng-sb-object": {
    "status": "finished",
    "output": "ab\n",
    "error": ""
  },
  "ng-abstractlist": {
    "status": "finished",
    "output": "[0, 1, 4, 9]\n",
    "error": ""
  }
};
