# Demitasse 開発・テストガイドライン

## 後退（リグレッション）防止ルール

### 1. 静的検査を追加・変更するときの「正常系／異常系ペア」原則
コンパイルエラー検査（アクセス制御、確実な代入解析、`switch` 網羅性、`catch` 順序、型チェック等）を追加・厳格化するときは、**必ず以下の2種類をペアでテストに追加すること**：

- **異常系（False Negative 防止）**: JDK 25 の `javac` でエラーになる不正なコードを `NEGATIVE_CASES`（[jdk_differential.rs](crates/demitasse-vm/tests/jdk_differential.rs)）に追加し、Demitasse でもエラーになることを確認する。
- **正常系（False Positive 防止）**: 同じ規則の境界にある **JDK 25 の `javac` では通る正しいコード**（例: 同一トップレベルクラス内の `private` アクセス、`while (true)` / `for (;;)` 内の `break` 前代入など）を `POSITIVE_CASES` に追加し、Demitasse でもコンパイル・実行出力が JDK 25 と一致することを確認する。

### 2. JDK 25 実機との差分テスト（Differential Testing）
- [crates/demitasse-vm/tests/jdk_differential.rs](crates/demitasse-vm/tests/jdk_differential.rs) は、同一の Java ソースコードを **本物の JDK 25（`javac` / `java`）と Demitasse の両方** で実行し、コンパイル可否と標準出力の一致を検証します。
- JVM の起動を減らすため、JDK 側は1つの JVM でまとめて動かします（[JdkBatch.java](crates/demitasse-vm/tests/jdk/JdkBatch.java)）。標準入出力や既定のロケールなど、JVM 全体の状態を使うケースと、結果が合わなかったケースは、個別の JVM で調べます。ケースを追加するときに、違いを意識する必要はありません。
- PR マージ前・リリース前には必ず次を実行し、全テスト通過・警告ゼロを確認してください：
  ```bash
  RUSTFLAGS="-D warnings" DEMITASSE_REQUIRE_JDK=1 cargo test
  ```
- GitHub Actions の CI（[.github/workflows/ci.yml](.github/workflows/ci.yml)）でも Temurin JDK 25 を用いて同テストおよび `-D warnings` を自動実行します。

### 3. クレート依存制約
- `demitasse-core` と `demitasse-vm` は外部クレート依存ゼロ（標準ライブラリのみ）を維持してください。
