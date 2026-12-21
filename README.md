# Espresso

プログラミング入門者向けの **Java 25 サブセットをブラウザ上で高速・軽量にコンパイル＆実行できる Wasm ベースの実行環境** です。

## ワークスペース構成

- `crates/espresso-core`: Lexer / Parser / 型チェッカー（`var` 推論・`final` 検査・日本語診断）/ バイトコードコンパイラ
- `crates/espresso-vm`: スタックマシン VM（命令数上限・再帰深さ上限・Yield/Resume 方式の対話 I/O）
- `crates/espresso-wasm`: ブラウザ向け `wasm-bindgen` ラッパー
- `crates/espresso-cli`: ローカル実行・検証用 CLI
- `web/`: ブラウザ動作確認用プレイグラウンド（HTML/CSS/JS）

## テスト・実行方法

### 1. ユニット・結合テスト
```bash
cargo test
```

### 2. CLI で Java ファイルを実行
```bash
cargo run -p espresso-cli -- path/to/Main.java
```

### 3. Wasm ビルド & ブラウザデモ起動
```bash
wasm-pack build crates/espresso-wasm --target web --out-dir ../../web/pkg
python3 -m http.server 8080 --directory web
```
ブラウザで `http://localhost:8080` を開くとプレイグラウンドを利用できます。
