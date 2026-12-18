"""Tests for restore_full.py: run with `python -m pytest tools/interior_packs`."""
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import restore_full as rf


def write_obj(path: Path, tris, uv_box):
    """One TRIS block over the unit quad on y=0, its UVs inside `uv_box` = (u0, v0, size)."""
    u0, v0, size = uv_box
    verts, idx = [], []
    for tri in tris:
        for x, z in tri:
            verts.append((x, 0.0, z, u0 + x * size, v0 + z * size))
            idx.append(len(verts) - 1)
    body = [f"VT {x:.6f} {y:.6f} {z:.6f} 0.000000 1.000000 0.000000 {u:.6f} {v:.6f}" for x, y, z, u, v in verts]
    body += [f"IDX {i}" for i in idx]
    text = ["I", "800", "OBJ", "TEXTURE tex.dds", f"POINT_COUNTS {len(verts)} 0 0 {len(idx)}"]
    text += body + [f"TRIS 0 {len(idx)}"]
    path.write_text("\n".join(text) + "\n", encoding="utf-8", newline="\n")
    return rf.Obj(str(path))


# The installed quad, two triangles. The full mesh is the same surface cut into eight.
COARSE = [((0, 0), (1, 0), (1, 1)), ((0, 0), (1, 1), (0, 1))]
FINE = []
for i in range(2):
    for j in range(2):
        x0, z0, h = i * 0.5, j * 0.5, 0.5
        FINE += [((x0, z0), (x0 + h, z0), (x0 + h, z0 + h)), ((x0, z0), (x0 + h, z0 + h), (x0, z0 + h))]


def test_restored_triangles_take_the_installed_surfaces_uvs(tmp_path):
    """#95/#102: decal baking moves the installed objects' UVs, so the full mesh's own
    UVs point somewhere else in the atlas and the restored parts drew the wrong pixels."""
    installed = write_obj(tmp_path / "a380_cockpit_001.obj", COARSE, (0.70, 0.70, 0.25))
    full = write_obj(tmp_path / "full.obj", FINE, (0.05, 0.05, 0.25))

    out, stats = rf.restore([installed], [full], [], 0.05)

    assert stats["matched"] == len(FINE), "every full triangle should land on the quad"
    (vt, idx, _), = out.values()
    uvs = vt[:, 6:8]
    assert len(vt) == len(FINE) * 3, "the full mesh's triangles are the ones written out"
    # The UVs must come from the installed quad's box, not the full mesh's.
    assert uvs.min() >= 0.70 - 1e-6 and uvs.max() <= 0.95 + 1e-6, f"UVs left the installed box: {uvs.min()}..{uvs.max()}"
    # Each vertex keeps the UV the installed quad carries at that position.
    for (x, _y, z, *_rest), (u, v) in zip(vt[:, :3], uvs):
        assert abs(u - (0.70 + x * 0.25)) < 1e-4 and abs(v - (0.70 + z * 0.25)) < 1e-4


def test_positions_and_normals_still_come_from_the_full_mesh(tmp_path):
    installed = write_obj(tmp_path / "a380_cockpit_002.obj", COARSE, (0.70, 0.70, 0.25))
    full = write_obj(tmp_path / "full.obj", FINE, (0.05, 0.05, 0.25))
    out, _ = rf.restore([installed], [full], [], 0.05)
    (vt, _idx, _tris), = out.values()
    # The fine mesh has vertices at the half-way points; the coarse one does not.
    assert any(abs(x - 0.5) < 1e-6 for x in vt[:, 0]), "the full mesh's extra detail is kept"
    assert all(abs(n - 1.0) < 1e-6 for n in vt[:, 4]), "normals come from the full mesh"
