use std::env;
use std::fs;
use std::io::{self, Write};
use std::process;

use espresso_core::compile;
use espresso_vm::{Vm, VmConfig, VmOutcome};

fn main() {
    let args: Vec<String> = env::args().collect();
    if args.len() < 2 {
        eprintln!("使い方: espresso-cli <ソースファイル.java>");
        process::exit(1);
    }

    let path = &args[1];
    let source = match fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("ファイル '{}' を読み込めませんでした: {}", path, e);
            process::exit(1);
        }
    };

    let program = match compile(&source) {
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

        match outcome {
            VmOutcome::Finished { .. } => break,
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
