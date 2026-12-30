const c=(n,b,top='')=>[n,`import java.util.*;\n${top}\nvoid main(){\nboolean z=Integer.parseInt("1")==1;\n${b}\n}`];
export default [
c('num=str','Number v="s"; IO.println(v);'),c('num=obj','Object o=1; Number v=o; IO.println(v);'),c('num=char','Number v=\'a\'; IO.println(v);'),c('num=bool','Number v=true; IO.println(v);'),
c('cmp=obj','Object o=1; Comparable<?> v=o; IO.println(v);'),c('Byte==Int','Byte a=1; Integer b=1; IO.println(a==b);'),c('Int==Long','Integer a=1; Long b=1L; IO.println(a==b);'),
c('(Byte)int','int i=1; Byte b=(Byte) i; IO.println(b);'),c('(Short)Integer','Integer i=1; Short b=(Short) i; IO.println(b);'),c('(Integer)short','short i=1; Integer b=(Integer) i; IO.println(b);'),
c('(char)Number','Number n=1; char x=(char) n; IO.println(x);'),c('Num+=Str','Number n=1; n+="a"; IO.println(n);'),
c('inst int','int i=1; IO.println(i instanceof Integer);'),c('sw1L','Object o=1L; switch(o){ case 1L->IO.println(1); default->IO.println(2); }'),
c('do false&&','int y; int n=0; do{ n++; }while(false&&n<3); int x=y; IO.println(x);'),c('do false','int y; do{ IO.println(1); }while(false); IO.println(y);'),c('if false&&','int y; int n=0; if(false&&n<3){} IO.println(y);'),c('if false','int y; if(false){} IO.println(y);'),c('if false else','int y; if(false){ y=1; } else { IO.println(0); } IO.println(y);'),c('false&&y','int y; if(z){ boolean q=false&&z; IO.println(y); }'),c('ternfalse','int y; int q=false?1:2; IO.println(y);'),c('while true brk','int y; while(true){ if(z) break; y=1; } IO.println(y);'),
c('ovGenObj','f(1);','<T> void f(T a){ IO.println("T"); }\nvoid f(Object a){ IO.println("O"); }'),
c('ovDLong','f(Long.valueOf(8));','void f(Double a){ IO.println("D"); }\nvoid f(byte a){ IO.println("b"); }'),
c('ovDLong1','f(Long.valueOf(8));','void f(Double a){ IO.println("D"); }\nvoid f(int a){ IO.println("b"); }'),
c('ovDoubleInteger','f(Integer.valueOf(8));','void f(Double a){ IO.println("D"); }\nvoid f(String a){ IO.println("b"); }'),
c('ovVarBox','f(1,2);','void f(Long a){}\nvoid f(Object... a){ IO.println("O.."); }'),
c('ovVar1','Integer b=1; f(b);','void f(Long a){ IO.println("L"); }\nvoid f(Object... a){ IO.println("O.."); }'),
c('ovVarI','f(1);','void f(Long a){ IO.println("L"); }\nvoid f(int... a){ IO.println("i.."); }'),
c('sbRecover','IO.println(new String[]{"a"}.length);'),
];
