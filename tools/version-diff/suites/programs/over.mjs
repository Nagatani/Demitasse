import {rng,I} from '../fz.mjs';const out=[];
const P=['int','long','double','float','char','byte','short','boolean','Integer','Long','Double','Character','Object','String','Number','Comparable<?>','CharSequence','int...','Object...','Integer...','List<Integer>','Collection<?>','int[]','Object[]','T','A','B','K'];
const A=['1','2L','3.0','4f',"'c'",'(byte)5','(short)6','true','Integer.valueOf(7)','Long.valueOf(8)','"s"','null','new int[]{1,2}','new Integer[]{1}','new String[]{"q"}','List.of(1)','new ArrayList<Integer>()','new A()','new B()','(A)new B()','K.X','id(9)','id("z")','id(\'c\')','(Object)1','(Integer)null','new StringBuilder("sb")','i+1','c','c+1','by','sh','bx','by+sh','c++','by+=1','true?1:2L',"true?1:'a'",'false?bx:null','','1,2','"a","b"','1,2L','bx,1','null,null',"'c',1",'1.0,2','id(1),2'];
for(let k=0;k<1000;k++){const g=rng(k+20001);const two=g.c(.25),ctor=g.c(.15);const S=new Set();const c=2+g.n(4);while(S.size<c)S.add(two?`${g.p(P.filter(x=>!x.includes('...')))}|${g.p(P)}`:g.p(P));
 const sig=[...S].map(s=>{const ps=s.split('|');const gen=ps.includes('T')?'<T> ':'';return `${gen}${ctor?'W':'void f'}(${ps.map((p,q)=>p+' p'+q).join(',')}){ IO.println("${s}"); }`;});
 const args=A.filter(a=>two?a.includes(',')||a==='':!/^[^(]*,/.test(a)||/^new|^List/.test(a));
 out.push(['o'+k,I+`class A{}\nclass B extends A{}\nenum K{X}\n<T> T id(T t){return t;}\n${ctor?`class W{\n${sig.join('\n')}\n}`:sig.join('\n')}\nvoid main(){ int i=1; char c='c'; byte by=1; short sh=2; Integer bx=5;\n${ctor?'new W':'f'}(${g.p(args)});\n}\n`]);}
export default out;
