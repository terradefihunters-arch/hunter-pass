#!/usr/bin/env python3
"""Offline manual VDF proof generator. No wallet, RPC, oracle or signing.
Compile native helper first; see README. Reads on-chain challenge JSON and emits proof JSON.
"""
import base64, json, subprocess, sys
from pathlib import Path
from hashlib import sha256

def main():
    if len(sys.argv)!=2:
        raise SystemExit("Usage: python3 bot/manual/prove.py challenge.json > proof.json")
    challenge=json.loads(Path(sys.argv[1]).read_text())
    seed=base64.b64decode(challenge["seed"],validate=True)
    week=int(challenge["week"]); steps=int(challenge["steps"])
    if len(seed)!=32 or week<=0 or steps!=4294967296 or int(challenge["revealed"])<1:
        raise SystemExit("Invalid fixed long-delay challenge")
    binary=Path(__file__).resolve().parent/"hunter_vdf"
    print("Computing experimental VDF; this may take hours. No keys or funds used.",file=sys.stderr)
    lines=subprocess.check_output([str(binary),seed.hex(),str(steps)],text=True).splitlines()
    if len(lines)!=33 or any(len(x)!=512 for x in lines):
        raise SystemExit("Invalid native prover result")
    vals=[base64.b64encode(bytes.fromhex(x)).decode() for x in lines]
    print(json.dumps({"week":week,"seed":challenge["seed"],"steps":steps,"output":vals[0],"proof":vals[1:]},indent=2))
if __name__=="__main__": main()
