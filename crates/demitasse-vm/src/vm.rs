use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use demitasse_core::bytecode::{ArrayBase, ArrayType, 
    BuiltinId, BytecodeProgram, Constant, OpCode, TypeTag, NO_DEFAULT_METHOD,
};
use demitasse_core::diagnostic::Diagnostic;
use demitasse_core::exceptions;
use demitasse_core::types::{qualified_name, BuiltinClass, ElemType};

use crate::stdlib_stream::{LazyStream, StreamNumber, StreamOp, StreamSource};
use crate::value::{ClosureValue, NativeValue, Source, Value};

/// `computeIfAbsent` や `forEach` などに渡した関数の中から、さらに同じように呼び出せる深さ。
/// この呼び出しは Rust のスタックを使うので、あふれて Wasm ごと止まる前に `StackOverflowError` にする。
/// Wasm では JavaScript エンジンのスタックも使い、約600段であふれるので、余裕を見て小さくする
const MAX_CLOSURE_DEPTH: usize = if cfg!(target_arch = "wasm32") { 400 } else { 1000 };

/// `call_closure_sync` の入れ子がこの深さになったら、`is_restartable` な命令は
/// Rust のスタックを使わない方法（`PendingCall`）で関数を呼ぶ
const PENDING_CALL_DEPTH: usize = 100;

/// `PendingCall` を重ねられる深さ
const MAX_PENDING_CALLS: usize = 10_000;

/// 1つの命令で覚えておく戻り値の数。やり直しの手間は個数の2乗で増えるので、超えた分は普通に呼ぶ
const MAX_RECORDED_CALLS: usize = 1_000;

#[derive(Debug, Clone, Copy)]
pub struct VmConfig {
    /// 無限ループ防止のための最大命令実行数
    pub max_steps: u64,
    /// 無限再帰防止のための最大コールスタック深さ
    pub max_call_depth: usize,
    /// 最大オペランドスタック深さ
    pub max_stack_size: usize,
    /// 配列の最大要素数
    pub max_array_length: usize,
    /// 標準出力・標準エラー出力の合計最大バイト数（UTF-8）
    pub max_output_bytes: usize,
    /// Math.random() 用の初期シード値（0 の場合はデフォルトシード）
    pub rng_seed: u64,
}

impl Default for VmConfig {
    fn default() -> Self {
        Self {
            max_steps: 1_000_000,
            max_call_depth: 8_192,
            max_stack_size: 1_048_576,
            max_array_length: 10_000_000,
            max_output_bytes: 16 * 1024 * 1024,
            rng_seed: 0x9E37_79B9_7F4A_7C15,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VmOutcome {
    Finished { steps: u64, exit_code: i32 },
    WaitingForInput { prompt: Option<String> },
    RuntimeError(Diagnostic),
}

/// 入力元から読んだ結果
enum Fill {
    More,
    End,
    /// 対話中の入力を待つ
    Wait,
}

/// 1回に入力元から読むバイト数（JDK の `InputStreamReader` と同じ）
const READ_SIZE: usize = 8192;
/// `Scanner` が、1回に `Reader` から読む文字数
const SCANNER_SIZE: usize = 1024;

/// 並べ替えに使う、1つ目が2つ目より前に来るかの比較
type IsLess<'a> = dyn FnMut(&mut Vm, &Value, &Value) -> Result<bool, VmOutcome> + 'a;

/// `andThen` や `negate`、`Comparator.comparing` などで、ほかの関数を組み合わせた関数か
fn is_combined(value: &Value) -> bool {
    matches!(value, Value::Closure(f) if !matches!(**f, ClosureValue::Function { .. } | ClosureValue::Method { .. }))
}

#[derive(Debug, Clone)]
struct CallFrame {
    func_id: u16,
    ip: usize,
    locals: Vec<Value>,
}

#[derive(Debug, Clone)]
struct ExceptionHandler {
    frame_depth: usize,
    stack_depth: usize,
    catch_ip: usize,
    exception_type: String,
    group_id: u32,
}

/// 渡された関数の戻り値を待っている、標準ライブラリの命令。
///
/// `forEach` などが関数を呼ぶたびに Rust のスタックを使うと、深い再帰であふれる。
/// そこで、関数を呼ぶところで命令を中断して普通のメソッドと同じように実行し、戻り値が得られたら、
/// それまでの戻り値（`recorded`）を使って命令を最初からやり直す
struct PendingCall {
    op: OpCode,
    line: u32,
    /// 命令を実行していたときの、フレームの深さ
    frame_depth: usize,
    /// 命令の引数を除いた、スタックの深さ
    stack_depth: usize,
    args: Vec<Value>,
    recorded: Vec<Value>,
}

/// 実行中の、やり直せる命令の状態
struct Restart {
    recorded: Vec<Value>,
    /// 次に使う `recorded` の位置
    position: usize,
    /// 中断して呼ぶことにした関数と引数
    suspended: Option<(ClosureValue, Vec<Value>)>,
}

pub struct Vm {
    pub(crate) program: Rc<BytecodeProgram>,
    config: VmConfig,
    stack: Vec<Value>,
    globals: Vec<Value>,
    frames: Vec<CallFrame>,
    free_locals: Vec<Vec<Value>>,
    handlers: Vec<ExceptionHandler>,
    next_handler_group: u32,
    steps: u64,
    output: String,
    stderr: String,
    total_output_bytes: usize,
    stdin_buffer: Option<String>,
    /// `Thread.sleep` で進めた時間（ミリ秒）。実際には待たず、時計だけを進める
    pub(crate) slept_millis: i64,
    stdin_pos: usize,
    waiting_for_input: bool,
    /// `Scanner` などが入力を待っているか。`false` なら `IO.readln` が待っている
    stream_waits: bool,
    /// 対話中に渡されて、まだ読まれていない入力
    typed_input: Vec<u8>,
    /// 対話中に、入力の終わりが伝えられたか
    typed_eof: bool,
    /// `System.in` が閉じられたか
    pub(crate) stdin_closed: bool,
    /// `System.setIn` で変えた入力元
    pub(crate) replaced_input: Option<Value>,
    /// `IO.readln` が使う、先読みした入力
    line_reader: Option<Rc<RefCell<crate::value::StringReaderState>>>,
    pub(crate) standard_streams: [Rc<crate::stdlib_output::Output>; 2],
    /// `System.setOut` と `System.setErr` で変えた出力先
    pub(crate) replaced_streams: [Option<Rc<crate::stdlib_output::Output>>; 2],
    /// `System.setOut(null)` と `System.setErr(null)` を呼んだか
    pub(crate) null_streams: [bool; 2],
    /// `System.out.write(65)` で書いて、まだ表示していないバイト
    pub(crate) pending_bytes: [Vec<u8>; 2],
    /// `System.out` と `System.err` が閉じられたか
    pub(crate) closed_streams: [bool; 2],
    finished: bool,
    rng_state: u64,
    /// 既定の地域（`Locale.getDefault()` の `toString()`）
    pub(crate) locale: String,
    intern_pool: HashMap<String, Rc<String>>,
    interned_constants: Vec<Value>,
    /// トップレベルのメソッドの `this`
    compact_this: Option<Value>,
    /// ビューになっているリスト
    pub(crate) list_views: HashMap<usize, Rc<crate::views::ListView>>,
    /// `list_views` がこの数になったら、使われなくなったものを捨てる
    pub(crate) list_views_limit: usize,
    /// ビューの元になっているリストの版。変更するたびに増える
    pub(crate) list_versions: HashMap<usize, u64>,
    initialized_classes: Vec<bool>,
    /// 実行中の `call_closure_sync` を呼んだ時点の、フレームの深さ
    sync_bases: Vec<usize>,
    /// 例外の catch が `call_closure_sync` の外側にあり、そこまで戻っている途中なら true
    unwinding: bool,
    pending_calls: Vec<PendingCall>,
    restart: Option<Restart>,
    /// 実行中の `values_equal_vm` の入れ子の深さ
    pub(crate) nested_comparisons: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ListMutability {
    FixedSize,
    /// `Collections.unmodifiableList` など
    Immutable,
    /// `List.of`
    ListOf,
    /// `Stream.toList` など、配列をもとにした変更できないリスト
    Snapshot,
    /// `java.util.Stack`（末尾が先頭要素になる）
    Stack,
    /// `java.util.ArrayDeque`（null を入れられない）
    Deque,
}

impl ListMutability {
    fn is_immutable(self) -> bool {
        matches!(self, Self::Immutable | Self::ListOf | Self::Snapshot)
    }
}

/// `HashSet` などのほかの、`getClass()` で見える Set のクラス
fn set_class(set: &crate::hash_table::JavaHashSet) -> Option<&'static str> {
    set.label.0.or_else(|| set.view_class()).or(match set.len() {
        _ if !(set.immutable && set.rejects_null) => None,
        1 | 2 => Some("java.util.ImmutableCollections$Set12"),
        _ => Some("java.util.ImmutableCollections$SetN"),
    })
}

fn map_class(map: &crate::hash_table::JavaHashMap) -> Option<&'static str> {
    map.label.0.or(match map.len() {
        _ if !(map.immutable && map.rejects_null) => None,
        1 => Some("java.util.ImmutableCollections$Map1"),
        _ => Some("java.util.ImmutableCollections$MapN"),
    })
}

impl Vm {
    pub fn new(program: BytecodeProgram, config: VmConfig) -> Self {
        let entry = program.entry_function;
        let entry_locals = program.functions[entry as usize].local_count as usize;
        let mut frames = vec![CallFrame {
            func_id: entry,
            ip: 0,
            locals: vec![Value::Null; entry_locals],
        }];
        // Push <clinit> on top of main so it runs first and returns into main
        if let Some(init_id) = program.init_function {
            let init_locals = program.functions[init_id as usize].local_count as usize;
            frames.push(CallFrame {
                func_id: init_id,
                ip: 0,
                locals: vec![Value::Null; init_locals],
            });
        }
        let global_count = program.global_count as usize;
        let seed = if config.rng_seed == 0 {
            0x9E37_79B9_7F4A_7C15
        } else {
            config.rng_seed
        };
        let mut intern_pool: HashMap<String, Rc<String>> = HashMap::new();
        let interned_constants: Vec<Value> = program
            .constants
            .iter()
            .map(|c| match c {
                Constant::Int(n) => Value::Int(*n),
                Constant::Long(n) => Value::Long(*n),
                Constant::Float(f) => Value::Float(*f),
                Constant::Double(d) => Value::Double(*d),
                Constant::String(s) => {
                    let rc = intern_pool
                        .entry(s.clone())
                        .or_insert_with(|| Rc::new(s.clone()))
                        .clone();
                    Value::Str(rc)
                }
            })
            .collect();
        let class_count = program.classes.len();
        let mut globals = vec![Value::Null; global_count];
        for &(slot, elem) in &program.primitive_globals {
            globals[slot as usize] = default_value_for(elem);
        }
        Self {
            program: Rc::new(program),
            config,
            stack: Vec::with_capacity(64),
            globals,
            frames,
            free_locals: Vec::with_capacity(16),
            handlers: Vec::new(),
            next_handler_group: 1,
            steps: 0,
            output: String::new(),
            stderr: String::new(),
            total_output_bytes: 0,
            stdin_buffer: None,
            slept_millis: 0,
            stdin_pos: 0,
            waiting_for_input: false,
            stream_waits: false,
            typed_input: Vec::new(),
            typed_eof: false,
            stdin_closed: false,
            replaced_input: None,
            line_reader: None,
            standard_streams: crate::stdlib_output::standard_streams(),
            replaced_streams: [None, None],
            null_streams: [false; 2],
            pending_bytes: Default::default(),
            closed_streams: [false; 2],
            finished: false,
            rng_state: seed,
            intern_pool,
            interned_constants,
            compact_this: None,
            list_views: HashMap::new(),
            list_views_limit: 64,
            list_versions: HashMap::new(),
            initialized_classes: vec![false; class_count],
            sync_bases: Vec::new(),
            unwinding: false,
            locale: crate::locale::DEFAULT_LOCALE.to_string(),
            pending_calls: Vec::new(),
            restart: None,
            nested_comparisons: 0,
        }
    }

    /// `subList` や `reversed` の結果が変更できるかどうかは、元のリストと同じ
    pub(crate) fn copy_list_mutability(&mut self, source: &Rc<crate::value::Fields>, view: &Rc<crate::value::Fields>) {
        view.list_kind.set(source.list_kind.get());
    }

    /// 要素の数が変わったことを、反復中の検査のために数える
    pub(crate) fn note_structural_change(&mut self, rc: &Rc<crate::value::Fields>) {
        rc.mod_count.set(rc.mod_count.get().wrapping_add(1));
    }

    fn ensure_class_initialized(&mut self, cid: u16, line: u32) -> Option<VmOutcome> {
        let idx = cid as usize;
        if idx < self.initialized_classes.len() && !self.initialized_classes[idx] {
            self.initialized_classes[idx] = true;
            // JLS 12.4.1: 親クラスを先に初期化する
            if let Some(parent) = self.program.classes[idx].parent {
                if let Some(err) = self.ensure_class_initialized(parent, line) {
                    return Some(err);
                }
            }
            if let Some(fid) = self.program.classes[idx].clinit_func_id {
                let closure = ClosureValue::Function {
                    func_id: fid,
                    captures: Vec::new(),
                };
                if let Err(e) = self.call_closure_sync(&closure, Vec::new(), line) {
                    return Some(e);
                }
            }
        }
        None
    }

    pub(crate) fn mark_list_mutable(&mut self, rc: &Rc<crate::value::Fields>) {
        rc.list_kind.set(None);
    }

    pub(crate) fn list_kind(&self, rc: &Rc<crate::value::Fields>) -> Option<ListMutability> {
        rc.list_kind.get()
    }

    /// スタックの上から `below` 個下の値が、`ArrayDeque` か（添字の `remove` がない）
    fn is_deque_at(&self, below: usize) -> bool {
        let value = self.stack.len().checked_sub(below + 1).and_then(|i| self.stack.get(i));
        matches!(value, Some(Value::List(rc)) if rc.list_kind.get() == Some(ListMutability::Deque))
    }

    pub(crate) fn is_stack(&self, rc: &Rc<crate::value::Fields>) -> bool {
        rc.list_kind.get() == Some(ListMutability::Stack)
    }

    fn iterator_mod_count(&self, state: &crate::value::IteratorState) -> u64 {
        match &state.source_set {
            Some(set) => set.borrow().current_mod_count(),
            None => self.current_list_mod_count(&state.backing),
        }
    }

    /// たどっている途中で、コレクションの要素が追加・削除されていないかを調べる
    pub(crate) fn check_iterator(&mut self, it: &Rc<RefCell<crate::value::IteratorState>>, line: u32) -> Result<(), VmOutcome> {
        let state = it.borrow();
        if self.iterator_mod_count(&state) == state.expected_mod_count {
            return Ok(());
        }
        drop(state);
        Err(self.raise_and_stop(
            "ConcurrentModificationException",
            None,
            "イテレータでたどっている途中で、コレクションの要素が追加・削除されました（ConcurrentModificationException）".to_string(),
            line,
        ))
    }

    /// イテレータ自身の `remove()` や `add()` による変更は、許される
    pub(crate) fn accept_iterator_edit(&mut self, it: &Rc<RefCell<crate::value::IteratorState>>) {
        let list = Some(it.borrow().backing.clone()).filter(|_| it.borrow().source_set.is_none());
        if let Some(list) = list {
            self.note_structural_change(&list);
        }
        let count = self.iterator_mod_count(&it.borrow());
        it.borrow_mut().expected_mod_count = count;
    }

    pub(crate) fn current_list_mod_count(&self, rc: &Rc<crate::value::Fields>) -> u64 {
        match rc.backing_set.get() {
            Some(set) => set.borrow().current_mod_count(),
            None => u64::from(rc.mod_count.get()),
        }
    }

    pub(crate) fn mark_list_mutability(
        &mut self,
        rc: &Rc<crate::value::Fields>,
        m: ListMutability,
    ) {
        rc.list_kind.set(Some(m));
    }

    pub(crate) fn check_list_resizable(
        &mut self,
        rc: &Rc<crate::value::Fields>,
        line: u32,
    ) -> Result<(), Option<VmOutcome>> {
        if rc.list_kind.get().is_some_and(|m| m.is_immutable() || m == ListMutability::FixedSize)
        {
            return Err(self.raise_exception_jdk(
                "UnsupportedOperationException",
                None,
                "変更できないリストに対して要素の追加・削除はできません（UnsupportedOperationException）".to_string(),
                line,
            ));
        }
        Ok(())
    }

    /// 要素を追加・削除できるリストかを調べ、変更した回数を数える
    pub(crate) fn check_list_structural_edit(
        &mut self,
        rc: &Rc<crate::value::Fields>,
        line: u32,
    ) -> Result<(), Option<VmOutcome>> {
        self.check_list_resizable(rc, line)?;
        self.note_structural_change(rc);
        Ok(())
    }

    pub(crate) fn check_list_element_edit(
        &mut self,
        rc: &Rc<crate::value::Fields>,
        line: u32,
    ) -> Result<(), Option<VmOutcome>> {
        if rc.list_kind.get().is_some_and(|m| m.is_immutable()) {
            return Err(self.raise_exception_jdk(
                "UnsupportedOperationException",
                None,
                "不変リストの要素は変更できません（UnsupportedOperationException）".to_string(),
                line,
            ));
        }
        Ok(())
    }

    /// Java `String.intern()` と同様に、同じ内容の文字列に対して同一の `Rc<String>` を返す
    pub(crate) fn intern_string(&mut self, s: &str) -> Rc<String> {
        if let Some(rc) = self.intern_pool.get(s) {
            return rc.clone();
        }
        let rc = Rc::new(s.to_string());
        self.intern_pool.insert(s.to_string(), rc.clone());
        rc
    }

    pub fn steps(&self) -> u64 {
        self.steps
    }

    pub fn set_limits(
        &mut self,
        max_steps: Option<u64>,
        max_call_depth: Option<usize>,
        max_array_length: Option<usize>,
        max_output_bytes: Option<usize>,
    ) {
        if let Some(s) = max_steps {
            self.config.max_steps = s;
        }
        if let Some(d) = max_call_depth {
            self.config.max_call_depth = d;
            self.config.max_stack_size = self.config.max_stack_size.max(d.saturating_mul(4));
        }
        if let Some(a) = max_array_length {
            self.config.max_array_length = a;
        }
        if let Some(o) = max_output_bytes {
            self.config.max_output_bytes = o;
        }
    }

    /// 既定の地域を、`ja-JP` や `en_US` のような文字列で変更する。地域として読めなければ、変更せずに false を返す
    pub fn set_locale(&mut self, tag: &str) -> bool {
        let locale = crate::locale::parse_locale(tag);
        let is_valid = locale.is_some();
        self.locale = locale.unwrap_or_else(|| std::mem::take(&mut self.locale));
        is_valid
    }

    pub fn set_max_output_bytes(&mut self, max_output_bytes: usize) {
        self.config.max_output_bytes = max_output_bytes;
    }

    pub(crate) fn append_output(&mut self, s: &str, to_stderr: bool, line: u32) -> Option<VmOutcome> {
        if self.null_streams[usize::from(to_stderr)] {
            let field = if to_stderr { "err" } else { "out" };
            let method = if s.ends_with('\n') { "println" } else { "print" };
            let message = format!("Cannot invoke \"java.io.PrintStream.{method}(String)\" because \"java.lang.System.{field}\" is null");
            let shown = format!("System.{field} が null です（NullPointerException）");
            return self.raise_exception_jdk("NullPointerException", Some(message), shown, line);
        }
        match self.replaced_streams[usize::from(to_stderr)].clone() {
            Some(output) => self.print_to(&output, s, line).err(),
            None => self.append_standard(s, to_stderr, line),
        }
    }

    /// 元の標準出力か標準エラー出力に書く
    pub(crate) fn append_standard(&mut self, s: &str, to_stderr: bool, line: u32) -> Option<VmOutcome> {
        if self.closed_streams[usize::from(to_stderr)] {
            return None;
        }
        let pending = &mut self.pending_bytes[usize::from(to_stderr)];
        if !pending.is_empty() {
            let text = String::from_utf8_lossy(&std::mem::take(pending)).into_owned() + s;
            return self.append_standard(&text, to_stderr, line);
        }
        let limit = self.config.max_output_bytes;
        if self.total_output_bytes.saturating_add(s.len()) > limit {
            let remain = limit.saturating_sub(self.total_output_bytes);
            let mut cut = remain.min(s.len());
            while cut > 0 && !s.is_char_boundary(cut) {
                cut -= 1;
            }
            if cut > 0 {
                if to_stderr {
                    self.stderr.push_str(&s[..cut]);
                } else {
                    self.output.push_str(&s[..cut]);
                }
                self.total_output_bytes += cut;
            }
            self.finished = true;
            return Some(VmOutcome::RuntimeError(
                Diagnostic::runtime(
                    format!("出力サイズが上限（{} バイト）を超えました", limit),
                    line,
                )
                .with_exception("OutputLimitExceeded"),
            ));
        }
        if to_stderr {
            self.stderr.push_str(s);
        } else {
            self.output.push_str(s);
        }
        self.total_output_bytes += s.len();
        None
    }

    /// 溜まった標準出力を取り出す（内部バッファはクリアされる）
    pub fn take_output(&mut self) -> String {
        std::mem::take(&mut self.output)
    }

    /// 溜まった標準エラー出力を取り出す（内部バッファはクリアされる）
    pub fn take_stderr(&mut self) -> String {
        std::mem::take(&mut self.stderr)
    }

    /// 出力バッファを参照する
    pub fn output(&self) -> &str {
        &self.output
    }

    /// 標準エラー出力バッファを参照する
    pub fn stderr(&self) -> &str {
        &self.stderr
    }

    /// 標準入力全体を一括設定する（採点・バッチ実行用）
    pub fn set_stdin(&mut self, input: String) {
        self.stdin_buffer = Some(input);
        self.stdin_pos = 0;
    }

    /// 例外が `catch` に渡されたかを、呼び出しの前後で比べるための数
    pub(crate) fn handler_count(&self) -> usize {
        self.handlers.len()
    }

    /// `name` を実行する前に、足りない入力を読み込む。対話中の入力を待つ必要があれば `true`
    fn must_wait_for_input(&mut self, name: &str, start: usize) -> bool {
        let Some(Value::Native(receiver)) = self.stack.get(start) else { return false };
        match receiver {
            NativeValue::StdIn | NativeValue::Scanner(_) | NativeValue::BufferedReader(_) | NativeValue::StringReader(_) => {
                let receiver = receiver.clone();
                self.prepare_input(name, &receiver)
            }
            _ => false,
        }
    }

    fn prepare_input(&mut self, name: &str, receiver: &NativeValue) -> bool {
        let Some((class, method)) = name.split_once("::") else { return false };
        match receiver {
            NativeValue::StdIn if class == "InputStream" => {
                let short = match method {
                    "read" | "skip" => self.typed_input.is_empty(),
                    "readAllBytes" | "readNBytes" => true, // 入力の終わりまで読む
                    _ => false,
                };
                short && self.waits_for_typing()
            }
            NativeValue::Scanner(rc) if class == "Scanner" => {
                while crate::stdlib_util_extra::scanner_needs_input(&rc.borrow(), method) {
                    match self.fill_scanner(rc) {
                        Fill::More => {}
                        Fill::End => return false,
                        Fill::Wait => return true,
                    }
                }
                false
            }
            NativeValue::BufferedReader(rc) | NativeValue::StringReader(rc)
                if matches!(class, "BufferedReader" | "StringReader" | "InputStreamReader" | "Reader") =>
            {
                loop {
                    let st = rc.borrow();
                    let short = match method {
                        "read" | "skip" => st.pos >= st.chars.len(),
                        "readLine" => !st.chars[st.pos..].contains(&u16::from(b'\n')),
                        "lines" | "readAllLines" | "readAllAsString" => true, // 入力の終わりまで読む
                        _ => false,
                    };
                    if !short || st.closed {
                        return false;
                    }
                    drop(st);
                    match self.fill_reader(rc) {
                        Fill::More => {}
                        Fill::End => return false,
                        Fill::Wait => return true,
                    }
                }
            }
            _ => false,
        }
    }

    /// 対話中で、次の入力を待つ必要があるか
    fn waits_for_typing(&self) -> bool {
        self.stdin_buffer.is_none() && !self.typed_eof && !self.stdin_closed
    }

    /// JDK と同じく、1回に 8192 バイトまで先に読む。先に読んだ分は、ほかの `Scanner` などからは読めない
    fn fill_reader(&mut self, rc: &Rc<RefCell<crate::value::StringReaderState>>) -> Fill {
        let source = rc.borrow().source.clone();
        let bytes = match &source {
            None | Some(Source::Reader(_)) => return Fill::End,
            Some(Source::Bytes(input)) => {
                let mut input = input.borrow_mut();
                let end = input.bytes.len().min(input.pos + READ_SIZE);
                let start = std::mem::replace(&mut input.pos, end);
                input.bytes[start..end].to_vec()
            }
            Some(Source::StdIn) if self.stdin_closed => {
                rc.borrow_mut().closed = true;
                return Fill::End;
            }
            Some(Source::StdIn) => {
                let bytes = self.take_stdin(READ_SIZE);
                if bytes.is_empty() && self.waits_for_typing() {
                    return Fill::Wait;
                }
                bytes
            }
        };
        let mut st = rc.borrow_mut();
        let mut text = st.decoder.decode(&bytes, bytes.is_empty());
        // `BufferedReader` は、8192 文字になるまで続けて読む
        while st.buffers && !text.is_empty() && text.encode_utf16().count() < READ_SIZE {
            let more = match &source {
                Some(Source::StdIn) => self.take_stdin(READ_SIZE),
                _ => break,
            };
            if more.is_empty() {
                break;
            }
            text += &st.decoder.decode(&more, false);
        }
        if bytes.is_empty() && text.is_empty() {
            return Fill::End;
        }
        // 読み終わった分は捨てる
        let used = st.mark.unwrap_or(st.pos).min(st.pos);
        st.chars.drain(..used);
        st.pos -= used;
        st.mark = st.mark.map(|m| m - used);
        st.chars.extend(text.encode_utf16());
        Fill::More
    }

    fn fill_scanner(&mut self, rc: &Rc<RefCell<crate::value::ScannerState>>) -> Fill {
        let source = rc.borrow().source.clone();
        let text = match source {
            None => return Fill::End,
            Some(Source::Reader(reader)) => {
                if reader.borrow().closed {
                    return Fill::End;
                }
                let is_empty = reader.borrow().pos >= reader.borrow().chars.len();
                if is_empty {
                    match self.fill_reader(&reader) {
                        Fill::More => {}
                        other => return other,
                    }
                }
                let mut st = reader.borrow_mut();
                let start = st.pos;
                let mut end = st.chars.len().min(start + SCANNER_SIZE);
                // 2つで1文字の途中では切らない
                if end < st.chars.len() && matches!(st.chars[end - 1], 0xd800..=0xdbff) {
                    end += 1;
                }
                st.pos = end;
                String::from_utf16_lossy(&st.chars[start..end])
            }
            Some(Source::StdIn) if self.stdin_closed => return Fill::End,
            Some(source) => {
                let bytes = match &source {
                    Source::Bytes(input) => {
                        let mut input = input.borrow_mut();
                        let end = input.bytes.len().min(input.pos + READ_SIZE);
                        let start = std::mem::replace(&mut input.pos, end);
                        input.bytes[start..end].to_vec()
                    }
                    _ => self.take_stdin(READ_SIZE),
                };
                if bytes.is_empty() && matches!(source, Source::StdIn) && self.waits_for_typing() {
                    return Fill::Wait;
                }
                let text = rc.borrow_mut().decoder.decode(&bytes, bytes.is_empty());
                if bytes.is_empty() && text.is_empty() {
                    return Fill::End;
                }
                text
            }
        };
        let mut st = rc.borrow_mut();
        let used = std::mem::take(&mut st.pos);
        st.text.drain(..used);
        st.text.push_str(&text);
        Fill::More
    }

    /// `System.in` から、`count` バイトまで取り出す
    pub(crate) fn take_stdin(&mut self, count: usize) -> Vec<u8> {
        match &self.stdin_buffer {
            Some(text) => {
                let end = text.len().min(self.stdin_pos.saturating_add(count));
                let start = std::mem::replace(&mut self.stdin_pos, end);
                text.as_bytes()[start..end].to_vec()
            }
            None => {
                let end = self.typed_input.len().min(count);
                self.typed_input.drain(..end).collect()
            }
        }
    }

    /// 包んでいる入力元も閉じる
    pub(crate) fn close_source(&mut self, source: Option<Source>) {
        match source {
            Some(Source::StdIn) => self.stdin_closed = true,
            Some(Source::Reader(reader)) => {
                let inner = {
                    let mut st = reader.borrow_mut();
                    st.closed = true;
                    st.source.clone()
                };
                self.close_source(inner);
            }
            _ => {}
        }
    }

    /// `IO.readln` で読む行。`Err(None)` なら、対話中の入力を待つ
    fn next_input_line(&mut self, line: u32) -> Result<Value, Option<VmOutcome>> {
        let reader = match &self.line_reader {
            Some(reader) => reader.clone(),
            None => {
                let input = self.replaced_input.clone().unwrap_or(Value::Native(NativeValue::StdIn));
                let Some(source) = crate::stdlib_io::source_of(&input) else {
                    return Err(Some(self.reject_null(&Value::Null, "System.in", line).err().unwrap_or(VmOutcome::WaitingForInput { prompt: None })));
                };
                let mut state = crate::value::StringReaderState::reading(source, Default::default());
                state.buffers = true;
                let reader = Rc::new(RefCell::new(state));
                self.line_reader = Some(reader.clone());
                reader
            }
        };
        let is_waiting = self.prepare_input("BufferedReader::readLine", &NativeValue::BufferedReader(reader.clone()));
        if is_waiting {
            return Err(None);
        }
        if reader.borrow().closed {
            reader.borrow_mut().closed = false; // 次に読んだときも、同じ例外にする
            let shown = "System.in は閉じられています（IOError）".to_string();
            let message = Some("java.io.IOException: Stream closed".to_string());
            return Err(Some(self.raise_and_stop("IOError", message, shown, line)));
        }
        let text = crate::stdlib_io::next_line(&mut reader.borrow_mut());
        Ok(text.map_or(Value::Null, Value::str))
    }

    /// 入力待ちで止まれない場所（ライブラリの中から呼ばれたラムダ式など）でのエラー
    fn cannot_wait_here(&mut self, line: u32) -> VmOutcome {
        self.finished = true;
        VmOutcome::RuntimeError(
            Diagnostic::runtime(
                "Stream や forEach に渡したラムダ式の中では、対話入力を待てません。先に for 文などで変数に読み込んでください",
                line,
            )
            .with_exception("UnsupportedOperationException"),
        )
    }

    /// 一括で渡された入力が、どこかまで読まれているか
    pub(crate) fn has_read_stdin(&self) -> bool {
        self.stdin_buffer.is_some() && self.stdin_pos > 0
    }

    /// `System.in` で、まだ読まれていないバイト数
    pub(crate) fn waiting_bytes(&self) -> usize {
        self.stdin_buffer.as_ref().map_or(self.typed_input.len(), |text| text.len().saturating_sub(self.stdin_pos))
    }

    /// 入力待ち状態からユーザー入力を渡して再開する（末尾の CR/LF は自動除去）
    pub fn provide_input(&mut self, mut line: String) {
        if line.ends_with('\n') {
            line.pop();
        }
        if line.ends_with('\r') {
            line.pop();
        }
        if self.waiting_for_input {
            self.waiting_for_input = false;
            line.push('\n');
            if std::mem::take(&mut self.stream_waits) {
                self.typed_input.extend(line.bytes());
            } else {
                line.pop();
                self.stack.push(Value::str(line));
            }
        }
    }

    /// 入力待ち状態に対して EOF（入力終了）を伝えて再開する（IO.readln() は null を返す）
    pub fn provide_eof(&mut self) {
        if self.waiting_for_input {
            self.waiting_for_input = false;
            if std::mem::take(&mut self.stream_waits) {
                self.typed_eof = true;
            } else {
                self.stack.push(Value::Null);
            }
        }
    }

    #[inline]
    fn alloc_locals(&mut self, local_count: usize) -> Vec<Value> {
        let mut locals = self.free_locals.pop().unwrap_or_default();
        locals.clear();
        locals.resize(local_count, Value::Null);
        locals
    }

    #[inline]
    fn pop_frame(&mut self) {
        if let Some(frame) = self.frames.pop() {
            if self.free_locals.len() < 64 {
                self.free_locals.push(frame.locals);
            }
        }
    }

    /// 実行しているメソッドを呼んだ行を、内側から順に返す
    fn caller_lines(&self) -> impl Iterator<Item = u32> + '_ {
        self.frames.iter().rev().filter_map(|f| {
            let lines = &self.program.functions[usize::from(f.func_id)].lines;
            lines.get(f.ip.saturating_sub(1)).copied()
        })
    }

    /// 終了・入力待ち・実行時エラーのいずれかになるまで実行する
    pub fn run(&mut self) -> VmOutcome {
        match self.run_marked() {
            VmOutcome::RuntimeError(error) => VmOutcome::RuntimeError(error.resolve_file(&self.program.files, self.caller_lines())),
            outcome => outcome,
        }
    }

    /// 複数ファイルのとき、エラーの行番号にはファイルの番号が入っている
    fn run_marked(&mut self) -> VmOutcome {
        if self.finished {
            return VmOutcome::Finished {
                steps: self.steps,
                exit_code: 0,
            };
        }
        if self.waiting_for_input {
            return VmOutcome::WaitingForInput { prompt: None };
        }

        let max_steps = self.config.max_steps;
        let max_stack_size = self.config.max_stack_size;

        'outer: loop {
            if self.frames.is_empty() {
                self.finished = true;
                return VmOutcome::Finished {
                    steps: self.steps,
                    exit_code: 0,
                };
            }

            let frame_idx = self.frames.len() - 1;
            let func_id = self.frames[frame_idx].func_id as usize;
            let mut ip = self.frames[frame_idx].ip;
            let mut steps = self.steps;

            // Inner hot loop: borrows code, constants, locals, and stack directly without re-indexing `self.frames`.
            let slow_op: Option<(OpCode, usize)> = {
                let code = &self.program.functions[func_id].code;
                let interned_constants = &self.interned_constants;
                let locals = &mut self.frames[frame_idx].locals;
                let stack = &mut self.stack;

                loop {
                    if steps >= max_steps {
                        self.steps = steps;
                        self.frames[frame_idx].ip = ip;
                        let line = self.current_line();
                        self.finished = true;
                        return VmOutcome::RuntimeError(
                            Diagnostic::runtime(
                                format!(
                                    "実行ステップ数が上限（{}）を超えました。無限ループになっていませんか？",
                                    max_steps
                                ),
                                line,
                            )
                            .with_exception("StepLimitExceeded"),
                        );
                    }
                    if ip >= code.len() {
                        break None;
                    }
                    let op = code[ip];
                    let op_ip = ip;
                    ip += 1;
                    steps += 1;

                    match op {
                        OpCode::IncLocalInt(slot, delta) => {
                            if let Value::Int(ref mut n) = locals[slot as usize] {
                                *n = n.wrapping_add(delta);
                            } else {
                                if matches!(locals[slot as usize], Value::Null) {
                                    break Some((op, op_ip));
                                }
                                let cur = locals[slot as usize].as_int().unwrap_or(0);
                                locals[slot as usize] = Value::Int(cur.wrapping_add(delta));
                            }
                        }
                        OpCode::IncLocalLong(slot, delta) => {
                            if let Value::Long(ref mut n) = locals[slot as usize] {
                                *n = n.wrapping_add(delta as i64);
                            } else {
                                if matches!(locals[slot as usize], Value::Null) {
                                    break Some((op, op_ip));
                                }
                                let cur = locals[slot as usize].as_long().unwrap_or(0);
                                locals[slot as usize] = Value::Long(cur.wrapping_add(delta as i64));
                            }
                        }
                        OpCode::AddAssignLocalInt(slot) => {
                            let rhs = match stack.pop() {
                                Some(Value::Int(n)) => n,
                                Some(other) => other.as_int().unwrap_or(0),
                                None => 0,
                            };
                            if let Value::Int(ref mut n) = locals[slot as usize] {
                                *n = n.wrapping_add(rhs);
                            } else {
                                if matches!(locals[slot as usize], Value::Null) {
                                    stack.push(Value::Int(rhs));
                                    break Some((op, op_ip));
                                }
                                let cur = locals[slot as usize].as_int().unwrap_or(0);
                                locals[slot as usize] = Value::Int(cur.wrapping_add(rhs));
                            }
                        }
                        OpCode::AddAssignLocalLong(slot) => {
                            let rhs = match stack.pop() {
                                Some(Value::Long(n)) => n,
                                Some(other) => other.as_long().unwrap_or(0),
                                None => 0,
                            };
                            if let Value::Long(ref mut n) = locals[slot as usize] {
                                *n = n.wrapping_add(rhs);
                            } else {
                                if matches!(locals[slot as usize], Value::Null) {
                                    stack.push(Value::Long(rhs));
                                    break Some((op, op_ip));
                                }
                                let cur = locals[slot as usize].as_long().unwrap_or(0);
                                locals[slot as usize] = Value::Long(cur.wrapping_add(rhs));
                            }
                        }
                        OpCode::AddAssignLocalDouble(slot) => {
                            let rhs = match stack.pop() {
                                Some(Value::Double(d)) => d,
                                Some(other) => other.as_double().unwrap_or(0.0),
                                None => 0.0,
                            };
                            if let Value::Double(ref mut d) = locals[slot as usize] {
                                *d += rhs;
                            } else {
                                if matches!(locals[slot as usize], Value::Null) {
                                    stack.push(Value::Double(rhs));
                                    break Some((op, op_ip));
                                }
                                let cur = locals[slot as usize].as_double().unwrap_or(0.0);
                                locals[slot as usize] = Value::Double(cur + rhs);
                            }
                        }
                        OpCode::JumpIfGeLocalInt(a, b, offset) => {
                            let va = match locals[a as usize] {
                                Value::Int(n) => n,
                                ref other => other.as_int().unwrap_or(0),
                            };
                            let vb = match locals[b as usize] {
                                Value::Int(n) => n,
                                ref other => other.as_int().unwrap_or(0),
                            };
                            if va >= vb {
                                ip = (ip as isize + offset as isize) as usize;
                            }
                        }
                        OpCode::JumpIfGtLocalInt(a, b, offset) => {
                            let va = match locals[a as usize] {
                                Value::Int(n) => n,
                                ref other => other.as_int().unwrap_or(0),
                            };
                            let vb = match locals[b as usize] {
                                Value::Int(n) => n,
                                ref other => other.as_int().unwrap_or(0),
                            };
                            if va > vb {
                                ip = (ip as isize + offset as isize) as usize;
                            }
                        }
                        OpCode::JumpIfGeLocalIntConst(a, k, offset) => {
                            let va = match locals[a as usize] {
                                Value::Int(n) => n,
                                ref other => other.as_int().unwrap_or(0),
                            };
                            if va >= k {
                                ip = (ip as isize + offset as isize) as usize;
                            }
                        }
                        OpCode::JumpIfGtLocalIntConst(a, k, offset) => {
                            let va = match locals[a as usize] {
                                Value::Int(n) => n,
                                ref other => other.as_int().unwrap_or(0),
                            };
                            if va > k {
                                ip = (ip as isize + offset as isize) as usize;
                            }
                        }
                        OpCode::JumpIfGeLocalLong(a, b, offset) => {
                            let va = match locals[a as usize] {
                                Value::Long(n) => n,
                                ref other => other.as_long().unwrap_or(0),
                            };
                            let vb = match locals[b as usize] {
                                Value::Long(n) => n,
                                ref other => other.as_long().unwrap_or(0),
                            };
                            if va >= vb {
                                ip = (ip as isize + offset as isize) as usize;
                            }
                        }
                        OpCode::JumpIfGtLocalLong(a, b, offset) => {
                            let va = match locals[a as usize] {
                                Value::Long(n) => n,
                                ref other => other.as_long().unwrap_or(0),
                            };
                            let vb = match locals[b as usize] {
                                Value::Long(n) => n,
                                ref other => other.as_long().unwrap_or(0),
                            };
                            if va > vb {
                                ip = (ip as isize + offset as isize) as usize;
                            }
                        }
                        OpCode::LoadLocalModIntConst(slot, k) => {
                            let va = match locals[slot as usize] {
                                Value::Int(n) => n,
                                ref other => other.as_int().unwrap_or(0),
                            };
                            stack.push(Value::Int(va.wrapping_rem(k)));
                        }
                        OpCode::LoadLocalModLongConst(slot, k) => {
                            let va = match locals[slot as usize] {
                                Value::Long(n) => n,
                                ref other => other.as_long().unwrap_or(0),
                            };
                            stack.push(Value::Long(va.wrapping_rem(k as i64)));
                        }
                        OpCode::ArrayGetLocal(arr_slot, idx_slot) => {
                            let idx = match locals[idx_slot as usize] {
                                Value::Int(n) => n,
                                ref other => other.as_int().unwrap_or(0),
                            };
                            if let Value::Array(ref rc) = locals[arr_slot as usize] {
                                let borrow = rc.borrow();
                                if idx >= 0 && (idx as usize) < borrow.len() {
                                    let val = match &borrow[idx as usize] {
                                        Value::Int(n) => Value::Int(*n),
                                        Value::Long(n) => Value::Long(*n),
                                        Value::Float(f) => Value::Float(*f),
                                        Value::Double(d) => Value::Double(*d),
                                        Value::Bool(b) => Value::Bool(*b),
                                        Value::Char(c) => Value::Char(*c),
                                        Value::Null => Value::Null,
                                        other => other.clone(),
                                    };
                                    stack.push(val);
                                    continue;
                                }
                            }
                            break Some((op, op_ip));
                        }
                        OpCode::ArraySetLocalPop(arr_slot, idx_slot) => {
                            let idx = match locals[idx_slot as usize] {
                                Value::Int(n) => n,
                                ref other => other.as_int().unwrap_or(0),
                            };
                            if let Value::Array(ref rc) = locals[arr_slot as usize] {
                                let mut borrow = rc.borrow_mut();
                                if idx >= 0 && (idx as usize) < borrow.len() {
                                    borrow[idx as usize] = stack.pop().unwrap_or(Value::Null);
                                    continue;
                                }
                            }
                            break Some((op, op_ip));
                        }
                        OpCode::PushInt(n) => stack.push(Value::Int(n)),
                        OpCode::PushTrue => stack.push(Value::Bool(true)),
                        OpCode::PushFalse => stack.push(Value::Bool(false)),
                        OpCode::PushNull => stack.push(Value::Null),
                        OpCode::PushConst(idx) => {
                            stack.push(interned_constants[idx as usize].clone());
                        }
                        OpCode::LoadLocal(slot) => {
                            let val = match &locals[slot as usize] {
                                Value::Int(n) => Value::Int(*n),
                                Value::Long(n) => Value::Long(*n),
                                Value::Float(f) => Value::Float(*f),
                                Value::Double(d) => Value::Double(*d),
                                Value::Bool(b) => Value::Bool(*b),
                                Value::Char(c) => Value::Char(*c),
                                Value::Null => Value::Null,
                                other => other.clone(),
                            };
                            stack.push(val);
                        }
                        OpCode::StoreLocal(slot) => {
                            if let Some(val) = stack.pop() {
                                locals[slot as usize] = val;
                            }
                        }
                        OpCode::AddInt => {
                            let b = stack.pop();
                            let a = stack.pop();
                            match (a, b) {
                                (Some(Value::Int(x)), Some(Value::Int(y))) => stack.push(Value::Int(x.wrapping_add(y))),
                                (Some(Value::Null), b) => {
                                    stack.push(Value::Null);
                                    if let Some(bv) = b { stack.push(bv); }
                                    break Some((op, op_ip));
                                }
                                (a, Some(Value::Null)) => {
                                    if let Some(av) = a { stack.push(av); }
                                    stack.push(Value::Null);
                                    break Some((op, op_ip));
                                }
                                (a, b) => {
                                    let av = a.and_then(|v| v.as_int()).unwrap_or(0);
                                    let bv = b.and_then(|v| v.as_int()).unwrap_or(0);
                                    stack.push(Value::Int(av.wrapping_add(bv)));
                                }
                            }
                        }
                        OpCode::SubInt => {
                            let b = stack.pop();
                            let a = stack.pop();
                            match (a, b) {
                                (Some(Value::Int(x)), Some(Value::Int(y))) => stack.push(Value::Int(x.wrapping_sub(y))),
                                (Some(Value::Null), b) => {
                                    stack.push(Value::Null);
                                    if let Some(bv) = b { stack.push(bv); }
                                    break Some((op, op_ip));
                                }
                                (a, Some(Value::Null)) => {
                                    if let Some(av) = a { stack.push(av); }
                                    stack.push(Value::Null);
                                    break Some((op, op_ip));
                                }
                                (a, b) => {
                                    let av = a.and_then(|v| v.as_int()).unwrap_or(0);
                                    let bv = b.and_then(|v| v.as_int()).unwrap_or(0);
                                    stack.push(Value::Int(av.wrapping_sub(bv)));
                                }
                            }
                        }
                        OpCode::MulInt => {
                            let b = stack.pop();
                            let a = stack.pop();
                            match (a, b) {
                                (Some(Value::Int(x)), Some(Value::Int(y))) => stack.push(Value::Int(x.wrapping_mul(y))),
                                (Some(Value::Null), b) => {
                                    stack.push(Value::Null);
                                    if let Some(bv) = b { stack.push(bv); }
                                    break Some((op, op_ip));
                                }
                                (a, Some(Value::Null)) => {
                                    if let Some(av) = a { stack.push(av); }
                                    stack.push(Value::Null);
                                    break Some((op, op_ip));
                                }
                                (a, b) => {
                                    let av = a.and_then(|v| v.as_int()).unwrap_or(0);
                                    let bv = b.and_then(|v| v.as_int()).unwrap_or(0);
                                    stack.push(Value::Int(av.wrapping_mul(bv)));
                                }
                            }
                        }
                        OpCode::AddLong => {
                            let b = stack.pop();
                            let a = stack.pop();
                            match (a, b) {
                                (Some(Value::Long(x)), Some(Value::Long(y))) => stack.push(Value::Long(x.wrapping_add(y))),
                                (Some(Value::Null), b) => {
                                    stack.push(Value::Null);
                                    if let Some(bv) = b { stack.push(bv); }
                                    break Some((op, op_ip));
                                }
                                (a, Some(Value::Null)) => {
                                    if let Some(av) = a { stack.push(av); }
                                    stack.push(Value::Null);
                                    break Some((op, op_ip));
                                }
                                (a, b) => {
                                    let av = a.and_then(|v| v.as_long()).unwrap_or(0);
                                    let bv = b.and_then(|v| v.as_long()).unwrap_or(0);
                                    stack.push(Value::Long(av.wrapping_add(bv)));
                                }
                            }
                        }
                        OpCode::SubLong => {
                            let b = stack.pop();
                            let a = stack.pop();
                            match (a, b) {
                                (Some(Value::Long(x)), Some(Value::Long(y))) => stack.push(Value::Long(x.wrapping_sub(y))),
                                (Some(Value::Null), b) => {
                                    stack.push(Value::Null);
                                    if let Some(bv) = b { stack.push(bv); }
                                    break Some((op, op_ip));
                                }
                                (a, Some(Value::Null)) => {
                                    if let Some(av) = a { stack.push(av); }
                                    stack.push(Value::Null);
                                    break Some((op, op_ip));
                                }
                                (a, b) => {
                                    let av = a.and_then(|v| v.as_long()).unwrap_or(0);
                                    let bv = b.and_then(|v| v.as_long()).unwrap_or(0);
                                    stack.push(Value::Long(av.wrapping_sub(bv)));
                                }
                            }
                        }
                        OpCode::MulLong => {
                            let b = stack.pop();
                            let a = stack.pop();
                            match (a, b) {
                                (Some(Value::Long(x)), Some(Value::Long(y))) => stack.push(Value::Long(x.wrapping_mul(y))),
                                (Some(Value::Null), b) => {
                                    stack.push(Value::Null);
                                    if let Some(bv) = b { stack.push(bv); }
                                    break Some((op, op_ip));
                                }
                                (a, Some(Value::Null)) => {
                                    if let Some(av) = a { stack.push(av); }
                                    stack.push(Value::Null);
                                    break Some((op, op_ip));
                                }
                                (a, b) => {
                                    let av = a.and_then(|v| v.as_long()).unwrap_or(0);
                                    let bv = b.and_then(|v| v.as_long()).unwrap_or(0);
                                    stack.push(Value::Long(av.wrapping_mul(bv)));
                                }
                            }
                        }
                        OpCode::AddDouble => {
                            let b = stack.pop();
                            let a = stack.pop();
                            match (a, b) {
                                (Some(Value::Double(x)), Some(Value::Double(y))) => stack.push(Value::Double(x + y)),
                                (Some(Value::Null), b) => {
                                    stack.push(Value::Null);
                                    if let Some(bv) = b { stack.push(bv); }
                                    break Some((op, op_ip));
                                }
                                (a, Some(Value::Null)) => {
                                    if let Some(av) = a { stack.push(av); }
                                    stack.push(Value::Null);
                                    break Some((op, op_ip));
                                }
                                (a, b) => {
                                    let av = a.and_then(|v| v.as_double()).unwrap_or(0.0);
                                    let bv = b.and_then(|v| v.as_double()).unwrap_or(0.0);
                                    stack.push(Value::Double(av + bv));
                                }
                            }
                        }
                        OpCode::SubDouble => {
                            let b = stack.pop();
                            let a = stack.pop();
                            match (a, b) {
                                (Some(Value::Double(x)), Some(Value::Double(y))) => stack.push(Value::Double(x - y)),
                                (Some(Value::Null), b) => {
                                    stack.push(Value::Null);
                                    if let Some(bv) = b { stack.push(bv); }
                                    break Some((op, op_ip));
                                }
                                (a, Some(Value::Null)) => {
                                    if let Some(av) = a { stack.push(av); }
                                    stack.push(Value::Null);
                                    break Some((op, op_ip));
                                }
                                (a, b) => {
                                    let av = a.and_then(|v| v.as_double()).unwrap_or(0.0);
                                    let bv = b.and_then(|v| v.as_double()).unwrap_or(0.0);
                                    stack.push(Value::Double(av - bv));
                                }
                            }
                        }
                        OpCode::MulDouble => {
                            let b = stack.pop();
                            let a = stack.pop();
                            match (a, b) {
                                (Some(Value::Double(x)), Some(Value::Double(y))) => stack.push(Value::Double(x * y)),
                                (Some(Value::Null), b) => {
                                    stack.push(Value::Null);
                                    if let Some(bv) = b { stack.push(bv); }
                                    break Some((op, op_ip));
                                }
                                (a, Some(Value::Null)) => {
                                    if let Some(av) = a { stack.push(av); }
                                    stack.push(Value::Null);
                                    break Some((op, op_ip));
                                }
                                (a, b) => {
                                    let av = a.and_then(|v| v.as_double()).unwrap_or(0.0);
                                    let bv = b.and_then(|v| v.as_double()).unwrap_or(0.0);
                                    stack.push(Value::Double(av * bv));
                                }
                            }
                        }
                        OpCode::DivDouble => {
                            let b = stack.pop();
                            let a = stack.pop();
                            match (a, b) {
                                (Some(Value::Double(x)), Some(Value::Double(y))) => stack.push(Value::Double(x / y)),
                                (Some(Value::Null), b) => {
                                    stack.push(Value::Null);
                                    if let Some(bv) = b { stack.push(bv); }
                                    break Some((op, op_ip));
                                }
                                (a, Some(Value::Null)) => {
                                    if let Some(av) = a { stack.push(av); }
                                    stack.push(Value::Null);
                                    break Some((op, op_ip));
                                }
                                (a, b) => {
                                    let av = a.and_then(|v| v.as_double()).unwrap_or(0.0);
                                    let bv = b.and_then(|v| v.as_double()).unwrap_or(0.0);
                                    stack.push(Value::Double(av / bv));
                                }
                            }
                        }
                        OpCode::IntToLong => {
                            match stack.pop() {
                                Some(Value::Int(n)) => stack.push(Value::Long(n as i64)),
                                Some(Value::Null) => {
                                    stack.push(Value::Null);
                                    break Some((op, op_ip));
                                }
                                v => stack.push(Value::Long(v.and_then(|x| x.as_int()).unwrap_or(0) as i64)),
                            }
                        }
                        OpCode::IntToDouble => {
                            match stack.pop() {
                                Some(Value::Int(n)) => stack.push(Value::Double(n as f64)),
                                Some(Value::Null) => {
                                    stack.push(Value::Null);
                                    break Some((op, op_ip));
                                }
                                v => stack.push(Value::Double(v.and_then(|x| x.as_int()).unwrap_or(0) as f64)),
                            }
                        }
                        OpCode::LongToDouble => {
                            match stack.pop() {
                                Some(Value::Long(n)) => stack.push(Value::Double(n as f64)),
                                Some(Value::Null) => {
                                    stack.push(Value::Null);
                                    break Some((op, op_ip));
                                }
                                v => stack.push(Value::Double(v.and_then(|x| x.as_long()).unwrap_or(0) as f64)),
                            }
                        }
                        OpCode::LtInt => {
                            let b = match stack.pop() { Some(Value::Int(n)) => n, Some(v) => v.as_int().unwrap_or(0), None => 0 };
                            let a = match stack.pop() { Some(Value::Int(n)) => n, Some(v) => v.as_int().unwrap_or(0), None => 0 };
                            stack.push(Value::Bool(a < b));
                        }
                        OpCode::LeInt => {
                            let b = match stack.pop() { Some(Value::Int(n)) => n, Some(v) => v.as_int().unwrap_or(0), None => 0 };
                            let a = match stack.pop() { Some(Value::Int(n)) => n, Some(v) => v.as_int().unwrap_or(0), None => 0 };
                            stack.push(Value::Bool(a <= b));
                        }
                        OpCode::GtInt => {
                            let b = match stack.pop() { Some(Value::Int(n)) => n, Some(v) => v.as_int().unwrap_or(0), None => 0 };
                            let a = match stack.pop() { Some(Value::Int(n)) => n, Some(v) => v.as_int().unwrap_or(0), None => 0 };
                            stack.push(Value::Bool(a > b));
                        }
                        OpCode::GeInt => {
                            let b = match stack.pop() { Some(Value::Int(n)) => n, Some(v) => v.as_int().unwrap_or(0), None => 0 };
                            let a = match stack.pop() { Some(Value::Int(n)) => n, Some(v) => v.as_int().unwrap_or(0), None => 0 };
                            stack.push(Value::Bool(a >= b));
                        }
                        OpCode::LtLong => {
                            let b = match stack.pop() { Some(Value::Long(n)) => n, Some(v) => v.as_long().unwrap_or(0), None => 0 };
                            let a = match stack.pop() { Some(Value::Long(n)) => n, Some(v) => v.as_long().unwrap_or(0), None => 0 };
                            stack.push(Value::Bool(a < b));
                        }
                        OpCode::LeLong => {
                            let b = match stack.pop() { Some(Value::Long(n)) => n, Some(v) => v.as_long().unwrap_or(0), None => 0 };
                            let a = match stack.pop() { Some(Value::Long(n)) => n, Some(v) => v.as_long().unwrap_or(0), None => 0 };
                            stack.push(Value::Bool(a <= b));
                        }
                        OpCode::LtDouble => {
                            let b = match stack.pop() { Some(Value::Double(d)) => d, Some(v) => v.as_double().unwrap_or(0.0), None => 0.0 };
                            let a = match stack.pop() { Some(Value::Double(d)) => d, Some(v) => v.as_double().unwrap_or(0.0), None => 0.0 };
                            stack.push(Value::Bool(a < b));
                        }
                        OpCode::LeDouble => {
                            let b = match stack.pop() { Some(Value::Double(d)) => d, Some(v) => v.as_double().unwrap_or(0.0), None => 0.0 };
                            let a = match stack.pop() { Some(Value::Double(d)) => d, Some(v) => v.as_double().unwrap_or(0.0), None => 0.0 };
                            stack.push(Value::Bool(a <= b));
                        }
                        OpCode::Not => {
                            let b = match stack.pop() { Some(Value::Bool(b)) => b, Some(v) => v.as_bool().unwrap_or(false), None => false };
                            stack.push(Value::Bool(!b));
                        }
                        OpCode::Jump(offset) => {
                            ip = (ip as isize + offset as isize) as usize;
                        }
                        OpCode::JumpIfFalse(offset) => {
                            let cond = match stack.pop() {
                                Some(Value::Bool(b)) => b,
                                Some(v) => v.as_bool().unwrap_or(false),
                                None => false,
                            };
                            if !cond {
                                ip = (ip as isize + offset as isize) as usize;
                            }
                        }
                        OpCode::JumpIfTrue(offset) => {
                            let cond = match stack.pop() {
                                Some(Value::Bool(b)) => b,
                                Some(v) => v.as_bool().unwrap_or(false),
                                None => false,
                            };
                            if cond {
                                ip = (ip as isize + offset as isize) as usize;
                            }
                        }
                        OpCode::Pop => {
                            stack.pop();
                        }
                        OpCode::Dup => {
                            if let Some(top) = stack.last() {
                                let v = match top {
                                    Value::Int(n) => Value::Int(*n),
                                    Value::Long(n) => Value::Long(*n),
                                    Value::Float(f) => Value::Float(*f),
                                    Value::Double(d) => Value::Double(*d),
                                    Value::Bool(b) => Value::Bool(*b),
                                    Value::Char(c) => Value::Char(*c),
                                    Value::Null => Value::Null,
                                    other => other.clone(),
                                };
                                stack.push(v);
                            }
                        }
                        _ => break Some((op, op_ip)),
                    }
                }
            };

            self.steps = steps;
            self.frames[frame_idx].ip = ip;

            let Some((op, op_ip)) = slow_op else {
                self.pop_frame();
                continue 'outer;
            };

            // Fast path for Return / ReturnVoid
            match op {
                OpCode::Return | OpCode::ReturnVoid => {
                    self.pop_frame();
                    continue 'outer;
                }
                _ => {}
            }

            let line = self.program.functions[func_id].lines[op_ip];
            if let Some(outcome) = self.exec_op(op, line, frame_idx) {
                if self.finish_unwinding(0) {
                    continue;
                }
                return outcome;
            }

            if self.stack.len() > max_stack_size {
                let message = "スタック容量の上限を超えました".to_string();
                if let Some(outcome) = self.raise_exception_jdk("StackOverflowError", None, message, line) {
                    return outcome;
                }
            }
        }
    }

    /// 事前に入力行リストを渡して最後まで実行する（テスト・バッチ実行向け）
    pub fn run_with_inputs(&mut self, inputs: &[&str]) -> VmOutcome {
        let mut cursor = 0;
        loop {
            match self.run() {
                VmOutcome::WaitingForInput { prompt } => {
                    if let Some(p) = prompt {
                        self.output.push_str(&p);
                    }
                    if cursor >= inputs.len() && self.stream_waits {
                        self.provide_eof();
                        continue;
                    }
                    let line = inputs.get(cursor).copied().unwrap_or("").to_string();
                    cursor += 1;
                    self.provide_input(line);
                }
                other => return other,
            }
        }
    }

    fn current_line(&self) -> u32 {
        if let Some(frame) = self.frames.last() {
            let chunk = &self.program.functions[frame.func_id as usize];
            let idx = frame.ip.min(chunk.lines.len().saturating_sub(1));
            chunk.lines.get(idx).copied().unwrap_or(1)
        } else {
            1
        }
    }

    fn exec_op(&mut self, op: OpCode, line: u32, frame_idx: usize) -> Option<VmOutcome> {
        match op {
            OpCode::PushConst(idx) => {
                self.stack.push(self.interned_constants[idx as usize].clone());
            }
            OpCode::PushInt(n) => self.stack.push(Value::Int(n)),
            OpCode::PushChar(c) => self.stack.push(Value::Char(c)),
            OpCode::PushTrue => self.stack.push(Value::Bool(true)),
            OpCode::PushFalse => self.stack.push(Value::Bool(false)),
            OpCode::PushNull => self.stack.push(Value::Null),
            OpCode::Pop => {
                self.stack.pop();
            }
            OpCode::Dup => {
                if let Some(top) = self.stack.last().cloned() {
                    self.stack.push(top);
                }
            }
            OpCode::Dup2 => {
                let start = self.stack.len().saturating_sub(2);
                self.stack.extend_from_within(start..);
            }
            OpCode::LoadLocal(slot) => {
                let val = self.frames[frame_idx].locals[slot as usize].clone();
                self.stack.push(val);
            }
            OpCode::StoreLocal(slot) => {
                let val = self.stack.pop().unwrap_or(Value::Null);
                self.frames[frame_idx].locals[slot as usize] = val;
            }
            OpCode::LoadGlobal(slot) => {
                if let Some(Some(cid)) = self.program.global_owner_class.get(slot as usize).copied() {
                    if let Some(err) = self.ensure_class_initialized(cid, line) {
                        return Some(err);
                    }
                }
                let val = self.globals[slot as usize].clone();
                self.stack.push(val);
            }
            OpCode::StoreGlobal(slot) => {
                if let Some(Some(cid)) = self.program.global_owner_class.get(slot as usize).copied() {
                    if let Some(err) = self.ensure_class_initialized(cid, line) {
                        return Some(err);
                    }
                }
                let val = self.stack.pop().unwrap_or(Value::Null);
                self.globals[slot as usize] = val;
            }
            OpCode::AddInt => {
                let b = match self.pop_int_unbox(line) { Ok(v) => v, Err(o) => return o };
                let a = match self.pop_int_unbox(line) { Ok(v) => v, Err(o) => return o };
                self.stack.push(Value::Int(a.wrapping_add(b)));
            }
            OpCode::SubInt => {
                let b = match self.pop_int_unbox(line) { Ok(v) => v, Err(o) => return o };
                let a = match self.pop_int_unbox(line) { Ok(v) => v, Err(o) => return o };
                self.stack.push(Value::Int(a.wrapping_sub(b)));
            }
            OpCode::MulInt => {
                let b = match self.pop_int_unbox(line) { Ok(v) => v, Err(o) => return o };
                let a = match self.pop_int_unbox(line) { Ok(v) => v, Err(o) => return o };
                self.stack.push(Value::Int(a.wrapping_mul(b)));
            }
            OpCode::DivInt => {
                let b = match self.pop_int_unbox(line) { Ok(v) => v, Err(o) => return o };
                let a = match self.pop_int_unbox(line) { Ok(v) => v, Err(o) => return o };
                if b == 0 {
                    return self.raise_exception_jdk(
                        "ArithmeticException",
                        Some("/ by zero".to_string()),
                        "0 で割ることはできません（ArithmeticException: / by zero）".to_string(),
                        line,
                    );
                }
                self.stack.push(Value::Int(a.wrapping_div(b)));
            }
            OpCode::ModInt => {
                let b = match self.pop_int_unbox(line) { Ok(v) => v, Err(o) => return o };
                let a = match self.pop_int_unbox(line) { Ok(v) => v, Err(o) => return o };
                if b == 0 {
                    return self.raise_exception_jdk(
                        "ArithmeticException",
                        Some("/ by zero".to_string()),
                        "0 で剰余（%）を求めることはできません".to_string(),
                        line,
                    );
                }
                self.stack.push(Value::Int(a.wrapping_rem(b)));
            }
            OpCode::NegInt => {
                let a = match self.pop_int_unbox(line) { Ok(v) => v, Err(o) => return o };
                self.stack.push(Value::Int(a.wrapping_neg()));
            }
            OpCode::BitAnd => {
                let b = self.stack.pop().unwrap_or(Value::Int(0));
                let a = self.stack.pop().unwrap_or(Value::Int(0));
                match (a, b) {
                    (Value::Bool(x), Value::Bool(y)) => self.stack.push(Value::Bool(x & y)),
                    (x, y) => self.stack.push(Value::Int(x.as_int().unwrap_or(0) & y.as_int().unwrap_or(0))),
                }
            }
            OpCode::BitOr => {
                let b = self.stack.pop().unwrap_or(Value::Int(0));
                let a = self.stack.pop().unwrap_or(Value::Int(0));
                match (a, b) {
                    (Value::Bool(x), Value::Bool(y)) => self.stack.push(Value::Bool(x | y)),
                    (x, y) => self.stack.push(Value::Int(x.as_int().unwrap_or(0) | y.as_int().unwrap_or(0))),
                }
            }
            OpCode::BitXor => {
                let b = self.stack.pop().unwrap_or(Value::Int(0));
                let a = self.stack.pop().unwrap_or(Value::Int(0));
                match (a, b) {
                    (Value::Bool(x), Value::Bool(y)) => self.stack.push(Value::Bool(x ^ y)),
                    (x, y) => self.stack.push(Value::Int(x.as_int().unwrap_or(0) ^ y.as_int().unwrap_or(0))),
                }
            }
            OpCode::BitNot => {
                let a = self.pop_int();
                self.stack.push(Value::Int(!a));
            }
            OpCode::ShlInt => {
                let b = self.pop_int();
                let a = self.pop_int();
                self.stack.push(Value::Int(a.wrapping_shl(b as u32)));
            }
            OpCode::ShrInt => {
                let b = self.pop_int();
                let a = self.pop_int();
                self.stack.push(Value::Int(a.wrapping_shr(b as u32)));
            }
            OpCode::UshrInt => {
                let b = self.pop_int();
                let a = self.pop_int();
                self.stack.push(Value::Int(((a as u32).wrapping_shr(b as u32)) as i32));
            }
            OpCode::AddLong => {
                let b = match self.pop_long_unbox(line) { Ok(v) => v, Err(o) => return o };
                let a = match self.pop_long_unbox(line) { Ok(v) => v, Err(o) => return o };
                self.stack.push(Value::Long(a.wrapping_add(b)));
            }
            OpCode::SubLong => {
                let b = match self.pop_long_unbox(line) { Ok(v) => v, Err(o) => return o };
                let a = match self.pop_long_unbox(line) { Ok(v) => v, Err(o) => return o };
                self.stack.push(Value::Long(a.wrapping_sub(b)));
            }
            OpCode::MulLong => {
                let b = match self.pop_long_unbox(line) { Ok(v) => v, Err(o) => return o };
                let a = match self.pop_long_unbox(line) { Ok(v) => v, Err(o) => return o };
                self.stack.push(Value::Long(a.wrapping_mul(b)));
            }
            OpCode::DivLong => {
                let b = match self.pop_long_unbox(line) { Ok(v) => v, Err(o) => return o };
                let a = match self.pop_long_unbox(line) { Ok(v) => v, Err(o) => return o };
                if b == 0 {
                    return self.raise_exception_jdk(
                        "ArithmeticException",
                        Some("/ by zero".to_string()),
                        "0 で割ることはできません（ArithmeticException: / by zero）".to_string(),
                        line,
                    );
                }
                self.stack.push(Value::Long(a.wrapping_div(b)));
            }
            OpCode::ModLong => {
                let b = match self.pop_long_unbox(line) { Ok(v) => v, Err(o) => return o };
                let a = match self.pop_long_unbox(line) { Ok(v) => v, Err(o) => return o };
                if b == 0 {
                    return self.raise_exception_jdk(
                        "ArithmeticException",
                        Some("/ by zero".to_string()),
                        "0 で剰余（%）を求めることはできません".to_string(),
                        line,
                    );
                }
                self.stack.push(Value::Long(a.wrapping_rem(b)));
            }
            OpCode::NegLong => {
                let a = match self.pop_long_unbox(line) { Ok(v) => v, Err(o) => return o };
                self.stack.push(Value::Long(a.wrapping_neg()));
            }
            OpCode::BitAndLong => {
                let b = self.pop_long();
                let a = self.pop_long();
                self.stack.push(Value::Long(a & b));
            }
            OpCode::BitOrLong => {
                let b = self.pop_long();
                let a = self.pop_long();
                self.stack.push(Value::Long(a | b));
            }
            OpCode::BitXorLong => {
                let b = self.pop_long();
                let a = self.pop_long();
                self.stack.push(Value::Long(a ^ b));
            }
            OpCode::BitNotLong => {
                let a = self.pop_long();
                self.stack.push(Value::Long(!a));
            }
            OpCode::ShlLong => {
                let b = self.pop_int() as u32;
                let a = self.pop_long();
                self.stack.push(Value::Long(a.wrapping_shl(b & 63)));
            }
            OpCode::ShrLong => {
                let b = self.pop_int() as u32;
                let a = self.pop_long();
                self.stack.push(Value::Long(a.wrapping_shr(b & 63)));
            }
            OpCode::UshrLong => {
                let b = self.pop_int() as u32;
                let a = self.pop_long() as u64;
                self.stack.push(Value::Long(a.wrapping_shr(b & 63) as i64));
            }
            OpCode::AddFloat => {
                let b = self.pop_float();
                let a = self.pop_float();
                self.stack.push(Value::Float(a + b));
            }
            OpCode::SubFloat => {
                let b = self.pop_float();
                let a = self.pop_float();
                self.stack.push(Value::Float(a - b));
            }
            OpCode::MulFloat => {
                let b = self.pop_float();
                let a = self.pop_float();
                self.stack.push(Value::Float(a * b));
            }
            OpCode::DivFloat => {
                let b = self.pop_float();
                let a = self.pop_float();
                self.stack.push(Value::Float(a / b));
            }
            OpCode::ModFloat => {
                let b = self.pop_float();
                let a = self.pop_float();
                self.stack.push(Value::Float(a % b));
            }
            OpCode::NegFloat => {
                let a = self.pop_float();
                self.stack.push(Value::Float(-a));
            }
            OpCode::IntToLong => {
                let a = match self.pop_int_unbox(line) { Ok(v) => v, Err(o) => return o };
                self.stack.push(Value::Long(a as i64));
            }
            OpCode::LongToInt => {
                let a = self.pop_long();
                self.stack.push(Value::Int(a as i32));
            }
            OpCode::IntToFloat => {
                let a = self.pop_int();
                self.stack.push(Value::Float(a as f32));
            }
            OpCode::LongToFloat => {
                let a = self.pop_long();
                self.stack.push(Value::Float(a as f32));
            }
            OpCode::LongToDouble => {
                let a = self.pop_long();
                self.stack.push(Value::Double(a as f64));
            }
            OpCode::FloatToDouble => {
                let a = self.pop_float();
                self.stack.push(Value::Double(a as f64));
            }
            OpCode::DoubleToFloat => {
                let a = self.pop_double();
                self.stack.push(Value::Float(a as f32));
            }
            OpCode::FloatToInt => {
                let a = self.pop_float();
                self.stack.push(Value::Int(a as i32));
            }
            OpCode::FloatToLong => {
                let a = self.pop_float();
                self.stack.push(Value::Long(a as i64));
            }
            OpCode::DoubleToLong => {
                let a = self.pop_double();
                self.stack.push(Value::Long(a as i64));
            }
            OpCode::LtLong => {
                let b = self.pop_long();
                let a = self.pop_long();
                self.stack.push(Value::Bool(a < b));
            }
            OpCode::LeLong => {
                let b = self.pop_long();
                let a = self.pop_long();
                self.stack.push(Value::Bool(a <= b));
            }
            OpCode::GtLong => {
                let b = self.pop_long();
                let a = self.pop_long();
                self.stack.push(Value::Bool(a > b));
            }
            OpCode::GeLong => {
                let b = self.pop_long();
                let a = self.pop_long();
                self.stack.push(Value::Bool(a >= b));
            }
            OpCode::LtFloat => {
                let b = self.pop_float();
                let a = self.pop_float();
                self.stack.push(Value::Bool(a < b));
            }
            OpCode::LeFloat => {
                let b = self.pop_float();
                let a = self.pop_float();
                self.stack.push(Value::Bool(a <= b));
            }
            OpCode::GtFloat => {
                let b = self.pop_float();
                let a = self.pop_float();
                self.stack.push(Value::Bool(a > b));
            }
            OpCode::GeFloat => {
                let b = self.pop_float();
                let a = self.pop_float();
                self.stack.push(Value::Bool(a >= b));
            }
            OpCode::AddDouble => {
                let b = match self.pop_double_unbox(line) { Ok(v) => v, Err(o) => return o };
                let a = match self.pop_double_unbox(line) { Ok(v) => v, Err(o) => return o };
                self.stack.push(Value::Double(a + b));
            }
            OpCode::SubDouble => {
                let b = match self.pop_double_unbox(line) { Ok(v) => v, Err(o) => return o };
                let a = match self.pop_double_unbox(line) { Ok(v) => v, Err(o) => return o };
                self.stack.push(Value::Double(a - b));
            }
            OpCode::MulDouble => {
                let b = match self.pop_double_unbox(line) { Ok(v) => v, Err(o) => return o };
                let a = match self.pop_double_unbox(line) { Ok(v) => v, Err(o) => return o };
                self.stack.push(Value::Double(a * b));
            }
            OpCode::DivDouble => {
                let b = match self.pop_double_unbox(line) { Ok(v) => v, Err(o) => return o };
                let a = match self.pop_double_unbox(line) { Ok(v) => v, Err(o) => return o };
                self.stack.push(Value::Double(a / b));
            }
            OpCode::ModDouble => {
                let b = match self.pop_double_unbox(line) { Ok(v) => v, Err(o) => return o };
                let a = match self.pop_double_unbox(line) { Ok(v) => v, Err(o) => return o };
                self.stack.push(Value::Double(a % b));
            }
            OpCode::NegDouble => {
                let a = match self.pop_double_unbox(line) { Ok(v) => v, Err(o) => return o };
                self.stack.push(Value::Double(-a));
            }
            OpCode::IntToDouble => {
                let a = match self.pop_int_unbox(line) { Ok(v) => v, Err(o) => return o };
                self.stack.push(Value::Double(a as f64));
            }
            OpCode::DoubleToInt => {
                let a = self.pop_double();
                self.stack.push(Value::Int(a as i32));
            }
            OpCode::IntToByte => {
                let a = self.pop_int();
                self.stack.push(Value::Int((a as i8) as i32));
            }
            OpCode::IntToShort => {
                let a = self.pop_int();
                self.stack.push(Value::Int((a as i16) as i32));
            }
            OpCode::CharToInt => {
                let c = self.stack.pop().and_then(|v| v.as_char_u16()).unwrap_or(0);
                self.stack.push(Value::Int(c as i32));
            }
            OpCode::IntToChar => {
                let a = self.pop_int();
                self.stack.push(Value::Char((a as u32 & 0xFFFF) as u16));
            }
            OpCode::ToString => {
                let v = self.stack.pop().unwrap_or(Value::Null);
                if let Err(outcome) = self.refresh_view(&v, line) {
                    return Some(outcome);
                }
                if let Value::Object { class_id, .. } = &v {
                    if let Some(to_str_fid) = self.find_vtable_method(*class_id, "toString()") {
                        self.stack.push(v);
                        if let Some(err) = self.invoke_function(to_str_fid, 1, line) {
                            return Some(err);
                        }
                        return None;
                    }
                }
                let s = match self.format_element_with_tostring(&v, line) {
                    Ok(s) => s,
                    Err(e) => return Some(e),
                };
                self.stack.push(Value::str(s));
            }
            OpCode::ConcatStr => {
                let b = self.stack.pop().unwrap_or(Value::Null).to_java_string();
                let a = self.stack.pop().unwrap_or(Value::Null).to_java_string();
                let mut res = String::with_capacity(a.len() + b.len());
                res.push_str(&a);
                res.push_str(&b);
                self.stack.push(Value::str(res));
            }
            OpCode::Eq => {
                let b = self.stack.pop().unwrap_or(Value::Null);
                let a = self.stack.pop().unwrap_or(Value::Null);
                self.stack.push(Value::Bool(self.values_ref_equal(&a, &b)));
            }
            OpCode::Ne => {
                let b = self.stack.pop().unwrap_or(Value::Null);
                let a = self.stack.pop().unwrap_or(Value::Null);
                self.stack.push(Value::Bool(!self.values_ref_equal(&a, &b)));
            }
            OpCode::LtInt => {
                let b = self.pop_int();
                let a = self.pop_int();
                self.stack.push(Value::Bool(a < b));
            }
            OpCode::LeInt => {
                let b = self.pop_int();
                let a = self.pop_int();
                self.stack.push(Value::Bool(a <= b));
            }
            OpCode::GtInt => {
                let b = self.pop_int();
                let a = self.pop_int();
                self.stack.push(Value::Bool(a > b));
            }
            OpCode::GeInt => {
                let b = self.pop_int();
                let a = self.pop_int();
                self.stack.push(Value::Bool(a >= b));
            }
            OpCode::LtDouble => {
                let b = self.pop_double();
                let a = self.pop_double();
                self.stack.push(Value::Bool(a < b));
            }
            OpCode::LeDouble => {
                let b = self.pop_double();
                let a = self.pop_double();
                self.stack.push(Value::Bool(a <= b));
            }
            OpCode::GtDouble => {
                let b = self.pop_double();
                let a = self.pop_double();
                self.stack.push(Value::Bool(a > b));
            }
            OpCode::GeDouble => {
                let b = self.pop_double();
                let a = self.pop_double();
                self.stack.push(Value::Bool(a >= b));
            }
            OpCode::Not => {
                let a = self.pop_bool();
                self.stack.push(Value::Bool(!a));
            }
            OpCode::Jump(offset) => {
                let ip = self.frames[frame_idx].ip as isize + offset as isize;
                self.frames[frame_idx].ip = ip as usize;
            }
            OpCode::JumpIfFalse(offset) => {
                let cond = self.pop_bool();
                if !cond {
                    let ip = self.frames[frame_idx].ip as isize + offset as isize;
                    self.frames[frame_idx].ip = ip as usize;
                }
            }
            OpCode::JumpIfTrue(offset) => {
                let cond = self.pop_bool();
                if cond {
                    let ip = self.frames[frame_idx].ip as isize + offset as isize;
                    self.frames[frame_idx].ip = ip as usize;
                }
            }
            OpCode::EnterTry(type_const_idx, offset) => {
                let ex_type = match &self.program.constants[type_const_idx as usize] {
                    Constant::String(s) => s.clone(),
                    _ => "Exception".to_string(),
                };
                let catch_ip = (self.frames[frame_idx].ip as isize + offset as isize) as usize;
                let group_id = self.next_handler_group;
                self.next_handler_group = self.next_handler_group.wrapping_add(1);
                self.handlers.push(ExceptionHandler {
                    frame_depth: self.frames.len(),
                    stack_depth: self.stack.len(),
                    catch_ip,
                    exception_type: ex_type,
                    group_id,
                });
            }
            OpCode::LeaveTry(count) => {
                for _ in 0..count {
                    self.handlers.pop();
                }
            }
            OpCode::Throw => match self.stack.pop().unwrap_or(Value::Null) {
                Value::Null => {
                    return self.raise_exception_jdk(
                        "NullPointerException",
                        Some("Cannot throw exception".to_string()),
                        "null を throw することはできません（NullPointerException）".to_string(),
                        line,
                    );
                }
                value => return self.raise_value(value, line),
            },
            OpCode::InstanceOf(tag) => {
                let val = self.stack.pop().unwrap_or(Value::Null);
                let matched = self.value_matches_tag(&val, tag, false);
                self.stack.push(Value::Bool(matched));
            }
            OpCode::CheckCast(tag) => {
                let val = self.stack.last().cloned().unwrap_or(Value::Null);
                if !self.value_matches_tag(&val, tag, true) {
                    self.stack.pop();
                    let cast_message = self.class_cast_message(&val, tag);
                    return self.raise_exception_jdk(
                        "ClassCastException",
                        Some(cast_message),
                        "不正な型キャストです（ClassCastException）".to_string(),
                        line,
                    );
                }
                if let TypeTag::Functional(kind) = tag {
                    if let (Some(function), Some(top)) = (self.functional_method(&val, kind), self.stack.last_mut()) {
                        *top = function;
                    }
                }
            }
            OpCode::InitClass(cid) => {
                if let Some(err) = self.ensure_class_initialized(cid, line) {
                    return Some(err);
                }
            }
            OpCode::SwitchNullCheck => {
                if matches!(self.stack.last(), Some(Value::Null)) {
                    self.stack.pop();
                    return self.raise_exception_jdk(
                        "NullPointerException",
                        Some(NULL_USE.to_string()),
                        "null を switch の対象にすることはできません（NullPointerException）".to_string(),
                        line,
                    );
                }
            }
            OpCode::UnboxCheck => {
                if matches!(self.stack.last(), Some(Value::Null)) {
                    self.stack.pop();
                    return self.raise_exception_jdk(
                        "NullPointerException",
                        Some(NULL_UNBOX.to_string()),
                        "null を基本型にアンボクシングできません（NullPointerException）".to_string(),
                        line,
                    );
                }
            }
            OpCode::Call(target_id, argc) => {
                if let Some(err) = self.invoke_function(target_id, argc, line) {
                    return Some(err);
                }
            }
            OpCode::MakeClosure(func_id, cap_count) => {
                let count = cap_count as usize;
                let start = self.stack.len().saturating_sub(count);
                let captures: Vec<Value> = self.stack.drain(start..).collect();
                self.stack.push(Value::Closure(std::rc::Rc::new(
                    ClosureValue::Function { func_id, captures },
                )));
            }
            OpCode::CallClosure(argc) => {
                let argc_usize = argc as usize;
                let mut call_args = Vec::with_capacity(argc_usize);
                for _ in 0..argc_usize {
                    call_args.push(self.stack.pop().unwrap_or(Value::Null));
                }
                call_args.reverse();
                let callee = self.stack.pop().unwrap_or(Value::Null);
                match callee {
                    Value::Closure(closure) => {
                        if let Some(err) = self.invoke_closure_on_stack(&closure, call_args, line) {
                            return Some(err);
                        }
                    }
                    Value::Null => {
                        return self.raise_exception_jdk(
                            "NullPointerException",
                            Some(NULL_USE.to_string()),
                            "null の関数オブジェクトを呼び出しました".to_string(),
                            line,
                        );
                    }
                    _ => {
                        self.finished = true;
                        return Some(VmOutcome::RuntimeError(Diagnostic::runtime(
                            "関数ではない値を呼び出しました",
                            line,
                        )));
                    }
                }
            }
            OpCode::CallVirtual(name_const_idx, argc, default_fid) => {
                let argc_usize = argc as usize;
                let recv_idx = self.stack.len().saturating_sub(argc_usize);
                let mut recv = self.stack.get(recv_idx).cloned().unwrap_or(Value::Null);
                let method_name = match &self.program.constants[name_const_idx as usize] {
                    Constant::String(s) => s.clone(),
                    _ => String::new(),
                };
                // `Iterable` として使われた、`ArrayList` などを継承したクラスのオブジェクト
                if let Some(contents) = self.collection_contents(&recv) {
                    if matches!(recv, Value::Object { class_id, .. } if self.find_vtable_method(class_id, &method_name).is_none()) {
                        self.stack[recv_idx] = contents.clone();
                        recv = contents;
                    }
                }
                match recv {
                    Value::Object { class_id, .. } => {
                        if let Some(target_id) = self.find_vtable_method(class_id, &method_name) {
                            if let Some(err) = self.invoke_function(target_id, argc, line) {
                                return Some(err);
                            }
                        } else {
                            self.finished = true;
                            return Some(VmOutcome::RuntimeError(Diagnostic::runtime(
                                format!("メソッド '{}' が見つかりません", method_name),
                                line,
                            )));
                        }
                    }
                    Value::Closure(closure) => {
                        // ラムダ自身は抽象メソッドの実装なので、default メソッドだけを関数として呼ぶ
                        if default_fid != NO_DEFAULT_METHOD {
                            let fid = default_fid;
                            if let Some(err) = self.invoke_function(fid, argc, line) {
                                return Some(err);
                            }
                        } else {
                            let mut call_args = Vec::with_capacity(argc_usize.saturating_sub(1));
                            for _ in 1..argc_usize {
                                call_args.push(self.stack.pop().unwrap_or(Value::Null));
                            }
                            call_args.reverse();
                            let _ = self.stack.pop(); // pop receiver closure
                            if let Some(err) = self.invoke_closure_on_stack(&closure, call_args, line) {
                                return Some(err);
                            }
                        }
                    }
                    // `Iterable` や `Iterator` として使われた、標準ライブラリの値
                    Value::Native(crate::value::NativeValue::Iterator(_)) | Value::List(_) | Value::Set(_) => {
                        let is_iterator = matches!(recv, Value::Native(_));
                        if default_fid != NO_DEFAULT_METHOD && !is_iterator {
                            return self.invoke_function(default_fid, argc, line);
                        }
                        let args: Vec<Value> = self.stack.drain(recv_idx..).collect();
                        let owner = match recv {
                            Value::List(_) => "List",
                            Value::Set(_) => "Set",
                            _ => "Iterator",
                        };
                        let method = method_name.split('(').next().unwrap_or_default();
                        let handlers = self.handlers.len();
                        match self.call_native(&format!("{owner}::{method}"), &args, line) {
                            Ok(val) if self.handlers.len() == handlers => self.stack.push(val),
                            Ok(_) => {}
                            Err(outcome) => return Some(outcome),
                        }
                    }
                    Value::Null => {
                        return self.raise_exception_jdk(
                            "NullPointerException",
                            Some(format!("Cannot invoke \"{}\"", method_name)),
                            format!(
                                "null に対してメソッド '{}' を呼び出しました（NullPointerException）",
                                method_name
                            ),
                            line,
                        );
                    }
                    _ => {
                        self.finished = true;
                        return Some(VmOutcome::RuntimeError(Diagnostic::runtime(
                            format!("オブジェクトではない値にメソッド '{}' を呼び出しました", method_name),
                            line,
                        )));
                    }
                }
            }
            OpCode::NewObject(class_id) => {
                if let Some(err) = self.ensure_class_initialized(class_id, line) {
                    return Some(err);
                }
                let defaults = self.program.classes[class_id as usize]
                    .field_defaults
                    .iter()
                    .map(|&e| default_value_for(e))
                    .collect();
                self.stack.push(Value::new_object(class_id, defaults));
            }
            OpCode::GetField(field_idx) => {
                let target = self.stack.pop().unwrap_or(Value::Null);
                match target {
                    Value::Object { fields, .. } => {
                        let val = fields
                            .borrow()
                            .get(field_idx as usize)
                            .cloned()
                            .unwrap_or(Value::Null);
                        self.stack.push(val);
                    }
                    Value::Null => {
                        return self.raise_exception_jdk(
                            "NullPointerException",
                            Some("Cannot read field".to_string()),
                            "null のオブジェクトのフィールドを参照しました（NullPointerException）".to_string(),
                            line,
                        );
                    }
                    _ => {
                        self.finished = true;
                        return Some(VmOutcome::RuntimeError(Diagnostic::runtime(
                            "オブジェクトではない値のフィールドを参照しました",
                            line,
                        )));
                    }
                }
            }
            OpCode::SetField(field_idx) => {
                let val = self.stack.pop().unwrap_or(Value::Null);
                let target = self.stack.pop().unwrap_or(Value::Null);
                match target {
                    Value::Object { fields, .. } => {
                        let mut borrow = fields.borrow_mut();
                        if (field_idx as usize) < borrow.len() {
                            borrow[field_idx as usize] = val.clone();
                        }
                        self.stack.push(val);
                    }
                    Value::Null => {
                        return self.raise_exception_jdk(
                            "NullPointerException",
                            Some("Cannot assign field".to_string()),
                            "null のオブジェクトのフィールドに代入しました（NullPointerException）".to_string(),
                            line,
                        );
                    }
                    _ => {
                        self.finished = true;
                        return Some(VmOutcome::RuntimeError(Diagnostic::runtime(
                            "オブジェクトではない値のフィールドに代入しました",
                            line,
                        )));
                    }
                }
            }
            OpCode::CallBuiltin(builtin, argc) => {
                let start = self.stack.len().saturating_sub(argc as usize);
                if !self.stack[start..].iter().any(|v| self.may_be_view(v)) {
                    return self.exec_builtin(builtin, argc, line);
                }
                let args = self.stack[start..].to_vec();
                let target = match self.before_call(&args, line) {
                    Ok(target) => target,
                    Err(outcome) => return Some(outcome),
                };
                if let Some(outcome) = self.exec_builtin(builtin, argc, line) {
                    return Some(outcome);
                }
                if let Err(outcome) = self.after_builtin(builtin, target, line) {
                    return Some(outcome);
                }
            }
            OpCode::CallNative(name_idx, argc) => {
                let name = match self.program.constants.get(name_idx as usize) {
                    Some(Constant::String(s)) => s.clone(),
                    _ => String::new(),
                };
                let argc_usize = argc as usize;
                let start = self.stack.len().saturating_sub(argc_usize);
                if self.sync_bases.is_empty() {
                    if self.must_wait_for_input(&name, start) {
                        // 入力を受け取ったら、同じ命令をもう一度実行する
                        if let Some(frame) = self.frames.last_mut() {
                            frame.ip -= 1;
                        }
                        self.stream_waits = true;
                        self.waiting_for_input = true;
                        return Some(VmOutcome::WaitingForInput { prompt: None });
                    }
                }
                let args: Vec<Value> = self.stack.drain(start..).collect();
                if matches!(args.first(), Some(Value::Null)) {
                    if name == "synchronized" {
                        let shown = "null で synchronized を使うことはできません（NullPointerException）".to_string();
                        return self.raise_exception_jdk("NullPointerException", Some(NULL_USE.to_string()), shown, line);
                    }
                    if let Some(raised) = self.check_receiver(line) {
                        return raised;
                    }
                }
                let prev_handlers_len = self.handlers.len();
                match self.call_native(&name, &args, line) {
                    Ok(val) => {
                        if self.handlers.len() == prev_handlers_len {
                            self.stack.push(val);
                        }
                    }
                    Err(outcome) => return Some(outcome),
                }
            }
            OpCode::NewArray(elem) => {
                let len = self.pop_int();
                if len < 0 {
                    return self.raise_exception_jdk(
                        "NegativeArraySizeException",
                        Some(len.to_string()),
                        format!("配列のサイズに負の数（{}）は指定できません（NegativeArraySizeException）", len),
                        line,
                    );
                }
                if len as usize > self.config.max_array_length {
                    self.finished = true;
                    return Some(VmOutcome::RuntimeError(
                        Diagnostic::runtime(
                            format!("配列サイズ（{}）が上限（{}）を超えています", len, self.config.max_array_length),
                            line,
                        )
                        .with_exception("OutOfMemoryError"),
                    ));
                }
                let def = default_value_for(elem);
                self.stack.push(Value::new_array(vec![def; len as usize]));
            }
            OpCode::NewArray2D(elem) => {
                let cols = self.pop_int();
                let rows = self.pop_int();
                if rows < 0 || cols < 0 {
                    return self.raise_exception_jdk(
                        "NegativeArraySizeException",
                        Some(if rows < 0 { rows } else { cols }.to_string()),
                        "2次元配列のサイズに負の数は指定できません（NegativeArraySizeException）".to_string(),
                        line,
                    );
                }
                if (rows as usize).saturating_mul(cols as usize) > self.config.max_array_length {
                    self.finished = true;
                    return Some(VmOutcome::RuntimeError(
                        Diagnostic::runtime(
                            format!("2次元配列の総要素数が上限（{}）を超えています", self.config.max_array_length),
                            line,
                        )
                        .with_exception("OutOfMemoryError"),
                    ));
                }
                let def = default_value_for(elem);
                let mut outer = Vec::with_capacity(rows as usize);
                for _ in 0..rows {
                    outer.push(Value::new_array(vec![def.clone(); cols as usize]));
                }
                self.stack.push(Value::new_array(outer));
            }
            OpCode::BuildArray(count) => {
                let count = count as usize;
                let start = self.stack.len().saturating_sub(count);
                let elems: Vec<Value> = self.stack.drain(start..).collect();
                self.stack.push(Value::new_array(elems));
            }
            OpCode::TagArray(array_type) => {
                if let Some(Value::Array(array)) = self.stack.last() {
                    array.tag(array_type);
                }
            }
            OpCode::BuildList(count) => {
                let count = count as usize;
                let start = self.stack.len().saturating_sub(count);
                let elems: Vec<Value> = self.stack.drain(start..).collect();
                if elems.iter().any(|v| matches!(v, Value::Null)) {
                    if let Err(e) = self.reject_null(&Value::Null, "List.of", line) {
                        return Some(e);
                    }
                }
                let list = Value::new_list(elems);
                if let Value::List(ref rc) = list {
                    self.mark_list_mutability(rc, ListMutability::ListOf);
                }
                self.stack.push(list);
            }
            OpCode::BuildSet(count) => {
                let count = count as usize;
                let start = self.stack.len().saturating_sub(count);
                let raw: Vec<Value> = self.stack.drain(start..).collect();
                match self.build_set_of(raw, line) {
                    Ok(set) => self.stack.push(set),
                    Err(e) => return Some(e),
                }
            }
            OpCode::BuildMap(pair_count) => {
                let total = (pair_count as usize) * 2;
                let start = self.stack.len().saturating_sub(total);
                let raw: Vec<Value> = self.stack.drain(start..).collect();
                match self.build_map_of(&raw, line) {
                    Ok(map) => self.stack.push(map),
                    Err(e) => return Some(e),
                }
            }
            OpCode::ArrayGet => {
                let idx = self.pop_int();
                let target = self.stack.pop().unwrap_or(Value::Null);
                match target {
                    Value::Array(rc) => {
                        let borrow = rc.borrow();
                        if idx < 0 || (idx as usize) >= borrow.len() {
                            let len = borrow.len();
                            drop(borrow);
                            return self.raise_exception_jdk(
                                "ArrayIndexOutOfBoundsException",
                                Some(format!("Index {} out of bounds for length {}", idx, len)),
                                format!(
                                    "配列のインデックス {} が範囲外です（配列の長さ: {}）",
                                    idx, len
                                ),
                                line,
                            );
                        }
                        self.stack.push(borrow[idx as usize].clone());
                    }
                    Value::Null => {
                        return self.raise_exception_jdk(
                            "NullPointerException",
                            Some("Cannot load from array".to_string()),
                            "null の配列にアクセスしようとしました（NullPointerException）".to_string(),
                            line,
                        );
                    }
                    _ => {
                        self.finished = true;
                        return Some(VmOutcome::RuntimeError(Diagnostic::runtime(
                            "配列ではない値にインデックスアクセスしました",
                            line,
                        )));
                    }
                }
            }
            OpCode::ArraySet => {
                let val = self.stack.pop().unwrap_or(Value::Null);
                let idx = self.pop_int();
                let target = self.stack.pop().unwrap_or(Value::Null);
                match target {
                    Value::Array(rc) => {
                        let mut borrow = rc.borrow_mut();
                        if idx < 0 || (idx as usize) >= borrow.len() {
                            let len = borrow.len();
                            drop(borrow);
                            return self.raise_exception_jdk(
                                "ArrayIndexOutOfBoundsException",
                                Some(format!("Index {} out of bounds for length {}", idx, len)),
                                format!(
                                    "配列のインデックス {} が範囲外です（配列の長さ: {}）",
                                    idx, len
                                ),
                                line,
                            );
                        }
                        borrow[idx as usize] = val.clone();
                        self.stack.push(val);
                    }
                    Value::Null => {
                        return self.raise_exception_jdk(
                            "NullPointerException",
                            Some("Cannot store to array".to_string()),
                            "null の配列に代入しようとしました（NullPointerException）".to_string(),
                            line,
                        );
                    }
                    _ => {
                        self.finished = true;
                        return Some(VmOutcome::RuntimeError(Diagnostic::runtime(
                            "配列ではない値にインデックス代入しました",
                            line,
                        )));
                    }
                }
            }
            OpCode::ArrayLen => {
                let target = self.stack.pop().unwrap_or(Value::Null);
                match target {
                    Value::Array(rc) => {
                        self.stack.push(Value::Int(rc.borrow().len() as i32));
                    }
                    Value::Null => {
                        return self.raise_exception_jdk(
                            "NullPointerException",
                            Some("Cannot read the array length".to_string()),
                            "null の配列の length を参照しました（NullPointerException）".to_string(),
                            line,
                        );
                    }
                    _ => {
                        self.finished = true;
                        return Some(VmOutcome::RuntimeError(Diagnostic::runtime(
                            "配列ではない値の length を参照しました",
                            line,
                        )));
                    }
                }
            }
            OpCode::Return => {
                // Return value stays on top of stack
                self.pop_frame();
            }
            OpCode::ReturnVoid => {
                self.pop_frame();
            }
            OpCode::IncLocalInt(slot, delta) => {
                if let Some(outcome) = self.check_local_unbox(frame_idx, slot, line) {
                    return outcome;
                }
                let cur = self.frames[frame_idx].locals[slot as usize].as_int().unwrap_or(0);
                self.frames[frame_idx].locals[slot as usize] = Value::Int(cur.wrapping_add(delta));
            }
            OpCode::IncLocalLong(slot, delta) => {
                if let Some(outcome) = self.check_local_unbox(frame_idx, slot, line) {
                    return outcome;
                }
                let cur = self.frames[frame_idx].locals[slot as usize].as_long().unwrap_or(0);
                self.frames[frame_idx].locals[slot as usize] = Value::Long(cur.wrapping_add(delta as i64));
            }
            OpCode::AddAssignLocalInt(slot) => {
                let rhs = self.pop_int();
                if let Some(outcome) = self.check_local_unbox(frame_idx, slot, line) {
                    return outcome;
                }
                let cur = self.frames[frame_idx].locals[slot as usize].as_int().unwrap_or(0);
                self.frames[frame_idx].locals[slot as usize] = Value::Int(cur.wrapping_add(rhs));
            }
            OpCode::AddAssignLocalLong(slot) => {
                let rhs = self.pop_long();
                if let Some(outcome) = self.check_local_unbox(frame_idx, slot, line) {
                    return outcome;
                }
                let cur = self.frames[frame_idx].locals[slot as usize].as_long().unwrap_or(0);
                self.frames[frame_idx].locals[slot as usize] = Value::Long(cur.wrapping_add(rhs));
            }
            OpCode::AddAssignLocalDouble(slot) => {
                let rhs = self.pop_double();
                if let Some(outcome) = self.check_local_unbox(frame_idx, slot, line) {
                    return outcome;
                }
                let cur = self.frames[frame_idx].locals[slot as usize].as_double().unwrap_or(0.0);
                self.frames[frame_idx].locals[slot as usize] = Value::Double(cur + rhs);
            }
            OpCode::JumpIfGeLocalInt(a, b, offset) => {
                let va = self.frames[frame_idx].locals[a as usize].as_int().unwrap_or(0);
                let vb = self.frames[frame_idx].locals[b as usize].as_int().unwrap_or(0);
                if va >= vb {
                    let next_ip = self.frames[frame_idx].ip as isize + offset as isize;
                    self.frames[frame_idx].ip = next_ip as usize;
                }
            }
            OpCode::JumpIfGtLocalInt(a, b, offset) => {
                let va = self.frames[frame_idx].locals[a as usize].as_int().unwrap_or(0);
                let vb = self.frames[frame_idx].locals[b as usize].as_int().unwrap_or(0);
                if va > vb {
                    let next_ip = self.frames[frame_idx].ip as isize + offset as isize;
                    self.frames[frame_idx].ip = next_ip as usize;
                }
            }
            OpCode::JumpIfGeLocalIntConst(a, k, offset) => {
                let va = self.frames[frame_idx].locals[a as usize].as_int().unwrap_or(0);
                if va >= k {
                    let next_ip = self.frames[frame_idx].ip as isize + offset as isize;
                    self.frames[frame_idx].ip = next_ip as usize;
                }
            }
            OpCode::JumpIfGtLocalIntConst(a, k, offset) => {
                let va = self.frames[frame_idx].locals[a as usize].as_int().unwrap_or(0);
                if va > k {
                    let next_ip = self.frames[frame_idx].ip as isize + offset as isize;
                    self.frames[frame_idx].ip = next_ip as usize;
                }
            }
            OpCode::JumpIfGeLocalLong(a, b, offset) => {
                let va = self.frames[frame_idx].locals[a as usize].as_long().unwrap_or(0);
                let vb = self.frames[frame_idx].locals[b as usize].as_long().unwrap_or(0);
                if va >= vb {
                    let next_ip = self.frames[frame_idx].ip as isize + offset as isize;
                    self.frames[frame_idx].ip = next_ip as usize;
                }
            }
            OpCode::JumpIfGtLocalLong(a, b, offset) => {
                let va = self.frames[frame_idx].locals[a as usize].as_long().unwrap_or(0);
                let vb = self.frames[frame_idx].locals[b as usize].as_long().unwrap_or(0);
                if va > vb {
                    let next_ip = self.frames[frame_idx].ip as isize + offset as isize;
                    self.frames[frame_idx].ip = next_ip as usize;
                }
            }
            OpCode::LoadLocalModIntConst(slot, k) => {
                let va = self.frames[frame_idx].locals[slot as usize].as_int().unwrap_or(0);
                self.stack.push(Value::Int(va.wrapping_rem(k)));
            }
            OpCode::LoadLocalModLongConst(slot, k) => {
                let va = self.frames[frame_idx].locals[slot as usize].as_long().unwrap_or(0);
                self.stack.push(Value::Long(va.wrapping_rem(k as i64)));
            }
            OpCode::ArrayGetLocal(arr_slot, idx_slot) => {
                let idx = self.frames[frame_idx].locals[idx_slot as usize].as_int().unwrap_or(0);
                let target = self.frames[frame_idx].locals[arr_slot as usize].clone();
                match target {
                    Value::Array(rc) => {
                        let borrow = rc.borrow();
                        if idx < 0 || (idx as usize) >= borrow.len() {
                            let len = borrow.len();
                            drop(borrow);
                            return self.raise_exception_jdk(
                                "ArrayIndexOutOfBoundsException",
                                Some(format!("Index {} out of bounds for length {}", idx, len)),
                                format!("配列のインデックス {} が範囲外です（配列の長さ: {}）", idx, len),
                                line,
                            );
                        }
                        self.stack.push(borrow[idx as usize].clone());
                    }
                    Value::Null => {
                        return self.raise_exception_jdk(
                            "NullPointerException",
                            Some("Cannot load from array".to_string()),
                            "null の配列を参照しました（NullPointerException）".to_string(),
                            line,
                        );
                    }
                    _ => {
                        self.finished = true;
                        return Some(VmOutcome::RuntimeError(Diagnostic::runtime(
                            "配列ではない値にインデックスアクセスしました",
                            line,
                        )));
                    }
                }
            }
            OpCode::ArraySetLocalPop(arr_slot, idx_slot) => {
                let val = self.stack.pop().unwrap_or(Value::Null);
                let idx = self.frames[frame_idx].locals[idx_slot as usize].as_int().unwrap_or(0);
                let target = self.frames[frame_idx].locals[arr_slot as usize].clone();
                match target {
                    Value::Array(rc) => {
                        let mut borrow = rc.borrow_mut();
                        if idx < 0 || (idx as usize) >= borrow.len() {
                            let len = borrow.len();
                            drop(borrow);
                            return self.raise_exception_jdk(
                                "ArrayIndexOutOfBoundsException",
                                Some(format!("Index {} out of bounds for length {}", idx, len)),
                                format!("配列のインデックス {} が範囲外です（配列の長さ: {}）", idx, len),
                                line,
                            );
                        }
                        borrow[idx as usize] = val;
                    }
                    Value::Null => {
                        return self.raise_exception_jdk(
                            "NullPointerException",
                            Some("Cannot store to array".to_string()),
                            "null の配列に代入しようとしました（NullPointerException）".to_string(),
                            line,
                        );
                    }
                    _ => {
                        self.finished = true;
                        return Some(VmOutcome::RuntimeError(Diagnostic::runtime(
                            "配列ではない値にインデックス代入しました",
                            line,
                        )));
                    }
                }
            }
        }
        None
    }

    fn exec_builtin(&mut self, builtin: BuiltinId, argc: u8, line: u32) -> Option<VmOutcome> {
        // `ArrayList` などを継承したクラスのオブジェクトが、`List` として使われているとき
        if let Some(i) = self.stack.len().checked_sub(argc as usize) {
            if argc > 0 && matches!(self.stack.get(i), Some(Value::Null)) {
                if let Some(raised) = self.check_receiver(line) {
                    return raised;
                }
            }
            if let Some(Value::Object { class_id, .. }) = self.stack.get(i) {
                let class_id = *class_id;
                if let Some((method, contents)) =
                    collection_method_name(builtin).and_then(|m| Some((m, self.collection_contents(&self.stack[i])?)))
                {
                    if let Some(func_id) = self.find_collection_method(class_id, method, argc) {
                        return self.invoke_function(func_id, argc, line);
                    }
                    self.stack[i] = contents;
                }
            }
        }
        // `Queue<Integer> q = new PriorityQueue<>()` のように、List の操作の対象が PriorityQueue のことがある
        let receiver = self.stack.len().checked_sub(argc as usize);
        if let Some(Value::Native(crate::value::NativeValue::PriorityQueue(rc))) =
            receiver.and_then(|i| self.stack.get(i)).cloned()
        {
            let method = match builtin {
                BuiltinId::ListAdd => "PriorityQueue::add",
                BuiltinId::ListRemove | BuiltinId::ListRemoveValue => "PriorityQueue::remove",
                BuiltinId::ListClear => "PriorityQueue::clear",
                BuiltinId::ListRemoveIf => "PriorityQueue::removeIf",
                _ => "",
            };
            if !method.is_empty() {
                let args: Vec<Value> = self.stack.drain(self.stack.len() - argc as usize..).collect();
                let handlers = self.handlers.len();
                match self.exec_native(method, &args, line) {
                    Ok(_) if builtin == BuiltinId::ListClear || self.handlers.len() != handlers => {}
                    Ok(v) => self.stack.push(v),
                    Err(outcome) => return Some(outcome),
                }
                return None;
            }
            if let Some(slot) = receiver.and_then(|i| self.stack.get_mut(i)) {
                *slot = Value::List(rc.borrow().items.clone());
            }
        }
        // `Collection` 型の変数の中身が Set のとき
        let is_set = matches!(receiver.and_then(|i| self.stack.get(i)), Some(Value::Set(_)));
        let builtin = match builtin {
            BuiltinId::ListAdd if is_set => BuiltinId::SetAdd,
            BuiltinId::ListRemoveValue if is_set => BuiltinId::SetRemove,
            BuiltinId::ListContains if is_set => BuiltinId::SetContains,
            BuiltinId::ListSize if is_set => BuiltinId::SetSize,
            BuiltinId::ListIsEmpty if is_set => BuiltinId::SetIsEmpty,
            BuiltinId::ListClear if is_set => BuiltinId::SetClear,
            other => other,
        };
        if is_set && matches!(builtin, BuiltinId::ListForEach | BuiltinId::ListRemoveIf) {
            let method = if builtin == BuiltinId::ListForEach { "Set::forEach" } else { "Set::removeIf" };
            let args: Vec<Value> = self.stack.drain(self.stack.len() - argc as usize..).collect();
            let handlers = self.handlers.len();
            match self.exec_native(method, &args, line) {
                Ok(v) if self.handlers.len() == handlers && builtin == BuiltinId::ListRemoveIf => self.stack.push(v),
                Ok(_) => {}
                Err(outcome) => return Some(outcome),
            }
            return None;
        }
        match builtin {
            BuiltinId::IoPrintlnEmpty => self.append_output("\n", false, line),
            BuiltinId::IoPrintln => {
                let val = self.stack.pop().unwrap_or(Value::Null);
                let mut s = match self.format_element_with_tostring(&val, line) {
                    Ok(s) => s,
                    Err(e) => return Some(e),
                };
                s.push('\n');
                self.append_output(&s, false, line)
            }
            BuiltinId::IoPrint => {
                let val = self.stack.pop().unwrap_or(Value::Null);
                let s = match self.format_element_with_tostring(&val, line) {
                    Ok(s) => s,
                    Err(e) => return Some(e),
                };
                self.append_output(&s, false, line)
            }
            BuiltinId::IoPrintf => {
                let count = argc as usize;
                let start = self.stack.len().saturating_sub(count);
                let args: Vec<Value> = self.stack.drain(start..).collect();
                if let Some(Value::Null) = args.first() {
                    return self.reject_null(&Value::Null, "String.format の書式", line).err();
                }
                let fmt = args.first().map(|v| self.format_value(v)).unwrap_or_default();
                let args = match self.printf_args(&fmt, args.get(1..).unwrap_or_default(), line) {
                    Ok(args) => args,
                    Err(e) => return Some(e),
                };
                match format_java_printf(&fmt, &args, &self.locale, |v| self.format_value(v)) {
                    Ok(formatted) => self.append_output(&formatted, false, line),
                    Err((partial, ex_type, msg)) => {
                        if !partial.is_empty() {
                            if let Some(out_err) = self.append_output(&partial, false, line) {
                                return Some(out_err);
                            }
                        }
                        self.raise_exception(ex_type, msg, line)
                    }
                }
            }
            BuiltinId::IoReadln => {
                match self.next_input_line(line) {
                    Ok(text) => {
                        self.stack.push(text);
                        None
                    }
                    Err(Some(outcome)) => Some(outcome),
                    Err(None) if !self.sync_bases.is_empty() => Some(self.cannot_wait_here(line)),
                    Err(None) => {
                        self.waiting_for_input = true;
                        Some(VmOutcome::WaitingForInput { prompt: None })
                    }
                }
            }
            BuiltinId::IoReadlnPrompt => {
                let prompt = self.stack.pop().unwrap_or(Value::Null).to_java_string();
                let is_waiting = self.line_reader.as_ref().is_none_or(|r| r.borrow().pos >= r.borrow().chars.len())
                    && self.replaced_input.is_none()
                    && self.typed_input.is_empty()
                    && self.waits_for_typing();
                if is_waiting && self.sync_bases.is_empty() {
                    self.waiting_for_input = true;
                    return Some(VmOutcome::WaitingForInput { prompt: Some(prompt) });
                }
                if let Some(outcome) = self.append_output(&prompt, false, line) {
                    return Some(outcome);
                }
                match self.next_input_line(line) {
                    Ok(text) => {
                        self.stack.push(text);
                        None
                    }
                    Err(Some(outcome)) => Some(outcome),
                    Err(None) => Some(self.cannot_wait_here(line)),
                }
            }
            BuiltinId::IntegerParseInt => {
                let val = self.stack.pop().unwrap_or(Value::Null);
                match val {
                    Value::Str(s) => match ascii_digits(&s).parse::<i32>() {
                        Ok(n) => {
                            self.stack.push(Value::Int(n));
                            None
                        }
                        Err(_) => self.raise_exception_jdk(
                            "NumberFormatException",
                            Some(format!("For input string: \"{}\"", s)),
                            format!(
                                "文字列 '{}' を int 型の整数に変換できません（NumberFormatException）",
                                s
                            ),
                            line,
                        ),
                    },
                    _ => self.raise_exception_jdk(
                        "NumberFormatException",
                        Some("Cannot parse null string".to_string()),
                        "null を int 型の整数に変換できません（NumberFormatException）".to_string(),
                        line,
                    ),
                }
            }
            BuiltinId::DoubleParseDouble => {
                let val = self.stack.pop().unwrap_or(Value::Null);
                match val {
                    Value::Str(s) => match crate::format_check::parse_double(&s) {
                        Some(d) => {
                            self.stack.push(Value::Double(d));
                            None
                        }
                        None => self.raise_exception_jdk(
                            "NumberFormatException",
                            Some(crate::format_check::double_error(&s)),
                            format!(
                                "文字列 '{}' を double 型の小数に変換できません（NumberFormatException）",
                                s
                            ),
                            line,
                        ),
                    },
                    _ => self.raise_exception_jdk(
                        "NullPointerException",
                        Some("Cannot invoke \"String.length()\" because \"in\" is null".to_string()),
                        "null を double 型の小数に変換できません（NullPointerException）".to_string(),
                        line,
                    ),
                }
            }
            BuiltinId::MathAbsInt => {
                let a = self.pop_int();
                self.stack.push(Value::Int(a.wrapping_abs()));
                None
            }
            BuiltinId::MathAbsDouble => {
                let a = self.pop_double();
                self.stack.push(Value::Double(a.abs()));
                None
            }
            BuiltinId::MathMaxInt => {
                let b = self.pop_int();
                let a = self.pop_int();
                self.stack.push(Value::Int(a.max(b)));
                None
            }
            BuiltinId::MathMaxDouble => {
                let b = self.pop_double();
                let a = self.pop_double();
                self.stack.push(Value::Double(java_max(a, b)));
                None
            }
            BuiltinId::MathMinInt => {
                let b = self.pop_int();
                let a = self.pop_int();
                self.stack.push(Value::Int(a.min(b)));
                None
            }
            BuiltinId::MathMinDouble => {
                let b = self.pop_double();
                let a = self.pop_double();
                self.stack.push(Value::Double(-java_max(-a, -b)));
                None
            }
            BuiltinId::MathSqrt => {
                let a = self.pop_double();
                self.stack.push(Value::Double(a.sqrt()));
                None
            }
            BuiltinId::MathPow => {
                let b = self.pop_double();
                let a = self.pop_double();
                self.stack.push(Value::Double(a.powf(b)));
                None
            }
            BuiltinId::MathFloor => {
                let a = self.pop_double();
                self.stack.push(Value::Double(a.floor()));
                None
            }
            BuiltinId::MathCeil => {
                let a = self.pop_double();
                self.stack.push(Value::Double(a.ceil()));
                None
            }
            BuiltinId::MathRound => {
                let a = self.pop_double();
                let rounded = java_round(a) as i64;
                self.stack.push(Value::Long(rounded));
                None
            }
            BuiltinId::MathRandom => {
                let r = self.next_random_f64();
                self.stack.push(Value::Double(r));
                None
            }
            BuiltinId::ArraysToString => {
                let val = self.stack.pop().unwrap_or(Value::Null);
                match self.format_array_to_string(&val, false, line) {
                    Ok(s) => {
                        self.stack.push(Value::str(s));
                        None
                    }
                    Err(e) => Some(e),
                }
            }
            BuiltinId::ArraysDeepToString => {
                let val = self.stack.pop().unwrap_or(Value::Null);
                match self.format_array_to_string(&val, true, line) {
                    Ok(s) => {
                        self.stack.push(Value::str(s));
                        None
                    }
                    Err(e) => Some(e),
                }
            }
            BuiltinId::ArraysSort => {
                let val = self.stack.pop().unwrap_or(Value::Null);
                match val {
                    Value::Array(rc) => {
                        let mut elems = self.remember_items(rc.borrow().clone());
                        if let Err(e) = self.sort_values_natural(&mut elems, line) {
                            return Some(e);
                        }
                        *rc.borrow_mut() = elems;
                        None
                    }
                    Value::Null => self.raise_exception_jdk(
                        "NullPointerException",
                        Some("Cannot read the array length because \"a\" is null".to_string()),
                        "null に対して Arrays.sort を呼び出しました（NullPointerException）".to_string(),
                        line,
                    ),
                    _ => None,
                }
            }
            BuiltinId::StrLength => {
                let s = match self.pop_non_null_string(line, "length") {
                    Ok(s) => s,
                    Err(e) => return e,
                };
                self.stack.push(Value::Int(utf16_len(&s) as i32));
                None
            }
            BuiltinId::StrIsEmpty => {
                let s = match self.pop_non_null_string(line, "isEmpty") {
                    Ok(s) => s,
                    Err(e) => return e,
                };
                self.stack.push(Value::Bool(s.is_empty()));
                None
            }
            BuiltinId::StrToUpperCase => {
                let s = match self.pop_text(line, "toUpperCase") {
                    Ok(s) => s,
                    Err(e) => return e,
                };
                self.push_text(&s, s.to_uppercase());
                None
            }
            BuiltinId::StrToLowerCase => {
                let s = match self.pop_text(line, "toLowerCase") {
                    Ok(s) => s,
                    Err(e) => return e,
                };
                self.push_text(&s, s.to_lowercase());
                None
            }
            BuiltinId::StrTrim => {
                let s = match self.pop_text(line, "trim") {
                    Ok(s) => s,
                    Err(e) => return e,
                };
                self.push_text(&s, s.trim_matches(|c| c <= ' ').to_string());
                None
            }
            BuiltinId::StrCharAt => {
                let idx = self.pop_int();
                let s = match self.pop_non_null_string(line, "charAt") {
                    Ok(s) => s,
                    Err(e) => return e,
                };
                let ulen = utf16_len(&s);
                if idx < 0 || (idx as usize) >= ulen {
                    return self.raise_exception_jdk(
                        "StringIndexOutOfBoundsException",
                        Some(format!("Index {} out of bounds for length {}", idx, ulen)),
                        format!("charAt({}) が文字列の範囲外です（長さ: {}）", idx, ulen),
                        line,
                    );
                }
                let ch = utf16_char_at(&s, idx as usize).unwrap_or(0);
                self.stack.push(Value::Char(ch));
                None
            }
            BuiltinId::StrSubstring1 => {
                let begin = self.pop_int();
                let s = match self.pop_text(line, "substring") {
                    Ok(s) => s,
                    Err(e) => return e,
                };
                let ulen = utf16_len(&s);
                if begin < 0 || (begin as usize) > ulen {
                    return self.raise_exception_jdk(
                        "StringIndexOutOfBoundsException",
                        Some(format!("Range [{}, {}) out of bounds for length {}", begin, ulen, ulen)),
                        format!("substring({}) が文字列の範囲外です（長さ: {}）", begin, ulen),
                        line,
                    );
                }
                let sub = utf16_substring(&s, begin as usize, ulen).unwrap_or_default();
                self.push_text(&s, sub);
                None
            }
            BuiltinId::StrSubstring2 => {
                let end = self.pop_int();
                let begin = self.pop_int();
                let s = match self.pop_text(line, "substring") {
                    Ok(s) => s,
                    Err(e) => return e,
                };
                let ulen = utf16_len(&s);
                if begin < 0 || end < begin || (end as usize) > ulen {
                    return self.raise_exception_jdk(
                        "StringIndexOutOfBoundsException",
                        Some(format!("Range [{}, {}) out of bounds for length {}", begin, end, ulen)),
                        format!(
                            "substring({}, {}) が文字列の範囲外です（長さ: {}）",
                            begin, end, ulen
                        ),
                        line,
                    );
                }
                let sub = utf16_substring(&s, begin as usize, end as usize).unwrap_or_default();
                self.push_text(&s, sub);
                None
            }
            BuiltinId::StrEquals => {
                let other = self.stack.pop().unwrap_or(Value::Null);
                let s = match self.pop_non_null_string(line, "equals") {
                    Ok(s) => s,
                    Err(e) => return e,
                };
                let res = matches!(other, Value::Str(ref o) if **o == s);
                self.stack.push(Value::Bool(res));
                None
            }
            BuiltinId::StrEqualsIgnoreCase => {
                let other = self.stack.pop().unwrap_or(Value::Null);
                let s = match self.pop_non_null_string(line, "equalsIgnoreCase") {
                    Ok(s) => s,
                    Err(e) => return e,
                };
                let res = matches!(other, Value::Str(ref o) if o.to_lowercase() == s.to_lowercase());
                self.stack.push(Value::Bool(res));
                None
            }
            BuiltinId::StrContains => {
                let sub = match self.pop_non_null_string(line, "contains の引数") {
                    Ok(s) => s,
                    Err(e) => return e,
                };
                let s = match self.pop_non_null_string(line, "contains") {
                    Ok(s) => s,
                    Err(e) => return e,
                };
                self.stack.push(Value::Bool(s.contains(&sub)));
                None
            }
            BuiltinId::StrIndexOf => {
                let sub = match self.pop_non_null_string(line, "indexOf の引数") {
                    Ok(s) => s,
                    Err(e) => return e,
                };
                let s = match self.pop_non_null_string(line, "indexOf") {
                    Ok(s) => s,
                    Err(e) => return e,
                };
                let idx = utf16_index_of(&s, &sub, 0);
                self.stack.push(Value::Int(idx));
                None
            }
            BuiltinId::StrReplace => {
                let replacement = match self.pop_non_null_string(line, "replace の第2引数") {
                    Ok(s) => s,
                    Err(e) => return e,
                };
                let target = match self.pop_non_null_string(line, "replace の第1引数") {
                    Ok(s) => s,
                    Err(e) => return e,
                };
                let s = match self.pop_text(line, "replace") {
                    Ok(s) => s,
                    Err(e) => return e,
                };
                self.push_text(&s, s.replace(&target, &replacement));
                None
            }
            BuiltinId::StrSplit => {
                let sep = match self.pop_non_null_string(line, "split の引数") {
                    Ok(s) => s,
                    Err(e) => return e,
                };
                let s = match self.pop_non_null_string(line, "split") {
                    Ok(s) => s,
                    Err(e) => return e,
                };
                if let Some(raised) = crate::stdlib_regex::check_pattern(self, &sep, 0, line) {
                    return raised;
                }
                let parts: Vec<Value> = crate::stdlib_regex::regex_split_limit(&sep, 0, &s, 0)
                    .into_iter()
                    .map(Value::str)
                    .collect();
                self.stack.push(Value::new_array(parts));
                None
            }
            BuiltinId::StrFormat => {
                let count = argc as usize;
                let start = self.stack.len().saturating_sub(count);
                let args: Vec<Value> = self.stack.drain(start..).collect();
                if let Some(Value::Null) = args.first() {
                    return self.reject_null(&Value::Null, "String.format の書式", line).err();
                }
                let fmt = args.first().map(|v| self.format_value(v)).unwrap_or_default();
                let args = match self.printf_args(&fmt, args.get(1..).unwrap_or_default(), line) {
                    Ok(args) => args,
                    Err(e) => return Some(e),
                };
                match format_java_printf(&fmt, &args, &self.locale, |v| self.format_value(v)) {
                    Ok(formatted) => {
                        self.stack.push(Value::str(formatted));
                        None
                    }
                    Err((_, ex_type, msg)) => self.raise_exception(ex_type, msg, line),
                }
            }
            BuiltinId::StrStrip => {
                let s = match self.pop_text(line, "strip") {
                    Ok(s) => s,
                    Err(e) => return e,
                };
                self.push_text(&s, s.trim_matches(is_java_space).to_string());
                None
            }
            BuiltinId::StrStripLeading => {
                let s = match self.pop_text(line, "stripLeading") {
                    Ok(s) => s,
                    Err(e) => return e,
                };
                self.push_text(&s, s.trim_start_matches(is_java_space).to_string());
                None
            }
            BuiltinId::StrStripTrailing => {
                let s = match self.pop_text(line, "stripTrailing") {
                    Ok(s) => s,
                    Err(e) => return e,
                };
                self.push_text(&s, s.trim_end_matches(is_java_space).to_string());
                None
            }
            BuiltinId::StrIsBlank => {
                let s = match self.pop_non_null_string(line, "isBlank") {
                    Ok(s) => s,
                    Err(e) => return e,
                };
                self.stack.push(Value::Bool(s.trim().is_empty()));
                None
            }
            BuiltinId::StrStartsWith => {
                let prefix = match self.pop_non_null_string(line, "startsWith の引数") {
                    Ok(s) => s,
                    Err(e) => return e,
                };
                let s = match self.pop_non_null_string(line, "startsWith") {
                    Ok(s) => s,
                    Err(e) => return e,
                };
                self.stack.push(Value::Bool(s.starts_with(&prefix)));
                None
            }
            BuiltinId::StrEndsWith => {
                let suffix = match self.pop_non_null_string(line, "endsWith の引数") {
                    Ok(s) => s,
                    Err(e) => return e,
                };
                let s = match self.pop_non_null_string(line, "endsWith") {
                    Ok(s) => s,
                    Err(e) => return e,
                };
                self.stack.push(Value::Bool(s.ends_with(&suffix)));
                None
            }
            BuiltinId::StrRepeat => {
                let count = self.pop_int();
                let s = match self.pop_text(line, "repeat") {
                    Ok(s) => s,
                    Err(e) => return e,
                };
                if count < 0 {
                    return self.raise_exception_jdk(
                        "IllegalArgumentException",
                        Some(format!("count is negative: {}", count)),
                        format!("String.repeat に負の回数（{}）は指定できません", count),
                        line,
                    );
                }
                self.push_text(&s, s.repeat((count as usize).min(100_000)));
                None
            }
            BuiltinId::ListNew => {
                let list = Value::new_list(Vec::new());
                if let Value::List(ref rc) = list {
                    self.mark_list_mutable(rc);
                }
                self.stack.push(list);
                None
            }
            BuiltinId::ListCopy => {
                let cloned = match self.stack.pop().unwrap_or(Value::Null) {
                    Value::Int(n) if n >= 0 => Vec::new(),
                    Value::Int(n) => {
                        return self.raise_exception("IllegalArgumentException", format!("Illegal Capacity: {n}"), line);
                    }
                    Value::List(rc) => rc.borrow().clone(),
                    Value::Set(rc) => rc.borrow().to_vec(),
                    Value::Native(crate::value::NativeValue::PriorityQueue(rc)) => rc.borrow().items.borrow().clone(),
                    _ => {
                        return self.raise_exception_jdk(
                            "NullPointerException",
                            Some("Cannot invoke \"java.util.Collection.toArray()\" because \"c\" is null".to_string()),
                            "null を ArrayList コンストラクタに渡しました（NullPointerException）".to_string(),
                            line,
                        );
                    }
                };
                let list = Value::new_list(cloned);
                if let Value::List(ref rc) = list {
                    self.mark_list_mutable(rc);
                }
                self.stack.push(list);
                None
            }
            BuiltinId::ListAdd => {
                let val = self.stack.pop().unwrap_or(Value::Null);
                let list = match self.pop_non_null_list(line, "add") {
                    Ok(l) => l,
                    Err(e) => return e,
                };
                if let Err(e) = self.reject_list_null(&list, &val, true, line) {
                    return Some(e);
                }
                if let Err(e) = self.check_list_structural_edit(&list, line) {
                    return e;
                }
                list.borrow_mut().push(val);
                self.stack.push(Value::Bool(true));
                None
            }
            BuiltinId::ListAddAt => {
                let val = self.stack.pop().unwrap_or(Value::Null);
                let idx = self.pop_int();
                let list = match self.pop_non_null_list(line, "add") {
                    Ok(l) => l,
                    Err(e) => return e,
                };
                if let Err(e) = self.check_list_structural_edit(&list, line) {
                    return e;
                }
                let mut borrow = list.borrow_mut();
                if idx < 0 || (idx as usize) > borrow.len() {
                    let len = borrow.len();
                    drop(borrow);
                    return self.raise_exception_jdk(
                        "IndexOutOfBoundsException",
                        Some(format!("Index: {}, Size: {}", idx, len)),
                        format!("List.add({}) のインデックスが範囲外です（サイズ: {}）", idx, len),
                        line,
                    );
                }
                borrow.insert(idx as usize, val);
                None
            }
            BuiltinId::ListGet => {
                let idx = self.pop_int();
                let list = match self.pop_non_null_list(line, "get") {
                    Ok(l) => l,
                    Err(e) => return e,
                };
                let borrow = list.borrow();
                if idx < 0 || (idx as usize) >= borrow.len() {
                    let len = borrow.len();
                    drop(borrow);
                    let (ex_type, message) = match list.list_kind.get() {
                        Some(ListMutability::ListOf) if (1..=2).contains(&len) => {
                            ("IndexOutOfBoundsException", format!("Index: {idx} Size: {len}"))
                        }
                        Some(ListMutability::Stack) => {
                            ("ArrayIndexOutOfBoundsException", format!("Array index out of range: {idx}"))
                        }
                        Some(ListMutability::ListOf | ListMutability::Snapshot | ListMutability::FixedSize) => {
                            ("ArrayIndexOutOfBoundsException", format!("Index {idx} out of bounds for length {len}"))
                        }
                        _ => ("IndexOutOfBoundsException", format!("Index {idx} out of bounds for length {len}")),
                    };
                    return self.raise_exception_jdk(
                        ex_type,
                        Some(message),
                        format!("List.get({}) のインデックスが範囲外です（サイズ: {}）", idx, len),
                        line,
                    );
                }
                self.stack.push(borrow[idx as usize].clone());
                None
            }
            BuiltinId::ListSet => {
                let val = self.stack.pop().unwrap_or(Value::Null);
                let idx = self.pop_int();
                let list = match self.pop_non_null_list(line, "set") {
                    Ok(l) => l,
                    Err(e) => return e,
                };
                if let Err(e) = self.check_list_element_edit(&list, line) {
                    return e;
                }
                let mut borrow = list.borrow_mut();
                if idx < 0 || (idx as usize) >= borrow.len() {
                    let len = borrow.len();
                    drop(borrow);
                    return self.raise_exception_jdk(
                        "IndexOutOfBoundsException",
                        Some(format!("Index {} out of bounds for length {}", idx, len)),
                        format!("List.set({}) のインデックスが範囲外です（サイズ: {}）", idx, len),
                        line,
                    );
                }
                let old = std::mem::replace(&mut borrow[idx as usize], val);
                self.stack.push(old);
                None
            }
            BuiltinId::ListRemove if self.is_deque_at(1) => return self.exec_builtin(BuiltinId::ListRemoveValue, argc, line),
            BuiltinId::ListRemove => {
                let idx = self.pop_int();
                let list = match self.pop_non_null_list(line, "remove") {
                    Ok(l) => l,
                    Err(e) => return e,
                };
                if let Err(e) = self.check_list_structural_edit(&list, line) {
                    return e;
                }
                let mut borrow = list.borrow_mut();
                if idx < 0 || (idx as usize) >= borrow.len() {
                    let len = borrow.len();
                    drop(borrow);
                    return self.raise_exception_jdk(
                        "IndexOutOfBoundsException",
                        Some(format!("Index {} out of bounds for length {}", idx, len)),
                        format!("List.remove({}) のインデックスが範囲外です（サイズ: {}）", idx, len),
                        line,
                    );
                }
                let removed = borrow.remove(idx as usize);
                self.stack.push(removed);
                None
            }
            BuiltinId::ListRemoveValue => {
                let target = self.stack.pop().unwrap_or(Value::Null);
                let list = match self.pop_non_null_list(line, "remove") {
                    Ok(l) => l,
                    Err(e) => return e,
                };
                if let Err(e) = self.check_list_resizable(&list, line) {
                    return e;
                }
                let elems = list.borrow().clone();
                let mut found_pos = None;
                for (i, v) in elems.iter().enumerate() {
                    match self.values_equal_vm(v, &target, line) {
                        Ok(true) => {
                            found_pos = Some(i);
                            break;
                        }
                        Ok(false) => {}
                        Err(e) => return Some(e),
                    }
                }
                if let Some(pos) = found_pos {
                    list.borrow_mut().remove(pos);
                    self.note_structural_change(&list);
                    self.stack.push(Value::Bool(true));
                } else {
                    self.stack.push(Value::Bool(false));
                }
                None
            }
            BuiltinId::ListSize => {
                let list = match self.pop_non_null_list(line, "size") {
                    Ok(l) => l,
                    Err(e) => return e,
                };
                self.stack.push(Value::Int(list.borrow().len() as i32));
                None
            }
            BuiltinId::ListIsEmpty => {
                let list = match self.pop_non_null_list(line, "isEmpty") {
                    Ok(l) => l,
                    Err(e) => return e,
                };
                self.stack.push(Value::Bool(list.borrow().is_empty()));
                None
            }
            BuiltinId::ListContains => {
                let target = self.stack.pop().unwrap_or(Value::Null);
                let list = match self.pop_non_null_list(line, "contains") {
                    Ok(l) => l,
                    Err(e) => return e,
                };
                if let Err(e) = self.reject_list_null(&list, &target, false, line) {
                    return Some(e);
                }
                let elems = list.borrow().clone();
                let mut found = false;
                for v in &elems {
                    match self.values_equal_vm(v, &target, line) {
                        Ok(true) => {
                            found = true;
                            break;
                        }
                        Ok(false) => {}
                        Err(e) => return Some(e),
                    }
                }
                self.stack.push(Value::Bool(found));
                None
            }
            BuiltinId::ListClear => {
                let list = match self.pop_non_null_list(line, "clear") {
                    Ok(l) => l,
                    Err(e) => return e,
                };
                if let Err(e) = self.check_list_structural_edit(&list, line) {
                    return e;
                }
                list.borrow_mut().clear();
                None
            }
            BuiltinId::ListModCount => {
                let list = match self.pop_non_null_list(line, "iterator") {
                    Ok(l) => l,
                    Err(e) => return e,
                };
                let mc = self.current_list_mod_count(&list);
                self.stack.push(Value::Long(mc as i64));
                None
            }
            BuiltinId::ListCheckModCount => {
                let expected = self.pop_long() as u64;
                let list = match self.pop_non_null_list(line, "iterator") {
                    Ok(l) => l,
                    Err(e) => return e,
                };
                let actual = self.current_list_mod_count(&list);
                if actual != expected {
                    return self.raise_exception_jdk(
                        "ConcurrentModificationException",
                        None,
                        "反復処理中にコレクションの構造が変更されました（ConcurrentModificationException）".to_string(),
                        line,
                    );
                }
                None
            }
            BuiltinId::SetNew => {
                self.stack.push(Value::new_set(Vec::new()));
                None
            }
            BuiltinId::SetCopy => {
                let src = self.stack.pop().unwrap_or(Value::Null);
                let raw = match src {
                    Value::Int(n) => match self.new_hash_set(n, line) {
                        Ok(set) => {
                            self.stack.push(set);
                            return None;
                        }
                        Err(e) => return Some(e),
                    },
                    Value::List(rc) => rc.borrow().clone(),
                    Value::Set(rc) => rc.borrow().to_vec(),
                    Value::Native(crate::value::NativeValue::PriorityQueue(rc)) => rc.borrow().items.borrow().clone(),
                    _ => {
                        return self.raise_exception_jdk(
                            "NullPointerException",
                            Some("Cannot invoke \"java.util.Collection.size()\" because \"c\" is null".to_string()),
                            "null を HashSet コンストラクタに渡しました".to_string(),
                            line,
                        );
                    }
                };
                let mut set = crate::hash_table::JavaHashSet::new();
                set.set_initial_capacity(crate::hash_table::capacity_for(raw.len()).max(16));
                let set = Rc::new(RefCell::new(set));
                for v in raw {
                    if let Err(e) = self.set_add(&set, v, line) {
                        return Some(e);
                    }
                }
                self.stack.push(Value::Set(set));
                None
            }
            BuiltinId::SetAdd => {
                let val = self.stack.pop().unwrap_or(Value::Null);
                let set = match self.pop_non_null_set(line, "add") {
                    Ok(s) => s,
                    Err(e) => return e,
                };
                if set.borrow().immutable {
                    return self.raise_exception_jdk(
                        "UnsupportedOperationException",
                        None,
                        "不変の Set に対して add はできません（UnsupportedOperationException）".to_string(),
                        line,
                    );
                }
                let added = match self.set_add(&set, val, line) {
                    Ok(b) => b,
                    Err(e) => return Some(e),
                };
                self.stack.push(Value::Bool(added));
                None
            }
            BuiltinId::SetRemove => {
                let val = self.stack.pop().unwrap_or(Value::Null);
                let set = match self.pop_non_null_set(line, "remove") {
                    Ok(s) => s,
                    Err(e) => return e,
                };
                if set.borrow().immutable {
                    return self.raise_exception_jdk(
                        "UnsupportedOperationException",
                        None,
                        "不変の Set に対して remove はできません（UnsupportedOperationException）".to_string(),
                        line,
                    );
                }
                let removed = match self.set_remove(&set, &val, line) {
                    Ok(b) => b,
                    Err(e) => return Some(e),
                };
                self.stack.push(Value::Bool(removed));
                None
            }
            BuiltinId::SetContains => {
                let val = self.stack.pop().unwrap_or(Value::Null);
                let set = match self.pop_non_null_set(line, "contains") {
                    Ok(s) => s,
                    Err(e) => return e,
                };
                if set.borrow().rejects_null {
                    if let Err(e) = self.reject_null(&val, "Set.of で作った Set の contains", line) {
                        return Some(e);
                    }
                }
                let h = match self.set_key_hash(&set, &val, line) {
                    Ok(h) => h,
                    Err(e) => return Some(e),
                };
                let found = match set
                    .borrow()
                    .contains_with_hash(h, &val, |a, b| self.values_equal_vm(a, b, line))
                {
                    Ok(b) => b,
                    Err(e) => return Some(e),
                };
                self.stack.push(Value::Bool(found));
                None
            }
            BuiltinId::SetSize => {
                let set = match self.pop_non_null_set(line, "size") {
                    Ok(s) => s,
                    Err(e) => return e,
                };
                self.stack.push(Value::Int(set.borrow().len() as i32));
                None
            }
            BuiltinId::SetIsEmpty => {
                let set = match self.pop_non_null_set(line, "isEmpty") {
                    Ok(s) => s,
                    Err(e) => return e,
                };
                self.stack.push(Value::Bool(set.borrow().is_empty()));
                None
            }
            BuiltinId::SetClear => {
                let set = match self.pop_non_null_set(line, "clear") {
                    Ok(s) => s,
                    Err(e) => return e,
                };
                if set.borrow().immutable {
                    return self.raise_exception_jdk(
                        "UnsupportedOperationException",
                        None,
                        "不変の Set に対して clear はできません（UnsupportedOperationException）".to_string(),
                        line,
                    );
                }
                set.borrow_mut().clear();
                None
            }
            // `Collection` 型の変数の中身が、Set 以外のとき
            BuiltinId::SetToList if matches!(self.stack.last(), Some(Value::List(_))) => None,
            BuiltinId::SetToList => {
                let set = match self.pop_non_null_set(line, "iterator") {
                    Ok(s) => s,
                    Err(e) => return e,
                };
                let cloned = set.borrow().to_vec();
                let list = Value::new_list(cloned);
                if let Value::List(ref rc) = list {
                    let _ = rc.backing_set.set(set);
                }
                self.stack.push(list);
                None
            }
            BuiltinId::MapNew => {
                self.stack.push(Value::new_map(Vec::new()));
                None
            }
            BuiltinId::MapPut => {
                let val = self.stack.pop().unwrap_or(Value::Null);
                let key = self.stack.pop().unwrap_or(Value::Null);
                let map = match self.pop_non_null_map(line, "put") {
                    Ok(m) => m,
                    Err(e) => return e,
                };
                if map.borrow().immutable {
                    return self.raise_exception_jdk(
                        "UnsupportedOperationException",
                        None,
                        "不変の Map に対して put はできません（UnsupportedOperationException）".to_string(),
                        line,
                    );
                }
                if let Err(e) = self.reject_map_null(&map, &[&key, &val], line) {
                    return Some(e);
                }
                let old = match self.map_put(&map, key, val, line) {
                    Ok(v) => v.unwrap_or(Value::Null),
                    Err(e) => return Some(e),
                };
                self.stack.push(old);
                None
            }
            BuiltinId::MapGet => {
                let key = self.stack.pop().unwrap_or(Value::Null);
                let map = match self.pop_non_null_map(line, "get") {
                    Ok(m) => m,
                    Err(e) => return e,
                };
                if let Err(e) = self.reject_map_null(&map, &[&key], line) {
                    return Some(e);
                }
                let h = match self.map_key_hash(&map, &key, line) {
                    Ok(h) => h,
                    Err(e) => return Some(e),
                };
                let res = match map
                    .borrow()
                    .get_with_hash(h, &key, |a, b| self.values_equal_vm(a, b, line))
                {
                    Ok(v) => v.unwrap_or(Value::Null),
                    Err(e) => return Some(e),
                };
                if let Err(e) = map.borrow_mut().touch(h, &key, |a, b| self.values_equal_vm(a, b, line)) {
                    return Some(e);
                }
                self.stack.push(res);
                None
            }
            BuiltinId::MapGetOrDefault => {
                let default_val = self.stack.pop().unwrap_or(Value::Null);
                let key = self.stack.pop().unwrap_or(Value::Null);
                let map = match self.pop_non_null_map(line, "getOrDefault") {
                    Ok(m) => m,
                    Err(e) => return e,
                };
                if let Err(e) = self.reject_map_null(&map, &[&key], line) {
                    return Some(e);
                }
                let h = match self.map_key_hash(&map, &key, line) {
                    Ok(h) => h,
                    Err(e) => return Some(e),
                };
                let res = match map
                    .borrow()
                    .get_with_hash(h, &key, |a, b| self.values_equal_vm(a, b, line))
                {
                    Ok(v) => v.unwrap_or(default_val),
                    Err(e) => return Some(e),
                };
                if let Err(e) = map.borrow_mut().touch(h, &key, |a, b| self.values_equal_vm(a, b, line)) {
                    return Some(e);
                }
                self.stack.push(res);
                None
            }
            BuiltinId::MapContainsKey => {
                let key = self.stack.pop().unwrap_or(Value::Null);
                let map = match self.pop_non_null_map(line, "containsKey") {
                    Ok(m) => m,
                    Err(e) => return e,
                };
                if let Err(e) = self.reject_map_null(&map, &[&key], line) {
                    return Some(e);
                }
                let h = match self.map_key_hash(&map, &key, line) {
                    Ok(h) => h,
                    Err(e) => return Some(e),
                };
                let found = match map
                    .borrow()
                    .get_with_hash(h, &key, |a, b| self.values_equal_vm(a, b, line))
                {
                    Ok(v) => v.is_some(),
                    Err(e) => return Some(e),
                };
                self.stack.push(Value::Bool(found));
                None
            }
            BuiltinId::MapContainsValue => {
                let val = self.stack.pop().unwrap_or(Value::Null);
                let map = match self.pop_non_null_map(line, "containsValue") {
                    Ok(m) => m,
                    Err(e) => return e,
                };
                if let Err(e) = self.reject_map_null(&map, &[&val], line) {
                    return Some(e);
                }
                let vals = map.borrow().values();
                let mut found = false;
                for v in &vals {
                    match self.values_equal_vm(v, &val, line) {
                        Ok(true) => {
                            found = true;
                            break;
                        }
                        Ok(false) => {}
                        Err(e) => return Some(e),
                    }
                }
                self.stack.push(Value::Bool(found));
                None
            }
            BuiltinId::MapRemove => {
                let key = self.stack.pop().unwrap_or(Value::Null);
                let map = match self.pop_non_null_map(line, "remove") {
                    Ok(m) => m,
                    Err(e) => return e,
                };
                if map.borrow().immutable {
                    return self.raise_exception_jdk(
                        "UnsupportedOperationException",
                        None,
                        "不変の Map に対して remove はできません（UnsupportedOperationException）".to_string(),
                        line,
                    );
                }
                let h = match self.map_key_hash(&map, &key, line) {
                    Ok(h) => h,
                    Err(e) => return Some(e),
                };
                let old = match map
                    .borrow_mut()
                    .remove_with_hash(h, &key, |a, b| self.values_equal_vm(a, b, line))
                {
                    Ok(v) => v.unwrap_or(Value::Null),
                    Err(e) => return Some(e),
                };
                self.stack.push(old);
                None
            }
            BuiltinId::MapSize => {
                let map = match self.pop_non_null_map(line, "size") {
                    Ok(m) => m,
                    Err(e) => return e,
                };
                self.stack.push(Value::Int(map.borrow().len() as i32));
                None
            }
            BuiltinId::MapIsEmpty => {
                let map = match self.pop_non_null_map(line, "isEmpty") {
                    Ok(m) => m,
                    Err(e) => return e,
                };
                self.stack.push(Value::Bool(map.borrow().is_empty()));
                None
            }
            BuiltinId::MapClear => {
                let map = match self.pop_non_null_map(line, "clear") {
                    Ok(m) => m,
                    Err(e) => return e,
                };
                if map.borrow().immutable {
                    return self.raise_exception_jdk(
                        "UnsupportedOperationException",
                        None,
                        "不変の Map に対して clear はできません（UnsupportedOperationException）".to_string(),
                        line,
                    );
                }
                map.borrow_mut().clear();
                None
            }
            BuiltinId::MapKeySet => {
                let map = match self.pop_non_null_map(line, "keySet") {
                    Ok(m) => m,
                    Err(e) => return e,
                };
                let set = crate::hash_table::JavaHashSet::from_map_keys(map);
                self.stack.push(Value::Set(std::rc::Rc::new(std::cell::RefCell::new(set))));
                None
            }
            BuiltinId::MapValues => {
                let map = match self.pop_non_null_map(line, "values") {
                    Ok(m) => m,
                    Err(e) => return e,
                };
                let vals: Vec<Value> = map.borrow().iter().map(|(_, v)| v.clone()).collect();
                let list = Value::new_list(vals);
                if let Value::List(ref rc) = list {
                    self.mark_list_mutable(rc);
                    if let Some(names) = map.borrow().view_classes() {
                        rc.set_list_class(crate::value::ListClass::Values(names[2]));
                    }
                    self.register_values_view(rc, map);
                }
                self.stack.push(list);
                None
            }
            BuiltinId::SbNew => {
                self.stack.push(Value::new_sb(String::new()));
                None
            }
            BuiltinId::SbNewFromStr => {
                let s = match self.pop_non_null_string(line, "StringBuilder") {
                    Ok(s) => s,
                    Err(e) => return e,
                };
                self.stack.push(Value::new_sb(s));
                None
            }
            BuiltinId::SbAppend => {
                let part = self.stack.pop().unwrap_or(Value::Null).to_java_string();
                let sb = self.stack.pop().unwrap_or(Value::Null);
                if let Value::StringBuilder(rc) = sb {
                    rc.borrow_mut().push_str(&part);
                    self.stack.push(Value::StringBuilder(rc));
                    None
                } else {
                    self.raise_exception_jdk(
                        "NullPointerException",
                        Some("Cannot invoke \"java.lang.StringBuilder.append(String)\"".to_string()),
                        "null の StringBuilder に append を呼び出しました".to_string(),
                        line,
                    )
                }
            }
            BuiltinId::SbToString => {
                let sb = self.stack.pop().unwrap_or(Value::Null);
                if let Value::StringBuilder(rc) = sb {
                    let s = rc.borrow().clone();
                    self.stack.push(Value::str(s));
                    None
                } else {
                    self.raise_exception_jdk(
                        "NullPointerException",
                        Some("Cannot invoke \"java.lang.StringBuilder.toString()\"".to_string()),
                        "null の StringBuilder に toString を呼び出しました".to_string(),
                        line,
                    )
                }
            }
            BuiltinId::SbLength => {
                let sb = self.stack.pop().unwrap_or(Value::Null);
                if let Value::StringBuilder(rc) = sb {
                    let len = utf16_len(&rc.borrow()) as i32;
                    self.stack.push(Value::Int(len));
                    None
                } else {
                    self.raise_exception_jdk(
                        "NullPointerException",
                        Some("Cannot invoke \"java.lang.StringBuilder.length()\"".to_string()),
                        "null の StringBuilder に length を呼び出しました".to_string(),
                        line,
                    )
                }
            }
            BuiltinId::SbReverse => {
                let sb = self.stack.pop().unwrap_or(Value::Null);
                if let Value::StringBuilder(rc) = sb {
                    let rev: String = rc.borrow().chars().rev().collect();
                    *rc.borrow_mut() = rev;
                    self.stack.push(Value::StringBuilder(rc));
                    None
                } else {
                    self.raise_exception_jdk(
                        "NullPointerException",
                        Some("Cannot invoke \"java.lang.StringBuilder.reverse()\"".to_string()),
                        "null の StringBuilder に reverse を呼び出しました".to_string(),
                        line,
                    )
                }
            }
            BuiltinId::FuncNegate => {
                let f = self.stack.pop().unwrap_or(Value::Null);
                if let Value::Closure(c) = f {
                    self.stack.push(Value::Closure(std::rc::Rc::new(ClosureValue::Negate(c))));
                    None
                } else {
                    self.raise_exception_jdk("NullPointerException", None, "null に対して negate を呼び出しました".to_string(), line)
                }
            }
            BuiltinId::FuncAnd | BuiltinId::FuncOr | BuiltinId::FuncAndThen | BuiltinId::FuncCompose => {
                let b = self.stack.pop().unwrap_or(Value::Null);
                let a = self.stack.pop().unwrap_or(Value::Null);
                match (a, b) {
                    (Value::Closure(ca), Value::Closure(cb)) => {
                        let combined = match builtin {
                            BuiltinId::FuncAnd => ClosureValue::And(ca, cb),
                            BuiltinId::FuncOr => ClosureValue::Or(ca, cb),
                            BuiltinId::FuncAndThen => ClosureValue::AndThen(ca, cb),
                            BuiltinId::FuncCompose => ClosureValue::Compose(ca, cb),
                            _ => unreachable!(),
                        };
                        self.stack.push(Value::Closure(std::rc::Rc::new(combined)));
                        None
                    }
                    _ => self.raise_exception_jdk("NullPointerException", None, "null に対して関数合成を呼び出しました".to_string(), line),
                }
            }
            BuiltinId::OptEmpty => {
                self.stack.push(Value::Optional(None));
                None
            }
            BuiltinId::OptOf => {
                let val = self.stack.pop().unwrap_or(Value::Null);
                if matches!(val, Value::Null) {
                    return self.raise_exception_jdk(
                        "NullPointerException",
                        None,
                        "Optional.of に null は渡せません（Optional.ofNullable を使用してください）".to_string(),
                        line,
                    );
                }
                self.stack.push(Value::Optional(Some(Box::new(val))));
                None
            }
            BuiltinId::OptOfNullable => {
                let val = self.stack.pop().unwrap_or(Value::Null);
                if matches!(val, Value::Null) {
                    self.stack.push(Value::Optional(None));
                } else {
                    self.stack.push(Value::Optional(Some(Box::new(val))));
                }
                None
            }
            BuiltinId::OptIsPresent => {
                let opt = self.stack.pop().unwrap_or(Value::Null);
                let present = matches!(opt, Value::Optional(Some(_)));
                self.stack.push(Value::Bool(present));
                None
            }
            BuiltinId::OptIsEmpty => {
                let opt = self.stack.pop().unwrap_or(Value::Null);
                let empty = matches!(opt, Value::Optional(None));
                self.stack.push(Value::Bool(empty));
                None
            }
            BuiltinId::OptGet => {
                let opt = self.stack.pop().unwrap_or(Value::Null);
                match opt {
                    Value::Optional(Some(v)) => {
                        self.stack.push(*v);
                        None
                    }
                    Value::Optional(None) => self.raise_exception_jdk(
                        "NoSuchElementException",
                        Some("No value present".to_string()),
                        "空の Optional に対して get() が呼び出されました".to_string(),
                        line,
                    ),
                    _ => self.raise_exception_jdk("NullPointerException", None, "null の Optional に get() を呼び出しました".to_string(), line),
                }
            }
            BuiltinId::OptOrElse => {
                let def = self.stack.pop().unwrap_or(Value::Null);
                let opt = self.stack.pop().unwrap_or(Value::Null);
                match opt {
                    Value::Optional(Some(v)) => self.stack.push(*v),
                    _ => self.stack.push(def),
                }
                None
            }
            BuiltinId::OptOrElseGet => {
                let sup = self.stack.pop().unwrap_or(Value::Null);
                let opt = self.stack.pop().unwrap_or(Value::Null);
                match opt {
                    Value::Optional(Some(v)) => {
                        self.stack.push(*v);
                        None
                    }
                    Value::Optional(None) => {
                        if let Value::Closure(c) = sup {
                            match self.call_closure_sync(&c, vec![], line) {
                                Ok(v) => {
                                    self.stack.push(v);
                                    None
                                }
                                Err(e) => Some(e),
                            }
                        } else {
                            self.raise_exception_jdk("NullPointerException", None, "orElseGet に null の Supplier が渡されました".to_string(), line)
                        }
                    }
                    _ => self.raise_exception_jdk("NullPointerException", None, "null の Optional に orElseGet を呼び出しました".to_string(), line),
                }
            }
            BuiltinId::OptIfPresent => {
                let cons = self.stack.pop().unwrap_or(Value::Null);
                let opt = self.stack.pop().unwrap_or(Value::Null);
                if let (Value::Optional(Some(v)), Value::Closure(c)) = (opt, cons) {
                    if let Err(e) = self.call_closure_sync(&c, vec![*v], line) {
                        return Some(e);
                    }
                }
                None
            }
            BuiltinId::OptIfPresentOrElse => {
                let run = self.stack.pop().unwrap_or(Value::Null);
                let cons = self.stack.pop().unwrap_or(Value::Null);
                let opt = self.stack.pop().unwrap_or(Value::Null);
                match opt {
                    Value::Optional(Some(v)) => {
                        if let Value::Closure(c) = cons {
                            if let Err(e) = self.call_closure_sync(&c, vec![*v], line) {
                                return Some(e);
                            }
                        }
                    }
                    Value::Optional(None) => {
                        if let Value::Closure(r) = run {
                            if let Err(e) = self.call_closure_sync(&r, vec![], line) {
                                return Some(e);
                            }
                        }
                    }
                    _ => {}
                }
                None
            }
            BuiltinId::OptMap => {
                let mapper = self.stack.pop().unwrap_or(Value::Null);
                let opt = self.stack.pop().unwrap_or(Value::Null);
                match (opt, mapper) {
                    (Value::Optional(Some(v)), Value::Closure(c)) => {
                        match self.call_closure_sync(&c, vec![*v], line) {
                            Ok(Value::Null) => {
                                self.stack.push(Value::Optional(None));
                                None
                            }
                            Ok(mapped) => {
                                self.stack.push(Value::Optional(Some(Box::new(mapped))));
                                None
                            }
                            Err(e) => Some(e),
                        }
                    }
                    _ => {
                        self.stack.push(Value::Optional(None));
                        None
                    }
                }
            }
            BuiltinId::OptFlatMap => {
                let mapper = self.stack.pop().unwrap_or(Value::Null);
                let opt = self.stack.pop().unwrap_or(Value::Null);
                match (opt, mapper) {
                    (Value::Optional(Some(v)), Value::Closure(c)) => {
                        match self.call_closure_sync(&c, vec![*v], line) {
                            Ok(mapped @ Value::Optional(_)) => {
                                self.stack.push(mapped);
                                None
                            }
                            Ok(_) => {
                                self.stack.push(Value::Optional(None));
                                None
                            }
                            Err(e) => Some(e),
                        }
                    }
                    _ => {
                        self.stack.push(Value::Optional(None));
                        None
                    }
                }
            }
            BuiltinId::OptFilter => {
                let pred = self.stack.pop().unwrap_or(Value::Null);
                let opt = self.stack.pop().unwrap_or(Value::Null);
                match (opt, pred) {
                    (Value::Optional(Some(v)), Value::Closure(c)) => {
                        match self.call_closure_sync(&c, vec![(*v).clone()], line) {
                            Ok(Value::Bool(true)) => {
                                self.stack.push(Value::Optional(Some(v)));
                                None
                            }
                            Ok(_) => {
                                self.stack.push(Value::Optional(None));
                                None
                            }
                            Err(e) => Some(e),
                        }
                    }
                    _ => {
                        self.stack.push(Value::Optional(None));
                        None
                    }
                }
            }
            BuiltinId::StreamFromCollection => {
                let src = self.stack.pop().unwrap_or(Value::Null);
                let elems = match src {
                    Value::List(rc) | Value::Array(rc) => rc.borrow().clone(),
                    Value::Set(rc) => rc.borrow().to_vec(),
                    Value::Stream(v) => v,
                    lazy @ Value::LazyStream(_) => {
                        self.stack.push(lazy);
                        return None;
                    }
                    _ => {
                        return self.raise_exception_jdk(
                            "NullPointerException",
                            Some(NULL_USE.to_string()),
                            "null に対して stream() を呼び出しました".to_string(),
                            line,
                        );
                    }
                };
                self.stack.push(Value::Stream(elems));
                None
            }
            BuiltinId::StreamRange | BuiltinId::StreamRangeClosed => {
                let end = self.pop_int();
                let start = self.pop_int();
                let is_closed = i64::from(builtin == BuiltinId::StreamRangeClosed);
                let count = (i64::from(end) - i64::from(start) + is_closed).max(0) as usize;
                if let Err(outcome) = self.check_stream_length(count, line) {
                    return Some(outcome);
                }
                let elems = (0..count).map(|i| Value::Int(start.wrapping_add(i as i32))).collect();
                self.stack.push(Value::Stream(elems));
                None
            }
            BuiltinId::StreamFilter | BuiltinId::StreamMap | BuiltinId::StreamFlatMap | BuiltinId::StreamPeek => {
                let func = self.stack.pop().unwrap_or(Value::Null);
                let st = self.stack.pop().unwrap_or(Value::Null);
                let Value::Closure(func) = func else {
                    return self.raise_exception_jdk(
                        "NullPointerException",
                        None,
                        "Stream の操作に null が渡されました（NullPointerException）".to_string(),
                        line,
                    );
                };
                let op = match builtin {
                    BuiltinId::StreamFilter => StreamOp::Filter(func),
                    BuiltinId::StreamMap => StreamOp::Map(func),
                    BuiltinId::StreamFlatMap => StreamOp::FlatMap(func),
                    _ => StreamOp::Peek(func),
                };
                self.stack.push(Self::stream_with_op(st, op));
                None
            }
            BuiltinId::StreamDistinct => {
                let st = self.stack.pop().unwrap_or(Value::Null);
                self.stack.push(Self::stream_with_op(st, StreamOp::Distinct));
                None
            }
            BuiltinId::StreamLimit | BuiltinId::StreamSkip => {
                let n = self.pop_int();
                let st = self.stack.pop().unwrap_or(Value::Null);
                if n < 0 {
                    return self.raise_exception("IllegalArgumentException", n.to_string(), line);
                }
                let op = if builtin == BuiltinId::StreamLimit {
                    StreamOp::Limit(n as usize)
                } else {
                    StreamOp::Skip(n as usize)
                };
                self.stack.push(Self::stream_with_op(st, op));
                None
            }
            BuiltinId::StreamSorted => {
                let mut st = match self.pop_stream(line) {
                    Ok(st) => st,
                    Err(e) => return Some(e),
                };
                if let Err(e) = self.sort_values_natural(&mut st, line) {
                    return Some(e);
                }
                self.stack.push(Value::Stream(st));
                None
            }
            BuiltinId::StreamSortedBy => {
                let comp = self.stack.pop().unwrap_or(Value::Null);
                let mut st = match self.pop_stream(line) {
                    Ok(st) => st,
                    Err(e) => return Some(e),
                };
                if let Err(e) = self.sort_values_with_comparator_value(&mut st, &comp, line) {
                    return Some(e);
                }
                self.stack.push(Value::Stream(st));
                None
            }
            BuiltinId::StreamToList => {
                let st = match self.pop_stream(line) {
                    Ok(st) => st,
                    Err(e) => return Some(e),
                };
                let list = Value::new_list(st);
                if let Value::List(ref rc) = list {
                    self.mark_list_mutable(rc);
                }
                self.stack.push(list);
                None
            }
            BuiltinId::StreamToUnmodifiableList => {
                let st = match self.pop_stream(line) {
                    Ok(st) => st,
                    Err(e) => return Some(e),
                };
                let list = Value::new_list(st);
                if let Value::List(ref rc) = list {
                    self.mark_list_mutability(rc, ListMutability::Snapshot);
                }
                self.stack.push(list);
                None
            }
            BuiltinId::StreamToSet => {
                let st = match self.pop_stream(line) {
                    Ok(st) => st,
                    Err(e) => return Some(e),
                };
                match self.make_set(st, line) {
                    Ok(set) => self.stack.push(set),
                    Err(e) => return Some(e),
                }
                None
            }
            BuiltinId::StreamJoining => {
                let delim = match self.pop_non_null_string(line, "Collectors.joining") {
                    Ok(s) => s,
                    Err(e) => return e,
                };
                let st = match self.pop_stream(line) {
                    Ok(st) => st,
                    Err(e) => return Some(e),
                };
                let parts: Vec<String> = st.iter().map(|v| self.format_value(v)).collect();
                self.stack.push(Value::str(parts.join(&delim)));
                None
            }
            BuiltinId::StreamForEach => {
                let cons = self.stack.pop().unwrap_or(Value::Null);
                let st = self.stack.pop().unwrap_or(Value::Null);
                if let Value::Closure(c) = cons {
                    let res = self.run_stream(st, line, &mut |vm, v| {
                        vm.call_closure_sync(&c, vec![v], line)?;
                        Ok(true)
                    });
                    if let Err(e) = res {
                        return Some(e);
                    }
                }
                None
            }
            BuiltinId::StreamCount => {
                let st = match self.pop_stream(line) {
                    Ok(st) => st,
                    Err(e) => return Some(e),
                };
                self.stack.push(Value::Int(st.len() as i32));
                None
            }
            BuiltinId::StreamReduceWithIdentity => {
                let acc = self.stack.pop().unwrap_or(Value::Null);
                let mut cur = self.stack.pop().unwrap_or(Value::Null);
                let st = match self.pop_stream(line) {
                    Ok(st) => st,
                    Err(e) => return Some(e),
                };
                if let Value::Closure(c) = acc {
                    for v in st {
                        match self.call_closure_sync(&c, vec![cur, v], line) {
                            Ok(next) => cur = next,
                            Err(e) => return Some(e),
                        }
                    }
                }
                self.stack.push(cur);
                None
            }
            BuiltinId::StreamReduceOptional => {
                let acc = self.stack.pop().unwrap_or(Value::Null);
                let st = match self.pop_stream(line) {
                    Ok(st) => st,
                    Err(e) => return Some(e),
                };
                let mut it = st.into_iter();
                match it.next() {
                    None => {
                        self.stack.push(Value::Optional(None));
                        None
                    }
                    Some(mut cur) => {
                        if let Value::Closure(c) = acc {
                            for v in it {
                                match self.call_closure_sync(&c, vec![cur, v], line) {
                                    Ok(next) => cur = next,
                                    Err(e) => return Some(e),
                                }
                            }
                        }
                        self.stack.push(Value::Optional(Some(Box::new(cur))));
                        None
                    }
                }
            }
            BuiltinId::StreamFindFirst => {
                let st = self.stack.pop().unwrap_or(Value::Null);
                let mut found = None;
                let res = self.run_stream(st, line, &mut |_, v| {
                    found = Some(Box::new(v));
                    Ok(false)
                });
                if let Err(e) = res {
                    return Some(e);
                }
                self.stack.push(Value::Optional(found));
                None
            }
            BuiltinId::StreamAnyMatch | BuiltinId::StreamAllMatch | BuiltinId::StreamNoneMatch => {
                let pred = self.stack.pop().unwrap_or(Value::Null);
                let st = self.stack.pop().unwrap_or(Value::Null);
                // allMatch は「条件を満たさない要素」、ほかは「満たす要素」が見つかった時点で終わる
                let stop_on = builtin != BuiltinId::StreamAllMatch;
                let mut stopped = false;
                if let Value::Closure(c) = pred {
                    let res = self.run_stream(st, line, &mut |vm, v| {
                        let hit = vm.call_closure_sync(&c, vec![v], line)?.as_bool().unwrap_or(false);
                        stopped = hit == stop_on;
                        Ok(!stopped)
                    });
                    if let Err(e) = res {
                        return Some(e);
                    }
                }
                self.stack.push(Value::Bool(stopped == (builtin == BuiltinId::StreamAnyMatch)));
                None
            }
            BuiltinId::StreamSum => {
                let st = match self.pop_stream(line) {
                    Ok(st) => st,
                    Err(e) => return Some(e),
                };
                let mut sum: i32 = 0;
                for v in st {
                    if let Value::Int(n) = v {
                        sum = sum.wrapping_add(n);
                    }
                }
                self.stack.push(Value::Int(sum));
                None
            }
            BuiltinId::StreamAverage => {
                let st = match self.pop_stream(line) {
                    Ok(st) => st,
                    Err(e) => return Some(e),
                };
                if st.is_empty() {
                    self.stack.push(Value::Optional(None));
                } else {
                    let mut sum = 0.0f64;
                    for v in &st {
                        sum += v.as_double().unwrap_or(0.0);
                    }
                    self.stack.push(Value::Optional(Some(Box::new(Value::Double(
                        sum / (st.len() as f64),
                    )))));
                }
                None
            }
            BuiltinId::StreamMin | BuiltinId::StreamMax => {
                let st = match self.pop_stream(line) {
                    Ok(st) => st,
                    Err(e) => return Some(e),
                };
                let best = if builtin == BuiltinId::StreamMin {
                    st.into_iter().min_by(|a, b| compare_sortable_values(a, b))
                } else {
                    st.into_iter().max_by(|a, b| compare_sortable_values(a, b))
                };
                self.stack.push(Value::Optional(best.map(Box::new)));
                None
            }
            BuiltinId::StreamMinBy | BuiltinId::StreamMaxBy => {
                let comp = self.stack.pop().unwrap_or(Value::Null);
                let st = match self.pop_stream(line) {
                    Ok(st) => st,
                    Err(e) => return Some(e),
                };
                // 同じ順位の要素が複数あれば、最初のものを選ぶ
                let better = if builtin == BuiltinId::StreamMinBy { std::cmp::Ordering::Greater } else { std::cmp::Ordering::Less };
                let mut items = st.into_iter();
                let mut chosen = items.next();
                for item in items {
                    let Some(best) = &chosen else { break };
                    match self.compare_with(Some(&comp), best, &item, line) {
                        Ok(order) if order == better => chosen = Some(item),
                        Ok(_) => {}
                        Err(e) => return Some(e),
                    }
                }
                self.stack.push(Value::Optional(chosen.map(Box::new)));
                None
            }
            BuiltinId::ListForEach => {
                let cons = self.stack.pop().unwrap_or(Value::Null);
                let list = match self.pop_non_null_list(line, "forEach") {
                    Ok(l) => l,
                    Err(e) => return e,
                };
                let count = self.current_list_mod_count(&list);
                let expected_mod = self.remember_count(count);
                let size = list.borrow().len();
                if let Value::Closure(c) = cons {
                    for i in 0..size {
                        if self.current_list_mod_count(&list) != expected_mod {
                            break;
                        }
                        let v = match list.borrow().get(i).cloned() {
                            Some(v) => v,
                            None => break,
                        };
                        if let Err(e) = self.call_closure_sync(&c, vec![v], line) {
                            return Some(e);
                        }
                    }
                }
                if self.current_list_mod_count(&list) != expected_mod {
                    return self.raise_exception_jdk(
                        "ConcurrentModificationException",
                        None,
                        "forEach の実行中にリストの構造が変更されました（ConcurrentModificationException）".to_string(),
                        line,
                    );
                }
                None
            }
            BuiltinId::ListRemoveIf => {
                let pred = self.stack.pop().unwrap_or(Value::Null);
                let list = match self.pop_non_null_list(line, "removeIf") {
                    Ok(l) => l,
                    Err(e) => return e,
                };
                if let Err(e) = self.check_list_resizable(&list, line) {
                    return e;
                }
                let elems = self.remember_items(list.borrow().clone());
                let mut kept = Vec::new();
                let mut removed_any = false;
                if let Value::Closure(ref c) = pred {
                    for v in elems {
                        match self.call_closure_sync(c, vec![v.clone()], line) {
                            Ok(Value::Bool(true)) => removed_any = true,
                            Ok(_) => kept.push(v),
                            Err(e) => return Some(e),
                        }
                    }
                }
                *list.borrow_mut() = kept;
                if removed_any {
                    self.note_structural_change(&list);
                }
                self.stack.push(Value::Bool(removed_any));
                None
            }
            BuiltinId::ListSortBy => {
                let comp = self.stack.pop().unwrap_or(Value::Null);
                let list = match self.pop_non_null_list(line, "sort") {
                    Ok(l) => l,
                    Err(e) => return e,
                };
                if let Err(e) = self.check_list_element_edit(&list, line) {
                    return e;
                }
                let mut elems = self.remember_items(list.borrow().clone());
                if let Err(e) = self.sort_values_with_comparator_value(&mut elems, &comp, line) {
                    return Some(e);
                }
                *list.borrow_mut() = elems;
                None
            }
            BuiltinId::CompComparing => {
                let key_fn = self.stack.pop().unwrap_or(Value::Null);
                if let Value::Closure(c) = key_fn {
                    self.stack.push(Value::Closure(std::rc::Rc::new(ClosureValue::Comparing(c))));
                    None
                } else {
                    self.raise_exception_jdk("NullPointerException", None, "Comparator.comparing に null が渡されました".to_string(), line)
                }
            }
            BuiltinId::CompReversed => {
                let comp = self.stack.pop().unwrap_or(Value::Null);
                if let Value::Closure(c) = comp {
                    self.stack.push(Value::Closure(std::rc::Rc::new(ClosureValue::Reversed(c))));
                    None
                } else {
                    self.raise_exception_jdk("NullPointerException", None, "Comparator.reversed に null が渡されました".to_string(), line)
                }
            }
            BuiltinId::CompThenComparing => {
                let second = self.stack.pop().unwrap_or(Value::Null);
                let first = self.stack.pop().unwrap_or(Value::Null);
                match (first, second) {
                    (Value::Closure(c1), Value::Closure(c2)) => {
                        self.stack.push(Value::Closure(std::rc::Rc::new(
                            ClosureValue::ThenComparing(c1, c2),
                        )));
                        None
                    }
                    _ => self.raise_exception_jdk("NullPointerException", None, "thenComparing に null が渡されました".to_string(), line),
                }
            }
        }
    }

    pub(crate) fn next_random_u64(&mut self) -> u64 {
        let mut x = self.rng_state;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.rng_state = x;
        x
    }

    fn next_random_f64(&mut self) -> f64 {
        let x = self.next_random_u64();
        ((x >> 11) as f64) * (1.0 / ((1u64 << 53) as f64))
    }

    /// 要素をまだ流さずに、中間操作を足すだけで済む Stream のメソッド
    fn lazy_stream_native(name: &str, args: &[Value]) -> Option<Value> {
        let stream = args.first()?.clone();
        if let ("Stream::generate", Value::Closure(supplier)) = (name, &stream) {
            return Some(Value::LazyStream(Rc::new(LazyStream {
                source: StreamSource::Generate(supplier.clone()),
                ops: Vec::new(),
            })));
        }
        if name == "Stream::boxed" {
            return Some(stream);
        }
        let Some(Value::Closure(func)) = args.get(1).cloned() else {
            return None;
        };
        let op = match name {
            "Stream::iterateWhile" => {
                let Some(Value::Closure(next)) = args.get(2).cloned() else { return None };
                return Some(Value::LazyStream(Rc::new(LazyStream {
                    source: StreamSource::Iterate(stream, next),
                    ops: vec![StreamOp::TakeWhile(func)],
                })));
            }
            "Stream::iterateLazy" => {
                return Some(Value::LazyStream(Rc::new(LazyStream {
                    source: StreamSource::Iterate(stream, func),
                    ops: Vec::new(),
                })));
            }
            "Stream::takeWhile" => StreamOp::TakeWhile(func),
            "Stream::dropWhile" => StreamOp::DropWhile(func),
            "Stream::mapToInt" => StreamOp::MapToNumber(func, StreamNumber::Int),
            "Stream::mapToLong" => StreamOp::MapToNumber(func, StreamNumber::Long),
            "Stream::mapToDouble" => StreamOp::MapToNumber(func, StreamNumber::Double),
            _ => return None,
        };
        Some(Self::stream_with_op(stream, op))
    }

    /// `ArrayList` などを継承したクラスのオブジェクトなら、中身のコレクション
    pub(crate) fn collection_contents(&self, value: &Value) -> Option<Value> {
        let Value::Object { class_id, fields } = value else { return None };
        let field = self.program.classes.get(*class_id as usize)?.collection_field?;
        fields.borrow().get(field as usize).cloned()
    }

    /// `List` の操作に対応する、クラスのメソッド。`remove` は、位置で消すものを `remove(int)` と書いて区別する
    fn find_collection_method(&self, class_id: u16, name: &str, argc: u8) -> Option<u16> {
        let vtable = &self.program.classes.get(class_id as usize)?.vtable;
        let fits = |(key, id): &&(String, u16)| {
            let is_named = match name {
                "remove(int)" => key == name,
                "remove" => key.starts_with("remove(") && key != "remove(int)",
                _ => key.split('(').next() == Some(name),
            };
            is_named && self.program.functions[*id as usize].param_count == argc
        };
        vtable.iter().filter(fits).map(|(_, id)| *id).max()
    }

    /// `ArrayList` などを継承したクラスのオブジェクトに対する、`List::addAll` などの呼び出し。
    /// オーバーライドしたメソッドがあればそれを呼び、なければ中身のコレクションに対して実行する
    fn exec_collection_native(&mut self, name: &str, args: &[Value], line: u32) -> Option<Result<Value, VmOutcome>> {
        let (owner, method) = name.split_once("::")?;
        let is_copy = method == "new"
            && matches!(owner, "TreeSet" | "LinkedHashSet" | "TreeMap" | "LinkedHashMap" | "HashMap" | "Hashtable" | "PriorityQueue" | "ArrayDeque");
        if !(is_copy || matches!(owner, "List" | "Set" | "Map" | "HashSet" | "Collection" | "Collections" | "String"))
            || method.starts_with("singleton")
        {
            return None;
        }
        let mut unwrapped = args.to_vec();
        let takes_collection =
            matches!(method, "addAll" | "removeAll" | "retainAll" | "containsAll" | "putAll" | "copy" | "disjoint" | "join");
        for (i, value) in unwrapped.iter_mut().enumerate() {
            if i == 0 || (takes_collection && name != "Collections::addAll") {
                *value = self.collection_contents(value).unwrap_or_else(|| value.clone());
            }
        }
        if let (Some(Value::Object { class_id, .. }), "List" | "Set" | "Map") = (args.first(), owner) {
            if let Some(func_id) = self.find_collection_method(*class_id, method, args.len() as u8) {
                let closure = ClosureValue::Function { func_id, captures: Vec::new() };
                return Some(self.call_closure_sync(&closure, args.to_vec(), line));
            }
        }
        // `HashSet` の `addAll` は、要素ごとに `add` を呼ぶ
        if let (Some(Value::Object { class_id, .. }), "HashSet::addAll" | "Set::addAll") = (args.first(), name) {
            let func_id = self.find_collection_method(*class_id, "add", 2)?;
            let elements = match unwrapped.get(1) {
                Some(Value::List(list)) => list.borrow().to_vec(),
                Some(Value::Set(set)) => set.borrow().to_vec(),
                _ => return Some(self.exec_native("Set::addAll", &unwrapped, line)),
            };
            let closure = ClosureValue::Function { func_id, captures: Vec::new() };
            let mut changed = false;
            for element in elements {
                let handlers = self.handlers.len();
                match self.call_closure_sync(&closure, vec![args[0].clone(), element], line) {
                    Ok(added) => changed |= matches!(added, Value::Bool(true)),
                    Err(outcome) => return Some(Err(outcome)),
                }
                if self.handlers.len() != handlers {
                    return Some(Ok(Value::Null));
                }
            }
            return Some(Ok(Value::Bool(changed)));
        }
        if owner == "Collection" {
            return Some(Ok(unwrapped.swap_remove(0)));
        }
        Some(self.exec_native(name, &unwrapped, line))
    }

    pub(crate) fn exec_native(&mut self, name: &str, args: &[Value], line: u32) -> Result<Value, VmOutcome> {
        if args.iter().any(|a| matches!(a, Value::Null)) {
            self.check_null_args(name, args, line)?;
        }
        if matches!(name, "Map::computeIfAbsent" | "Map::compute" | "Map::computeIfPresent" | "Map::merge")
            && !args.iter().any(|a| self.collection_contents(a).is_some())
        {
            if let Some(result) = crate::stdlib_util::call_map_compute(self, name, args, line) {
                return result;
            }
        }
        self.exec_library(name, args, line)
    }

    #[inline(never)]
    fn exec_library(&mut self, name: &str, args: &[Value], line: u32) -> Result<Value, VmOutcome> {
        // `Number n = new AtomicInteger(3); n.intValue()`
        if let (true, Some(Value::Object { fields, .. })) = (name.starts_with("Number::"), args.first()) {
            let held = fields.borrow().first().cloned();
            if let Some(held @ (Value::Int(_) | Value::Long(_))) = held {
                return self.exec_library(name, &[held], line);
            }
        }
        if name == "Collection::contents" || args.iter().any(|a| self.collection_contents(a).is_some()) {
            if let Some(result) = self.exec_collection_native(name, args, line) {
                return result;
            }
        }
        if let (Some(Value::Native(crate::value::NativeValue::PriorityQueue(rc))), Some(op)) =
            (args.first(), name.strip_prefix("List::"))
        {
            if matches!(op, "offer" | "poll" | "peek" | "addAll" | "removeAll" | "retainAll") {
                return self.exec_native(&format!("PriorityQueue::{}", op), args, line);
            }
            if op == "removeFirst" {
                return self.exec_native("PriorityQueue::remove", args, line);
            }
            let mut as_list = args.to_vec();
            as_list[0] = Value::List(rc.borrow().items.clone());
            let result = self.exec_native(name, &as_list, line)?;
            if let ("iterator", Value::Native(crate::value::NativeValue::Iterator(it))) = (op, &result) {
                let cursor = crate::value::QueueCursor { queue: rc.clone(), forgotten: Vec::new(), taken: None };
                it.borrow_mut().queue = Some(cursor);
            }
            return Ok(result);
        }
        if let (Some(Value::Set(_)), Some(op)) = (args.first(), name.strip_prefix("List::")) {
            if matches!(op, "addAll" | "removeAll" | "retainAll" | "containsAll" | "iterator") {
                return self.exec_native(&format!("Set::{op}"), args, line);
            }
        }
        if name == "Stream::used" {
            return Ok(Value::Native(crate::value::NativeValue::UsedStream));
        }
        if name == "Stream::take" {
            let mut stream = args.first().cloned().unwrap_or(Value::Null);
            if let Value::Native(crate::value::NativeValue::SharedStream(shared)) = &stream {
                let taken = shared.replace(Value::Native(crate::value::NativeValue::UsedStream));
                stream = taken;
            }
            if !matches!(stream, Value::Native(crate::value::NativeValue::UsedStream)) {
                return Ok(stream);
            }
            let outcome = self.raise_exception_jdk(
                "IllegalStateException",
                Some("stream has already been operated upon or closed".to_string()),
                "一度使った Stream は、もう使えません。もう一度作り直してください（IllegalStateException）".to_string(),
                line,
            );
            return outcome.map_or(Ok(Value::Null), Err);
        }
        if name == "Stream::share" {
            let stream = args.first().cloned().unwrap_or(Value::Null);
            if matches!(stream, Value::Native(crate::value::NativeValue::SharedStream(_)) | Value::Null) {
                return Ok(stream);
            }
            return Ok(Value::Native(crate::value::NativeValue::SharedStream(Rc::new(RefCell::new(stream)))));
        }
        if args.iter().any(|a| matches!(a, Value::Native(crate::value::NativeValue::SharedStream(_)))) {
            let mut taken = args.to_vec();
            for a in &mut taken {
                if matches!(a, Value::Native(crate::value::NativeValue::SharedStream(_))) {
                    let handlers = self.handlers.len();
                    *a = self.exec_native("Stream::take", std::slice::from_ref(a), line)?;
                    if self.handlers.len() != handlers {
                        return Ok(Value::Null);
                    }
                }
            }
            return self.exec_native(name, &taken, line);
        }
        if let Some(op) = Self::lazy_stream_native(name, args) {
            return Ok(op);
        }
        if args.iter().any(|a| matches!(a, Value::LazyStream(_))) {
            // ここから先の処理は、実行済みの Stream だけを扱う
            let mut ready = Vec::with_capacity(args.len());
            for a in args {
                ready.push(match a {
                    Value::LazyStream(_) => Value::Stream(self.collect_stream(a.clone(), line)?),
                    other => other.clone(),
                });
            }
            return self.exec_native(name, &ready, line);
        }
        if let Some(Value::Native(
            receiver @ (NativeValue::StdIn | NativeValue::Scanner(_) | NativeValue::BufferedReader(_) | NativeValue::StringReader(_)),
        )) = args.first()
        {
            if self.prepare_input(name, receiver) {
                return Err(self.cannot_wait_here(line));
            }
        }
        if name == "System::in" {
            return Ok(self.replaced_input.clone().unwrap_or(Value::Native(NativeValue::StdIn)));
        }
        if name == "System::setIn" {
            self.replaced_input = match args.first() {
                Some(Value::Native(NativeValue::StdIn)) => None,
                other => other.cloned(),
            };
            return Ok(Value::Null);
        }
        if name == "System::currentTimeMillis" {
            return Ok(Value::Long(crate::clock::now_millis() + self.slept_millis));
        }
        if name == "System::nanoTime" {
            return Ok(Value::Long(crate::clock::now_nanos().wrapping_add(self.slept_millis.wrapping_mul(1_000_000))));
        }
        if name == "System::exit" {
            let code = args.first().and_then(|v| v.as_int()).unwrap_or(0);
            self.finished = true;
            return Err(VmOutcome::Finished {
                steps: self.steps,
                exit_code: code,
            });
        }
        if name == "System.err::printlnEmpty" {
            if let Some(outcome) = self.append_output("\n", true, line) {
                return Err(outcome);
            }
            return Ok(Value::Null);
        }
        if name == "System.err::println" {
            let mut s = args.first().map(|v| self.format_value(v)).unwrap_or_default();
            s.push('\n');
            if let Some(outcome) = self.append_output(&s, true, line) {
                return Err(outcome);
            }
            return Ok(Value::Null);
        }
        if name == "System.err::print" {
            let s = args.first().map(|v| self.format_value(v)).unwrap_or_default();
            if let Some(outcome) = self.append_output(&s, true, line) {
                return Err(outcome);
            }
            return Ok(Value::Null);
        }
        if name == "System.err::printf" {
            let fmt = args.first().map(|v| self.format_value(v)).unwrap_or_default();
            let args = match self.printf_args(&fmt, args.get(1..).unwrap_or_default(), line) {
                Ok(args) => args,
                Err(e) => return Err(e),
            };
            match format_java_printf(&fmt, &args, &self.locale, |v| self.format_value(v)) {
                Ok(formatted) => {
                    if let Some(outcome) = self.append_output(&formatted, true, line) {
                        return Err(outcome);
                    }
                }
                Err((partial, ex_type, msg)) => {
                    if !partial.is_empty() {
                        if let Some(outcome) = self.append_output(&partial, true, line) {
                            return Err(outcome);
                        }
                    }
                    if let Some(outcome) = self.raise_exception(ex_type, msg, line) {
                        return Err(outcome);
                    }
                }
            }
            return Ok(Value::Null);
        }
        if name == "Object::compactThis" {
            let this = self.compact_this.get_or_insert_with(|| Value::Object { class_id: u16::MAX, fields: Rc::default() });
            return Ok(this.clone());
        }
        if name == "Object::new" {
            return Ok(Value::Object {
                class_id: u16::MAX,
                fields: Rc::default(),
            });
        }
        if name == "Functional::bind" {
            return Ok(match (args.first(), args.get(1)) {
                (Some(receiver @ Value::Object { class_id, .. }), Some(Value::Str(key))) => {
                    match self.find_vtable_method(*class_id, key) {
                        Some(func_id) => Value::Closure(Rc::new(ClosureValue::Method {
                            receiver: receiver.clone(),
                            func_id,
                        })),
                        None => Value::Null,
                    }
                }
                (Some(receiver @ Value::Closure(_)), _) => {
                    match args.get(2).and_then(Value::as_int).and_then(|id| u16::try_from(id).ok()) {
                        Some(func_id) => {
                            Value::Closure(Rc::new(ClosureValue::Method { receiver: receiver.clone(), func_id }))
                        }
                        None => receiver.clone(),
                    }
                }
                _ => Value::Null,
            });
        }
        if name == "Consumer::andThen" {
            if let (Some(Value::Closure(a)), Some(Value::Closure(b))) = (args.first(), args.get(1)) {
                return Ok(Value::Closure(Rc::new(ClosureValue::Sequence(a.clone(), b.clone()))));
            }
            return Ok(Value::Null);
        }
        if name == "Comparator::reverseOrder" {
            return Ok(Value::Closure(Rc::new(ClosureValue::ReverseNatural)));
        }
        if name == "Comparator::naturalOrder" {
            return Ok(Value::Closure(Rc::new(ClosureValue::Natural)));
        }
        if name == "String::CASE_INSENSITIVE_ORDER" {
            return Ok(Value::Closure(Rc::new(ClosureValue::CaseInsensitiveOrder)));
        }
        if name == "List::ofArray" {
            let elems = match args.first() {
                Some(Value::Array(rc)) => rc.borrow().clone(),
                _ => Vec::new(),
            };
            let list = Value::new_list(elems);
            if let Value::List(ref rc) = list {
                self.mark_list_mutability(rc, ListMutability::Immutable);
            }
            return Ok(list);
        }
        if name == "Integer::parseIntRadix" {
            let s = match args.first() {
                Some(Value::Str(s)) => (**s).clone(),
                _ => {
                    if let Some(o) = self.raise_exception_jdk(
                        "NumberFormatException",
                        Some("Cannot parse null string".to_string()),
                        "null を int 型の整数に変換できません（NumberFormatException）".to_string(),
                        line,
                    ) {
                        return Err(o);
                    }
                    return Ok(Value::Int(0));
                }
            };
            let radix = args.get(1).and_then(|v| v.as_int()).unwrap_or(10) as u32;
            if !(2..=36).contains(&radix) {
                if let Some(o) = self.raise_exception_jdk(
                    "NumberFormatException",
                    Some(format!("radix {} out of range", radix)),
                    format!("基数 {} が範囲外です（2〜36 を指定してください）", radix),
                    line,
                ) {
                    return Err(o);
                }
                return Ok(Value::Int(0));
            }
            return match i32::from_str_radix(&ascii_digits(&s), radix) {
                Ok(n) => Ok(Value::Int(n)),
                Err(_) => {
                    if let Some(o) = self.raise_exception_jdk(
                        "NumberFormatException",
                        Some(format!("For input string: \"{}\"", s)),
                        format!("文字列 '{}' を {} 進数の int に変換できません", s, radix),
                        line,
                    ) {
                        return Err(o);
                    }
                    Ok(Value::Int(0))
                }
            };
        }
        if name == "Integer::toStringRadix" {
            let n = args.first().and_then(|v| v.as_int()).unwrap_or(0);
            let radix = args.get(1).and_then(|v| v.as_int()).unwrap_or(10).clamp(2, 36) as u32;
            return Ok(Value::str(format_i64_radix(n as i64, radix)));
        }
        if name == "Long::parseLongRadix" {
            let s = match args.first() {
                Some(Value::Str(s)) => (**s).clone(),
                _ => String::new(),
            };
            let radix = args.get(1).and_then(|v| v.as_int()).unwrap_or(10).clamp(2, 36) as u32;
            return match i64::from_str_radix(&ascii_digits(&s), radix) {
                Ok(n) => Ok(Value::Long(n)),
                Err(_) => {
                    if let Some(o) = self.raise_exception_jdk(
                        "NumberFormatException",
                        Some(format!("For input string: \"{}\"", s)),
                        format!("文字列 '{}' を {} 進数の long に変換できません", s, radix),
                        line,
                    ) {
                        return Err(o);
                    }
                    Ok(Value::Long(0))
                }
            };
        }
        if name == "Long::toStringRadix" {
            let n = args.first().and_then(|v| v.as_long()).unwrap_or(0);
            let radix = args.get(1).and_then(|v| v.as_int()).unwrap_or(10).clamp(2, 36) as u32;
            return Ok(Value::str(format_i64_radix(n, radix)));
        }
        if name == "Stream::of" {
            if args.len() == 1 {
                if let Value::Array(rc) = &args[0] {
                    return Ok(Value::Stream(rc.borrow().clone()));
                }
            }
            return Ok(Value::Stream(args.to_vec()));
        }
        if name == "Stream::sumLong" {
            let sum = self.collect_stream(args.first().cloned().unwrap_or(Value::Null), line)?;
            return Ok(Value::Long(
                sum.iter().fold(0i64, |acc, v| acc.wrapping_add(v.as_long().unwrap_or(0))),
            ));
        }
        if name == "Stream::sumDouble" {
            let sum = self.collect_stream(args.first().cloned().unwrap_or(Value::Null), line)?;
            return Ok(Value::Double(sum.iter().fold(0.0, |acc, v| acc + v.as_double().unwrap_or(0.0))));
        }
        if name == "synchronized" {
            return Ok(args.first().cloned().unwrap_or(Value::Null));
        }
        if name == "Object::toString" {
            return match args.first() {
                None | Some(Value::Null) => {
                    if let Some(o) = self.raise_exception_jdk(
                        "NullPointerException",
                        Some("Cannot invoke \"Object.toString()\"".to_string()),
                        "null に対して toString() を呼び出しました（NullPointerException）".to_string(),
                        line,
                    ) {
                        return Err(o);
                    }
                    Ok(Value::Null)
                }
                Some(v) => self.format_element_with_tostring(v, line).map(Value::str),
            };
        }
        if name == "Object::equals" {
            return match args.first() {
                None | Some(Value::Null) => {
                    if let Some(o) = self.raise_exception_jdk(
                        "NullPointerException",
                        Some("Cannot invoke \"Object.equals(Object)\"".to_string()),
                        "null に対して equals() を呼び出しました（NullPointerException）".to_string(),
                        line,
                    ) {
                        return Err(o);
                    }
                    Ok(Value::Null)
                }
                Some(a) => {
                    let b = args.get(1).unwrap_or(&Value::Null);
                    self.values_equal_vm(a, b, line).map(Value::Bool)
                }
            };
        }
        if name == "Object::hashCode" {
            return match args.first() {
                None | Some(Value::Null) => {
                    if let Some(o) = self.raise_exception_jdk(
                        "NullPointerException",
                        Some("Cannot invoke \"Object.hashCode()\"".to_string()),
                        "null に対して hashCode() を呼び出しました（NullPointerException）".to_string(),
                        line,
                    ) {
                        return Err(o);
                    }
                    Ok(Value::Null)
                }
                Some(v) => self.value_hash(v, line).map(Value::Int),
            };
        }
        if name == "Exception::new" {
            let ex_type = match args.first() {
                Some(Value::Str(s)) => (**s).clone(),
                _ => "Exception".to_string(),
            };
            let message = match args.get(1) {
                Some(Value::Null) | None => None,
                Some(v) => Some(self.format_value(v)),
            };
            let cause = match args.get(2) {
                Some(Value::Null) | None => None,
                Some(v) => Some(Box::new(v.clone())),
            };
            return Ok(Value::Exception { ex_type, message, cause, state: Default::default() });
        }
        if name == "Exception::newFromIndex" {
            let ex_type = args.first().map(|v| v.to_java_string()).unwrap_or_default();
            let index = match args.get(1) {
                Some(Value::Char(c)) => i64::from(*c),
                Some(Value::Long(n)) => *n,
                Some(Value::Int(n)) => i64::from(*n),
                _ => 0,
            };
            let what = match ex_type.as_str() {
                "ArrayIndexOutOfBoundsException" => "Array index",
                "StringIndexOutOfBoundsException" => "String index",
                _ => "Index",
            };
            return Ok(Value::Exception {
                ex_type,
                message: Some(format!("{what} out of range: {index}")),
                cause: None,
                state: Default::default(),
            });
        }
        if name == "Exception::newFromCause" {
            // `new X(cause)` のメッセージは cause.toString() になる
            let ex_type = args.first().map(|v| v.to_java_string()).unwrap_or_default();
            let cause = args.get(1).cloned().filter(|v| !matches!(v, Value::Null));
            let message = match &cause {
                Some(c) => Some(self.format_element_with_tostring(c, line)?),
                None => None,
            };
            return Ok(Value::Exception {
                ex_type,
                message,
                cause: cause.map(Box::new),
                state: Default::default(),
            });
        }
        if name == "Exception::init" || name == "Exception::initFromCause" {
            // 自作例外の super(...)：Throwable の状態（メッセージと原因）を設定する
            let (message, cause) = if name == "Exception::init" {
                (args.get(1).cloned(), args.get(2).cloned())
            } else {
                let cause = args.get(1).cloned();
                let message = match &cause {
                    Some(c) if !matches!(c, Value::Null) => {
                        Some(Value::str(self.format_element_with_tostring(c, line)?))
                    }
                    _ => None,
                };
                (message, cause)
            };
            if let Some(Value::Object { fields, .. }) = args.first() {
                let mut fields = fields.borrow_mut();
                fields[0] = message.unwrap_or(Value::Null);
                fields[1] = cause.unwrap_or(Value::Null);
            }
            return Ok(Value::Null);
        }
        if name == "Exception::getLocalizedMessage" {
            return self.localized_message(args.first().unwrap_or(&Value::Null), line);
        }
        if name == "Exception::getCause" {
            if let Some(result) = self.call_override(args.first(), "getCause()", line) {
                return result;
            }
            return match args.first() {
                Some(Value::Object { fields, .. }) => Ok(fields.borrow().get(1).cloned().unwrap_or(Value::Null)),
                Some(Value::Exception { cause: Some(c), .. }) => Ok((**c).clone()),
                Some(Value::Exception { state, .. }) => Ok(state.borrow().cause.clone().unwrap_or(Value::Null)),
                _ => Ok(Value::Null),
            };
        }
        if name == "Array::toObjectString" {
            let prefix = args
                .get(1)
                .map(|v| v.to_java_string())
                .unwrap_or_else(|| "[Ljava.lang.Object;".to_string());
            return match args.first() {
                Some(Value::Null) => Ok(Value::str("null".to_string())),
                Some(Value::Array(rc)) => {
                    Ok(Value::str(format!("{}@{:x}", prefix, crate::value::identity_hash(rc))))
                }
                Some(other) => Ok(Value::str(self.format_value(other))),
                None => Ok(Value::str("null".to_string())),
            };
        }
        if name == "Exception::getMessage" {
            return self.throwable_message(args.first().unwrap_or(&Value::Null), line);
        }
        if name == "Exception::printStackTrace" {
            if let Some(result) = self.call_override(args.first(), "printStackTrace()", line) {
                return result;
            }
            let text = self.format_element_with_tostring(args.first().unwrap_or(&Value::Null), line)?;
            return self.call_native("System.err::println", &[Value::str(text)], line);
        }
        if name == "Exception::superToString" {
            return match args.first() {
                Some(v) => Ok(Value::str(self.throwable_to_string(v, line)?)),
                None => Ok(Value::Null),
            };
        }
        if name == "Exception::superGetMessage" {
            return match args.first() {
                Some(Value::Object { fields, .. }) => Ok(fields.borrow().first().cloned().unwrap_or(Value::Null)),
                Some(Value::Exception { message, .. }) => match message {
                    Some(m) => Ok(Value::str(m.clone())),
                    None => Ok(Value::Null),
                },
                Some(Value::Str(s)) => Ok(Value::Str(s.clone())),
                _ => Ok(Value::Null),
            };
        }
        if name == "Object::getClass" {
            return match args.first() {
                None | Some(Value::Null) => {
                    let outcome = self.raise_exception_jdk(
                        "NullPointerException",
                        Some("Cannot invoke \"Object.getClass()\"".to_string()),
                        "null に対して getClass() を呼び出しました（NullPointerException）".to_string(),
                        line,
                    );
                    outcome.map_or(Ok(Value::Null), Err)
                }
                Some(v) => Ok(Value::Native(crate::value::NativeValue::Class(self.class_name_of(v)))),
            };
        }
        if name == "String::formatArray" {
            let fmt = args.first().map(|v| self.format_value(v)).unwrap_or_default();
            let items = match args.get(1) {
                Some(Value::Array(items)) => items.borrow().clone(),
                _ => vec![Value::Null],
            };
            let items = self.printf_args(&fmt, &items, line)?;
            return match format_java_printf(&fmt, &items, &self.locale, |v| self.format_value(v)) {
                Ok(text) => Ok(Value::str(text)),
                Err((_, ex_type, msg)) => self.raise_exception(ex_type, msg, line).map_or(Ok(Value::Null), Err),
            };
        }
        if let Some(Value::Str(s)) = args.first().filter(|_| name == "Class::of") {
            return Ok(Value::Native(crate::value::NativeValue::Class(s.to_string())));
        }
        if let Some(Value::Native(crate::value::NativeValue::Class(class))) = args.first() {
            match name {
                "Class::getName" => return Ok(Value::str(class.clone())),
                "Class::getSimpleName" => return Ok(Value::str(simple_class_name(class))),
                "Class::isInstance" => {
                    let class = class.clone();
                    return Ok(Value::Bool(args.get(1).is_some_and(|v| self.is_instance_of_name(v, &class))));
                }
                "Class::cast" => {
                    let class = class.clone();
                    let value = args.get(1).cloned().unwrap_or(Value::Null);
                    if matches!(value, Value::Null) || self.is_instance_of_name(&value, &class) {
                        return Ok(value);
                    }
                    let message = format!("Cannot cast {} to {class}", self.class_name_of(&value));
                    let outcome = self.raise_exception("ClassCastException", message, line);
                    return outcome.map_or(Ok(Value::Null), Err);
                }
                "Class::getSuperclass" => {
                    let parent = self.superclass_name(class);
                    let class = |name| Value::Native(crate::value::NativeValue::Class(name));
                    return Ok(parent.map_or(Value::Null, class));
                }
                _ => {}
            }
        }
        if let ("Array::newMulti", Some((initial, sizes))) = (name, args.split_first()) {
            let sizes: Vec<i32> = sizes.iter().map(|s| s.as_int().unwrap_or(0)).collect();
            return self.new_multi_array(initial, &sizes, line);
        }
        if name == "Array::clone" {
            return match args.first() {
                Some(Value::Array(rc)) => Ok(Value::array_like(rc, rc.borrow().clone())),
                Some(v) => Ok(v.clone()),
                None => Ok(Value::Null),
            };
        }
        if name == "Arrays::sortBy" {
            let arr = args.first().cloned().unwrap_or(Value::Null);
            let comp = args.get(1).cloned().unwrap_or(Value::Null);
            if let Value::Array(rc) = arr {
                let mut elems = self.remember_items(rc.borrow().clone());
                self.sort_values_with_comparator_value(&mut elems, &comp, line)?;
                *rc.borrow_mut() = elems;
            }
            return Ok(Value::Null);
        }
        if let Some(res) = crate::stdlib_util::dispatch_util(self, name, args, line) {
            return res;
        }
        if let Some(res) = crate::stdlib_math::dispatch_math(self, name, args, line) {
            return res;
        }
        if let Some(res) = crate::stdlib_bigint::dispatch_bigint(self, name, args, line) {
            return res;
        }
        if let Some(res) = crate::stdlib_time::dispatch_time(self, name, args, line) {
            return res;
        }
        if let Some(res) = crate::stdlib_lang_stream::dispatch_lang_stream(self, name, args, line) {
            return res;
        }
        if let Some(res) = crate::stdlib_regex::dispatch_regex(self, name, args, line) {
            return res;
        }
        if let Some(res) = crate::stdlib_util_extra::dispatch_util_extra(self, name, args, line) {
            return res;
        }
        if let Some(res) = crate::stdlib_output::dispatch_output(self, name, args, line) {
            return res;
        }
        if let Some(res) = crate::stdlib_io::dispatch_io(self, name, args, line) {
            return res;
        }
        if let Some(res) = crate::stdlib_number_format::dispatch(self, name, args, line) {
            return res;
        }
        if let Some(res) = crate::stdlib_text_time::dispatch_text_time(self, name, args, line) {
            return res;
        }
        if let Some(res) = crate::stdlib_more::dispatch_more(self, name, args, line) {
            return res;
        }
        Err(VmOutcome::RuntimeError(Diagnostic::runtime(
            format!("未実装の標準ライブラリ呼び出し: {}", name),
            line,
        )))
    }

    /// `n++` や `n += 1` で、`Integer` の変数が `null` なら例外を起こす
    fn check_local_unbox(&mut self, frame_idx: usize, slot: u16, line: u32) -> Option<Option<VmOutcome>> {
        if !matches!(self.frames[frame_idx].locals[slot as usize], Value::Null) {
            return None;
        }
        Some(self.raise_exception_jdk(
            "NullPointerException",
            Some(NULL_UNBOX.to_string()),
            "null を基本型にアンボクシングできません（NullPointerException）".to_string(),
            line,
        ))
    }

    fn pop_int(&mut self) -> i32 {
        self.stack
            .pop()
            .and_then(|v| v.as_int())
            .unwrap_or(0)
    }

    fn pop_int_unbox(&mut self, line: u32) -> Result<i32, Option<VmOutcome>> {
        match self.stack.pop() {
            Some(Value::Null) => Err(self.raise_exception_jdk(
                "NullPointerException",
                Some("Cannot invoke \"java.lang.Integer.intValue()\"".to_string()),
                "null を int にアンボクシングできません（NullPointerException）".to_string(),
                line,
            )),
            Some(v) => Ok(v.as_int().unwrap_or(0)),
            None => Ok(0),
        }
    }

    fn pop_long(&mut self) -> i64 {
        self.stack
            .pop()
            .and_then(|v| v.as_long())
            .unwrap_or(0)
    }

    fn pop_long_unbox(&mut self, line: u32) -> Result<i64, Option<VmOutcome>> {
        match self.stack.pop() {
            Some(Value::Null) => Err(self.raise_exception_jdk(
                "NullPointerException",
                Some("Cannot invoke \"java.lang.Long.longValue()\"".to_string()),
                "null を long にアンボクシングできません（NullPointerException）".to_string(),
                line,
            )),
            Some(v) => Ok(v.as_long().unwrap_or(0)),
            None => Ok(0),
        }
    }

    fn pop_float(&mut self) -> f32 {
        self.stack
            .pop()
            .and_then(|v| v.as_float())
            .unwrap_or(0.0)
    }

    fn pop_double(&mut self) -> f64 {
        self.stack
            .pop()
            .and_then(|v| v.as_double())
            .unwrap_or(0.0)
    }

    fn pop_double_unbox(&mut self, line: u32) -> Result<f64, Option<VmOutcome>> {
        match self.stack.pop() {
            Some(Value::Null) => Err(self.raise_exception_jdk(
                "NullPointerException",
                Some("Cannot invoke \"java.lang.Double.doubleValue()\"".to_string()),
                "null を double にアンボクシングできません（NullPointerException）".to_string(),
                line,
            )),
            Some(v) => Ok(v.as_double().unwrap_or(0.0)),
            None => Ok(0.0),
        }
    }

    fn pop_stream(&mut self, line: u32) -> Result<Vec<Value>, VmOutcome> {
        let st = self.stack.pop().unwrap_or(Value::Null);
        self.collect_stream(st, line)
    }

    /// `comparator` があればそれで、なければ自然順序で比べる
    pub(crate) fn compare_with(
        &mut self,
        comparator: Option<&Value>,
        a: &Value,
        b: &Value,
        line: u32,
    ) -> Result<std::cmp::Ordering, VmOutcome> {
        let closure = match comparator {
            None | Some(Value::Null) => return self.compare_values_natural(a, b, line),
            Some(Value::Closure(c)) => c.clone(),
            Some(object) => match self.comparator_closure(object) {
                Some(c) => Rc::new(c),
                None => return self.compare_values_natural(a, b, line),
            },
        };
        let res = self.call_closure_sync(&closure, vec![a.clone(), b.clone()], line)?;
        Ok(res.as_int().unwrap_or(0).cmp(&0))
    }

    /// `Comparator` を実装した自作クラスのオブジェクトを、呼び出せる形にする
    fn comparator_closure(&self, object: &Value) -> Option<ClosureValue> {
        let Value::Object { class_id, .. } = object else {
            return None;
        };
        let class = self.program.classes.get(*class_id as usize)?;
        let (_, func_id) = class.vtable.iter().find(|(k, _)| k == "compare" || k.starts_with("compare("))?;
        Some(ClosureValue::Function {
            func_id: *func_id,
            captures: vec![object.clone()],
        })
    }

    /// 順序付きコレクションで `key` のある位置、なければ挿入する位置を調べる
    fn tree_search(
        &mut self,
        len: usize,
        key_at: &dyn Fn(usize) -> Option<Value>,
        comparator: Option<&Value>,
        key: &Value,
        line: u32,
    ) -> Result<Result<usize, usize>, VmOutcome> {
        let (mut lo, mut hi) = (0, len);
        while lo < hi {
            let mid = (lo + hi) / 2;
            let Some(existing) = key_at(mid) else {
                break;
            };
            match self.compare_with(comparator, key, &existing, line)? {
                std::cmp::Ordering::Equal => return Ok(Ok(mid)),
                std::cmp::Ordering::Less => hi = mid,
                std::cmp::Ordering::Greater => lo = mid + 1,
            }
        }
        Ok(Err(lo))
    }

    fn needs_vm_compare(comparator: Option<&Value>, key: &Value) -> bool {
        comparator.is_some() || matches!(key, Value::Object { .. })
    }

    /// 要素に null を入れられないコレクションで、null を使ったときの例外
    pub(crate) fn reject_null(&mut self, val: &Value, owner: &str, line: u32) -> Result<(), VmOutcome> {
        if !matches!(val, Value::Null) {
            return Ok(());
        }
        let message = format!("{owner} に null は使えません（NullPointerException）");
        Err(self.raise_and_stop("NullPointerException", None, message, line))
    }

    /// 例外を送出し、途中の処理をやめるための値を返す（同じメソッドの catch で捕まる場合も含む）
    /// `IntStream.range` などで、一度に作る要素の数が多すぎないか調べる
    pub(crate) fn check_stream_length(&mut self, count: usize, line: u32) -> Result<(), VmOutcome> {
        self.check_length("Stream の要素数", count, line)
    }

    /// メモリを使いすぎないように、一度に確保する要素の数を調べる
    pub(crate) fn check_length(&mut self, what: &str, count: usize, line: u32) -> Result<(), VmOutcome> {
        let limit = self.config.max_array_length;
        if count <= limit {
            return Ok(());
        }
        self.finished = true;
        let message = format!("{what}（{count}）が上限（{limit}）を超えています");
        Err(VmOutcome::RuntimeError(Diagnostic::runtime(message, line).with_exception("OutOfMemoryError")))
    }

    pub(crate) fn raise_and_stop(
        &mut self,
        ex_type: &str,
        jdk_message: Option<String>,
        jp_diag_message: String,
        line: u32,
    ) -> VmOutcome {
        self.sync_bases.push(self.frames.len());
        let outcome = self.raise_exception_jdk(ex_type, jdk_message, jp_diag_message, line);
        self.sync_bases.pop();
        outcome.unwrap_or_else(|| VmOutcome::RuntimeError(Diagnostic::runtime("例外を処理しています", line)))
    }

    /// Set の操作に使うハッシュ値。順序付きの Set では、代わりに `key` の位置を調べておく
    pub(crate) fn set_key_hash(
        &mut self,
        set: &Rc<RefCell<crate::hash_table::JavaHashSet>>,
        key: &Value,
        line: u32,
    ) -> Result<u32, VmOutcome> {
        if !set.borrow().is_sorted() {
            return self.value_spread_hash_vm(key, line);
        }
        let comparator = set.borrow().comparator();
        if comparator.is_none() {
            self.reject_null(key, "TreeSet", line)?;
        }
        if Self::needs_vm_compare(comparator.as_ref(), key) {
            let len = set.borrow().len();
            let pos = self.tree_search(len, &|i| set.borrow().key_at(i), comparator.as_ref(), key, line)?;
            set.borrow().set_cursor(key.clone(), pos);
        }
        Ok(0)
    }

    /// Map の操作に使うハッシュ値。順序付きの Map では、代わりに `key` の位置を調べておく
    pub(crate) fn map_key_hash(
        &mut self,
        map: &Rc<RefCell<crate::hash_table::JavaHashMap>>,
        key: &Value,
        line: u32,
    ) -> Result<u32, VmOutcome> {
        if !map.borrow().is_sorted() {
            return self.value_spread_hash_vm(key, line);
        }
        let comparator = map.borrow().comparator();
        if comparator.is_none() {
            self.reject_null(key, "TreeMap のキー", line)?;
        }
        if Self::needs_vm_compare(comparator.as_ref(), key) {
            let len = map.borrow().len();
            let pos = self.tree_search(len, &|i| map.borrow().key_at(i), comparator.as_ref(), key, line)?;
            map.borrow().set_cursor(key.clone(), pos);
        }
        Ok(0)
    }

    pub(crate) fn set_add(
        &mut self,
        set: &Rc<RefCell<crate::hash_table::JavaHashSet>>,
        item: Value,
        line: u32,
    ) -> Result<bool, VmOutcome> {
        if set.borrow().backing_map.is_some() {
            let message = "keySet() や entrySet() に要素は追加できません（UnsupportedOperationException）".to_string();
            return Err(self.raise_and_stop("UnsupportedOperationException", None, message, line));
        }
        let h = self.set_key_hash(set, &item, line)?;
        let mut set = set.borrow_mut();
        set.add_with_hash(h, item, |a, b| self.values_equal_vm(a, b, line))
    }

    /// 要素を取り除く。`keySet()` / `entrySet()` なら、元の Map からも取り除く
    pub(crate) fn set_remove(
        &mut self,
        set: &Rc<RefCell<crate::hash_table::JavaHashSet>>,
        item: &Value,
        line: u32,
    ) -> Result<bool, VmOutcome> {
        let h = self.set_key_hash(set, item, line)?;
        let removed = set
            .borrow_mut()
            .remove_with_hash(h, item, |a, b| self.values_equal_vm(a, b, line))?;
        let map = set.borrow().backing_map.clone();
        if let (true, Some(map)) = (removed, map) {
            self.stop_restarting();
            let key = match item {
                Value::Native(crate::value::NativeValue::MapEntry(pair)) => &pair.key,
                other => other,
            };
            self.map_remove(&map, key, line)?;
            set.borrow_mut().mark_synced();
        }
        Ok(removed)
    }

    pub(crate) fn map_get(
        &mut self,
        map: &Rc<RefCell<crate::hash_table::JavaHashMap>>,
        key: &Value,
        line: u32,
    ) -> Result<Option<Value>, VmOutcome> {
        let h = self.map_key_hash(map, key, line)?;
        let map = map.borrow();
        map.get_with_hash(h, key, |a, b| self.values_equal_vm(a, b, line))
    }

    /// `Map.Entry` の今の値
    pub(crate) fn entry_value(&mut self, entry: &crate::value::MapEntry, line: u32) -> Result<Value, VmOutcome> {
        if let Some(map) = entry.map.as_ref().filter(|m| m.borrow().is_sorted() || matches!(entry.key, Value::Object { .. })) {
            // 自作の `hashCode` や `compareTo`、`Comparator` を呼んで探す
            let version = map.borrow().version;
            if entry.seen.get() != version {
                if let Some(value) = self.map_get(map, &entry.key, line)? {
                    entry.value.replace(value);
                }
                entry.seen.set(version);
            }
        }
        Ok(entry.value())
    }

    pub(crate) fn map_put(
        &mut self,
        map: &Rc<RefCell<crate::hash_table::JavaHashMap>>,
        key: Value,
        value: Value,
        line: u32,
    ) -> Result<Option<Value>, VmOutcome> {
        let h = self.map_key_hash(map, &key, line)?;
        let len = map.borrow().len();
        let old = map.borrow_mut().put_with_hash(h, key, value, |a, b| self.values_equal_vm(a, b, line))?;
        if map.borrow().len() > len {
            self.remove_eldest(map, line)?;
        }
        Ok(old)
    }

    /// 要素を追加したあとに、`removeEldestEntry` の結果に従って最初の要素を消す
    fn remove_eldest(
        &mut self,
        map: &Rc<RefCell<crate::hash_table::JavaHashMap>>,
        line: u32,
    ) -> Result<(), VmOutcome> {
        let Some(rule) = map.borrow().eldest_rule.clone() else { return Ok(()) };
        let Some((key, value)) = map.borrow().iter().next().map(|(k, v)| (k.clone(), v.clone())) else { return Ok(()) };
        let entry = crate::value::MapEntry {
            key: key.clone(),
            value: RefCell::new(value),
            map: Some(map.clone()),
            seen: std::cell::Cell::new(map.borrow().version),
            is_immutable: false,
        };
        let entry = Value::Native(crate::value::NativeValue::MapEntry(Rc::new(entry)));
        if self.call_closure_sync(&rule, vec![entry], line)?.as_bool() == Some(true) {
            self.map_remove(map, &key, line)?;
        }
        Ok(())
    }

    /// `merge` / `compute` / `computeIfAbsent` の前に、`key` の今の値を調べる
    pub(crate) fn map_get_for_compute(
        &mut self,
        map: &Rc<RefCell<crate::hash_table::JavaHashMap>>,
        key: &Value,
        line: u32,
    ) -> Result<Option<Value>, VmOutcome> {
        let count = map.borrow().current_mod_count();
        let before = self.remember_count(count);
        self.check_mod_count(count == before, line)?;
        if !map.borrow().is_sorted() {
            map.borrow_mut().grow_before_compute();
        }
        let h = self.map_key_hash(map, key, line)?;
        map.borrow_mut().touch(h, key, |a, b| self.values_equal_vm(a, b, line))?;
        let existing = self.map_get(map, key, line)?;
        Ok(match self.remember(Value::Optional(existing.map(Box::new))) {
            Value::Optional(existing) => existing.map(|value| *value),
            _ => None,
        })
    }

    /// `merge` / `compute` / `computeIfAbsent` で、まだないキーを加える
    pub(crate) fn map_insert_computed(
        &mut self,
        map: &Rc<RefCell<crate::hash_table::JavaHashMap>>,
        key: Value,
        value: Value,
        line: u32,
    ) -> Result<(), VmOutcome> {
        let h = self.map_key_hash(map, &key, line)?;
        map.borrow_mut().insert_first(h, key, value);
        self.remove_eldest(map, line)
    }

    /// `merge` や `computeIfAbsent` に渡した関数を呼ぶ。関数の中で同じ Map のキーを増減させると、例外になる
    pub(crate) fn call_map_function(
        &mut self,
        map: &Rc<RefCell<crate::hash_table::JavaHashMap>>,
        func: &ClosureValue,
        args: Vec<Value>,
        line: u32,
    ) -> Result<Value, VmOutcome> {
        let before = map.borrow().current_mod_count();
        let result = self.call_closure_sync(func, args, line)?;
        self.check_mod_count(map.borrow().current_mod_count() == before, line)?;
        // このあと Map を書き換える
        self.stop_restarting();
        Ok(result)
    }

    /// 関数を呼んでいる間に、コレクションの要素が追加・削除されていれば例外にする
    pub(crate) fn check_mod_count(&mut self, is_same: bool, line: u32) -> Result<(), VmOutcome> {
        if is_same {
            return Ok(());
        }
        let message = "渡した関数の中で、処理中のコレクションの要素が追加・削除されました（ConcurrentModificationException）";
        Err(self.raise_and_stop("ConcurrentModificationException", None, message.to_string(), line))
    }

    pub(crate) fn map_merge(
        &mut self,
        map: &Rc<RefCell<crate::hash_table::JavaHashMap>>,
        key: Value,
        value: Value,
        func: &ClosureValue,
        line: u32,
    ) -> Result<Value, VmOutcome> {
        let existing = self.map_get_for_compute(map, &key, line)?;
        if existing.is_none() {
            self.stop_restarting();
            self.map_insert_computed(map, key, value.clone(), line)?;
            return Ok(value);
        }
        let merged = match existing {
            Some(old) if !matches!(old, Value::Null) => self.call_map_function(map, func, vec![old, value], line)?,
            _ => value,
        };
        if matches!(merged, Value::Null) {
            self.map_remove(map, &key, line)?;
        } else {
            self.map_put(map, key, merged.clone(), line)?;
        }
        Ok(merged)
    }

    /// `items` を順に加えた HashSet
    pub(crate) fn make_set(&mut self, items: Vec<Value>, line: u32) -> Result<Value, VmOutcome> {
        let set = Rc::new(RefCell::new(crate::hash_table::JavaHashSet::new()));
        for item in items {
            self.set_add(&set, item, line)?;
        }
        Ok(Value::Set(set))
    }

    /// `Set.of`・`Map.of` の要素やキーが重複したときの例外
    fn reject_duplicate(&mut self, kind: &str, val: &Value, line: u32) -> Result<(), VmOutcome> {
        let shown = self.format_value(val);
        let (jdk, what) = match kind {
            "Map.of" => (format!("duplicate key: {shown}"), "キー"),
            _ => (format!("duplicate element: {shown}"), "要素"),
        };
        let message = format!("{kind} の{what} '{shown}' が重複しています（IllegalArgumentException）");
        Err(self.raise_and_stop("IllegalArgumentException", Some(jdk), message, line))
    }

    fn build_set_of(&mut self, items: Vec<Value>, line: u32) -> Result<Value, VmOutcome> {
        let mut set = crate::hash_table::JavaHashSet::new();
        set.immutable = true;
        set.rejects_null = true;
        let set = Rc::new(RefCell::new(set));
        for item in items {
            self.reject_null(&item, "Set.of", line)?;
            if !self.set_add(&set, item.clone(), line)? {
                self.reject_duplicate("Set.of", &item, line)?;
            }
        }
        Ok(Value::Set(set))
    }

    pub(crate) fn build_map_of(&mut self, items: &[Value], line: u32) -> Result<Value, VmOutcome> {
        let mut map = crate::hash_table::JavaHashMap::new();
        map.immutable = true;
        map.rejects_null = true;
        let map = Rc::new(RefCell::new(map));
        for pair in items.chunks_exact(2) {
            self.reject_null(&pair[0], "Map.of", line)?;
            self.reject_null(&pair[1], "Map.of", line)?;
            if self.map_put(&map, pair[0].clone(), pair[1].clone(), line)?.is_some() {
                self.reject_duplicate("Map.of", &pair[0], line)?;
            }
        }
        Ok(Value::Map(map))
    }

    fn check_capacity(&mut self, cap: i32, line: u32) -> Result<(), VmOutcome> {
        if cap < 0 {
            if let Some(o) =
                self.raise_exception("IllegalArgumentException", format!("Illegal initial capacity: {cap}"), line)
            {
                return Err(o);
            }
        }
        Ok(())
    }

    fn new_hash_set(&mut self, cap: i32, line: u32) -> Result<Value, VmOutcome> {
        self.check_capacity(cap, line)?;
        let mut set = crate::hash_table::JavaHashSet::new();
        set.set_initial_capacity(cap.max(0) as usize);
        Ok(Value::Set(Rc::new(RefCell::new(set))))
    }

    pub(crate) fn new_hash_map(&mut self, cap: i32, line: u32) -> Result<Value, VmOutcome> {
        self.check_capacity(cap, line)?;
        let mut map = crate::hash_table::JavaHashMap::new();
        map.set_initial_capacity(cap.max(0) as usize);
        Ok(Value::Map(Rc::new(RefCell::new(map))))
    }

    pub(crate) fn map_remove(
        &mut self,
        map: &Rc<RefCell<crate::hash_table::JavaHashMap>>,
        key: &Value,
        line: u32,
    ) -> Result<Option<Value>, VmOutcome> {
        let h = self.map_key_hash(map, key, line)?;
        let mut map = map.borrow_mut();
        map.remove_with_hash(h, key, |a, b| self.values_equal_vm(a, b, line))
    }

    pub(crate) fn compare_values_natural(
        &mut self,
        a: &Value,
        b: &Value,
        line: u32,
    ) -> Result<std::cmp::Ordering, VmOutcome> {
        self.reject_null_compare(a, b, line)?;
        Ok(match self.call_compare_to(a, b, line)? {
            Some(result) => result.cmp(&0),
            None => compare_sortable_values(a, b),
        })
    }

    fn reject_null_compare(&mut self, a: &Value, b: &Value, line: u32) -> Result<(), VmOutcome> {
        self.reject_null(a, "大小の比較", line)?;
        self.reject_null(b, "大小の比較", line)
    }

    /// 自作の `compareTo` があれば、その戻り値
    fn call_compare_to(&mut self, a: &Value, b: &Value, line: u32) -> Result<Option<i32>, VmOutcome> {
        if let Value::Object { class_id, .. } = a {
            if !matches!(b, Value::Null) {
                let cid = *class_id as usize;
                let func_id = self.program.classes.get(cid).and_then(|c| {
                    c.vtable
                        .iter()
                        .find(|(k, _)| {
                            k == "compareTo"
                                || k.starts_with("compareTo(")
                                || k.starts_with("compareTo#")
                        })
                        .map(|(_, fid)| *fid)
                });
                if let Some(fid) = func_id {
                    let closure = ClosureValue::Function {
                        func_id: fid,
                        captures: Vec::new(),
                    };
                    let res = self.call_closure_sync(&closure, vec![a.clone(), b.clone()], line)?;
                    return Ok(Some(res.as_int().unwrap_or(0)));
                }
            }
        }
        Ok(None)
    }

    /// `compareTo` の戻り値
    pub(crate) fn natural_compare_result(&mut self, a: &Value, b: &Value, line: u32) -> Result<i32, VmOutcome> {
        if let (Value::Str(a), Value::Str(b)) = (a, b) {
            return Ok(compare_strings(a, b));
        }
        self.reject_null_compare(a, b, line)?;
        match self.call_compare_to(a, b, line)? {
            Some(result) => Ok(result),
            None => Ok(compare_sortable_values(a, b) as i32),
        }
    }

    pub(crate) fn sort_values_natural(
        &mut self,
        items: &mut [Value],
        line: u32,
    ) -> Result<(), VmOutcome> {
        if items.len() > 1 && items.iter().any(|v| matches!(v, Value::Null)) {
            self.reject_null(&Value::Null, "並べ替え", line)?;
        }
        if !items.iter().any(|v| matches!(v, Value::Object { .. })) {
            items.sort_by(compare_sortable_values);
            return Ok(());
        }
        self.merge_sort(items, &mut |vm, a, b| Ok(vm.compare_values_natural(a, b, line)?.is_lt()))
    }

    /// 比較の結果が例外になることもある、安定な並べ替え。要素が32個より少なければ、比較の順番も JDK と同じ
    fn merge_sort(&mut self, items: &mut [Value], is_less: &mut IsLess) -> Result<(), VmOutcome> {
        const MIN_RUN: usize = 32;
        // すでに並んでいる部分を見つけ、短ければ二分探索で要素を加えて伸ばす
        let mut ends = Vec::new();
        let mut start = 0;
        while start < items.len() {
            let rest = &mut items[start..];
            let sorted = self.sorted_prefix(rest, is_less)?;
            let len = sorted.max(MIN_RUN.min(rest.len()));
            for i in sorted..len {
                let (mut low, mut high) = (0, i);
                while low < high {
                    let middle = (low + high) / 2;
                    if is_less(self, &rest[i], &rest[middle])? {
                        high = middle;
                    } else {
                        low = middle + 1;
                    }
                }
                rest[low..=i].rotate_right(1);
            }
            start += len;
            ends.push(start);
        }
        while ends.len() > 1 {
            let mut merged = Vec::with_capacity(ends.len().div_ceil(2));
            let mut start = 0;
            for pair in ends.chunks(2) {
                if let [middle, end] = *pair {
                    self.merge_runs(&mut items[start..end], middle - start, is_less)?;
                }
                start = pair[pair.len() - 1];
                merged.push(start);
            }
            ends = merged;
        }
        Ok(())
    }

    /// 先頭から並んでいる要素の数。逆順に並んでいれば、反転する
    fn sorted_prefix(&mut self, items: &mut [Value], is_less: &mut IsLess) -> Result<usize, VmOutcome> {
        if items.len() < 2 {
            return Ok(items.len());
        }
        let is_descending = is_less(self, &items[1], &items[0])?;
        let mut len = 2;
        while len < items.len() && is_less(self, &items[len], &items[len - 1])? == is_descending {
            len += 1;
        }
        if is_descending {
            items[..len].reverse();
        }
        Ok(len)
    }

    /// `middle` の前後がそれぞれ並んでいる `items` を、1つにまとめる
    fn merge_runs(&mut self, items: &mut [Value], middle: usize, is_less: &mut IsLess) -> Result<(), VmOutcome> {
        if !is_less(self, &items[middle], &items[middle - 1])? {
            return Ok(());
        }
        let left = items[..middle].to_vec();
        let (mut l, mut r) = (0, middle);
        for i in 0..items.len() {
            if l == left.len() {
                break;
            }
            if r < items.len() && is_less(self, &items[r], &left[l])? {
                items.swap(i, r);
                r += 1;
            } else {
                items[i] = left[l].clone();
                l += 1;
            }
        }
        Ok(())
    }

    pub(crate) fn sort_values_with_comparator_value(
        &mut self,
        items: &mut [Value],
        comp: &Value,
        line: u32,
    ) -> Result<(), VmOutcome> {
        match comp {
            Value::Null => self.sort_values_natural(items, line),
            Value::Closure(c) => self.sort_values_with_comparator(items, c, line),
            Value::Object { .. } => match self.comparator_closure(comp) {
                Some(closure) => self.sort_values_with_comparator(items, &closure, line),
                None => Ok(()),
            },
            _ => Ok(()),
        }
    }

    fn sort_values_with_comparator(
        &mut self,
        items: &mut [Value],
        comp: &ClosureValue,
        line: u32,
    ) -> Result<(), VmOutcome> {
        self.merge_sort(items, &mut |vm, a, b| {
            let order = vm.call_closure_sync(comp, vec![a.clone(), b.clone()], line)?;
            Ok(order.as_int().unwrap_or(0) < 0)
        })
    }

    fn pop_non_null_set(
        &mut self,
        line: u32,
        ctx: &str,
    ) -> Result<std::rc::Rc<std::cell::RefCell<crate::hash_table::JavaHashSet>>, Option<VmOutcome>> {
        match self.stack.pop().unwrap_or(Value::Null) {
            Value::Set(rc) => Ok(rc),
            _ => Err(self.raise_exception_jdk(
                "NullPointerException",
                Some(format!("Cannot invoke \"java.util.Set.{}()\"", ctx)),
                format!("null に対して Set.{} を呼び出しました（NullPointerException）", ctx),
                line,
            )),
        }
    }

    fn pop_non_null_map(
        &mut self,
        line: u32,
        ctx: &str,
    ) -> Result<std::rc::Rc<std::cell::RefCell<crate::hash_table::JavaHashMap>>, Option<VmOutcome>> {
        match self.stack.pop().unwrap_or(Value::Null) {
            Value::Map(rc) => Ok(rc),
            _ => Err(self.raise_exception_jdk(
                "NullPointerException",
                Some(format!("Cannot invoke \"java.util.Map.{}()\"", ctx)),
                format!("null に対して Map.{} を呼び出しました（NullPointerException）", ctx),
                line,
            )),
        }
    }

    fn pop_non_null_list(
        &mut self,
        line: u32,
        ctx: &str,
    ) -> Result<Rc<crate::value::Fields>, Option<VmOutcome>> {
        match self.stack.pop().unwrap_or(Value::Null) {
            Value::List(rc) => Ok(rc),
            _ => Err(self.raise_exception_jdk(
                "NullPointerException",
                Some(format!("Cannot invoke \"java.util.List.{}()\"", ctx)),
                format!("null に対して List.{} を呼び出しました（NullPointerException）", ctx),
                line,
            )),
        }
    }

    fn pop_non_null_string(&mut self, line: u32, ctx: &str) -> Result<String, Option<VmOutcome>> {
        self.pop_text(line, ctx).map(|s| (*s).clone())
    }

    /// `original` と同じ内容なら、JDK と同じように、新しい文字列を作らずに返す
    fn push_text(&mut self, original: &Rc<String>, result: String) {
        self.stack.push(if **original == result { Value::Str(original.clone()) } else { Value::str(result) });
    }

    fn pop_text(&mut self, line: u32, ctx: &str) -> Result<Rc<String>, Option<VmOutcome>> {
        match self.stack.pop().unwrap_or(Value::Null) {
            Value::Str(s) => Ok(s),
            _ => Err(self.raise_exception_jdk(
                "NullPointerException",
                Some(match ctx.split_once(" の") {
                    // `split の引数` や `replace の第2引数`
                    Some((method, arg)) => {
                        let index = if arg.contains('2') { 2 } else { 1 };
                        crate::null_args::null_argument(method, index).unwrap_or_default().to_string()
                    }
                    None if ctx == "StringBuilder" => crate::null_args::null_argument(ctx, 1).unwrap_or_default().to_string(),
                    None => format!("Cannot invoke \"String.{ctx}()\""),
                }),
                format!("null に対して {} を呼び出しました（NullPointerException）", ctx),
                line,
            )),
        }
    }

    /// 配列 `array` を、`wanted` の型の配列として扱えるか
    fn array_matches(&self, array: &crate::value::Fields, wanted: ArrayType) -> bool {
        use ArrayBase as B;
        let is_letter = |wanted: B, letters: &[u8]| matches!(wanted, B::Primitive(l) | B::Boxed(l) if letters.contains(&l));
        let Some(actual) = array.array_type() else {
            // 作ったときの型が分からない配列は、中身で見分ける
            let first = array.borrow().first().cloned();
            return match first {
                None | Some(Value::Null) => true,
                Some(Value::Array(inner)) if wanted.dims > 1 => {
                    self.array_matches(&inner, ArrayType { dims: wanted.dims - 1, ..wanted })
                }
                Some(Value::Array(_)) => matches!(wanted.base, B::Object | B::Other),
                Some(_) if wanted.dims > 1 => false,
                Some(Value::Int(_)) => is_letter(wanted.base, b"IBS"),
                Some(Value::Long(_)) => is_letter(wanted.base, b"J"),
                Some(Value::Float(_)) => is_letter(wanted.base, b"F"),
                Some(Value::Double(_)) => is_letter(wanted.base, b"D"),
                Some(Value::Char(_)) => is_letter(wanted.base, b"C"),
                Some(Value::Bool(_)) => is_letter(wanted.base, b"Z"),
                Some(Value::Str(_)) => matches!(wanted.base, B::String | B::Object | B::Other),
                Some(_) => !matches!(wanted.base, B::Primitive(_) | B::Boxed(_) | B::String),
            };
        };
        if wanted.dims != actual.dims {
            return wanted.dims < actual.dims && matches!(wanted.base, B::Object | B::Other);
        }
        match (wanted.base, actual.base) {
            (wanted, actual) if wanted == actual => true,
            (B::Primitive(_), _) | (_, B::Primitive(_)) => false,
            (B::Object | B::Other, _) => true,
            (B::Class(wanted), B::Class(actual)) => self.is_subclass_of(actual, wanted),
            (B::Exception(wanted), B::Exception(actual)) => {
                let name = |i: u8| exceptions::BUILTIN_EXCEPTIONS[i as usize].name;
                exceptions::is_subtype(name(actual), name(wanted))
            }
            _ => false,
        }
    }

    fn is_subclass_of(&self, class_id: u16, target: u16) -> bool {
        let mut stack = vec![class_id];
        let mut visited = Vec::new();
        while let Some(c) = stack.pop() {
            if c == target {
                return true;
            }
            if visited.contains(&c) || visited.len() > 64 {
                continue;
            }
            visited.push(c);
            if let Some(meta) = self.program.classes.get(c as usize) {
                stack.extend(meta.parent.iter().chain(&meta.interfaces));
            }
        }
        false
    }

    /// ラムダ式やメソッド参照の、関数型インターフェースの番号。分からなければ `None`
    fn closure_kind(&self, closure: &ClosureValue) -> Option<u8> {
        match closure {
            ClosureValue::Function { func_id, .. } => self.program.closure_kinds.get(func_id).copied(),
            _ => None,
        }
    }

    /// `kind` の関数型インターフェースを実装したオブジェクトを、関数として呼べる値にする
    fn functional_method(&self, val: &Value, kind: u8) -> Option<Value> {
        let Value::Object { class_id, .. } = val else { return None };
        let (_, key) = self.program.classes.get(*class_id as usize)?.functional.iter().find(|(k, _)| *k == kind)?;
        let func_id = self.find_vtable_method(*class_id, key)?;
        Some(Value::Closure(Rc::new(ClosureValue::Method { receiver: val.clone(), func_id })))
    }

    fn value_matches_tag(&self, val: &Value, tag: TypeTag, allow_null: bool) -> bool {
        if matches!(val, Value::Null) {
            return allow_null;
        }
        let contents = match tag {
            TypeTag::List | TypeTag::Set | TypeTag::Map | TypeTag::Collection => self.collection_contents(val),
            _ => None,
        };
        let val = contents.as_ref().unwrap_or(val);
        // ラムダ式は、どのインターフェースのものかを覚えていないので、インターフェースへのキャストはすべて許す
        if let (Value::Closure(_), TypeTag::Class(cid), true) = (val, tag, allow_null) {
            return self.program.classes.get(cid as usize).is_some_and(|c| c.is_interface);
        }
        match tag {
            TypeTag::Object => true,
            TypeTag::Number => match val {
                Value::Int(_) | Value::Long(_) | Value::Float(_) | Value::Double(_) => true,
                Value::Native(n) => matches!(n.builtin_class(), BuiltinClass::BigDecimal | BuiltinClass::BigInteger),
                _ => false,
            },
            TypeTag::CharSequence => matches!(val, Value::Str(_) | Value::StringBuilder(_)),
            TypeTag::StringBuilder => matches!(val, Value::StringBuilder(_)),
            TypeTag::Stream => matches!(val, Value::Stream(_) | Value::LazyStream(_)),
            TypeTag::Enum | TypeTag::Record => match val {
                Value::Object { class_id, .. } => {
                    let classes = &self.program.classes;
                    let parents = std::iter::successors(classes.get(*class_id as usize), |c| classes.get(c.parent? as usize));
                    parents.take(64).any(|c| if tag == TypeTag::Enum { c.is_enum } else { c.is_record })
                }
                Value::Native(n) => tag == TypeTag::Enum && matches!(n.builtin_class(), BuiltinClass::DayOfWeek | BuiltinClass::Month),
                _ => false,
            },
            TypeTag::Functional(kind) => match val {
                Value::Closure(closure) => match self.closure_kind(closure) {
                    Some(found) => found == kind,
                    None => true,
                },
                Value::Object { .. } => self.functional_method(val, kind).is_some(),
                _ => false,
            },
            TypeTag::Comparable => match val {
                Value::Array(_) | Value::List(_) | Value::Set(_) | Value::Map(_) | Value::Optional(_) => false,
                Value::Object { class_id, .. } => {
                    self.program.classes.get(*class_id as usize).is_some_and(|c| c.is_comparable)
                }
                Value::Native(n) => !matches!(n.builtin_class(), BuiltinClass::PriorityQueue | BuiltinClass::Random),
                _ => true,
            },
            TypeTag::String => matches!(val, Value::Str(_)),
            TypeTag::Int => matches!(val, Value::Int(_)),
            // `Byte` と `Integer` の値は区別していないので、範囲だけを調べる
            TypeTag::Byte => matches!(val, Value::Int(n) if i8::try_from(*n).is_ok()),
            TypeTag::Short => matches!(val, Value::Int(n) if i16::try_from(*n).is_ok()),
            TypeTag::Long => matches!(val, Value::Long(_)),
            TypeTag::Float => matches!(val, Value::Float(_)),
            TypeTag::Double => matches!(val, Value::Double(_)),
            TypeTag::Char => matches!(val, Value::Char(_)),
            TypeTag::Boolean => matches!(val, Value::Bool(_)),
            TypeTag::Array(wanted) => match (val, wanted) {
                (Value::Array(array), Some(wanted)) => self.array_matches(array, wanted),
                (Value::Array(_), None) => true,
                _ => false,
            },
            TypeTag::List => matches!(val, Value::List(_)),
            TypeTag::Collection => matches!(
                val,
                Value::List(_) | Value::Set(_) | Value::Native(crate::value::NativeValue::PriorityQueue(_))
            ),
            TypeTag::Set => matches!(val, Value::Set(_)),
            TypeTag::Map => matches!(val, Value::Map(_)),
            TypeTag::Optional => matches!(val, Value::Optional(_)),
            TypeTag::Class(target_cid) => match val {
                Value::Object { class_id, .. } => self.is_subclass_of(*class_id, target_cid),
                // `Iterator` と `Iterable` は、クラスとして用意してある
                _ => match self.program.classes.get(target_cid as usize).map(|c| c.jvm_name.as_str()) {
                    Some("Main$Iterator") => matches!(val, Value::Native(NativeValue::Iterator(_))),
                    Some("Main$Iterable") => {
                        matches!(val, Value::List(_) | Value::Set(_) | Value::Native(NativeValue::PriorityQueue(_)))
                    }
                    _ => false,
                },
            },
            TypeTag::Exception(idx) => self.is_throwable_of(val, exceptions::BUILTIN_EXCEPTIONS[idx as usize].name),
            // `DecimalFormat` は `NumberFormat` でもある
            TypeTag::Builtin(BuiltinClass::NumberFormat) => matches!(val, Value::Native(crate::value::NativeValue::NumberFormat(_))),
            TypeTag::Builtin(bc) => matches!(val, Value::Native(n) if n.builtin_class() == bc),
        }
    }

    /// `getClass().getName()` の値
    pub(crate) fn class_name_of(&self, val: &Value) -> String {
        let lib = |name: &str| qualified_name(name);
        match val {
            Value::Object { class_id, .. } => self
                .program
                .classes
                .get(*class_id as usize)
                .map(|c| c.jvm_name.clone())
                .unwrap_or_else(|| lib("Object")),
            Value::Exception { ex_type, .. } => self.format_exception_fqn(ex_type),
            Value::Native(NativeValue::StdIn) => "java.io.BufferedInputStream".to_string(),
            Value::Str(_) => lib("String"),
            Value::Int(_) => lib("Integer"),
            Value::Long(_) => lib("Long"),
            Value::Float(_) => lib("Float"),
            Value::Double(_) => lib("Double"),
            Value::Bool(_) => lib("Boolean"),
            Value::Char(_) => lib("Character"),
            Value::StringBuilder(_) => lib("StringBuilder"),
            Value::Optional(_) => lib("Optional"),
            Value::List(rc) => match rc.list_kind.get() {
                Some(ListMutability::Stack) => lib("Stack"),
                Some(ListMutability::Deque) => lib("ArrayDeque"),
                Some(ListMutability::ListOf) if rc.borrow().len() <= 2 && !rc.borrow().is_empty() => {
                    "java.util.ImmutableCollections$List12".to_string()
                }
                Some(ListMutability::ListOf | ListMutability::Snapshot) => {
                    "java.util.ImmutableCollections$ListN".to_string()
                }
                Some(ListMutability::FixedSize) => "java.util.Arrays$ArrayList".to_string(),
                _ => rc.list_class().name().unwrap_or("java.util.ArrayList").to_string(),
            },
            Value::Set(rc) if set_class(&rc.borrow()).is_some() => set_class(&rc.borrow()).unwrap_or_default().to_string(),
            Value::Map(rc) if map_class(&rc.borrow()).is_some() => map_class(&rc.borrow()).unwrap_or_default().to_string(),
            Value::Set(rc) => lib(match rc.borrow() {
                s if s.is_sorted() => "TreeSet",
                s if s.is_linked() => "LinkedHashSet",
                _ => "HashSet",
            }),
            Value::Map(rc) => lib(match rc.borrow() {
                m if m.is_sorted() => "TreeMap",
                m if m.is_linked() => "LinkedHashMap",
                m if m.concurrent => "ConcurrentHashMap",
                _ => "HashMap",
            }),
            Value::Array(array) => {
                if let Some(ArrayType { base: ArrayBase::Class(cid), dims }) = array.array_type() {
                    let name = self.program.classes.get(cid as usize).map_or("Object", |c| c.jvm_name.as_str());
                    return format!("{}L{name};", "[".repeat(usize::from(dims)));
                }
                let shown = val.to_java_string();
                shown.split('@').next().unwrap_or("[Ljava.lang.Object;").to_string()
            }
            Value::Native(n) => lib(n.builtin_class().display_name()),
            _ => lib("Object"),
        }
    }

    /// `new int[2][3][4]` のような、3次元以上の配列
    fn new_multi_array(&mut self, initial: &Value, sizes: &[i32], line: u32) -> Result<Value, VmOutcome> {
        if let Some(size) = sizes.iter().find(|&&s| s < 0) {
            let message = "配列のサイズに負の数は指定できません（NegativeArraySizeException）".to_string();
            let outcome = self.raise_exception_jdk("NegativeArraySizeException", Some(size.to_string()), message, line);
            return outcome.map_or(Ok(Value::Null), Err);
        }
        let mut count = 1usize;
        let mut total = 0usize;
        for &size in sizes {
            count = count.saturating_mul(size as usize);
            total = total.saturating_add(count);
        }
        if total > self.config.max_array_length {
            self.finished = true;
            let message = format!("配列の総要素数が上限（{}）を超えています", self.config.max_array_length);
            return Err(VmOutcome::RuntimeError(Diagnostic::runtime(message, line).with_exception("OutOfMemoryError")));
        }
        fn build(initial: &Value, sizes: &[i32]) -> Value {
            match sizes.split_first() {
                Some((&size, rest)) => Value::new_array((0..size).map(|_| build(initial, rest)).collect()),
                None => initial.clone(),
            }
        }
        Ok(build(initial, sizes))
    }

    /// JDK と同じ形の ClassCastException のメッセージ
    fn class_cast_message(&self, val: &Value, tag: TypeTag) -> String {
        let from = self.class_name_of(val);
        let to = match tag {
            TypeTag::Class(cid) => self.program.classes[cid as usize].jvm_name.clone(),
            TypeTag::Exception(i) => self.format_exception_fqn(exceptions::BUILTIN_EXCEPTIONS[i as usize].name),
            TypeTag::Builtin(bc) => qualified_name(bc.display_name()),
            TypeTag::Array(None) => return format!("class {from} cannot be cast to an array class"),
            TypeTag::Array(Some(wanted)) => {
                let array = Value::new_array(Vec::new());
                if let Value::Array(rc) = &array {
                    rc.tag(wanted);
                }
                self.class_name_of(&array)
            }
            TypeTag::String => qualified_name("String"),
            TypeTag::Int => qualified_name("Integer"),
            TypeTag::Byte => qualified_name("Byte"),
            TypeTag::Short => qualified_name("Short"),
            TypeTag::Long => qualified_name("Long"),
            TypeTag::Float => qualified_name("Float"),
            TypeTag::Double => qualified_name("Double"),
            TypeTag::Char => qualified_name("Character"),
            TypeTag::Boolean => qualified_name("Boolean"),
            TypeTag::List => qualified_name("List"),
            TypeTag::Collection => qualified_name("Collection"),
            TypeTag::Set => qualified_name("Set"),
            TypeTag::Map => qualified_name("Map"),
            TypeTag::Optional => qualified_name("Optional"),
            TypeTag::Object => qualified_name("Object"),
            TypeTag::Number => qualified_name("Number"),
            TypeTag::Comparable => qualified_name("Comparable"),
            TypeTag::CharSequence => qualified_name("CharSequence"),
            TypeTag::StringBuilder => qualified_name("StringBuilder"),
            TypeTag::Stream => "java.util.stream.Stream".to_string(),
            TypeTag::Enum => "java.lang.Enum".to_string(),
            TypeTag::Record => "java.lang.Record".to_string(),
            TypeTag::Functional(kind) => qualified_name(demitasse_core::functional::kind_name(kind)),
        };
        const BASE: &str = "in module java.base of loader 'bootstrap'";
        const APP: &str = "in unnamed module of loader 'app'";
        let place = |name: &str| if name.starts_with("java.") || name.starts_with('[') { BASE } else { APP };
        let detail = if place(&from) == place(&to) {
            format!("{from} and {to} are {}", place(&to))
        } else {
            format!("{from} is {}; {to} is {}", place(&from), place(&to))
        };
        format!("class {from} cannot be cast to class {to} ({detail})")
    }

    pub(crate) fn raise_exception(
        &mut self,
        ex_type: &str,
        message: String,
        line: u32,
    ) -> Option<VmOutcome> {
        self.raise_exception_jdk(ex_type, Some(message.clone()), message, line)
    }

    /// いま実行している関数の番号と、命令の番号
    pub(crate) fn current_op(&self) -> Option<(u16, usize)> {
        let frame = self.frames.last()?;
        Some((frame.func_id, frame.ip.checked_sub(1)?))
    }

    pub(crate) fn raise_exception_jdk(
        &mut self,
        ex_type: &str,
        jdk_message: Option<String>,
        jp_diag_message: String,
        line: u32,
    ) -> Option<VmOutcome> {
        self.raise_exception_with_cause(ex_type, jdk_message, None, jp_diag_message, line)
    }

    pub(crate) fn raise_exception_with_cause(
        &mut self,
        ex_type: &str,
        jdk_message: Option<String>,
        cause: Option<Box<Value>>,
        jp_diag_message: String,
        line: u32,
    ) -> Option<VmOutcome> {
        let jdk_message = match ex_type {
            // `because` のあるメッセージは、もう書き終わっている
            "NullPointerException" if !jdk_message.as_ref().is_some_and(|m| m.contains(" because ")) => self.explain_null(jdk_message),
            _ => jdk_message,
        };
        let value = Value::Exception {
            ex_type: ex_type.to_string(),
            message: jdk_message,
            cause,
            state: Default::default(),
        };
        self.raise_value_with_diag(value, Some(jp_diag_message), line)
    }

    /// 例外オブジェクトを送出する
    pub(crate) fn raise_value(&mut self, value: Value, line: u32) -> Option<VmOutcome> {
        self.raise_value_with_diag(value, None, line)
    }

    fn raise_value_with_diag(
        &mut self,
        value: Value,
        diag_message: Option<String>,
        line: u32,
    ) -> Option<VmOutcome> {
        let matched_idx = self
            .handlers
            .iter()
            .rposition(|h| h.exception_type == "__finally__" || self.is_throwable_of(&value, &h.exception_type));
        if let Some(idx) = matched_idx {
            let handler = self.handlers[idx].clone();
            self.handlers.truncate(idx);
            self.frames.truncate(handler.frame_depth);
            while self.pending_calls.last().is_some_and(|call| call.frame_depth >= handler.frame_depth) {
                self.pending_calls.pop();
            }
            self.stack.truncate(handler.stack_depth);
            if let Some(frame) = self.frames.last_mut() {
                frame.ip = handler.catch_ip;
            }
            self.stack.push(value);
            let _ = handler.group_id;
            if self.sync_bases.last().is_some_and(|&base| self.frames.len() <= base) {
                // catch は、ラムダを呼んだ標準ライブラリの処理よりも外側にある。
                // 途中の処理を続けないよう、エラーとして呼び出し元まで戻す
                self.unwinding = true;
                return Some(VmOutcome::RuntimeError(Diagnostic::runtime("例外を処理しています", line)));
            }
            None
        } else {
            let ex_type = match &value {
                Value::Exception { ex_type, .. } => ex_type.clone(),
                Value::Object { class_id, .. } => self.program.classes[*class_id as usize].name.clone(),
                _ => "Exception".to_string(),
            };
            let message = match diag_message {
                Some(m) => m,
                None => match self.throwable_message(&value, line) {
                    Ok(Value::Null) => ex_type.clone(),
                    Ok(m) => m.to_java_string(),
                    Err(outcome) => return Some(outcome),
                },
            };
            self.finished = true;
            Some(VmOutcome::RuntimeError(
                Diagnostic::runtime(message, line).with_exception(ex_type),
            ))
        }
    }

    /// 例外 `val` が、catch 節などに書かれた型 `type_name`（`A|B` 形式も可）に当てはまるか
    fn is_throwable_of(&self, val: &Value, type_name: &str) -> bool {
        type_name.split('|').map(str::trim).any(|t| match val {
            Value::Exception { ex_type, .. } => exceptions::is_subtype(ex_type, t),
            Value::Object { class_id, .. } => {
                let mut cur = Some(*class_id);
                while let Some(meta) = cur.and_then(|c| self.program.classes.get(c as usize)) {
                    if meta.unique_name == t {
                        return true;
                    }
                    if let Some(sup) = &meta.super_exception {
                        return exceptions::is_subtype(sup, t);
                    }
                    cur = meta.parent;
                }
                false
            }
            _ => false,
        })
    }

    fn is_user_exception(&self, class_id: u16) -> bool {
        let mut cur = Some(class_id);
        while let Some(meta) = cur.and_then(|c| self.program.classes.get(c as usize)) {
            if meta.super_exception.is_some() {
                return true;
            }
            cur = meta.parent;
        }
        false
    }

    /// `getMessage()`（自作例外でのオーバーライドを含む）
    fn throwable_message(&mut self, val: &Value, line: u32) -> Result<Value, VmOutcome> {
        match val {
            Value::Exception { message: Some(m), .. } => Ok(Value::str(m.clone())),
            Value::Object { class_id, fields } => {
                if let Some(func_id) = self.find_vtable_method(*class_id, "getMessage()") {
                    let closure = ClosureValue::Function {
                        func_id,
                        captures: Vec::new(),
                    };
                    return self.call_closure_sync(&closure, vec![val.clone()], line);
                }
                Ok(fields.borrow().first().cloned().unwrap_or(Value::Null))
            }
            _ => Ok(Value::Null),
        }
    }

    /// 自作のクラスが `key`（`getCause()` など）をオーバーライドしていれば、それを呼ぶ
    fn call_override(&mut self, value: Option<&Value>, key: &str, line: u32) -> Option<Result<Value, VmOutcome>> {
        let Some(value @ Value::Object { class_id, .. }) = value else { return None };
        let func_id = self.find_vtable_method(*class_id, key)?;
        let closure = ClosureValue::Function { func_id, captures: Vec::new() };
        Some(self.call_closure_sync(&closure, vec![value.clone()], line))
    }

    fn localized_message(&mut self, value: &Value, line: u32) -> Result<Value, VmOutcome> {
        match self.call_override(Some(value), "getLocalizedMessage()", line) {
            Some(result) => result,
            None => self.throwable_message(value, line),
        }
    }

    /// `Throwable.toString()`：「クラス名: メッセージ」
    fn throwable_to_string(&mut self, val: &Value, line: u32) -> Result<String, VmOutcome> {
        let Value::Object { class_id, .. } = val else {
            return Ok(self.format_value(val));
        };
        let name = self.program.classes[*class_id as usize].jvm_name.clone();
        Ok(match self.localized_message(val, line)? {
            Value::Null => name,
            m => format!("{}: {}", name, m.to_java_string()),
        })
    }

    /// `Class.isInstance()`。`target` は `java.lang.String` のような名前
    fn is_instance_of_name(&self, value: &Value, target: &str) -> bool {
        if matches!(value, Value::Null) {
            return false;
        }
        if target == "java.lang.Object" {
            return true;
        }
        let simple = simple_class_name(target);
        let mut queue = Vec::new();
        match value {
            Value::Object { class_id, .. } => queue.push(*class_id),
            Value::Exception { ex_type, .. } => return demitasse_core::exceptions::is_subtype(ex_type, &simple),
            _ => {}
        }
        while let Some(meta) = queue.pop().and_then(|id| self.program.classes.get(id as usize)) {
            let inherits = |root: &String| demitasse_core::exceptions::is_subtype(root, &simple);
            if meta.jvm_name == target || meta.super_exception.as_ref().is_some_and(inherits) {
                return true;
            }
            queue.extend(meta.parent.iter().chain(&meta.interfaces));
        }
        let class = self.class_name_of(value);
        let is_number = |name: &str| {
            matches!(simple_class_name(name).as_str(), "Integer" | "Long" | "Double" | "Float" | "Short" | "Byte" | "BigDecimal" | "BigInteger")
        };
        class == target
            || match target {
                "java.lang.Number" => is_number(&class),
                "java.lang.CharSequence" => class == "java.lang.String",
                "java.lang.Comparable" => is_number(&class) || matches!(class.as_str(), "java.lang.String" | "java.lang.Character" | "java.lang.Boolean"),
                "java.util.List" | "java.util.Collection" => matches!(value, Value::List(_)),
                "java.util.Set" => matches!(value, Value::Set(_)),
                "java.util.Map" => matches!(value, Value::Map(_)),
                _ => false,
            }
    }

    /// `Class.getSuperclass()`。`Object` とインターフェースには親クラスがない
    fn superclass_name(&self, name: &str) -> Option<String> {
        if let Some(meta) = self.program.classes.iter().find(|c| c.jvm_name == name) {
            if let Some(parent) = meta.parent {
                return Some(self.program.classes[parent as usize].jvm_name.clone());
            }
            if let Some(exception) = &meta.super_exception {
                return Some(self.format_exception_fqn(exception));
            }
            return match (meta.is_interface, meta.is_enum, meta.is_record) {
                (true, ..) => None,
                (_, true, _) => Some("java.lang.Enum".to_string()),
                (.., true) => Some("java.lang.Record".to_string()),
                _ => Some("java.lang.Object".to_string()),
            };
        }
        let simple = name.rsplit('.').next().unwrap_or(name);
        if let Some(i) = exceptions::index_of(simple) {
            let parent = exceptions::BUILTIN_EXCEPTIONS[i].parent;
            return Some(if parent.is_empty() { "java.lang.Object".to_string() } else { self.format_exception_fqn(parent) });
        }
        match name {
            "java.lang.Object" => None,
            "java.lang.Integer" | "java.lang.Long" | "java.lang.Double" | "java.lang.Float" | "java.lang.Short"
            | "java.lang.Byte" => Some("java.lang.Number".to_string()),
            "java.util.ArrayList" => Some("java.util.AbstractList".to_string()),
            "java.util.HashMap" | "java.util.TreeMap" => Some("java.util.AbstractMap".to_string()),
            "java.util.LinkedHashMap" => Some("java.util.HashMap".to_string()),
            "java.util.HashSet" | "java.util.TreeSet" => Some("java.util.AbstractSet".to_string()),
            _ => Some("java.lang.Object".to_string()),
        }
    }

    fn format_exception_fqn(&self, ex_type: &str) -> String {
        if ex_type.contains('.') || ex_type.contains('$') {
            return ex_type.to_string();
        }
        match exceptions::index_of(ex_type) {
            Some(i) => format!("{}.{}", exceptions::BUILTIN_EXCEPTIONS[i].package, ex_type),
            None => ex_type.to_string(),
        }
    }

    fn raise_call_depth_exceeded(&mut self, line: u32) -> Option<VmOutcome> {
        let message = format!(
            "メソッド呼び出しの深さが上限（{}）を超えました。無限再帰になっていませんか？",
            self.config.max_call_depth
        );
        self.raise_exception_jdk("StackOverflowError", None, message, line)
    }

    /// 途中で中断して最初からやり直しても、結果が変わらない命令なら、その引数の数。
    /// 関数を呼ぶ前にコレクションなどを書き換える命令は、やり直せない
    fn restartable_args(&self, op: OpCode) -> Option<usize> {
        let argc = match op {
            OpCode::ToString => 1,
            // `andThen` や `negate` などで組み合わせた関数
            OpCode::CallClosure(argc) => {
                let callee = self.stack.get(self.stack.len().checked_sub(usize::from(argc) + 1)?);
                return is_combined(callee?).then_some(usize::from(argc) + 1);
            }
            OpCode::CallVirtual(_, argc, NO_DEFAULT_METHOD) => {
                let receiver = self.stack.get(self.stack.len().checked_sub(usize::from(argc))?);
                return is_combined(receiver?).then_some(usize::from(argc));
            }
            OpCode::CallBuiltin(
                BuiltinId::IoPrintln
                | BuiltinId::IoPrint
                | BuiltinId::IoPrintf
                | BuiltinId::StrFormat
                | BuiltinId::ArraysToString
                | BuiltinId::ArraysDeepToString
                | BuiltinId::ArraysSort
                | BuiltinId::ListForEach
                | BuiltinId::ListRemoveIf
                | BuiltinId::ListSortBy
                | BuiltinId::ListAdd
                | BuiltinId::ListContains
                | BuiltinId::ListRemoveValue
                | BuiltinId::SetCopy
                | BuiltinId::SetAdd
                | BuiltinId::SetContains
                | BuiltinId::SetRemove
                | BuiltinId::MapPut
                | BuiltinId::MapGet
                | BuiltinId::MapGetOrDefault
                | BuiltinId::MapContainsKey
                | BuiltinId::MapContainsValue
                | BuiltinId::MapRemove
                | BuiltinId::OptOrElseGet
                | BuiltinId::OptIfPresent
                | BuiltinId::OptIfPresentOrElse
                | BuiltinId::OptMap
                | BuiltinId::OptFlatMap
                | BuiltinId::OptFilter
                | BuiltinId::StreamSorted
                | BuiltinId::StreamSortedBy
                | BuiltinId::StreamToList
                | BuiltinId::StreamToUnmodifiableList
                | BuiltinId::StreamToSet
                | BuiltinId::StreamJoining
                | BuiltinId::StreamForEach
                | BuiltinId::StreamCount
                | BuiltinId::StreamReduceWithIdentity
                | BuiltinId::StreamReduceOptional
                | BuiltinId::StreamFindFirst
                | BuiltinId::StreamAnyMatch
                | BuiltinId::StreamAllMatch
                | BuiltinId::StreamNoneMatch
                | BuiltinId::StreamSum
                | BuiltinId::StreamAverage
                | BuiltinId::StreamMin
                | BuiltinId::StreamMax
                | BuiltinId::StreamMinBy
                | BuiltinId::StreamMaxBy,
                argc,
            ) => usize::from(argc),
            OpCode::CallNative(name, argc) => {
                let Some(Constant::String(name)) = self.program.constants.get(name as usize) else { return None };
                let argc = usize::from(argc);
                let (owner, method) = name.split_once("::")?;
                let is_restartable = match owner {
                    "Stream" => method != "take",
                    "Collectors" => match method {
                        "toCollection" => false,
                        // 渡された関数が作った Map に書き込むもの
                        "groupingBy" => !matches!(self.stack.get((self.stack.len() + 2).checked_sub(argc)?), Some(Value::Closure(_))),
                        "toMap" => argc < 5,
                        _ => true,
                    },
                    // 要素を1つずつ書き換えるもの
                    "Collections" => !matches!(method, "addAll" | "replaceAll"),
                    "Set" => !matches!(method, "addAll" | "removeAll" | "retainAll" | "pollFirst" | "pollLast"),
                    "Map" => !matches!(method, "putAll" | "putFirst" | "putLast" | "pollFirstEntry" | "pollLastEntry"),
                    "List" => matches!(
                        method,
                        "indexOf" | "lastIndexOf" | "replaceAll" | "removeAll" | "retainAll" | "containsAll"
                    ),
                    "PriorityQueue" => matches!(method, "add" | "offer" | "poll" | "contains" | "remove"),
                    "Dynamic" => matches!(method, "compareTo" | "test" | "apply"),
                    "Object" => matches!(method, "equals" | "hashCode"),
                    "Objects" | "Optional" | "Arrays" | "Boxed" => true,
                    _ => false,
                };
                if !is_restartable {
                    return None;
                }
                argc
            }
            _ => return None,
        };
        let args = &self.stack[self.stack.len().checked_sub(argc)?..];
        let is_unsafe = |value: &Value| match value {
            // やり直すと違う値になる
            Value::LazyStream(stream) => matches!(stream.source, StreamSource::Random(..)),
            // 調べたり追加したりしたあとに、並び順や要素が変わる
            Value::Map(map) => map.try_borrow().is_ok_and(|map| map.access_order || map.eldest_rule.is_some()),
            _ => false,
        };
        (!args.iter().any(is_unsafe)).then_some(argc)
    }

    /// 命令を実行する。関数の呼び出しが深くなっていれば、中断してやり直せるようにする
    fn exec_nested_op(&mut self, op: OpCode, line: u32, frame_idx: usize) -> Option<VmOutcome> {
        if self.sync_bases.len() >= PENDING_CALL_DEPTH {
            if let Some(argc) = self.restartable_args(op) {
                let stack_depth = self.stack.len() - argc;
                return self.exec_restartable(PendingCall {
                    op,
                    line,
                    frame_depth: frame_idx + 1,
                    stack_depth,
                    args: self.stack[stack_depth..].to_vec(),
                    recorded: Vec::new(),
                });
            }
        }
        self.exec_op(op, line, frame_idx)
    }

    /// 関数の戻り値が得られたので、待っていた命令をやり直す
    fn resume_pending_call(&mut self) -> Option<VmOutcome> {
        let mut call = self.pending_calls.pop()?;
        let result = if self.stack.len() > call.stack_depth { self.stack.pop() } else { None };
        call.recorded.push(result.unwrap_or(Value::Null));
        self.stack.truncate(call.stack_depth);
        self.stack.extend(call.args.iter().cloned());
        self.exec_restartable(call)
    }

    fn exec_restartable(&mut self, mut call: PendingCall) -> Option<VmOutcome> {
        let recorded = std::mem::take(&mut call.recorded);
        self.restart = Some(Restart { recorded, position: 0, suspended: None });
        let outcome = self.exec_op(call.op, call.line, call.frame_depth - 1);
        let Some(Restart { recorded, suspended: Some((closure, args)), .. }) = self.restart.take() else {
            return outcome;
        };
        let line = call.line;
        self.stack.truncate(call.stack_depth);
        if self.pending_calls.len() >= MAX_PENDING_CALLS {
            let message = format!(
                "ラムダ式などの中からの呼び出しの深さが上限（{MAX_PENDING_CALLS}）を超えました。無限再帰になっていませんか？"
            );
            return self.raise_exception_jdk("StackOverflowError", None, message, line);
        }
        call.recorded = recorded;
        self.pending_calls.push(call);
        self.invoke_closure_on_stack(&closure, args, line)
    }

    /// やり直しても同じ値を使えるように、最初に調べた値を覚えておく
    pub(crate) fn remember(&mut self, value: Value) -> Value {
        let Some(restart) = &mut self.restart else { return value };
        restart.position += 1;
        if let Some(recorded) = restart.recorded.get(restart.position - 1) {
            return recorded.clone();
        }
        restart.recorded.push(value.clone());
        value
    }

    /// `remember` の、要素の一覧用
    pub(crate) fn remember_items(&mut self, items: Vec<Value>) -> Vec<Value> {
        if self.restart.is_none() {
            return items;
        }
        match self.remember(Value::new_list(items)) {
            Value::List(items) => items.borrow().clone(),
            _ => Vec::new(),
        }
    }

    /// これから書き換えを始めるので、この命令はもうやり直さない
    pub(crate) fn stop_restarting(&mut self) {
        self.restart = None;
    }

    /// `remember` の、変更回数用
    pub(crate) fn remember_count(&mut self, count: u64) -> u64 {
        match self.remember(Value::Long(count as i64)) {
            Value::Long(count) => count as u64,
            _ => count,
        }
    }

    /// やり直している命令が、すでに終わった関数の呼び出しまで進めているところか
    pub(crate) fn is_replaying(&self) -> bool {
        self.restart.as_ref().is_some_and(|restart| restart.position < restart.recorded.len())
    }

    fn invoke_closure_on_stack(
        &mut self,
        closure: &ClosureValue,
        args: Vec<Value>,
        line: u32,
    ) -> Option<VmOutcome> {
        match closure {
            ClosureValue::Function { func_id, captures } => {
                if self.frames.len() >= self.config.max_call_depth {
                    return self.raise_call_depth_exceeded(line);
                }
                let local_count = self.program.functions[*func_id as usize].local_count as usize;
                let mut locals = self.alloc_locals(local_count);
                for (i, a) in args.into_iter().enumerate() {
                    if i < locals.len() {
                        locals[i] = a;
                    }
                }
                let cap_offset = local_count.saturating_sub(captures.len()).min(
                    self.program.functions[*func_id as usize].param_count as usize
                        - captures.len().min(self.program.functions[*func_id as usize].param_count as usize),
                );
                for (i, c) in captures.iter().enumerate() {
                    if cap_offset + i < locals.len() {
                        locals[cap_offset + i] = c.clone();
                    }
                }
                self.frames.push(CallFrame {
                    func_id: *func_id,
                    ip: 0,
                    locals,
                });
                None
            }
            ClosureValue::Method { receiver, func_id } => {
                let mut call_args = vec![receiver.clone()];
                call_args.extend(args);
                let method = ClosureValue::Function {
                    func_id: *func_id,
                    captures: Vec::new(),
                };
                self.invoke_closure_on_stack(&method, call_args, line)
            }
            _ => match self.call_closure_sync(closure, args, line) {
                Ok(val) => {
                    self.stack.push(val);
                    None
                }
                Err(outcome) => Some(outcome),
            },
        }
    }

    /// 例外の巻き戻しが、catch のある階層（深さ `base` より上のフレーム）まで届いたら true
    fn finish_unwinding(&mut self, base: usize) -> bool {
        let reached = self.unwinding && self.frames.len() > base;
        if reached {
            self.unwinding = false;
        }
        reached
    }

    pub(crate) fn call_closure_sync(
        &mut self,
        closure: &ClosureValue,
        args: Vec<Value>,
        line: u32,
    ) -> Result<Value, VmOutcome> {
        if self.sync_bases.len() >= MAX_CLOSURE_DEPTH {
            let message = format!(
                "ラムダ式などの中からの呼び出しの深さが上限（{MAX_CLOSURE_DEPTH}）を超えました。無限再帰になっていませんか？"
            );
            return Err(self.raise_and_stop("StackOverflowError", None, message, line));
        }
        self.sync_bases.push(self.frames.len());
        let res = self.call_closure_inner(closure, args, line);
        self.sync_bases.pop();
        res
    }

    fn call_closure_inner(
        &mut self,
        closure: &ClosureValue,
        args: Vec<Value>,
        line: u32,
    ) -> Result<Value, VmOutcome> {
        match closure {
            ClosureValue::Negate(inner) => {
                let res = self.call_closure_sync(inner, args, line)?;
                Ok(Value::Bool(!res.as_bool().unwrap_or(false)))
            }
            ClosureValue::And(a, b) => {
                let r1 = self.call_closure_sync(a, args.clone(), line)?;
                if !r1.as_bool().unwrap_or(false) {
                    return Ok(Value::Bool(false));
                }
                let r2 = self.call_closure_sync(b, args, line)?;
                Ok(Value::Bool(r2.as_bool().unwrap_or(false)))
            }
            ClosureValue::Or(a, b) => {
                let r1 = self.call_closure_sync(a, args.clone(), line)?;
                if r1.as_bool().unwrap_or(false) {
                    return Ok(Value::Bool(true));
                }
                let r2 = self.call_closure_sync(b, args, line)?;
                Ok(Value::Bool(r2.as_bool().unwrap_or(false)))
            }
            ClosureValue::AndThen(first, second) => {
                let mid = self.call_closure_sync(first, args, line)?;
                self.call_closure_sync(second, vec![mid], line)
            }
            ClosureValue::Compose(outer, inner) => {
                let mid = self.call_closure_sync(inner, args, line)?;
                self.call_closure_sync(outer, vec![mid], line)
            }
            ClosureValue::Comparing(key_fn) => {
                let a = args.first().cloned().unwrap_or(Value::Null);
                let b = args.get(1).cloned().unwrap_or(Value::Null);
                let ka = self.call_closure_sync(key_fn, vec![a], line)?;
                let kb = self.call_closure_sync(key_fn, vec![b], line)?;
                self.natural_compare_result(&ka, &kb, line).map(Value::Int)
            }
            ClosureValue::ComparingWith(key_fn, key_comp) => {
                let a = args.first().cloned().unwrap_or(Value::Null);
                let b = args.get(1).cloned().unwrap_or(Value::Null);
                let ka = self.call_closure_sync(key_fn, vec![a], line)?;
                let kb = self.call_closure_sync(key_fn, vec![b], line)?;
                self.call_closure_sync(key_comp, vec![ka, kb], line)
            }
            ClosureValue::Reversed(inner) => {
                let res = self.call_closure_sync(inner, args, line)?;
                Ok(Value::Int(-res.as_int().unwrap_or(0)))
            }
            ClosureValue::NullsOrder { order, nulls_first } => {
                let null_rank = if *nulls_first { -1 } else { 1 };
                match (args.first(), args.get(1)) {
                    (Some(Value::Null), Some(Value::Null)) => Ok(Value::Int(0)),
                    (Some(Value::Null), _) => Ok(Value::Int(null_rank)),
                    (_, Some(Value::Null)) => Ok(Value::Int(-null_rank)),
                    _ => self.call_closure_sync(order, args, line),
                }
            }
            ClosureValue::PickBy { order, max } => {
                let compared = self.call_closure_sync(order, args.clone(), line)?.as_int().unwrap_or(0);
                let first = if *max { compared >= 0 } else { compared <= 0 };
                Ok(args.into_iter().nth(usize::from(!first)).unwrap_or(Value::Null))
            }
            ClosureValue::ReverseNatural => {
                let a = args.first().cloned().unwrap_or(Value::Null);
                let b = args.get(1).cloned().unwrap_or(Value::Null);
                self.natural_compare_result(&b, &a, line).map(Value::Int)
            }
            ClosureValue::Natural => {
                let a = args.first().cloned().unwrap_or(Value::Null);
                let b = args.get(1).cloned().unwrap_or(Value::Null);
                self.natural_compare_result(&a, &b, line).map(Value::Int)
            }
            ClosureValue::CaseInsensitiveOrder => {
                let a = args.first().map(|v| v.to_java_string()).unwrap_or_default();
                let b = args.get(1).map(|v| v.to_java_string()).unwrap_or_default();
                Ok(Value::Int(compare_strings_ignore_case(&a, &b)))
            }
            ClosureValue::ThenComparing(first, second) => {
                let r1 = self.call_closure_sync(first, args.clone(), line)?;
                let n1 = r1.as_int().unwrap_or(0);
                if n1 != 0 {
                    Ok(Value::Int(n1))
                } else {
                    self.call_closure_sync(second, args, line)
                }
            }
            ClosureValue::Sequence(first, second) => {
                self.call_closure_sync(first, args.clone(), line)?;
                self.call_closure_sync(second, args, line)
            }
            ClosureValue::Function { .. } | ClosureValue::Method { .. } => {
                if let Some(restart) = &mut self.restart {
                    if let Some(result) = restart.recorded.get(restart.position) {
                        restart.position += 1;
                        return Ok(result.clone());
                    }
                    if restart.suspended.is_some() || restart.recorded.len() < MAX_RECORDED_CALLS {
                        restart.suspended.get_or_insert_with(|| (closure.clone(), args));
                        // 中断したことを、例外と同じ道筋で `exec_restartable` まで伝える
                        return Err(VmOutcome::RuntimeError(Diagnostic::runtime("関数の戻り値を待っています", line)));
                    }
                }
                let restart = self.restart.take();
                let result = self.run_closure(closure, args, line);
                self.restart = restart;
                result
            }
        }
    }

    /// 関数を、終わるまで実行する
    fn run_closure(&mut self, closure: &ClosureValue, args: Vec<Value>, line: u32) -> Result<Value, VmOutcome> {
        let base_depth = self.frames.len();
        let base_stack = self.stack.len();
        if let Some(err) = self.invoke_closure_on_stack(closure, args, line) {
            return Err(err);
        }
        while self.frames.len() > base_depth {
            if self.pending_calls.last().is_some_and(|call| call.frame_depth == self.frames.len()) {
                if let Some(outcome) = self.resume_pending_call() {
                    if self.finish_unwinding(base_depth) {
                        continue;
                    }
                    return Err(outcome);
                }
                continue;
            }
            if self.steps >= self.config.max_steps {
                let cur_line = self.current_line();
                self.finished = true;
                return Err(VmOutcome::RuntimeError(
                    Diagnostic::runtime(
                        format!(
                            "実行ステップ数が上限（{}）を超えました。無限ループになっていませんか？",
                            self.config.max_steps
                        ),
                        cur_line,
                    )
                    .with_exception("StepLimitExceeded"),
                ));
            }
            let frame_idx = self.frames.len() - 1;
            let func_id = self.frames[frame_idx].func_id as usize;
            let ip = self.frames[frame_idx].ip;
            let chunk = &self.program.functions[func_id];
            if ip >= chunk.code.len() {
                self.frames.pop();
                continue;
            }
            let op = chunk.code[ip];
            let op_line = chunk.lines[ip];
            self.frames[frame_idx].ip += 1;
            self.steps += 1;
            if let Some(outcome) = self.exec_nested_op(op, op_line, frame_idx) {
                if self.finish_unwinding(base_depth) {
                    continue;
                }
                return Err(outcome);
            }
        }
        if self.stack.len() > base_stack {
            Ok(self.stack.pop().unwrap_or(Value::Null))
        } else {
            Ok(Value::Null)
        }
    }

    fn invoke_function(&mut self, target_id: u16, argc: u8, line: u32) -> Option<VmOutcome> {
        if self.frames.len() >= self.config.max_call_depth {
            return self.raise_call_depth_exceeded(line);
        }
        let local_count = self.program.functions[target_id as usize].local_count as usize;
        let mut locals = self.alloc_locals(local_count);
        let argc = argc as usize;
        for i in (0..argc).rev() {
            locals[i] = self.stack.pop().unwrap_or(Value::Null);
        }
        self.frames.push(CallFrame {
            func_id: target_id,
            ip: 0,
            locals,
        });
        None
    }

    pub(crate) fn find_vtable_method(&self, class_id: u16, name: &str) -> Option<u16> {
        self.program
            .classes
            .get(class_id as usize)?
            .vtable
            .iter()
            .find(|(m, _)| m == name)
            .map(|(_, id)| *id)
    }

    /// 書式の引数のうち、オブジェクトやコレクションを `toString()` の結果に置き換える
    pub(crate) fn printf_args(&mut self, fmt: &str, args: &[Value], line: u32) -> Result<FormatArgs, VmOutcome> {
        let mut out = FormatArgs { values: Vec::with_capacity(args.len()), hashes: vec![None; args.len()] };
        for i in hashed_args(fmt) {
            if let Some(arg) = args.get(i) {
                out.hashes[i] = Some(self.value_hash(arg, line)?);
            }
        }
        for arg in args {
            out.values.push(match arg {
                Value::Object { .. }
                | Value::List(_)
                | Value::Set(_)
                | Value::Map(_)
                | Value::Optional(_)
                | Value::Closure(_) => {
                    Value::str(self.format_element_with_tostring(arg, line)?)
                }
                other => other.clone(),
            });
        }
        Ok(out)
    }

    /// 自作の `toString()` や例外の表示。どちらでもなければ `None`
    pub(crate) fn user_string(&mut self, value: &Value, line: u32) -> Result<Option<String>, VmOutcome> {
        let Value::Object { class_id, .. } = value else { return Ok(None) };
        if let Some(func_id) = self.find_vtable_method(*class_id, "toString()") {
            let result = self.call_method_sync(func_id, vec![value.clone()], line)?;
            return Ok(Some(self.format_value(&result)));
        }
        if self.is_user_exception(*class_id) {
            return self.throwable_to_string(value, line).map(Some);
        }
        self.default_string(value, line)
    }

    /// `hashCode()` を上書きしたクラスの、`Object.toString()` の結果。上書きしていなければ `None`
    pub(crate) fn default_string(&mut self, value: &Value, line: u32) -> Result<Option<String>, VmOutcome> {
        let Value::Object { class_id, .. } = value else { return Ok(None) };
        let class = self.program.classes.get(usize::from(*class_id)).filter(|c| !c.is_record);
        let Some(name) = class.map(|c| c.jvm_name.clone()) else { return Ok(None) };
        let Some(func_id) = self.find_vtable_method(*class_id, "hashCode()") else { return Ok(None) };
        let hash = self.call_method_sync(func_id, vec![value.clone()], line)?;
        Ok(Some(format!("{name}@{:x}", hash.as_int().unwrap_or(0))))
    }

    pub(crate) fn call_method_sync(&mut self, func_id: u16, args: Vec<Value>, line: u32) -> Result<Value, VmOutcome> {
        self.call_closure_sync(&ClosureValue::Function { func_id, captures: Vec::new() }, args, line)
    }

    fn format_array_to_string(&mut self, val: &Value, deep: bool, line: u32) -> Result<String, VmOutcome> {
        match val {
            Value::Null => Ok("null".to_string()),
            Value::Array(rc) => {
                let elems = rc.borrow().clone();
                let mut out = String::from("[");
                for (i, el) in elems.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    if deep && matches!(el, Value::Array(_)) {
                        out.push_str(&self.format_array_to_string(el, true, line)?);
                    } else {
                        out.push_str(&self.format_element_with_tostring(el, line)?);
                    }
                }
                out.push(']');
                Ok(out)
            }
            other => self.format_element_with_tostring(other, line),
        }
    }

    /// 中の要素をたどらずに表示できる値の文字列
    pub(crate) fn format_leaf(&self, val: &Value) -> String {
        match val {
            Value::Exception { ex_type, message, .. } => {
                let fqn = self.format_exception_fqn(ex_type);
                match message {
                    Some(m) => format!("{}: {}", fqn, m),
                    None => fqn,
                }
            }
            Value::Object { class_id, fields } => {
                if matches!(&self.compact_this, Some(Value::Object { fields: this, .. }) if Rc::ptr_eq(this, fields)) {
                    return format!("Main@{:x}", crate::value::identity_hash(fields));
                }
                if *class_id == u16::MAX {
                    return format!("java.lang.Object@{:x}", crate::value::identity_hash(fields));
                }
                let Some(meta) = self.program.classes.get(*class_id as usize) else { return val.to_java_string() };
                if !self.is_user_exception(*class_id) {
                    return format!("{}@{:x}", meta.jvm_name, crate::value::identity_hash(fields));
                }
                match fields.borrow().first() {
                    None | Some(Value::Null) => meta.jvm_name.clone(),
                    Some(m) => format!("{}: {}", meta.jvm_name, m.to_java_string()),
                }
            }
            Value::Native(crate::value::NativeValue::Class(name)) => {
                let is_interface = is_library_interface(name)
                    || self.program.classes.iter().any(|c| c.is_interface && c.jvm_name == *name);
                if is_interface { format!("interface {name}") } else { val.to_java_string() }
            }
            other => other.to_java_string(),
        }
    }

    pub(crate) fn values_ref_equal(&self, a: &Value, b: &Value) -> bool {
        match (a, b) {
            (Value::Str(sa), Value::Str(sb)) => Rc::ptr_eq(sa, sb),
            _ => a.equals(b),
        }
    }

    pub(crate) fn slices_equal(&mut self, a: &[Value], b: &[Value], line: u32) -> Result<bool, VmOutcome> {
        if a.len() != b.len() {
            return Ok(false);
        }
        for (x, y) in a.iter().zip(b) {
            if !self.values_equal_vm(x, y, line)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// `target` と等しい、最初の要素の位置
    pub(crate) fn position_of(&mut self, items: &[Value], target: &Value, line: u32) -> Result<Option<usize>, VmOutcome> {
        for (i, item) in items.iter().enumerate() {
            if self.values_equal_vm(target, item, line)? {
                return Ok(Some(i));
            }
        }
        Ok(None)
    }

    pub(crate) fn contains_all(&mut self, items: &[Value], targets: &[Value], line: u32) -> Result<bool, VmOutcome> {
        for target in targets {
            if self.position_of(items, target, line)?.is_none() {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// `others` に含まれるかどうかが `keep` と同じ要素だけを残す
    pub(crate) fn filter_contained(
        &mut self,
        items: Vec<Value>,
        others: &[Value],
        keep: bool,
        line: u32,
    ) -> Result<Vec<Value>, VmOutcome> {
        let mut out = Vec::with_capacity(items.len());
        for item in items {
            if self.position_of(others, &item, line)?.is_some() == keep {
                out.push(item);
            }
        }
        Ok(out)
    }

    pub(crate) fn value_spread_hash_vm(&mut self, v: &Value, line: u32) -> Result<u32, VmOutcome> {
        let h = self.value_hash(v, line)? as u32;
        Ok(h ^ (h >> 16))
    }

    fn pop_bool(&mut self) -> bool {
        self.stack
            .pop()
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
    }
}

const NULL_UNBOX: &str = "Cannot unbox null";
/// 命令が使おうとした値が `null` だった。メッセージは `NullNote` から作る
pub(crate) const NULL_USE: &str = "Cannot use null";

/// `Class.getName()` の値から `getSimpleName()` の値を作る
fn is_library_interface(name: &str) -> bool {
    match name.rsplit_once('.') {
        Some(("java.util.function", _)) => true,
        Some(("java.lang", simple)) => matches!(simple, "Runnable" | "Comparable" | "Iterable" | "CharSequence"),
        Some(("java.util", simple)) => {
            matches!(simple, "List" | "Set" | "Map" | "Collection" | "Queue" | "Deque" | "Iterator" | "Comparator")
        }
        _ => false,
    }
}

fn simple_class_name(name: &str) -> String {
    let elem = name.trim_start_matches('[');
    let dims = name.len() - elem.len();
    let base = match elem {
        _ if dims == 0 => elem,
        "I" => "int",
        "J" => "long",
        "F" => "float",
        "D" => "double",
        "C" => "char",
        "Z" => "boolean",
        "B" => "byte",
        "S" => "short",
        other => other.trim_start_matches('L').trim_end_matches(';'),
    };
    // ローカルクラスは `Main$1Local`、匿名クラスは `Main$1`（名前なし）
    let simple = base.rsplit(['$', '.']).next().unwrap_or(base).trim_start_matches(|c: char| c.is_ascii_digit());
    format!("{simple}{}", "[]".repeat(dims))
}

fn java_boxed_type_name(val: &Value) -> String {
    let name = match val {
        Value::Int(_) => "java.lang.Integer",
        Value::Long(_) => "java.lang.Long",
        Value::Float(_) => "java.lang.Float",
        Value::Double(_) => "java.lang.Double",
        Value::Char(_) => "java.lang.Character",
        Value::Bool(_) => "java.lang.Boolean",
        Value::Str(_) => "java.lang.String",
        Value::Native(native) => return qualified_name(native.builtin_class().display_name()),
        _ => "java.lang.Object",
    };
    name.to_string()
}

/// `%tY` などの、日付と時刻の書式。使えない組み合わせなら `None`
fn format_time_field(val: &Value, field: char, locale: &str) -> Option<String> {
    use crate::value::NativeValue as N;
    let local = crate::stdlib_text_time::local_of(val);
    let val = local.as_ref().unwrap_or(val);
    // `System.currentTimeMillis()` の値。`LocalDateTime.now()` と同じ時差で表す
    let from_millis = match val {
        Value::Long(millis) => {
            let (year, month, day) = crate::value::civil_from_days(millis.div_euclid(86_400_000));
            let seconds = millis.div_euclid(1000).rem_euclid(86_400);
            Some(N::LocalDateTime {
                year,
                month,
                day,
                hour: (seconds / 3600) as u8,
                minute: (seconds / 60 % 60) as u8,
                second: (seconds % 60) as u8,
                nano: (millis.rem_euclid(1000) * 1_000_000) as u32,
            })
        }
        _ => None,
    };
    let native = match (val, &from_millis) {
        (Value::Native(native), _) => native,
        (_, Some(native)) => native,
        _ => return None,
    };
    let date = match native {
        N::LocalDate { year, month, day } | N::LocalDateTime { year, month, day, .. } => Some((*year, *month, *day)),
        _ => None,
    };
    let time = match native {
        N::LocalTime { hour, minute, second, nano } | N::LocalDateTime { hour, minute, second, nano, .. } => {
            Some((*hour, *minute, *second, *nano))
        }
        _ => None,
    };
    let days = || Some(crate::stdlib_time::days_from_civil(date?.0, date?.1, date?.2));
    let name = |value: &N, width: usize| {
        let name = crate::locale::display_name(value, width, locale);
        name.or_else(|| crate::locale::display_name(value, width, ""))
    };
    let am_pm = || {
        let names = crate::locale::am_pm(locale).unwrap_or(["AM", "PM"]);
        Some(names[usize::from(time?.0 >= 12)])
    };
    let hour12 = || Some((time?.0 + 11) % 12 + 1);
    Some(match field {
        'Y' => format!("{:04}", date?.0),
        'y' => format!("{:02}", date?.0 % 100),
        'C' => format!("{:02}", date?.0 / 100),
        'm' => format!("{:02}", date?.1),
        'd' => format!("{:02}", date?.2),
        'e' => date?.2.to_string(),
        'j' => {
            let (year, ..) = date?;
            format!("{:03}", days()? - crate::stdlib_time::days_from_civil(year, 1, 1) + 1)
        }
        'A' | 'a' => {
            let day = match native {
                N::DayOfWeek(day) => *day,
                _ => ((days()? + 3).rem_euclid(7) + 1) as u8,
            };
            name(&N::DayOfWeek(day), usize::from(field == 'a'))?
        }
        'B' | 'b' | 'h' => {
            let month = match native {
                N::Month(month) => *month,
                _ => date?.1,
            };
            name(&N::Month(month), usize::from(field != 'B'))?
        }
        'F' => date.map(|(y, m, d)| format!("{y:04}-{m:02}-{d:02}"))?,
        'D' => date.map(|(y, m, d)| format!("{m:02}/{d:02}/{:02}", y % 100))?,
        'H' => format!("{:02}", time?.0),
        'k' => time?.0.to_string(),
        'I' => format!("{:02}", hour12()?),
        'l' => hour12()?.to_string(),
        'M' => format!("{:02}", time?.1),
        'S' => format!("{:02}", time?.2),
        'L' => format!("{:03}", time?.3 / 1_000_000),
        'N' => format!("{:09}", time?.3),
        'p' => am_pm()?.to_lowercase(),
        'R' => time.map(|(h, m, ..)| format!("{h:02}:{m:02}"))?,
        'T' => time.map(|(h, m, s, _)| format!("{h:02}:{m:02}:{s:02}"))?,
        'r' => format!("{:02}:{:02}:{:02} {}", hour12()?, time?.1, time?.2, am_pm()?.to_uppercase()),
        'Q' => val.as_long().filter(|_| from_millis.is_some())?.to_string(),
        's' => val.as_long().filter(|_| from_millis.is_some())?.div_euclid(1000).to_string(),
        _ => return None,
    })
}

/// 書式の先頭に付ける、`byte` と `short` の引数の印。`--B` なら、3つ目の引数が `byte`
pub(crate) const FORMAT_WIDTHS: char = '\u{2}';

/// `%x` で表示する `BigInteger` の符号
fn radix_sign(negative: bool, plus: bool, space: bool, parenthesize: bool) -> &'static str {
    match (negative, plus, space) {
        (true, ..) if parenthesize => "(",
        (true, ..) => "-",
        (_, true, _) => "+",
        (_, _, true) => " ",
        _ => "",
    }
}

/// `printf` に渡す引数
pub(crate) struct FormatArgs {
    values: Vec<Value>,
    /// `%h` で使う引数の `hashCode()`
    hashes: Vec<Option<i32>>,
}

/// `%h` で使う引数の番号
fn hashed_args(fmt: &str) -> Vec<usize> {
    let mut found = Vec::new();
    if !fmt.contains(['h', 'H']) {
        return found;
    }
    let (mut next, mut last) = (0, 0);
    let mut rest = fmt;
    while let Some(at) = rest.find('%') {
        rest = &rest[at + 1..];
        let Some(end) = rest.find(|c: char| c.is_ascii_alphabetic() || c == '%') else { break };
        let (options, spec) = (&rest[..end], rest.as_bytes()[end]);
        rest = &rest[end + 1..];
        if matches!(spec, b'%' | b'n') {
            continue;
        }
        if matches!(spec, b't' | b'T') {
            rest = rest.get(1..).unwrap_or_default();
        }
        if let Some((index, _)) = options.split_once('$') {
            last = index.parse::<usize>().unwrap_or(0).wrapping_sub(1);
        } else if !options.starts_with('<') {
            last = next;
            next += 1;
        }
        if matches!(spec, b'h' | b'H') {
            found.push(last);
        }
    }
    found
}

/// `Double.toHexString` の表示（`0x1.8p1`）
pub(crate) fn double_to_hex(d: f64) -> String {
    let sign = if d.is_sign_negative() && !d.is_nan() { "-" } else { "" };
    if !d.is_finite() {
        return if d.is_nan() { "NaN".to_string() } else { format!("{sign}Infinity") };
    }
    let bits = d.to_bits();
    let (exponent, fraction) = ((bits >> 52 & 0x7ff) as i32, bits & ((1 << 52) - 1));
    let digits = format!("{fraction:013x}");
    let digits = digits.trim_end_matches('0');
    let digits = if digits.is_empty() { "0" } else { digits };
    match (exponent, fraction) {
        (0, 0) => format!("{sign}0x0.0p0"),
        (0, _) => format!("{sign}0x0.{digits}p-1022"),
        _ => format!("{sign}0x1.{digits}p{}", exponent - 1023),
    }
}

pub(crate) fn format_java_printf<F>(
    fmt: &str,
    args: &FormatArgs,
    default_locale: &str,
    format_val: F,
) -> Result<String, (String, &'static str, String)>
where
    F: Fn(&Value) -> String,
{
    // 先頭に、`byte` か `short` の引数の印があることがある
    let (widths, fmt) = match fmt.strip_prefix(FORMAT_WIDTHS).and_then(|rest| rest.split_once(FORMAT_WIDTHS)) {
        Some((widths, rest)) => (widths.as_bytes(), rest),
        None => (&[][..], fmt),
    };
    let with_locale = fmt.strip_prefix(crate::stdlib_time::FORMAT_LOCALE);
    let (locale, fmt) =
        with_locale.and_then(|rest| rest.split_once(crate::stdlib_time::FORMAT_LOCALE)).unwrap_or((default_locale, fmt));
    let mut out = String::new();
    if let Err((class, message)) = crate::format_check::check_format(fmt) {
        return Err((out, class, message));
    }
    let chars: Vec<char> = fmt.chars().collect();
    let mut i = 0;
    let mut arg_idx = 0;
    let mut last_idx = None;

    while i < chars.len() {
        if chars[i] != '%' {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        let spec_start = i;
        i += 1;
        if i >= chars.len() {
            return Err((
                out,
                "UnknownFormatConversionException",
                "Conversion = '%'".to_string(),
            ));
        }
        if chars[i] == '%' {
            out.push('%');
            i += 1;
            continue;
        }
        if chars[i] == 'n' {
            out.push('\n');
            i += 1;
            continue;
        }

        // 引数の番号（`%2$s` の `2$`）
        let digits = chars[i..].iter().take_while(|c| c.is_ascii_digit()).count();
        let mut explicit_index: Option<usize> = None;
        if digits > 0 && chars.get(i + digits) == Some(&'$') {
            let s: String = chars[i..i + digits].iter().collect();
            explicit_index = s.parse().ok();
            i += digits + 1;
        } else if chars[i] == '<' {
            // 直前と同じ引数
            explicit_index = Some(last_idx.map_or(0, |n: usize| n + 1));
            i += 1;
        }

        // Parse optional flags: '-', '0', '+', ' ', ','
        let mut left_align = false;
        let mut zero_pad = false;
        let mut plus_sign = false;
        let mut space_sign = false;
        let mut comma_group = false;
        let mut parenthesize = false;
        let mut alternate = false;
        while i < chars.len() && matches!(chars[i], '-' | '0' | '+' | ' ' | ',' | '(' | '#') {
            match chars[i] {
                '-' => left_align = true,
                '0' => zero_pad = true,
                '+' => plus_sign = true,
                ' ' => space_sign = true,
                ',' => comma_group = true,
                '(' => parenthesize = true,
                '#' => alternate = true,
                _ => {}
            }
            i += 1;
        }

        // Parse optional width
        let mut width: Option<usize> = None;
        let w_start = i;
        while i < chars.len() && chars[i].is_ascii_digit() {
            i += 1;
        }
        if i > w_start {
            let s: String = chars[w_start..i].iter().collect();
            width = s.parse().ok();
        }

        // Parse optional precision
        let mut precision: Option<usize> = None;
        if i < chars.len() && chars[i] == '.' {
            i += 1;
            let p_start = i;
            while i < chars.len() && chars[i].is_ascii_digit() {
                i += 1;
            }
            if i > p_start {
                let s: String = chars[p_start..i].iter().collect();
                precision = s.parse().ok();
            }
        }

        if i >= chars.len() {
            return Err((
                out,
                "UnknownFormatConversionException",
                "Conversion = '%'".to_string(),
            ));
        }
        let spec = chars[i];
        i += 1;
        if spec == '%' {
            // `%5%` は、幅をそろえた `%`
            let pad = " ".repeat(width.unwrap_or(1).saturating_sub(1));
            out.push_str(&if left_align { format!("%{pad}") } else { format!("{pad}%") });
            continue;
        }
        // `%tY` の `Y`
        let time_field = if matches!(spec, 't' | 'T') { chars.get(i).copied().filter(char::is_ascii_alphabetic) } else { None };
        if let Some(field) = time_field {
            if !"YyCmdejAaBbhFDHkIlMSLNpRTrQs".contains(field) {
                return Err((out, "UnknownFormatConversionException", format!("Conversion = '{spec}{field}'")));
            }
            i += 1;
        }
        let full_spec: String = chars[spec_start..i].iter().collect();

        if time_field.is_none() && !matches!(
            spec,
            'd' | 'o' | 'x' | 'X' | 'f' | 'e' | 'E' | 'g' | 'G' | 's' | 'S' | 'c' | 'C' | 'b' | 'B' | 'h' | 'H' | 'a' | 'A'
        ) {
            return Err((
                out,
                "UnknownFormatConversionException",
                format!("Conversion = '{}'", spec),
            ));
        }

        let val_idx = match explicit_index {
            Some(n) => n.wrapping_sub(1),
            None => {
                arg_idx += 1;
                arg_idx - 1
            }
        };
        last_idx = Some(val_idx);
        let Some(val) = args.values.get(val_idx) else {
            return Err((
                out,
                "MissingFormatArgumentException",
                format!("Format specifier '{}'", full_spec),
            ));
        };
        // `byte` なら 8、`short` なら 16
        let width_mark = widths.get(val_idx).copied().unwrap_or(b'-');
        let type_name = |v: &Value| match (width_mark, v) {
            (b'B', Value::Int(_)) => "java.lang.Byte".to_string(),
            (b'S', Value::Int(_)) => "java.lang.Short".to_string(),
            _ => java_boxed_type_name(v),
        };
        let unsigned = |n: i32| match width_mark {
            b'B' => u32::from(n as u8),
            b'S' => u32::from(n as u16),
            _ => n as u32,
        };
        // `0x` や符号の長さ。`0` で埋めるときは、その後ろに入れる
        let mut prefix_len = 0;

        // `%x` と `%o` は、符号の付け方を選べない
        let signed_flags: String =
            [(plus_sign, '+'), (space_sign, ' '), (parenthesize, '(')].iter().filter(|(on, _)| *on).map(|f| f.1).collect();
        let raw = match spec {
            't' | 'T' => match time_field.and_then(|field| format_time_field(val, field, locale)) {
                Some(text) if spec == 'T' => text.to_uppercase(),
                Some(text) => text,
                None if matches!(val, Value::Null) => "null".to_string(),
                None => {
                    let field = time_field.unwrap_or('t');
                    return Err((out, "IllegalFormatConversionException", format!("{field} != {}", type_name(val))));
                }
            },
            'd' => match val {
                Value::Null => "null".to_string(),
                Value::Int(n) => {
                    let mut s = n.to_string();
                    if !s.starts_with('-') {
                        if plus_sign {
                            s.insert(0, '+');
                        } else if space_sign {
                            s.insert(0, ' ');
                        }
                    }
                    if comma_group { insert_thousands_commas(&s) } else { s }
                }
                Value::Long(n) => {
                    let mut s = n.to_string();
                    if !s.starts_with('-') {
                        if plus_sign {
                            s.insert(0, '+');
                        } else if space_sign {
                            s.insert(0, ' ');
                        }
                    }
                    if comma_group { insert_thousands_commas(&s) } else { s }
                }
                Value::Native(n @ crate::value::NativeValue::BigInteger { .. }) => {
                    let mut s = n.to_java_string();
                    if !s.starts_with('-') {
                        if plus_sign {
                            s.insert(0, '+');
                        } else if space_sign {
                            s.insert(0, ' ');
                        }
                    }
                    if comma_group { insert_thousands_commas(&s) } else { s }
                }
                other => {
                    return Err((
                        out,
                        "IllegalFormatConversionException",
                        format!("d != {}", type_name(other)),
                    ));
                }
            },
            'f' => match val {
                Value::Null => "null".to_string(),
                Value::Double(d) => {
                    let d = *d;
                    let p = precision.unwrap_or(6);
                    let mut s = format_float_fixed_half_up(d, p);
                    if !s.starts_with('-') && !d.is_nan() {
                        if plus_sign {
                            s.insert(0, '+');
                        } else if space_sign {
                            s.insert(0, ' ');
                        }
                    }
                    if comma_group && d.is_finite() { insert_thousands_commas(&s) } else { s }
                }
                Value::Float(f) => {
                    let d = *f as f64;
                    let p = precision.unwrap_or(6);
                    let mut s = format_float_fixed_half_up(d, p);
                    if !s.starts_with('-') && !d.is_nan() {
                        if plus_sign {
                            s.insert(0, '+');
                        } else if space_sign {
                            s.insert(0, ' ');
                        }
                    }
                    if comma_group && d.is_finite() { insert_thousands_commas(&s) } else { s }
                }
                Value::Native(crate::value::NativeValue::BigDecimal { digits, scale, negative }) => {
                    let p = precision.unwrap_or(6);
                    let mut s = crate::stdlib_math::format_big_decimal_fixed(digits, *scale, *negative, p);
                    if !s.starts_with('-') {
                        if plus_sign {
                            s.insert(0, '+');
                        } else if space_sign {
                            s.insert(0, ' ');
                        }
                    }
                    if comma_group { insert_thousands_commas(&s) } else { s }
                }
                other => {
                    return Err((
                        out,
                        "IllegalFormatConversionException",
                        format!("f != {}", type_name(other)),
                    ));
                }
            },
            'e' | 'E' | 'g' | 'G' => match val {
                Value::Null => "null".to_string(),
                Value::Double(d) => {
                    let d = *d;
                    let p = precision.unwrap_or(6);
                    let mut s = if matches!(spec, 'g' | 'G') {
                        format_float_general(d, p)
                    } else {
                        format_float_sci_half_up(d, p, spec == 'E')
                    };
                    if matches!(spec, 'G' | 'E') {
                        s = s.to_uppercase();
                    }
                    if !s.starts_with('-') && !d.is_nan() {
                        if plus_sign {
                            s.insert(0, '+');
                        } else if space_sign {
                            s.insert(0, ' ');
                        }
                    }
                    if comma_group && d.is_finite() && !s.contains(['e', 'E']) { insert_thousands_commas(&s) } else { s }
                }
                Value::Float(f) => {
                    let d = *f as f64;
                    let p = precision.unwrap_or(6);
                    let mut s = if matches!(spec, 'g' | 'G') {
                        format_float_general(d, p)
                    } else {
                        format_float_sci_half_up(d, p, spec == 'E')
                    };
                    if matches!(spec, 'G' | 'E') {
                        s = s.to_uppercase();
                    }
                    if !s.starts_with('-') && !d.is_nan() {
                        if plus_sign {
                            s.insert(0, '+');
                        } else if space_sign {
                            s.insert(0, ' ');
                        }
                    }
                    if comma_group && d.is_finite() && !s.contains(['e', 'E']) { insert_thousands_commas(&s) } else { s }
                }
                other => {
                    return Err((
                        out,
                        "IllegalFormatConversionException",
                        format!("{} != {}", spec, type_name(other)),
                    ));
                }
            },
            'o' => match val {
                Value::Null => "null".to_string(),
                Value::Int(_) | Value::Long(_) if !signed_flags.is_empty() => {
                    let (class, message) = crate::format_check::mismatch(spec.to_ascii_lowercase(), &signed_flags);
                    return Err((out, class, message));
                }
                Value::Int(n) => format!("{}{:o}", if alternate { "0" } else { "" }, unsigned(*n)),
                Value::Native(crate::value::NativeValue::BigInteger { digits, negative }) => {
                    let sign = radix_sign(*negative, plus_sign, space_sign, parenthesize);
                    prefix_len = sign.len();
                    let digits = crate::stdlib_bigint::to_radix(digits, 8);
                    let close = if sign == "(" { ")" } else { "" };
                    format!("{sign}{}{digits}{close}", if alternate { "0" } else { "" })
                }
                Value::Long(n) => format!("{}{n:o}", if alternate { "0" } else { "" }),
                other => {
                    return Err((
                        out,
                        "IllegalFormatConversionException",
                        format!("o != {}", type_name(other)),
                    ));
                }
            },
            'x' | 'X' => match val {
                Value::Null => "null".to_string(),
                Value::Int(_) | Value::Long(_) if !signed_flags.is_empty() => {
                    let (class, message) = crate::format_check::mismatch(spec.to_ascii_lowercase(), &signed_flags);
                    return Err((out, class, message));
                }
                Value::Int(_) | Value::Long(_) => {
                    let digits = match val {
                        Value::Int(n) => format!("{:x}", unsigned(*n)),
                        other => format!("{:x}", other.as_long().unwrap_or(0)),
                    };
                    prefix_len = if alternate { 2 } else { 0 };
                    let hex = format!("{}{digits}", if alternate { "0x" } else { "" });
                    if spec == 'X' { hex.to_uppercase() } else { hex }
                }
                Value::Native(crate::value::NativeValue::BigInteger { digits, negative }) => {
                    let sign = radix_sign(*negative, plus_sign, space_sign, parenthesize);
                    let digits = crate::stdlib_bigint::to_radix(digits, 16);
                    let mark = if alternate { "0x" } else { "" };
                    prefix_len = sign.len() + mark.len();
                    let hex = format!("{sign}{mark}{digits}{}", if sign == "(" { ")" } else { "" });
                    if spec == 'X' { hex.to_uppercase() } else { hex }
                }
                other => {
                    return Err((
                        out,
                        "IllegalFormatConversionException",
                        format!("{} != {}", spec, type_name(other)),
                    ));
                }
            },
            's' | 'S' => {
                if alternate {
                    let (class, message) = crate::format_check::mismatch('s', "#");
                    return Err((out, class, message));
                }
                let mut s = format_val(val);
                if let Some(p) = precision {
                    s = utf16_substring(&s, 0, p.min(utf16_len(&s))).unwrap_or(s);
                }
                if spec == 'S' { s.to_uppercase() } else { s }
            }
            'a' | 'A' => match val {
                Value::Null => "null".to_string(),
                Value::Double(_) | Value::Float(_) if precision.is_some() => {
                    let message = "Demitasse は、%a の精度の指定に対応していません".to_string();
                    return Err((out, "UnsupportedOperationException", message));
                }
                Value::Double(_) | Value::Float(_) => {
                    let d = val.as_double().unwrap_or(0.0);
                    let mut s = double_to_hex(d);
                    if d.is_sign_positive() && !d.is_nan() && (plus_sign || space_sign) {
                        s.insert(0, if plus_sign { '+' } else { ' ' });
                    }
                    prefix_len = s.find("0x").map_or(0, |i| i + 2);
                    if spec == 'A' { s.to_uppercase() } else { s }
                }
                other => return Err((out, "IllegalFormatConversionException", format!("{spec} != {}", type_name(other)))),
            },
            'c' | 'C' => match val {
                Value::Null => "null".to_string(),
                Value::Char(u) => {
                    let s = char::from_u32(*u as u32).unwrap_or('\u{FFFD}').to_string();
                    if spec == 'C' { s.to_uppercase() } else { s }
                }
                Value::Int(n) => {
                    let s = char::from_u32(*n as u32).unwrap_or('\u{FFFD}').to_string();
                    if spec == 'C' { s.to_uppercase() } else { s }
                }
                other => {
                    return Err((
                        out,
                        "IllegalFormatConversionException",
                        format!("{} != {}", spec, type_name(other)),
                    ));
                }
            },
            'b' | 'B' => {
                let s = match val {
                    Value::Bool(b) => if *b { "true" } else { "false" },
                    Value::Null => "false",
                    _ => "true",
                };
                let s = &s[..precision.unwrap_or(5).min(s.len())];
                if spec == 'B' { s.to_uppercase() } else { s.to_string() }
            }
            'h' | 'H' => {
                let hash = args.hashes.get(val_idx).copied().flatten();
                let h = hash.unwrap_or_else(|| crate::hash_table::java_hash_code(val)) as u32;
                if matches!(val, Value::Null) {
                    if spec == 'H' { "NULL".to_string() } else { "null".to_string() }
                } else if spec == 'H' { format!("{:X}", h) } else { format!("{:x}", h) }
            }
            _ => unreachable!(),
        };
        let raw = match (val, precision) {
            // `%.2f` に `null` を渡すと、文字列として2文字まで表示する
            (Value::Null, Some(p)) if matches!(spec, 'f' | 'e' | 'E' | 'g' | 'G') => raw.chars().take(p).collect(),
            // `%#.0f` は、小数点を必ず付ける
            (_, Some(0)) if alternate && matches!(spec, 'f' | 'e' | 'E') && raw.contains(|c: char| c.is_ascii_digit()) => {
                let at = raw.find(['e', 'E']).unwrap_or(raw.len());
                format!("{}.{}", &raw[..at], &raw[at..])
            }
            _ => raw,
        };
        let raw = match raw.strip_prefix('-') {
            Some(digits) if parenthesize && matches!(spec, 'd' | 'f' | 'e' | 'E' | 'g' | 'G') => format!("({digits})"),
            _ => raw,
        };
        let raw = if matches!(spec, 'd' | 'f' | 'e' | 'E' | 'g' | 'G') && !matches!(val, Value::Null) {
            match crate::locale::number_symbols(locale) {
                Some(symbols) => crate::locale::localize_number(&raw, symbols),
                // 環境から決まった地域なら、エラーにしない
                None if with_locale.is_none() => raw,
                None => {
                    let message = format!("Demitasse は、この地域（{locale}）の数の表記に対応していません");
                    return Err((out, "UnsupportedOperationException", message));
                }
            }
        } else {
            raw
        };

        if let Some(w) = width {
            let char_len = raw.chars().count();
            if char_len < w {
                // null や NaN は、`%05d` でも空白で埋める
                let is_radix = matches!(spec, 'x' | 'X' | 'o');
                let is_number = (is_radix || raw.chars().any(|c| c.is_ascii_digit())) && !matches!(val, Value::Null);
                let zero_pad = zero_pad && is_number;
                let pad_char = if zero_pad && !left_align { '0' } else { ' ' };
                let pad: String = std::iter::repeat(pad_char).take(w - char_len).collect();
                if left_align {
                    out.push_str(&raw);
                    out.push_str(&pad);
                } else if zero_pad && prefix_len > 0 {
                    let (prefix, digits) = raw.split_at(prefix_len);
                    out.push_str(prefix);
                    out.push_str(&pad);
                    out.push_str(digits);
                } else if zero_pad && matches!(raw.chars().next(), Some('-' | '+' | ' ' | '(')) {
                    let mut chars_it = raw.chars();
                    let sign = chars_it.next().unwrap();
                    out.push(sign);
                    out.push_str(&pad);
                    out.push_str(chars_it.as_str());
                } else {
                    out.push_str(&pad);
                    out.push_str(&raw);
                }
            } else {
                out.push_str(&raw);
            }
        } else {
            out.push_str(&raw);
        }
    }
    Ok(out)
}

fn insert_thousands_commas(s: &str) -> String {
    let (sign, rest) = if let Some(r) = s.strip_prefix('-') {
        ("-", r)
    } else if let Some(r) = s.strip_prefix('+') {
        ("+", r)
    } else if let Some(r) = s.strip_prefix(' ') {
        (" ", r)
    } else {
        ("", s)
    };
    let (int_part, frac_part) = match rest.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (rest, None),
    };
    let mut grouped = String::with_capacity(s.len() + int_part.len() / 3);
    grouped.push_str(sign);
    let len = int_part.len();
    for (idx, ch) in int_part.chars().enumerate() {
        if idx > 0 && (len - idx) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(ch);
    }
    if let Some(f) = frac_part {
        grouped.push('.');
        grouped.push_str(f);
    }
    grouped
}

/// Round a non-empty slice of decimal digits (`0..=9`) to `keep` significant digits using HALF_UP.
/// Returns `(rounded_digits, carry_out)` where `rounded_digits.len() == keep`.
fn round_digits_half_up(digits: &[u8], keep: usize) -> (Vec<u8>, bool) {
    let mut out = vec![0u8; keep];
    for i in 0..keep {
        if i < digits.len() {
            out[i] = digits[i];
        }
    }
    let round_up = digits.get(keep).copied().unwrap_or(0) >= 5;
    if !round_up {
        return (out, false);
    }
    let mut carry = true;
    for i in (0..keep).rev() {
        if carry {
            if out[i] == 9 {
                out[i] = 0;
            } else {
                out[i] += 1;
                carry = false;
                break;
            }
        }
    }
    (out, carry)
}

fn f64_to_decimal_sci(abs: f64) -> (Vec<u8>, i32) {
    let sci = format!("{:e}", abs);
    let (mantissa, exp_str) = sci.split_once('e').unwrap_or((&sci, "0"));
    let exp: i32 = exp_str.parse().unwrap_or(0);
    let digits: Vec<u8> = mantissa
        .bytes()
        .filter(|b| b.is_ascii_digit())
        .map(|b| b - b'0')
        .collect();
    (digits, exp)
}

fn format_float_fixed_half_up(d: f64, prec: usize) -> String {
    if d.is_nan() {
        return "NaN".to_string();
    }
    if d.is_infinite() {
        return if d.is_sign_positive() {
            "Infinity".to_string()
        } else {
            "-Infinity".to_string()
        };
    }
    let neg = d.is_sign_negative();
    let abs = d.abs();
    let mut out = String::new();
    if neg {
        out.push('-');
    }
    if abs == 0.0 {
        out.push('0');
        if prec > 0 {
            out.push('.');
            for _ in 0..prec {
                out.push('0');
            }
        }
        return out;
    }
    let (digits, exp) = f64_to_decimal_sci(abs);
    // Total decimal digits needed to represent up to 10^(-prec):
    // Position of first digit is 10^exp. We need digits from 10^exp down to 10^(-prec),
    // which is (exp + prec as i32 + 1) digits.
    let needed = exp as isize + prec as isize + 1;
    if needed <= 0 {
        // Check if rounding at 10^(-prec) bumps from 0.00..0 to 0.00..1
        let bump = needed == 0 && digits.first().copied().unwrap_or(0) >= 5;
        if prec == 0 {
            out.push(if bump { '1' } else { '0' });
        } else {
            out.push_str("0.");
            for _ in 0..(prec - 1) {
                out.push('0');
            }
            out.push(if bump { '1' } else { '0' });
        }
        return out;
    }
    let keep = needed as usize;
    let (mut rounded, carry) = round_digits_half_up(&digits, keep);
    let total_int = if carry {
        rounded.insert(0, 1);
        (exp + 2).max(1) as usize
    } else if exp >= 0 {
        (exp + 1) as usize
    } else {
        0
    };
    if total_int == 0 {
        out.push('0');
        if prec > 0 {
            out.push('.');
            let leading_zeros = (-exp - 1) as usize;
            for _ in 0..leading_zeros {
                out.push('0');
            }
            for &dg in &rounded {
                out.push((b'0' + dg) as char);
            }
        }
    } else {
        for &dg in &rounded[..total_int] {
            out.push((b'0' + dg) as char);
        }
        if prec > 0 {
            out.push('.');
            for &dg in &rounded[total_int..total_int + prec] {
                out.push((b'0' + dg) as char);
            }
        }
    }
    out
}

/// `%g`。丸めた値が 10^-4 以上 10^精度 未満なら小数、それ以外は指数で表す
fn format_float_general(d: f64, prec: usize) -> String {
    let prec = prec.max(1);
    if !d.is_finite() {
        return format_float_fixed_half_up(d, 0);
    }
    if d == 0.0 {
        return format_float_fixed_half_up(d, prec - 1);
    }
    let sci = format_float_sci_half_up(d, prec - 1, false);
    let exp: i32 = sci.rsplit('e').next().and_then(|e| e.parse().ok()).unwrap_or(0);
    if (-4..prec as i32).contains(&exp) {
        format_float_fixed_half_up(d, (prec as i32 - 1 - exp) as usize)
    } else {
        sci
    }
}

fn format_float_sci_half_up(d: f64, prec: usize, upper: bool) -> String {
    if d.is_nan() {
        return "NaN".to_string();
    }
    if d.is_infinite() {
        return if d.is_sign_positive() {
            "Infinity".to_string()
        } else {
            "-Infinity".to_string()
        };
    }
    let e_ch = if upper { 'E' } else { 'e' };
    let neg = d.is_sign_negative();
    let abs = d.abs();
    let mut out = String::new();
    if neg {
        out.push('-');
    }
    if abs == 0.0 {
        out.push('0');
        if prec > 0 {
            out.push('.');
            for _ in 0..prec {
                out.push('0');
            }
        }
        out.push(e_ch);
        out.push_str("+00");
        return out;
    }
    let (digits, mut exp) = f64_to_decimal_sci(abs);
    let keep = 1 + prec;
    let (mut rounded, carry) = round_digits_half_up(&digits, keep);
    if carry {
        rounded.insert(0, 1);
        rounded.truncate(keep);
        exp += 1;
    }
    out.push((b'0' + rounded[0]) as char);
    if prec > 0 {
        out.push('.');
        for &dg in &rounded[1..keep] {
            out.push((b'0' + dg) as char);
        }
    }
    out.push(e_ch);
    if exp >= 0 {
        out.push('+');
        out.push_str(&format!("{:02}", exp));
    } else {
        out.push('-');
        out.push_str(&format!("{:02}", -exp));
    }
    out
}

/// `Math.max(double, double)`。どちらかが NaN なら NaN、`-0.0` より `0.0` を大きいとみなす
pub(crate) fn java_max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a == b {
        if a.is_sign_negative() { b } else { a }
    } else {
        a.max(b)
    }
}

/// `Math.round`。`a + 0.5` を計算すると丸め誤差が出るので、整数部分との差で決める
pub(crate) fn java_round(a: f64) -> f64 {
    let floor = a.floor();
    if a - floor >= 0.5 { floor + 1.0 } else { floor }
}

/// `String.compareTo`。最初に違う文字のコードの差か、長さの差を返す
pub(crate) fn compare_strings(a: &str, b: &str) -> i32 {
    for (x, y) in a.encode_utf16().zip(b.encode_utf16()) {
        if x != y {
            return i32::from(x) - i32::from(y);
        }
    }
    utf16_len(a) as i32 - utf16_len(b) as i32
}

/// `String.compareToIgnoreCase`
pub(crate) fn compare_strings_ignore_case(a: &str, b: &str) -> i32 {
    compare_strings(&a.to_uppercase().to_lowercase(), &b.to_uppercase().to_lowercase())
}

fn default_value_for(elem: ElemType) -> Value {
    match elem {
        ElemType::Int => Value::Int(0),
        ElemType::Long => Value::Long(0),
        ElemType::Float => Value::Float(0.0),
        ElemType::Double => Value::Double(0.0),
        ElemType::Char => Value::Char(0),
        ElemType::Boolean => Value::Bool(false),
        _ => Value::Null,
    }
}

fn compare_native_values(a: &crate::value::NativeValue, b: &crate::value::NativeValue) -> std::cmp::Ordering {
    use crate::value::NativeValue as N;
    match (a, b) {
        (N::DayOfWeek(x), N::DayOfWeek(y)) | (N::Month(x), N::Month(y)) => x.cmp(y),
        (N::Year(x), N::Year(y)) => x.cmp(y),
        (N::YearMonth { year: y1, month: m1 }, N::YearMonth { year: y2, month: m2 }) => (y1, m1).cmp(&(y2, m2)),
        (N::Uuid(x), N::Uuid(y)) => x.cmp(y),
        _ => crate::stdlib_math::compare_big_numbers(a, b)
            .or_else(|| crate::stdlib_time::compare_temporals(a, b))
            .unwrap_or(std::cmp::Ordering::Equal),
    }
}

/// `Character.isWhitespace` と同じ（改行しない空白は含まない）
pub(crate) fn is_java_space(c: char) -> bool {
    matches!(c, '\u{1c}'..='\u{1f}') || (c.is_whitespace() && !matches!(c, '\u{85}' | '\u{a0}' | '\u{2007}' | '\u{202f}'))
}

/// `parseInt` などでは、全角の数字も使える
pub(crate) fn ascii_digits(s: &str) -> std::borrow::Cow<'_, str> {
    if s.is_ascii() {
        return s.into();
    }
    let half = |c: char| match c {
        '０'..='９' => char::from(b'0' + (c as u32 - '０' as u32) as u8),
        c => c,
    };
    s.chars().map(half).collect::<String>().into()
}

pub(crate) fn compare_sortable_values(a: &Value, b: &Value) -> std::cmp::Ordering {
    match (a, b) {
        (Value::Int(x), Value::Int(y)) => x.cmp(y),
        (Value::Long(x), Value::Long(y)) => x.cmp(y),
        (Value::Float(x), Value::Float(y)) => x.total_cmp(y),
        (Value::Double(x), Value::Double(y)) => x.total_cmp(y),
        (Value::Char(x), Value::Char(y)) => x.cmp(y),
        (Value::Str(x), Value::Str(y)) => x.cmp(y),
        (Value::Bool(x), Value::Bool(y)) => x.cmp(y),
        (Value::Native(x), Value::Native(y)) => compare_native_values(x, y),
        (
            Value::Object { class_id: c1, fields: f1 },
            Value::Object { class_id: c2, fields: f2 },
        ) if c1 == c2 => {
            let b1 = f1.borrow();
            let b2 = f2.borrow();
            if let (Some(Value::Str(_)), Some(Value::Int(o1)), Some(Value::Str(_)), Some(Value::Int(o2))) =
                (b1.first(), b1.get(1), b2.first(), b2.get(1))
            {
                o1.cmp(o2)
            } else {
                std::cmp::Ordering::Equal
            }
        }
        _ => std::cmp::Ordering::Equal,
    }
}

#[inline]
pub(crate) fn utf16_len(s: &str) -> usize {
    if s.is_ascii() {
        s.len()
    } else {
        s.encode_utf16().count()
    }
}

pub(crate) fn utf16_char_at(s: &str, idx: usize) -> Option<u16> {
    if s.is_ascii() {
        s.as_bytes().get(idx).map(|&b| b as u16)
    } else {
        s.encode_utf16().nth(idx)
    }
}

pub(crate) fn utf16_substring(s: &str, begin: usize, end: usize) -> Option<String> {
    if begin > end {
        return None;
    }
    if s.is_ascii() {
        s.get(begin..end).map(|x| x.to_string())
    } else {
        let units: Vec<u16> = s.encode_utf16().collect();
        if end <= units.len() {
            Some(String::from_utf16_lossy(&units[begin..end]))
        } else {
            None
        }
    }
}

pub(crate) fn utf16_index_of(haystack: &str, needle: &str, from: usize) -> i32 {
    if haystack.is_ascii() && needle.is_ascii() {
        if from > haystack.len() {
            return -1;
        }
        return match haystack[from..].find(needle) {
            Some(pos) => (from + pos) as i32,
            None => -1,
        };
    }
    let h: Vec<u16> = haystack.encode_utf16().collect();
    let n: Vec<u16> = needle.encode_utf16().collect();
    if n.is_empty() {
        return from.min(h.len()) as i32;
    }
    if from > h.len() || n.len() > h.len() - from {
        return -1;
    }
    for i in from..=(h.len() - n.len()) {
        if h[i..i + n.len()] == n[..] {
            return i as i32;
        }
    }
    -1
}

pub(crate) fn utf16_last_index_of(haystack: &str, needle: &str, from: Option<i32>) -> i32 {
    let h: Vec<u16> = haystack.encode_utf16().collect();
    let n: Vec<u16> = needle.encode_utf16().collect();
    let max_start = match from {
        Some(f) if f < 0 => return -1,
        Some(f) => (f as usize).min(h.len()),
        None => h.len(),
    };
    if n.is_empty() {
        return max_start as i32;
    }
    if n.len() > h.len() {
        return -1;
    }
    let limit = max_start.min(h.len() - n.len());
    for i in (0..=limit).rev() {
        if h[i..i + n.len()] == n[..] {
            return i as i32;
        }
    }
    -1
}

fn format_i64_radix(n: i64, radix: u32) -> String {
    if n == 0 {
        return "0".to_string();
    }
    let neg = n < 0;
    let mut u = n.unsigned_abs();
    let mut digits = Vec::new();
    const DIGITS: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    while u > 0 {
        digits.push(DIGITS[(u % radix as u64) as usize] as char);
        u /= radix as u64;
    }
    if neg {
        digits.push('-');
    }
    digits.into_iter().rev().collect()
}

/// コレクションの操作に対応する、Java のメソッド名。対応するものがなければ空文字列。
/// コレクションの操作でなければ `None`
fn collection_method_name(builtin: BuiltinId) -> Option<&'static str> {
    Some(match builtin {
        BuiltinId::ListAdd | BuiltinId::ListAddAt | BuiltinId::SetAdd => "add",
        BuiltinId::ListGet | BuiltinId::MapGet => "get",
        BuiltinId::ListSet => "set",
        BuiltinId::ListRemove => "remove(int)",
        BuiltinId::ListRemoveValue | BuiltinId::SetRemove | BuiltinId::MapRemove => "remove",
        BuiltinId::ListSize | BuiltinId::SetSize | BuiltinId::MapSize => "size",
        BuiltinId::ListIsEmpty | BuiltinId::SetIsEmpty | BuiltinId::MapIsEmpty => "isEmpty",
        BuiltinId::ListContains | BuiltinId::SetContains => "contains",
        BuiltinId::ListClear | BuiltinId::SetClear | BuiltinId::MapClear => "clear",
        BuiltinId::ListForEach => "forEach",
        BuiltinId::ListRemoveIf => "removeIf",
        BuiltinId::ListSortBy => "sort",
        BuiltinId::MapPut => "put",
        BuiltinId::MapGetOrDefault => "getOrDefault",
        BuiltinId::MapContainsKey => "containsKey",
        BuiltinId::MapContainsValue => "containsValue",
        BuiltinId::MapKeySet => "keySet",
        BuiltinId::MapValues => "values",
        BuiltinId::StreamFromCollection => "stream",
        BuiltinId::ListCopy
        | BuiltinId::SetCopy
        | BuiltinId::SetToList
        | BuiltinId::ListModCount
        | BuiltinId::ListCheckModCount => "",
        _ => return None,
    })
}
