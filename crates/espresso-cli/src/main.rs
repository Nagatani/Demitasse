use std::env;
use std::fs;
use std::io::{self, Write};
use std::path::Path;
use std::process;

use espresso_core::compile_files;
use espresso_vm::{Vm, VmConfig, VmOutcome};

fn main() {
    let args: Vec<String> = env::args().collect();
    if args.len() < 2 {
        eprintln!("使い方: espresso-cli <ソースファイル.java ... またはディレクトリ>");
        process::exit(1);
    }

    let mut file_paths = Vec::new();
    for arg in &args[1..] {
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
    let stdin = io::stdin();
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
                if stdin.read_line(&mut line).is_err() {
                    break;
                }
                if line.ends_with('\n') {
                    line.pop();
                    if line.ends_with('\r') {
                        line.pop();
                    }
                }
                vm.provide_input(line);
            }
            VmOutcome::RuntimeError(diag) => {
                eprintln!("{}", diag);
                process::exit(1);
            }
        }
    }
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
