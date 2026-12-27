/* Hides AVX, AVX2, FMA, F16C, BMI and AVX-512 from one program, so that it takes
 * the same slower paths as on a processor without them, at this machine's full speed.
 *
 *   gcc -O2 -shared -fPIC -Wl,-z,initfirst no_avx.c -o no_avx.so
 *   LD_PRELOAD=$PWD/no_avx.so program ...
 *
 * It turns on CPUID faulting (Intel, Linux) and answers CPUID itself. The
 * processor can still run AVX, so this measures speed and proves nothing about
 * whether a program starts: qemu-x86_64 -cpu Westmere is the test for that.
 */
#define _GNU_SOURCE
#include <signal.h>
#include <string.h>
#include <sys/syscall.h>
#include <ucontext.h>
#include <unistd.h>

#define SET_CPUID 0x1012
static void allow(long on) {
    long r;
    __asm__ volatile("syscall" : "=a"(r) : "0"((long)SYS_arch_prctl), "D"((long)SET_CPUID), "S"(on) : "rcx", "r11", "memory");
}
static void on_fault(int sig, siginfo_t *info, void *where) {
    greg_t *g = ((ucontext_t *)where)->uc_mcontext.gregs;
    const unsigned char *at = (const unsigned char *)g[REG_RIP];
    (void)info;
    if (at[0] != 0x0f || at[1] != 0xa2) { signal(sig, SIG_DFL); return; }
    unsigned leaf = g[REG_RAX], sub = g[REG_RCX], a, b, c, d;
    allow(1);
    __asm__ volatile("cpuid" : "=a"(a), "=b"(b), "=c"(c), "=d"(d) : "0"(leaf), "2"(sub));
    allow(0);
    if (leaf == 1) c &= ~((1u << 12) | (1u << 27) | (1u << 28) | (1u << 29) | (1u << 26));
    if (leaf == 7 && sub == 0) {
        b &= ~((1u << 3) | (1u << 5) | (1u << 8) | (1u << 16) | (1u << 17) | (1u << 21) | (1u << 28) | (1u << 30) | (1u << 31));
        c &= ~((1u << 1) | (1u << 6) | (1u << 9) | (1u << 10) | (1u << 11) | (1u << 12) | (1u << 14));
        d &= ~((1u << 2) | (1u << 3) | (1u << 8) | (1u << 22) | (1u << 23) | (1u << 24) | (1u << 25));
    }
    if (leaf == 7 && sub == 1) a &= ~((1u << 4) | (1u << 5) | (1u << 21) | (1u << 23));
    if (leaf == 0xd) a = b = c = d = 0;
    g[REG_RAX] = a; g[REG_RBX] = b; g[REG_RCX] = c; g[REG_RDX] = d;
    g[REG_RIP] += 2;
}
__attribute__((constructor)) static void start(void) {
    struct sigaction s;
    memset(&s, 0, sizeof s);
    s.sa_sigaction = on_fault;
    s.sa_flags = SA_SIGINFO | SA_NODEFER;
    sigaction(SIGSEGV, &s, 0);
    allow(0);
}
