#ifndef Q3D_MATH_H
#define Q3D_MATH_H
#define HUGE_VAL (__builtin_huge_val())
/* Fournies par compiler-builtins (libm) cote Rust. */
double floor(double); double ceil(double); double fmod(double, double); double pow(double, double);
double sqrt(double); double sin(double); double cos(double); double tan(double);
double asin(double); double acos(double); double atan(double); double atan2(double, double);
double sinh(double); double cosh(double); double tanh(double);
double exp(double); double log(double); double log10(double);
double frexp(double, int *); double ldexp(double, int); double modf(double, double *);
double fabs(double);
#endif
