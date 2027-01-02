# A380 `.acf` flight & geometry mods (Robb)

Follow-up to **Issue #137** (*Landing gear tilt and new wing values*).

First of all: thank you for picking up the `main.lua` eagle-claw bogie fix in **v1.0.30** — it works nicely. This folder contains the **remaining `.acf` mods** that we developed and tested in X-Plane 12, grouped and explained below so you can decide which ones to integrate.

## What is in this folder
- `A380.acf` — the modified aircraft file as saved in Plane Maker (reference for exact values).
- `RESUMEN.md` — this summary.

> **Integration note:** The repo builds `a380.acf` from `tools/acf_build.py` + `tools/acf_decisions.py` and ships an `XP-ACF-PATCH` against X-Plane's A330 template. Also, this `A380.acf` was saved in Plane Maker from an older (~1.0.27) build, so it still carries older hydraulic index numbering (`_hyd_*`), older electrical/engine defaults (e.g. `_num_batteries` 3 vs current 4, `_bypass_ratio` 5.0 vs 8.41) and Plane Maker-recalculated mesh/rib values. **Please cherry-pick the specific parameters below into the build scripts rather than dropping this file directly into a release.** Values marked "installed" below refer to our current official X-Plane installation for comparison.

## 1. Wing airfoils, incidence and lift at low speed (Vref stability)
**Goal:** fix the erratic behavior on short final when approaching Vref (the aircraft was stable again around 180 kt). Previously the outer/tip wing sections produced too little lift below ~200 kt.

- **Airfoils:** whole wing set to `Boeing Mid (high subsonic).afl` — except the outermost tip foil (`_afl_file_3` on sections 6 and 7), which stays `Boeing Tip (high subsonic).afl`. Root foil 1 stays `Boeing Root (high subsonic).afl` on sections 0/1. (In the installed build, sections 4–7 used `Boeing Tip` for foil 1.)
  - Sections 2–5: `_afl_file_1/2/3` all `Boeing Mid (high subsonic).afl`.
  - Sections 6/7: `_afl_file_1` and `_afl_file_2` = `Boeing Mid`, `_afl_file_3` = `Boeing Tip`.
- **Incidence / washout adjusted** so the outer wing sections carry lift instead of running out below ~200 kt:
  - Root sections 0/1 incidence array: `1.92, 1.75, 1.70, 1.60, 1.50, 1.40, 1.30, 1.20, 1.10, 1.00` deg (installed went down to `~0.47` at index 9).
  - Mid-outer section 4: `_incidence/0` = `0.30` deg, `_incidence/5` = `-0.20` deg, `_incidence/9` = `-0.60` deg (installed `-0.74`, `-1.67`, `-2.41`).
  - Section 2/3: `_incidence/0` = `0.90`, `/5` = `0.40`, `/9` = `0.00`.
- **Dihedral:** inner/mid sections 0–3 `_dihed_design` = `7.5` deg (installed `5.6`); sections 4–7 remain `5.6` deg.

## 2. Ailerons: root chord authority and smooth blend (no step at 190 kt)
**Goal:** more authority at the aileron root, and a smooth transition between aileron 1 and aileron 2 so there is no abrupt jump around 190 kt.

- `acf/_ailn1_cratR` = `0.30` and `acf/_ailn1_cratT` = `0.30` (installed `0.203` / `0.175`).
- `acf/_ailn2_cratR` = `0.30` and `acf/_ailn2_cratT` = `0.30` (installed `0.175` / `0.168`).
- `acf/_ailn2_up` = `30` deg, `acf/_ailn2_dn` = `30` deg (installed `25` deg; `ailn1` stays `30` deg).
- **Step removed:** `acf/_ailn2_v1` = `190` kt, `acf/_ailn2_v2` = `250` kt (installed `v2` = `195` kt) — aileron 2 now blends in gradually from 190 to 250 kt instead of stepping in by 195 kt.
- Spanwise rib mapping: `_wing/4` `_ailn1` active on ribs 6–9; `_wing/6` `_ailn2` active on ribs 0–4.

## 3. Rudder 1 and Rudder 2 (as named by the plugin), with more authority
**Goal:** use `rudd1` and `rudd2` matching how the plugin addresses them, and give both more authority.

- Fin (`_wing/10`) ribs 5–9 reassigned to `_rudd2` (in installed they were on `_rudd1`): `_rudd1/5..9` = `0`, `_rudd2/5..9` = `1`.
- `acf/_rudd2_lf` = `30` deg, `acf/_rudd2_rt` = `30` deg (installed `0`).
- Chord ratios: `acf/_rudd1_cratR` = `0.33`, `acf/_rudd1_cratT` = `0.33`, `acf/_rudd2_cratR` = `0.33`, `acf/_rudd2_cratT` = `0.33` (installed rudd1 `0.26`/`0.34`, rudd2 `0`).
- `acf/_rudd_def_time` = `0.05` s (installed `0.50` s).
- Note: hydraulics index for rudder (`_wing/10/_rudd1_hyd0123` = 6 in our older file vs 7 installed) should be mapped to the current build's index scheme.

## 4. Horizontal stabilizer: H1 and H2 with independent hydraulics
**Goal:** enable both elevator channels (`elev1` and `elev2`) on separate hydraulic systems, as on the real aircraft.

- Both surfaces enabled on the H-stab sections:
  - `_wing/8`: `_elev1_hyd0123` = `5`, `_elev2_hyd0123` = `6` (installed `elev2` = `0`, disabled).
  - `_wing/9`: `_elev1_hyd0123` = `3`, `_elev2_hyd0123` = `5` (installed `elev2` = `0`).
- Chord ratios and travel: `acf/_elev1_cratR/T` = `0.33` (installed `0.175`), `acf/_elev2_cratR/T` = `0.33` (installed `0`), `acf/_elev2_up` / `_elev2_dn` = `30` deg (installed `0`).
- Note: remap hyd indices (`3`, `5`, `6` above come from the older numbering) to current GREEN/YELLOW indices in `acf_decisions.py`.

## 5. Winglets modelled in `.acf` and tip fences
Added new winglet surfaces `_wing/14` and `_wing/15` (absent in the official file), and repositioned/reshaped tip surfaces `_wing/12` and `_wing/13`:

| Parameter | `_wing/14` & `_wing/15` (new winglets) | `_wing/12` & `_wing/13` (mod) | `_wing/12` & `_wing/13` (installed) |
|---|---|---|---|
| `_part_x` | `130` (14), `-130` (15) ft | `±130` ft | `±130.79` ft |
| `_part_y` | `13.4` ft | `13.5` ft | `3.5` ft |
| `_part_z` | `44.0` ft | `44.77` ft | `48.77` ft |
| `_Croot` | `8.1` ft | `6.89` ft | `3.889` ft |
| `_Ctip` | `4.0` ft | `3.0` ft | `3.889` ft |
| `_semilen_SEG` | `8.0` ft | `7.88` ft | `7.88` ft |
| `_sweep_design` | `30.0` deg | `37.8` deg | `17.81` deg |
| `_dihed_design` | `-90.0` deg | `90.0` deg | `90.0` deg |
| `_afl_file_1/2/3` | `NACA 0009 (symmetrical).afl` | `NACA 0009 (symmetrical).afl` | `NACA 0009` |
| `_incidence` | `0` deg all stations | `0` deg | `0` deg |

## 6. Pylon corrections (ENG 1 and ENG 4 pylons not touching the wing)
On outer pylons `_wing/32` (ENG 1 side) and `_wing/35` (ENG 4 side), they were hanging too low / offset so they did not meet the wing cleanly:

| Parameter | Mod (wings 32 & 35) | Installed (wings 32 & 35) |
|---|---|---|
| `_part_y` | `2.65` ft (raised to meet wing) | `0.0` ft |
| `_part_z` | `5.01` ft (moved ~8 ft forward/aligned) | `13.01` ft / `13.04` ft |

Inner pylons `_wing/33` and `_wing/34` position left unchanged.

## 7. Fuselage (body) protuberance correction
The fuselage had an excessive bulge/protuberance in its profile. Corrected the fuselage cross-section geometry (`_body/*/_geo_xyz` X/Y profile coordinates, ~800 vertex-coordinate changes in the attached `A380.acf`) to smooth out the cross-sections. Exact station-by-station values are in the reference `A380.acf`.

## 8. Pitch artificial stability ("art stab") — Airbus-like pitch behavior
Enabled X-Plane's pitch artificial stability so the aircraft stops porpoising ("bouncing" pitch oscillations) and behaves like a real Airbus with pitch damping/stability augmentation:

| Parameter | Mod | Installed |
|---|---|---|
| `acf/_ASlo_the_V` (low-speed threshold) | `180` kt | `0` kt (off) |
| `acf/_ASlo_thedot_k` (pitch-rate gain) | `0.0333` | `0.0` |
| `acf/_AShi_the_V` (high-speed threshold) | `181` kt | `1` kt |
| `acf/_AShi_alpha_k` (AoA feedback gain) | `0.0052` | `0.0` |
| `acf/_AShi_max_G` | `3.0` | `2.0` |
| `acf/_wing_damp_rat` | `1.0` | `1.1` |

*(Also present in the file from its baseline: `acf/_AShi_beta_k` = `0.006`, `_AShi_max_beta` = `10` deg for lateral SAS.)*

## 9. Main bogies stow into the fuselage (retraction geometry)
**Goal:** make the main (body) bogies fold **inwards and into the fuselage** when retracting. In the official file, the left and right main gears carried the **same positive sign** on the lateral retraction angle, so the right-hand gear was not mirrored and rotated the wrong way. These values fix the fold direction and angle.

### Body gear (`_gear/1` left, `_gear/2` right)

| Parameter | Mod | Official (compared earlier) |
|---|---|---|
| `_latR` (lateral retraction angle) | **+130° (left) / −130° (right)** — mirrored, folds inboard into the fuselage | `100°` on **both** sides (same sign, not mirrored) |
| `_lonR` (longitudinal retraction angle) | `0°` | `7°` |
| `_lonE` (longitudinal extension angle) | `0°` | `−10°` |
| `_axiR` (strut axial twist on retraction) | `16°` (both sides, in mod file) | — |
| `_gear_type` | `6` (six-wheel bogie; matches current `acf_decisions.py`) | `5` at the time |

### Wing gear (`_gear/3` left, `_gear/4` right)

| Parameter | Mod | Official (compared earlier) |
|---|---|---|
| `_latR` (lateral retraction angle) | **+100° (left) / −100° (right)** — mirrored | `80°` on **both** sides (same sign) |
| `_lonR` | `7°` | `7°` |
| `_lonE` | `0°` | `−10°` |
| `_leg_len` | `12.3` ft | `11.08` ft |

### Supporting nose/gear values in the same file
- Nose gear `_gear/0`: `_lonR` = `133°` (official `113°`), `_leg_len` = `9.7` ft (official `8.04` ft), `_gear_y` = `−3.5` ft (official `−5.03` ft), `_steerdeg_hispeed` = `20°` (official `6°`).
- Retraction cycle times `_gear/N/_cyc_time`: nose `17` s, body `19`/`17` s, wing `18`/`21` s.
- `acf/_use_cus_gear_defs` = `0` in this file (official had `1`), and `_gear/N/_gear_renders_geo` = `0` — the project's own objects/plugin draw the gear, so X-Plane's retraction mesh rendering stays off.
- Note: retraction angles (`_latR`, `_lonR`, `_axiR`) are **not** currently set in `tools/acf_decisions.py` (it only decides `_cyc_time`, `_tire_psi`, `_gear_type`, `_steerdeg_hispeed`, `_truck_*`), so these would need to be added there if you want them in the build.

---
*Documented together with Kimi (AI) to make integration easier. Tested in X-Plane 12 by Robb. Happy to answer questions or test a build!*
