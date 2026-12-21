# Espresso

プログラミング入門者向けの **Java 25 サブセットをブラウザ上で高速・軽量にコンパイル＆実行できる Wasm ベースの実行環境** です。

## サポート機能（Phase 1〜3）

- **Phase 1（MVP）:** Java 25 Compact Source Files（`void main()`）、従来クラス形式、`int` / `double` / `boolean` / `String` / `var` / `final`、基本演算子・短絡論理・三項演算子、制御構文（`if` / `for` / `while` / `do-while` / `break` / `continue` / `return`）、`IO.*`、`Integer.parseInt` / `Double.parseDouble`、無限ループ・無限再帰の安全停止
- **Phase 2（基礎完了）:** 1次元・2次元配列、`Arrays.toString` / `deepToString` / `sort`、`switch`（従来 `case:` & アロー構文 `->`）、`char` 型・基本型キャスト、`System.out.println` / `print`、`String` 主要13メソッド、`Math` API
- **Phase 3（オブジェクト指向・データ構造）:** ユーザー定義 `class`（フィールド・コンストラクタ・インスタンスメソッド・`this`）、継承（`extends` / `super` / `@Override` / 動的ディスパッチ）、`record`、`List` / `ArrayList` / `List.of`、拡張 `for` 文、簡易 `try-catch-finally`

## ワークスペース構成

- `crates/espresso-core`: Lexer / Parser / 型チェッカー（`var` 推論・`final` 検査・日本語診断）/ バイトコードコンパイラ（外部依存ゼロ）
- `crates/espresso-vm`: スタックマシン VM（命令数上限・再帰深さ上限・Yield/Resume 対話 I/O・例外ハンドリング）
- `crates/espresso-wasm`: ブラウザ向け `wasm-bindgen` ラッパー
- `crates/espresso-cli`: ローカル実行・検証用 CLI
- `web/`: ブラウザ動作確認用プレイグラウンド（素の HTML / CSS / ES Modules JS）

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
