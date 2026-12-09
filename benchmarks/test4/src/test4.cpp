#include <algorithm>
#include <array>
#include <cstdint>
#include <iomanip>
#include <iostream>
#include <iterator>

class Summary {
    std::array<std::uint64_t, 8> bins{};
    std::uint64_t count{}, runs{}, longest{}, current{};
    std::uint32_t hash{0x243f6a88u};
    unsigned previous{256};
public:
    void add(unsigned char byte) {
        ++bins[byte >> 5];
        if (previous == byte) ++current;
        else { ++runs; current = 1; }
        previous = byte;
        longest = std::max(longest, current);
        ++count;
        const std::uint32_t x = hash ^ byte;
        hash = ((x << 5) | (x >> 27)) + 0x9e3779b9u;
    }
    void write(std::ostream& out) const {
        out << count << ' ' << runs << ' ' << longest << ' '
            << std::hex << std::setw(8) << std::setfill('0') << hash << std::dec;
        for (auto value : bins) out << ' ' << value;
        out << '\n';
    }
};

int main() {
    std::ios::sync_with_stdio(false);
    Summary s;
    for (std::istreambuf_iterator<char> it(std::cin), end; it != end; ++it)
        s.add(static_cast<unsigned char>(*it));
    if (std::cin.bad()) return 1;
    s.write(std::cout);
    return std::cout ? 0 : 1;
}
