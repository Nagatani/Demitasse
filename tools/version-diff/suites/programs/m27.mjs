export default [['i1','enum E { A, B; private int k; { k = 5; } int k() { return k; } }\nvoid main() { IO.println(E.A.k()); }'],
['i2','import java.util.*;\n<T> T first(List<T> l) { return l.get(0); }\nString f(String x) { return "S"; }\nString f(Number x) { return "N"; }\nvoid main() {\n  List<Number> l = new ArrayList<>(List.of(1));\n  IO.println(f(first(l)));\n}'],
['i4','import java.util.*;\nenum E { A, B; E() { IO.println("init " + name()); } }\nvoid main() {\n  Map<E, Integer> m = new EnumMap<>(E.class);\n  IO.println("made");\n  m.put(E.A, 1);\n}']];
