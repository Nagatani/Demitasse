# Espresso

プログラミング入門者向けの **Java 25 サブセットをブラウザ上で高速・軽量にコンパイル＆実行できる Wasm ベースの実行環境** です。

- **軽量・高速起動**: Rust 製カスタムコンパイラ＋スタックマシン VM（Wasm 約 850 KB）
- **教育向けの安全設計**: 命令数上限・再帰深さ上限による無限ループ/無限再帰の安全停止、分かりやすい日本語エラー表示
- **対話 I/O・複数ファイル対応**: `IO.readln()` の Yield/Resume 実行と、複数 `.java` ファイルの同時コンパイルに対応

## かんたんな使い方（Wasm）

```js
import init, { EspressoSession } from "./pkg/espresso_wasm.js";

// 1. Wasm モジュールを初期化（アプリ起動時に 1 回）
await init();

// 2. Java ソースコードをコンパイルしてセッションを作成
const source = `
void main() {
    var name = "Espresso";
    IO.println("Hello, " + name + "!");
}
`;
const session = new EspressoSession(source, 1_000_000, null);

try {
  // 3. 実行して結果 JSON を受け取る
  const result = JSON.parse(session.run());
  if (result.status === "finished") {
    console.log(result.output); // "Hello, Espresso!\n"
  } else if (result.status === "compile_error") {
    console.error(result.errors);
  }
} finally {
  // 4. Wasm メモリを解放
  session.free();
}
```

## ビルド・動作確認

```bash
# Wasm パッケージをビルド（web/pkg に出力）
wasm-pack build crates/espresso-wasm --target web --out-dir ../../web/pkg

# テスト実行
cargo test

# 付属プレイグラウンドをローカル起動
python3 -m http.server 8080 --directory web
```

## ドキュメント

- **[Wasm 組み込みガイド](docs/wasm-integration.md)** — 他アプリ（素の JS / Vite / React / Web Worker）への導入手順、対話 I/O・複数ファイル実行・メモリ管理
- **[Wasm API リファレンス](docs/wasm-api.md)** — `EspressoSession` の全メソッド、引数、レスポンス JSON・エラー診断スキーマ（TypeScript 型定義付き）
- **[サポート言語仕様・標準ライブラリ一覧](docs/language-support.md)** — 対応している Java 25 構文・標準 API とスコープ外機能
- **[アーキテクチャ・開発ガイド](docs/architecture.md)** — ワークスペース構成、コンパイル/VM パイプライン、CLI 実行方法
