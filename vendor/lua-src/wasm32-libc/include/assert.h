#ifndef Q3D_ASSERT_H
#define Q3D_ASSERT_H
#define assert(c) ((c) ? (void)0 : __builtin_trap())
#endif
