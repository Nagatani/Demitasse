use std::env;
use std::fs;
use std::io::{self, IsTerminal, Read, Write};
use std::path::Path;
use std::process;

use demitasse_core::compile_files;
use demitasse_vm::{Vm, VmConfig, VmOutcome};

fn main() {
    // ラムダ式の中からの再帰は Rust のスタックを使うので、OS の既定より大きくする
    let worker = std::thread::Builder::new().stack_size(64 << 20).spawn(run);
    match worker.map(|w| w.join()) {
        Ok(Ok(())) => {}
        Ok(Err(_)) => process::exit(101),
        Err(e) => {
            eprintln!("実行用のスレッドを作れませんでした: {e}");
            process::exit(1);
        }
    }
}

fn run() {
    let mut args: Vec<String> = env::args().skip(1).collect();
    let mut locale = environment_locale();
    if args.first().is_some_and(|arg| arg == "--locale") {
        locale = args.get(1).cloned();
        args.drain(..args.len().min(2));
    }
    if args.is_empty() {
        eprintln!("使い方: demitasse-cli [--locale ja-JP] <ソースファイル.java ... またはディレクトリ>");
        process::exit(1);
    }

    let mut file_paths = Vec::new();
    for arg in &args {
        let p = Path::new(arg);
        if p.is_dir() {
            collect_java_files(p, &mut file_paths);
        } else {
            file_paths.push(arg.clone());
        }
    }
    file_paths.sort();

    if file_paths.is_empty() {
        eprintln!("指定されたパスに .java ファイルが見つかりませんでした");
        process::exit(1);
    }

    let mut owned_files: Vec<(String, String)> = Vec::with_capacity(file_paths.len());
    for path in &file_paths {
        match fs::read_to_string(path) {
            Ok(src) => {
                let display_name = Path::new(path)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(path)
                    .to_string();
                owned_files.push((display_name, src));
            }
            Err(e) => {
                eprintln!("ファイル '{}' を読み込めませんでした: {}", path, e);
                process::exit(1);
            }
        }
    }

    let file_refs: Vec<(&str, &str)> = owned_files
        .iter()
        .map(|(n, s)| (n.as_str(), s.as_str()))
        .collect();

    let program = match compile_files(&file_refs) {
        Ok(p) => p,
        Err(diags) => {
            for d in diags {
                eprintln!("{}", d);
            }
            process::exit(1);
        }
    };

    let mut vm = Vm::new(program, VmConfig::default());
    if let Some(locale) = locale {
        if !vm.set_locale(&locale) {
            eprintln!("ロケール '{locale}' を読み取れませんでした（例: ja-JP、en-US）");
            process::exit(1);
        }
    }
    let stdin = io::stdin();
    // `System.in` を使うプログラムには、パイプやファイルからの入力を先に渡しておく
    let uses_system_in = file_refs.iter().any(|(_, source)| source.contains("System.in"));
    if uses_system_in && !stdin.is_terminal() {
        let mut bytes = Vec::new();
        if stdin.lock().read_to_end(&mut bytes).is_ok() {
            vm.set_stdin(String::from_utf8_lossy(&bytes).into_owned());
        }
    }
    let mut stdout = io::stdout();

    loop {
        let outcome = vm.run();
        let out = vm.take_output();
        if !out.is_empty() {
            print!("{}", out);
            let _ = stdout.flush();
        }
        let err = vm.take_stderr();
        if !err.is_empty() {
            eprint!("{}", err);
        }

        match outcome {
            VmOutcome::Finished { exit_code, .. } => {
                if exit_code != 0 {
                    process::exit(exit_code);
                }
                break;
            }
            VmOutcome::WaitingForInput { prompt } => {
                if let Some(p) = prompt {
                    print!("{}", p);
                    let _ = stdout.flush();
                }
                let mut line = String::new();
                match stdin.read_line(&mut line) {
                    Ok(0) => vm.provide_eof(),
                    Ok(_) => vm.provide_input(line),
                    Err(_) => break,
                }
            }
            VmOutcome::RuntimeError(diag) => {
                eprintln!("{}", diag);
                process::exit(1);
            }
        }
    }
}

/// 環境変数で決められているロケール。`C` のように言語が分からなければ `None`
fn environment_locale() -> Option<String> {
    let names = ["LC_ALL", "LC_MESSAGES", "LANG"];
    let value = names.iter().filter_map(|name| env::var(name).ok()).find(|value| !value.is_empty())?;
    demitasse_vm::locale::parse_locale(&value)
}

fn collect_java_files(dir: &Path, out: &mut Vec<String>) {
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                collect_java_files(&path, out);
            } else if path.extension().and_then(|e| e.to_str()) == Some("java") {
                if let Some(s) = path.to_str() {
                    out.push(s.to_string());
                }
            }
        }
    }
}
