// A small input for testing Epoxite's conservative x86-64 leaf recovery.
// gcc -O2 -fno-inline -c examples/add.c -o examples/add.o
int add(int a, int b) { return a + b; }
int subtract(int a, int b) { return a - b; }
int multiply(int a, int b) { return a * b; }
int doubled(int a) { return a * 2; }
int answer(void) { return 42; }
