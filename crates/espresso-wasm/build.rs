//! ラムダ式の中からの再帰は Rust のスタックを使うので、既定の 1MB より大きくする
//!（深さの上限は、`vm.rs` の `MAX_CLOSURE_DEPTH`）
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("wasm32") {
        println!("cargo:rustc-link-arg-cdylib=-zstack-size=8388608");
    }
}
