import {rng,I} from '../fz.mjs';const out=[];
const V={int:['i','j','-7','3','0x1F','100000','Integer.MAX_VALUE','I'],long:['l','5L','-3L','L'],short:['s'],byte:['b','(byte)200'],char:['c',"'a'","'0'",'C'],double:['d','2.5','1e10','D','0.1'],float:['f','1.5f','0.1f'],boolean:['t','true','i>3','B'],String:['w','"x"','""','nul']};
const num=['int','long','short','byte','char','double','float'];
for(let k=0;k<900;k++){const g=rng(k+1);
 const at=t=>g.p(V[t]);
 const N=d=>{if(d<=0||g.c(.15))return at(g.p(num));switch(g.n(14)){case 0:case 1:case 2:case 3:return `(${N(d-1)}${g.p(['+','-','*','+','*'])}${N(d-1)})`;case 4:return `(${N(d-1)}${g.p(['/','%'])}${g.p(['3','2L','2.0','7','s'])})`;case 5:return `(${g.p(num)})(${N(d-1)})`;case 6:return `(${Z(d-1)}${g.p(['&','|','^'])}${Z(d-1)})`;case 7:return `(${Z(d-1)}${g.p(['<<','>>','>>>'])}${g.p(['2','33','i','l','c'])})`;case 8:return `(${Bo(d-1)}?${N(d-1)}:${N(d-1)})`;case 9:return `${g.p(['-','+','~'].slice(0,2))}(${N(d-1)})`;case 10:return `Math.${g.p(['max','min'])}(${N(d-1)},${N(d-1)})`;case 11:return `Math.abs(${N(d-1)})`;case 12:return `~(${Z(d-1)})`;default:return g.p(['i++','--j','s++','c++','b--','l++','++I','i+=2.7','s+=1','c+=1','b*=3','l-=1.5','j<<=2','d/=2','i^=j','L++']);}};
 const Z=d=>d<=0?at(g.p(['int','long','short','byte','char'])):g.c(.5)?`(${g.p(['int','long','char','byte','short'])})(${N(d-1)})`:Z(d-1);
 const Bo=d=>{if(d<=0)return at('boolean');switch(g.n(6)){case 0:case 1:case 2:return `(${N(d-1)}${g.p(['<','>','<=','>=','==','!='])}${N(d-1)})`;case 3:return `(${Bo(d-1)}${g.p(['&&','||','^','&','|'])}${Bo(d-1)})`;case 4:return `!${Bo(d-1)}`;default:return `(${g.p(['w','"x"'])}.equals(${St(d-1)}))`;}};
 const St=d=>d<=0?at('String'):`(${g.c(.5)?St(d-1)+'+'+g.p([N,Bo,St])(d-1):g.p([N,Bo])(d-1)+'+'+St(d-1)})`;
 let b='int i=5,j=-3; long l=1L<<40; short s=300; byte b=-100; char c=\'z\'; double d=3.75; float f=2.25f; boolean t=true; String w="w",nul=null; Integer I=1000; Long L=77L; Double D=0.5; Character C=\'q\'; Boolean B=false;\n';
 const E=[N,N,N,Bo,St];for(let q=0;q<10;q++)b+=`try{ System.out.println(${g.p(E)(3)}); }catch(ArithmeticException e){ System.out.println(e.getMessage()); }\n`;
 b+='System.out.println(i+" "+j+" "+l+" "+s+" "+b+" "+(int)c+" "+d+" "+f+" "+I+" "+L);\n';out.push(['x'+k,I+'void main(){\n'+b+'}\n']);}
export default out;
