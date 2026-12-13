#ifndef Q3D_STDIO_H
#define Q3D_STDIO_H
#include <stddef.h>
#include <stdarg.h>
typedef struct Q3D_FILE { int fd; int err; int eof; int ungot; } FILE;
extern FILE *stdin, *stdout, *stderr;
#define EOF (-1)
#define BUFSIZ 512
#define L_tmpnam 20
#define SEEK_SET 0
#define SEEK_CUR 1
#define SEEK_END 2
#define _IOFBF 0
#define _IOLBF 1
#define _IONBF 2
FILE *fopen(const char *p, const char *m);
FILE *freopen(const char *p, const char *m, FILE *f);
FILE *tmpfile(void);
int fclose(FILE *f);
size_t fread(void *b, size_t s, size_t n, FILE *f);
size_t fwrite(const void *b, size_t s, size_t n, FILE *f);
char *fgets(char *b, int n, FILE *f);
int fputs(const char *s, FILE *f);
int fputc(int c, FILE *f);
int putchar(int c);
int puts(const char *s);
int getc(FILE *f);
int fgetc(FILE *f);
int ungetc(int c, FILE *f);
int fflush(FILE *f);
int fseek(FILE *f, long o, int w);
long ftell(FILE *f);
int setvbuf(FILE *f, char *b, int m, size_t s);
int ferror(FILE *f);
int feof(FILE *f);
void clearerr(FILE *f);
int remove(const char *p);
int rename(const char *a, const char *b);
char *tmpnam(char *s);
int fscanf(FILE *f, const char *fmt, ...);
int printf(const char *fmt, ...);
int fprintf(FILE *f, const char *fmt, ...);
int sprintf(char *b, const char *fmt, ...);
int snprintf(char *b, size_t n, const char *fmt, ...);
int vsnprintf(char *b, size_t n, const char *fmt, va_list ap);
int vfprintf(FILE *f, const char *fmt, va_list ap);
#endif
