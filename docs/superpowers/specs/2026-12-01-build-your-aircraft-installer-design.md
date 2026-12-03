# Build-your-aircraft packs and a native Rust installer

Two sub-projects, built in this order:

1. **Packs**: the release ships the choices below as separate packs, and the installer engine installs the combination a user picks.
2. **Installer**: a small native window (Rust, egui) around the engine, on Windows, macOS and Linux, replacing the Electron installer and the beta scripts.

## Choices

| Choice | Options | Default |
|---|---|---|
| Textures | 1K, 2K, 4K, 8K | 4K |
| Normal maps | 1K, 2K, 4K | 2K |
| Cockpit | Full, Decimated | Full |
| Cabin | Full, Decimated | Full |
| Sounds | FTSiM+, FlyByWire | FTSiM+ |

Textures and Sounds already exist. Normals, Cockpit and Cabin are new. All of them apply to the X-Plane 12 aircraft only; the X-Plane 11 aircraft takes no packs, so only Sounds applies there.

## Part 1: release packs

### What ships

| Choice | Delivered by | Extra download |
|---|---|---|
| Normals 1K | The engine shrinks the base aircraft's normal maps to 1024 px on the user's PC | None |
| Normals 2K | The base aircraft's normal maps | None |
| Normals 4K | Pack `normals-4k`: FlyByWire's normal maps at full source size, up to 4096 px | Yes |
| Cockpit Full | The base aircraft | None |
| Cockpit Decimated | Pack `cockpit-decimated`: replacement cockpit OBJs | Yes, small |
| Cabin Full | The base aircraft | None |
| Cabin Decimated | Pack `cabin-decimated`: replacement cabin OBJs | Yes, small |

- **The base aircraft is full detail.** The cockpit and cabin OBJs come straight from FlyByWire's models through the converter, with no reduction step anywhere in the build. A release gate compares each cockpit and cabin OBJ's nearest-LOD triangle count with the converter's fresh output and fails the release if any is lower.
- **Normal maps in the base are capped at 2048 px.** Maps already smaller keep their size.
- **Pack parts** are zips split at the same `PART_LIMIT` as the texture packs. Each pack's files are listed in the manifest with `component` set to the pack name (`normals-4k`, `cockpit-decimated`, `cabin-decimated`), alongside `textures-*`.

### Packaging

`tools/package_release.py` gets three options, built the same way as `--texture-pack`:

- `--normals-pack DIR` writes component `normals-4k`.
- `--cockpit-pack DIR` writes component `cockpit-decimated`.
- `--cabin-pack DIR` writes component `cabin-decimated`.

Passing any of them together with `--xp11` is an error, as `--texture-pack` is now.

A patch release that doesn't rebuild a pack finds it in an earlier release through the existing `pack_files` walk, so a pack only has to be uploaded when it changes.

### Making the decimated packs

`tools/decimate/decimate_interior.py` runs at packaging time only, never on a user's PC.

- **Input:** the base aircraft's cockpit and cabin OBJs. **Output:** the pack folder for each.
- **Error limit:** set per connected part, relative to that part's size, so screws, toggles and knobs keep their shape.
- **Skipped entirely:** objects using decal, text or label textures, matched by texture name (`*_DECAL*`, `*_TEXT*`, `*_SDF*`, `*_PACK*`), plus every object on a list of lettered parts.
- **Kept on every reduced part:** UV seams and hard-normal edges.
- **Self-check, after reducing:**
  - The tool refuses to write the pack if a part's bounding box moves by more than 0.5 mm.
  - It refuses if any part loses more than 1% of its UV-space area.
  - It refuses if any animation (`ANIM_*`) or attribute line differs from the input.
- **Report:** triangles before and after, per object and in total. It goes in the pack folder and is copied into the release notes.

## Part 1: engine

### Command line

`engine install` gets three options:

- `--normals 1024|2048|4096`
- `--cockpit full|decimated`
- `--cabin full|decimated`

Each defaults to the value installed last time, or to the default in the Choices table when nothing is installed yet.

### Install flow

1. **Packs to download** (`packs_for` extended):
   - `normals-4k` when normals are 4096.
   - `cockpit-decimated` when the cockpit is Decimated.
   - `cabin-decimated` when the cabin is Decimated.
2. **Laying the packs over the aircraft:** each pack is laid over the aircraft by the same code as the texture packs, and its files are recorded the same way.
3. **Normals 1K:** after the base is installed, every normal map (`*_NML.png`, `*_NORMAL*.png`) over 1024 px is resized to 1024 px with the existing `textures::resize`. Normal maps are resized without gamma conversion and renormalised.
4. **Switching back to a default:** Cockpit Full, Cabin Full or Normals 2K restores every file the pack had replaced. The files are taken from the release chain's aircraft zips through the existing range-download path (`chain::members` and `chain::http_range`), so only the changed files are fetched.
5. **Saving the choices:** they go in `fbw_xp_build.json` next to `fbw_xp_textures.txt`:

   ```json
   {"normals": 2048, "cockpit": "full", "cabin": "full"}
   ```

   An update reads this file, so it keeps the user's choices.

### Downloads

All downloads go through the release mirror (`installer/engine/src/mirror.rs` and `distribution/worker`), with GitHub Releases as the fallback.

## Part 2: installer window

```
┌ A380 for X-Plane ──────────────────────────────────── v0.3.0 ┐
│ Installed 1.0.5 · Latest 1.0.6                 [ Update ]    │
│                                                              │
│ Simulator   (•) X-Plane 12  ( ) X-Plane 11                   │
│ X-Plane     [ D:\...\X-Plane 12                  ] [Browse…] │
│                                                              │
│ Textures    ( ) 1K  ( ) 2K  (•) 4K  ( ) 8K                   │
│ Normals     ( ) 1K  (•) 2K  ( ) 4K                           │
│ Cockpit     (•) Full  ( ) Decimated                          │
│ Cabin       (•) Full  ( ) Decimated                          │
│ Sounds      (•) FTSiM+  ( ) FlyByWire                        │
│                                                              │
│ [ Liveries… ]            [ Uninstall ]   [ Install / Update ]│
│ [██████████████░░░░░░░░░░░░░░░░░]  41%  Downloading 4K pack  │
│ ┌ log ─────────────────────────────────────────────────────┐ │
│ └──────────────────────────────────────────────────────────┘ │
└──────────────────────────────────────────────────────────────┘
```

### Build

- **Crate:** `installer/native`, a Rust binary using `eframe`/`egui` with the `glow` (OpenGL) renderer. The window is fixed-size, small and rectangular, with only the controls in the mockup.
- **Outputs per release**, each a single file with no install step of its own:

  | OS | File |
  |---|---|
  | Windows | `A380-for-X-Plane-Installer-<version>-windows-x64.exe` |
  | macOS | `A380-for-X-Plane-Installer-<version>-macos.zip`, a universal (arm64 + x86_64) `.app`, signed ad hoc |
  | Linux | `A380-for-X-Plane-Installer-<version>-linux-x64`, an executable |

  `installer.json` lists each file's name and SHA-256: `{"version", "files": {"windows"|"macos"|"linux": {"name", "sha256"}}}`.
- **CI:** a GitHub Actions workflow (`.github/workflows/release-binaries.yml`) runs on each published release, or by hand.
  - **Windows and Linux runners:** build the installer for their OS.
  - **macOS runner:** builds the installer, and also the plugin as `mac.xpl` (universal, with the `machofix` repair from the beta script) plus the native screens library (PR #79's `mac-displays.yml`).
  - **Ubuntu 22.04 runner:** also builds the plugin as `lin.xpl` plus `liba380_displays-linux-x64.so`.
  - Every file built is attached to the release.
- **Plugin per OS:** the release manifest gets the components `plugin-mac` and `plugin-linux`. The engine installs the one for the OS it runs on into `plugins/fbw_a380_systems/64/`, next to the Windows `win.xpl` that is already in the aircraft zip. The beta scripts stay in the repo for developers.

### Engine as a library

- `installer/engine` becomes a library crate (`src/lib.rs`), with `main.rs` as a thin command-line front end over it.
- The window runs each engine command on a worker thread. `install::Ctx` gets a variant that sends each `Msg` (status, progress, log, done) over a channel. Each message calls `egui::Context::request_repaint`, and the window updates the progress bar, status text and log.
- The engine's Windows-only parts (the registry lookups in `amdb.rs`, the updater takeover) are behind `cfg(windows)`. X-Plane detection on macOS and Linux reads `~/Library/Preferences/x-plane_install_12.txt` and `~/.x-plane/x-plane_install_12.txt` respectively.

### Behaviour

- **Detection:** at start, the window runs the engine's `detect` and `status` and fills in the X-Plane folder, the installed version, the latest version and the saved choices.
- **X-Plane 11:** with X-Plane 11 selected, Textures, Normals, Cockpit and Cabin are greyed out.
- **Install / Update:** runs `install` with the chosen options. Every control is disabled while the engine runs.
- **Uninstall:** runs `uninstall` after a yes/no confirmation.
- **Liveries…:** opens a second window with a list view: each livery's name, a 2K/4K choice, whether it's installed, and Install and Remove buttons. It uses `liveries`, `livery-install` and `livery-remove`.
- **Self-update:** at start, the window reads the newest `installer.json` from the mirror's `releases.json`. If that version is newer than its own, the **Update** button appears. The button:
  1. Downloads this OS's file.
  2. Checks its SHA-256.
  3. Renames the running executable (on macOS, the `.app`) to `.old`.
  4. Puts the new one in its place.
  5. Restarts.
  
  The next start deletes the `.old` copy.
- **macOS quarantine:** the `.app` is signed ad hoc, so the first launch needs right-click → Open. After that, the installer clears the quarantine flag on the plugin files it writes, so X-Plane can load them.

### Leaving Electron

The first release with the native installer also publishes an Electron `latest.yml` pointing at a final Electron build. That build's only job is to download the native exe, run it and exit, so every Electron user is moved over once. After that, the Electron code (`installer/src`, `package.json`) is removed from the repo.

## Testing

- **Engine unit tests:**
  - Pack selection for every combination of choices.
  - Choices are saved and read back.
  - Normals 1K resize on PNG and DDS normal maps.
  - Switching a choice back restores the replaced files.
  - The decimation tool's self-checks, run on a fixture OBJ.
- **Packaging gate:** cockpit and cabin triangle counts in the base aircraft are at least the converter's fresh output.
- **Native installer:** a smoke test runs the window's engine thread against a test release served from a local HTTP server, with the mirror URL overridden by an environment variable, and checks the messages it sends.
- **By hand:** a full install of each choice into a scratch X-Plane folder, then an update that keeps the choices, before anything goes to users.
