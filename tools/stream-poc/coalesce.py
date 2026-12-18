"""Coalescing study: merge needed byte ranges when the gap between them is <= G, skip larger gaps.
Input: unit dumps from stream-poc (kind N/S, start, end in pkg or dmg offsets).
Wall time model (one connection, conservative): bytes*8/bw + (requests + hops) * rtt.
hops = chunk headers inside skipped gaps that must be visited one by one when there is no sidecar index."""
import sys
GS = [('0', 0), ('64K', 64 << 10), ('1M', 1 << 20), ('8M', 8 << 20), ('32M', 32 << 20), ('128M', 128 << 20)]
BW = [20, 100, 500]          # Mbit/s
RTT = [0.030, 0.100]         # s
VB = 10 << 20                # Apple chunk list block

def load(p):
    n, s = [], []
    for l in open(p):
        k, a, b = l.split('\t'); a, b = int(a), int(b)
        (n if k == 'N' else s).append((a, b))
    return n, s

def merge(v, gap):
    v = sorted(v); out = []
    for a, b in v:
        if out and a <= out[-1][1] + gap:
            out[-1][1] = max(out[-1][1], b)
        else:
            out.append([a, b])
    return out

def study(name, path, hop_units=True, verified=True):
    n, s = load(path)
    s_sorted = sorted(s)
    import bisect
    starts = [a for a, _ in s_sorted]
    total_all = sum(b - a for a, b in merge(n + s, 0))
    rows = []
    for gl, g in GS:
        spans = merge(n, g)
        byt = sum(b - a for a, b in spans)
        req = len(spans)
        hops = 0
        if hop_units:
            for (a0, b0), (a1, b1) in zip(spans, spans[1:]):
                hops += bisect.bisect_left(starts, a1) - bisect.bisect_left(starts, b0)
        vb = sum(1 for _ in set(i for a, b in spans for i in range(a // VB, (b - 1) // VB + 1))) * VB if verified else None
        rows.append((gl, byt, req, hops, vb))
    print(f'\n## {name}: whole = {total_all/1e9:.3f} GB')
    hdr = 'gap  | fetched GB | requests | hops(no index) | 10MiB-verified GB | ' + ' | '.join(f'{b}M/{int(r*1000)}ms idx,noidx' for b in BW for r in RTT)
    print(hdr)
    for gl, byt, req, hops, vb in rows:
        ts = []
        for b in BW:
            for r in RTT:
                t_idx = byt * 8 / (b * 1e6) + req * r
                t_no = t_idx + hops * r
                ts.append(f'{t_idx/60:5.1f},{t_no/60:5.1f}')
        print(f'{gl:>4} | {byt/1e9:10.3f} | {req:8d} | {hops:14d} | ' + (f'{vb/1e9:17.3f}' if vb else '        n/a      ') + ' | ' + ' | '.join(ts))
    whole = total_all
    print('today (whole container, 1 request): ' + ' | '.join(f'{b}M {whole*8/(b*1e6)/60:.1f} min' for b in BW))

d = sys.argv[1]
study('pkg metadata walk (xar TOC, UDIF, HFS+ catalog, zip directory)', f'{d}/u-walk.tsv', hop_units=False)
study('cryptex-system-rosetta (RIDIFF10 pbzm chunks)', f'{d}/u-rosetta.tsv')
study('system payload.NNN (stored members by chunk, deflated members whole)', f'{d}/u-system.tsv')
study('KDK dmg (UDIF LZFSE chunk runs for the needed pbzx chunks)', f'{d}/u-kdk.tsv', hop_units=False, verified=False)
