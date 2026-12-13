/* TSK-1201 : libc minimale pour compiler Lua 5.1 en wasm32-unknown-unknown. */
#ifndef Q3D_STDLIB_H
#define Q3D_STDLIB_H
#include <stddef.h>
#define EXIT_SUCCESS 0
#define EXIT_FAILURE 1
#define RAND_MAX 2147483647
void *malloc(size_t n);
void *realloc(void *p, size_t n);
void *calloc(size_t n, size_t s);
void free(void *p);
double strtod(const char *s, char **end);
unsigned long strtoul(const char *s, char **end, int base);
long strtol(const char *s, char **end, int base);
int atoi(const char *s);
void abort(void) __attribute__((noreturn));
void exit(int code) __attribute__((noreturn));
char *getenv(const char *name);
int system(const char *cmd);
int rand(void);
void srand(unsigned int seed);
int abs(int x);
long labs(long x);
#endif
