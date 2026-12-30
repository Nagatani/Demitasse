# アーキテクチャ・開発ガイド

Demitasse の内部構造とローカル開発・テスト手順をまとめています。

---

## ワークスペース構成

```text
Demitasse/
├── crates/
│   ├── demitasse-core/   # Lexer / Parser / Semantic Analyzer / Bytecode Compiler（外部依存ゼロ）
│   ├── demitasse-vm/     # スタックマシン VM・標準ライブラリ実装（外部依存ゼロ）
│   ├── demitasse-wasm/   # wasm-bindgen によるブラウザ向け公開ラッパー
│   └── demitasse-cli/    # ローカル実行・検証用 CLI
├── web/                 # 公開サイト（プレイグラウンドと対応状況。HTML / CSS / ES Modules JS）
├── tools/
│   ├── jdk-diff/        # JDK 25 と Wasm の比較ツール（Node.js）
│   ├── version-diff/    # 前の版と新しい版の Wasm の結果を比べるツール（Node.js）
│   ├── site-check/      # サイトのサンプルと対応状況を JDK 25 と比べるスクリプト（Node.js）
│   └── textbook-check/  # 入門書のコードを JDK 25 と比べるスクリプト（Python）
└── docs/                # ドキュメント
```

`demitasse-core` と `demitasse-vm` は **外部クレート依存ゼロ（pure Rust）** で設計されており、Wasm バイナリサイズとビルド時間を最小限に抑えています。

---

## 実行パイプライン

```mermaid
flowchart LR
  Src["Java ソースコード"] --> Lex["Lexer / Parser"]
  Lex --> Sema["Semantic Analyzer<br/>(型推論・日本語診断)"]
  Sema --> Comp["Bytecode Compiler"]
  Comp --> VM["Stack Machine VM<br/>(ステップ上限・Yield/Resume)"]
  VM --> Host["Wasm / CLI ホスト"]
```

1. **Lexer / Parser (`demitasse-core`)**: Java 25 サブセットを AST に変換します。`enum` / `record` / 匿名クラス / 組み込みコレクション継承などはパーサー段階でクリーンに脱糖します。
2. **Semantic Analyzer (`demitasse-core`)**: 名前解決・`var` 型推論・オーバーロード解決・`final` / `@Override` / `return` 到達解析を行い、分かりやすい日本語エラー（`Diagnostic`）を生成します。
3. **Bytecode Compiler (`demitasse-core`)**: 型付き AST をコンパクトなスタックマシン命令列（`BytecodeProgram`）へコンパイルします。標準ライブラリ呼び出しは `OpCode::CallBuiltin` または文字列キーの `OpCode::CallNative` として発行されます。
4. **Stack Machine VM (`demitasse-vm`)**:
   - **安全装置**: `max_steps`（デフォルト 1,000,000 命令）と `max_call_depth`（再帰深さ上限）を常に監視し、無限ループや無限再帰を安全に停止します。
   - **Yield / Resume I/O**: `IO.readln()` や `Scanner` などで入力が足りなくなると、 VM 状態を保持したまま `VmOutcome::WaitingForInput` を返し、ホストから入力が渡されるとそのまま継続実行します。

---

## ローカル開発コマンド

### 全テストの実行

```bash
cargo test
```

### CLI で Java ファイルを実行（単一 / 複数ファイル）

```bash
cargo run -p demitasse-cli -- path/to/Main.java
cargo run -p demitasse-cli -- path/to/Main.java path/to/Helper.java
cargo run -p demitasse-cli -- --locale en-US path/to/Main.java
```

### Wasm パッケージのビルドとプレイグラウンド起動

```bash
wasm-pack build crates/demitasse-wasm --target web --out-dir ../../web/pkg
python3 -m http.server 8080 --directory web
```

ブラウザで `http://localhost:8080` を開くと付属プレイグラウンドで動作確認できます。

### JDK 25 と Wasm の比較

手元の Java ファイルを JDK 25 と Wasm の両方にかけて違いを探せます。詳しくは [tools/jdk-diff/README.md](../tools/jdk-diff/README.md) を参照してください。

```bash
node tools/jdk-diff/compare.mjs path/to/cases/
```

### 前の版との比較

直したつもりのない所まで結果が変わっていないかを、リリースの前に確かめられます。詳しくは [tools/version-diff/README.md](../tools/version-diff/README.md) を参照してください。

```bash
node tools/version-diff/compare.mjs --out path/to/changed/ path/to/old-package/ web/pkg
```

### サイトのサンプルと対応状況

[公開サイト](https://nagatani.github.io/Demitasse/)は `web/` をそのまま配信しています。`main` にマージすると更新されます。

- サンプルは `web/data/samples.js`、「対応状況」の項目は `web/data/features.js` に書きます
- 書き換えたら、JDK 25 の結果（`web/data/expected.js`）を作り直します。CI では、記録した結果と `status` が実際と合っているかを確かめます
- 機能に対応したときは、`features.js` の `status` も `ng` / `diff` から `ok` に変えます

```bash
wasm-pack build crates/demitasse-wasm --target web --out-dir ../../web/pkg
node tools/site-check/check.mjs --update
```

### 入門書のコードでの確認

対応範囲の基準にしている入門書のコードを、JDK 25 と比べます。詳しくは[対応範囲の決め方](support-policy.md)を参照してください。

```bash
python3 tools/textbook-check/check.py path/to/techbook-java-primer
```

---

## リリース手順

1. [サポート言語仕様](language-support.md)などの文書と、サイトのサンプル・対応状況を、今の動作に合わせる
2. `Cargo.toml` と `crates/demitasse-wasm/Cargo.toml` の `version` と、[Wasm 組み込みガイド](wasm-integration.md)のインストール例、[サポート言語仕様](language-support.md)と[対応範囲の決め方](support-policy.md)に書いてあるバージョンを上げ、`cargo check` で `Cargo.lock` を更新する
3. 依存クレートを変えたときは、`THIRD-PARTY-LICENSES.txt` を更新する
4. `RUSTFLAGS="-D warnings" DEMITASSE_REQUIRE_JDK=1 cargo test` と、入門書のコードでの確認を通す。前の版との比較で結果が変わったプログラムは、JDK 25 と比べる
5. `main` にマージし、CI の通過を確認する
6. `vX.Y.Z` のタグを付けて push する

タグを push すると、[release.yml](../.github/workflows/release.yml) がテストとビルドを行い、GitHub Releases にパッケージを公開します。
