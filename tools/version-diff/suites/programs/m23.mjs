const w=(n,b,top='')=>[n,`import java.util.*;\n${top}\nvoid main() {\n${b}\n}`];
const H='String h(Object x) { return "Object"; }\nString h(int x) { return "int"; }\nString h(double x) { return "double"; }\n',K='String k(Comparable<Integer> x) { return "Comparable"; }\nString k(Object x) { return "Object"; }\n';
export default [
w('1 pq self','var p = new PriorityQueue<Integer>(); p.add(1); IO.println(p.equals(p)); var l = new ArrayList<Object>(); l.add(p); IO.println(l.contains(p));'),
w('2 for var Integer[]','Integer[] a = {1}; for (var x : a) IO.println(h(x));',H),
w('2b for Integer Integer[]','Integer[] a = {1}; for (Integer x : a) IO.println(h(x));',H),
w('2c for var List','for (var x : List.of(1)) IO.println(h(x));',H),
w('2d for var int[]','int[] a = {1}; for (var x : a) IO.println(h(x));',H),
w('3 var tern Double','Double d = 2.5; boolean t = true; var q = t ? d : d; IO.println(h(q));',H),
w('4 seq sb','StringBuilder sb = new StringBuilder("sb"); boolean t = true; CharSequence q = t ? "a" : sb; IO.println(q);'),
w('5 cmp','Comparable<String> c = "a"; boolean t = true; IO.println(k(t ? "b" : c));',K),
w('5b cmp plain','Comparable<String> c = "a"; IO.println(k(c));',K),
w('6 cast list','List<Integer> l = List.of(1); Object o = l; Comparable<Integer> c = (Comparable<Integer>) o; IO.println(c);'),
w('7 parse','try { Long.parseUnsignedLong("ffffffffffffffff", 8); } catch (NumberFormatException e) { IO.println(e.getMessage()); }'),
];
