const I='import java.util.*;\nimport java.util.function.*;\nimport java.util.stream.*;\n';
const out=[];const raw=(n,c,i='')=>out.push([n,I+c,i]);
// static names: two styles of program (public class Main / compact source)
const forms={cls:(o,t,b)=>`${o}\npublic class Main {\n${t}\npublic static void main(String[] args) {\n${b}\n}\n}`,nest:(o,t,b)=>`public class Main {\n${o.replace(/^(class|interface|enum|record|abstract class)/gm,'static $1').replace(/static (interface|enum|record)/g,'$1')}\n${t}\npublic static void main(String[] args) {\n${b}\n}\n}`,cmp:(o,t,b)=>`${o}\n${t}\nvoid main() {\n${b}\n}`};
const st={
sameF:['class C{static int count=5;C(){count++;}}','static int count=1;','new C(); count+=10; System.out.println(count+" "+C.count);'],
sameM:['class C{static String hi(){return "C";}}','static String hi(){return "M";}','System.out.println(hi()+C.hi());'],
onlyC:['class C{static int count=5;}','','System.out.println(count);'],
onlyCM:['class C{static int f(){return 5;}}','','System.out.println(f());'],
onlyCin:['class C{static int N=5;}\nclass D{int g(){return N;}}','','System.out.println(new D().g());'],
qual:['class C{static int count=5;static int next(){return ++count;}}','','C.next(); System.out.println(C.count+C.next());'],
sameFtwo:['class A{static int n=1;}\nclass B{static int n=2;}','static int n=3;','System.out.println(n+A.n*10+B.n*100);'],
local:['class C{static int n=1;}','static int n=3;','int n=9; System.out.println(n+C.n);'],
helper:['class C{static int max(int a,int b){return -1;}}','static int max(int a,int b){return a>b?a:b;}\nstatic int m3(int a,int b,int c){return max(max(a,b),c);}','System.out.println(m3(1,5,3)+" "+C.max(1,2));'],
inC:['class C{static int n=1;static int f(){return n;}int g(){return n+f();}}','static int n=50;\nstatic int f(){return n;}','System.out.println(new C().g()+" "+C.f()+" "+f());'],
rec:['class C{static int fact(int n){return 0;}}','static int fact(int n){return n<=1?1:n*fact(n-1);}','System.out.println(fact(5));'],
arr:['class C{static int[] data={1};}','static int[] data={4,5};','data[0]++; System.out.println(Arrays.toString(data)+C.data.length);'],
lam:['class C{static int k=1;}','static int k=7;','Function<Integer,Integer> f=x->x*k; System.out.println(f.apply(2)); Runnable r=()->k++; r.run(); System.out.println(k+C.k);'],
mref:['class C{static int dbl(int x){return x*100;}}','static int dbl(int x){return x*2;}','System.out.println(Stream.of(1,2).map(Main::dbl).toList()); System.out.println(Stream.of(1,2).map(C::dbl).toList());'],
fin:['class C{static final int MAX=10;}','static final int MAX=3;','for(int i=0;i<MAX;i++) System.out.print(i); System.out.println(C.MAX);'],
sc:['class C{static Scanner sc;}','static Scanner sc=new Scanner(System.in);','System.out.println(sc.hasNext());'],
inst:['class C{int v=1;static int v2=2;}','static int v=30;','System.out.println(v+new C().v+C.v2);'],
over:['class C{static void p(int x){System.out.println("C"+x);}}','static void p(String s){System.out.println("M"+s);}','p("a"); C.p(1);'],
overBad:['class C{static void p(int x){System.out.println("C"+x);}}','static void p(String s){System.out.println("M"+s);}','p(1);'],
inh:['class P{static int c=1;static int g(){return c;}}\nclass Q extends P{Q(){c++;}int h(){return g()+c;}}','static int c=100;','System.out.println(new Q().h()+" "+Q.c+" "+c+" "+Q.g());'],
enumS:['enum E{A,B;static int n=4;}','static int n=8;','System.out.println(n+E.n+E.A.ordinal());'],
enumBad:['enum E{A,B}','','E e=A; System.out.println(e);'],
iface:['interface K{int N=4;}\nclass C implements K{int f(){return N;}}','static int N=9;','System.out.println(N+K.N+new C().f());'],
param:['class C{static int x=1;}','static int x=2;\nstatic int f(int x){return x;}','System.out.println(f(5)+x);'],
shadowLoop:['class C{static int i=1;}','static int i=2;','for(int i=0;i<2;i++){System.out.print(i);} System.out.println(i);'],
id:['class C{private static int next=1;final int id;C(){id=next++;}static int getNext(){return next;}}','static int next=100;','new C();new C(); System.out.println(new C().id+" "+C.getNext()+" "+next);'],
inc:['class C{static int t=0;static void add(int n){t+=n;}}','static int t=0;\nstatic void add(int n){t-=n;}','add(3);C.add(4);t++; System.out.println(t+" "+C.t);'],
instVia:['class C{static int t=6;}','static int t=1;','C c=new C(); System.out.println(c.t+t);'],
};
for(const [k,[o,t,b]] of Object.entries(st))for(const [f,fn] of Object.entries(forms))raw(`st.${k}.${f}`,fn(o,t,f==='cmp'?b.replace('Main::dbl','x->dbl(x)'):b));
raw('st.twoNest','public class Main{static class A{static int n=1;static int f(){return n;}}static class B{static int n=2;static int f(){return n+A.n;}}static int n=3;public static void main(String[] a){System.out.println(A.f()+" "+B.f()+" "+n);}}');
raw('st.nestSeesOuter','public class Main{static int n=3;static int h(){return n*2;}static class A{int f(){return n+h();}}public static void main(String[] a){n++;System.out.println(new A().f());}}');
raw('st.nestShadow','public class Main{static int n=3;static class A{int n=8;int f(){return n+Main.n;}}public static void main(String[] a){System.out.println(new A().f());}}');
raw('st.nestBad','public class Main{static class A{static int q=3;}public static void main(String[] a){System.out.println(q);}}');
raw('st.mainInOther','class Util{static int add(int a,int b){return a+b;}}\npublic class Main{int add(int a){return a;}public static void main(String[] a){System.out.println(Util.add(1,2));}}');
raw('st.nonStatic','public class Main{int x=1;public static void main(String[] a){System.out.println(x);}}');raw('st.nonStaticM','public class Main{int f(){return 1;}public static void main(String[] a){System.out.println(f());}}');
raw('st.mathImport','import static java.lang.Math.*;\npublic class Main{static int abs(int x){return 99;}public static void main(String[] a){System.out.println(abs(-1)+" "+max(1,2)+" "+PI);}}');
// initialisation order; wrapped with A constructed twice
const or={
a:'static int x;static{x=5;}static int y=x+1;',b:'int x;{x=5;}int y=x+1;',c:'int y=2;{y=y*3;}int z=y+1;{y=z;}',d:'static int a=1;static{a=2;}static int b=a;static{b+=a;}',e:'{x=5;}int x=1;int y=x;',f:'{x=5;}int x;int y=x;',g:'static{s=5;}static int s=1;static int y=s;',h:'static{s=5;}static int s;static int y=s;',
i:'{int q=x;}int x=1;',j:'{y=this.x;}int x=1;int y;',k:'int y=x+1;int x=1;',l:'int y=f();int x=3;int f(){return x;}',m:'static int y=f();static int x=3;static int f(){return x;}',n:'static int y=f();static final int x=3;static int f(){return x;}',o:'final int x;Runnable r=()->IO.println(x);{x=5;}',p:'final int x=5;Runnable r=()->IO.println(x);{r.run();}int y;',q:'final int x;Runnable r;{x=5;r=()->IO.println(x);r.run();}',r:'static final int N;static int[] a=new int[2];static{N=a.length;}static int y=N;',s:'static final int N;static int y=N;static{N=1;}',t:'final int x;Supplier<Integer> s=()->this.x;{x=4;IO.println(s.get());}',u:'final int x;Supplier<Integer> s;A(){x=4;s=()->x;IO.println(s.get());}',v:'final int x;Supplier<Integer> s=new Supplier<>(){public Integer get(){return x;}};A(){x=4;IO.println(s.get());}',
w:'int x=1;A(){this(x0());IO.println("c1");}A(int k){IO.println(x+k);x=k;}static int x0(){return 7;}',x:'List<Integer> l=new ArrayList<>();{l.add(1);l.add(2);}int n=l.size();',y:'static Map<String,Integer> m=new TreeMap<>();static{m.put("a",1);}static int n=m.size();static{m.put("b",n);IO.println(m);}',z:'static int c=0;int id=++c;{IO.println("b"+id);}A(){IO.println("c"+id);}',aa:'final int x;final int y;{x=1;}{y=x+1;}int z=x+y;',ab:'final int x;{if(Math.abs(1)>0)x=1;else x=2;}int z=x;',ac:'final int x;{for(int i=0;i<1;i++)x=1;}',ad:'final int x=1;{x=2;}',ae:'int x=y=3;int y;',af:'int y;int x=y=3;',ag:'static int x=1/0;',ah:'static{IO.println("s");}{IO.println("i");}static int q=1;static{IO.println("s2");}A(){IO.println("c");}{IO.println("i2");}',
};
for(const [k,b] of Object.entries(or)){raw('or.'+k,`class A{${b}}\nvoid main(){ var a=new A(); new A(); for(var f:new Object[]{${[...new Set([...b.matchAll(/\bint ([xyznba])\b(?=[;=])/g)].map(m=>'a.'+m[1]))].join(',')}}) IO.println(f); }`);}
raw('or.super','class P{int a=1;{IO.println("Pi"+a);}P(){IO.println("Pc");go();}void go(){IO.println("Pgo");}}\nclass Q extends P{int b=2;{IO.println("Qi"+b);}Q(){IO.println("Qc"+b);}void go(){IO.println("Qgo"+b);}}\nvoid main(){new Q();}');
raw('or.superStatic','class P{static{IO.println("Ps");}}\nclass Q extends P{static{IO.println("Qs");}static int v=1;}\nvoid main(){IO.println("m");IO.println(Q.v);new P();}');
raw('or.lazy','class L{static{IO.println("L");}static int v=1;static final int K=2;}\nvoid main(){IO.println("m");IO.println(L.K);IO.println(L.v);}');
raw('or.main','public class Main{static int a=1;static{a+=2;System.out.println("s"+a);}static int b=a*2;static{System.out.println("b"+b);}int i=b;{i++;}Main(){System.out.println("i"+i);}public static void main(String[] x){System.out.println("m");new Main();}}');
raw('or.mainOther','class C{static{System.out.println("C");}static int n=5;}\npublic class Main{static int a=C.n+1;static{System.out.println("M"+a);}public static void main(String[] x){System.out.println("m"+a);}}');
raw('or.cmpTop','int a = 2;\nint b = a * 3;\nList<Integer> l = new ArrayList<>(List.of(a, b));\nint size() { return l.size(); }\nvoid main(){ a++; IO.println(a+" "+b+" "+l+size()); }');raw('or.cmpFwd','int b = a * 3;\nint a = 2;\nvoid main(){ IO.println(b); }');raw('or.cmpFn','int b = f();\nint a = 2;\nint f(){return a+1;}\nvoid main(){ IO.println(b+" "+a); }');
raw('or.single','class S{private static final S I=new S();static int c=3;int v;private S(){c++;v=c;}static S get(){return I;}}\nvoid main(){IO.println(S.get().v+" "+S.c);}');
raw('or.enum','enum E{A(1),B(2);static final Map<Integer,E> M=new HashMap<>();static{for(E e:values())M.put(e.v,e);}final int v;E(int v){this.v=v;}static E of(int v){return M.get(v);}}\nvoid main(){IO.println(E.of(2)+""+E.M.size());}');
raw('or.recStatic','record R(int x){static int made=0;static final R Z=new R(0);R{made++;}}\nvoid main(){new R(1);IO.println(R.made+" "+R.Z);}');
// overloads with wrapper results
const U='void f(int x){IO.println("int");}\nvoid f(Object o){IO.println("obj");}\nvoid g(long x){IO.println("long");}\nvoid g(Integer o){IO.println("Integer");}\nvoid h(double x){IO.println("double");}\nvoid s(char c){IO.println("char");}\nvoid s(int c){IO.println("int");}\nvoid s(String c){IO.println("str");}\n<T> T id(T t){return t;}\n';
const ex={optGet:'Optional.of(1).get()',max:'Collections.max(List.of(1,2))',list:'List.of(1).get(0)',id:'id(1)',plus:'id(1)+1',neg:'-id(1)',tern:'true?id(1):0',ternB:'true?id(1):id(2)',par:'(id(1))',cast:'(int)id(1)',cast2:'(Integer)1',iv:'id(1).intValue()',vo:'Integer.valueOf(1)',pi:'Integer.parseInt("1")',sum:'Stream.of(1).mapToInt(x->x).sum()',mapd:'Stream.of(1).map(x->x+1).findFirst().get()',ent:'Map.entry("a",1).getValue()',len:'"a".length()',sw:'switch(1){case 1->id(1);default->2;}'};
for(const [k,e] of Object.entries(ex))raw('wo.'+k,U+`void main(){ f(${e}); g(${e}); h(${e}); s(${e}); }`);
raw('wo.chr',U+"void main(){ s(Optional.of('a').get()); s(id('b')); s(\"abc\".charAt(0)); s(List.of('a').get(0)); }");raw('wo.sb',"void main(){ var b=new StringBuilder(); b.append(Collections.max(List.of('a','b'))).append(Optional.of(65).get()).append(Optional.of(1.5).get()); b.insert(0,Optional.of('x').get()); IO.println(b); System.out.println(Optional.of('c').get()); System.out.print(Collections.max(List.of(3))); System.out.println(String.valueOf(Optional.of('d').get())); }");raw('wo.math','void main(){ IO.println(Math.max(Collections.max(List.of(3)),2.5)); IO.println(Math.abs(Optional.of(-3L).get())); IO.println(Math.round(Optional.of(2.5).get())); }');raw('wo.rm','void main(){ var l=new ArrayList<>(List.of(3,0,1,2)); l.remove(Collections.max(l)); IO.println(l); l.remove((int)Collections.max(l)); IO.println(l); l.remove(Collections.min(l).intValue()); IO.println(l); }');
export default out;
