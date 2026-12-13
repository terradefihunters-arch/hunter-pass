// Build this entry locally with a reviewed, locked CosmJS toolchain.
// No external CDN, no mnemonic/private keys, and only two fixed transaction types.
import { SigningCosmWasmClient } from "@cosmjs/cosmwasm-stargate";
import { GasPrice } from "@cosmjs/stargate";
export async function openAdminSigner({rpc,signer,gasPrice}){
  return SigningCosmWasmClient.connectWithSigner(rpc,signer,{gasPrice:GasPrice.fromString(gasPrice)});
}
