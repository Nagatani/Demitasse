// shared seeded generator
export const rng=s=>{let a=s>>>0;const r=()=>{a=(a+0x6D2B79F5)|0;let t=Math.imul(a^(a>>>15),1|a);t=(t+Math.imul(t^(t>>>7),61|t))^t;return((t^(t>>>14))>>>0)/4294967296;};const n=k=>Math.floor(r()*k);return{r,n,p:a=>a[n(a.length)],c:q=>r()<q};};
export const I='import java.util.*;\nimport java.util.function.*;\nimport java.util.stream.*;\n';
