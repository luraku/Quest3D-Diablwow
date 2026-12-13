# TSK-1201 : l'etiquette d'exception wasm que lance __wasm_longjmp (__builtin_wasm_throw(1, ...)),
# declaree comme le fait emscripten (son argument : un pointeur, i32 en wasm32).
.globl __c_longjmp
.tagtype __c_longjmp i32
__c_longjmp:
