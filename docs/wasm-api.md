# Wasm API リファレンス

`crates/demitasse-wasm` が JavaScript / TypeScript に公開する API 仕様と、返却 JSON のスキーマ一覧です。

---

## エクスポート一覧

```ts
import init, { initSync, DemitasseSession } from "./pkg/demitasse_wasm.js";
```

### 初期化関数

#### `init(module_or_path?) : Promise<InitOutput>`

Wasm バイナリを非同期に読み込み・初期化します。`DemitasseSession` を使う前に最低 1 回呼び出してください。

- 引数を省略すると、`demitasse_wasm.js` と同じディレクトリの `demitasse_wasm_bg.wasm` を `fetch` します。
- 任意の URL / `Response` / `ArrayBuffer` / `WebAssembly.Module` を `{ module_or_path: ... }` で渡せます。

#### `initSync(module) : InitOutput`

すでに読み込み済みの `BufferSource` または `WebAssembly.Module` を使って同期初期化します（Node.js や事前プリロード環境向け）。

---

## `DemitasseSession` クラス

1 回のコンパイル＆実行ライフサイクルを表すセッションオブジェクトです。v0.3.7 以前の名前の `EspressoSession` も、当面は同じように使えます（非推奨）。

### `new DemitasseSession(source, max_steps, rng_seed?)`

単一の JavaScript 文字列（Java ソースコード）をコンパイルしてセッションを生成します。

| 引数 | 型 | 説明 |
| --- | --- | --- |
| `source` | `string` | Java ソースコード |
| `max_steps` | `number` (`u32`) | 最大実行命令数。`0` を指定するとデフォルト `1_000_000` が適用される |
| `rng_seed` | `number \| null \| undefined` | 乱数シード（`Math.random()` / `Random` 向け）。省略または `null` では、毎回同じ既定のシードを使う |

### `DemitasseSession.from_files(names, sources, max_steps, rng_seed?)`

複数の Java ファイルをまとめてコンパイルしてセッションを生成します。

| 引数 | 型 | 説明 |
| --- | --- | --- |
| `names` | `string[]` | ファイル名配列（例: `["Main.java", "User.java"]`） |
| `sources` | `string[]` | `names` に対応するソースコード配列（同じ長さ） |
| `max_steps` | `number` (`u32`) | 最大実行命令数（`0` で `1_000_000`） |
| `rng_seed` | `number \| null \| undefined` | 乱数シード |

> **注意**: コンストラクタ / `from_files` 自体は例外を投げません。コンパイルエラーが発生した場合もセッションオブジェクトを返し、最初の `run()` 呼び出し時に `status: "compile_error"` を返します。

### `session.set_limits(max_steps, max_call_depth, max_array_length, max_output_bytes?) : void`

VM の各種上限をホスト側から変更します（`0` または省略した項目は現在の設定を維持します）。`max_steps` は `BigInt` で渡します（例: `session.set_limits(2_000_000n, 0, 0)`）。`number` を渡すと、JavaScript の `TypeError` になります。デフォルトは `max_steps = 1_000_000`、`max_call_depth = 8_192`、`max_array_length = 10_000_000`、`max_output_bytes = 16_777_216`（16 MiB）です。

出力サイズ（`stdout` + `stderr` の UTF-8 合計バイト数）が `max_output_bytes` を超えると、上限（UTF-8 文字境界）までの出力を保持した状態で実行を停止し、`status: "runtime_error"`（`error.exception: "OutputLimitExceeded"`）を返します。

### `session.set_max_output_bytes(max_output_bytes) : void`

出力サイズの上限（UTF-8 バイト数）のみを変更します。

### `session.set_locale(locale) : boolean`

`Locale.getDefault()` や、ロケールを指定しない日付の書式などで使う、既定のロケールを変更します。`"ja-JP"`・`"en-US"`（`navigator.language` の形）と `"ja_JP"` の形で渡せます。指定しなければ `"ja-JP"` です。`run()` の前に呼んでください。ロケールとして読めない文字列を渡すと、変更せずに `false` を返します。

ブラウザの設定に合わせるなら `session.set_locale(navigator.language)` とします。利用者によって結果が変わると困る採点などでは、固定の値を渡してください。

### `session.run() : string`

VM を「正常終了」「入力待ち」「エラー」のいずれかに到達するまで実行し、結果を JSON 文字列で返します。

- `output` には、**前回の呼び出し以降に新しく出力された文字列**（差分）が入ります。
- 入力待ちになるのは、`IO.readln()`、`System.in` を読む `Scanner` と `BufferedReader`、`System.in.read()` です。`IO.readln()` 以外では、`prompt` は `null` です。
- Stream や `forEach` に渡したラムダ式の中では、入力を待てません（実行時エラーになります）。

### `session.provide_input(line) : string`

`status: "waiting_input"` で一時停止中の VM に 1 行分の入力文字列を渡し、実行を再開します（末尾の `\r\n` / `\n` は自動除去されます）。戻り値は `run()` と同じ JSON 文字列です。

### `session.provide_eof() : string`

`status: "waiting_input"` に対して EOF（入力終了）を伝えて実行を再開します。`IO.readln()` と `BufferedReader` の `readLine()` は `null` を、`Scanner` の `hasNext()` は `false` を返します。

### `session.run_with_stdin(stdin) : string`

標準入力全体（複数行・CRLF 可）を一括で渡して実行します。`IO.readln()`、`new Scanner(System.in)`、`new BufferedReader(new InputStreamReader(System.in))` すべてがこの入力を読み取り、終端で EOF（`null` / `hasNext* == false`）を返します。自動採点やバッチ実行に便利です。

JDK と同じく、入力は 8192 バイトずつ先読みされます。`Scanner` や `BufferedReader` を2つ以上作ると、1つ目が残りの入力を読み込んでしまい、2つ目からは読めません（v0.4.7 までは、2つ目が先頭から読み直していました）。

### `session.free() : void` / `session[Symbol.dispose]() : void`

Wasm 側のセッションメモリを解放します。解放後のインスタンスは再利用できません。

---

## レスポンス JSON スキーマ

`run()`・`provide_input()`・`provide_eof()`・`run_with_stdin()` が返す JSON 文字列を `JSON.parse()` した結果は以下の 4 種類のいずれかです。

### 1. 正常終了 (`finished`)

```json
{
  "status": "finished",
  "output": "Hello, Demitasse!\n",
  "stderr": "",
  "steps": 42,
  "exit_code": 0
}
```

- `System.exit(n)` で終了した場合は `exit_code` に `n` が入ります（通常終了は `0`）。

### 2. 入力待ち (`waiting_input`)

`IO.readln()` や、`System.in` を読む `Scanner` などで一時停止した状態です。

```json
{
  "status": "waiting_input",
  "output": "途中までの出力\n",
  "stderr": "",
  "prompt": "お名前を入力してください: "
}
```

- `prompt` に文字列が入るのは `IO.readln(prompt)` だけです。それ以外では `null` になります。

### 3. コンパイルエラー (`compile_error`)

字句・構文・型エラーが 1 件以上ある場合に返ります。`file` には、複数ファイルのときだけファイル名が入ります（例: `"Student.java"`）。

```json
{
  "status": "compile_error",
  "errors": [
    {
      "kind": "type",
      "label": "型エラー",
      "file": null,
      "line": 5,
      "column": 12,
      "message": "型が一致しません。変数 'x' には int 型が必要ですが、String 型が渡されました",
      "exception": null
    }
  ]
}
```

### 4. 実行時エラー (`runtime_error`)

未捕捉の例外、ゼロ除算、配列範囲外、無限ループ（ステップ上限超過）、無限再帰（呼び出し深さ上限超過）などで停止した場合に返ります。

```json
{
  "status": "runtime_error",
  "output": "エラー直前までの標準出力\n",
  "stderr": "",
  "error": {
    "kind": "runtime",
    "label": "実行時エラー",
    "file": null,
    "line": 8,
    "column": 1,
    "message": "実行ステップ数が上限（1000000）を超えました。無限ループになっていませんか？",
    "exception": "StepLimitExceeded"
  }
}
```

---

## `Diagnostic` オブジェクト仕様

| フィールド | 型 | 説明 |
| --- | --- | --- |
| `kind` | `"lex" \| "parse" \| "type" \| "runtime"` | 機械判定用のエラー種別 |
| `label` | `string` | 日本語ラベル（`"字句エラー"`, `"構文エラー"`, `"型エラー"`, `"実行時エラー"`） |
| `file` | `string \| null` | 複数ファイル実行時に、エラーが起きたファイル名。単一ファイルのときと、どのファイルのエラーとも言えないとき（`main` がないなど）は `null` |
| `line` | `number` | 1 始まりの行番号（不明時は `0`） |
| `column` | `number` | 1 始まりの列番号 |
| `message` | `string` | 日本語のエラーメッセージ |
| `exception` | `string \| null` | 実行時例外クラス名または安全上限の識別子（下記一覧参照。該当なしの場合は `null`） |

### ホスト判定用の `error.exception` 一覧

ホストアプリが停止理由をメッセージ文字列に頼らず機械判定するために、`status: "runtime_error"` 時の `error.exception` には以下の固定識別子が入ります。

#### 1. 安全上限による停止（4種類）

| `error.exception` | 種別 | 発生条件 |
| --- | --- | --- |
| `"StepLimitExceeded"` | Demitasse 独自識別子 | 実行命令数が `max_steps` を超過（無限ループ / TLE 相当） |
| `"OutputLimitExceeded"` | Demitasse 独自識別子 | `stdout` + `stderr` の合計出力バイト数が `max_output_bytes` を超過 |
| `"StackOverflowError"` | Java 標準例外クラス名 | コールスタック深さが `max_call_depth` を超過、またはオペランドスタック上限超過 |
| `"OutOfMemoryError"` | Java 標準例外クラス名 | 配列確保サイズ（総要素数）が `max_array_length` を超過 |

#### 2. 主な Java 標準実行時例外

未捕捉の Java 例外（組み込み例外・`throw` で投げられたユーザー定義例外を含む）では、例外の単純クラス名がそのまま入ります。

- `"NullPointerException"`（`null` 参照へのメソッド呼び出し・フィールド／配列アクセス等）
- `"ArithmeticException"`（整数ゼロ除算・剰余等）
- `"ArrayIndexOutOfBoundsException"` / `"StringIndexOutOfBoundsException"` / `"IndexOutOfBoundsException"`
- `"NegativeArraySizeException"`
- `"NumberFormatException"`
- `"ClassCastException"`
- `"NoSuchElementException"` / `"InputMismatchException"`
- `"IllegalArgumentException"` / `"IllegalStateException"` / `"UnsupportedOperationException"`
- その他 `throw new CustomException(...)` の場合は `"CustomException"`

> **区別について**: `"StepLimitExceeded"` と `"OutputLimitExceeded"` は Java 標準ライブラリには存在しない Demitasse 独自の安全上限識別子です。それ以外は Java の例外／エラークラス名（単純名）です。

---

## TypeScript 型定義テンプレート（コピー用）

呼び出し側アプリにそのままコピーして利用できる型定義です。

```ts
export type DiagnosticKind = "lex" | "parse" | "type" | "runtime";

export interface DemitasseDiagnostic {
  kind: DiagnosticKind;
  label: string;
  file: string | null;
  line: number;
  column: number;
  message: string;
  exception: string | null;
}

export type DemitasseResult =
  | { status: "finished"; output: string; stderr: string; steps: number; exit_code: number }
  | { status: "waiting_input"; output: string; stderr: string; prompt: string | null }
  | { status: "compile_error"; errors: DemitasseDiagnostic[] }
  | { status: "runtime_error"; output: string; stderr: string; error: DemitasseDiagnostic };
```
