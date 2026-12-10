#include <stdint.h>
#include <stdio.h>
#include <string.h>

/* RTE1 followed by fixed-size records. CRC-8/ATM covers the five data bytes. */
static unsigned checksum(const unsigned char *p) {
    unsigned crc = 0;
    for (int i = 0; i < 5; ++i) {
        crc ^= p[i];
        for (int bit = 0; bit < 8; ++bit)
            crc = ((crc << 1) ^ ((crc & 128) ? 7u : 0u)) & 255;
    }
    return crc;
}

int main(void) {
    unsigned char header[4], rec[6];
    if (fread(header, 1, 4, stdin) != 4 || memcmp(header, "RTE1", 4)) return 2;
    size_t n;
    while ((n = fread(rec, 1, sizeof rec, stdin)) == sizeof rec) {
        if (rec[0] >= 16 || rec[1] >= 16 || rec[0] == rec[1] || checksum(rec) != rec[5])
            continue;
        unsigned cost = (unsigned)rec[3] * 256 + rec[4];
        if (printf("%u %u %u %u\n", (unsigned)rec[0], (unsigned)rec[1], (unsigned)rec[2], cost) < 0)
            return 1;
    }
    if (ferror(stdin)) return 1;
    return n ? 2 : fflush(stdout) != 0;
}
