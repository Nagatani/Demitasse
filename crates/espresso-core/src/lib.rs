pub mod ast;
pub mod bytecode;
pub mod compiler;
pub mod diagnostic;
pub mod exceptions;
pub mod functional;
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
/// ファイル名が明示されないため、public クラス名とファイル名の一致チェックは行わない。
pub fn compile(source: &str) -> Result<BytecodeProgram, Vec<Diagnostic>> {
    compile_sources(&[(None, source)])
}

/// 複数の Java 25 サブセットソースファイル `(ファイル名, ソース)` をまとめてコンパイルする。
/// ファイル名が明示されるため、`public class <Name>` とファイル名 `<Name>.java` の一致をチェックする。
pub fn compile_files(files: &[(&str, &str)]) -> Result<BytecodeProgram, Vec<Diagnostic>> {
    let items: Vec<(Option<&str>, &str)> = files.iter().map(|&(f, s)| (Some(f), s)).collect();
    compile_sources(&items)
}

/// `Iterable` や `Iterator` を自作のクラスで実装するプログラムか。
/// そうでなければ、`Iterator<String> it = list.iterator();` などは組み込みの型のまま扱う。
fn uses_prelude(tokens: &[lexer::Token]) -> bool {
    use lexer::TokenKind;
    let is_name = |kind: &TokenKind, names: &[&str]| matches!(kind, TokenKind::Ident(s) if names.contains(&s.as_str()));
    let mut in_header = false;
    tokens.iter().enumerate().any(|(i, token)| {
        match token.kind {
            TokenKind::KwImplements | TokenKind::KwNew => in_header = true,
            TokenKind::LBrace | TokenKind::LParen | TokenKind::Semicolon => in_header = false,
            _ => {}
        }
        let is_import = i >= 1 && tokens[i - 1].kind == TokenKind::Dot;
        !is_import
            && (is_name(&token.kind, &["Iterable"]) || (in_header && is_name(&token.kind, &["Iterator"])))
    })
}

fn compile_sources(files: &[(Option<&str>, &str)]) -> Result<BytecodeProgram, Vec<Diagnostic>> {
    let mut merged = Program {
        globals: Vec::new(),
        static_inits: Vec::new(),
        methods: Vec::new(),
        classes: Vec::new(),
        public_top_level_types: Vec::new(),
        is_compact_source: false,
        local_classes: Vec::new(),
        has_prelude: false,
    };
    let mut all_errors = Vec::new();
    let multi = files.len() > 1;

    for (index, &(filename_opt, source)) in files.iter().enumerate() {
        let tokens = match Lexer::new(source).tokenize() {
            Ok(t) => t,
            Err(errs) => {
                for e in errs {
                    all_errors.push(match (multi, filename_opt) {
                        (true, Some(f)) => e.with_file(f),
                        _ => e,
                    });
                }
                continue;
            }
        };
        merged.has_prelude |= uses_prelude(&tokens);
        match Parser::new(tokens).with_file_index(index).parse_program() {
            Ok(prog) => {
                if let Some(filename) = filename_opt {
                    let base = filename.rsplit(['/', '\\']).next().unwrap_or(filename);
                    let stem = base.strip_suffix(".java").unwrap_or(base);
                    for (pub_name, span) in &prog.public_top_level_types {
                        if pub_name != stem {
                            let diag = Diagnostic::parse(
                                format!(
                                    "public なクラス '{}' はファイル名 '{}.java' で宣言する必要があります（現在のファイル名: '{}'）",
                                    pub_name, pub_name, filename
                                ),
                                *span,
                            );
                            all_errors.push(if multi { diag.with_file(filename) } else { diag });
                        }
                    }
                }
                merged.globals.extend(prog.globals);
                merged.static_inits.extend(prog.static_inits);
                merged.methods.extend(prog.methods);
                merged.classes.extend(prog.classes);
                merged.is_compact_source |= prog.is_compact_source;
                merged.local_classes.extend(prog.local_classes);
            }
            Err(errs) => {
                for e in errs {
                    all_errors.push(match (multi, filename_opt) {
                        (true, Some(f)) => e.with_file(f),
                        _ => e,
                    });
                }
            }
        }
    }

    if !all_errors.is_empty() {
        return Err(all_errors);
    }

    if merged.has_prelude {
        let tokens = Lexer::new(include_str!("prelude.java")).tokenize()?;
        let prelude = Parser::new(tokens).parse_program()?;
        for class in prelude.classes {
            if !merged.classes.iter().any(|c| c.name == class.name) {
                merged.classes.push(class);
            }
        }
    }

    let typed = Analyzer::new().analyze(&merged)?;
    Ok(Compiler::new().compile(&typed))
}
