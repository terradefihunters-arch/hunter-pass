"""Hunter Pass VDF experiment only. NOT a production randomness or contract implementation.
Run: python3 hunter_vdf_probe.py
Pietrzak-style repeated-squaring proof; synthetic seed, no Terra gas measurement.
The RSA-2048 challenge modulus is used solely as an experimental fixture.
Production requires audited group/encoding/proof parameters and authenticated entropy.
Reference: https://eprint.iacr.org/2018/627
"""
from hashlib import sha256
from math import gcd
from time import perf_counter

N = int('25195908475657893494027183240048398571429282126204032027777137836043662020707595556264018525880784406918290641249515082189298559149176184502808489120072844992687392807287776735971418347270261896375014971824691165077613379859095700097330459748808428401797429100642458691817195118746121515172654632282216869987549182422433637259085141865462043576798423387184774447920739934236584823824281198163815010674810451660377306056201619676256133844143603833904414952634432190114657544454178424020924616515723350778707749817125772467962926386356373289912154831438167899885040445364023527381951378636564391212010397122822120720357')
T = 65536
WIDTH = 256

def enc(x):
    return x.to_bytes(WIDTH, 'big')

def square(x, steps):
    for _ in range(steps):
        x = x*x % N
    return x

def challenge(x, y, v, steps):
    return int.from_bytes(sha256(b'HunterPass/VDF/research/v1' + enc(N) + steps.to_bytes(8,'big') + enc(x)+enc(y)+enc(v)).digest()[:16], 'big')

def prove(x, y, steps):
    proof = []
    while steps > 1:
        v = square(x, steps//2)
        proof.append(v)
        r = challenge(x,y,v,steps)
        x = pow(x,r,N)*v % N
        y = pow(v,r,N)*y % N
        steps //= 2
    return proof

def verify(x,y,steps,proof):
    if steps != T or len(proof) != T.bit_length()-1:
        return False
    if any(not isinstance(v,int) or not 1 < v < N or gcd(v,N)!=1 for v in [x,y,*proof]):
        return False
    for v in proof:
        r = challenge(x,y,v,steps)
        x = pow(x,r,N)*v % N
        y = pow(v,r,N)*y % N
        steps //= 2
    return x*x % N == y

def seed(label):
    return pow(int.from_bytes(sha256(label).digest(),'big'),2,N)

def main():
    x = seed(b'Hunter Pass synthetic test week 1')
    a=perf_counter(); y=square(x,T); b=perf_counter()
    proof=prove(x,y,T); c=perf_counter()
    assert verify(x,y,T,proof); d=perf_counter()
    assert not verify(x,(y+1)%N,T,proof)
    assert not verify(seed(b'other week'),y,T,proof)
    altered=proof.copy(); altered[0]=(altered[0]+1)%N
    assert not verify(x,y,T,altered)
    assert not verify(x,y,T,proof[:-1])
    assert not verify(x,y,T//2,proof)
    assert not verify(x,y,T,[0]+proof[1:])
    print(f'7 checks passed; {T} squarings; output {WIDTH} bytes; proof {len(proof)*WIDTH} bytes')
    print(f'evaluation {b-a:.3f}s; proof {c-b:.3f}s; verification {d-c:.3f}s (local Python, NOT Terra gas)')
    print('output SHA256:',sha256(enc(y)).hexdigest())

if __name__=='__main__':
    main()
