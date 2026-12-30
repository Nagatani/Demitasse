const I='import java.io.*;\nimport java.nio.charset.*;\nimport java.util.*;\n';
const c=(n,b,s='',t='')=>[n,I+t+'void main() throws Exception {\n'+b+'\n}',s];
const N='1\n2\n3\n';
export default [
c('twoScanners','int a=new Scanner(System.in).nextInt(); int b=new Scanner(System.in).nextInt(); IO.println(a+b);',N),
c('scannerInMethod','IO.println(rd()+rd());',N,'static int rd(){ Scanner s=new Scanner(System.in); return s.nextInt(); }\n'),
c('scannerInLoop','int t=0; for(int i=0;i<3;i++){ Scanner s=new Scanner(System.in); t+=s.nextInt(); } IO.println(t);',N),
c('twoBr','BufferedReader a=new BufferedReader(new InputStreamReader(System.in)); BufferedReader b=new BufferedReader(new InputStreamReader(System.in)); IO.println(a.readLine()+b.readLine());',N),
c('brThenSc','BufferedReader a=new BufferedReader(new InputStreamReader(System.in)); IO.println(a.readLine()); IO.println(new Scanner(System.in).hasNextInt());',N),
c('scThenIO','Scanner s=new Scanner(System.in); IO.println(s.nextInt()); IO.println(IO.readln());',N),
c('ioThenSc','IO.println(IO.readln()); Scanner s=new Scanner(System.in); IO.println(s.hasNextInt());',N),
c('scUnused','Scanner u=new Scanner(System.in); Scanner s=new Scanner(System.in); IO.println(s.nextInt());',N),
c('scClosed','Scanner s=new Scanner(System.in); IO.println(s.nextInt()); s.close(); Scanner t=new Scanner(System.in); IO.println(t.nextInt());',N),
c('sysReadThenSc','IO.println(System.in.read()); IO.println(new Scanner(System.in).nextInt());',N),
c('csLatin','IO.println(Arrays.toString("é?あ".getBytes(StandardCharsets.ISO_8859_1))+Arrays.toString("あ".getBytes(StandardCharsets.UTF_16))+Arrays.toString("あ".getBytes(StandardCharsets.US_ASCII)));'),
c('csName','IO.println("あ".getBytes("Shift_JIS").length+" "+"あ".getBytes("MS932").length+" "+"あ".getBytes("EUC-JP").length+" "+"あ".getBytes("ISO-8859-1").length);'),
c('csForBad','IO.println(Charset.forName("NOPE"));'),
c('csSjis','IO.println(Charset.forName("Shift_JIS").name());'),
c('newStrSjis','IO.println(new String(new byte[]{(byte)0x82,(byte)0xa0},"Shift_JIS"));'),
c('psWriteLost','System.out.write(66);'),
];
