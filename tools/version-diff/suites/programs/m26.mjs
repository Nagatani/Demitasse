const I='import java.util.*;import java.util.function.*;\n';const F='<T> T first(List<T> l){return l.get(0);}\n';const r=(n,a,b)=>[n,I+a+'\nvoid main(){ '+b+' }'];
export default [
r('ib.enum','enum E { A,B; private int k; { k=5; } int k(){return k;} }','IO.println(E.A.k());'),
r('ib.enumFirst','enum E { A; { IO.println("i"); } }','IO.println(E.A);'),
r('ib.enumCtor','enum E { A(1); final int v; final List<Integer> l; { l=new ArrayList<>(); } E(int v){ this.v=v; l.add(v); } }','IO.println(E.A.l);'),
r('ib.enumConst','enum E { A { { x=3; } }; int x; }','IO.println(E.A.x);'),
r('ib.class','class C { int k; { k=5; } }','IO.println(new C().k);'),
r('ib.anon','','List<Integer> l=new ArrayList<>(){{ add(1); }}; IO.println(l);'),
r('ov2.IntObj',F+'String f(Object x){return "O";} String f(int x){return "i";}','List<Object> l=new ArrayList<>(List.of("a")); IO.println(f(first(l)));'),
r('ov2.StrObj',F+'String f(Object x){return "O";} String f(String x){return "S";}','List<Object> l=new ArrayList<>(List.of("a")); IO.println(f(first(l)));'),
r('ov2.StrInt',F+'String f(String x){return "S";} String f(Integer x){return "I";}','List<Integer> l=new ArrayList<>(List.of(1)); IO.println(f(first(l)));'),
r('ov2.NumStr',F+'String f(String x){return "S";} String f(Number x){return "N";}','List<Number> l=new ArrayList<>(List.of(1)); IO.println(f(first(l)));'),
r('ov2.NumInt',F+'String f(Integer x){return "I";} String f(Number x){return "N";}','List<Number> l=new ArrayList<>(List.of(1)); IO.println(f(first(l)));'),
r('ov2.NumObj',F+'String f(Object x){return "O";} String f(Number x){return "N";}','List<Number> l=new ArrayList<>(List.of(1)); IO.println(f(first(l)));'),
r('ov2.println',F,'List<Number> l=new ArrayList<>(List.of(1)); System.out.println(first(l)); StringBuilder s=new StringBuilder(); s.append(first(l)); IO.println(s); List<Object> o=new ArrayList<>(List.of("a")); System.out.println(first(o)); s.append(first(o)); IO.println(s);'),
r('ov2.sum',F+'<T extends Comparable<T>> T max(List<T> l){ T m=l.get(0); for(T x:l) if(x.compareTo(m)>0) m=x; return m; } String f(Object x){return "O";} String f(int x){return "i";} String f(double x){return "d";}','List<Integer> l=List.of(1,3); IO.println(f(max(l))); IO.println(Math.abs(max(l))); IO.println(String.valueOf(max(List.of("a","b"))));'),
];
