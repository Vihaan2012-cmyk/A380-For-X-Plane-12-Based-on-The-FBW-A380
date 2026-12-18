"""Restore full-detail geometry into reduced OBJs by position, keeping every other line: restore_full.py <installed> <full> <out> [--tol M] [--report F]."""
import collections
import json
import os
import re
import sys

import numpy as np
from scipy.spatial import cKDTree

COCKPIT = re.compile(r'^a380_cockpit_\d+(_r\d+)?(_cabin)?\.obj$', re.I)
SINKS = re.compile(r'^a380_cabin_ife_\d+\.obj$', re.I)
# cabin_mood.py's eight colour variants share one shape: variant 0 is matched, the others take its geometry.
MOOD = re.compile(r'^(a380_cabin_mood_.+)_(\d)\.obj$', re.I)


class Obj:
    def __init__(self, path):
        self.path = path
        self.head, self.cmds, vts, idx = [], [], [], []
        self.lines = self.lights = 0
        seen_vt = False
        with open(path, encoding='utf-8', errors='replace') as f:
            for line in f:
                s = line.rstrip('\n')
                if s.startswith('VT'):
                    seen_vt = True
                    vts.append([float(x) for x in s.split()[1:9]])
                elif s.startswith('IDX10') or s.startswith('IDX '):
                    idx.extend(int(x) for x in s.split()[1:])
                elif s.startswith('POINT_COUNTS'):
                    p = s.split()
                    self.lines, self.lights = int(p[2]), int(p[3])
                elif not seen_vt:
                    self.head.append(s)
                else:
                    self.cmds.append(s)
        self.vt = np.array(vts, dtype=np.float64).reshape(-1, 8)
        self.idx = np.array(idx, dtype=np.int64)
        self.texture = next((l.split()[1].upper() for l in self.head if l.startswith('TEXTURE ')), '')

    def blocks(self):
        for i, c in enumerate(self.cmds):
            if c.startswith('TRIS'):
                _, off, cnt = c.split()
                yield i, int(off), int(cnt)


def closest_point_on_triangle(p, a, b, c):
    """The point on each triangle nearest its own point (Ericson), vectorised."""
    ab, ac, ap = b - a, c - a, p - a
    d1, d2 = (ab * ap).sum(1), (ac * ap).sum(1)
    bp = p - b
    d3, d4 = (ab * bp).sum(1), (ac * bp).sum(1)
    cp = p - c
    d5, d6 = (ab * cp).sum(1), (ac * cp).sum(1)
    va = d3 * d6 - d5 * d4
    vb = d5 * d2 - d1 * d6
    vc = d1 * d4 - d3 * d2
    denom = va + vb + vc
    denom = np.where(np.abs(denom) < 1e-20, 1e-20, denom)
    v, w = vb / denom, vc / denom
    q = a + ab * v[:, None] + ac * w[:, None]
    e = lambda t, x, y: np.where(t[:, None], x, y)
    q = e((d1 <= 0) & (d2 <= 0), a, q)
    q = e((d3 >= 0) & (d4 <= d3), b, q)
    q = e((d6 >= 0) & (d5 <= d6), c, q)
    t_ab = (vc <= 0) & (d1 >= 0) & (d3 <= 0)
    q = e(t_ab, a + ab * (d1 / np.where(d1 - d3 == 0, 1, d1 - d3))[:, None], q)
    t_ac = (vb <= 0) & (d2 >= 0) & (d6 <= 0)
    q = e(t_ac, a + ac * (d2 / np.where(d2 - d6 == 0, 1, d2 - d6))[:, None], q)
    bc = c - b
    t_bc = (va <= 0) & ((d4 - d3) >= 0) & ((d5 - d6) >= 0)
    q = e(t_bc, b + bc * ((d4 - d3) / np.where((d4 - d3) + (d5 - d6) == 0, 1, (d4 - d3) + (d5 - d6)))[:, None], q)
    return q


def point_triangle_distance(p, a, b, c):
    """Distance from each point to its triangle."""
    return np.linalg.norm(p - closest_point_on_triangle(p, a, b, c), axis=1)


def surface_uv(p, tri_pos, tri_uv):
    """The UV the target triangle carries at the point on it nearest `p`."""
    a, b, c = tri_pos[:, 0], tri_pos[:, 1], tri_pos[:, 2]
    q = closest_point_on_triangle(p, a, b, c)
    v0, v1, v2 = b - a, c - a, q - a
    d00, d01, d11 = (v0 * v0).sum(1), (v0 * v1).sum(1), (v1 * v1).sum(1)
    d20, d21 = (v2 * v0).sum(1), (v2 * v1).sum(1)
    denom = d00 * d11 - d01 * d01
    # A target triangle with no area has no barycentric frame; its corners share a UV anyway.
    scale = d00 * d11
    flat = (scale <= 0) | (np.abs(denom) <= 1e-10 * scale)
    v = (d11 * d20 - d01 * d21) / np.where(flat, 1.0, denom)
    w = (d00 * d21 - d01 * d20) / np.where(flat, 1.0, denom)
    # q lies on the triangle, so these belong in the simplex; clamp off the rounding.
    v = np.clip(np.where(flat, 0.0, v), 0.0, 1.0)
    w = np.clip(np.where(flat, 0.0, w), 0.0, 1.0)
    total = v + w
    over = total > 1.0
    v = np.where(over, v / np.where(over, total, 1.0), v)
    w = np.where(over, w / np.where(over, total, 1.0), w)
    u = 1.0 - v - w
    return u[:, None] * tri_uv[:, 0] + v[:, None] * tri_uv[:, 1] + w[:, None] * tri_uv[:, 2]


def assign(full_tris, targets, tol, k=12):
    """Index of the target triangle each full triangle lies on (-1 past tol). targets: (m,3,3) positions."""
    cent_t = targets.mean(1)
    pts = np.concatenate([cent_t, targets[:, 0], targets[:, 1], targets[:, 2]])
    owner = np.concatenate([np.arange(len(targets))] * 4)
    tree = cKDTree(pts)
    cent_f = full_tris.mean(1)
    kk = min(k, len(pts))
    best = np.full(len(full_tris), -1)
    best_d = np.full(len(full_tris), np.inf)
    for start in range(0, len(full_tris), 200_000):
        sl = slice(start, start + 200_000)
        _, nn = tree.query(cent_f[sl], k=kk)
        nn = nn.reshape(len(cent_f[sl]), kk)
        for j in range(kk):
            cand = owner[nn[:, j]]
            t = targets[cand]
            d = point_triangle_distance(cent_f[sl], t[:, 0], t[:, 1], t[:, 2])
            better = d < best_d[sl]
            best_d[sl] = np.where(better, d, best_d[sl])
            best[sl] = np.where(better, cand, best[sl])
    best[best_d > tol] = -1
    return best, best_d


def parent_blocks(full_tris, full_block, targets, target_block):
    """The full block each reduced block was cut from, as {reduced block id: full block id}.

    objdecimate keeps every vertex it does not drop exactly as it was, and region_split.py, unshare.py and
    decalbake's glow split move none either, so the corners of a reduced block are corners of the full block
    it came from. A position two touching parts share counts for both: the block most corners come from wins."""
    pos = np.round(np.concatenate([full_tris, targets]).reshape(-1, 3) * 1e5).astype(np.int64)
    _, at = np.unique(pos, axis=0, return_inverse=True)
    at = at.reshape(-1)
    n = len(full_tris) * 3
    blocks_at = collections.defaultdict(list)
    for p, b in np.unique(np.stack([at[:n], np.repeat(full_block, 3)], 1), axis=0):
        blocks_at[p].append(b)
    votes = collections.defaultdict(collections.Counter)
    for p, b in np.unique(np.stack([at[n:], np.repeat(target_block, 3)], 1), axis=0):
        for f in blocks_at.get(p, ()):
            votes[b][f] += 1
    return {b: c.most_common(1)[0][0] for b, c in votes.items()}


def assign_by_parent(full_tris, full_block, targets, target_block, tol):
    """assign(), but a full triangle may only go to a reduced block cut from its own full block.

    By position alone, a triangle went to whichever reduced block lay nearest, animated or not: on the
    keyboard (a380_cockpit_033) the sides of a key went to the frame or to the next key and moved with
    them. Full blocks no reduced block came from keep the old unrestricted match; they are counted."""
    parent = parent_blocks(full_tris, full_block, targets, target_block)
    target_parent = np.array([parent.get(b, -1) for b in target_block])
    order = np.argsort(target_parent, kind='stable')
    ids, starts, counts = np.unique(target_parent[order], return_index=True, return_counts=True)
    children = {f: order[s:s + c] for f, s, c in zip(ids, starts, counts) if f >= 0}
    owner = np.full(len(full_tris), -1)
    dist = np.full(len(full_tris), np.inf)
    orphan = np.ones(len(full_tris), dtype=bool)
    f_order = np.argsort(full_block, kind='stable')
    f_ids, f_starts, f_counts = np.unique(full_block[f_order], return_index=True, return_counts=True)
    for f, s, c in zip(f_ids, f_starts, f_counts):
        cand = children.get(f)
        if cand is None:
            continue
        mine = f_order[s:s + c]
        o, d = assign(full_tris[mine], targets[cand], tol)
        owner[mine] = np.where(o >= 0, cand[np.maximum(o, 0)], -1)
        dist[mine] = d
        orphan[mine] = False
    if orphan.any():
        owner[orphan], dist[orphan] = assign(full_tris[orphan], targets, tol)
    return owner, dist, int(orphan.sum())


def write(obj, out_path, new_vt, new_idx, new_tris):
    with open(out_path, 'w', encoding='utf-8', newline='\n') as f:
        for h in obj.head:
            f.write(h + '\n')
        f.write(f'POINT_COUNTS {len(new_vt)} {obj.lines} {obj.lights} {len(new_idx)}\n')
        for v in new_vt:
            f.write('VT ' + ' '.join(f'{x:.6f}' for x in v) + '\n')
        n10 = len(new_idx) // 10 * 10
        for i in range(0, n10, 10):
            f.write('IDX10 ' + ' '.join(str(x) for x in new_idx[i:i + 10]) + '\n')
        for x in new_idx[n10:]:
            f.write(f'IDX {x}\n')
        for i, c in enumerate(obj.cmds):
            f.write((new_tris[i] if i in new_tris else c) + '\n')


def restore(installed, full, sinks, tol):
    """installed, full: lists of Obj sharing one texture. Returns {path: (vt, idx, tris)} and stats."""
    tgt_pos, tgt_uv, tgt_block = [], [], []
    for oi, o in enumerate(installed + sinks):
        for ci, off, cnt in o.blocks():
            tri = o.idx[off:off + cnt].reshape(-1, 3)
            tgt_pos.append(o.vt[tri][:, :, :3])
            tgt_uv.append(o.vt[tri][:, :, 6:8])
            tgt_block.extend([(oi, ci)] * len(tri))
    if not tgt_pos:
        return {}, None
    targets = np.concatenate(tgt_pos)
    target_uvs = np.concatenate(tgt_uv)
    f_tris, f_block = [], []
    for o in full:
        for _, off, cnt in o.blocks():
            tri = o.idx[off:off + cnt].reshape(-1, 3)
            f_block.extend([len(f_tris)] * len(tri))
            f_tris.append(o.vt[tri])
    if not f_tris:
        return {}, None
    full_tris = np.concatenate(f_tris)
    # Each full triangle stays with the reduced blocks cut from its own full block (see assign_by_parent).
    tgt_id = {b: i for i, b in enumerate(dict.fromkeys(tgt_block))}
    owner, dist, orphans = assign_by_parent(full_tris[:, :, :3], np.array(f_block), targets,
                                            np.array([tgt_id[b] for b in tgt_block]), tol)
    # The installed objects do not carry the full mesh's UVs: decal baking and the
    # atlas moved them, so a restored triangle must take the UV of the surface it
    # lands on rather than the one it arrived with (#95, #102).
    placed = np.flatnonzero(owner >= 0)
    for start in range(0, len(placed), 200_000):
        rows = placed[start:start + 200_000]
        own = owner[rows]
        tri_pos, tri_uv = targets[own], target_uvs[own]
        for corner in range(3):
            full_tris[rows, corner, 6:8] = surface_uv(full_tris[rows, corner, :3], tri_pos, tri_uv)

    per_block = {}
    for t, own in enumerate(owner):
        if own >= 0:
            per_block.setdefault(tgt_block[own], []).append(t)
    out, kept_blocks, restored_blocks, before, after = {}, 0, 0, 0, 0
    for oi, o in enumerate(installed):
        vts, idx, tris = [], [], {}
        for ci, off, cnt in o.blocks():
            start = len(idx)
            mine = per_block.get((oi, ci))
            before += cnt // 3
            if mine:
                restored_blocks += 1
                verts = full_tris[mine].reshape(-1, 8)
            else:
                kept_blocks += 1
                verts = o.vt[o.idx[off:off + cnt]]
            base = len(vts)
            vts.extend(verts)
            idx.extend(range(base, base + len(verts)))
            tris[ci] = f'TRIS {start} {len(verts)}'
            after += len(verts) // 3
        out[o.path] = (np.array(vts), idx, tris)
    sink_count = sum(1 for t, own in enumerate(owner) if own >= 0 and tgt_block[own][0] >= len(installed))
    stats = dict(texture=installed[0].texture, full=len(full_tris), matched=int((owner >= 0).sum()), sinked=sink_count,
                 unmatched=int((owner < 0).sum()), orphans=orphans, before=before, after=after, restored_blocks=restored_blocks,
                 kept_blocks=kept_blocks, median_mm=float(np.median(dist[owner >= 0]) * 1000) if (owner >= 0).any() else None)
    return out, stats


# Same rectangles as msfs2xp-aircraft tools/optimize/ife_screens.py: those faces live in a380_cabin_ife_N.obj.
SCREENS = {
    'A380X_YC_SEAT_ALBEDO_KE7E7E7.DDS': [(678, 897, 1538, 1648, 2048), (678, 897, 1708, 1818, 2048), (680, 900, 1908, 2018, 2048)],
    'A380X_SUITES_ALBEDO_KE7E7E7.DDS': [(262, 346, 612, 668, 1024), (386, 470, 724, 778, 1024), (805, 888, 602, 660, 1024)],
}


def strip_screens(texture, vt, idx, tris):
    """Drop the IFE screen faces the installed a380_cabin_ife objects already draw; returns new idx, tris and the count dropped."""
    rects = SCREENS.get(texture)
    if not rects:
        return idx, tris, 0
    idx = np.array(idx, dtype=np.int64)
    new_idx, new_tris, dropped = [], {}, 0
    for ci, line in tris.items():
        _, off, cnt = line.split()
        t = idx[int(off):int(off) + int(cnt)].reshape(-1, 3)
        c = vt[t][:, :, 6:8].mean(1)
        screen = np.zeros(len(t), dtype=bool)
        for x0, x1, y0, y1, size in rects:
            u0, u1, v0, v1 = x0 / size, x1 / size, 1 - y1 / size, 1 - y0 / size
            screen |= (c[:, 0] > u0) & (c[:, 0] < u1) & (c[:, 1] > v0) & (c[:, 1] < v1)
        keep = t[~screen].reshape(-1)
        dropped += int(screen.sum())
        new_tris[ci] = f'TRIS {len(new_idx)} {len(keep)}'
        new_idx.extend(keep.tolist())
    return new_idx, new_tris, dropped


def weld(vt, idx):
    """Merge identical vertices so the file is no bigger than it must be."""
    if len(vt) == 0:
        return vt, idx
    keys = np.round(vt, 6)
    uniq, inverse = np.unique(keys, axis=0, return_inverse=True)
    return uniq, inverse.reshape(-1)[np.array(idx, dtype=np.int64)].tolist()


def main():
    inst_dir, full_dir, out_dir = sys.argv[1:4]
    tol = float(sys.argv[sys.argv.index('--tol') + 1]) if '--tol' in sys.argv else 0.05
    report = sys.argv[sys.argv.index('--report') + 1] if '--report' in sys.argv else None
    os.makedirs(out_dir, exist_ok=True)
    inst, full, sinks, siblings = {}, {}, [], {}
    for f in sorted(os.listdir(inst_dir)):
        mood = MOOD.match(f)
        if mood and mood.group(2) != '0':
            siblings.setdefault(mood.group(1).lower(), []).append(Obj(os.path.join(inst_dir, f)))
        elif COCKPIT.match(f) or mood:
            o = Obj(os.path.join(inst_dir, f))
            inst.setdefault(o.texture, []).append(o)
        elif SINKS.match(f):
            sinks.append(Obj(os.path.join(inst_dir, f)))
    for f in sorted(os.listdir(full_dir)):
        if COCKPIT.match(f):
            o = Obj(os.path.join(full_dir, f))
            full.setdefault(o.texture, []).append(o)
    stats = []
    for tex, objs in sorted(inst.items()):
        src = full.get(tex)
        if not src:
            continue
        n_inst = sum(cnt for o in objs for _, _, cnt in o.blocks()) // 3
        n_full = sum(cnt for o in src for _, _, cnt in o.blocks()) // 3
        if n_full <= n_inst * 1.02:
            continue
        if any(o.lines or o.lights for o in objs):
            stats.append(dict(texture=tex, skipped='has lines or lights'))
            continue
        tex_sinks = [s for s in sinks if s.texture == tex]
        out, st = restore(objs, src, tex_sinks, tol)
        written = []
        for path, (vt, idx, tris) in out.items():
            o = next(x for x in objs if x.path == path)
            had = sum(cnt for _, _, cnt in o.blocks())
            if not had or len(idx) <= had * 1.02:
                continue
            vt, idx = weld(vt, idx)
            idx, tris, screens = strip_screens(tex, vt, idx, tris)
            if screens:
                st['screens_dropped'] = st.get('screens_dropped', 0) + screens
            write(o, os.path.join(out_dir, os.path.basename(path)), vt, idx, tris)
            written.append(os.path.basename(path))
            mood = MOOD.match(os.path.basename(path))
            if mood:
                order = [line for _, line in sorted(tris.items())]
                for sib in siblings.get(mood.group(1).lower(), []):
                    blocks = [ci for ci, _, _ in sib.blocks()]
                    if len(blocks) != len(order):
                        st.setdefault('mood_mismatch', []).append(os.path.basename(sib.path))
                        continue
                    write(sib, os.path.join(out_dir, os.path.basename(sib.path)), vt, idx, dict(zip(blocks, order)))
                    written.append(os.path.basename(sib.path))
        st['objects'] = written
        stats.append(st)
        print(f"{tex[:48]:48} {st['before']:>8} -> {st['after']:>8}  matched {st['matched']}/{st['full']}  unmatched {st['unmatched']}  kept blocks {st['kept_blocks']}", flush=True)
    if report:
        json.dump(stats, open(report, 'w'), indent=1)


if __name__ == '__main__':
    main()
