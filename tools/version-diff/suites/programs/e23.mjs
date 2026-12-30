// enum / static initialization order: whole programs, generated as declarations × first use × where
const P=[];const add=(n,c,i='')=>P.push([n,c,i]);
const I='import java.util.*;import java.util.function.*;import java.util.stream.*;\n';
const E={
 ctor:`enum E { A(1), B(2); final int v; E(int v){ this.v=v; IO.println("ctor "+name()+v); } static int cnt(){ return values().length; } int get(){ return v; } }`,
 stat:`enum E { A, B; static int n=init(); static int init(){ IO.println("static init"); return 7; } static { IO.println("block "+A+B); } static int cnt(){ return n; } int get(){ return ordinal(); } }`,
 body:`enum E { A { int get(){ return 10; } }, B { int get(){ return 20; } }; E(){ IO.println("new "+ordinal()); } abstract int get(); static int cnt(){ return 2; } }`,
 map:`enum E { A("a"), B("b"); static final Map<String,E> M=new HashMap<>(); static { for(E e:values()) M.put(e.s,e); IO.println("map "+M.size()); } final String s; E(String s){ this.s=s; } static int cnt(){ return M.size(); } int get(){ return s.length(); } }`,
 iface:`interface Op{ int get(); } enum E implements Op { A(()->3), B(()->4); final Supplier<Integer> f; E(Supplier<Integer> f){ this.f=f; IO.println("E"+f.get()); } public int get(){ return f.get(); } static int cnt(){ return 5; } }`,
 cst:`enum E { A, B; static final int K=42; static final String S="k"; static { IO.println("init E"); } static int cnt(){ return K; } int get(){ return K; } }`,
 plain:`enum E { A, B; int get(){ return ordinal(); } static int cnt(){ return 2; } }`,
 lateB:`enum E { A(F.X), B(F.Y); final F f; E(F f){ this.f=f; IO.println("E:"+name()+f); } int get(){ return f.ordinal(); } static int cnt(){ return 1; } } enum F { X, Y; F(){ IO.println("F:"+name()); } }`,
};
const U={
 a:'IO.println(E.A);',get:'IO.println(E.B.get());',vals:'for(E e:E.values()) IO.println(e+" "+e.get());',cnt:'IO.println(E.cnt());',valueOf:'IO.println(E.valueOf("B").compareTo(E.A));',
 bad:'try{ E.valueOf("Z"); }catch(IllegalArgumentException e){ IO.println(e.getMessage()); }',nul:'E e=null; IO.println(e==null); IO.println(e);',decl:'E[] a=new E[2]; IO.println(a.length+" "+a[0]); a[0]=E.A; IO.println(a[0]);',
 sw:'E e=E.B; switch(e){ case A -> IO.println("a"); case B -> IO.println("b"); }',swe:'E e=E.A; int r=switch(e){ case A -> 1; case B -> 2; }; IO.println(r);',swo:'E e=E.A; switch(e){ case A: IO.println("old a"); case B: IO.println("old b"); break; }',
 em:'EnumMap<E,Integer> m=new EnumMap<>(E.class); IO.println("made"); m.put(E.B,1); m.put(E.A,2); IO.println(m);',es:'IO.println(EnumSet.allOf(E.class)); IO.println(EnumSet.of(E.B).contains(E.A));',hm:'Map<E,String> m=new TreeMap<>(); m.put(E.B,"x"); m.put(E.A,"y"); IO.println(m);',
 str:'IO.println(Arrays.stream(E.values()).map(E::name).collect(Collectors.joining(",")));',lam:'Supplier<E> s=()->E.A; IO.println("before"); IO.println(s.get());',mref:'Function<String,E> f=E::valueOf; IO.println("before"); IO.println(f.apply("A"));',
 inst:'Object o="x"; IO.println(o instanceof E); IO.println(E.A instanceof Object);',cond:'if(E.A==E.B) IO.println("same"); else IO.println("diff");',list:'List<E> l=new ArrayList<>(List.of(E.values())); Collections.reverse(l); IO.println(l);',par:'use(null); use(E.A);',ord:'IO.println(E.B.ordinal()+E.B.name()+E.B.hashCode()*0);',cls:'IO.println(E.A.getClass()==E.class); IO.println(E.B.getDeclaringClass()==E.class);',
};
for(const [e,ed] of Object.entries(E))for(const [u,ub] of Object.entries(U)){const use='void use(E e){ IO.println("use "+e); }';
 add(`m.${e}.${u}`,`${I}${ed}\n${use}\nvoid main(){\n IO.println("start");\n ${ub}\n IO.println("end");\n ${ub.replace(/\b(E e|int r|E\[\] a|List<E> l|Supplier<E> s|Function<String,E> f|Object o|EnumMap<E,Integer> m|Map<E,String> m)=/g,m=>m)==='x'?'':'{ IO.println(E.A); }'}\n}\n`);
 add(`c.${e}.${u}`,`${I}${ed}\npublic class Main {\n static void use(E e){ IO.println("use "+e); }\n static class In { static { IO.println("In"); } static void go(){ ${ub} } }\n public static void main(String[] args){\n System.out.println("start");\n In.go();\n System.out.println("end");\n }\n}\n`);
 add(`n.${e}.${u}`,`${I}public class Main {\n ${ed.replace(/\} (enum|interface) /g,'}\n $1 ')}\n static void use(E e){ IO.println("use "+e); }\n public static void main(String[] args){\n System.out.println("start");\n ${ub}\n System.out.println("end");\n }\n}\n`);
}
const Fd={a:'E.A',b:'E.valueOf("B")',arr:'E.values()',n:'E.cnt()',g:'E.A.get()',l:'List.of(E.values())',m:'new EnumMap<E,Integer>(E.class)',t:'true?E.A:E.B',sw:'switch(E.B){ case A -> 1; case B -> 2; }',lam:'(Supplier<E>)()->E.B'};
const Ft={a:'E',b:'E',arr:'E[]',n:'int',g:'int',l:'List<E>',m:'Map<E,Integer>',t:'E',sw:'int',lam:'Supplier<E>'};const Fs={arr:'IO.println(q.length);',lam:'IO.println(q.get());',m:'q.put(E.A,1); IO.println(q);'};
for(const [e,ed] of Object.entries(E))for(const f of Object.keys(Fd))for(const mod of ['static ','','static final ','final '])for(const late of [0,1]){const d=`${mod}${Ft[f]} q=${Fd[f]};`;const s=Fs[f]??'IO.println(q);';
 add(`fm.${e}.${f}.${mod.trim()}.${late}`,`${I}${late?d+'\n'+ed:ed+'\n'+d}\nvoid main(){\n IO.println("start"); ${s} IO.println(E.B);\n}\n`);
 add(`fc.${e}.${f}.${mod.trim()}.${late}`,`${I}class H { ${late?d+' ':''}static int z=pz(); static int pz(){ IO.println("H static"); return 1; } H(){ IO.println("H new"); } ${late?'':d} void s(){ ${s} } }\n${ed}\npublic class Main { public static void main(String[] a){ System.out.println("start"); H h=new H(); h.s(); new H().s(); System.out.println(E.A); } }\n`);
}
// failures in initializers, cycles, exceptions, main-class statics
const X=[
 ['ex.ctor','enum E { A(0); E(int d){ IO.println(1/d); } }\nvoid main(){ IO.println("s");\n try{ IO.println(E.A);\n }catch(ExceptionInInitializerError e){ IO.println("EIIE "+e.getCause()); }\n try{ IO.println(E.A);\n }catch(NoClassDefFoundError e){ IO.println("NCDFE"); }\n}'],
 ['ex.ctor2','enum E { A(0); E(int d){\n IO.println(1/d); } }\nvoid main(){ IO.println("s");\n IO.println(E.A);\n}'],
 ['ex.catchArith','enum E { A(0); E(int d){ IO.println(1/d); } }\nvoid main(){ try{ IO.println(E.A); }catch(ArithmeticException e){ IO.println("AE"); }catch(Throwable t){ IO.println(t.getClass().getSimpleName()); } }'],
 ['ex.static','enum E { A; static { Object o=null; o.toString(); } }\nvoid main(){ try{ IO.println(E.A); }catch(Error e){ IO.println(e.getClass().getName()); } }'],
 ['ex.class','class K { static int v=Integer.parseInt("x"); }\nvoid main(){ try{ IO.println(K.v); }catch(ExceptionInInitializerError e){ IO.println(e.getCause().getMessage()); } }'],
 ['cy.1','enum A2 { X(B2.Y); Object o; A2(Object o){ this.o=o; } } enum B2 { Y(A2.X); Object o; B2(Object o){ this.o=o; } }\nvoid main(){ IO.println(A2.X.o); IO.println(B2.Y.o); }'],
 ['cy.2','enum A2 { X(B2.Y); Object o; A2(Object o){ this.o=o; } } enum B2 { Y(A2.X); Object o; B2(Object o){ this.o=o; } }\nvoid main(){ IO.println(B2.Y.o); IO.println(A2.X.o); }'],
 ['cy.main','static int c=0; enum E { A,B; final int id; E(){ id=++c; } }\nvoid main(){ c=10; IO.println(E.A.id+" "+E.B.id+" "+c); }'],
 ['cy.main2','static List<String> log=new ArrayList<>(); enum E { A,B; E(){ log.add(name()); } }\nvoid main(){ IO.println(log); IO.println(E.B); IO.println(log); }'],
 ['cy.main3','static int k=E.B.w; static int m=5; enum E { A,B; int w=m; }\nvoid main(){ IO.println(k+" "+m+" "+E.A.w); }'],
 ['next','enum D { N,E,S,W; private static final D[] V=values(); D next(){ return V[(ordinal()+1)%V.length]; } static D of(int i){ return V[i]; } }\nstatic D cur=D.W;\nvoid main(){ cur=cur.next(); IO.println(cur); IO.println(D.of(2).next()); }'],
 ['opp','enum D { N,S; D opp; static { N.opp=S; S.opp=N; } }\nvoid main(){ IO.println(D.N.opp+" "+D.S.opp.opp); }'],
 ['planet','enum Planet { MERCURY(3.303e+23,2.4397e6), EARTH(5.976e+24,6.37814e6); private final double mass,radius; Planet(double m,double r){ mass=m; radius=r; } static final double G=6.67300E-11; double g(){ return G*mass/(radius*radius); } }\nvoid main(){ for(Planet p:Planet.values()) System.out.printf("%s %.3f%n",p,p.g()); }'],
 ['op','enum Op { ADD("+",(a,b)->a+b), MUL("*",(a,b)->a*b); final String s; final IntBinaryOperator f; Op(String s,IntBinaryOperator f){ this.s=s; this.f=f; } int ap(int a,int b){ return f.applyAsInt(a,b); } static Optional<Op> of(String s){ return Arrays.stream(values()).filter(o->o.s.equals(s)).findFirst(); } }\nstatic Op o=Op.ADD; static Map<String,Op> M=new LinkedHashMap<>(); static { for(Op p:Op.values()) M.put(p.s,p); }\nvoid main(){ IO.println(o.ap(2,3)+" "+M+" "+Op.of("*").get().ap(4,5)+Op.of("?")); }'],
 ['sing','enum S { INSTANCE; private int n; int inc(){ return ++n; } }\nvoid main(){ S.INSTANCE.inc(); IO.println(S.INSTANCE.inc()); }'],
 ['rec','record R(E e,int n){ static final R Z=new R(E.A,0); } enum E { A,B; E(){ IO.println("e"); } }\nvoid main(){ IO.println("s"); IO.println(new R(E.B,2)); IO.println(R.Z); IO.println(new R(E.A,0).equals(R.Z)); }'],
 ['iface','interface C { E D=E.A; int K=pr(); static int pr(){ IO.println("C"); return 3; } } enum E { A; static { IO.println("E"); } }\nvoid main(){ IO.println("s"); IO.println(C.D); IO.println(C.K); }'],
 ['cst','class Z { static final int K=1; static final Integer J=2; static { IO.println("Z"); } }\nvoid main(){ IO.println(Z.K); IO.println("m"); IO.println(Z.J); }'],
 ['cstE','enum E { A; static final int K=1; static final String S="a"+K; static final Integer J=2; static { IO.println("E"); } }\nvoid main(){ IO.println(E.K+E.S); IO.println("m"); IO.println(E.J); }'],
 ['super','class P { static { IO.println("P"); } static E e=E.A; } class Q extends P { static { IO.println("Q"); } } enum E { A; E(){ IO.println("E"); } }\nvoid main(){ IO.println("s"); new Q(); IO.println(Q.e); }'],
 ['superst','class P { static { IO.println("P"); } static E e=E.A; } class Q extends P { static { IO.println("Q"); } } enum E { A; E(){ IO.println("E"); } }\nvoid main(){ IO.println("s"); IO.println(Q.e); new Q(); }'],
 ['thr','enum E { A,B; E(){ IO.println(name()); } }\nvoid main() throws Exception { Thread t=new Thread(()->IO.println(E.B)); t.start(); t.join(); IO.println("e"+E.A); }'],
 ['loop','enum E { A,B; static int c; { c2(); } static int n; static void c2(){ n++; } }\nvoid main(){ for(int i=0;i<3;i++) IO.println(E.values()[i%2]+""+E.n+E.c); }'],
 ['illegalstat','enum E { A; static int c; E(){ c++; } }\nvoid main(){ IO.println(E.c); }'],
 ['cast','enum E { A,B; static { IO.println("i"); } }\nvoid main(){ Object o=null; E e=(E)o; IO.println("n"+e); o=E.B; IO.println((E)o); }'],
 ['generic','enum E { A,B; E(){ IO.println("i"+ordinal()); } } class Bx<T extends Enum<T>>{ T t; Bx(T t){ this.t=t; } int o(){ return t.ordinal(); } }\nvoid main(){ Bx<E> b; IO.println("s"); b=new Bx<>(E.B); IO.println(b.o()); }'],
 ['state','enum St { IDLE { St next(char c){ return c==\'s\'?RUN:this; } }, RUN { St next(char c){ return c==\'x\'?IDLE:this; } }; abstract St next(char c); }\nstatic St st=St.IDLE;\nvoid main(){ for(char c:"asbxs".toCharArray()){ st=st.next(c); IO.print(st+" "); } IO.println(); }'],
 ['card','enum Suit { S,H } enum Rank { A(1),K(13); final int p; Rank(int p){ this.p=p; } } record Card(Suit s,Rank r){} class Deck { private final List<Card> c=new ArrayList<>(); static final int SIZE=Suit.values().length*Rank.values().length; Deck(){ for(Suit s:Suit.values()) for(Rank r:Rank.values()) c.add(new Card(s,r)); } int sum(){ return c.stream().mapToInt(x->x.r().p).sum(); } }\nvoid main(){ IO.println(new Deck().sum()+" "+Deck.SIZE+new Deck().c); }'],
];
for(const [n,c] of X){add('x.'+n,I+c+'\n');}
export default P;
