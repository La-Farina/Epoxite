#include <array>
#include <functional>
#include <iostream>
#include <limits>
#include <queue>
#include <utility>
#include <vector>

int main() {
    using Pair = std::pair<int, int>;
    std::array<std::vector<Pair>, 16> graph;
    int src, dst, cost;
    while (std::cin >> src >> dst >> cost) {
        if (src < 0 || src >= 16 || dst < 0 || dst >= 16 || cost <= 0 || cost > 65535) return 2;
        graph[src].emplace_back(dst, cost);
    }
    constexpr int inf = std::numeric_limits<int>::max();
    std::array<int, 16> distance;
    distance.fill(inf);
    distance[0] = 0;
    std::priority_queue<Pair, std::vector<Pair>, std::greater<Pair>> queue;
    queue.emplace(0, 0);
    while (!queue.empty()) {
        auto [d, u] = queue.top();
        queue.pop();
        if (distance[u] != d) continue;
        for (auto [v, weight] : graph[u]) {
            if (d + weight < distance[v]) {
                distance[v] = d + weight;
                queue.emplace(distance[v], v);
            }
        }
    }
    for (int i = 1; i < 16; ++i)
        std::cout << i << ' ' << (distance[i] == inf ? -1 : distance[i]) << '\n';
}
