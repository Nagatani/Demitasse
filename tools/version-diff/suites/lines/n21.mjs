const T=`import java.util.*;import java.util.function.*;
class G<T>{T v; G(T v){this.v=v;} T get(){return v;} void set(T x){v=x;} boolean same(T x){return v.equals(x);} static <Q> G<Q> of(Q q){return new G<>(q);}}
class SG<T> extends G<T>{SG(T v){super(v);} T twice(T x){set(x);return get();}}
class SS extends G<String>{SS(String v){super(v);}}
class SC extends G<CharSequence>{SC(CharSequence v){super(v);}}
class SN extends SG<Number>{SN(Number v){super(v);}}
class P2<A,B>{A a;B b;P2(A a,B b){this.a=a;this.b=b;} P2<B,A> swap(){return new P2<>(b,a);}}
record Rg<T>(T a){} record Rr(CharSequence cs,Number nu,Object ob,String st,Integer in){}
interface Box<T>{ String put(T x);} class BC implements Box<CharSequence>{public String put(CharSequence x){return "bc"+x;}} class BN implements Box<Number>{public String put(Number x){return "bn"+x;}}
CharSequence cs="hi"; Number nu=5; Object ob="ob"; Object oi=7; String st="st"; Integer in=9; Double du=2.5; Comparable<String> cm="cm"; List<Integer> li=new ArrayList<>(List.of(1)); StringBuilder sb=new StringBuilder("sb");
CharSequence[] ca={"u"}; Number[] na={3}; Object[] oa={"z"}; Rr rr=new Rr("rc",4,"ro","rs",6); boolean t=true;
CharSequence mc(){return "mc";} Number mn(){return 8;} Object mo(){return "mo";} String ms(){return "ms";}
String f(String x){return "S";} String f(CharSequence x){return "CS";} String f(Object x){return "O";} String f(Integer x){return "I";} String f(Number x){return "N";}
String g(CharSequence x){return "CS";} String g(Number x){return "N";}
String h(Object x){return "O";} String h(String x){return "S";} String h(int x){return "i";}
String k(Comparable<String> x){return "C";} String k(Object x){return "O";}
<T> String w(T a,G<T> b){return a+"/"+b.v;} String w2(G<CharSequence> x){return "G"+x.v;} String w3(G<? extends Number> x){return "W"+x.v;}
void main(){`;
const V=['cs','nu','ob','oi','st','in','du','cm','sb','ca[0]','na[0]','oa[0]','rr.cs()','rr.nu()','rr.ob()','mc()','mn()','mo()','ms()','"a"','1','2.5',"'c'",'null','li.get(0)','t?cs:null','t?cs:"a"','t?nu:in','this.cs','(cs)'];
const C=['String','CharSequence','Object','Number','Integer','Double','Comparable<String>','StringBuilder','int','double'];
const B=['String','CharSequence','Object','Number','Integer','Double'];
const pv=v=>/\?|^-/.test(v)?`(${v})`:v;
const g={a:[],b:[],c:[],d:[],e:[],x:[]};
for(const c of C)for(const v of V)g.a.push(`${c} q=(${c})${pv(v)}; OUT(q);`,...(['String','CharSequence','Number','Integer'].includes(c)?[`OUT((${c})${pv(v)}+"!");`]:[]));
for(const c of B)for(const v of V)for(const m of ['f','g','h','k'])if(m==='f'||V.indexOf(v)%3===m.charCodeAt(0)%3)g.b.push(`OUT(${m}((${c})${pv(v)}));`);
for(const v of V)for(const m of 'fghk')g.b.push(`OUT(${m}(${v}));`);
for(const c of B)for(const v of V)g.c.push(`OUT(new G<${c}>(${v}).get());`,`G<${c}> q=new G<>(${v}); OUT(q.v);`,`OUT(new SG<${c}>(${v}).same(q0()));`.replace('q0()',v),`Rg<${c}> q=new Rg<>(${v}); OUT(q.a());`);
for(const c of B)for(const v of V)g.d.push(`G<${c}> q=new G<>(null); q.set(${v}); OUT(q.get());`,`SG<${c}> q=new SG<>(null); OUT(q.twice(${v}));`,`List<${c}> q=new ArrayList<>(); q.add(${v}); OUT(q);`,`P2<${c},Integer> q=new P2<>(${v},1); OUT(q.swap().b);`,`Map<String,${c}> q=new HashMap<>(); q.put("k",${v}); OUT(q);`,`Function<${c},String> q=z->"<"+z+">"; OUT(q.apply(${v}));`);
for(const v of V)g.x.push(...['new SS(X).get()','new SC(X).get()','new SN(X).get()','new BC().put(X)','new BN().put(X)','w2(new G<>(X))','w3(new G<>(X))','w(X,new G<>("a"))','w(X,new G<CharSequence>("a"))','G.of(X).get()','G.<CharSequence>of(X).get()','G.<Number>of(X).get()','Optional.<CharSequence>of(X).get()','new SN(1).twice(X)','new Rg<Number>(X)'].map(e=>`OUT(${e.replace('X',v)});`));
const S=['"0"','"7"','"11"','"-11"','"+11"','"zz"','"ff"','"FF"','"80000000"','"ffffffff"','"-ff"','"9"','""','"+"','"-"','" 1"','"4294967295"','"4294967296"','"2147483648"','"-2147483648"','"ffffffffffffffff"','"10000000000000000"','(String)null'];
const ex=e=>`String r; try{ r=""+(${e}); }catch(RuntimeException z){ r=z.getClass().getSimpleName()+":"+z.getMessage(); } OUT(r);`;
for(const s of S)for(const r of ['2','8','10','16','36','1','37','0'])for(const m of ['Integer.parseInt','Integer.valueOf','Integer.parseUnsignedInt','Long.parseLong','Long.valueOf','Long.parseUnsignedLong','new java.math.BigInteger'])if(!(m.startsWith('new')&&(['1','37','0'].includes(r))))g.e.push(ex(`${m}(${s},${r})`));
for(const s of S)for(const m of ['Integer.parseInt','Long.parseLong','Integer.parseUnsignedInt','Long.parseUnsignedLong','Short.parseShort','Byte.parseByte'])g.e.push(ex(`${m}(${s})`));
g.k=[];const sets={few:'List.of(3,1,2)',many:'java.util.stream.IntStream.range(0,40).map(i->i*37%101).boxed().toList()',big:'java.util.stream.IntStream.range(0,30).map(i->i*65537).boxed().toList()'};
for(const [,l] of Object.entries(sets)){for(const c of ['HashSet','LinkedHashSet','TreeSet','ArrayList','LinkedList','ArrayDeque','PriorityQueue','Vector','Stack'])for(const op of ['OUT(n+""+n.getClass().getSimpleName());','n.add(500); n.add(64); m.add(7); OUT(m+"|"+n);','n.clear(); n.add(17); n.add(1); n.add(33); OUT(m.size()+"|"+n);','OUT(m.equals(n)+" "+(m==n)+n.size());','for(int i=0;i<30;i++) n.add(i*16); OUT(n);'])g.k.push(c==='Stack'?`var m=new Stack<Integer>(); m.addAll(${l}); var n=(Stack<Integer>)m.clone(); ${op}`:c==='PriorityQueue'?`var m=new PriorityQueue<Integer>(${l}); var n=new PriorityQueue<Integer>(m); ${op}`:`var m=new ${c}<Integer>(${l}); var n=(${c}<Integer>)m.clone(); ${op}`);
for(const c of ['HashMap','LinkedHashMap','TreeMap'])for(const op of ['OUT(n+n.getClass().getSimpleName());','n.put(500,1); n.put(64,2); m.remove(3); OUT(m+"|"+n);','for(int i=0;i<30;i++) n.put(i*16,i); OUT(n);','OUT(m.equals(n)+""+n.keySet()+n.values());'])g.k.push(`var m=new ${c}<Integer,Integer>(); for(int i:${l}) m.put(i,i); var n=(${c}<Integer,Integer>)m.clone(); ${op}`);}
g.k.push(...['Stack','ArrayDeque','LinkedList'].flatMap(c=>['push(5)','pop()','peek()'].map(o=>`var m=new ${c}<Integer>(); m.push(1); m.push(2); var n=(${c}<Integer>)m.clone(); OUT(${o.startsWith('push')?`(n.${o==='push(5)'?'add(5)':''})`:`n.${o}`}+""+m+n);`)),'Set<Integer> s=new HashSet<>(List.of(1,2)); var n=((HashSet<Integer>)s).clone(); OUT(n);','List<Integer> s=new ArrayList<>(List.of(1,2)); Object n=((ArrayList<Integer>)s).clone(); OUT(n);','Map<String,Integer> s=new HashMap<>(Map.of("a",1)); var n=((HashMap<String,Integer>)s).clone(); OUT(n);','Set<Integer> s=new TreeSet<>(List.of(1,2)); var n=(TreeSet<Integer>)((TreeSet<Integer>)s).clone(); OUT(n.first());','Deque<Integer> s=new ArrayDeque<>(List.of(1,2)); var n=((ArrayDeque<Integer>)s).clone(); n.push(0); OUT(n);','int[][] a={{1},{2}}; int[][] b=a.clone(); b[0][0]=9; b[1]=new int[]{5}; OUT(a[0][0]+""+a[1][0]);');
const out=[];const n0=process.env.PART?.split(',')??Object.keys(g);let tot=0;
for(const p of n0){const N=50;for(let q=0;q<g[p].length;q+=N){const l=T.split('\n');g[p].slice(q,q+N).forEach((s,i)=>{const k=p+(q+i);tot++;l.push(`/*${k}*/ try { ${s.replace(/OUT\((.*)\);$/s,(_,x)=>`IO.println("${k}\u00a6"+(${x}));`)} } catch(RuntimeException zz){ IO.println("${k}\u00a6EX "+zz.getClass().getSimpleName()); }`);});l.push('}');out.push([p+q,l.join('\n')]);}}
export default out;export{tot};
