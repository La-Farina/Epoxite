"""Independent stage oracles. All-pairs relaxation checks the native heap search."""
import random
from itertools import groupby


def record(a, b, revision, cost, corrupt=False):
    data = bytes([a, b, revision]) + cost.to_bytes(2, 'big')
    # Polynomial long division rather than the C decoder's streaming CRC.
    dividend = int.from_bytes(data, 'big') << 8
    for bit in range(47, 7, -1):
        if dividend & (1 << bit):
            dividend ^= 0x107 << (bit - 8)
    return data + bytes([dividend ^ int(corrupt)])


def lines(rows):
    return ''.join(' '.join(map(str, row)) + '\n' for row in rows).encode()


def vectors(events):
    raw = b'RTE1' + b''.join(record(*e) for e in events)
    valid = [e[:4] for e in events if e[0] < 16 and e[1] < 16 and e[0] != e[1] and not any(e[4:])]
    ordered = sorted(enumerate(valid), key=lambda x: (x[1][:2], x[1][2], x[0]))
    edges = []
    for (a, b), updates in groupby(ordered, key=lambda x: x[1][:2]):
        cost = list(updates)[-1][1][3]
        if cost:
            edges.append((a, b, cost))
    inf = 10**9
    dist = [[0 if a == b else inf for b in range(16)] for a in range(16)]
    for a, b, cost in edges:
        dist[a][b] = cost
    for k in range(16):
        for a in range(16):
            for b in range(16):
                dist[a][b] = min(dist[a][b], dist[a][k] + dist[k][b])
    routes = [(i, -1 if d == inf else d) for i, d in enumerate(dist[0]) if i]
    visits = sorted((d, i) for i, d in routes if d >= 0)
    ranks = {d:i+1 for i,d in enumerate(sorted(set(d for d,_ in visits)))}
    dispatch = [(ranks[d], i, d, int(d > 100) + int(d > 1000)) for d, i in visits]
    sig = 2166136261
    for row in dispatch:
        for x in row:
            sig = ((sig ^ x) * 16777619) & 0xffffffff
    bands = ','.join(str(sum(row[3] == n for row in dispatch)) for n in range(3))
    n = len(visits)
    report = f'served={n} offline={15-n} ranks={len(ranks)} cost={sum(d for d,_ in visits)} bands={bands} signature={sig:08x}\n'
    return [raw, lines(valid), lines(edges), lines(routes), lines(dispatch), report.encode()]


def cases():
    datasets = {
        'empty': [], 'single': [(0,1,1,17)],
        'tie': [(0,5,0,50),(0,1,0,50),(1,3,1,50),(5,3,1,50)],
        'tombstone': [(0,1,10,7),(0,1,11,0),(0,1,10,2),(1,2,7,9)],
        'same-revision': [(0,1,0,40),(0,1,0,0),(0,1,0,70)],
        'revival': [(0,1,254,0),(0,1,255,1),(0,1,0,0)],
        'cycle': [(0,1,0,200),(1,2,0,23),(2,0,0,5),(0,2,0,250),(2,1,0,2)],
        'boundaries': [(0,i+1,0,d) for i,d in enumerate([99,100,101,999,1000,1001,65535])],
        'long-route': [(i,i+1,0,65535) for i in range(15)],
        'disconnected': [(1,2,0,1),(2,3,0,1),(3,1,0,1)],
        'corrupt': [(0,1,0,5,True),(0,2,0,300),(17,0,0,9),(3,3,0,4)],
    }
    for seed, n in [(7,70),(41,850),(419,2400)]:
        rng = random.Random(seed)
        datasets[f'random-{seed}'] = [
            (rng.randrange(16),rng.randrange(16),rng.randrange(16),rng.choice([0,rng.randrange(1,65536)]),rng.randrange(29)==0)
            for _ in range(n)]
    return {k:vectors(v) for k,v in datasets.items()}
