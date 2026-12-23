# JDK 25 と Wasm の比較ツール

同じ Java ソースを **JDK 25（`javac` / `java`）** と **Demitasse の Wasm** の両方にかけ、違いを一覧にします。
[jdk_differential.rs](../../crates/demitasse-vm/tests/jdk_differential.rs) が「一致すると分かっているもの」の後退を防ぐテストなのに対し、こちらは **まだ知らない違いを探す** ための道具です。

## 使い方

JDK 25・Node.js 20 以降・`wasm-pack` が必要です（npm パッケージは使いません）。

```bash
wasm-pack build crates/demitasse-wasm --target web --out-dir ../../web/pkg
node tools/jdk-diff/compare.mjs path/to/cases/            # ディレクトリ内の .java をすべて比較
node tools/jdk-diff/compare.mjs a.java b.java             # ファイルを指定
node tools/jdk-diff/compare.mjs --json path/to/cases/     # 全件の結果を JSON で出力
```

- 1 ファイルが 1 ケースです。どのファイルも `Main.java` として扱うので、compact source file か `class Main` で書きます。
- `foo.java` の隣に `foo.in` を置くと、標準入力として渡します。
- 比べるのは、コンパイル可否・標準出力・未捕捉例外の単純クラス名・終了コードです。エラーメッセージの文言と標準エラー出力は、表示だけして比較しません。
- コンパイルエラーは「両方ともエラーになったか」だけを見ます。エラーの理由や行が妥当かどうかは、`--json` の `detail` で確認してください。
- 終了コードは、すべて一致なら `0`、違いがあれば `1`、使い方や環境の問題なら `2` です。

## 見つけた違いの扱い

Demitasse は入門〜中級の教育向けサブセットで、**JDK との完全な一致は目標にしていません**。直すかどうかは、[スコープ外の一覧](../../docs/language-support.md#3-非対応スコープ外)と「授業で学生が実際に書くコードか」を基準に判断します。
直したものは、`jdk_differential.rs` の `POSITIVE_CASES` / `NEGATIVE_CASES` に追加してください。
