const w=(n,b,top='')=>[n,`import java.util.*;\n${top}\nvoid main() {\n${b}\n}`];const K='String k(Comparable<Integer> x) { return "Comparable"; }\nString k(Object x) { return "Object"; }\nComparable<String> c = "a";\nboolean t = true;';
const MX='<T extends Comparable<T>> T max(T a, T b) { return a.compareTo(b) >= 0 ? a : b; }\nclass Animal {}';
export default [
w('valueOf null','String s = null; IO.println(Double.valueOf(s));'),
w('parseDouble null','String s = null; IO.println(Double.parseDouble(s));'),
w('parseFloat null','String s = null; IO.println(Float.parseFloat(s));'),
w('decode null','String s = null; IO.println(Integer.decode(s));'),
w('field cmp tern','IO.println(k(t ? "b" : c));',K),
w('field cmp plain','IO.println(k(c));',K),
w('switch num','int i = 1; Number n = switch (i) { case 1 -> 5; default -> \'x\'; }; IO.println(n);'),
w('switch cmp','int i = 1; Comparable<String> n = switch (i) { case 1 -> 5; default -> 6; }; IO.println(n);'),
w('tern num','boolean t = true; char ch = \'x\'; Number n = t ? ch : ch; IO.println(n);'),
w('mx noncomparable','var a = new Animal(); Animal b = max(a, a); IO.println(b == a);',MX),
w('mx mixed','IO.println(max(1, "a"));',MX),
w('mx ok','IO.println(max(1, 2) + max("a", "b"));',MX),
w('add cmp','List<Comparable<String>> l = new ArrayList<>(); l.add(1); IO.println(l);'),
w('sb tern same','StringBuilder sb = new StringBuilder("x"); CharSequence q = sb; IO.println(q);'),
w('sb switch','int i = 1; CharSequence q = switch (i) { case 1 -> "a"; default -> new StringBuilder("b"); }; IO.println(q);'),
];
