pub mod ast;
pub mod bytecode;
pub mod compiler;
pub mod diagnostic;
pub mod lexer;
pub mod parser;
pub mod sema;
pub mod span;
pub mod types;

use bytecode::BytecodeProgram;
use compiler::Compiler;
use diagnostic::Diagnostic;
use lexer::Lexer;
use parser::Parser;
use sema::Analyzer;

/// Java 25 サブセットのソースコードをコンパイルし、バイトコードプログラムを返す。
pub fn compile(source: &str) -> Result<BytecodeProgram, Vec<Diagnostic>> {
    let tokens = Lexer::new(source).tokenize()?;
    let ast = Parser::new(tokens).parse_program()?;
    let typed = Analyzer::new().analyze(&ast)?;
    Ok(Compiler::new().compile(&typed))
}
