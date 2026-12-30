import {rng,I} from '../fz.mjs';const out=[];
for(let k=0;k<1000;k++){const g=rng(k+40001);const form=g.p(['cls','cmp','nest']);const st=form==='nest'?'static ':'';const N=['a','b','c'];let id=0;
 const expr=(own,stat)=>g.p([()=>g.p(N),()=>g.p(N)+'+1',()=>g.p(N)+'()',()=>`P.${g.p(N)}`,()=>`Q.${g.p(N)}()`,()=>stat?'1':`this.${g.p(N)}`,()=>stat||own!=='Q'?'2':`super.${g.p(N)}()`,()=>stat||own!=='Q'?'3':`super.${g.p(N)}`,()=>`${++id}`,()=>`t("${own}${++id}")`])();
 const cls=(n)=>{let r='';for(const v of N){if(g.c(.6))r+=`  ${g.c(.45)?'static ':''}${g.c(.1)?'final ':''}int ${v}${g.c(.75)?`=${expr(n,false)}`:''};\n`;if(g.c(.3)){const s=g.c(.4);r+=`  ${s?'static ':''}{ ${g.p(N)}${g.p(['=','+='])}${expr(n,s)}; ${g.c(.3)?`t("${n}b${++id}");`:''} }\n`;}if(g.c(.6)){const s=g.c(.4);r+=`  ${g.c(.12)?'private ':''}${s?'static ':''}int ${v}(){ return ${g.p([()=>`${++id}`,()=>`t("${n}${v}")`,()=>g.p(N),()=>stfn(n,s)])()}; }\n`;}}
  if(g.c(.5))r+=`  ${n}(){ ${n==='Q'&&g.c(.3)?'super(); ':''}t("${n}c"); ${g.c(.5)?`${g.p(N)}+=${expr(n,false)};`:''} }\n`;return r;};
 const stfn=(n,s)=>g.p([`${g.p(N)}+10`,s?'5':`this.${g.p(N)}+20`,`P.${g.p(N)}`]);
 const T=form==='cls'||form==='nest'?'static ':'';
 const top=(g.c(.5)?`${T}int ${g.p(N)}=${100+k%7};\n`:'')+(g.c(.4)?`${T}int ${g.p(N)}(){ return 200; }\n`:'');
 const use=['new Q().a','new Q().b()','((P)new Q()).a','((P)new Q()).b()','p.c','p.c()','q.b','q.a()','Q.a','P.b','P.c()','a','b()','c'];let b='P p=new Q(); Q q=new Q(); System.out.println(LOG);\n';for(let q=0;q<2;q++)b+=`System.out.println(${g.p(use)});\n`;b+='System.out.println(LOG);';
 const P=`${st}class P{\n${cls('P')}}\n${st}class Q extends P{\n${cls('Q')}}\n`,log='static StringBuilder LOG=new StringBuilder();\n  static int t(String s){ LOG.append(s).append(\' \'); return s.length(); }\n';
 const code=form==='cls'?`class Lg{\n  ${log}}\n${P.replace(/\bt\(/g,'Lg.t(')}public class Main{\n${top}public static void main(String[] z){\n${b.replaceAll('LOG','Lg.LOG')}\n}\n}\n`:form==='nest'?`public class Main{\n${log}${P}${top}public static void main(String[] z){\n${b}\n}\n}\n`:`${log}${P}${top}void main(){\n${b}\n}\n`;
 let z=0;const mk=code.split('\n').map(l=>/^(  )?(static |private |final )*(int [abc]|\{|[PQ]\(\))/.test(l)?l+` /*c${k}_${++z}*/`:/^System/.test(l)?l.replace('println(',`println("c${k}_${++z}\u00a6"+`)+` /*c${k}_${z}*/`:l).join('\n');out.push([`c${k}.${form}`,I+mk]);}
export default out;
