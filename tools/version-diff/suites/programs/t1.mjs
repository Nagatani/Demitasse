const O='String q(Object o){return "Object:"+o;}\n',W='String q(char c){return "char:"+(int)c;}\nString q(Character c){return "Character:"+c;}\nString q(Object o){return "Object:"+o;}\n',L='String q(long c){return "long:"+c;}\nString q(Long c){return "Long:"+c;}\n';
const c=(n,top,b)=>[n,`import java.util.*;\n${top}\nvoid main(){\nboolean z=Integer.parseInt("1")==1; char c='x'; int i=3; long l=4; double d=2.5;\n${b}\n}`];
export default [
c('assign','','Character x=z?null:c; IO.println(x); Integer y=z?null:i; IO.println(y); Double w=z?d:null; IO.println(w); Long v=z?null:l; IO.println(v);'),
c('println','','IO.println(z?null:i); IO.println(z?c:null); IO.println(z?null:d);'),
c('sysout','','System.out.println(z?i:null); System.out.println((Object)(z?null:i));'),
c('objParam',O,'IO.println(q(z?null:c)); IO.println(q(z?i:null)); IO.println(q(z?null:l));'),
c('ovChar',W,'IO.println(q(z?c:null)); IO.println(q(z?null:c));'),
c('ovLong',L,'IO.println(q(z?l:null)); IO.println(q(z?null:l));'),
c('ovInt','String q(int c){return "int:"+c;}\nString q(Integer c){return "Integer:"+c;}','IO.println(q(z?i:null)); IO.println(q(z?null:i));'),
c('ret','Integer f(boolean b,int n){ return b?null:n; }\nDouble g(boolean b,double n){ return b?null:n; }','IO.println(f(z,1)); IO.println(f(!z,1)); IO.println(g(z,1));'),
c('coll','','List<Integer> a=new ArrayList<>(); a.add(z?null:i); a.add(z?i:null); IO.println(a); Map<String,Integer> m=new HashMap<>(); m.put("a",z?null:i); IO.println(m);'),
c('str','','IO.println("v="+(z?null:i)); String s=""+(z?c:null); IO.println(s); IO.println(String.valueOf(z?i:null));'),
c('var','','var x=z?null:i; IO.println(x); IO.println((z?null:i)==null);'),
c('sw','','int k=1; Integer x=switch(k){case 1->null; default->i;}; IO.println(x);'),
c('gen','<T> String q(T t){return "T:"+t;}','IO.println(q(z?null:i)); IO.println(q(z?c:null));'),
c('eq','','Byte B=1; Integer I=1; IO.println(B.equals(I));'),
];
