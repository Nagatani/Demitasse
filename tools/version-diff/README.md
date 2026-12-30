# 版の比較ツール

約23,000本の Java プログラムを、**前の版と新しい版の Wasm** で動かし、結果が変わったものを一覧にします。JDK は使わないので、15秒ほどで終わります。

[jdk_differential.rs](../../crates/demitasse-vm/tests/jdk_differential.rs) は、直した点の後退を防ぐテストです。こちらは、直したつもりのない所まで変わっていないかを、**リリースの前に**確かめる道具です。

## 使い方

Node.js 20 以降・`wasm-pack`・`gh` を使います（npm パッケージは使いません）。

```bash
# 前の版（Releases の web 用パッケージ）を取り出す
gh release download v0.4.27 -R Nagatani/Demitasse -p 'demitasse-wasm-web-*.tar.gz' -D /tmp/demitasse-old
tar xzf /tmp/demitasse-old/demitasse-wasm-web-*.tar.gz -C /tmp/demitasse-old

# 今のソースをビルドして比べる
wasm-pack build crates/demitasse-wasm --target web --out-dir ../../web/pkg
node tools/version-diff/compare.mjs --out /tmp/demitasse-changed /tmp/demitasse-old/package web/pkg

# 結果が変わったプログラムだけを、JDK 25 と比べる
node tools/jdk-diff/compare.mjs /tmp/demitasse-changed
```

- 変わったものがあっても、間違いとは限りません。`--out` のフォルダーに書き出したプログラムを JDK 25 と比べて、合っていなかったものが合うようになったのか、その逆かを確かめます。
- 比べるのは、コンパイル可否・エラーの行とメッセージ・標準出力・例外の名前と行・終了コードです。`Dog@1b2c3d` のようなハッシュ値は比べません。
- どのプログラムも、いまの Demitasse と JDK 25 が一致しているとは限りません。一致しないものを直すかどうかは、[対応範囲の決め方](../../docs/support-policy.md)に従います。

## プログラムの追加

`suites/` のファイルは、`[名前, ソース, 標準入力（省略可）]` の配列を `export default` します。ファイルを置くだけで対象になります。

| フォルダー | 比べる単位 |
| --- | --- |
| `suites/programs/` | プログラム全体を1件として比べます |
| `suites/lines/` | 1行を1件として比べます。エラーになった行は消して動かし直すので、エラーになる行を混ぜて、たくさんの式をまとめて調べられます |
