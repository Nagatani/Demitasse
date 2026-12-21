use espresso_core::diagnostic::escape_json;
use espresso_core::{compile, compile_files};
use espresso_vm::{Vm, VmConfig, VmOutcome};
use wasm_bindgen::prelude::*;

/// ブラウザから Espresso VM を制御するためのセッション
#[wasm_bindgen]
pub struct EspressoSession {
    vm: Option<Vm>,
    compile_errors_json: Option<String>,
}

#[wasm_bindgen]
impl EspressoSession {
    /// 単一ソースコードをコンパイルしてセッションを作成する
    #[wasm_bindgen(constructor)]
    pub fn new(source: &str, max_steps: u32, rng_seed: Option<u32>) -> EspressoSession {
        Self::from_compile_result(compile(source), max_steps, rng_seed)
    }

    /// 複数ファイル（`names` と `sources` の並列配列）をコンパイルしてセッションを作成する
    #[wasm_bindgen]
    pub fn from_files(
        names: Vec<String>,
        sources: Vec<String>,
        max_steps: u32,
        rng_seed: Option<u32>,
    ) -> EspressoSession {
        let pairs: Vec<(&str, &str)> = names
            .iter()
            .zip(sources.iter())
            .map(|(n, s)| (n.as_str(), s.as_str()))
            .collect();
        Self::from_compile_result(compile_files(&pairs), max_steps, rng_seed)
    }

    fn from_compile_result(
        result: Result<espresso_core::bytecode::BytecodeProgram, Vec<espresso_core::diagnostic::Diagnostic>>,
        max_steps: u32,
        rng_seed: Option<u32>,
    ) -> EspressoSession {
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
                EspressoSession {
                    vm: Some(Vm::new(program, config)),
                    compile_errors_json: None,
                }
            }
            Err(diags) => {
                let items: Vec<String> = diags.iter().map(|d| d.to_json()).collect();
                let json = format!(r#"{{"status":"compile_error","errors":[{}]}}"#, items.join(","));
                EspressoSession {
                    vm: None,
                    compile_errors_json: Some(json),
                }
            }
        }
    }

    /// VM の安全上限（最大ステップ数・最大再帰深さ・最大配列長）を変更する（0 を指定した項目は変更しない）
    pub fn set_limits(&mut self, max_steps: u64, max_call_depth: u32, max_array_length: u32) {
        if let Some(vm) = self.vm.as_mut() {
            vm.set_limits(
                if max_steps > 0 { Some(max_steps) } else { None },
                if max_call_depth > 0 { Some(max_call_depth as usize) } else { None },
                if max_array_length > 0 { Some(max_array_length as usize) } else { None },
            );
        }
    }

    /// 終了・入力待ち・エラーのいずれかまで実行し、結果を JSON 文字列で返す
    pub fn run(&mut self) -> String {
        if let Some(ref err_json) = self.compile_errors_json {
            return err_json.clone();
        }
        let vm = match self.vm.as_mut() {
            Some(v) => v,
            None => return r#"{"status":"finished","output":"","steps":0}"#.to_string(),
        };

        let outcome = vm.run();
        let output = vm.take_output();
        format_outcome(outcome, &output)
    }

    /// IO.readln() の入力待ち状態に対して1行渡し、実行を再開する
    pub fn provide_input(&mut self, line: &str) -> String {
        if let Some(vm) = self.vm.as_mut() {
            vm.provide_input(line.to_string());
        }
        self.run()
    }
}

fn format_outcome(outcome: VmOutcome, output: &str) -> String {
    let out_esc = escape_json(output);
    match outcome {
        VmOutcome::Finished { steps } => {
            format!(
                r#"{{"status":"finished","output":"{}","steps":{}}}"#,
                out_esc, steps
            )
        }
        VmOutcome::WaitingForInput { prompt } => {
            let prompt_json = match prompt {
                Some(p) => format!(r#""{}""#, escape_json(&p)),
                None => "null".to_string(),
            };
            format!(
                r#"{{"status":"waiting_input","output":"{}","prompt":{}}}"#,
                out_esc, prompt_json
            )
        }
        VmOutcome::RuntimeError(diag) => {
            format!(
                r#"{{"status":"runtime_error","output":"{}","error":{}}}"#,
                out_esc,
                diag.to_json()
            )
        }
    }
}
