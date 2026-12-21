pub mod ast;
pub mod bytecode;
pub mod compiler;
pub mod diagnostic;
pub mod lexer;
pub mod parser;
pub mod sema;
pub mod span;
pub mod types;

use ast::Program;
use bytecode::BytecodeProgram;
use compiler::Compiler;
use diagnostic::Diagnostic;
use lexer::Lexer;
use parser::Parser;
use sema::Analyzer;

/// 単一の Java 25 サブセットソースコードをコンパイルし、バイトコードプログラムを返す。
pub fn compile(source: &str) -> Result<BytecodeProgram, Vec<Diagnostic>> {
    compile_files(&[("Main.java", source)])
}

/// 複数の Java 25 サブセットソースファイル `(ファイル名, ソース)` をまとめてコンパイルする。
pub fn compile_files(files: &[(&str, &str)]) -> Result<BytecodeProgram, Vec<Diagnostic>> {
    let mut merged = Program {
        globals: Vec::new(),
        methods: Vec::new(),
        classes: Vec::new(),
    };
    let mut all_errors = Vec::new();
    let multi = files.len() > 1;

    for &(filename, source) in files {
        let tokens = match Lexer::new(source).tokenize() {
            Ok(t) => t,
            Err(errs) => {
                for e in errs {
                    all_errors.push(if multi { e.with_file(filename) } else { e });
                }
                continue;
            }
        };
        match Parser::new(tokens).parse_program() {
            Ok(prog) => {
                merged.globals.extend(prog.globals);
                merged.methods.extend(prog.methods);
                merged.classes.extend(prog.classes);
            }
            Err(errs) => {
                for e in errs {
                    all_errors.push(if multi { e.with_file(filename) } else { e });
                }
            }
        }
    }

    if !all_errors.is_empty() {
        return Err(all_errors);
    }

    let typed = Analyzer::new().analyze(&merged)?;
    Ok(Compiler::new().compile(&typed))
}
