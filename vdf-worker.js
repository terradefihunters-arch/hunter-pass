/* Experimental manual VDF worker. No wallet or network calls. */
const N=BigInt("25195908475657893494027183240048398571429282126204032027777137836043662020707595556264018525880784406918290641249515082189298559149176184502808489120072844992687392807287776735971418347270261896375014971824691165077613379859095700097330459748808428401797429100642458691817195118746121515172654632282216869987549182422433637259085141865462043576798423387184774447920739934236584823824281198163815010674810451660377306056201619676256133844143603833904414952634432190114657544454178424020924616515723350778707749817125772467962926386356373289912154831438167899885040445364023527381951378636564391212010397122822120720357");
const WIDTH=256, LONG=4294967296;
const encode=new TextEncoder();
function int(b){return BigInt("0x"+Array.from(b,x=>x.toString(16).padStart(2,"0")).join(""))}
function bytes(x,w){const s=x.toString(16).padStart(w*2,"0");if(s.length!==w*2)throw Error("Invalid integer");return Uint8Array.from(s.match(/../g),v=>parseInt(v,16))}
function concat(parts){const a=new Uint8Array(parts.reduce((n,p)=>n+p.length,0));let i=0;for(const p of parts){a.set(p,i);i+=p.length}return a}
function pow(x,r){let y=1n;while(r){if(r&1n)y=y*x%N;x=x*x%N;r>>=1n}return y}
function base64(x){return btoa(String.fromCharCode(...bytes(x,WIDTH)))}
async function prove(challenge,notify=()=>{},test=false){
 const seed=Uint8Array.from(atob(challenge.seed),c=>c.charCodeAt(0)),steps=Number(challenge.steps);
 if(seed.length!==32||steps!==(test?65536:LONG)||!Array.isArray(challenge.anchor?.blocks)||challenge.anchor.blocks.length!==5||!challenge.anchor.blocks.every(b=>typeof b.hash==="string"&&atob(b.hash).length===32))throw Error("Invalid challenge");
 let x=int(seed);x=x*x%N;if(x<=1n)throw Error("Invalid seed");
 let completed=0,last=0;const total=steps+steps/2-1;
 function square(x,n){for(let i=0;i<n;i++){x=x*x%N;if((i&65535)===65535){completed+=65536;const now=Date.now();if(now-last>2000){last=now;notify(Math.min(99,Math.floor(completed*100/total)))}}}completed+=n%65536;return x}
 let t=steps,v=square(x,t/2),y=square(v,t/2),output=base64(y),proof=[];
 while(t>1){
  proof.push(base64(v));
  const h=await crypto.subtle.digest("SHA-256",concat([encode.encode("HunterPass/VDF/research/v1"),bytes(N,WIDTH),bytes(BigInt(t),8),bytes(x,WIDTH),bytes(y,WIDTH),bytes(v,WIDTH)]));
  const r=int(new Uint8Array(h).slice(0,16));x=pow(x,r)*v%N;y=pow(v,r)*y%N;t/=2;
  if(t>1)v=square(x,t/2);
 }
 if(x*x%N!==y)throw Error("VDF verification failed locally");
 notify(100);return {week:challenge.week,seed:challenge.seed,steps,output,proof};
}
if(typeof self!=="undefined")self.onmessage=async e=>{try{const result=await prove(e.data,p=>self.postMessage({progress:p}));self.postMessage({result})}catch(err){self.postMessage({error:String(err?.message||err)})}};
if(typeof module!=="undefined")module.exports={prove};
