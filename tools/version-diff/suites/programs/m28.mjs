const F='import java.util.*;\nString f(Object x) { return "Object"; }\nString f(Number x) { return "Number"; }\nString f(Integer x) { return "Integer"; }\n';
export default [
['forvar',F+'void main() {\n  Number n = 1;\n  for (var q : List.of(n)) IO.println(f(q));\n}'],
['forNumber',F+'void main() {\n  Number n = 1;\n  for (Number q : List.of(n)) IO.println(f(q));\n}'],
['forvarList',F+'void main() {\n  List<Number> l = List.of(1);\n  for (var q : l) IO.println(f(q));\n}'],
['varList',F+'void main() {\n  Number n = 1;\n  var l = List.of(n);\n  for (var q : l) IO.println(f(q));\n IO.println(f(l.get(0)));\n}'],
['va',F+'<T> T head(T... a) { return a[0]; }\nvoid main() {\n  IO.println(f(head(1, 2.5)));\n  IO.println(f(head(1, "a")));\n}'],
['longObj','String m(long x) { return "long"; }\nString m(Object... x) { return "Object..."; }\n<T> T pick(T a, T b) { return a; }\nvoid main() {\n  IO.println(m(pick(1, 2.5)));\n}'],
['stat','enum E { A; static int c; { c++; } }\nvoid main() {\n  IO.println(E.c);\n}'],
['statCtor','enum E { A; static int c; E() { c++; } }\nvoid main() {\n  IO.println(E.c);\n}'],
];
