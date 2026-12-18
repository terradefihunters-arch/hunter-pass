// Browser transaction layer for a reviewed Phoenix-1 deployment.
// This is source code, not a deployed signing bundle. No private keys.
// Enable only after the audited contracts and exact deployment are verified.
const RELEASE_ENABLED = false;
const CHAIN = "phoenix-1";
const AMP = "terra1ecgazyd0waaj3g7l9cmy5gulhxkps2gmxu9ghducvuypjq68mq2s5lvsct";
const FEE = "terra1crqergz7hcqmtf7fltz07q73th9skzmdq3rs9y";
const U128_MAX=(1n<<128n)-1n;
function requireValue(ok,message){if(!ok)throw Error(message)}
export function microAmount(value){
  requireValue(typeof value==="string"&&/^\d{1,39}(\.\d{1,6})?$/.test(value),"Enter a positive amount with at most six decimals.");
  const [whole,part=""]=value.split(".");
  const n=BigInt(whole)*1000000n+BigInt(part.padEnd(6,"0"));
  requireValue(n>0n&&n<=U128_MAX,"Amount out of range.");
  return n.toString();
}
function tokenId(id){requireValue(typeof id==="string"&&/^[1-9]\d{0,15}$/.test(id)&&Number.isSafeInteger(Number(id)),"Invalid NFT id.");return Number(id)}
function sortedNumbers(numbers){requireValue(Array.isArray(numbers)&&numbers.length===6&&new Set(numbers).size===6&&numbers.every(n=>Number.isInteger(n)&&n>=1&&n<=53),"Choose six different numbers from 1 to 53.");return [...numbers].sort((a,b)=>a-b)}
export function transactionMessage(kind,input,config){
  requireValue(config?.chainId===CHAIN&&config.ampToken===AMP&&/^terra1[023456789acdefghjklmnpqrstuvwxyz]{38}$/.test(config.feeRecipient||"")&&config.principal,"Incorrect deployment configuration.");
  switch(kind){
    case "mint":return {contract:config.principal,msg:{mint_pass:{numbers:sortedNumbers(input.numbers)}},funds:[{denom:"uluna",amount:"100000000"}]};
    case "burn":return {contract:config.principal,msg:{burn_pass:{token_id:tokenId(input.id)}},funds:[]};
    case "claim":return {contract:config.principal,msg:{claim_redemption:{token_id:tokenId(input.id)}},funds:[]};
    case "stakeDonation":return {contract:config.principal,msg:{donate_and_stake:{}},funds:[{denom:"uluna",amount:microAmount(input.amount)}]};
    case "jackpotDonation":return {contract:AMP,msg:{send:{contract:config.principal,amount:microAmount(input.amount),msg:"eyJkb25hdGVfamFja3BvdCI6e319"}},funds:[]};
    default:throw Error("Unsupported transaction.");
  }
}
// Dependencies injected from the reviewed locally-built browser bundle.
// No arbitrary message, target, recipient, or direct bank-transfer entrypoint.
export function makeTransactions({config,reader,keplr,connectSigner,gasPrice,rpc,confirmAction}){
  let busy=false;
  return {async submit(kind,input){
    requireValue(RELEASE_ENABLED,"Mainnet transaction release is disabled.");
    requireValue(!busy,"Another transaction is in progress.");
    busy=true;let client;
    try{
      requireValue(reader.configured()&&keplr&&typeof confirmAction==="function","Wallet or verified deployment missing.");
      requireValue(typeof rpc==="string"&&rpc.startsWith("https://")&&typeof gasPrice==="string"&&/^\d+(\.\d+)?uluna$/.test(gasPrice),"Invalid RPC or gas configuration.");
      const tx=transactionMessage(kind,input,config);
      await reader.publicData(); // verifies Phoenix-1, single contract, ampLUNA, fixed fee and terms
      requireValue(await confirmAction(kind,tx),"Transaction cancelled.");
      await keplr.enable(CHAIN);
      const signer=await keplr.getOfflineSignerAuto(CHAIN);
      const accounts=await signer.getAccounts();
      requireValue(accounts.length===1,"Expected one connected account.");
      const owner=accounts[0].address;
      requireValue((await keplr.getKey(CHAIN)).bech32Address===owner,"Wallet account changed.");
      client=await connectSigner(rpc,signer,gasPrice);
      requireValue(await client.getChainId()===CHAIN,"Wrong chain.");
      const result=await client.execute(owner,tx.contract,tx.msg,"auto",undefined,tx.funds);
      requireValue(typeof result.transactionHash==="string"&&/^[a-fA-F0-9]{64}$/.test(result.transactionHash),"Transaction result unavailable.");
      return result.transactionHash;
    }finally{if(client)client.disconnect();busy=false}
  }};
}
