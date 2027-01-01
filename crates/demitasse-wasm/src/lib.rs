use demitasse_core::diagnostic::escape_json;
use demitasse_core::{compile, compile_files};
use demitasse_vm::{Vm, VmConfig, VmOutcome};
use wasm_bindgen::prelude::*;

mod old_name;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = performance, js_name = now)]
    fn performance_now() -> f64;
    #[wasm_bindgen(thread_local_v2, js_namespace = performance, js_name = timeOrigin)]
    static TIME_ORIGIN: f64;
}

/// `System.currentTimeMillis()` などに使う現在時刻（ミリ秒）
fn host_now_ms() -> f64 {
    TIME_ORIGIN.with(|origin| *origin) + performance_now()
}

/// ブラウザから Demitasse VM を制御するためのセッション
#[wasm_bindgen]
pub struct DemitasseSession {
    vm: Option<Vm>,
    compile_errors_json: Option<String>,
}

#[wasm_bindgen]
impl DemitasseSession {
    /// 単一ソースコードをコンパイルしてセッションを作成する
    #[wasm_bindgen(constructor)]
    pub fn new(source: &str, max_steps: u32, rng_seed: Option<u32>) -> DemitasseSession {
        Self::from_compile_result(compile(source), max_steps, rng_seed)
    }

    /// 複数ファイル（`names` と `sources` の並列配列）をコンパイルしてセッションを作成する
    #[wasm_bindgen]
    pub fn from_files(
        names: Vec<String>,
        sources: Vec<String>,
        max_steps: u32,
        rng_seed: Option<u32>,
    ) -> DemitasseSession {
        let pairs: Vec<(&str, &str)> = names
            .iter()
            .zip(sources.iter())
            .map(|(n, s)| (n.as_str(), s.as_str()))
            .collect();
        Self::from_compile_result(compile_files(&pairs), max_steps, rng_seed)
    }

    fn from_compile_result(
        result: Result<demitasse_core::bytecode::BytecodeProgram, Vec<demitasse_core::diagnostic::Diagnostic>>,
        max_steps: u32,
        rng_seed: Option<u32>,
    ) -> DemitasseSession {
        demitasse_vm::clock::set_host_clock(host_now_ms);
        match result {
            Ok(program) => {
                let config = VmConfig {
                    max_steps: if max_steps == 0 {
                        1_000_000
                    } else {
                        max_steps as u64
                    },
                    rng_seed: rng_seed.map(|s| s as u64).unwrap_or(0),
                    ..VmConfig::default()
                };
                DemitasseSession {
                    vm: Some(Vm::new(program, config)),
                    compile_errors_json: None,
                }
            }
            Err(diags) => {
                let items: Vec<String> = diags.iter().map(|d| d.to_json()).collect();
                let json = format!(r#"{{"status":"compile_error","errors":[{}]}}"#, items.join(","));
                DemitasseSession {
                    vm: None,
                    compile_errors_json: Some(json),
                }
            }
        }
    }

    /// VM の安全上限（最大ステップ数・最大再帰深さ・最大配列長・最大出力バイト数）を変更する（0 または省略した項目は変更しない）
    pub fn set_limits(
        &mut self,
        max_steps: u64,
        max_call_depth: u32,
        max_array_length: u32,
        max_output_bytes: Option<u32>,
    ) {
        if let Some(vm) = self.vm.as_mut() {
            vm.set_limits(
                if max_steps > 0 { Some(max_steps) } else { None },
                if max_call_depth > 0 { Some(max_call_depth as usize) } else { None },
                if max_array_length > 0 { Some(max_array_length as usize) } else { None },
                max_output_bytes.filter(|&b| b > 0).map(|b| b as usize),
            );
        }
    }

    /// 既定のロケールを `ja-JP`・`en-US`（`navigator.language` の形）や `ja_JP` の形で変更する（指定しなければ `ja-JP`）。
    /// ロケールとして読めない文字列なら、変更せずに false を返す
    pub fn set_locale(&mut self, locale: &str) -> bool {
        match self.vm.as_mut() {
            Some(vm) => vm.set_locale(locale),
            None => demitasse_vm::locale::parse_locale(locale).is_some(),
        }
    }

    /// 標準出力・標準エラー出力の合計最大バイト数（UTF-8）を変更する（0 の場合は変更しない）
    pub fn set_max_output_bytes(&mut self, max_output_bytes: u32) {
        if max_output_bytes > 0 {
            if let Some(vm) = self.vm.as_mut() {
                vm.set_max_output_bytes(max_output_bytes as usize);
            }
        }
    }

    /// プログラムが使うファイルを、メモリー上に置く（実行を始める前だけ）。置けなければ false を返す
    pub fn write_file(&mut self, path: &str, content: Vec<u8>) -> bool {
        self.vm.as_mut().is_some_and(|vm| vm.write_file(path, content))
    }

    /// いまあるファイルの名前（カレントフォルダーの中は相対パス、ほかは絶対パス）
    pub fn file_names(&self) -> Vec<String> {
        self.vm.as_ref().map(|vm| vm.file_names()).unwrap_or_default()
    }

    /// ファイルの内容（UTF-8 とは限らない）。なければ undefined を返す
    pub fn read_file(&self, path: &str) -> Option<Vec<u8>> {
        self.vm.as_ref().and_then(|vm| vm.read_file(path))
    }

    /// 終了・入力待ち・エラーのいずれかまで実行し、結果を JSON 文字列で返す
    pub fn run(&mut self) -> String {
        if let Some(ref err_json) = self.compile_errors_json {
            return err_json.clone();
        }
        let vm = match self.vm.as_mut() {
            Some(v) => v,
            None => return r#"{"status":"finished","output":"","stderr":"","steps":0,"exit_code":0}"#.to_string(),
        };

        let outcome = vm.run();
        let output = vm.take_output();
        let stderr = vm.take_stderr();
        format_outcome(outcome, &output, &stderr)
    }

    /// IO.readln() の入力待ち状態に対して1行渡し、実行を再開する
    pub fn provide_input(&mut self, line: &str) -> String {
        if let Some(vm) = self.vm.as_mut() {
            vm.provide_input(line.to_string());
        }
        self.run()
    }

    /// IO.readln() の入力待ち状態に対して EOF（入力終了）を伝え、実行を再開する（IO.readln() は null を返す）
    pub fn provide_eof(&mut self) -> String {
        if let Some(vm) = self.vm.as_mut() {
            vm.provide_eof();
        }
        self.run()
    }

    /// 標準入力全体を一括で渡して終了またはエラーまで実行する（採点・バッチ実行向け）
    pub fn run_with_stdin(&mut self, stdin: &str) -> String {
        if let Some(vm) = self.vm.as_mut() {
            vm.set_stdin(stdin.to_string());
        }
        self.run()
    }
}

fn format_outcome(outcome: VmOutcome, output: &str, stderr: &str) -> String {
    let out_esc = escape_json(output);
    let err_esc = escape_json(stderr);
    match outcome {
        VmOutcome::Finished { steps, exit_code } => {
            format!(
                r#"{{"status":"finished","output":"{}","stderr":"{}","steps":{},"exit_code":{}}}"#,
                out_esc, err_esc, steps, exit_code
            )
        }
        VmOutcome::WaitingForInput { prompt } => {
            let prompt_json = match prompt {
                Some(p) => format!(r#""{}""#, escape_json(&p)),
                None => "null".to_string(),
            };
            format!(
                r#"{{"status":"waiting_input","output":"{}","stderr":"{}","prompt":{}}}"#,
                out_esc, err_esc, prompt_json
            )
        }
        VmOutcome::RuntimeError(diag) => {
            format!(
                r#"{{"status":"runtime_error","output":"{}","stderr":"{}","error":{}}}"#,
                out_esc,
                err_esc,
                diag.to_json()
            )
        }
    }
}
