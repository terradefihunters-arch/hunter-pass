/* Experimental Hunter Pass prover. Compile: cc -O3 hunter_vdf.c -o hunter_vdf -lcrypto.
 * Usage: hunter_vdf <64 hex seed chars> <65536 or 4294967296>.
 * Stdout: 256-byte output then log2(steps) proof elements, one hex line each.
 * Not an entropy provider; never handles wallet keys. */
#include <openssl/bn.h>
#include <openssl/sha.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <ctype.h>
#include <inttypes.h>
#define WIDTH 256
#define MODULUS "25195908475657893494027183240048398571429282126204032027777137836043662020707595556264018525880784406918290641249515082189298559149176184502808489120072844992687392807287776735971418347270261896375014971824691165077613379859095700097330459748808428401797429100642458691817195118746121515172654632282216869987549182422433637259085141865462043576798423387184774447920739934236584823824281198163815010674810451660377306056201619676256133844143603833904414952634432190114657544454178424020924616515723350778707749817125772467962926386356373289912154831438167899885040445364023527381951378636564391212010397122822120720357"
static void check(int ok) { if (!ok) { fputs("VDF computation failed\n",stderr); exit(1); } }
static void square(BIGNUM *out, const BIGNUM *in, uint64_t count, BN_MONT_CTX *mont, BN_CTX *ctx) {
    // Keep Montgomery input/output distinct across OpenSSL implementations.
    BN_CTX_start(ctx);
    BIGNUM *a=BN_CTX_get(ctx), *b=BN_CTX_get(ctx);
    check(a && b);check(BN_to_montgomery(a,in,mont,ctx));
    for (uint64_t i=0;i<count;i++) {
        check(BN_mod_mul_montgomery(b,a,a,mont,ctx));
        BIGNUM *swap=a;a=b;b=swap;
    }
    check(BN_from_montgomery(out,a,mont,ctx));BN_CTX_end(ctx);
}
static void print_bn(const BIGNUM *b) {
    unsigned char bytes[WIDTH]; check(BN_bn2binpad(b,bytes,WIDTH)==WIDTH);
    for (int i=0;i<WIDTH;i++) printf("%02x",bytes[i]);
    putchar('\n');
}
static void challenge(BIGNUM *r, const BIGNUM *n, const BIGNUM *x, const BIGNUM *y, const BIGNUM *v, uint64_t t) {
    const char domain[]="HunterPass/VDF/research/v1";
    unsigned char bytes[sizeof(domain)-1+4*WIDTH+8], digest[SHA256_DIGEST_LENGTH];
    size_t p=sizeof(domain)-1; memcpy(bytes,domain,p);
    check(BN_bn2binpad(n,bytes+p,WIDTH)==WIDTH); p+=WIDTH;
    for(int i=7;i>=0;i--) bytes[p++]=(unsigned char)(t>>(8*i));
    check(BN_bn2binpad(x,bytes+p,WIDTH)==WIDTH);p+=WIDTH;
    check(BN_bn2binpad(y,bytes+p,WIDTH)==WIDTH);p+=WIDTH;
    check(BN_bn2binpad(v,bytes+p,WIDTH)==WIDTH);p+=WIDTH;
    check(SHA256(bytes,p,digest)!=NULL);check(BN_bin2bn(digest,16,r)!=NULL);
}
int main(int argc,char **argv) {
    if(argc!=3 || strlen(argv[1])!=64) return 2;
    for(size_t i=0;i<64;i++) if(!isxdigit((unsigned char)argv[1][i])) return 2;
    char *end=NULL; uint64_t t=strtoull(argv[2],&end,10);
    if(!end || *end || (t!=UINT64_C(65536) && t!=UINT64_C(4294967296))) return 2;
    BN_CTX *ctx=BN_CTX_new(); BN_MONT_CTX *mont=BN_MONT_CTX_new();
    BIGNUM *n=NULL,*x=NULL,*y=BN_new(),*v=BN_new(),*r=BN_new(),*tmp=BN_new(),*g=BN_new();
    check(ctx && mont && y && v && r && tmp && g);
    check(BN_dec2bn(&n,MODULUS)>0);check(BN_hex2bn(&x,argv[1])>0);
    check(BN_MONT_CTX_set(mont,n,ctx));check(BN_mod_sqr(tmp,x,n,ctx));check(BN_copy(x,tmp)!=NULL);
    check(!BN_is_zero(x) && !BN_is_one(x)); check(BN_gcd(g,x,n,ctx) && BN_is_one(g));
    /* Reuse the first midpoint instead of repeating the first T/2 steps. */
    square(v,x,t/2,mont,ctx);square(y,v,t/2,mont,ctx);print_bn(y);
    while(t>1) {
        print_bn(v);challenge(r,n,x,y,v,t);
        check(BN_mod_exp(tmp,x,r,n,ctx));check(BN_mod_mul(g,tmp,v,n,ctx));check(BN_copy(x,g)!=NULL);
        check(BN_mod_exp(tmp,v,r,n,ctx));check(BN_mod_mul(g,tmp,y,n,ctx));check(BN_copy(y,g)!=NULL);
        t/=2;if(t>1) square(v,x,t/2,mont,ctx);
    }
    check(BN_mod_sqr(tmp,x,n,ctx) && BN_cmp(tmp,y)==0);
    BN_free(n);BN_free(x);BN_free(y);BN_free(v);BN_free(r);BN_free(tmp);BN_free(g);BN_MONT_CTX_free(mont);BN_CTX_free(ctx);
    return 0;
}
