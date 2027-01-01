pub mod ast;
pub mod bytecode;
pub mod compiler;
pub mod diagnostic;
pub mod exceptions;
mod extras;
pub mod functional;
mod imports;
pub mod lexer;
mod nested_names;
pub mod parser;
pub mod sema;
pub mod span;
pub mod types;
mod unsupported;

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

/// ファイルの一番外側で宣言されたクラスの名前
fn top_level_types(tokens: &[lexer::Token]) -> Vec<String> {
    use lexer::TokenKind;
    let mut depth = 0;
    let mut names = Vec::new();
    for (i, token) in tokens.iter().enumerate() {
        match token.kind {
            TokenKind::LBrace => depth += 1,
            TokenKind::RBrace => depth -= 1,
            TokenKind::KwClass | TokenKind::KwInterface | TokenKind::KwRecord | TokenKind::KwEnum if depth == 0 => {
                if let Some(TokenKind::Ident(name)) = tokens.get(i + 1).map(|t| &t.kind) {
                    names.push(name.clone());
                }
            }
            _ => {}
        }
    }
    names
}

/// 宣言している型の名前（内部クラスも含む）
fn declared_types(tokens: &[lexer::Token]) -> Vec<String> {
    use lexer::TokenKind;
    let is_decl = |t: &lexer::Token| matches!(t.kind, TokenKind::KwClass | TokenKind::KwInterface | TokenKind::KwRecord | TokenKind::KwEnum);
    let names = tokens.windows(2).filter(|w| is_decl(&w[0])).filter_map(|w| match &w[1].kind {
        TokenKind::Ident(name) => Some(name.clone()),
        _ => None,
    });
    names.collect()
}

/// `App.main(args)` や `App::main` と書かれた `App`
fn called_mains(tokens: &[lexer::Token]) -> Vec<String> {
    use lexer::TokenKind;
    let calls = tokens.windows(4).filter_map(|w| match (&w[0].kind, &w[1].kind, &w[2].kind, &w[3].kind) {
        (TokenKind::Ident(class), TokenKind::Dot | TokenKind::ColonColon, TokenKind::Ident(name), next)
            if name == "main" && (w[1].kind == TokenKind::ColonColon || *next == TokenKind::LParen) =>
        {
            Some(class.clone())
        }
        _ => None,
    });
    calls.collect()
}

/// `StrictMath` は、`Math` と同じものとして扱う（同じ名前のクラスを宣言していれば、そのまま）
fn rename_strict_math(tokens: &mut [lexer::Token]) {
    let is_name = |t: &lexer::Token| matches!(&t.kind, lexer::TokenKind::Ident(name) if name == "StrictMath");
    let is_member = |next: Option<&lexer::Token>| next.is_some_and(|t| matches!(t.kind, lexer::TokenKind::Dot | lexer::TokenKind::ColonColon));
    if tokens.iter().enumerate().any(|(i, t)| is_name(t) && !is_member(tokens.get(i + 1))) {
        return;
    }
    for token in tokens.iter_mut().filter(|t| is_name(t)) {
        token.kind = lexer::TokenKind::Ident("Math".to_string());
    }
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

/// Java で書いた標準ライブラリ（宣言するクラス、ソース）。使うプログラムにだけ加える
const JAVA_LIBRARIES: [(&[&str], &str); 9] = [
    (&["ChronoField"], include_str!("chrono_field.java")),
    (&["AtomicInteger", "AtomicLong", "AtomicBoolean"], include_str!("atomic.java")),
    (&["AutoCloseable", "Closeable"], include_str!("closeable.java")),
    (&["MathContext"], include_str!("math_context.java")),
    (&["TemporalAdjuster", "TemporalAdjusters"], include_str!("temporal_adjusters.java")),
    (&["TimeZone"], include_str!("time_zone.java")),
    (&["Logger", "Level", "Handler", "LogRecord", "ConsoleHandler"], include_str!("logging.java")),
    (FILE_TYPES, include_str!("files.java")),
    (&["DataInputStream", "DataOutputStream"], include_str!("data_streams.java")),
];

const FILE_TYPES: &[&str] =
    &["Files", "Path", "Paths", "File", "OpenOption", "CopyOption", "StandardOpenOption", "StandardCopyOption"];

/// `files.java` の中で作るもの（`sema/streams.rs`）を使っているか
fn opens_file(tokens: &[lexer::Token]) -> bool {
    use lexer::TokenKind;
    uses_any(tokens, &["FileReader", "FileWriter", "FileInputStream", "FileOutputStream"])
        // `new PrintWriter("out.txt")`
        || tokens.windows(2).any(|w| {
            w[0].kind == TokenKind::KwNew && matches!(&w[1].kind, TokenKind::Ident(s) if s == "PrintWriter" || s == "PrintStream")
        })
}

/// `Logger` や `Level` は自作のクラスにも多い名前なので、`java.util.logging` の import があるときだけ加える
fn uses_library(tokens: &[lexer::Token], names: &[&str]) -> bool {
    use lexer::TokenKind;
    let is_logging = |t: &lexer::Token| matches!(&t.kind, TokenKind::Ident(s) if s == "logging");
    if names == FILE_TYPES {
        // 互いに使い合っているので、同じ名前のクラスを自分で宣言していれば、どれも加えない
        let is_own = declared_types(tokens).iter().any(|t| names.contains(&t.as_str()));
        return !is_own && (uses_any(tokens, names) || opens_file(tokens));
    }
    if !names.contains(&"Logger") {
        return uses_any(tokens, names);
    }
    let mut statements = tokens.split(|t| t.kind == TokenKind::Semicolon);
    statements.any(|s| s.iter().any(|t| t.kind == TokenKind::KwImport) && s.iter().any(is_logging))
}

/// `names` のどれかを使っているか（import 文に書いただけのものは数えない）
fn uses_any(tokens: &[lexer::Token], names: &[&str]) -> bool {
    use lexer::TokenKind;
    let mut in_import = false;
    tokens.iter().any(|token| {
        match &token.kind {
            TokenKind::KwImport => in_import = true,
            TokenKind::Semicolon => in_import = false,
            _ => {}
        }
        !in_import && matches!(&token.kind, TokenKind::Ident(s) if names.contains(&s.as_str()))
    })
}

fn compile_sources(files: &[(Option<&str>, &str)]) -> Result<BytecodeProgram, Vec<Diagnostic>> {
    let names: Vec<String> = files.iter().filter(|_| files.len() > 1).filter_map(|(name, _)| name.map(String::from)).collect();
    match compile_marked(files) {
        Ok(program) => Ok(BytecodeProgram { files: names, ..program }),
        Err(errors) => {
            let mut shown: Vec<Diagnostic> = Vec::new();
            for mut error in errors {
                error.message = nested_names::displayed(&error.message).replace(extras::PREFIX, "");
                // ほかのクラスから呼ばれる `main` は2回調べるので、同じエラーは1つにまとめる
                if !shown.iter().any(|e| e.span == error.span && e.message == error.message) {
                    shown.push(error);
                }
            }
            Err(shown.into_iter().map(|e| e.resolve_file(&names, std::iter::empty())).collect())
        }
    }
}

/// 複数ファイルのときは、行番号にファイルの番号を入れたままコンパイルする
fn compile_marked(files: &[(Option<&str>, &str)]) -> Result<BytecodeProgram, Vec<Diagnostic>> {
    let mut merged = Program {
        globals: Vec::new(),
        static_inits: Vec::new(),
        methods: Vec::new(),
        classes: Vec::new(),
        public_top_level_types: Vec::new(),
        top_level_types: Vec::new(),
        is_compact_source: false,
        local_classes: Vec::new(),
        read_only_vars: Vec::new(),
        typed_calls: Vec::new(),
        declared_types: Vec::new(),
        functional_types: Vec::new(),
        has_raw_comparable: false,
        multi_bound_params: Vec::new(),
        has_prelude: false,
        uses_callable: false,
    };
    let mut used_libraries = [false; JAVA_LIBRARIES.len()];
    let mut used_extras = extras::Used::default();
    let mut private_types = parser::PrivateTypes::default();
    let mut all_errors = Vec::new();
    let multi = files.len() > 1;
    let mut package_types = std::collections::HashSet::new();
    let all_tokens: Vec<_> = files.iter().filter_map(|(_, source)| Lexer::new(source).tokenize().ok()).collect();
    for tokens in all_tokens.iter().filter(|_| multi) {
        package_types.extend(top_level_types(tokens));
    }
    let declared_types: std::collections::HashSet<String> = all_tokens.iter().flat_map(|t| declared_types(t)).collect();
    let nested_names = nested_names::NestedNames::collect(all_tokens.iter().map(Vec::as_slice));
    // `App.main(args)` のように呼ばれている `main` を持つクラス
    let called_mains: std::collections::HashSet<String> = all_tokens.iter().flat_map(|t| called_mains(t)).collect();

    for (index, &(filename_opt, source)) in files.iter().enumerate() {
        let mut tokens = match Lexer::new(source).tokenize() {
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
        if multi {
            span::mark_file(&mut tokens, index + 1);
        }
        rename_strict_math(&mut tokens);
        extras::rename(&mut tokens, &declared_types, &mut used_extras);
        merged.has_prelude |= uses_prelude(&tokens);
        merged.uses_callable |=
            tokens.iter().any(|t| matches!(&t.kind, lexer::TokenKind::Ident(name) if name == "Callable"));
        for (is_used, (names, _)) in used_libraries.iter_mut().zip(JAVA_LIBRARIES) {
            *is_used |= uses_library(&tokens, names);
        }
        let mut names = parser::PrivateTypes::default();
        names.add_file(index, &tokens);
        for (message, span) in nested_names.unqualified(&tokens) {
            let diag = Diagnostic::type_err(message, span);
            all_errors.push(match filename_opt.filter(|_| multi) {
                Some(f) => diag.with_file(f),
                None => diag,
            });
        }
        nested_names.rename(&mut tokens);
        match Parser::new(tokens).with_package_types(&package_types).with_called_mains(&called_mains).with_file_index(index).parse_program() {
            Ok(prog) => {
                // compact source file では、すべての型が同じクラスの中にある
                if !prog.is_compact_source {
                    private_types.merge(names);
                }
                // クラスを書かない形では、型はどれも内部クラスなので、public の名前は自由
                if let Some(filename) = filename_opt.filter(|_| !prog.is_compact_source) {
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
                for (name, span) in &prog.top_level_types {
                    if merged.top_level_types.iter().any(|(n, _)| n == name) {
                        let diag = Diagnostic::type_err(format!("クラス / record '{name}' が重複定義されています"), *span);
                        all_errors.push(match filename_opt.filter(|_| multi) {
                            Some(f) => diag.with_file(f),
                            None => diag,
                        });
                    }
                    merged.top_level_types.push((name.clone(), *span));
                }
                merged.globals.extend(prog.globals);
                merged.static_inits.extend(prog.static_inits);
                merged.methods.extend(prog.methods);
                let is_new = |c: &ast::ClassDecl| {
                    !c.name.contains(ast::INTERSECTION) || !merged.classes.iter().any(|m| m.name == c.name)
                };
                let classes: Vec<_> = prog.classes.into_iter().filter(is_new).collect();
                merged.classes.extend(classes);
                merged.is_compact_source |= prog.is_compact_source;
                merged.local_classes.extend(prog.local_classes);
                merged.read_only_vars.extend(prog.read_only_vars);
                merged.typed_calls.extend(prog.typed_calls);
                merged.declared_types.extend(prog.declared_types);
                merged.functional_types.extend(prog.functional_types);
                merged.has_raw_comparable |= prog.has_raw_comparable;
                merged.multi_bound_params.extend(prog.multi_bound_params);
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

    for (index, error) in private_types.errors() {
        all_errors.push(match files[index].0.filter(|_| multi) {
            Some(f) => error.with_file(f),
            None => error,
        });
    }
    if !all_errors.is_empty() {
        return Err(all_errors);
    }

    for (is_used, (names, _)) in used_libraries.iter_mut().zip(JAVA_LIBRARIES) {
        *is_used &= names != FILE_TYPES || !names.iter().any(|n| declared_types.contains(*n));
    }
    let prelude = merged.has_prelude.then_some(include_str!("prelude.java"));
    let used = used_libraries.iter().zip(JAVA_LIBRARIES).filter(|(is_used, _)| **is_used).map(|(_, (_, source))| source);
    for source in prelude.into_iter().chain(used).chain(extras::sources(used_extras)) {
        let mut tokens = Lexer::new(source).tokenize()?;
        // `Program::files` は、1つのファイルだけのときは空
        span::mark_file(&mut tokens, if multi { files.len() + 1 } else { 1 });
        let prelude = Parser::new(tokens).parse_program()?;
        for mut class in prelude.classes {
            // クラスを書かない形でも、標準ライブラリのクラスは利用者のファイルの内部クラスではない
            class.is_static_nested = true;
            if !merged.classes.iter().any(|c| c.name == class.name) {
                merged.classes.push(class);
            }
        }
    }

    functional::inherit_methods(&mut merged.classes);
    let typed = Analyzer::new().analyze(&merged)?;
    Ok(Compiler::new().compile(&typed))
}
