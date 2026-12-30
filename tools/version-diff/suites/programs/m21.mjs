const w=(n,b,top='')=>[n,`import java.util.*;\n${top}\nvoid main() {\n${b}\n}`];
const F='String f(String x) { return "String"; }\nString f(CharSequence x) { return "CharSequence"; }\nString f(Object x) { return "Object"; }\nString f(Number x) { return "Number"; }\n';
const K='String k(Comparable<String> x) { return "Comparable"; }\nString k(Object x) { return "Object"; }\n';
export default [
w('1 csarr','CharSequence[] a = {"u"}; IO.println(f(a[0]));',F),
w('1b csarr field','IO.println(f(a[0]));',F+'CharSequence[] a = {"u"};'),
w('2 numarr','Number[] a = {3}; IO.println(f(a[0]));',F),
w('2b number var','Number a = 3; IO.println(f(a));',F),
w('3 tern cs','CharSequence c = "hi"; boolean t = true; IO.println(f(t ? c : "a"));',F),
w('4 tern num','Number n = 5; Integer i = 9; boolean t = true; IO.println(f(t ? n : i));',F),
w('5 cast num','CharSequence c = "hi"; Number n = (Number) c; IO.println(n);'),
w('5b cast num obj','Object c = "hi"; Number n = (Number) c; IO.println(n);'),
w('5c cast char','Number n = (Number) \'a\'; IO.println(n);'),
w('6 dq eq','var a = new ArrayDeque<Integer>(List.of(1, 2)); var b = new ArrayDeque<Integer>(List.of(1, 2)); IO.println(a.equals(b));'),
w('7 k int','IO.println(k(1));',K),
w('7b k str','IO.println(k("a"));',K),
w('8 bigint sp','IO.println(new java.math.BigInteger(" 1"));'),
w('9 radix','IO.println(Integer.parseUnsignedInt("-11", 37));'),
w('10 hs','var m = new HashSet<Integer>(); for (int i = 0; i < 30; i++) m.add(i * 65537); IO.println(m); IO.println(m.clone());'),
];
