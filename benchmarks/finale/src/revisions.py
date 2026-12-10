"""Resolve a directed link's newest update. Later arrivals win revision ties."""
import sys


def main():
    latest = {}
    for line in sys.stdin.buffer:
        src, dst, version, cost = map(int, line.split())
        key = src, dst
        if key not in latest or version >= latest[key][0]:
            latest[key] = version, cost
    for (src, dst), (_, cost) in sorted(latest.items()):
        if cost:
            print(src, dst, cost)


if __name__ == "__main__":
    main()
