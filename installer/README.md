# A380 for X-Plane 12 Installer

The Windows installer for the A380 for X-Plane 12 (ported from the FlyByWire A380X). It is a fork of the
[FlyByWire Installer](https://github.com/flybywiresim/installer).

- `src/`: the Electron app (TypeScript, React, Redux, built with electron-vite). It shows the UI and starts the engine.
- `engine/`: `a380x-xp-engine.exe` (Rust). It does the real work: downloads, checks, install, update, uninstall,
  liveries and textures. The app talks to it in `src/main/XPlaneEngine.ts`.

## Develop

Needs NodeJS 20 and Rust.

```shell
npm install
cd engine && cargo build --release && cp target/release/a380x-xp-engine.exe ../extraResources/ && cd ..
npm run dev
```

The engine also runs on its own; run it with no arguments for its commands.

## Release

```shell
npm run package:win
```

This builds `dist/A380-for-X-Plane-12-Installer-<version>-x64.exe`, with the engine from `extraResources/` inside it.
`distribution/publish.sh` at the repository root then packages the aircraft and publishes the GitHub release with the
installer attached. Installed copies update themselves from that release.
