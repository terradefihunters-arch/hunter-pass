const assert=require('node:assert/strict'),fs=require('node:fs');
require('./chain-read.js');
const source=fs.readFileSync('manual-draw.js','utf8');
const elements={},getElementById=id=>elements[id]??={click(){}};
const sends=[],address='demo',hash='a'.repeat(64);
let approve=true;
const chain={...HunterChain,DEPLOYMENT:{...HunterChain.DEPLOYMENT,principal:'mock',feeRecipient:'terra1crqergz7hcqmtf7fltz07q73th9skzmdq3rs9y'},terraAddress:()=>true,makeReader:()=>({publicData:async()=>({})})};
const mock={HunterChain:chain,fetch(){},confirm:()=>approve,keplr:{enable(){},getKey:()=>({bech32Address:address}),getOfflineSignerAuto:()=>({getAccounts:()=>[{address}]})}};
const client={getChainId:()=>'phoenix-1',getContract:()=>({codeId:1}),getCodeDetails:()=>({checksum:hash}),disconnect(){},execute(...args){sends.push(args);return {transactionHash:hash}}};
function setup(src){
 new Function('window','document','clientMock',src)(mock,{getElementById},client);
 mock.HunterManualDraw.mount()
}
const submit=()=>elements['donate-stake'].onsubmit({preventDefault(){}});
(async()=>{
setup(source);assert(elements['stake-submit'].disabled);await submit();assert.equal(sends.length,0);
setup(source.replace(/const RELEASE=.*/, 'const RELEASE={enabled:true,rpc:"https://example.invalid",gasPrice:"1uluna",codeId:1,checksum:"'+hash+'"};').replace('await import("./frontend/admin-signer.bundle.js")','{openAdminSigner:()=>clientMock}'));
elements['stake-amount'].value='12.345678';
approve=false;await submit();assert.equal(sends.length,0);
approve=true;await Promise.all([submit(),submit()]);
assert.equal(sends.length,1,elements['stake-status'].textContent);
assert.deepEqual(sends[0],[address,'mock',{donate_and_stake:{}},'auto',undefined,[{denom:'uluna',amount:'12345678'}]]);
for(const val of ['0','0.0000001','-1','1e2']){elements['stake-amount'].value=val;await submit()}
assert.equal(sends.length,1);console.log('Passed: release lock, cancel, single submission, denomination, invalid inputs')
})();
