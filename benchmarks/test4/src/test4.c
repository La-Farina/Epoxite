#include <inttypes.h>
#include <stdint.h>
#include <stdio.h>

struct summary {
    uint64_t count, runs, longest, current, bins[8];
    uint32_t hash;
    unsigned previous;
};

static void update(struct summary *s, unsigned byte) {
    unsigned lane = byte >> 5;
    s->bins[lane]++;
    if (byte == s->previous) {
        s->current++;
    } else {
        s->runs++;
        s->current = 1;
    }
    if (s->current > s->longest) s->longest = s->current;
    s->previous = byte;
    s->count++;
    uint32_t x = s->hash ^ byte;
    s->hash = ((x << 5) | (x >> 27)) + UINT32_C(0x9e3779b9);
}

int main(void) {
    struct summary s = {.hash = UINT32_C(0x243f6a88), .previous = 256};
    int ch;
    while ((ch = getchar()) != EOF) update(&s, (unsigned)ch);
    if (ferror(stdin)) return 1;
    printf("%" PRIu64 " %" PRIu64 " %" PRIu64 " %08" PRIx32, s.count, s.runs, s.longest, s.hash);
    for (unsigned i = 0; i < 8; ++i) printf(" %" PRIu64, s.bins[i]);
    return puts("") == EOF;
}
