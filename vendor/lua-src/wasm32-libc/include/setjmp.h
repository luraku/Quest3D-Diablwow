#ifndef Q3D_SETJMP_H
#define Q3D_SETJMP_H
/* Abaisses par LLVM (-mllvm -wasm-enable-sjlj) sur les exceptions wasm ; runtime dans sjlj.c. */
typedef unsigned int jmp_buf[8];
int setjmp(jmp_buf) __attribute__((returns_twice));
void longjmp(jmp_buf, int) __attribute__((noreturn));
#endif
