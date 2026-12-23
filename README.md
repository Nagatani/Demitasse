# Demitasse

プログラミング入門者向けの **Java 25 サブセットをブラウザ上で高速・軽量にコンパイル＆実行できる Wasm ベースの実行環境** です。

- **軽量・高速起動**: Rust 製カスタムコンパイラ＋スタックマシン VM（Wasm 約 2.0 MB、gzip 圧縮時 約 760 KB）
- **教育向けの安全設計**: 命令数上限・再帰深さ上限による無限ループ/無限再帰の安全停止、分かりやすい日本語エラー表示
- **対話 I/O・複数ファイル対応**: `IO.readln()` の Yield/Resume 実行と、複数 `.java` ファイルの同時コンパイルに対応
- **JDK 25 との比較で確認**: [Java 入門書](https://github.com/Nagatani/techbook-java-primer)の第1〜13章のコードが、スレッド・ファイル・乱数を使うものを除いて JDK 25 と同じ結果になることを確認しています

ビルド済みのパッケージは [GitHub Releases](https://github.com/Nagatani/Demitasse/releases) から、動作は[プレイグラウンド](https://nagatani.github.io/Demitasse/)で試せます。JDK 25 との結果の比較は[対応状況](https://nagatani.github.io/Demitasse/features.html)で見られます。

## かんたんな使い方（Wasm）

```js
import init, { DemitasseSession } from "./pkg/demitasse_wasm.js";

// 1. Wasm モジュールを初期化（アプリ起動時に 1 回）
await init();

// 2. Java ソースコードをコンパイルしてセッションを作成
const source = `
void main() {
    var name = "Demitasse";
    IO.println("Hello, " + name + "!");
}
`;
const session = new DemitasseSession(source, 1_000_000, null);

try {
  // 3. 実行して結果 JSON を受け取る
  const result = JSON.parse(session.run());
  if (result.status === "finished") {
    console.log(result.output); // "Hello, Demitasse!\n"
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
wasm-pack build crates/demitasse-wasm --target web --out-dir ../../web/pkg

# テスト実行
cargo test

# 付属プレイグラウンドをローカル起動
python3 -m http.server 8080 --directory web
```

## ドキュメント

- **[Wasm 組み込みガイド](docs/wasm-integration.md)** — 他アプリ（素の JS / Vite / React / Web Worker）への導入手順、対話 I/O・複数ファイル実行・メモリ管理
- **[Wasm API リファレンス](docs/wasm-api.md)** — `DemitasseSession` の全メソッド、引数、レスポンス JSON・エラー診断スキーマ（TypeScript 型定義付き）
- **[サポート言語仕様・標準ライブラリ一覧](docs/language-support.md)** — 対応している Java 25 構文・標準 API、対応しないもの、JDK との違い
- **[対応範囲の決め方](docs/support-policy.md)** — どこまで対応するかの基準と、確かめ方
- **[アーキテクチャ・開発ガイド](docs/architecture.md)** — ワークスペース構成、コンパイル/VM パイプライン、CLI 実行方法、リリース手順

## 名前の変更

v0.3.7 まで **Espresso** という名前で公開していました。以前のバージョンから移る方は、[名前の変更に伴う移行](docs/wasm-integration.md#8-espressov037-以前からの移行)を参照してください。

## ライセンスと商標

Demitasse は [MIT License](LICENSE) で公開しています。配布する Wasm パッケージに含まれる、ほかのプロジェクトのライセンスは [THIRD-PARTY-LICENSES.txt](THIRD-PARTY-LICENSES.txt) にまとめています。

「Java」と「OpenJDK」は、Oracle およびその関連会社の商標または登録商標です。Demitasse は独立したプロジェクトで、Oracle とは関係がなく、Oracle による承認や支援も受けていません。そのほかの名前は、それぞれの所有者の商標である場合があります。Demitasse は、JDK と同じ動作を目指して独自に実装したものです。
