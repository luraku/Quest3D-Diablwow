/* TSK-1201 : le strict necessaire de la libc pour Lua 5.1 en wasm32-unknown-unknown.
 * Allocation, flottants (formatage, lecture) et sortie console viennent du Rust (quest3d-lua,
 * src/wasm_libc.rs) ; math vient de compiler-builtins. Fichiers, processus et horloge : bouchons. */
#include <stddef.h>
#include <stdarg.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <ctype.h>
#include <stdio.h>
#include <errno.h>
#include <locale.h>
#include <time.h>

int errno;

/* --- Rust --- */
int quest3d_wasm_formater_flottant(double v, char conv, int prec, int alt, char *buf, int cap);
double quest3d_wasm_lire_flottant(const char *s, size_t n);
void quest3d_wasm_ecrire(int fd, const char *s, size_t n);

/* --- chaines --- */
void *memchr(const void *s, int c, size_t n) { const unsigned char *p = s; for (; n; n--, p++) if (*p == (unsigned char)c) return (void *)p; return NULL; }
size_t strlen(const char *s) { const char *p = s; while (*p) p++; return (size_t)(p - s); }
int strcmp(const char *a, const char *b) { while (*a && *a == *b) a++, b++; return (unsigned char)*a - (unsigned char)*b; }
int strncmp(const char *a, const char *b, size_t n) { for (; n; n--, a++, b++) { if (*a != *b) return (unsigned char)*a - (unsigned char)*b; if (!*a) return 0; } return 0; }
int strcoll(const char *a, const char *b) { return strcmp(a, b); }
char *strchr(const char *s, int c) { for (;; s++) { if (*s == (char)c) return (char *)s; if (!*s) return NULL; } }
char *strrchr(const char *s, int c) { const char *r = NULL; for (;; s++) { if (*s == (char)c) r = s; if (!*s) return (char *)r; } }
size_t strspn(const char *s, const char *a) { size_t n = 0; while (s[n] && strchr(a, s[n])) n++; return n; }
size_t strcspn(const char *s, const char *r) { size_t n = 0; while (s[n] && !strchr(r, s[n])) n++; return n; }
char *strpbrk(const char *s, const char *a) { s += strcspn(s, a); return *s ? (char *)s : NULL; }
char *strstr(const char *h, const char *n) { size_t l = strlen(n); if (!l) return (char *)h; for (; *h; h++) if (!strncmp(h, n, l)) return (char *)h; return NULL; }
char *strcpy(char *d, const char *s) { char *r = d; while ((*d++ = *s++)); return r; }
char *strncpy(char *d, const char *s, size_t n) { size_t i = 0; for (; i < n && s[i]; i++) d[i] = s[i]; for (; i < n; i++) d[i] = 0; return d; }
char *strcat(char *d, const char *s) { strcpy(d + strlen(d), s); return d; }
char *strncat(char *d, const char *s, size_t n) { char *e = d + strlen(d); size_t i = 0; for (; i < n && s[i]; i++) e[i] = s[i]; e[i] = 0; return d; }
char *strerror(int e) { return e == ENOENT ? "No such file or directory" : "error"; }

/* --- ctype (ASCII) --- */
int isdigit(int c) { return c >= '0' && c <= '9'; }
int islower(int c) { return c >= 'a' && c <= 'z'; }
int isupper(int c) { return c >= 'A' && c <= 'Z'; }
int isalpha(int c) { return islower(c) || isupper(c); }
int isalnum(int c) { return isalpha(c) || isdigit(c); }
int isxdigit(int c) { return isdigit(c) || (c >= 'a' && c <= 'f') || (c >= 'A' && c <= 'F'); }
int isspace(int c) { return c == ' ' || (c >= '\t' && c <= '\r'); }
int iscntrl(int c) { return (c >= 0 && c < 32) || c == 127; }
int isprint(int c) { return c >= 32 && c < 127; }
int isgraph(int c) { return c > 32 && c < 127; }
int ispunct(int c) { return isgraph(c) && !isalnum(c); }
int tolower(int c) { return isupper(c) ? c + 32 : c; }
int toupper(int c) { return islower(c) ? c - 32 : c; }

/* --- nombres --- */
unsigned long strtoul(const char *s, char **end, int base) {
    const char *p = s; unsigned long v = 0; int neg = 0, any = 0;
    while (isspace((unsigned char)*p)) p++;
    if (*p == '+' || *p == '-') neg = *p++ == '-';
    if ((base == 0 || base == 16) && p[0] == '0' && (p[1] == 'x' || p[1] == 'X') && isxdigit((unsigned char)p[2])) { p += 2; base = 16; }
    else if (base == 0) base = (*p == '0') ? 8 : 10;
    for (;; p++) {
        int c = (unsigned char)*p, d;
        if (isdigit(c)) d = c - '0'; else if (isalpha(c)) d = tolower(c) - 'a' + 10; else break;
        if (d >= base) break;
        v = v * (unsigned long)base + (unsigned long)d; any = 1;
    }
    if (end) *end = (char *)(any ? p : s);
    return neg ? (unsigned long)(-(long)v) : v;
}
long strtol(const char *s, char **end, int base) { return (long)strtoul(s, end, base); }
int atoi(const char *s) { return (int)strtol(s, NULL, 10); }
int abs(int x) { return x < 0 ? -x : x; }
long labs(long x) { return x < 0 ? -x : x; }

/* Comme C : le plus long prefixe d'un decimal (ou inf/nan), lu par Rust. */
double strtod(const char *s, char **end) {
    const char *p = s, *debut;
    while (isspace((unsigned char)*p)) p++;
    debut = p;
    if (*p == '+' || *p == '-') p++;
    if ((tolower(p[0]) == 'i' && tolower(p[1]) == 'n' && tolower(p[2]) == 'f') ||
        (tolower(p[0]) == 'n' && tolower(p[1]) == 'a' && tolower(p[2]) == 'n')) {
        p += 3;
        if (tolower(debut[(*debut == '+' || *debut == '-') ? 1 : 0]) == 'i' && !strncmp(p, "inity", 5)) p += 5;
    } else {
        int chiffres = 0;
        while (isdigit((unsigned char)*p)) p++, chiffres++;
        if (*p == '.') { p++; while (isdigit((unsigned char)*p)) p++, chiffres++; }
        if (!chiffres) { if (end) *end = (char *)s; return 0.0; }
        if (*p == 'e' || *p == 'E') {
            const char *q = p + 1;
            if (*q == '+' || *q == '-') q++;
            if (isdigit((unsigned char)*q)) { while (isdigit((unsigned char)*q)) q++; p = q; }
        }
    }
    if (end) *end = (char *)p;
    return quest3d_wasm_lire_flottant(debut, (size_t)(p - debut));
}

static unsigned long graine = 1;
int rand(void) { graine = graine * 1103515245UL + 12345UL; return (int)((graine >> 1) & RAND_MAX); }
void srand(unsigned int s) { graine = s; }

void abort(void) { __builtin_trap(); }
void exit(int code) { (void)code; __builtin_trap(); }
char *getenv(const char *n) { (void)n; return NULL; }
int system(const char *c) { (void)c; return -1; }
void *calloc(size_t n, size_t s) { void *p = malloc(n * s); if (p) memset(p, 0, n * s); return p; }

/* --- locale, horloge --- */
static struct lconv conv = { "." };
struct lconv *localeconv(void) { return &conv; }
char *setlocale(int c, const char *l) { (void)c; return (!l || !*l || !strcmp(l, "C")) ? "C" : NULL; }
time_t time(time_t *t) { if (t) *t = 0; return 0; }
clock_t clock(void) { return 0; }
double difftime(time_t a, time_t b) { return (double)(a - b); }
time_t mktime(struct tm *t) { (void)t; return -1; }
struct tm *localtime(const time_t *t) { (void)t; return NULL; }
struct tm *gmtime(const time_t *t) { (void)t; return NULL; }
size_t strftime(char *s, size_t n, const char *f, const struct tm *t) { (void)s; (void)n; (void)f; (void)t; return 0; }

/* --- fichiers : stdout/stderr vers Rust, rien d'autre --- */
static FILE f_in = {0, 0, 1, -1}, f_out = {1, 0, 0, -1}, f_err = {2, 0, 0, -1};
FILE *stdin = &f_in, *stdout = &f_out, *stderr = &f_err;
FILE *fopen(const char *p, const char *m) { (void)p; (void)m; errno = ENOENT; return NULL; }
FILE *freopen(const char *p, const char *m, FILE *f) { (void)p; (void)m; (void)f; errno = ENOENT; return NULL; }
FILE *tmpfile(void) { return NULL; }
int fclose(FILE *f) { (void)f; return 0; }
size_t fread(void *b, size_t s, size_t n, FILE *f) { (void)b; (void)s; (void)n; f->eof = 1; return 0; }
size_t fwrite(const void *b, size_t s, size_t n, FILE *f) { if (f == stdout || f == stderr) quest3d_wasm_ecrire(f->fd, b, s * n); return n; }
int fputs(const char *s, FILE *f) { fwrite(s, 1, strlen(s), f); return 0; }
int fputc(int c, FILE *f) { char ch = (char)c; fwrite(&ch, 1, 1, f); return c; }
int putchar(int c) { return fputc(c, stdout); }
int puts(const char *s) { fputs(s, stdout); fputc('\n', stdout); return 0; }
char *fgets(char *b, int n, FILE *f) { (void)b; (void)n; f->eof = 1; return NULL; }
int getc(FILE *f) { if (f->ungot >= 0) { int c = f->ungot; f->ungot = -1; return c; } f->eof = 1; return EOF; }
int fgetc(FILE *f) { return getc(f); }
int ungetc(int c, FILE *f) { if (c == EOF) return EOF; f->ungot = c; return c; }
int fflush(FILE *f) { (void)f; return 0; }
int fseek(FILE *f, long o, int w) { (void)f; (void)o; (void)w; return -1; }
long ftell(FILE *f) { (void)f; return -1; }
int setvbuf(FILE *f, char *b, int m, size_t s) { (void)f; (void)b; (void)m; (void)s; return 0; }
int ferror(FILE *f) { return f->err; }
int feof(FILE *f) { return f->eof; }
void clearerr(FILE *f) { f->err = 0; f->eof = 0; }
int remove(const char *p) { (void)p; errno = ENOENT; return -1; }
int rename(const char *a, const char *b) { (void)a; (void)b; errno = ENOENT; return -1; }
char *tmpnam(char *s) { (void)s; return NULL; }
int fscanf(FILE *f, const char *fmt, ...) { (void)f; (void)fmt; return 0; }

/* --- printf : entiers, chaines, caracteres, pointeurs ici ; flottants par Rust --- */
typedef struct { char *b; size_t cap, len; } Sortie;
static void mettre(Sortie *o, char c) { if (o->len + 1 < o->cap) o->b[o->len] = c; o->len++; }
static void mettre_n(Sortie *o, const char *s, size_t n) { while (n--) mettre(o, *s++); }
static void bourrer(Sortie *o, char c, int n) { while (n-- > 0) mettre(o, c); }

int vsnprintf(char *buf, size_t cap, const char *f, va_list ap) {
    Sortie o = { buf, cap, 0 };
    for (; *f; f++) {
        if (*f != '%') { mettre(&o, *f); continue; }
        f++;
        int gauche = 0, plus = 0, espace = 0, alt = 0, zero = 0, largeur = 0, prec = -1, l = 0;
        for (;; f++) {
            if (*f == '-') gauche = 1; else if (*f == '+') plus = 1; else if (*f == ' ') espace = 1;
            else if (*f == '#') alt = 1; else if (*f == '0') zero = 1; else break;
        }
        if (*f == '*') { largeur = va_arg(ap, int); if (largeur < 0) { gauche = 1; largeur = -largeur; } f++; }
        else while (isdigit((unsigned char)*f)) largeur = largeur * 10 + (*f++ - '0');
        if (*f == '.') { f++; prec = 0; if (*f == '*') { prec = va_arg(ap, int); f++; } else while (isdigit((unsigned char)*f)) prec = prec * 10 + (*f++ - '0'); }
        while (*f == 'l' || *f == 'h' || *f == 'z' || *f == 'L') { if (*f == 'l' || *f == 'z') l++; f++; }
        char tmp[512]; const char *corps = tmp; int n = 0; const char *signe = ""; const char *prefixe = "";
        switch (*f) {
        case '%': mettre(&o, '%'); continue;
        case 'c': tmp[0] = (char)va_arg(ap, int); n = 1; break;
        case 's': { const char *s = va_arg(ap, const char *); if (!s) s = "(null)"; corps = s; n = (int)strlen(s); if (prec >= 0 && n > prec) n = prec; break; }
        case 'd': case 'i': case 'u': case 'x': case 'X': case 'o': case 'p': {
            unsigned long long v; int neg = 0, base = 10; const char *chiffres = "0123456789abcdef";
            if (*f == 'p') { v = (uintptr_t)va_arg(ap, void *); base = 16; prefixe = "0x"; }
            else if (*f == 'd' || *f == 'i') { long long s = l >= 2 ? va_arg(ap, long long) : l ? va_arg(ap, long) : va_arg(ap, int); neg = s < 0; v = neg ? 0ULL - (unsigned long long)s : (unsigned long long)s; }
            else { v = l >= 2 ? va_arg(ap, unsigned long long) : l ? va_arg(ap, unsigned long) : va_arg(ap, unsigned int);
                   if (*f == 'x' || *f == 'X') { base = 16; if (alt && v) prefixe = *f == 'x' ? "0x" : "0X"; } else if (*f == 'o') base = 8; }
            if (*f == 'X') chiffres = "0123456789ABCDEF";
            char r[32]; int k = 0; do { r[k++] = chiffres[v % (unsigned)base]; v /= (unsigned)base; } while (v);
            if (*f == 'o' && alt && r[k - 1] != '0') r[k++] = '0';
            int zeros = prec > k ? prec - k : 0; if (prec == 0 && k == 1 && r[0] == '0') k = 0;
            for (int i = 0; i < zeros; i++) tmp[n++] = '0';
            while (k) tmp[n++] = r[--k];
            if (prec >= 0) zero = 0;
            signe = neg ? "-" : plus ? "+" : espace ? " " : "";
            if (*f == 'u' || *f == 'x' || *f == 'X' || *f == 'o' || *f == 'p') signe = "";
            break; }
        case 'f': case 'F': case 'e': case 'E': case 'g': case 'G': {
            double v = va_arg(ap, double);
            if (v < 0 || (v == 0 && 1 / v < 0)) { signe = "-"; v = -v; } else signe = plus ? "+" : espace ? " " : "";
            n = quest3d_wasm_formater_flottant(v, *f, prec < 0 ? 6 : prec, alt, tmp, (int)sizeof tmp);
            if (v != v || v == __builtin_inf()) zero = 0;
            break; }
        default: mettre(&o, '%'); mettre(&o, *f); continue;
        }
        int total = (int)strlen(signe) + (int)strlen(prefixe) + n;
        if (!gauche && !zero) bourrer(&o, ' ', largeur - total);
        mettre_n(&o, signe, strlen(signe)); mettre_n(&o, prefixe, strlen(prefixe));
        if (!gauche && zero) bourrer(&o, '0', largeur - total);
        mettre_n(&o, corps, (size_t)n);
        if (gauche) bourrer(&o, ' ', largeur - total);
    }
    if (cap) buf[o.len < cap ? o.len : cap - 1] = 0;
    return (int)o.len;
}
int snprintf(char *b, size_t n, const char *f, ...) { va_list ap; va_start(ap, f); int r = vsnprintf(b, n, f, ap); va_end(ap); return r; }
int sprintf(char *b, const char *f, ...) { va_list ap; va_start(ap, f); int r = vsnprintf(b, (size_t)1 << 30, f, ap); va_end(ap); return r; }
int vfprintf(FILE *fi, const char *f, va_list ap) { char b[1024]; int r = vsnprintf(b, sizeof b, f, ap); fwrite(b, 1, strlen(b), fi); return r; }
int fprintf(FILE *fi, const char *f, ...) { va_list ap; va_start(ap, f); int r = vfprintf(fi, f, ap); va_end(ap); return r; }
int printf(const char *f, ...) { va_list ap; va_start(ap, f); int r = vfprintf(stdout, f, ap); va_end(ap); return r; }

/* --- math absentes de compiler-builtins --- */
double frexp(double x, int *e) {
    union { double d; uint64_t u; } v = { x };
    int ex = (int)((v.u >> 52) & 0x7ff);
    if (ex == 0) {                     /* zero ou denormal */
        if (x == 0.0) { *e = 0; return x; }
        x = frexp(x * 18446744073709551616.0, e); /* 2^64 */
        *e -= 64;
        return x;
    }
    if (ex == 0x7ff) { *e = 0; return x; } /* inf, nan */
    *e = ex - 1022;
    v.u = (v.u & 0x800fffffffffffffULL) | 0x3fe0000000000000ULL;
    return v.d;
}
double modf(double x, double *ip) {
    double t = __builtin_trunc(x);
    *ip = t;
    if (x == __builtin_inf() || x == -__builtin_inf()) return __builtin_copysign(0.0, x);
    return __builtin_copysign(x - t, x);
}
