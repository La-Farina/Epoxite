/* Small reproducible x86-64 validation cases for Epoxite 0.2. */
__attribute__((noinline, used)) int epoxite_add(int a, int b) { return a + b; }
__attribute__((noinline, used)) int epoxite_max(int a, int b) { return a > b ? a : b; }
__attribute__((noinline, used)) int epoxite_square(int a) { return a * a + 3; }
__attribute__((noinline, used)) int epoxite_abs(int a) { return a < 0 ? -a : a; }
int main(void) { return epoxite_max(epoxite_add(2, 3), epoxite_square(2)) != 7; }
