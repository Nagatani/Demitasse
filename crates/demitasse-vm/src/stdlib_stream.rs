//! Stream の中間操作。JDK と同じく、終端操作が呼ばれてから要素を1つずつ流す。
//! そのため、`Stream.iterate` のような無限の Stream も `limit` などで打ち切れる。

use crate::random::{JavaRandom, RandomKind};
use crate::value::{ClosureValue, Value};
use crate::vm::{Vm, VmOutcome};
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Debug, Clone)]
pub enum StreamSource {
    Items(Vec<Value>),
    /// `Stream.iterate(seed, next)`
    Iterate(Value, Rc<ClosureValue>),
    /// `Stream.generate(supplier)`
    Generate(Rc<ClosureValue>),
    /// `Random.ints` など
    Random(Rc<RefCell<JavaRandom>>, RandomKind),
}

/// `mapToInt` などで、変換結果をそろえる数値型
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamNumber {
    Int,
    Long,
    Double,
}

#[derive(Debug, Clone)]
pub enum StreamOp {
    Filter(Rc<ClosureValue>),
    Map(Rc<ClosureValue>),
    MapToNumber(Rc<ClosureValue>, StreamNumber),
    FlatMap(Rc<ClosureValue>),
    Peek(Rc<ClosureValue>),
    Limit(usize),
    Skip(usize),
    TakeWhile(Rc<ClosureValue>),
    DropWhile(Rc<ClosureValue>),
    Distinct,
}

#[derive(Debug, Clone)]
pub struct LazyStream {
    pub source: StreamSource,
    pub ops: Vec<StreamOp>,
}

/// 1回の実行のあいだ、各操作が覚えておく状態
#[derive(Default, Clone)]
struct OpState {
    count: usize,
    seen: Vec<Value>,
}

/// 流れてきた要素を受け取る。続けるなら true、もう要らないなら false を返す
type Sink<'a> = &'a mut dyn FnMut(&mut Vm, Value) -> Result<bool, VmOutcome>;

impl Vm {
    /// `stream` の後ろに中間操作を足した Stream を返す
    pub(crate) fn stream_with_op(stream: Value, op: StreamOp) -> Value {
        let mut lazy = Self::into_lazy_stream(stream);
        lazy.ops.push(op);
        Value::LazyStream(Rc::new(lazy))
    }

    fn into_lazy_stream(stream: Value) -> LazyStream {
        let items = match stream {
            Value::LazyStream(rc) => return Rc::try_unwrap(rc).unwrap_or_else(|rc| (*rc).clone()),
            Value::Stream(v) => v,
            Value::List(rc) | Value::Array(rc) => rc.borrow().clone(),
            Value::Set(rc) => rc.borrow().to_vec(),
            _ => Vec::new(),
        };
        LazyStream {
            source: StreamSource::Items(items),
            ops: Vec::new(),
        }
    }

    /// Stream を実行し、要素を順に `sink` へ渡す
    pub(crate) fn run_stream(&mut self, stream: Value, line: u32, sink: Sink) -> Result<(), VmOutcome> {
        let LazyStream { source, ops } = Self::into_lazy_stream(stream);
        if ops.iter().any(|op| matches!(op, StreamOp::Limit(0))) {
            return Ok(());
        }
        let mut states = vec![OpState::default(); ops.len()];
        match source {
            StreamSource::Items(items) => {
                for item in items {
                    if !self.feed_stream(&ops, &mut states, item, line, sink)? {
                        break;
                    }
                }
            }
            StreamSource::Iterate(seed, next) => {
                let mut cur = seed;
                while self.feed_stream(&ops, &mut states, cur.clone(), line, sink)? {
                    cur = self.call_closure_sync(&next, vec![cur], line)?;
                }
            }
            StreamSource::Random(random, kind) => loop {
                let item = Self::next_random_value(&random, kind);
                if !self.feed_stream(&ops, &mut states, item, line, sink)? {
                    break;
                }
            },
            StreamSource::Generate(supplier) => loop {
                let item = self.call_closure_sync(&supplier, Vec::new(), line)?;
                if !self.feed_stream(&ops, &mut states, item, line, sink)? {
                    break;
                }
            },
        }
        Ok(())
    }

    fn next_random_value(random: &RefCell<JavaRandom>, kind: RandomKind) -> Value {
        let mut r = random.borrow_mut();
        match kind {
            RandomKind::Int(None) => Value::Int(r.next_int()),
            RandomKind::Int(Some((lo, hi))) => Value::Int(r.next_int_range(lo, hi)),
            RandomKind::Long(None) => Value::Long(r.next_long()),
            RandomKind::Long(Some((lo, hi))) => Value::Long(r.next_long_range(lo, hi)),
            RandomKind::Double(None) => Value::Double(r.next_double()),
            RandomKind::Double(Some((lo, hi))) => Value::Double(r.next_double_range(lo, hi)),
        }
    }

    fn feed_stream(
        &mut self,
        ops: &[StreamOp],
        states: &mut [OpState],
        item: Value,
        line: u32,
        sink: Sink,
    ) -> Result<bool, VmOutcome> {
        let (Some((op, ops)), Some((state, states))) = (ops.split_first(), states.split_first_mut()) else {
            return sink(self, item);
        };
        let test = |vm: &mut Vm, pred: &ClosureValue| -> Result<bool, VmOutcome> {
            let res = vm.call_closure_sync(pred, vec![item.clone()], line)?;
            Ok(res.as_bool().unwrap_or(false))
        };
        let item = match op {
            StreamOp::Filter(pred) => {
                if !test(self, pred)? {
                    return Ok(true);
                }
                item
            }
            StreamOp::TakeWhile(pred) => {
                if !test(self, pred)? {
                    return Ok(false);
                }
                item
            }
            StreamOp::DropWhile(pred) => {
                if state.count == 0 {
                    if test(self, pred)? {
                        return Ok(true);
                    }
                    state.count = 1;
                }
                item
            }
            StreamOp::Map(func) => self.call_closure_sync(func, vec![item], line)?,
            StreamOp::MapToNumber(func, kind) => {
                let mapped = self.call_closure_sync(func, vec![item], line)?;
                match kind {
                    StreamNumber::Int => mapped.as_int().map_or(mapped, Value::Int),
                    StreamNumber::Long => mapped.as_long().map_or(mapped, Value::Long),
                    StreamNumber::Double => mapped.as_double().map_or(mapped, Value::Double),
                }
            }
            StreamOp::Peek(func) => {
                self.call_closure_sync(func, vec![item.clone()], line)?;
                item
            }
            StreamOp::Skip(n) => {
                if state.count < *n {
                    state.count += 1;
                    return Ok(true);
                }
                item
            }
            StreamOp::Limit(n) => {
                state.count += 1;
                let more = state.count < *n;
                return Ok(self.feed_stream(ops, states, item, line, sink)? && more);
            }
            StreamOp::Distinct => {
                for seen in &state.seen {
                    if self.values_equal_vm(seen, &item, line)? {
                        return Ok(true);
                    }
                }
                state.seen.push(item.clone());
                item
            }
            StreamOp::FlatMap(func) => {
                let inner = self.call_closure_sync(func, vec![item], line)?;
                let mut more = true;
                self.run_stream(inner, line, &mut |vm, v| {
                    more = vm.feed_stream(ops, states, v, line, sink)?;
                    Ok(more)
                })?;
                return Ok(more);
            }
        };
        self.feed_stream(ops, states, item, line, sink)
    }

    /// Stream を最後まで実行し、結果の要素を並べて返す
    pub(crate) fn collect_stream(&mut self, stream: Value, line: u32) -> Result<Vec<Value>, VmOutcome> {
        if let Value::Stream(items) = stream {
            return Ok(items);
        }
        let mut out = Vec::new();
        self.run_stream(stream, line, &mut |_, v| {
            out.push(v);
            Ok(true)
        })?;
        Ok(out)
    }
}
