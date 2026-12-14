"""Standalone research only. No production cryptography, keys, funds or STARK."""
from hashlib import sha512
from time import perf_counter
from decimal import Decimal

COMMIT_END = 0
REVEAL_END = 900
WEEK = 1
CONTEXT = b'HunterPass/research/commit-reveal/v1|local|probe|'+WEEK.to_bytes(8,'big')

def h(*parts):
    d=sha512()
    for p in parts:
        d.update(len(p).to_bytes(4,'big')); d.update(p)
    return d.digest()

def commitment(who, secret):
    assert len(secret)==64
    return h(CONTEXT,b'commit',who.encode(),secret)

class Draw:
    def __init__(self):
        self.commits={}; self.reveals={}; self.done=False; self.paid=Decimal(0)
    def commit(self, now, who, c):
        if now>=COMMIT_END or who in self.commits or len(c)!=64: raise ValueError('invalid commit')
        self.commits[who]=c
    def reveal(self,now,who,secret):
        if not COMMIT_END<=now<REVEAL_END or who in self.reveals or len(secret)!=64 or self.commits.get(who)!=commitment(who,secret): raise ValueError('invalid reveal')
        self.reveals[who]=secret
    def seed(self,now):
        if now<REVEAL_END: raise ValueError('too early')
        if not self.reveals: return None
        return h(CONTEXT,b'seed',len(self.reveals).to_bytes(8,'big'),*(h(who.encode(),self.reveals[who]) for who in sorted(self.reveals)))
    def settle_for_test(self,now,steps,output,fee_share,bounty_cap):
        # Recomputes the entire chain: deliberately not a succinct proof.
        # Budget expressed in the SAME token as fee_share, never principal/jackpot.
        if self.done or fee_share<0 or bounty_cap<0: raise ValueError('invalid settlement')
        seed=self.seed(now)
        if seed is None or chain(seed,steps)!=output: raise ValueError('invalid output')
        self.done=True; self.paid=min(fee_share,bounty_cap)
        return self.paid

def chain(seed,n):
    x=seed
    for _ in range(n): x=sha512(x).digest()
    return x

def six(output):
    result=set(); counter=0
    while len(result)<6:
        for b in h(CONTEXT,b'numbers',output,counter.to_bytes(8,'big')):
            if b>=212: continue
            result.add(b%53+1)
            if len(result)==6: break
        counter+=1
    return sorted(result)

def fail(fn):
    try: fn()
    except ValueError: return
    raise AssertionError('invalid action accepted')

def fixture(order):
    # Synthetic, public test secrets, NEVER use these for a real draw.
    secrets={p:sha512(('public fixture '+p).encode()).digest() for p in 'ABCD'}
    d=Draw()
    for p,s in secrets.items(): d.commit(-1,p,commitment(p,s))
    fail(lambda:d.commit(-1,'A',commitment('A',secrets['A'])))
    fail(lambda:d.commit(0,'E',bytes(64)))
    fail(lambda:d.reveal(-1,'A',secrets['A']))
    fail(lambda:d.reveal(1,'A',bytes(64)))
    fail(lambda:d.reveal(900,'A',secrets['A']))
    fail(lambda:d.seed(899))
    for p in order: d.reveal(2,p,secrets[p])
    if order: fail(lambda:d.reveal(3,order[0],secrets[order[0]]))
    return d

if __name__=='__main__':
    n=200_000; a=fixture('ABCD'); b=fixture('DCBA'); c=fixture('ABC'); empty=fixture('')
    seed=a.seed(900); assert seed==b.seed(900) and seed!=c.seed(900) and empty.seed(900) is None
    out=chain(seed,n); other=chain(c.seed(900),n)
    assert out!=other
    fail(lambda:a.settle_for_test(900,n,bytes(64),Decimal('3'),Decimal('1')))
    assert a.settle_for_test(900,n,out,Decimal('0.25'),Decimal('1'))==Decimal('0.25')
    fail(lambda:a.settle_for_test(900,n,out,Decimal('3'),Decimal('1')))
    print('Functional tests passed: commit/reveal windows, address binding, duplicate rejection, incorrect reveal/output, order independence, empty draw, capped one-time bounty.')
    print('All reveal:',six(out),'D withholds:',six(other))
    for n in (1_000_000,10_000_000):
        t=perf_counter();chain(seed,n);t=perf_counter()-t
        print(f'{n:,} SHA-512 steps: {t:.3f}s; {n/t:,.0f}/s; extrapolated 1h: {n/t*3600:,.0f} steps')
    print('NO STARK proof, NO Terra gas measurement. CPU timing only.')
