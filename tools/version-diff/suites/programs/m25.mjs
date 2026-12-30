const I='import java.util.*;import java.util.function.*;\n';const Fs='String f(String x){return "S";} String f(CharSequence x){return "CS";} String f(Object x){return "O";} String f(Integer x){return "I";} String f(Number x){return "N";}\n';
export default [
['em.simple',I+'enum E { A,B; E(){ IO.println("init "+name()); } }\nvoid main(){ Map<E,Integer> m=new EnumMap<>(E.class); IO.println("made"); m.put(E.A,1); IO.println(m); }'],
['es.none',I+'enum E { A,B; E(){ IO.println("init "+name()); } }\nvoid main(){ Set<E> m=EnumSet.noneOf(E.class); IO.println("made"); m.add(E.A); IO.println(m); }'],
['enum.initBlock',I+'enum E { A,B; int k; { k=5; } }\nvoid main(){ IO.println(E.A.k); }'],
['enum.staticAfterInit',I+'enum E { A,B; static int n; { hit(); } static void hit(){ } }\nvoid main(){ IO.println(E.A); }'],
['class.initBlock',I+'class E { static int n; { hit(); } static void hit(){ n++; } }\nvoid main(){ new E(); IO.println(E.n); }'],
['isArray',I+'void main(){ IO.println(new int[1].getClass().isArray()); }'],
['first.cs',I+Fs+'<T> T first(List<T> l){return l.get(0);}\nvoid main(){ List<CharSequence> lc=new ArrayList<>(List.of("c")); IO.println(f(first(lc))); }'],
['first.num',I+Fs+'<T> T first(List<T> l){return l.get(0);}\nvoid main(){ List<Number> lc=new ArrayList<>(List.of(1,2)); IO.println(f(first(lc))); }'],
['first.obj',I+Fs+'<T> T first(List<T> l){return l.get(0);}\nvoid main(){ List<Object> lc=new ArrayList<>(List.of("a")); IO.println(f(first(lc))); }'],
['first.cls',I+'class An{} class Dg extends An{} String g(An a){return "A";} String g(Dg a){return "D";}\n<T> T first(List<T> l){return l.get(0);}\nvoid main(){ List<An> lc=new ArrayList<>(List.of(new Dg())); IO.println(g(first(lc))); }'],
['first.fieldcs',I+Fs+'List<CharSequence> lc=new ArrayList<>(List.of("c")); <T> T first(List<T> l){return l.get(0);}\nvoid main(){ IO.println(f(first(lc))); }'],
['g.num',I+'class An{} String g(An x){return "A";} String g(Object x){return "O";} String g(List<Integer> x){return "L";} <T> T first(List<T> l){return l.get(0);}\nvoid main(){ List<Number> ln=List.of(1); IO.println(g(first(ln))); }'],
['g.num2',I+'class An{} String g(An x){return "A";} String g(Object x){return "O";} <T> T first(List<T> l){return l.get(0);}\nvoid main(){ List<Integer> ln=List.of(1); IO.println(g(first(ln))); }'],
['g.fn',I+'class An{} String g(An x){return "A";} String g(Object x){return "O";}\nvoid main(){ Function<Integer,Number> fn=x->x; IO.println(g(fn.apply(1))); }'],
['box.num',I+Fs+'class Box<T>{ T v; Box(T v){this.v=v;} T get(){return v;} }\nvoid main(){ IO.println(f(new Box<Number>(3).get())); Box<Number> b=new Box<>(3); IO.println(f(b.get())); }'],
['eiie.uncaught',I+'class K { static int v=1/0; }\nvoid main(){ IO.println(K.v); }'],
];
