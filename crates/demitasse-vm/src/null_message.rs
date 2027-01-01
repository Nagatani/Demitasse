//! `NullPointerException` の `getMessage()` を、JDK と同じ文にする

use crate::vm::{Vm, VmOutcome, NULL_USE};
use demitasse_core::bytecode::{LIBRARY_CALL, LIBRARY_CALL_END};
use demitasse_core::types::qualified_name;

/// よく使うクラスのメソッドと、引数の型（JDK 25 のクラスから作ったもの）。
/// `%l`・`%u`・`%f` は、`java.lang`・`java.util`・`java.util.function`
const METHODS: &[(&str, &str)] = &[
    (
        "String",
        "charAt(int) codePointAt(int) codePointBefore(int) codePointCount(int,int) compareTo(String) \
         compareToIgnoreCase(String) concat(String) contains(%l.CharSequence) contentEquals(%l.CharSequence) \
         contentEquals(%l.StringBuffer) endsWith(String) equals(Object) equalsIgnoreCase(String) \
         formatted(Object[]) getBytes() getBytes(String) getBytes(int,int,byte[],int) \
         getBytes(java.nio.charset.Charset) getChars(int,int,char[],int) hashCode() indent(int) indexOf(String) \
         indexOf(String,int) indexOf(String,int,int) indexOf(int) indexOf(int,int) indexOf(int,int,int) intern() \
         isBlank() isEmpty() lastIndexOf(String) lastIndexOf(String,int) lastIndexOf(int) lastIndexOf(int,int) \
         length() lines() matches(String) offsetByCodePoints(int,int) regionMatches(boolean,int,String,int,int) \
         regionMatches(int,String,int,int) repeat(int) replace(char,char) \
         replace(%l.CharSequence,%l.CharSequence) replaceAll(String,String) replaceFirst(String,String) \
         split(String) split(String,int) splitWithDelimiters(String,int) startsWith(String) \
         startsWith(String,int) strip() stripIndent() stripLeading() stripTrailing() subSequence(int,int) \
         substring(int) substring(int,int) toCharArray() toLowerCase() toLowerCase(%u.Locale) toString() \
         toUpperCase() toUpperCase(%u.Locale) transform(%f.Function) translateEscapes() trim()",
    ),
    (
        "StringBuilder StringBuffer",
        "append(Object) append(String) append(boolean) append(char) append(char[]) append(char[],int,int) \
         append(double) append(float) append(int) append(%l.CharSequence) append(%l.CharSequence,int,int) \
         append(%l.StringBuffer) append(long) capacity() charAt(int) codePointAt(int) codePointBefore(int) \
         codePointCount(int,int) compareTo(%l.StringBuffer) compareTo(%l.StringBuilder) delete(int,int) \
         deleteCharAt(int) ensureCapacity(int) equals(Object) getChars(int,int,char[],int) indexOf(String) \
         indexOf(String,int) insert(int,Object) insert(int,String) insert(int,boolean) insert(int,char) \
         insert(int,char[]) insert(int,char[],int,int) insert(int,double) insert(int,float) insert(int,int) \
         insert(int,%l.CharSequence) insert(int,%l.CharSequence,int,int) insert(int,long) isEmpty() \
         lastIndexOf(String) lastIndexOf(String,int) length() repeat(int,int) repeat(%l.CharSequence,int) \
         replace(int,int,String) reverse() setCharAt(int,char) setLength(int) subSequence(int,int) substring(int) \
         substring(int,int) toString() trimToSize()",
    ),
    (
        "List ArrayList Collection Iterable Vector Stack LinkedList",
        "add(Object) add(int,Object) addAll(int,%u.Collection) addAll(%u.Collection) addElement(Object) \
         addFirst(Object) addLast(Object) capacity() clear() clone() contains(Object) containsAll(%u.Collection) \
         copyInto(Object[]) descendingIterator() element() elementAt(int) elements() empty() ensureCapacity(int) \
         equals(Object) firstElement() forEach(%f.Consumer) get(int) getFirst() getLast() hashCode() \
         indexOf(Object) indexOf(Object,int) insertElementAt(Object,int) isEmpty() iterator() lastElement() \
         lastIndexOf(Object) lastIndexOf(Object,int) listIterator() listIterator(int) offer(Object) \
         offerFirst(Object) offerLast(Object) parallelStream() peek() peekFirst() peekLast() poll() pollFirst() \
         pollLast() pop() push(Object) remove() remove(Object) remove(int) removeAll(%u.Collection) \
         removeAllElements() removeElement(Object) removeElementAt(int) removeFirst() \
         removeFirstOccurrence(Object) removeIf(%f.Predicate) removeLast() removeLastOccurrence(Object) \
         replaceAll(%f.UnaryOperator) retainAll(%u.Collection) reversed() search(Object) set(int,Object) \
         setElementAt(Object,int) setSize(int) size() sort(%u.Comparator) stream() subList(int,int) toArray() \
         toArray(Object[]) toArray(%f.IntFunction) toString() trimToSize()",
    ),
    (
        "Deque Queue ArrayDeque PriorityQueue",
        "add(Object) addAll(%u.Collection) addFirst(Object) addLast(Object) clear() clone() comparator() \
         contains(Object) containsAll(%u.Collection) descendingIterator() element() equals(Object) \
         forEach(%f.Consumer) getFirst() getLast() hashCode() isEmpty() iterator() offer(Object) \
         offerFirst(Object) offerLast(Object) parallelStream() peek() peekFirst() peekLast() poll() pollFirst() \
         pollLast() pop() push(Object) remove() remove(Object) removeAll(%u.Collection) removeFirst() \
         removeFirstOccurrence(Object) removeIf(%f.Predicate) removeLast() removeLastOccurrence(Object) \
         retainAll(%u.Collection) reversed() size() stream() toArray() toArray(Object[]) toArray(%f.IntFunction) \
         toString()",
    ),
    (
        "Set HashSet LinkedHashSet TreeSet SortedSet NavigableSet",
        "add(Object) addAll(%u.Collection) addFirst(Object) addLast(Object) ceiling(Object) clear() clone() \
         comparator() contains(Object) containsAll(%u.Collection) descendingIterator() descendingSet() \
         equals(Object) first() floor(Object) forEach(%f.Consumer) getFirst() getLast() hashCode() \
         headSet(Object) headSet(Object,boolean) higher(Object) isEmpty() iterator() last() lower(Object) \
         parallelStream() pollFirst() pollLast() remove(Object) removeAll(%u.Collection) removeFirst() \
         removeIf(%f.Predicate) removeLast() retainAll(%u.Collection) reversed() size() stream() \
         subSet(Object,Object) subSet(Object,boolean,Object,boolean) tailSet(Object) tailSet(Object,boolean) \
         toArray() toArray(Object[]) toArray(%f.IntFunction) toString()",
    ),
    (
        "Map HashMap LinkedHashMap TreeMap SortedMap NavigableMap",
        "ceilingEntry(Object) ceilingKey(Object) clear() clone() comparator() compute(Object,%f.BiFunction) \
         computeIfAbsent(Object,%f.Function) computeIfPresent(Object,%f.BiFunction) containsKey(Object) \
         containsValue(Object) descendingKeySet() descendingMap() entrySet() equals(Object) firstEntry() \
         firstKey() floorEntry(Object) floorKey(Object) forEach(%f.BiConsumer) get(Object) \
         getOrDefault(Object,Object) hashCode() headMap(Object) headMap(Object,boolean) higherEntry(Object) \
         higherKey(Object) isEmpty() keySet() lastEntry() lastKey() lowerEntry(Object) lowerKey(Object) \
         merge(Object,Object,%f.BiFunction) navigableKeySet() pollFirstEntry() pollLastEntry() put(Object,Object) \
         putAll(%u.Map) putFirst(Object,Object) putIfAbsent(Object,Object) putLast(Object,Object) remove(Object) \
         remove(Object,Object) replace(Object,Object) replace(Object,Object,Object) replaceAll(%f.BiFunction) \
         reversed() sequencedEntrySet() sequencedKeySet() sequencedValues() size() subMap(Object,Object) \
         subMap(Object,boolean,Object,boolean) tailMap(Object) tailMap(Object,boolean) toString() values()",
    ),
    (
        "Iterator ListIterator",
        "add(Object) forEachRemaining(%f.Consumer) hasNext() hasPrevious() next() nextIndex() previous() \
         previousIndex() remove() set(Object)",
    ),
    (
        "Optional",
        "equals(Object) filter(%f.Predicate) flatMap(%f.Function) get() hashCode() ifPresent(%f.Consumer) \
         ifPresentOrElse(%f.Consumer,%l.Runnable) isEmpty() isPresent() map(%f.Function) or(%f.Supplier) \
         orElse(Object) orElseGet(%f.Supplier) orElseThrow() orElseThrow(%f.Supplier) stream() toString()",
    ),
    (
        "Scanner",
        "close() delimiter() equals(Object) findAll(String) findInLine(String) findWithinHorizon(String,int) \
         forEachRemaining(%f.Consumer) hasNext() hasNext(String) hasNextBigDecimal() hasNextBigInteger() \
         hasNextBigInteger(int) hasNextBoolean() hasNextByte() hasNextByte(int) hasNextDouble() hasNextFloat() \
         hasNextInt() hasNextInt(int) hasNextLine() hasNextLong() hasNextLong(int) hasNextShort() \
         hasNextShort(int) ioException() locale() match() next() next(String) nextBigDecimal() nextBigInteger() \
         nextBigInteger(int) nextBoolean() nextByte() nextByte(int) nextDouble() nextFloat() nextInt() \
         nextInt(int) nextLine() nextLong() nextLong(int) nextShort() nextShort(int) radix() remove() reset() \
         skip(String) toString() tokens() useDelimiter(String) useLocale(%u.Locale) useRadix(int)",
    ),
    (
        "Writer StringWriter PrintWriter BufferedWriter OutputStreamWriter FileWriter PrintStream",
        "append(char) append(%l.CharSequence) append(%l.CharSequence,int,int) checkError() close() flush() \
         format(String,Object[]) getBuffer() newLine() print(Object) print(String) print(boolean) print(char) print(char[]) \
         print(double) print(float) print(int) print(long) printf(String,Object[]) println() println(Object) println(String) \
         println(boolean) println(char) println(char[]) println(double) println(float) println(int) println(long) \
         write(String) write(String,int,int) write(char[]) write(char[],int,int) write(int)",
    ),
    (
        "OutputStream BufferedOutputStream ByteArrayOutputStream FileOutputStream",
        "close() flush() reset() size() toByteArray() write(byte[]) write(byte[],int,int) write(int)",
    ),
    (
        "Reader StringReader InputStreamReader BufferedReader FileReader",
        "close() lines() mark(int) read() read(char[]) read(char[],int,int) readAllAsString() readAllLines() readLine() \
         ready() reset() skip(long)",
    ),
    (
        "InputStream ByteArrayInputStream FileInputStream BufferedInputStream",
        "available() close() mark(int) read() read(byte[]) read(byte[],int,int) readAllBytes() readNBytes(int) reset() skip(long)",
    ),
    (
        "Integer Long Double Float Boolean Character",
        "booleanValue() byteValue() charValue() doubleValue() equals(Object) floatValue() hashCode() intValue() \
         isInfinite() isNaN() longValue() shortValue() toString()",
    ),
    (
        "Map$Entry",
        "equals(Object) getKey() getValue() hashCode() setValue(Object)",
    ),
    (
        "Object",
        "equals(Object) getClass() hashCode() toString()",
    ),
];

/// 書かれた型の値を、引数の型に渡せるか。小さいほど近い
fn distance(given: &str, param: &str) -> Option<usize> {
    const NUMBERS: [&str; 5] = ["char", "int", "long", "float", "double"];
    if given == param {
        return Some(0);
    }
    let rank = |name: &str| NUMBERS.iter().position(|n| *n == name);
    match (rank(given), rank(param)) {
        (Some(from), Some(to)) if from < to => return Some(to - from),
        (_, Some(_)) => return None,
        _ => {}
    }
    match param {
        "Object" => Some(20),
        "boolean" | "String" | "char[]" => None,
        "%l.CharSequence" => matches!(given, "String" | "StringBuilder").then_some(5),
        _ => (rank(given).is_none() && given != "boolean" && given != "String").then_some(10),
    }
}

/// `List.add(String)` を `java.util.List.add(Object)` の形にする。知らないメソッドなら `None`
fn library_method(call: &str) -> Option<String> {
    let (path, args) = call.strip_suffix(')')?.split_once('(')?;
    let (class, method) = path.rsplit_once('.')?;
    let split = |list: &str| list.split(',').filter(|a| !a.is_empty()).map(str::to_string).collect::<Vec<_>>();
    let args = split(args);
    let (_, methods) = METHODS.iter().find(|(classes, _)| classes.split(' ').any(|c| c == class))?;
    let candidates = methods.split_whitespace().filter_map(|m| {
        let params = split(m.strip_prefix(method)?.strip_prefix('(')?.strip_suffix(')')?);
        (params.len() == args.len()).then_some(params)
    });
    let scored = candidates.filter_map(|params| {
        let total: Option<usize> = args.iter().zip(&params).map(|(a, p)| distance(a, p)).sum();
        Some((total?, params))
    });
    let (_, params) = scored.min_by_key(|(total, _)| *total)?;
    let params = params.join(", ").replace("%l.", "java.lang.").replace("%u.", "java.util.").replace("%f.", "java.util.function.");
    let class = if matches!(class, "String" | "Object") { class.to_string() } else { qualified_name(class) };
    Some(format!("{class}.{method}({params})"))
}

/// 標準ライブラリのメソッドの説明を、JDK での書き方にする
fn expand(text: &str) -> Option<String> {
    let mut out = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once(LIBRARY_CALL) {
        let (call, after) = after.split_once(LIBRARY_CALL_END)?;
        out.push_str(before);
        out.push_str(&library_method(call)?);
        rest = after;
    }
    out.push_str(rest);
    Some(out)
}

/// `Cannot invoke "java.util.List.add(Object)"` の `add`。呼び出しでなければ、そのまま返す
fn subject(message: &str) -> &str {
    let Some(call) = message.strip_prefix("Cannot invoke \"") else {
        // `Cannot load from int array` と `Cannot load from array` を同じとみなす
        return message.get(..11).unwrap_or(message);
    };
    let path = call.split('(').next().unwrap_or(call);
    path.rsplit('.').next().unwrap_or(path)
}

impl Vm {
    /// 標準ライブラリのメソッドを `null` に対して呼び出したなら、例外を起こす
    pub(crate) fn check_receiver(&mut self, line: u32) -> Option<Option<VmOutcome>> {
        let (func, pc) = self.current_op()?;
        let notes = &self.program.functions.get(func as usize)?.null_notes;
        let note = &notes[notes.binary_search_by_key(&(pc as u32), |n| n.pc).ok()?];
        let call = note.action.split_once(LIBRARY_CALL)?.1.split_once(LIBRARY_CALL_END)?.0;
        let method = library_method(call)?;
        let shown = format!("null に対して {} を呼び出しました（NullPointerException）", method.split('(').next().unwrap_or_default());
        Some(self.raise_exception_jdk("NullPointerException", Some(NULL_USE.to_string()), shown, line))
    }

    /// 命令が `null` を使ったときのメッセージに、どの式が `null` だったかを加える
    pub(crate) fn explain_null(&self, message: Option<String>) -> Option<String> {
        let message = message?;
        if !message.starts_with("Cannot ") {
            return Some(message);
        }
        let unknown = if message == NULL_USE { None } else { Some(message.clone()) };
        let note = self.current_op().and_then(|(func, pc)| {
            let notes = &self.program.functions.get(func as usize)?.null_notes;
            notes.binary_search_by_key(&(pc as u32), |n| n.pc).ok().map(|i| &notes[i])
        });
        let Some(note) = note else { return unknown };
        if note.action.is_empty() {
            return None;
        }
        let is_unbox = |m: &str| subject(m).ends_with("Value");
        let is_same = message == NULL_USE
            || subject(&message) == subject(&note.action)
            || (is_unbox(&note.action) && (is_unbox(&message) || message == "Cannot unbox null"));
        if !is_same {
            return unknown;
        }
        let action = expand(&note.action).or(unknown)?;
        match expand(&note.reason) {
            Some(reason) if !reason.is_empty() => Some(format!("{action} because {reason} is null")),
            _ => Some(action),
        }
    }
}
