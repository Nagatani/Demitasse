//! 別々の型の中に書かれた、同じ名前の型の区別。
//!
//! `List` の中の `Node` と `Stack` の中の `Node` のように、同じ名前が2か所以上で宣言されているとき、
//! 内側の型の名前を `Node#$List` のように書き換える。名前が重ならないプログラムでは、何もしない。

use crate::lexer::{Token, TokenKind};
use crate::span::Span;
use std::collections::{HashMap, HashSet};

/// 一番外側の型からたどった名前（`Outer.Inner` なら `["Outer", "Inner"]`）
type Path = Vec<String>;

enum Block {
    Type(Path),
    Code(Code),
}

/// メソッドや匿名クラスの本体など
#[derive(Default)]
struct Code {
    /// 中で宣言された型の名前
    locals: HashSet<String>,
    /// 匿名クラスやローカルクラスの親。そのメンバーの型は、外側の名前なしで使える
    parents: Vec<Path>,
}

#[derive(Default)]
pub(crate) struct NestedNames {
    /// 宣言された型と、`extends` / `implements` に書かれた型
    types: HashMap<Path, Vec<Path>>,
    /// 2か所以上で宣言された名前
    duplicated: HashSet<String>,
}

impl NestedNames {
    pub(crate) fn collect<'a>(files: impl Iterator<Item = &'a [Token]>) -> Self {
        let mut names = Self::default();
        for tokens in files {
            walk(tokens, |i, stack| {
                if let Some(path) = declared_path(tokens, i, stack) {
                    names.types.entry(path).or_default().extend(supertypes(&tokens[i + 1..]));
                }
            });
        }
        let mut seen = HashSet::new();
        for name in names.types.keys().filter_map(|p| p.last()) {
            if !seen.insert(name) {
                names.duplicated.insert(name.clone());
            }
        }
        names
    }

    pub(crate) fn rename(&self, tokens: &mut [Token]) {
        if self.duplicated.is_empty() {
            return;
        }
        let mut renamed = Vec::new();
        walk(tokens, |i, stack| {
            let TokenKind::Ident(name) = &tokens[i].kind else { return };
            if !self.duplicated.contains(name) {
                return;
            }
            if let Some([outer @ .., _]) = self.resolve_at(tokens, i, stack).as_deref().filter(|p| p.len() > 1) {
                renamed.push((i, format!("{name}#${}", outer.join("$"))));
            }
        });
        for (i, name) in renamed {
            tokens[i].kind = TokenKind::Ident(name);
        }
    }

    /// `Outer.Inner` と書くべきところに、外側の名前なしで書いた `Inner`
    pub(crate) fn unqualified(&self, tokens: &[Token]) -> Vec<(String, Span)> {
        let mut inner: HashMap<&str, &Path> = HashMap::new();
        for path in self.types.keys().filter(|p| p.len() > 1) {
            let shortest = inner.entry(&path[path.len() - 1]).or_insert(path);
            if path.len() < shortest.len() || (path.len() == shortest.len() && path < *shortest) {
                *shortest = path;
            }
        }
        // 1文字の名前は型パラメータのことが多く、標準ライブラリにもある名前はそちらを指すことがある
        inner.retain(|name, _| name.chars().count() > 1 && crate::parser::stdlib_package_for(name).is_none());
        if inner.is_empty() {
            return Vec::new();
        }
        for name in type_params(tokens) {
            inner.remove(name);
        }
        let imports = tokens.split(|t| t.kind == TokenKind::Semicolon);
        let mut imported = HashSet::new();
        for statement in imports.filter(|s| s.iter().any(|t| t.kind == TokenKind::KwImport)) {
            match statement.last().map(|t| &t.kind) {
                Some(TokenKind::Ident(name)) => imported.insert(name.as_str()),
                // `import static app.Outer.*;` では、どの型が使えるようになるのか調べない
                _ if statement.iter().any(|t| matches!(&t.kind, TokenKind::Ident(n) if self.types.contains_key(&vec![n.clone()]))) => {
                    return Vec::new();
                }
                _ => false,
            };
        }
        let mut found = Vec::new();
        walk(tokens, |i, stack| {
            let Some((name, path)) = ident(tokens, i).and_then(|n| inner.get_key_value(n)) else { return };
            let follows = |kind: TokenKind| i > 0 && tokens[i - 1].kind == kind;
            let is_type = ident(tokens, i + 1).is_some() || follows(TokenKind::KwNew);
            let is_nested_new = follows(TokenKind::KwNew) && i > 1 && tokens[i - 2].kind == TokenKind::Dot;
            let is_local = stack.iter().any(|b| matches!(b, Block::Code(code) if code.locals.contains(*name)));
            if !is_type || is_nested_new || follows(TokenKind::Dot) || is_local || imported.contains(name) {
                return;
            }
            if self.resolve(tokens, name, stack).is_none() {
                let message = format!("型 '{name}' はここからは見えません。'{}' のように、外側の名前を付けてください", path.join("."));
                found.push((message, tokens[i].span));
            }
        });
        found
    }

    /// `i` 番目の名前が指す型
    fn resolve_at(&self, tokens: &[Token], i: usize, stack: &[Block]) -> Option<Path> {
        let name = ident(tokens, i)?;
        if i > 1 && tokens[i - 1].kind == TokenKind::KwNew && tokens[i - 2].kind == TokenKind::Dot {
            // `outer.new Inner()`
            let member = self.receiver_type(tokens, i - 2, stack).and_then(|t| self.member(&t, name));
            return member.or_else(|| self.resolve(tokens, name, stack));
        }
        // `Outer.Inner` と続けて書かれた名前の始まり
        let mut start = i;
        while start > 1 && tokens[start - 1].kind == TokenKind::Dot && ident(tokens, start - 2).is_some() {
            start -= 2;
        }
        if start > 0 && tokens[start - 1].kind == TokenKind::Dot {
            return None;
        }
        if start == i {
            return self.resolve(tokens, name, stack);
        }
        // 先頭はパッケージ名のことがある
        (start..i).step_by(2).find_map(|s| {
            let first = self.resolve(tokens, ident(tokens, s)?, stack)?;
            (s + 2..=i).step_by(2).try_fold(first, |outer, k| self.member(&outer, ident(tokens, k)?))
        })
    }

    /// 修飾なしの名前が指す型
    fn resolve(&self, tokens: &[Token], name: &str, stack: &[Block]) -> Option<Path> {
        for (depth, block) in stack.iter().enumerate().rev() {
            match block {
                Block::Code(code) if code.locals.contains(name) => return None,
                Block::Code(code) => {
                    let found = code.parents.iter().find_map(|parent| {
                        let first = self.resolve(tokens, parent.first()?, &stack[..depth])?;
                        let parent = parent[1..].iter().try_fold(first, |outer, n| self.member(&outer, n))?;
                        self.member(&parent, name)
                    });
                    if found.is_some() {
                        return found;
                    }
                }
                Block::Type(path) if path.last().is_some_and(|n| n == name) => return Some(path.clone()),
                Block::Type(path) => {
                    if let Some(found) = self.member(path, name) {
                        return Some(found);
                    }
                }
            }
        }
        let top_level = vec![name.to_string()];
        if self.types.contains_key(&top_level) {
            return Some(top_level);
        }
        self.imported(tokens, name)
    }

    /// `import app.Outer.Inner;` で使えるようになった型
    fn imported(&self, tokens: &[Token], name: &str) -> Option<Path> {
        let imports = (0..tokens.len()).filter(|&i| tokens[i].kind == TokenKind::KwImport);
        imports.into_iter().find_map(|i| {
            let words = tokens[i + 1..].iter().take_while(|t| t.kind != TokenKind::Semicolon);
            let path: Path = words
                .filter_map(|t| match &t.kind {
                    TokenKind::Ident(s) => Some(s.clone()),
                    _ => None,
                })
                .collect();
            let is_target = path.last().is_some_and(|n| n == name);
            (0..path.len()).map(|s| path[s..].to_vec()).find(|p| is_target && self.types.contains_key(p))
        })
    }

    /// `outer` のメンバーの型。親から受け継いだものも探す
    fn member(&self, outer: &Path, name: &str) -> Option<Path> {
        let mut pending = vec![outer.clone()];
        let mut seen = HashSet::new();
        while let Some(path) = pending.pop() {
            let mut found = path.clone();
            found.push(name.to_string());
            if self.types.contains_key(&found) {
                return Some(found);
            }
            for parent in self.types.get(&path).into_iter().flatten() {
                pending.extend(self.parent_path(&path, parent));
            }
            if !seen.insert(path) {
                return None;
            }
        }
        None
    }

    /// `path` の宣言に書かれた親の型。`path` と同じ場所から、外側に向かって探す
    fn parent_path(&self, path: &Path, parent: &Path) -> Option<Path> {
        (0..path.len()).rev().map(|n| [&path[..n], parent].concat()).find(|p| p != path && self.types.contains_key(p))
    }

    /// `x.new Inner()` の `x` の型。`dot` は、`x` の次の `.` の位置
    fn receiver_type(&self, tokens: &[Token], dot: usize, stack: &[Block]) -> Option<Path> {
        if tokens[dot - 1].kind == TokenKind::RParen {
            // `new Outer().new Inner()`
            let mut depth = 0usize;
            let open = (0..dot).rev().find(|&i| {
                match tokens[i].kind {
                    TokenKind::RParen => depth += 1,
                    TokenKind::LParen => depth -= 1,
                    _ => {}
                }
                depth == 0
            })?;
            return self.resolve_at(tokens, open.checked_sub(1)?, stack);
        }
        let variable = ident(tokens, dot - 1)?;
        // `Outer x` と宣言した場所を、近いほうから探す
        (1..dot - 1).rev().filter(|&i| ident(tokens, i) == Some(variable)).find_map(|i| {
            if ident(tokens, i - 1) == Some("var") || tokens[i - 1].kind == TokenKind::KwVar {
                let is_new = tokens[i + 1].kind == TokenKind::Eq && tokens[i + 2].kind == TokenKind::KwNew;
                return self.resolve_at(tokens, i + 3, stack).filter(|_| is_new);
            }
            self.resolve_at(tokens, i - 1, stack)
        })
    }
}

/// エラー文の中の、区別のために付けた印を除く。`Node#$A` は `A.Node`、ローカルクラスの `Node#12` は `Node` にする
pub(crate) fn displayed(message: &str) -> String {
    let is_name = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    let mut out = String::new();
    let mut rest = message;
    while let Some(i) = rest.find('#') {
        let (before, mark) = (&rest[..i], &rest[i + 1..]);
        let name = &before[before.rfind(|c| !is_name(c)).map_or(0, |p| p + before[p..].chars().next().map_or(1, char::len_utf8))..];
        let end = match mark.chars().next() {
            Some('$') => mark.find(|c| !is_name(c)).unwrap_or(mark.len()),
            Some('0'..='9') => mark.find(|c: char| !c.is_ascii_digit()).unwrap_or(mark.len()),
            _ => 0,
        };
        if name.is_empty() || end == 0 {
            out.push_str(&rest[..=i]);
        } else if let Some(outer) = mark[..end].strip_prefix('$') {
            out.push_str(&before[..before.len() - name.len()]);
            out.push_str(&format!("{}.{name}", outer.replace('$', ".")));
        } else {
            out.push_str(before);
        }
        rest = &mark[end..];
    }
    out + rest
}

fn ident(tokens: &[Token], i: usize) -> Option<&str> {
    match &tokens.get(i)?.kind {
        TokenKind::Ident(name) => Some(name),
        _ => None,
    }
}

/// `i` 番目が型の宣言（`class` など）なら、その名前
fn declared_name(tokens: &[Token], i: usize) -> Option<&str> {
    let follows = |kind: TokenKind| i > 0 && tokens[i - 1].kind == kind;
    let is_declaration = match tokens[i].kind {
        TokenKind::KwClass | TokenKind::KwEnum => !follows(TokenKind::Dot),
        TokenKind::KwInterface => !follows(TokenKind::At),
        TokenKind::KwRecord => {
            matches!(tokens.get(i + 2).map(|t| &t.kind), Some(TokenKind::LParen | TokenKind::Lt))
        }
        _ => false,
    };
    ident(tokens, i + 1).filter(|_| is_declaration)
}

/// `i` 番目が型の宣言なら、その型。メソッドの中のものは除く
fn declared_path(tokens: &[Token], i: usize, stack: &[Block]) -> Option<Path> {
    let name = declared_name(tokens, i)?.to_string();
    match stack.last() {
        None => Some(vec![name]),
        Some(Block::Type(outer)) => Some([outer.as_slice(), &[name]].concat()),
        Some(Block::Code(_)) => None,
    }
}

/// 型の名前から本体の `{` までの、`extends` と `implements` に書かれた型
fn supertypes(header: &[Token]) -> Vec<Path> {
    let mut found: Vec<Path> = Vec::new();
    let (mut angles, mut parens, mut in_list) = (0i32, 0i32, false);
    for (i, token) in header.iter().enumerate() {
        match &token.kind {
            TokenKind::LBrace => break,
            TokenKind::Lt => angles += 1,
            TokenKind::Gt => angles -= 1,
            TokenKind::LParen => parens += 1,
            TokenKind::RParen => parens -= 1,
            TokenKind::KwExtends | TokenKind::KwImplements if angles == 0 => in_list = true,
            TokenKind::KwPermits => in_list = false,
            TokenKind::Ident(name) if in_list && angles == 0 && parens == 0 => match found.last_mut() {
                Some(path) if header[i - 1].kind == TokenKind::Dot => path.push(name.clone()),
                _ => found.push(vec![name.clone()]),
            },
            _ => {}
        }
    }
    found
}

/// トークンを順に見て、その場所を囲む型とブロックを渡す
fn walk(tokens: &[Token], mut visit: impl FnMut(usize, &[Block])) {
    let mut stack: Vec<Block> = Vec::new();
    let mut pending = None;
    // record の `(…)` の中からは、その record の内側の型が見える
    let (mut header_start, mut header_end) = (0, 0);
    for i in 0..tokens.len() {
        if let Some(name) = declared_name(tokens, i) {
            pending = Some(match declared_path(tokens, i, &stack) {
                Some(path) => Block::Type(path),
                None => Block::Code(Code { parents: supertypes(&tokens[i + 1..]), ..Code::default() }),
            });
            if let Some(Block::Code(code)) = stack.last_mut() {
                code.locals.insert(name.to_string());
            }
            if tokens[i].kind == TokenKind::KwRecord {
                header_start = i;
                header_end = i + tokens[i..].iter().position(|t| matches!(t.kind, TokenKind::LBrace | TokenKind::KwImplements)).unwrap_or(0);
            }
        }
        let is_header = (header_start + 1..header_end).contains(&i);
        stack.extend(pending.take_if(|_| is_header));
        visit(i, &stack);
        if is_header {
            pending = stack.pop();
        }
        match tokens[i].kind {
            TokenKind::LBrace => stack.push(pending.take().unwrap_or_else(|| {
                Block::Code(Code { parents: anonymous_parent(tokens, i).into_iter().collect(), ..Code::default() })
            })),
            TokenKind::RBrace => {
                stack.pop();
            }
            _ => {}
        }
    }
}

/// `{` が `new Outer<…>(…) {` のような匿名クラスの始まりなら、その親
fn anonymous_parent(tokens: &[Token], brace: usize) -> Option<Path> {
    // `end` の閉じかっこに対応する、開きかっこの位置
    let opening = |end: usize, open: TokenKind, close: TokenKind| {
        let mut depth = 0usize;
        (0..=end).rev().find(|&i| {
            if tokens[i].kind == close {
                depth += 1;
            } else if tokens[i].kind == open {
                depth = depth.saturating_sub(1);
            }
            depth == 0
        })
    };
    let last = brace.checked_sub(1).filter(|&i| tokens[i].kind == TokenKind::RParen)?;
    let mut end = opening(last, TokenKind::LParen, TokenKind::RParen)?.checked_sub(1)?;
    if tokens[end].kind == TokenKind::Gt {
        end = opening(end, TokenKind::Lt, TokenKind::Gt)?.checked_sub(1)?;
    }
    let mut path = vec![ident(tokens, end)?.to_string()];
    while end > 1 && tokens[end - 1].kind == TokenKind::Dot {
        end -= 2;
        path.insert(0, ident(tokens, end)?.to_string());
    }
    (end > 0 && tokens[end - 1].kind == TokenKind::KwNew).then_some(path)
}

/// `class Box<Item>` や `<Item> void add(Item item)` で宣言された型パラメータの名前
fn type_params(tokens: &[Token]) -> HashSet<&str> {
    let mut names = HashSet::new();
    for (i, _) in tokens.iter().enumerate().filter(|(_, t)| t.kind == TokenKind::Lt) {
        let after_name = i > 1 && declared_name(tokens, i - 2).is_some();
        let is_declaration = i == 0 || after_name || ident(tokens, i - 1).is_none();
        if !is_declaration {
            continue;
        }
        let mut depth = 0usize;
        for k in i..tokens.len() {
            match tokens[k].kind {
                TokenKind::Lt => depth += 1,
                TokenKind::Gt if depth <= 1 => break,
                TokenKind::Gt => depth -= 1,
                TokenKind::LParen | TokenKind::LBrace | TokenKind::Semicolon => break,
                _ => {}
            }
            if depth == 1 && matches!(tokens[k].kind, TokenKind::Lt | TokenKind::Comma) {
                names.extend(ident(tokens, k + 1));
            }
        }
    }
    names
}
