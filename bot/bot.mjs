// Hunter Pass V2 — OFFLINE keeper planner, not a signing or broadcasting bot.
// No network, secrets, wallet, recipient, amount, bank send, vault or admin interface.
// Inputs are fictional readiness flags; real contract APIs are not implemented.
// Run: node bot/bot.mjs
// The production contract must enforce all scheduling, proof, accounting and authorization rules.
function plan(s){
  if(!s||Object.getPrototypeOf(s)!==Object.prototype)throw Error("Expected plain status object");
  const flags=["harvestDue","conversionDue","unstakeDue","drawDue","drawPending","beaconReady"];
  const keys=Object.keys(s);
  if(keys.length!==flags.length||!flags.every(k=>Object.hasOwn(s,k)&&typeof s[k]==="boolean"))throw Error("Invalid status schema");
  if(s.drawDue&&s.drawPending)throw Error("Conflicting draw state");
  if(s.beaconReady&&!s.drawPending)throw Error("Unexpected beacon readiness");
  // Return one action only. A future runner must re-query after each successful action.
  if(s.drawPending)return s.beaconReady?["relay_fixed_beacon"]:[]; 
  if(s.harvestDue)return ["collect_scheduled_rewards"];
  if(s.conversionDue)return ["convert_reserved_rewards"];
  if(s.drawDue)return ["start_scheduled_draw"];
  if(s.unstakeDue)return ["process_due_unstakes"];
  return [];
}
function selfTest(){
 const base={harvestDue:false,conversionDue:false,unstakeDue:false,drawDue:false,drawPending:false,beaconReady:false};
 let n=0;const check=(v,m)=>{if(!v)throw Error(m);n++};
 const eq=(x,y)=>JSON.stringify(x)===JSON.stringify(y);
 check(eq(plan(base),[]),"idle");
 for(const [flag,op] of [["harvestDue","collect_scheduled_rewards"],["conversionDue","convert_reserved_rewards"],["drawDue","start_scheduled_draw"],["unstakeDue","process_due_unstakes"]])check(eq(plan({...base,[flag]:true}),[op]),flag);
 check(eq(plan({...base,drawPending:true}),[]),"pending waits");
 check(eq(plan({...base,drawPending:true,beaconReady:true,unstakeDue:true}),["relay_fixed_beacon"]),"fixed beacon");
 check(eq(plan({...base,drawDue:true,harvestDue:true,conversionDue:true}),["collect_scheduled_rewards"]),"collect first");
 for(const bad of [null,{}, {...base,recipient:"evil"}, {...base,amount:1}, {...base,admin:true},{...base,harvestDue:"true"},{...base,drawPending:true,drawDue:true},{...base,beaconReady:true}]){
  let rejected=false;try{plan(bad)}catch{rejected=true}check(rejected,"must reject unexpected input");
 }
 return n;
}
export {plan,selfTest};
console.log("Offline keeper checks passed:",selfTest());
