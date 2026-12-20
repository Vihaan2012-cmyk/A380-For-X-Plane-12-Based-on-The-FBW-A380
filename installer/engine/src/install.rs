use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub struct Answers {
    pub xplane: PathBuf,
    pub msfs_package: Option<PathBuf>,
    pub livery: Option<PathBuf>,
    pub sasl: Option<PathBuf>,
    pub sound_pack: Option<PathBuf>,
    pub converter: Option<PathBuf>,
    pub repo: String,
    pub cockpit_cap: Option<u32>,
    pub textures: Option<u32>,
    pub clean: bool,
    pub xplane12: Option<PathBuf>,
    /// The sounds picked in the installer; None leaves the FTSiM+ pack as every release before installed it.
    pub sounds: Option<Sounds>,
    /// Write the pick into the aircraft's settings even when the EFB already holds one.
    pub sounds_apply: bool,
    /// Normal maps, cockpit and cabin; None keeps what is installed.
    pub build: Option<Build>,
}

/// The build-your-aircraft choices beyond the texture size, saved beside the installed version.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Build {
    /// 1024 or 4096; 0 leaves the normal maps as the release ships them.
    #[serde(default)]
    pub normals: u32,
    #[serde(default)]
    pub cockpit_full: bool,
    #[serde(default)]
    pub cabin_full: bool,
}

pub const PACK_NORMALS_4K: &str = "normals-4k";
pub const PACK_COCKPIT_FULL: &str = "cockpit-full";
pub const PACK_CABIN_FULL: &str = "cabin-full";
const BUILD_FILE: &str = "fbw_xp_build.json";
/// Which pack files each component was installed from, so a pack rebuilt on a
/// later release is noticed.
const PACKS_FILE: &str = "fbw_xp_packs.json";

impl Build {
    /// The packs this build lays over the aircraft, in order.
    pub fn packs(self) -> Vec<&'static str> {
        let mut v = Vec::new();
        if self.cockpit_full {
            v.push(PACK_COCKPIT_FULL);
        }
        if self.cabin_full {
            v.push(PACK_CABIN_FULL);
        }
        if self.normals >= FULL_TEXTURES {
            v.push(PACK_NORMALS_4K);
        }
        v
    }

    /// This build without one pack's choice, for a release that does not carry it.
    pub fn without(mut self, component: &str) -> Build {
        match component {
            PACK_COCKPIT_FULL => self.cockpit_full = false,
            PACK_CABIN_FULL => self.cabin_full = false,
            PACK_NORMALS_4K => self.normals = 0,
            _ => {}
        }
        self
    }

    /// Whether going from `self` to `next` takes away files a pack replaced, which only a fresh base gives back.
    pub fn needs_base_again(self, next: Build) -> bool {
        (self.cockpit_full && !next.cockpit_full) || (self.cabin_full && !next.cabin_full) || (self.normals >= FULL_TEXTURES && next.normals == 0)
    }
}

/// The checksums of the pack files the aircraft holds, by component.
///
/// `Build` records only which packs the user chose, so a pack rebuilt and
/// published again - as the full interior packs were, to fix geometry that
/// landed in the wrong part - looked identical to one already installed and
/// was never fetched. Comparing what the release offers against this says
/// whether the files themselves changed (#102, #95).
pub fn installed_packs(xplane: &Path) -> BTreeMap<String, Vec<String>> {
    std::fs::read_to_string(xplane.join(aircraft_dir()).join(PACKS_FILE)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

/// What `installed_packs` should say once `files` are installed.
pub fn pack_checksums(files: &[&ReleaseFile]) -> BTreeMap<String, Vec<String>> {
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for f in files {
        out.entry(f.component.clone()).or_default().push(f.sha256.clone());
    }
    out.values_mut().for_each(|v| v.sort());
    out
}

pub fn installed_build(xplane: &Path) -> Option<Build> {
    installed_version(xplane)?;
    Some(std::fs::read_to_string(xplane.join(aircraft_dir()).join(BUILD_FILE)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sounds {
    Fbw,
    Ftsim,
}

impl Sounds {
    pub fn parse(text: &str) -> Option<Sounds> {
        match text.trim().to_ascii_lowercase().as_str() {
            "fbw" | "flybywire" => Some(Sounds::Fbw),
            "ftsim" | "ftsim+" => Some(Sounds::Ftsim),
            _ => None,
        }
    }

    fn setting(self) -> &'static str {
        match self {
            Sounds::Fbw => "FBW",
            Sounds::Ftsim => "FTSIM",
        }
    }
}

/// The FTSiM+ step of the last release, kept so the pack can be fetched later without a new release.
const SOUND_PACK_STEP: &str = "fmod/sound_pack_step.json";
const SOUND_SETTING: &str = "soundSource";

pub enum Msg {
    Status(String),
    Log(String),
    Progress(f64),
    Done(Result<String, String>),
}

#[derive(Deserialize)]
struct Manifest {
    version: String,
    #[serde(default)]
    notes: String,
    files: Vec<ReleaseFile>,
    #[serde(default)]
    chain: Vec<ChainEntry>,
    /// The release whose pack assets this one wants, when it carries none itself.
    #[serde(default)]
    packs_from: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ChainEntry {
    pub version: String,
    #[serde(default = "full")]
    pub kind: String,
    pub files: Vec<ReleaseFile>,
    #[serde(default)]
    pub deleted: Vec<String>,
}

fn full() -> String {
    "full".to_owned()
}

#[derive(Clone, Debug, Deserialize)]
pub struct ReleaseFile {
    pub name: String,
    pub size: u64,
    pub sha256: String,
    #[serde(default)]
    pub component: String,
    #[serde(skip)]
    pub url: String,
}

#[derive(Debug)]
pub struct Release {
    pub version: String,
    pub notes: String,
    pub files: Vec<ReleaseFile>,
    pub chain: Vec<ChainEntry>,
    pub packs_from: String,
}

#[derive(Deserialize)]
struct GhRelease {
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

#[derive(Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
}

/// Every request goes through this agent: a connection that stops sending
/// for a minute is an error the user sees, not a download frozen forever.
pub(crate) fn http() -> &'static ureq::Agent {
    static AGENT: std::sync::OnceLock<ureq::Agent> = std::sync::OnceLock::new();
    AGENT.get_or_init(|| ureq::AgentBuilder::new().timeout_connect(std::time::Duration::from_secs(30)).timeout_read(std::time::Duration::from_secs(60)).build())
}

pub fn github_get(url: &str) -> Result<ureq::Response, String> {
    get_once(url).or_else(|e| crate::mirror::github_twin(url).map_or(Err(e), |twin| get_once(&twin)))
}

fn get_once(url: &str) -> Result<ureq::Response, String> {
    http().get(url)
        .set("User-Agent", "fbw-a380x-installer")
        .set("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| match e {
            ureq::Error::Status(404, _) => format!("{url}: not found (the GitHub repository is private or was renamed)"),
            ureq::Error::Status(403, _) => format!("{url}: GitHub refused the request (rate limit: try again in an hour)"),
            e => format!("{url}: {e}"),
        })
}

/// The newest published release that carries `marker`: the marker's URL and every (asset name, URL).
pub fn pick_release(releases_json: &str, marker: &str) -> Result<(String, Vec<(String, String)>), String> {
    let releases: Vec<GhRelease> = serde_json::from_str(releases_json).map_err(|e| format!("GitHub's release list: {e}"))?;
    let release = releases
        .into_iter()
        .filter(|r| !r.draft && (prereleases_allowed() || !r.prerelease))
        .find(|r| r.assets.iter().any(|a| a.name == marker))
        .ok_or_else(|| format!("no release on GitHub has a {marker} yet"))?;
    let marker_url = release.assets.iter().find(|a| a.name == marker).map(|a| a.browser_download_url.clone()).unwrap_or_default();
    Ok((marker_url, release.assets.into_iter().map(|a| (a.name, a.browser_download_url)).collect()))
}

/// `pick_release` over the release list (the mirror's first, GitHub's as the fallback); returns the marker file's text and the assets.
pub fn newest_release_with(repo: &str, marker: &str) -> Result<(String, Vec<(String, String)>), String> {
    let list = crate::mirror::release_list(repo)?;
    let (url, assets) = pick_release(&list, marker)?;
    let text = github_get(&url)?.into_string().map_err(|e| format!("{marker}: {e}"))?;
    Ok((text, assets))
}

/// The newest release of the chosen channel: that channel's own build when one
/// exists, and the stable release when it does not, so a channel with nothing
/// published yet still installs.
pub fn latest_release(repo: &str) -> Result<Release, String> {
    let (text, assets) = match channel_manifest_name() {
        Some(marker) => match newest_release_with(repo, marker) {
            Ok(found) => found,
            Err(_) => newest_release_with(repo, manifest_name())?,
        },
        None => newest_release_with(repo, manifest_name())?,
    };
    release_from(&text, &assets, repo)
}

pub fn release_from(manifest_json: &str, assets: &[(String, String)], repo: &str) -> Result<Release, String> {
    let manifest: Manifest = serde_json::from_str(manifest_json).map_err(|e| format!("manifest.json: {e}"))?;
    let mut files = Vec::new();
    for mut f in manifest.files {
        f.url = assets
            .iter()
            .find(|(n, _)| *n == f.name)
            .map(|(_, u)| u.clone())
            .ok_or_else(|| format!("the release lists {} but GitHub has no such file", f.name))?;
        files.push(f);
    }
    let mut chain = manifest.chain;
    if chain.is_empty() {
        let aircraft = files.iter().filter(|f| wanted(f)).cloned().collect();
        chain.push(ChainEntry { version: manifest.version.clone(), kind: full(), files: aircraft, deleted: Vec::new() });
    } else {
        for entry in &mut chain {
            for f in &mut entry.files {
                f.url = crate::mirror::file_url(repo, &format!("v{}", entry.version), &f.name);
            }
        }
    }
    Ok(Release { version: manifest.version, notes: manifest.notes, files, chain, packs_from: manifest.packs_from })
}

/// Which releases to apply: `(wipe, first)`. An install whose version is in
/// the chain takes only the patches after it; anything else (no install, one
/// older than the chain's base, or a clean reinstall asked for) is removed
/// with every trace and rebuilt from the base.
pub fn plan(chain: &[ChainEntry], installed: Option<&str>, clean: bool) -> (bool, usize) {
    match installed.filter(|_| !clean).and_then(|v| chain.iter().position(|e| e.version == v)) {
        Some(i) => (false, i + 1),
        None => (true, 0),
    }
}

/// A path from a patch's deleted list, inside the aircraft folder only.
fn inside(aircraft: &Path, rel: &str) -> Option<PathBuf> {
    let rel = Path::new(rel);
    if rel.as_os_str().is_empty() || rel.is_absolute() || rel.components().any(|c| !matches!(c, std::path::Component::Normal(_))) {
        return None;
    }
    Some(aircraft.join(rel))
}

/// Removes the aircraft and everything it and XPHFBW leave elsewhere:
/// X-Plane's `Output/preferences/fbw_a380x_*` and `xphfbw.json*`,
/// `Output/fbw-a380x`, `%LOCALAPPDATA%/XPHFBW`, and earlier downloads in
/// `temp` (all but `keep`, this run's own). The updater may be the program
/// running, which Windows will not delete, so it is moved to `OLD_UPDATER`
/// first. The preferences (the user's EFB and airframe settings) go only
/// when `prefs` is set: on uninstall and on a clean reinstall asked for.
/// Returns what it removed.
pub fn wipe_traces(xplane: &Path, local_appdata: Option<&Path>, temp: &Path, keep: &Path, prefs: bool) -> Result<Vec<PathBuf>, String> {
    let mut removed = Vec::new();
    let mut gone = |p: PathBuf| -> Result<(), String> {
        let r = if p.is_dir() { std::fs::remove_dir_all(&p) } else { std::fs::remove_file(&p) };
        match r {
            Ok(()) => {
                removed.push(p);
                Ok(())
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("could not remove {}: {e}", p.display())),
        }
    };
    for dir in if xp11() { &[AIRCRAFT_DIR_XP11][..] } else { &[AIRCRAFT_DIR, LEGACY_AIRCRAFT_DIR][..] } {
        let updater = xplane.join(dir).join(UPDATER_NAME);
        if updater.exists() {
            let old = xplane.join(OLD_UPDATER);
            let _ = std::fs::create_dir_all(xplane.join("Output"));
            let _ = std::fs::remove_file(&old);
            std::fs::rename(&updater, &old).map_err(|e| format!("could not move {} out of the way: {e}", updater.display()))?;
        }
        gone(xplane.join(dir))?;
    }
    let prefs_dir = xplane.join("Output").join("preferences");
    if let Some(entries) = std::fs::read_dir(&prefs_dir).ok().filter(|_| prefs) {
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().to_ascii_lowercase();
            if name.starts_with("fbw_a380x_") || name.starts_with("xphfbw.json") {
                gone(e.path())?;
            }
        }
    }
    gone(xplane.join("Output").join("fbw-a380x"))?;
    if let Some(local) = local_appdata {
        gone(local.join("XPHFBW"))?;
    }
    if let Ok(entries) = std::fs::read_dir(temp) {
        for e in entries.flatten() {
            if e.file_name().to_string_lossy().starts_with("fbw-a380x-xp-") && e.path() != keep {
                gone(e.path())?;
            }
        }
    }
    Ok(removed)
}

#[derive(Default, serde::Serialize, Deserialize)]
pub struct Remembered {
    pub xplane: Option<PathBuf>,
    pub converter: Option<PathBuf>,
    pub cockpit_cap: Option<u32>,
}

/// Where a user's own program data goes on this system.
pub fn data_home() -> Option<PathBuf> {
    if cfg!(windows) {
        return std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    }
    let home = PathBuf::from(std::env::var_os("HOME")?);
    if cfg!(target_os = "macos") {
        return Some(home.join("Library").join("Application Support"));
    }
    Some(std::env::var_os("XDG_DATA_HOME").map_or_else(|| home.join(".local").join("share"), PathBuf::from))
}

fn remembered_path() -> Option<PathBuf> {
    Some(data_home()?.join("A380 for X-Plane 12").join(if xp11() { "installer-xp11.json" } else { "installer.json" }))
}

impl Remembered {
    pub fn load() -> Self {
        remembered_path().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }

    fn save(&self) {
        if let Some(p) = remembered_path() {
            if let Some(d) = p.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            let _ = std::fs::write(p, serde_json::to_string_pretty(self).unwrap_or_default());
        }
    }
}

pub(crate) const AIRCRAFT_DIR: &str = "Aircraft/A380 for X-Plane 12";
const AIRCRAFT_DIR_XP11: &str = "Aircraft/A380 for X-Plane 11";

static XP11: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// X-Plane 11 instead of 12: its own aircraft folder, release files and settings.
pub fn set_xp11(on: bool) {
    XP11.store(on, std::sync::atomic::Ordering::Relaxed);
}

pub fn xp11() -> bool {
    XP11.load(std::sync::atomic::Ordering::Relaxed)
}

static CHANNEL: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// Which release chain an install follows. A chain is picked by its own marker
/// file, so a stable install can never be handed a test build, and each
/// channel's version string stays out of the others' chains.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Channel {
    /// The published releases everyone gets.
    Stable,
    /// Dev builds: whatever is being worked on, published as their own chain.
    Dev,
    /// Experimental builds: a change that needs flying before it can be a dev build.
    Experimental,
}

/// The channel named on the command line or in `FBW_XP_CHANNEL`; anything else is stable.
pub fn channel_from_name(name: &str) -> Channel {
    match name {
        n if n.eq_ignore_ascii_case("dev") => Channel::Dev,
        n if n.eq_ignore_ascii_case("experimental") || n.eq_ignore_ascii_case("exp") => Channel::Experimental,
        _ => Channel::Stable,
    }
}

pub fn set_channel(c: Channel) {
    CHANNEL.store(
        match c {
            Channel::Stable => 0,
            Channel::Dev => 1,
            Channel::Experimental => 2,
        },
        std::sync::atomic::Ordering::Relaxed,
    );
}

pub fn channel() -> Channel {
    match CHANNEL.load(std::sync::atomic::Ordering::Relaxed) {
        1 => Channel::Dev,
        2 => Channel::Experimental,
        _ => Channel::Stable,
    }
}

/// A test channel may install a GitHub prerelease; the stable channel never sees one.
fn prereleases_allowed() -> bool {
    channel() != Channel::Stable
}

/// The channel's marker, which only a release of that channel carries. None on stable.
pub fn channel_manifest_name() -> Option<&'static str> {
    match (channel(), xp11()) {
        (Channel::Stable, _) => None,
        (Channel::Dev, false) => Some("manifest-dev.json"),
        (Channel::Dev, true) => Some("manifest-xp11-dev.json"),
        (Channel::Experimental, false) => Some("manifest-experimental.json"),
        (Channel::Experimental, true) => Some("manifest-xp11-experimental.json"),
    }
}

pub(crate) fn aircraft_dir() -> &'static str {
    if xp11() { AIRCRAFT_DIR_XP11 } else { AIRCRAFT_DIR }
}

fn manifest_name() -> &'static str {
    if xp11() { "manifest-xp11.json" } else { "manifest.json" }
}

fn sim_name() -> &'static str {
    if xp11() { "X-Plane 11" } else { "X-Plane 12" }
}
const LEGACY_AIRCRAFT_DIR: &str = "Aircraft/FlyByWire A380X";
const UPDATER_NAME: &str = "FlyByWire A380X Updater.exe";
const OLD_UPDATER: &str = "Output/fbw-a380x-updater.old.exe";
const TAKEOVER: &str = "--takeover";

pub fn installed_version(xplane: &Path) -> Option<String> {
    std::fs::read_to_string(xplane.join(aircraft_dir()).join(VERSION_FILE)).ok().map(|v| v.trim().to_owned()).filter(|v| !v.is_empty())
}

#[cfg(not(windows))]
fn xplane_running() -> bool {
    std::process::Command::new("pgrep").args(["-x", "X-Plane"]).output().map(|o| o.status.success()).unwrap_or(false)
}

#[cfg(windows)]
fn xplane_running() -> bool {
    use std::os::windows::process::CommandExt;
    std::process::Command::new("tasklist")
        .args(["/FI", "IMAGENAME eq X-Plane.exe", "/NH"])
        .creation_flags(0x0800_0000)
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_ascii_lowercase().contains("x-plane.exe"))
        .unwrap_or(false)
}

/// `install.json` inside the release archive: what to do, in order.
#[derive(Deserialize)]
struct Steps {
    steps: Vec<Step>,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Step {
    /// Copy a folder from the archive into the aircraft folder.
    Copy { from: String, to: String },
    /// Run a program from the archive; `{xplane}`, `{aircraft}`,
    /// `{msfs_package}`, `{livery}`, `{sasl}` and `{release}` are filled in.
    /// Arguments containing `{livery}` are dropped when no livery was chosen.
    Run { program: String, args: Vec<String> },
    /// Copy files from the user's own MSFS package into the aircraft folder.
    CopyFromMsfs { from: String, files: Vec<String>, to: String },
    /// Install SASL, downloaded from 1-sim unless the user gave an archive
    /// (SASL is proprietary and never in a release): everything under the
    /// folder holding `64/win.xpl`, except SASL's sample module.
    Sasl {
        to: String,
        #[serde(default)]
        url: Option<String>,
        #[serde(default)]
        sha256: Option<String>,
    },
    /// Copy files from the user's own X-Plane into the aircraft folder.
    FromXplane { from: String, files: Vec<String>, to: String },
    /// Build an .acf from the user's own X-Plane aircraft file and the patch of this aircraft's own values.
    BuildAcf {
        template: String,
        patch: String,
        to: String,
        /// A second template in the user's X-Plane 12, for the X-Plane 11 aircraft.
        #[serde(default)]
        xplane12_template: Option<String>,
    },
    /// Download a file the release does not carry, checked against its SHA-256.
    Download { url: String, sha256: String, to: String },
    /// Install FTSiM+'s A380RR_Sp sound pack (demo, Peter Hager edition), from the user's Downloads or FTSiM+'s own download link: its banks with our dataref names, its GUIDs, and our .snd built on its own.
    SoundPack {
        #[serde(default)]
        url: Option<String>,
        #[serde(default)]
        zip_sha256: Option<String>,
        to: String,
        sha256: std::collections::BTreeMap<String, String>,
        banks: Vec<String>,
        copy: Vec<String>,
        renames: Vec<(String, String)>,
        snd_template: String,
        snd_patch: String,
        snd_to: String,
        #[serde(default)]
        snd_also: Vec<String>,
    },
}

const TEXT_PATCH_MAGIC: &str = "XP-TEXT-PATCH 1";

const ACF_PATCH_MAGIC: &str = "XP-ACF-PATCH 1";

const SASL_URL: &str = "https://1-sim.com/files/SASL-v3.23.3.zip";
const SASL_SHA256: &str = "f48d71adde3244e091c561ac6f9892b1dead3d98508d779ffb538224a50cceec";
const SOUND_PACK_URL: &str = "https://mega.nz/file/a4IUHByK#0a5HymbXbkhJYQfphs9SYyTBduyRgXJI36C3UiRtlJQ";
const SOUND_PACK_SHA256: &str = "e142a5c18629ac9dacb700e5e8ffdde11ae5bbef65b8e559c88de367cdfff0bb";

const VERSION_FILE: &str = "fbw_xp_installed_version.txt";
const TEXTURES_FILE: &str = "fbw_xp_textures.txt";
pub const FULL_TEXTURES: u32 = 4096;
pub const PACK_1K: &str = "textures-1k";
pub const PACK_2K: &str = "textures-2k";
pub const PACK_4K: &str = "textures-4k";
pub const PACK_8K: &str = "textures-8k";

/// One release's files for a pack component, addressed at that release.
fn packs_in_release(repo: &str, version: &str, component: &str, fetch: &impl Fn(&str) -> Result<String, String>) -> Vec<ReleaseFile> {
    let url = crate::mirror::file_url(repo, &format!("v{version}"), "manifest.json");
    let Ok(text) = fetch(&url) else { return Vec::new() };
    let Ok(manifest) = serde_json::from_str::<Manifest>(&text) else { return Vec::new() };
    manifest
        .files
        .into_iter()
        .filter(|f| f.component == component)
        .map(|mut f| {
            f.url = crate::mirror::file_url(repo, &format!("v{version}"), &f.name);
            f
        })
        .collect()
}

/// Where a release's pack files come from: its own, the release its manifest
/// names, then the newest release in its chain that has them.
///
/// The chain walk alone is what a release's packs fall back to when nothing
/// names them, and it is only ever as new as that release's own base. An
/// experimental or dev build patches a stable release and keeps its chain, so
/// packs rebuilt on a later stable - as the full interior packs were, to fix
/// UVs welded across seams - stayed out of reach of every build on those
/// channels, which silently served the pre-fix ones instead. `packs_from`
/// names the release the packs were last staged on, so a build that carries
/// none of its own still takes the current ones (#138, #95, #102).
pub fn pack_files(repo: &str, latest: &Release, component: &str, fetch: impl Fn(&str) -> Result<String, String>) -> Result<Vec<ReleaseFile>, String> {
    let own: Vec<ReleaseFile> = latest.files.iter().filter(|f| f.component == component).cloned().collect();
    if !own.is_empty() {
        return Ok(own);
    }
    if !latest.packs_from.is_empty() && latest.packs_from != latest.version {
        let named = packs_in_release(repo, &latest.packs_from, component, &fetch);
        if !named.is_empty() {
            return Ok(named);
        }
    }
    for entry in latest.chain.iter().rev().filter(|e| e.version != latest.version) {
        let found = packs_in_release(repo, &entry.version, component, &fetch);
        if !found.is_empty() {
            return Ok(found);
        }
    }
    Ok(Vec::new())
}

pub fn packs_for(textures: u32) -> &'static [&'static str] {
    match textures {
        t if t > FULL_TEXTURES => &[PACK_4K, PACK_8K],
        FULL_TEXTURES => &[PACK_4K],
        t if t > 1024 => &[PACK_2K],
        _ => &[PACK_1K],
    }
}

pub fn installed_textures(xplane: &Path) -> Option<u32> {
    installed_version(xplane)?;
    Some(std::fs::read_to_string(xplane.join(aircraft_dir()).join(TEXTURES_FILE)).ok().and_then(|t| t.trim().parse().ok()).unwrap_or(FULL_TEXTURES))
}

fn wanted(f: &ReleaseFile) -> bool {
    !matches!(f.component.as_str(), "converter" | PACK_1K | PACK_2K | PACK_4K | PACK_8K | PACK_NORMALS_4K | PACK_COCKPIT_FULL | PACK_CABIN_FULL)
}

fn describe(build: Build) -> String {
    let mut s = String::new();
    if build.normals > 0 {
        s.push_str(&format!(", {}K normal maps", build.normals / 1024));
    }
    s.push_str(if build.cockpit_full { ", full cockpit" } else { ", decimated cockpit" });
    s.push_str(if build.cabin_full { ", full cabin" } else { ", decimated cabin" });
    s
}

/// The normal maps' own cap: the texture size when no choice was made, nothing for 4K, else the choice.
fn normal_cap(textures: u32, build: Build) -> Option<u32> {
    match build.normals {
        0 => (textures <= FULL_TEXTURES).then_some(textures),
        n if n >= FULL_TEXTURES => None,
        n => Some(n),
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_textures(aircraft: &Path, textures: u32, pack: &[ReleaseFile], build: Build, extra: &[ReleaseFile], dir: &Path, ctx: &Ctx) -> Result<(), String> {
    let all: Vec<&ReleaseFile> = pack.iter().chain(extra).collect();
    if !all.is_empty() {
        let total = all.iter().map(|f| f.size).sum::<u64>().max(1);
        let mut done = 0;
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        for f in &all {
            ctx.status(format!("Downloading {} ({})...", f.component, f.name));
            download(&f.url, &dir.join(&f.name), f, ctx, &mut done, total)?;
        }
        for f in &all {
            ctx.status(format!("Installing {}...", f.component));
            unzip(&dir.join(&f.name), aircraft)?;
        }
    }
    if textures <= FULL_TEXTURES {
        ctx.status(format!("Fitting the aircraft's textures to {textures} px..."));
        let s = crate::textures::cap_colour(aircraft, textures, |i, n| ctx.send(Msg::Progress(i as f64 / n.max(1) as f64)))?;
        if s.resized > 0 {
            ctx.log(format!("Textures: {} resized to {textures} px", s.resized));
        }
    }
    if let Some(cap) = normal_cap(textures, build) {
        ctx.status(format!("Fitting the normal maps to {cap} px..."));
        let s = crate::textures::cap_normals(aircraft, cap, |i, n| ctx.send(Msg::Progress(i as f64 / n.max(1) as f64)))?;
        if s.resized > 0 {
            ctx.log(format!("Normal maps: {} resized to {cap} px", s.resized));
        }
    }
    std::fs::write(aircraft.join(BUILD_FILE), serde_json::to_string(&build).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let packs = pack_checksums(&all);
    std::fs::write(aircraft.join(PACKS_FILE), serde_json::to_string(&packs).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    std::fs::write(aircraft.join(TEXTURES_FILE), textures.to_string()).map_err(|e| e.to_string())
}

pub fn uninstall(xplane: &Path, ctx: &Ctx) -> Result<String, String> {
    if installed_version(xplane).is_none() && !xplane.join(aircraft_dir()).exists() {
        return Ok("The A380X is not installed".to_owned());
    }
    ctx.status("Removing the A380X and every trace of it...");
    let local = data_home();
    let temp = std::env::temp_dir();
    let removed = wipe_traces(xplane, local.as_deref(), &temp, &temp.join("fbw-a380x-xp-keep-nothing"), true)?;
    for p in &removed {
        ctx.log(format!("Removed {}", p.display()));
    }
    Ok(format!("Uninstalled the A380X from {}", xplane.join(aircraft_dir()).display()))
}

pub struct Ctx {
    pub json: bool,
    /// The installer window's channel; when set, messages go there instead of stdout.
    pub sink: Option<std::sync::mpsc::Sender<Msg>>,
}

impl Ctx {
    pub fn send(&self, m: Msg) {
        use std::io::Write as _;
        if let Some(sink) = &self.sink {
            let _ = sink.send(m);
            return;
        }
        if self.json {
            let line = match m {
                Msg::Status(s) => serde_json::json!({ "kind": "status", "text": s }),
                Msg::Log(s) => serde_json::json!({ "kind": "log", "text": s }),
                Msg::Progress(p) => serde_json::json!({ "kind": "progress", "value": p.clamp(0.0, 1.0) }),
                Msg::Done(Ok(s)) => serde_json::json!({ "kind": "done", "ok": true, "text": s }),
                Msg::Done(Err(e)) => serde_json::json!({ "kind": "done", "ok": false, "text": e }),
            };
            let mut out = std::io::stdout().lock();
            let _ = writeln!(out, "{line}");
            let _ = out.flush();
            return;
        }
        match m {
            Msg::Status(s) | Msg::Log(s) => println!("{s}"),
            Msg::Done(Err(e)) => eprintln!("{e}"),
            _ => {}
        }
    }
    pub(crate) fn status(&self, s: impl Into<String>) {
        self.send(Msg::Status(s.into()));
    }
    pub(crate) fn log(&self, s: impl Into<String>) {
        self.send(Msg::Log(s.into()));
    }
}

pub fn run(a: Answers, ctx: &Ctx) -> bool {
    let result = work(&a, ctx);
    let ok = result.is_ok();
    ctx.send(Msg::Done(result));
    ok
}

/// Run by an updater from before the chain (0.2.x), as the first step of a
/// release's install.json: installs the latest release the way this
/// installer does (the old install and its traces wiped, then the base and
/// every update), so the old updater's own copy that follows changes
/// nothing, and leaves this program as the aircraft's updater.
pub fn takeover(xplane: PathBuf) -> Result<String, String> {
    let remembered = Remembered::load();
    let a = Answers {
        xplane,
        msfs_package: None,
        livery: None,
        sasl: None,
        sound_pack: None,
        converter: remembered.converter.clone(),
        repo: std::env::var("FBW_XP_REPO").unwrap_or_else(|_| crate::DEFAULT_REPO.to_owned()),
        cockpit_cap: remembered.cockpit_cap,
        textures: None,
        clean: false,
        xplane12: None,
        sounds: None,
        sounds_apply: false,
        build: None,
    };
    work(&a, &Ctx { json: false, sink: None })
}

fn work(a: &Answers, ctx: &Ctx) -> Result<String, String> {
    let _ = std::fs::remove_file(a.xplane.join(OLD_UPDATER));
    ctx.status(format!("Checking GitHub ({}) for the latest release...", a.repo));
    let latest = latest_release(&a.repo)?;
    ctx.log(format!("Latest release: {}", latest.version));
    if !latest.notes.is_empty() {
        ctx.log(latest.notes.clone());
    }
    let before = installed_version(&a.xplane);
    let have_textures = installed_textures(&a.xplane);
    let mut textures = a.textures.unwrap_or(have_textures.unwrap_or(FULL_TEXTURES));
    if xp11() {
        textures = textures.min(FULL_TEXTURES);
    }
    let have_build = installed_build(&a.xplane);
    let mut build = if xp11() { Build::default() } else { a.build.or(have_build).unwrap_or_default() };
    let (mut wipe, mut first) = plan(&latest.chain, before.as_deref(), a.clean);
    let aircraft = a.xplane.join(aircraft_dir());
    let work_root = std::env::temp_dir().join(format!("fbw-a380x-xp-{}{}", if xp11() { "11-" } else { "" }, latest.version));
    let mut pack: Vec<ReleaseFile> = Vec::new();
    for component in if xp11() { &[][..] } else { packs_for(textures) } {
        pack.extend(pack_files(&a.repo, &latest, component, |url| github_get(url)?.into_string().map_err(|e| e.to_string()))?);
    }
    if textures > FULL_TEXTURES && !pack.iter().any(|f| f.component == PACK_8K) {
        return Err("This release has no 8K texture pack yet. Choose the 4K or 2K version.".into());
    }
    let mut extra: Vec<ReleaseFile> = Vec::new();
    for component in build.packs() {
        let files = pack_files(&a.repo, &latest, component, |url| github_get(url)?.into_string().map_err(|e| e.to_string()))?;
        if files.is_empty() {
            ctx.log(format!("This release has no {component} pack yet; the aircraft keeps its own files for it"));
            build = build.without(component);
            continue;
        }
        extra.extend(files);
    }
    if !wipe && have_build.is_some_and(|h| h.needs_base_again(build)) {
        ctx.log("Turning a pack off needs the aircraft's own files back, so it is installed again from its base".to_owned());
        wipe = true;
        first = 0;
    }
    if !wipe && have_textures.is_some_and(|have| have < FULL_TEXTURES && textures > have) {
        ctx.log(format!("{textures} px textures need the aircraft downloaded again (it has {} px ones)", have_textures.unwrap_or_default()));
        wipe = true;
        first = 0;
    }
    if !wipe && first >= latest.chain.len() {
        apply_sounds(a, &aircraft, &work_root, ctx)?;
        let want_packs = pack_checksums(&pack.iter().chain(&extra).collect::<Vec<_>>());
        let packs_changed = !want_packs.is_empty() && installed_packs(&a.xplane) != want_packs;
        if packs_changed {
            ctx.log("A pack has been rebuilt since this aircraft was installed; fetching it again".to_owned());
        }
        if have_textures != Some(textures) || have_build != Some(build) || packs_changed {
            apply_textures(&aircraft, textures, &pack, build, &extra, &work_root.join("textures"), ctx)?;
            let _ = std::fs::remove_dir_all(&work_root);
            return Ok(format!("Aircraft set to {textures} px textures{}", describe(build)));
        }
        install_platform_plugin(&aircraft, ctx)?;
        return Ok(format!("Already up to date ({})", latest.version));
    }
    let todo = &latest.chain[first..];
    if !xp11() && todo.iter().any(|e| e.kind != "patch") {
        if let Some(problem) = laminar_a330_problem(&a.xplane) {
            return Err(problem);
        }
    }
    match (&before, wipe) {
        (Some(v), true) => ctx.log(format!("Installed: {v}. It and every trace of it are removed, then {} is installed from its base.", latest.version)),
        (Some(v), false) => ctx.log(format!("Installed: {v}. Applying {} update(s).", todo.len())),
        (None, _) => ctx.log(format!("Installing {} from its base and {} update(s).", latest.version, todo.len().saturating_sub(1))),
    }

    std::fs::create_dir_all(&work_root).map_err(|e| e.to_string())?;
    let converter_files: Vec<&ReleaseFile> = latest.files.iter().filter(|f| f.component == "converter" && a.converter.is_some()).collect();
    match plan_merged(todo, ctx) {
        Ok(merged) => install_merged(a, ctx, todo, merged, &aircraft, &work_root, wipe, &converter_files, &latest.version)?,
        Err(e) => {
            ctx.log(format!("Installing release by release ({e})"));
            install_sequential(a, ctx, todo, &aircraft, &work_root, wipe, &converter_files)?;
        }
    }

    if let Some(dir) = &a.converter {
        for f in &converter_files {
            ctx.status(format!("Installing the aircraft converter into {}...", dir.display()));
            unzip(&work_root.join(&f.name), dir)?;
        }
    }
    apply_textures(&aircraft, textures, &pack, build, &extra, &work_root.join("textures"), ctx)?;
    apply_sounds(a, &aircraft, &work_root, ctx)?;
    if let Some(cap) = a.cockpit_cap {
        ctx.status(format!("Resizing the cockpit textures to {cap} px..."));
        let summary = crate::textures::cap_cockpit(&aircraft, cap, |i, n| ctx.send(Msg::Progress(i as f64 / n.max(1) as f64)))?;
        ctx.log(format!(
            "Cockpit textures: {} resized to {cap} px ({:.0} MB on disk to {:.0} MB), {} already small enough",
            summary.resized,
            summary.bytes_before as f64 / 1_048_576.0,
            summary.bytes_after as f64 / 1_048_576.0,
            summary.kept
        ));
    }
    install_platform_plugin(&aircraft, ctx)?;
    Remembered { xplane: Some(a.xplane.clone()), converter: a.converter.clone(), cockpit_cap: a.cockpit_cap }.save();
    // Downloads and the unpacked release only help a retry; a failed run returns early and keeps them.
    let _ = std::fs::remove_dir_all(&work_root);
    ctx.send(Msg::Progress(1.0));
    Ok(match (before, wipe) {
        (Some(v), false) => format!("Updated {v} -> {} in {}", latest.version, aircraft.display()),
        (Some(v), true) => format!("Removed {v} and installed {} into {}", latest.version, aircraft.display()),
        (None, _) => format!("Installed {} into {}", latest.version, aircraft.display()),
    })
}

#[allow(clippy::too_many_arguments)]
/// Release asset, installed name: the plugin and native screens CI builds for this OS (releases carry win.xpl only).
fn platform_files() -> Option<[(&'static str, &'static str); 2]> {
    if cfg!(target_os = "macos") {
        Some([("fbw_a380_systems-mac.xpl", "mac.xpl"), ("liba380_displays-mac.dylib", "liba380_displays.dylib")])
    } else if cfg!(target_os = "linux") {
        Some([("fbw_a380_systems-linux-x64.xpl", "lin.xpl"), ("liba380_displays-linux-x64.so", "liba380_displays.so")])
    } else {
        None
    }
}

/// On macOS and Linux, puts this OS's plugin and screens library from the newest release that has them into plugins/fbw_a380_systems/64.
fn install_platform_plugin(aircraft: &Path, ctx: &Ctx) -> Result<(), String> {
    let Some(files) = platform_files().filter(|_| !xp11()) else { return Ok(()) };
    let list = github_get(&format!("https://api.github.com/repos/{}/releases?per_page=10", crate::mirror::OFFICIAL_REPO))?.into_string().map_err(|e| e.to_string())?;
    let releases: serde_json::Value = serde_json::from_str(&list).map_err(|e| format!("release list: {e}"))?;
    let asset = |r: &serde_json::Value, name: &str| r["assets"].as_array().into_iter().flatten().find(|a| a["name"] == name).cloned();
    let Some(r) = releases.as_array().into_iter().flatten().find(|r| !r["draft"].as_bool().unwrap_or(false) && files.iter().all(|(n, _)| asset(r, n).is_some())) else {
        ctx.log("No release has this computer's plugin yet; the aircraft is installed without it.");
        return Ok(());
    };
    let dir = aircraft.join("plugins").join("fbw_a380_systems").join("64");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let tag = r["tag_name"].as_str().unwrap_or("");
    let stamp = dir.join("platform_plugin.txt");
    let want = files.iter().map(|(n, _)| format!("{tag} {n} {}", asset(r, n).map_or(0, |a| a["size"].as_u64().unwrap_or(0)))).collect::<Vec<_>>().join("
");
    if std::fs::read_to_string(&stamp).is_ok_and(|s| s == want) && files.iter().all(|(_, to)| dir.join(to).is_file()) {
        return Ok(());
    }
    for (name, to) in files {
        ctx.status(format!("Downloading the {} plugin files ({name})...", if cfg!(target_os = "macos") { "macOS" } else { "Linux" }));
        let url = asset(r, name).and_then(|a| a["browser_download_url"].as_str().map(str::to_string)).ok_or_else(|| format!("{name}: no download URL"))?;
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut std::io::Read::take(github_get(&url)?.into_reader(), 512 << 20), &mut bytes).map_err(|e| format!("{name}: {e}"))?;
        std::fs::write(dir.join(to), &bytes).map_err(|e| format!("{}: {e}", dir.join(to).display()))?;
        if cfg!(target_os = "macos") {
            let _ = std::process::Command::new("codesign").args(["--force", "--sign", "-"]).arg(dir.join(to)).status();
        }
        ctx.log(format!("Installed {to} from {tag}"));
    }
    std::fs::write(&stamp, want).map_err(|e| e.to_string())?;
    Ok(())
}

/// The A380's .acf and airfoils are built from Laminar's A330-300, so a base install checks it first (#77).
fn laminar_a330_problem(xplane: &Path) -> Option<String> {
    let dir = xplane.join("Aircraft").join("Laminar Research").join("Airbus A330-300");
    let fix = "Repair it with X-Plane's installer (Update, which puts back missing files) or remove the mod that replaced it, then run this again.";
    if !dir.join("A330.acf").is_file() {
        return Some(format!("The A380 is built from X-Plane 12's Airbus A330-300, and {} has no A330.acf. {fix}", dir.display()));
    }
    let airfoils = std::fs::read_dir(dir.join("airfoils")).map(|d| d.flatten().filter(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("afl"))).count()).unwrap_or(0);
    if airfoils == 0 {
        return Some(format!("The A380 is built from X-Plane 12's Airbus A330-300, and its airfoils folder ({}) is missing or empty. {fix}", dir.join("airfoils").display()));
    }
    None
}

fn install_sequential(a: &Answers, ctx: &Ctx, todo: &[ChainEntry], aircraft: &Path, work_root: &Path, wipe: bool, converter_files: &[&ReleaseFile]) -> Result<(), String> {
    let total: u64 = (todo.iter().flat_map(|e| e.files.iter()).filter(|f| wanted(f)).map(|f| f.size).sum::<u64>() + converter_files.iter().map(|f| f.size).sum::<u64>()).max(1);
    let mut done = 0u64;
    for entry in todo {
        let dir = work_root.join(&entry.version);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        for f in entry.files.iter().filter(|f| wanted(f)) {
            let legacy = work_root.join(&f.name);
            if legacy.is_file() && !dir.join(&f.name).exists() {
                let _ = std::fs::rename(&legacy, dir.join(&f.name));
            }
            ctx.status(format!("Downloading {} ({})...", f.name, entry.version));
            download(&f.url, &dir.join(&f.name), f, ctx, &mut done, total)?;
        }
    }
    for f in converter_files {
        ctx.status(format!("Downloading {}...", f.name));
        download(&f.url, &work_root.join(&f.name), f, ctx, &mut done, total)?;
    }

    wait_for_xplane(ctx);

    if wipe {
        wipe_install(a, ctx, work_root)?;
    }

    for (k, entry) in todo.iter().enumerate() {
        ctx.status(format!("Installing {} {} ({} of {})...", if entry.kind == "patch" { "update" } else { "base" }, entry.version, k + 1, todo.len()));
        ctx.send(Msg::Progress(k as f64 / todo.len() as f64));
        let dir = work_root.join(&entry.version);
        let release = dir.join("release");
        let _ = std::fs::remove_dir_all(&release);
        for f in entry.files.iter().filter(|f| wanted(f)) {
            unzip(&dir.join(&f.name), &release)?;
        }
        if entry.kind == "patch" {
            remove_deleted(aircraft, &entry.deleted, ctx)?;
        }
        let steps: Steps = serde_json::from_str(&std::fs::read_to_string(release.join("install.json")).map_err(|e| format!("install.json: {e}"))?)
            .map_err(|e| format!("install.json: {e}"))?;
        run_steps(a, ctx, &steps, &release, aircraft, work_root)?;
        std::fs::write(aircraft.join(VERSION_FILE), &entry.version).map_err(|e| e.to_string())?;
        ctx.log(format!("{} {} installed", if entry.kind == "patch" { "Update" } else { "Base" }, entry.version));
    }
    Ok(())
}

fn wait_for_xplane(ctx: &Ctx) {
    if xplane_running() {
        ctx.status("Downloaded. Close X-Plane to finish installing...");
        while xplane_running() {
            std::thread::sleep(std::time::Duration::from_secs(2));
        }
    }
}

fn move_path(from: &Path, to: &Path) -> Result<(), String> {
    if std::fs::rename(from, to).is_ok() {
        return Ok(());
    }
    if from.is_dir() {
        copy_tree(from, to)?;
        std::fs::remove_dir_all(from)
    } else {
        std::fs::copy(from, to).map(|_| ()).and_then(|_| std::fs::remove_file(from))
    }
    .map_err(|e| format!("{}: {e}. Close X-Plane and any window or program using that folder, then try again", from.display()))
}

fn move_entries(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
    for entry in std::fs::read_dir(from).map_err(|e| format!("{}: {e}", from.display()))?.flatten() {
        let dest = to.join(entry.file_name());
        if dest.is_dir() {
            std::fs::remove_dir_all(&dest).map_err(|e| format!("{}: {e}", dest.display()))?;
        } else if dest.exists() {
            std::fs::remove_file(&dest).map_err(|e| format!("{}: {e}", dest.display()))?;
        }
        move_path(&entry.path(), &dest)?;
    }
    Ok(())
}

fn wipe_install(a: &Answers, ctx: &Ctx, work_root: &Path) -> Result<(), String> {
    ctx.status("Removing the old install and every trace of it...");
    let liveries = a.xplane.join(aircraft_dir()).join("liveries");
    let kept = a.xplane.join("Output").join("a380-liveries-kept");
    if liveries.is_dir() {
        move_entries(&liveries, &kept).map_err(|e| format!("could not set the liveries aside: {e}"))?;
    }
    let keep = kept.is_dir();
    let local = data_home();
    let wiped = wipe_traces(&a.xplane, local.as_deref(), &std::env::temp_dir(), work_root, a.clean);
    if keep {
        move_entries(&kept, &liveries).map_err(|e| format!("could not put the liveries back from {}: {e}", kept.display()))?;
        let _ = std::fs::remove_dir(&kept);
        ctx.log("Kept the installed liveries");
    }
    for p in wiped? {
        ctx.log(format!("Removed {}", p.display()));
    }
    Ok(())
}

fn remove_deleted(aircraft: &Path, deleted: &[String], ctx: &Ctx) -> Result<(), String> {
    for rel in deleted {
        match inside(aircraft, rel) {
            Some(p) => match std::fs::remove_file(&p) {
                Ok(()) => ctx.log(format!("Removed {rel}")),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(format!("could not remove {}: {e}", p.display())),
            },
            None => ctx.log(format!("Skipped a deletion outside the aircraft: {rel}")),
        }
    }
    Ok(())
}

struct MergedPlan {
    parts: Vec<Vec<(ReleaseFile, Vec<crate::chain::Member>)>>,
    merge: crate::chain::Merge,
}

fn plan_merged(todo: &[ChainEntry], ctx: &Ctx) -> Result<MergedPlan, String> {
    ctx.status("Reading what each release holds...");
    let mut parts = Vec::new();
    for entry in todo {
        let mut here = Vec::new();
        for f in entry.files.iter().filter(|f| wanted(f)) {
            let list = crate::chain::members(f.size, &|s, e| crate::chain::http_range(&f.url, s, e)).map_err(|e| format!("{}: {e}", f.name))?;
            here.push((f.clone(), list));
        }
        parts.push(here);
    }
    let contents: Vec<crate::chain::EntryContents> = todo
        .iter()
        .zip(&parts)
        .map(|(e, here)| crate::chain::EntryContents { members: here.iter().flat_map(|(_, l)| l.iter().map(|m| m.name.clone())).collect(), deleted: e.deleted.clone() })
        .collect();
    let merge = crate::chain::merge(&contents);
    Ok(MergedPlan { parts, merge })
}

fn member_path(release: &Path, steps_dir: &Path, k: usize, name: &str) -> Option<PathBuf> {
    if name == crate::chain::STEPS {
        return Some(steps_dir.join(format!("{k:04}.json")));
    }
    let rel = Path::new(name);
    if name.ends_with('/') || rel.as_os_str().is_empty() || rel.components().any(|c| !matches!(c, std::path::Component::Normal(_))) {
        return None;
    }
    Some(release.join(rel))
}

fn write_file(path: &Path, body: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(path, body).map_err(|e| format!("{}: {e}", path.display()))
}

fn extract_kept(path: &Path, keep: &std::collections::HashSet<String>, release: &Path, steps_dir: &Path, k: usize) -> Result<(), String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| format!("{}: {e}", path.display()))?;
    for i in 0..zip.len() {
        let mut member = zip.by_index(i).map_err(|e| e.to_string())?;
        let name = member.name().replace('\\', "/");
        if !keep.contains(&name) {
            continue;
        }
        let Some(out) = member_path(release, steps_dir, k, &name) else { continue };
        let mut body = Vec::new();
        member.read_to_end(&mut body).map_err(|e| format!("{name}: {e}"))?;
        write_file(&out, &body)?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn install_merged(a: &Answers, ctx: &Ctx, todo: &[ChainEntry], plan: MergedPlan, aircraft: &Path, work_root: &Path, wipe: bool, converter_files: &[&ReleaseFile], version: &str) -> Result<(), String> {
    let release = work_root.join("merged");
    let steps_dir = work_root.join("steps");
    let _ = std::fs::remove_dir_all(&release);
    let _ = std::fs::remove_dir_all(&steps_dir);
    std::fs::create_dir_all(&release).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&steps_dir).map_err(|e| e.to_string())?;
    let needed = |keep: &std::collections::HashSet<String>, list: &[crate::chain::Member]| -> u64 { list.iter().filter(|m| keep.contains(&m.name)).map(|m| m.end - m.offset).sum() };
    let mut total: u64 = converter_files.iter().map(|f| f.size).sum();
    for (k, here) in plan.parts.iter().enumerate() {
        for (f, list) in here {
            let n = needed(&plan.merge.keep[k], list);
            total += if n * 2 >= f.size { f.size } else { n };
        }
    }
    let total = total.max(1);
    let mut done = 0u64;
    let mut skipped = 0u64;
    for (k, (entry, here)) in todo.iter().zip(&plan.parts).enumerate() {
        let keep = &plan.merge.keep[k];
        let dir = work_root.join(&entry.version);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        for (f, list) in here {
            let n = needed(keep, list);
            if n * 2 >= f.size {
                ctx.status(format!("Downloading {} ({})...", f.name, entry.version));
                let path = dir.join(&f.name);
                download(&f.url, &path, f, ctx, &mut done, total)?;
                extract_kept(&path, keep, &release, &steps_dir, k)?;
            } else {
                let wanted_here: Vec<&crate::chain::Member> = list.iter().filter(|m| keep.contains(&m.name)).collect();
                ctx.status(format!("Fetching {} of {} files from {} ({})...", wanted_here.len(), list.len(), f.name, entry.version));
                let ranged = (|| -> Result<u64, String> {
                    let mut got = 0;
                    for m in &wanted_here {
                        let Some(out) = member_path(&release, &steps_dir, k, &m.name) else { continue };
                        let span = crate::chain::http_range(&f.url, m.offset, m.end)?;
                        write_file(&out, &crate::chain::extract(&span, m)?)?;
                        got += m.end - m.offset;
                    }
                    Ok(got)
                })();
                match ranged {
                    Ok(got) => {
                        skipped += f.size - n;
                        done += got;
                        ctx.send(Msg::Progress(done as f64 / total as f64));
                    }
                    Err(e) => {
                        ctx.log(format!("{}: {e}; downloading it whole", f.name));
                        let path = dir.join(&f.name);
                        let grown = total.max(done + f.size);
                        download(&f.url, &path, f, ctx, &mut done, grown)?;
                        extract_kept(&path, keep, &release, &steps_dir, k)?;
                    }
                }
            }
        }
    }
    if skipped > 0 {
        ctx.log(format!("Skipped {:.0} MB that newer releases replace", skipped as f64 / 1_048_576.0));
    }
    for f in converter_files {
        ctx.status(format!("Downloading {}...", f.name));
        download(&f.url, &work_root.join(&f.name), f, ctx, &mut done, total)?;
    }
    wait_for_xplane(ctx);
    if wipe {
        wipe_install(a, ctx, work_root)?;
    }
    ctx.status(format!("Installing {version}..."));
    remove_deleted(aircraft, &plan.merge.delete, ctx)?;
    let mut seen = std::collections::HashSet::new();
    let mut steps = Vec::new();
    for k in 0..todo.len() {
        let Ok(text) = std::fs::read_to_string(steps_dir.join(format!("{k:04}.json"))) else { continue };
        let v: serde_json::Value = serde_json::from_str(&text).map_err(|e| format!("install.json: {e}"))?;
        for s in v.get("steps").and_then(|s| s.as_array()).cloned().unwrap_or_default() {
            if seen.insert(s.to_string()) {
                steps.push(s);
            }
        }
    }
    let steps: Steps = serde_json::from_value(serde_json::json!({ "steps": steps })).map_err(|e| format!("install.json: {e}"))?;
    run_steps(a, ctx, &steps, &release, aircraft, work_root)?;
    std::fs::write(aircraft.join(VERSION_FILE), version).map_err(|e| e.to_string())?;
    ctx.log(format!("{version} installed from {} release(s), the newest copy of each file", todo.len()));
    Ok(())
}

fn run_steps(a: &Answers, ctx: &Ctx, steps: &Steps, release: &Path, aircraft: &Path, work_dir: &Path) -> Result<(), String> {
    let mut sasl_zip: Option<PathBuf> = a.sasl.clone();
    for step in &steps.steps {
        match step {
            Step::Copy { from, to } => {
                ctx.status(format!("Copying {from}..."));
                copy_tree(&release.join(from), &aircraft.join(to))?;
            }
            Step::Run { args, .. } if args.first().is_some_and(|a| a == TAKEOVER) => {}
            Step::Run { program, args } => {
                if args.iter().any(|a| a.contains("{sasl}")) && sasl_zip.is_none() {
                    sasl_zip = Some(fetch_cached(SASL_URL, SASL_SHA256, work_dir, ctx)?);
                }
                let sasl = sasl_zip.clone().unwrap_or_default();
                let fill = |s: &str| -> Option<String> {
                    if s.contains("{livery}") && a.livery.is_none() {
                        return None;
                    }
                    Some(
                        s.replace("{xplane}", &a.xplane.to_string_lossy())
                            .replace("{aircraft}", &aircraft.to_string_lossy())
                            .replace("{msfs_package}", &a.msfs_package.as_ref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default())
                            .replace("{livery}", &a.livery.as_ref().map(|l| l.to_string_lossy().into_owned()).unwrap_or_default())
                            .replace("{sasl}", &sasl.to_string_lossy())
                            .replace("{release}", &release.to_string_lossy()),
                    )
                };
                let mut filled = Vec::new();
                let mut i = 0;
                while i < args.len() {
                    if args[i].starts_with("--") && args.get(i + 1).is_some_and(|v| v.contains("{livery}")) && a.livery.is_none() {
                        i += 2;
                        continue;
                    }
                    if let Some(v) = fill(&args[i]) {
                        filled.push(v);
                    }
                    i += 1;
                }
                ctx.status(format!("Running {program} (this converts from your own MSFS package; it can take several minutes)..."));
                run_program(&release.join(program), &filled, ctx)?;
            }
            Step::CopyFromMsfs { from, files, to } => {
                ctx.status(format!("Copying {} from your MSFS package...", files.join(", ")));
                let dst = aircraft.join(to);
                std::fs::create_dir_all(&dst).map_err(|e| e.to_string())?;
                let package = a.msfs_package.as_ref().ok_or("this release needs your MSFS package")?;
                for f in files {
                    let src = package.join(from).join(f);
                    std::fs::copy(&src, dst.join(f)).map_err(|e| format!("{}: {e}", src.display()))?;
                }
            }
            Step::Sasl { to, url, sha256 } => {
                let zip = match &a.sasl {
                    Some(own) => own.clone(),
                    None => {
                        ctx.status("Downloading SASL from 1-sim...");
                        fetch_cached(url.as_deref().unwrap_or(SASL_URL), sha256.as_deref().unwrap_or(SASL_SHA256), work_dir, ctx)?
                    }
                };
                ctx.status("Installing SASL...");
                let n = install_sasl(&zip, &aircraft.join(to))?;
                ctx.log(format!("SASL: {n} files"));
                sasl_zip = Some(zip);
            }
            Step::FromXplane { from, files, to } => {
                ctx.status(format!("Copying {} from your X-Plane...", files.join(", ")));
                let dst = aircraft.join(to);
                std::fs::create_dir_all(&dst).map_err(|e| e.to_string())?;
                for f in files {
                    let src = a.xplane.join(from).join(f);
                    std::fs::copy(&src, dst.join(f))
                        .map_err(|e| format!("{}: {e} (this aircraft takes it from your own {})", src.display(), sim_name()))?;
                }
            }
            Step::BuildAcf { template, patch, to, xplane12_template } => {
                ctx.status(format!("Building {to} from your X-Plane's {template}..."));
                let second = match xplane12_template {
                    Some(t) => Some(a.xplane12.clone().or_else(|| detect_xplane_version(12)).map(|x| x.join(t)).ok_or_else(|| {
                        format!("A380 for X-Plane 11 builds {to} from X-Plane 11's {template} and X-Plane 12's {t}, and no X-Plane 12 was found on this computer")
                    })?),
                    None => None,
                };
                let differing = build_acf(&a.xplane.join(template), second.as_deref(), &aircraft.join(patch), &aircraft.join(to))?;
                if differing > 0 {
                    ctx.log(format!("{to}: {differing} values in your {template} differ from the X-Plane version this release was made with"));
                }
            }
            Step::Download { url, sha256, to } => {
                ctx.status(format!("Downloading {to}..."));
                if fetch_unless_present(url, sha256, &aircraft.join(to))? {
                    ctx.log(format!("{to} downloaded and verified"));
                } else {
                    ctx.log(format!("{to} already present and verified"));
                }
            }
            Step::SoundPack { .. } if a.sounds == Some(Sounds::Fbw) => {
                keep_sound_pack_step(step, aircraft);
                ctx.log("FTSiM+'s A380RR_Sp skipped: FlyByWire's sounds were chosen".to_owned());
            }
            Step::SoundPack { url, zip_sha256, to, sha256, banks, copy, renames, snd_template, snd_patch, snd_to, snd_also } => {
                keep_sound_pack_step(step, aircraft);
                let zip_sha256 = zip_sha256.as_deref().unwrap_or(SOUND_PACK_SHA256);
                let local = a.sound_pack.clone().filter(|p| sha256_file(p).is_ok_and(|h| h.eq_ignore_ascii_case(zip_sha256)));
                let zip = match local {
                    Some(p) => {
                        ctx.log(format!("A380RR_Sp: using {}", p.display()));
                        p
                    }
                    None => {
                        ctx.status("Downloading FTSiM+'s A380RR_Sp sound pack...");
                        fetch_cached(url.as_deref().unwrap_or(SOUND_PACK_URL), zip_sha256, work_dir, ctx)?
                    }
                };
                ctx.status("Installing FTSiM+'s A380RR_Sp sound pack...");
                let files = read_sound_pack(&zip, sha256)?;
                let dst = aircraft.join(to);
                std::fs::create_dir_all(&dst).map_err(|e| e.to_string())?;
                for bank in banks {
                    let (patched, n) = rename_in_bank(&files[bank], renames)?;
                    std::fs::write(dst.join(bank), patched).map_err(|e| e.to_string())?;
                    ctx.log(format!("{bank}: {n} parameters renamed"));
                }
                for name in copy {
                    std::fs::write(dst.join(name), &files[name]).map_err(|e| e.to_string())?;
                }
                let patch = std::fs::read(aircraft.join(snd_patch)).map_err(|e| format!("{snd_patch}: {e}"))?;
                let snd = apply_text_patch(&latin1(&patch), &files[snd_template])?;
                for name in std::iter::once(snd_to).chain(snd_also) {
                    std::fs::write(aircraft.join(name), &snd).map_err(|e| e.to_string())?;
                }
            }

        }
    }
    Ok(())
}

pub(crate) fn download(url: &str, path: &Path, f: &ReleaseFile, ctx: &Ctx, done: &mut u64, total: u64) -> Result<(), String> {
    // Already downloaded and intact: keep it.
    if path.exists() && sha256_file(path).is_ok_and(|h| h.eq_ignore_ascii_case(&f.sha256)) {
        *done += f.size;
        ctx.log(format!("{} already downloaded and verified", f.name));
        return Ok(());
    }
    let start = *done;
    match download_from(url, path, f, ctx, done, total) {
        Err(e) => match crate::mirror::github_twin(url) {
            Some(twin) => {
                ctx.log(format!("{e}; downloading {} from GitHub instead", f.name));
                *done = start;
                download_from(&twin, path, f, ctx, done, total)
            }
            None => Err(e),
        },
        ok => ok,
    }
}

fn download_from(url: &str, path: &Path, f: &ReleaseFile, ctx: &Ctx, done: &mut u64, total: u64) -> Result<(), String> {
    let response = http().get(url).set("User-Agent", "fbw-a380x-installer").call().map_err(|e| format!("download {}: {e}", f.name))?;
    let mut reader = response.into_reader();
    let mut out = std::fs::File::create(path).map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = reader.read(&mut buf).map_err(|e| format!("download {}: {e}", f.name))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        out.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        *done += n as u64;
        ctx.send(Msg::Progress(*done as f64 / total as f64));
    }
    let got = hex(&hasher.finalize());
    if !got.eq_ignore_ascii_case(&f.sha256) {
        let _ = std::fs::remove_file(path);
        return Err(format!("{} failed verification (SHA-256 {got}, expected {})", f.name, f.sha256));
    }
    ctx.log(format!("{} verified", f.name));
    Ok(())
}

/// SASL 3 from its distribution zip: the files under the folder that holds
/// `64/win.xpl`, without its sample module (`data/modules/Custom Module`),
/// which the aircraft's own module replaces. The same selection the
/// aircraft converter makes (msfs2xp-aircraft `sasl.rs`).
fn install_sasl(zip_path: &Path, dst: &Path) -> Result<usize, String> {
    let file = std::fs::File::open(zip_path).map_err(|e| format!("{}: {e}", zip_path.display()))?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| format!("{} is not a zip: {e}", zip_path.display()))?;
    let names: Vec<String> = (0..zip.len()).filter_map(|i| zip.by_index(i).ok().map(|f| f.name().replace('\\', "/"))).collect();
    let prefix = names
        .iter()
        .find_map(|n| n.strip_suffix("64/win.xpl").map(str::to_owned))
        .ok_or_else(|| format!("{} has no 64/win.xpl; is it SASL 3?", zip_path.display()))?;
    let mut n = 0;
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).map_err(|e| e.to_string())?;
        let name = f.name().replace('\\', "/");
        let Some(rel) = name.strip_prefix(&prefix) else { continue };
        if rel.is_empty() || f.is_dir() || rel.split('/').any(|p| p == "..") || rel.starts_with("data/modules/Custom Module") {
            continue;
        }
        let out = dst.join(rel);
        if let Some(p) = out.parent() {
            std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
        }
        let mut w = std::fs::File::create(&out).map_err(|e| format!("{}: {e}", out.display()))?;
        std::io::copy(&mut f, &mut w).map_err(|e| e.to_string())?;
        n += 1;
    }
    Ok(n)
}

fn latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| b as char).collect()
}

fn acf_values(text: &str) -> std::collections::HashMap<&str, &str> {
    let mut out = std::collections::HashMap::new();
    for line in text.split('\n') {
        if let Some(rest) = line.strip_prefix("P ") {
            let (key, value) = rest.split_once(' ').unwrap_or((rest, ""));
            out.insert(key, value);
        }
    }
    out
}

fn build_acf(template: &Path, second: Option<&Path>, patch: &Path, out: &Path) -> Result<usize, String> {
    let base_text = latin1(&std::fs::read(template).map_err(|e| {
        format!("{}: {e} (this aircraft builds its .acf from that file in your own {})", template.display(), sim_name())
    })?);
    let base = acf_values(&base_text);
    let other_text = match second {
        Some(p) => latin1(&std::fs::read(p).map_err(|e| format!("{}: {e} (A380 for X-Plane 11 also takes values from that file in your X-Plane 12)", p.display()))?),
        None => String::new(),
    };
    let other = acf_values(&other_text);
    let patch_text = latin1(&std::fs::read(patch).map_err(|e| format!("{}: {e}", patch.display()))?);
    let mut lines = patch_text.split('\n');
    if lines.next() != Some(ACF_PATCH_MAGIC) {
        return Err(format!("{} is not an .acf patch", patch.display()));
    }
    lines.next();
    let check = |value: &str| {
        let raw: Vec<u8> = value.chars().map(|c| c as u32 as u8).collect();
        hex(&Sha256::digest(&raw))[..8].to_ascii_lowercase()
    };
    let mut by_check: Option<std::collections::HashMap<String, &str>> = None;
    let mut other_by_check: Option<std::collections::HashMap<String, &str>> = None;
    let mut text = String::with_capacity(base_text.len() / 4);
    let mut differing = 0;
    let mut first = true;
    for line in lines {
        if let Some(rest) = line.strip_prefix('~') {
            let mut parts = rest.splitn(3, ' ');
            let (key, src, expected) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""), parts.next().unwrap_or(""));
            let value = match other.get(src) {
                Some(v) if check(v).eq_ignore_ascii_case(expected) => Some(*v),
                found => {
                    differing += 1;
                    let known = other_by_check.get_or_insert_with(|| {
                        let mut m = std::collections::HashMap::new();
                        for v in other.values().copied() {
                            m.entry(check(v)).or_insert(v);
                        }
                        m
                    });
                    known.get(&expected.to_ascii_lowercase()).copied().or(found.copied())
                }
            };
            let Some(value) = value else { continue };
            if !first {
                text.push('\n');
            }
            first = false;
            text.push_str(&format!("P {key} {value}"));
            continue;
        }
        let line = match line.strip_prefix('=') {
            Some(rest) => {
                let (key, expected) = rest.split_once(' ').unwrap_or((rest, ""));
                let value = match base.get(key) {
                    Some(value) => {
                        if !check(value).eq_ignore_ascii_case(expected) {
                            differing += 1;
                        }
                        Some(*value)
                    }
                    None => {
                        differing += 1;
                        let known = by_check.get_or_insert_with(|| {
                            let mut m = std::collections::HashMap::new();
                            for v in ["", "0", "1", "-1", "0.000000000", "1.000000000", "-1.000000000", "-0.000000000"].into_iter().chain(base.values().copied()) {
                                m.entry(check(v)).or_insert(v);
                            }
                            m
                        });
                        known.get(&expected.to_ascii_lowercase()).copied()
                    }
                };
                match value {
                    Some(value) => format!("P {key} {value}"),
                    None => continue,
                }
            }
            None => line.to_owned(),
        };
        if !first {
            text.push('\n');
        }
        first = false;
        text.push_str(&line);
    }
    settle_engines(&mut text);
    let bytes: Vec<u8> = text.chars().map(|c| c as u32 as u8).collect();
    std::fs::write(out, bytes).map_err(|e| format!("{}: {e}", out.display()))?;
    Ok(differing)
}

/// The minimal rocket thrust X-Plane wants to see rather than refuse the load.
const JATO_THRUST: &str = "1.000000000";

/// Two engine fields X-Plane 12 reads strictly, settled after the patch is
/// applied.
///
/// All four engines are the same engine, but only 0 and 1 take their prop type
/// from the user's own A330; 2 and 3 carry the patch's. An A330 that numbers
/// them differently left the outer two as something else, and a zero JATO
/// thrust with a rocket in the engine list is what X-Plane blocks the load
/// over: "You requested a rocket engine in the ENGINES screen, but have
/// entered an engine thrust of zero" (#101).
fn settle_engines(text: &mut String) {
    let value_of = |key: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix("P ")?.strip_prefix(key)?.strip_prefix(' '))
            .map(str::to_owned)
    };
    let prop_type = value_of("_prop/0/_prop_type");
    let jato_zero = value_of("acf/_jato_thrust").is_some_and(|v| v.trim().parse::<f64>().is_ok_and(|t| t == 0.0));
    if prop_type.is_none() && !jato_zero {
        return;
    }
    let settled: Vec<String> = text
        .lines()
        .map(|line| {
            let Some(rest) = line.strip_prefix("P ") else { return line.to_owned() };
            let Some((key, _)) = rest.split_once(' ') else { return line.to_owned() };
            match (key, &prop_type) {
                ("_prop/1/_prop_type" | "_prop/2/_prop_type" | "_prop/3/_prop_type", Some(t)) => format!("P {key} {t}"),
                ("acf/_jato_thrust", _) if jato_zero => format!("P {key} {JATO_THRUST}"),
                _ => line.to_owned(),
            }
        })
        .collect();
    *text = settled.join("\n");
}

fn read_sound_pack(zip_path: &Path, expected: &std::collections::BTreeMap<String, String>) -> Result<std::collections::HashMap<String, Vec<u8>>, String> {
    let file = std::fs::File::open(zip_path).map_err(|e| format!("{}: {e}", zip_path.display()))?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| format!("{} is not a zip: {e}", zip_path.display()))?;
    let mut out = std::collections::HashMap::new();
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| e.to_string())?;
        let name = entry.name().replace('\\', "/");
        let Some(wanted) = expected.keys().find(|k| name.ends_with(&format!("fmod/{k}"))) else { continue };
        let mut data = Vec::new();
        entry.read_to_end(&mut data).map_err(|e| e.to_string())?;
        out.insert(wanted.clone(), data);
    }
    for (name, hash) in expected {
        let data = out.get(name).ok_or_else(|| format!("{} has no fmod/{name}; is it FTSiM+'s A380_Sp(RR)(P)(C).zip (A380RR_Sp demo, P-HAGER)?", zip_path.display()))?;
        if !hex(&Sha256::digest(data)).eq_ignore_ascii_case(hash) {
            return Err(format!("fmod/{name} in {} is not the version this release was made for", zip_path.display()));
        }
    }
    Ok(out)
}

fn rename_in_bank(data: &[u8], renames: &[(String, String)]) -> Result<(Vec<u8>, usize), String> {
    let mut out = data.to_vec();
    let mut n = 0;
    for (original, renamed) in renames {
        let (a, b) = (original.as_bytes(), renamed.as_bytes());
        if a.len() != b.len() || a.is_empty() {
            return Err(format!("bank rename {original} -> {renamed} changes the length"));
        }
        let mut i = 0;
        while i + a.len() <= out.len() {
            if &out[i..i + a.len()] == a {
                out[i..i + a.len()].copy_from_slice(b);
                n += 1;
                i += a.len();
            } else {
                i += 1;
            }
        }
    }
    Ok((out, n))
}

fn apply_text_patch(patch: &str, template: &[u8]) -> Result<Vec<u8>, String> {
    let mut lines = patch.split('\n');
    if lines.next() != Some(TEXT_PATCH_MAGIC) {
        return Err("not a text patch".into());
    }
    let expected = format!("TEMPLATE {}", hex(&Sha256::digest(template)));
    if lines.next() != Some(expected.as_str()) {
        return Err("the sound pack's .snd is not the one this release was made for".into());
    }
    let eol = if lines.next() == Some("EOL CRLF") { "\r\n" } else { "\n" };
    let base_text = latin1(template);
    let base: Vec<&str> = if base_text.contains("\r\n") { base_text.split("\r\n").collect() } else { base_text.split('\n').collect() };
    let mut out: Vec<&str> = Vec::new();
    for line in lines {
        if let Some(rest) = line.strip_prefix('=') {
            let (start, count) = rest.split_once(' ').ok_or_else(|| format!("bad patch line {line:?}"))?;
            let start: usize = start.parse().map_err(|_| format!("bad patch line {line:?}"))?;
            let count: usize = count.parse().map_err(|_| format!("bad patch line {line:?}"))?;
            out.extend(base.get(start..start + count).ok_or_else(|| format!("bad patch line {line:?}"))?);
        } else if let Some(rest) = line.strip_prefix('+') {
            out.push(rest);
        } else {
            return Err(format!("bad patch line {line:?}"));
        }
    }
    Ok(out.join(eol).chars().map(|c| c as u32 as u8).collect())
}

pub fn detect_sound_pack() -> Option<PathBuf> {
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))?;
    let downloads = PathBuf::from(home).join("Downloads");
    let mut found: Vec<PathBuf> = std::fs::read_dir(&downloads)
        .ok()?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("A380_Sp(RR)(P)(C)") && n.to_string_lossy().ends_with(".zip")))
        .collect();
    found.sort();
    found.into_iter().next()
}

fn fetch_cached(url: &str, sha256: &str, dir: &Path, ctx: &Ctx) -> Result<PathBuf, String> {
    let path = dir.join(format!("{}.zip", &sha256[..16.min(sha256.len())]));
    if path.exists() && sha256_file(&path).is_ok_and(|h| h.eq_ignore_ascii_case(sha256)) {
        return Ok(path);
    }
    let got = if url.starts_with("https://mega.nz/") {
        mega_download(url, &path)?
    } else {
        stream_to(http().get(url).call().map_err(|e| format!("download {url}: {e}"))?.into_reader(), &path, |b| b.to_vec())?
    };
    if !got.eq_ignore_ascii_case(sha256) {
        let _ = std::fs::remove_file(&path);
        return Err(format!("{url} failed verification (SHA-256 {got}, expected {sha256})"));
    }
    ctx.log(format!("{url} downloaded and verified"));
    Ok(path)
}

fn stream_to(mut reader: impl Read, path: &Path, mut transform: impl FnMut(&[u8]) -> Vec<u8>) -> Result<String, String> {
    let mut out = std::fs::File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = reader.read(&mut buf).map_err(|e| format!("download: {e}"))?;
        if n == 0 {
            break;
        }
        let data = transform(&buf[..n]);
        hasher.update(&data);
        out.write_all(&data).map_err(|e| e.to_string())?;
    }
    Ok(hex(&hasher.finalize()))
}

fn base64url(s: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0);
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            b'=' => break,
            _ => return Err(format!("bad base64 {s:?}")),
        };
        acc = (acc << 6) | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Ok(out)
}

fn mega_link(link: &str) -> Result<(String, [u8; 16], u128), String> {
    let (path, key) = link.split_once('#').ok_or_else(|| format!("{link} has no key"))?;
    let handle = path.trim_end_matches('/').rsplit('/').next().unwrap_or_default().to_owned();
    let raw = base64url(key)?;
    if raw.len() != 32 || handle.is_empty() {
        return Err(format!("{link} is not a MEGA file link"));
    }
    let word = |i: usize| u32::from_be_bytes([raw[4 * i], raw[4 * i + 1], raw[4 * i + 2], raw[4 * i + 3]]);
    let mut file_key = [0u8; 16];
    for i in 0..4 {
        file_key[4 * i..4 * i + 4].copy_from_slice(&(word(i) ^ word(i + 4)).to_be_bytes());
    }
    let nonce = ((word(4) as u128) << 96) | ((word(5) as u128) << 64);
    Ok((handle, file_key, nonce))
}

struct AesCtr {
    cipher: aes::Aes128,
    counter: u128,
    stream: [u8; 16],
    used: usize,
}

impl AesCtr {
    fn new(key: &[u8; 16], counter: u128) -> Self {
        use aes::cipher::KeyInit;
        Self { cipher: aes::Aes128::new(key.into()), counter, stream: [0; 16], used: 16 }
    }

    fn apply(&mut self, data: &[u8]) -> Vec<u8> {
        use aes::cipher::BlockEncrypt;
        data.iter()
            .map(|b| {
                if self.used == 16 {
                    let mut block = self.counter.to_be_bytes().into();
                    self.cipher.encrypt_block(&mut block);
                    self.stream = block.into();
                    self.counter = self.counter.wrapping_add(1);
                    self.used = 0;
                }
                self.used += 1;
                b ^ self.stream[self.used - 1]
            })
            .collect()
    }
}

fn mega_download(link: &str, to: &Path) -> Result<String, String> {
    let (handle, key, nonce) = mega_link(link)?;
    let request = serde_json::json!([{ "a": "g", "g": 1, "ssl": 2, "p": handle }]).to_string();
    let reply: serde_json::Value = http().post("https://g.api.mega.co.nz/cs?id=1")
        .set("Content-Type", "application/json")
        .send_string(&request)
        .map_err(|e| format!("MEGA: {e}"))?
        .into_string()
        .map_err(|e| format!("MEGA: {e}"))
        .and_then(|t| serde_json::from_str(&t).map_err(|e| format!("MEGA: {e}")))?;
    let url = reply[0]["g"].as_str().ok_or_else(|| format!("MEGA refused {link}: {reply}"))?;
    let mut ctr = AesCtr::new(&key, nonce);
    stream_to(http().get(url).call().map_err(|e| format!("MEGA download: {e}"))?.into_reader(), to, |b| ctr.apply(b))
}

/// Downloads `url` to `to` unless `to` already holds those bytes; true when it downloaded.
fn fetch_unless_present(url: &str, sha256: &str, to: &Path) -> Result<bool, String> {
    if to.is_file() && sha256_file(to).is_ok_and(|h| h.eq_ignore_ascii_case(sha256)) {
        return Ok(false);
    }
    fetch_verified(url, sha256, to).map(|()| true)
}

fn keep_sound_pack_step(step: &Step, aircraft: &Path) {
    if let Ok(text) = serde_json::to_string(step) {
        let _ = std::fs::create_dir_all(aircraft.join("fmod"));
        let _ = std::fs::write(aircraft.join(SOUND_PACK_STEP), text);
    }
}

fn has_sound_pack(aircraft: &Path) -> bool {
    std::fs::read_dir(aircraft.join("fmod"))
        .map(|d| d.flatten().any(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("snd"))))
        .unwrap_or(false)
}

/// The installer's sound pick: the FTSiM+ pack fetched if it is wanted and missing, and the choice handed to the EFB.
fn apply_sounds(a: &Answers, aircraft: &Path, work_dir: &Path, ctx: &Ctx) -> Result<(), String> {
    let Some(sounds) = a.sounds else { return Ok(()) };
    if sounds == Sounds::Ftsim && !has_sound_pack(aircraft) {
        match std::fs::read_to_string(aircraft.join(SOUND_PACK_STEP)).ok().and_then(|t| serde_json::from_str::<Step>(&t).ok()) {
            Some(step) => {
                std::fs::create_dir_all(work_dir).map_err(|e| e.to_string())?;
                run_steps(a, ctx, &Steps { steps: vec![step] }, aircraft, aircraft, work_dir)?;
            }
            None => ctx.log("FTSiM+'s A380RR_Sp comes with the next update".to_owned()),
        }
    }
    let path = a.xplane.join("Output").join("preferences").join("xphfbw.json");
    write_sound_setting(&path, sounds, a.sounds_apply)?;
    Ok(())
}

/// Puts the pick into X-Plane's xphfbw.json, which the EFB's Sounds setting reads and writes.
fn write_sound_setting(path: &Path, sounds: Sounds, force: bool) -> Result<(), String> {
    let mut map = std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    if map.contains_key(SOUND_SETTING) && !force {
        return Ok(());
    }
    map.insert(SOUND_SETTING.to_owned(), serde_json::Value::String(sounds.setting().to_owned()));
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(&serde_json::Value::Object(map)).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display()))
}

fn fetch_verified(url: &str, sha256: &str, to: &Path) -> Result<(), String> {
    let mut bytes = Vec::new();
    http().get(url)
        .call()
        .map_err(|e| format!("download {url}: {e}"))?
        .into_reader()
        .read_to_end(&mut bytes)
        .map_err(|e| format!("download {url}: {e}"))?;
    let got = hex(&Sha256::digest(&bytes));
    if !got.eq_ignore_ascii_case(sha256) {
        return Err(format!("{url} failed verification (SHA-256 {got}, expected {sha256})"));
    }
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(to, bytes).map_err(|e| format!("{}: {e}", to.display()))
}

fn sha256_file(path: &Path) -> Result<String, String> {
    let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex(&hasher.finalize()))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub(crate) fn unzip(archive: &Path, into: &Path) -> Result<(), String> {
    let file = std::fs::File::open(archive).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| format!("{}: {e}", archive.display()))?;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| e.to_string())?;
        // Only paths that stay inside the target folder.
        let Some(rel) = entry.enclosed_name() else { continue };
        let out = into.join(rel);
        if entry.is_dir() {
            std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
            continue;
        }
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let mut w = std::fs::File::create(&out).map_err(|e| e.to_string())?;
        std::io::copy(&mut entry, &mut w).map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub(crate) fn copy_tree(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|e| e.to_string())?;
    for entry in std::fs::read_dir(from).map_err(|e| format!("{}: {e}", from.display()))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let dst = to.join(entry.file_name());
        if entry.file_type().map_err(|e| e.to_string())?.is_dir() {
            copy_tree(&entry.path(), &dst)?;
        } else {
            std::fs::copy(entry.path(), &dst).map_err(|e| format!("{}: {e}", dst.display()))?;
        }
    }
    Ok(())
}

fn run_program(program: &Path, args: &[String], ctx: &Ctx) -> Result<(), String> {
    use std::io::BufRead;
    let mut command = std::process::Command::new(program);
    command.args(args).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let mut child = command.spawn().map_err(|e| format!("{}: {e}", program.display()))?;
    if let Some(err) = child.stderr.take() {
        let json = ctx.json;
        std::thread::spawn(move || {
            let ctx = Ctx { json, sink: None };
            for line in std::io::BufReader::new(err).lines().map_while(Result::ok) {
                ctx.log(line);
            }
        });
    }
    if let Some(out) = child.stdout.take() {
        for line in std::io::BufReader::new(out).lines().map_while(Result::ok) {
            ctx.log(line);
        }
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{} exited with {status}", program.display()))
    }
}

// ---- detection ------------------------------------------------------------

pub fn detect_xplane() -> Option<PathBuf> {
    detect_xplane_version(if xp11() { 11 } else { 12 })
}

/// X-Plane's own record of its installs (`%LOCALAPPDATA%\x-plane_install_12.txt`,
/// one folder per line); the first that exists.
pub fn detect_xplane_version(version: u32) -> Option<PathBuf> {
    let record = if cfg!(windows) {
        data_home()?
    } else if cfg!(target_os = "macos") {
        PathBuf::from(std::env::var_os("HOME")?).join("Library").join("Preferences")
    } else {
        PathBuf::from(std::env::var_os("HOME")?).join(".x-plane")
    };
    let list = std::fs::read_to_string(record.join(format!("x-plane_install_{version}.txt"))).ok()?;
    list.lines().map(|l| PathBuf::from(l.trim())).find(|p| !p.as_os_str().is_empty() && p.join("Aircraft").is_dir())
}

/// The FlyByWire A380X package in MSFS's Community folder, from MSFS's own
/// `UserCfg.opt` (`InstalledPackagesPath`), for the Steam and Store installs.
pub fn detect_fbw_package() -> Option<PathBuf> {
    let appdata = PathBuf::from(std::env::var("APPDATA").ok()?);
    let local = PathBuf::from(std::env::var("LOCALAPPDATA").ok()?);
    let candidates = [
        appdata.join("Microsoft Flight Simulator").join("UserCfg.opt"),
        local.join("Packages").join("Microsoft.FlightSimulator_8wekyb3d8bbwe").join("LocalCache").join("UserCfg.opt"),
    ];
    for cfg in candidates {
        let Ok(text) = std::fs::read_to_string(&cfg) else { continue };
        for line in text.lines() {
            if let Some(rest) = line.trim().strip_prefix("InstalledPackagesPath") {
                let root = PathBuf::from(rest.trim().trim_matches('"'));
                let pkg = root.join("Community").join("flybywire-aircraft-a380-842");
                if pkg.is_dir() {
                    return Some(pkg);
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sound_pick_reaches_the_efb_once_unless_applied_again() {
        let dir = std::env::temp_dir().join("fbw-installer-sound-setting-test");
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("Output").join("preferences").join("xphfbw.json");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, r#"{"cabinVisible": true}"#).unwrap();
        let read = || serde_json::from_str::<serde_json::Value>(&std::fs::read_to_string(&path).unwrap()).unwrap();
        write_sound_setting(&path, Sounds::Fbw, false).unwrap();
        assert_eq!(read()["soundSource"], "FBW");
        assert_eq!(read()["cabinVisible"], true, "other settings stay");
        write_sound_setting(&path, Sounds::Ftsim, false).unwrap();
        assert_eq!(read()["soundSource"], "FBW", "an update keeps what the EFB holds");
        write_sound_setting(&path, Sounds::Ftsim, true).unwrap();
        assert_eq!(read()["soundSource"], "FTSIM");
        assert_eq!(Sounds::parse("FlyByWire"), Some(Sounds::Fbw));
        assert_eq!(Sounds::parse("ftsim"), Some(Sounds::Ftsim));
        assert_eq!(Sounds::parse("x"), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_kept_sound_pack_step_reads_back() {
        let json = r#"{"kind":"sound_pack","to":"fmod","sha256":{"a":"b"},"banks":["x.bank"],"copy":["GUIDs.txt"],"renames":[["p","q"]],"snd_template":"A388.snd","snd_patch":"fmod/A380.sndpatch","snd_to":"fmod/A380.snd"}"#;
        let step: Step = serde_json::from_str(json).unwrap();
        let back: Step = serde_json::from_str(&serde_json::to_string(&step).unwrap()).unwrap();
        assert!(matches!(back, Step::SoundPack { ref snd_to, .. } if snd_to == "fmod/A380.snd"));
    }

    #[test]
    fn a_download_already_on_disk_is_not_fetched_again() {
        let dir = std::env::temp_dir().join("fbw-installer-present-test");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("pack.pck");
        std::fs::write(&path, b"sound").unwrap();
        let sha = hex(&Sha256::digest(b"sound"));
        assert_eq!(fetch_unless_present("http://127.0.0.1:9/unreachable", &sha, &path), Ok(false));
        std::fs::write(&path, b"stale").unwrap();
        assert!(fetch_unless_present("http://127.0.0.1:9/unreachable", &sha, &path).is_err(), "a wrong copy is fetched again");
        let _ = std::fs::remove_dir_all(&dir);
    }

    const RELEASES: &str = r#"[
        {"tag_name": "v0.3.0", "draft": true, "assets": [{"name": "manifest.json", "browser_download_url": "https://x/draft/manifest.json"}]},
        {"tag_name": "assets-2026-10-06", "draft": false, "prerelease": true, "assets": [{"name": "xplane.part01.zip", "browser_download_url": "https://x/a/xplane.part01.zip"}]},
        {"tag_name": "v0.2.0", "draft": false, "assets": [
            {"name": "aircraft.part01.zip", "browser_download_url": "https://x/v2/aircraft.part01.zip"},
            {"name": "converter.zip", "browser_download_url": "https://x/v2/converter.zip"},
            {"name": "manifest.json", "browser_download_url": "https://x/v2/manifest.json"}
        ]}
    ]"#;

    #[test]
    fn the_newest_published_release_with_a_manifest_is_chosen() {
        let (manifest, assets) = pick_release(RELEASES, manifest_name()).unwrap();
        assert_eq!(manifest, "https://x/v2/manifest.json");
        assert_eq!(assets.len(), 3);
        assert!(pick_release(r#"[{"draft": false, "assets": []}]"#, manifest_name()).is_err());
    }

    const DEV_RELEASES: &str = r#"[
        {"tag_name": "v1.1.2-exp1", "draft": false, "prerelease": true, "assets": [
            {"name": "manifest-experimental.json", "browser_download_url": "https://x/exp/manifest-experimental.json"}
        ]},
        {"tag_name": "v1.1.2-dev1", "draft": false, "prerelease": true, "assets": [
            {"name": "manifest-dev.json", "browser_download_url": "https://x/dev/manifest-dev.json"}
        ]},
        {"tag_name": "v1.1.1", "draft": false, "assets": [
            {"name": "manifest.json", "browser_download_url": "https://x/v111/manifest.json"}
        ]}
    ]"#;

    /// Picks the marker of `c` with that channel set, and leaves the channel on stable.
    fn on_channel(c: Channel) -> Result<String, String> {
        set_channel(c);
        let marker = channel_manifest_name().unwrap_or_else(|| manifest_name());
        let picked = pick_release(DEV_RELEASES, marker).map(|(url, _)| url);
        set_channel(Channel::Stable);
        picked
    }

    #[test]
    fn a_prerelease_is_the_test_channels_alone() {
        let (stable, _) = pick_release(DEV_RELEASES, manifest_name()).unwrap();
        assert_eq!(stable, "https://x/v111/manifest.json");
        assert!(pick_release(DEV_RELEASES, "manifest-dev.json").is_err(), "the stable channel cannot see a prerelease");
        assert_eq!(on_channel(Channel::Dev).unwrap(), "https://x/dev/manifest-dev.json");
        assert_eq!(on_channel(Channel::Experimental).unwrap(), "https://x/exp/manifest-experimental.json");
        assert_eq!(on_channel(Channel::Stable).unwrap(), "https://x/v111/manifest.json");
    }

    #[test]
    fn each_channel_has_its_own_marker_and_name() {
        for (name, want) in [("dev", Channel::Dev), ("DEV", Channel::Dev), ("experimental", Channel::Experimental), ("exp", Channel::Experimental), ("stable", Channel::Stable), ("", Channel::Stable)] {
            assert_eq!(channel_from_name(name), want, "{name}");
        }
        set_channel(Channel::Experimental);
        assert_eq!(channel_manifest_name(), Some("manifest-experimental.json"));
        set_channel(Channel::Dev);
        assert_eq!(channel_manifest_name(), Some("manifest-dev.json"));
        set_channel(Channel::Stable);
        assert_eq!(channel_manifest_name(), None, "stable has no marker of its own");
    }

    #[test]
    fn manifest_files_get_their_github_download_urls() {
        let (_, assets) = pick_release(RELEASES, manifest_name()).unwrap();
        let manifest = r#"{"version": "0.2.0", "notes": "n", "files": [
            {"name": "aircraft.part01.zip", "size": 10, "sha256": "ab"},
            {"name": "converter.zip", "size": 5, "sha256": "cd", "component": "converter"}
        ]}"#;
        let r = release_from(manifest, &assets, "o/r").unwrap();
        assert_eq!(r.version, "0.2.0");
        assert_eq!(r.files[0].url, "https://x/v2/aircraft.part01.zip");
        assert_eq!(r.files[1].component, "converter");
        assert_eq!(r.chain.len(), 1, "a release from before the chain is its own base");
        assert_eq!(r.chain[0].files.len(), 1, "the converter is not part of the aircraft");
        let missing = r#"{"version": "0.2.0", "files": [{"name": "gone.zip", "size": 1, "sha256": "00"}]}"#;
        assert!(release_from(missing, &assets, "o/r").unwrap_err().contains("gone.zip"));
    }

    fn entry(version: &str, kind: &str) -> ChainEntry {
        ChainEntry { version: version.into(), kind: kind.into(), files: Vec::new(), deleted: Vec::new() }
    }

    #[test]
    fn an_install_on_the_chain_takes_only_the_updates_after_it() {
        let chain = [entry("0.3.0", "full"), entry("0.3.1", "patch"), entry("0.3.2", "patch")];
        assert_eq!(plan(&chain, Some("0.3.1"), false), (false, 2), "only the newest update");
        assert_eq!(plan(&chain, Some("0.3.0"), false), (false, 1));
        assert_eq!(plan(&chain, Some("0.3.2"), false), (false, 3), "up to date");
        assert_eq!(plan(&chain, None, false), (true, 0), "a new install is the base and every update");
        assert_eq!(plan(&chain, Some("0.2.7"), false), (true, 0), "an install older than the base is replaced");
        assert_eq!(plan(&chain, Some("0.3.1"), true), (true, 0), "a clean reinstall when asked for");
    }

    #[test]
    fn chain_files_download_from_their_own_release() {
        let manifest = r#"{"version": "0.3.1", "files": [{"name": "p.zip", "size": 1, "sha256": "aa"}], "chain": [
            {"version": "0.3.0", "kind": "full", "files": [{"name": "b1.zip", "size": 1, "sha256": "bb"}]},
            {"version": "0.3.1", "kind": "patch", "files": [{"name": "p.zip", "size": 1, "sha256": "aa"}], "deleted": ["objects/old.obj"]}
        ]}"#;
        let r = release_from(manifest, &[("p.zip".into(), "https://x/p.zip".into())], "o/r").unwrap();
        assert_eq!(r.chain[0].files[0].url, "https://github.com/o/r/releases/download/v0.3.0/b1.zip");
        assert_eq!(r.chain[1].files[0].url, "https://github.com/o/r/releases/download/v0.3.1/p.zip");
        assert_eq!(r.chain[1].deleted, ["objects/old.obj"]);
    }

    #[test]
    fn liveries_set_aside_replace_a_stale_copy_and_keep_the_rest() {
        let root = std::env::temp_dir().join(format!("fbw-kept-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (from, to) = (root.join("liveries"), root.join("kept"));
        std::fs::create_dir_all(from.join("A")).unwrap();
        std::fs::write(from.join("A/new.dds"), b"new").unwrap();
        std::fs::write(from.join("note.txt"), b"n").unwrap();
        std::fs::create_dir_all(to.join("A")).unwrap();
        std::fs::write(to.join("A/old.dds"), b"old").unwrap();
        std::fs::create_dir_all(to.join("B")).unwrap();
        move_entries(&from, &to).unwrap();
        assert!(to.join("A/new.dds").is_file() && !to.join("A/old.dds").exists());
        assert!(to.join("B").is_dir() && to.join("note.txt").is_file());
        assert_eq!(std::fs::read_dir(&from).unwrap().count(), 0);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn release_archives_are_lzma_and_unpack() {
        let dir = std::env::temp_dir().join(format!("fbw-lzma-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        unzip(&Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/lzma.zip"), &dir).unwrap();
        assert_eq!(std::fs::read(dir.join("a/text.txt")).unwrap(), b"hello lzma ".repeat(1000));
        assert!(std::fs::read(dir.join("a/empty.bin")).unwrap().is_empty());
        assert_eq!(std::fs::read(dir.join("b/random.bin")).unwrap(), (0..=255u8).collect::<Vec<_>>().repeat(3));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn each_texture_size_takes_its_own_pack_and_the_aircraft_never_takes_a_pack_as_its_base() {
        assert_eq!(packs_for(1024), [PACK_1K]);
        assert_eq!(packs_for(2048), [PACK_2K], "the cap still runs over it for anything the pack lacks");
        assert_eq!(packs_for(4096), [PACK_4K]);
        assert_eq!(packs_for(8192), [PACK_4K, PACK_8K], "the 8K pack goes over the 4K one");
        let file = |component: &str| ReleaseFile { name: "x.zip".into(), size: 1, sha256: String::new(), component: component.into(), url: String::new() };
        assert!(wanted(&file("")) && wanted(&file("aircraft")));
        assert!(!wanted(&file(PACK_1K)) && !wanted(&file(PACK_2K)) &&!wanted(&file(PACK_4K)) && !wanted(&file(PACK_8K)) && !wanted(&file("converter")));
    }

    #[test]
    fn a_patch_can_only_delete_inside_the_aircraft() {
        let aircraft = Path::new("C:/X/Aircraft/A");
        assert_eq!(inside(aircraft, "objects/a.obj"), Some(aircraft.join("objects/a.obj")));
        assert_eq!(inside(aircraft, "../b.txt"), None);
        assert_eq!(inside(aircraft, "C:/Windows/x"), None);
        assert_eq!(inside(aircraft, ""), None);
    }

    /// A zip member read by range must never land outside the unpacked release.
    #[test]
    fn a_ranged_member_stays_inside_the_release() {
        let (release, steps) = (Path::new("C:/T/release"), Path::new("C:/T/steps"));
        assert_eq!(member_path(release, steps, 3, "install.json"), Some(steps.join("0003.json")));
        assert_eq!(member_path(release, steps, 0, "aircraft/objects/a.obj"), Some(release.join("aircraft/objects/a.obj")));
        for bad in ["../x", "aircraft/../../x", "./x", "C:/x", "C:x", "/x", "dir/", ""] {
            assert_eq!(member_path(release, steps, 0, bad), None, "{bad}");
        }
    }

    #[test]
    fn a_clean_install_removes_every_trace_and_nothing_else() {
        let root = std::env::temp_dir().join(format!("fbw-wipe-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let xplane = root.join("X-Plane 12");
        let local = root.join("Local");
        let temp = root.join("Temp");
        for d in [xplane.join(AIRCRAFT_DIR).join("objects"), xplane.join("Output/preferences"), xplane.join("Output/fbw-a380x/diagnostics"), local.join("XPHFBW/cache"), temp.join("fbw-a380x-xp-0.2.7"), temp.join("fbw-a380x-xp-0.3.0"), temp.join("other")] {
            std::fs::create_dir_all(d).unwrap();
        }
        for f in ["Output/preferences/fbw_a380x_airframe.json", "Output/preferences/xphfbw.json", "Output/preferences/xphfbw.json.bak", "Output/preferences/X-Plane.prf", &format!("{AIRCRAFT_DIR}/{UPDATER_NAME}")] {
            std::fs::write(xplane.join(f), "x").unwrap();
        }
        let keep = temp.join("fbw-a380x-xp-0.3.0");
        wipe_traces(&xplane, Some(&local), &temp, &keep, false).unwrap();
        assert!(!xplane.join(AIRCRAFT_DIR).exists());
        assert!(xplane.join("Output/preferences/xphfbw.json").exists(), "a wipe for an update keeps the EFB settings");
        assert!(xplane.join("Output/preferences/fbw_a380x_airframe.json").exists());
        for d in [xplane.join(AIRCRAFT_DIR), xplane.join("Output/fbw-a380x"), local.join("XPHFBW"), temp.join("fbw-a380x-xp-0.2.7")] {
            std::fs::create_dir_all(d).unwrap();
        }
        let removed = wipe_traces(&xplane, Some(&local), &temp, &keep, true).unwrap();
        assert!(!xplane.join(AIRCRAFT_DIR).exists());
        assert!(!xplane.join("Output/preferences/fbw_a380x_airframe.json").exists());
        assert!(!xplane.join("Output/preferences/xphfbw.json.bak").exists());
        assert!(!xplane.join("Output/fbw-a380x").exists());
        assert!(!local.join("XPHFBW").exists());
        assert!(!temp.join("fbw-a380x-xp-0.2.7").exists());
        assert!(xplane.join("Output/preferences/X-Plane.prf").exists(), "X-Plane's own settings stay");
        assert!(xplane.join(OLD_UPDATER).exists(), "the updater, maybe the program running, is moved aside, not deleted");
        assert!(keep.exists(), "this run's downloads stay");
        assert!(temp.join("other").exists());
        assert_eq!(removed.len(), 7);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_old_updater_hands_the_install_to_this_one_and_this_one_skips_that_step() {
        let steps: Steps = serde_json::from_str(r#"{"aircraft": "Aircraft/FlyByWire A380X", "steps": [
            {"kind": "run", "program": "FlyByWire-A380X-XP-Installer.exe", "args": ["--takeover", "{xplane}"]},
            {"kind": "sasl", "to": "plugins/sasl"},
            {"kind": "copy", "from": "aircraft", "to": ""}
        ]}"#)
        .unwrap();
        assert!(matches!(&steps.steps[0], Step::Run { args, .. } if args[0] == TAKEOVER));
        assert_eq!(steps.steps.len(), 3);
    }

    #[test]
    #[ignore]
    fn the_live_github_release_resolves() {
        let r = latest_release(crate::DEFAULT_REPO).unwrap();
        assert!(!r.files.is_empty());
        assert!(r.files.iter().all(|f| f.url.starts_with("https://github.com/") && !f.sha256.is_empty()));
        eprintln!("{} with {} files", r.version, r.files.len());
    }

    fn short(v: &str) -> String {
        hex(&Sha256::digest(v.as_bytes()))[..8].to_string()
    }

    #[test]
    fn a_rebuilt_pack_is_noticed_even_though_the_choice_did_not_change() {
        let file = |name: &str, component: &str, sha: &str| ReleaseFile {
            name: name.into(),
            size: 1,
            sha256: sha.into(),
            component: component.into(),
            url: String::new(),
        };
        let before = [file("cockpit.zip", PACK_COCKPIT_FULL, "aaaa"), file("cabin.zip", PACK_CABIN_FULL, "bbbb")];
        let before: Vec<&ReleaseFile> = before.iter().collect();
        // The same components, but the cockpit pack has been built again.
        let after = [file("cockpit.zip", PACK_COCKPIT_FULL, "cccc"), file("cabin.zip", PACK_CABIN_FULL, "bbbb")];
        let after: Vec<&ReleaseFile> = after.iter().collect();
        assert_ne!(pack_checksums(&before), pack_checksums(&after), "a rebuilt pack has to look different or it is never fetched again");
        assert_eq!(pack_checksums(&before), pack_checksums(&before), "nothing changing has to look the same");
        // An aircraft installed before this marker existed reads as empty, so
        // its packs are fetched once.
        assert!(installed_packs(Path::new("no/such/aircraft")).is_empty());
        assert_ne!(installed_packs(Path::new("no/such/aircraft")), pack_checksums(&after));
    }

    #[test]
    fn a_patch_release_takes_its_texture_packs_from_the_newest_release_that_has_them() {
        let file = |name: &str, component: &str| ReleaseFile { name: name.into(), size: 1, sha256: "ab".into(), component: component.into(), url: String::new() };
        let entry = |v: &str| ChainEntry { version: v.into(), kind: "patch".into(), files: vec![file("a.zip", "aircraft")], deleted: Vec::new() };
        let latest = Release { version: "0.0.4".into(), notes: String::new(), files: vec![file("p.zip", "aircraft")], chain: vec![entry("0.0.1"), entry("0.0.2"), entry("0.0.4")], packs_from: String::new() };
        let fetched = std::cell::RefCell::new(Vec::new());
        let fetch = |url: &str| {
            fetched.borrow_mut().push(url.to_owned());
            if url.contains("/v0.0.1/") {
                Ok(r#"{"version":"0.0.1","files":[{"name":"t8-part1.zip","size":5,"sha256":"cd","component":"textures-8k"},{"name":"t4-part1.zip","size":5,"sha256":"ef","component":"textures-4k"}]}"#.to_owned())
            } else {
                Ok(r#"{"version":"0.0.2","files":[{"name":"p.zip","size":5,"sha256":"cd","component":"aircraft"}]}"#.to_owned())
            }
        };
        let packs = pack_files("me/repo", &latest, PACK_8K, fetch).unwrap();
        assert_eq!(packs.len(), 1);
        assert_eq!(packs[0].url, "https://github.com/me/repo/releases/download/v0.0.1/t8-part1.zip");
        assert_eq!(*fetched.borrow(), ["https://github.com/me/repo/releases/download/v0.0.2/manifest.json", "https://github.com/me/repo/releases/download/v0.0.1/manifest.json"]);
        let own = Release { files: vec![file("x.zip", PACK_4K)], ..latest };
        assert_eq!(pack_files("me/repo", &own, PACK_4K, |_| Err("no".into())).unwrap()[0].name, "x.zip");
    }

    #[test]
    fn a_build_whose_chain_predates_a_rebuilt_pack_still_takes_the_one_its_manifest_names() {
        let file = |name: &str, component: &str| ReleaseFile { name: name.into(), size: 1, sha256: "ab".into(), component: component.into(), url: String::new() };
        let entry = |v: &str| ChainEntry { version: v.into(), kind: "patch".into(), files: vec![file("a.zip", "aircraft")], deleted: Vec::new() };
        // An experimental build patching 1.0.20, whose chain stops there, while
        // the interior packs were built again on 1.0.30.
        let fetch = |url: &str| {
            if url.contains("/v1.0.30/") {
                Ok(r#"{"version":"1.0.30","files":[{"name":"cabin-1.0.30-part1.zip","size":5,"sha256":"new","component":"cabin-full"}]}"#.to_owned())
            } else if url.contains("/v1.0.20/") {
                Ok(r#"{"version":"1.0.20","files":[{"name":"cabin-1.0.20-part1.zip","size":5,"sha256":"old","component":"cabin-full"}]}"#.to_owned())
            } else {
                Err("no".into())
            }
        };
        let chain = vec![entry("1.0.2"), entry("1.0.20"), entry("1.0.20-exp1")];
        let stale = Release { version: "1.0.20-exp1".into(), notes: String::new(), files: vec![file("p.zip", "aircraft")], chain: chain.clone(), packs_from: String::new() };
        let got = pack_files("me/repo", &stale, PACK_CABIN_FULL, fetch).unwrap();
        assert_eq!(got[0].name, "cabin-1.0.20-part1.zip", "with nothing naming them the chain walk reaches only as far back as the build's own base");

        let named = Release { packs_from: "1.0.30".into(), ..stale };
        let got = pack_files("me/repo", &named, PACK_CABIN_FULL, fetch).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].name, "cabin-1.0.30-part1.zip", "the named release wins over the chain");
        assert_eq!(got[0].url, "https://github.com/me/repo/releases/download/v1.0.30/cabin-1.0.30-part1.zip");

        // A release that carries the pack itself never looks further.
        let own = Release { files: vec![file("x.zip", PACK_CABIN_FULL)], packs_from: "1.0.30".into(), version: "1.0.31".into(), notes: String::new(), chain };
        assert_eq!(pack_files("me/repo", &own, PACK_CABIN_FULL, |_| Err("no".into())).unwrap()[0].name, "x.zip");

        // A name that leads nowhere falls back to the chain rather than nothing.
        let missing = Release { packs_from: "9.9.9".into(), ..named };
        assert_eq!(pack_files("me/repo", &missing, PACK_CABIN_FULL, fetch).unwrap()[0].name, "cabin-1.0.20-part1.zip");
    }

    #[test]
    fn the_outer_engines_take_the_inner_prop_type_and_a_zero_jato_thrust_is_lifted() {
        let mut text = [
            "P _prop/0/_prop_type 7",
            "P _prop/1/_prop_type 9",
            "P _prop/2/_prop_type 9",
            "P _prop/3/_prop_type 9",
            "P acf/_jato_thrust 0.000000000",
            "P acf/_num_engn 4",
        ]
        .join("\n");
        settle_engines(&mut text);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[1], "P _prop/1/_prop_type 7");
        assert_eq!(lines[3], "P _prop/3/_prop_type 7");
        assert_eq!(lines[4], format!("P acf/_jato_thrust {JATO_THRUST}"));
        assert_eq!(lines[5], "P acf/_num_engn 4", "nothing else is touched");
    }

    #[test]
    fn a_jato_thrust_the_aircraft_already_set_is_left_alone() {
        let mut text = ["P _prop/0/_prop_type 9", "P acf/_jato_thrust 2.500000000"].join("\n");
        settle_engines(&mut text);
        assert!(text.contains("P acf/_jato_thrust 2.500000000"));
    }

    #[test]
    fn builds_an_acf_from_a_template_and_a_patch() {
        let dir = std::env::temp_dir().join("fbw-acf-patch-test");
        std::fs::create_dir_all(&dir).unwrap();
        let template = dir.join("template.acf");
        let patch = dir.join("aircraft.acfpatch");
        let out = dir.join("aircraft.acf");
        std::fs::write(&template, "I\n1200 Version\nP a 1\nP b 2\nP c 3\n").unwrap();
        let patch_text = format!("{ACF_PATCH_MAGIC}\nTEMPLATE x\nI\n1200 Version\n={} {}\nP b 5\n=c {}\nP d 9\n", "a", short("1"), short("3"));
        std::fs::write(&patch, patch_text).unwrap();
        assert_eq!(build_acf(&template, None, &patch, &out).unwrap(), 0);
        assert_eq!(std::fs::read_to_string(&out).unwrap(), "I\n1200 Version\nP a 1\nP b 5\nP c 3\nP d 9\n");
        std::fs::write(&template, "I\n1200 Version\nP a 1\nP b 2\nP c 4\n").unwrap();
        assert_eq!(build_acf(&template, None, &patch, &out).unwrap(), 1);
    }

    #[test]
    fn a_key_missing_from_an_older_template_is_recovered_by_its_check_or_dropped() {
        let dir = std::env::temp_dir().join("fbw-acf-patch-missing-test");
        std::fs::create_dir_all(&dir).unwrap();
        let template = dir.join("template.acf");
        let patch = dir.join("aircraft.acfpatch");
        let out = dir.join("aircraft.acf");
        std::fs::write(&template, "I\n1200 Version\nP a 7\nP z 0\n").unwrap();
        let patch_text = format!(
            "{ACF_PATCH_MAGIC}\nTEMPLATE x\nI\n1200 Version\n=a {}\n=gone {}\n=lost {}\n=missing {}\nP d 9\n",
            short("7"),
            short("-1"),
            short("7"),
            short("unknowable")
        );
        std::fs::write(&patch, patch_text).unwrap();
        assert_eq!(build_acf(&template, None, &patch, &out).unwrap(), 3);
        assert_eq!(std::fs::read_to_string(&out).unwrap(), "I\n1200 Version\nP a 7\nP gone -1\nP lost 7\nP d 9\n");
    }

    #[test]
    fn values_from_the_second_template_come_by_key_then_by_check() {
        let dir = std::env::temp_dir().join("fbw-acf-patch-second-test");
        std::fs::create_dir_all(&dir).unwrap();
        let (template, second, patch, out) = (dir.join("747.acf"), dir.join("A330.acf"), dir.join("a.acfpatch"), dir.join("a.acf"));
        std::fs::write(&template, "I\nP a 7\n").unwrap();
        std::fs::write(&second, "I\nP wing 2.5\nP moved 3.25\n").unwrap();
        let patch_text = format!(
            "{ACF_PATCH_MAGIC}\nTEMPLATE x\nI\n=a {}\n~part/8 wing {}\n~part/9 old {}\n~part/10 wing {}\nP d 9\n",
            short("7"),
            short("2.5"),
            short("3.25"),
            short("unknowable")
        );
        std::fs::write(&patch, patch_text).unwrap();
        assert_eq!(build_acf(&template, Some(&second), &patch, &out).unwrap(), 2);
        assert_eq!(std::fs::read_to_string(&out).unwrap(), "I\nP a 7\nP part/8 2.5\nP part/9 3.25\nP part/10 2.5\nP d 9\n");
    }

    #[test]
    fn aes_ctr_matches_the_nist_example() {
        let key: [u8; 16] = [0x2b, 0x7e, 0x15, 0x16, 0x28, 0xae, 0xd2, 0xa6, 0xab, 0xf7, 0x15, 0x88, 0x09, 0xcf, 0x4f, 0x3c];
        let counter = u128::from_be_bytes([0xf0, 0xf1, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8, 0xf9, 0xfa, 0xfb, 0xfc, 0xfd, 0xfe, 0xff]);
        let plain = [
            0x6b, 0xc1, 0xbe, 0xe2, 0x2e, 0x40, 0x9f, 0x96, 0xe9, 0x3d, 0x7e, 0x11, 0x73, 0x93, 0x17, 0x2a, 0xae, 0x2d, 0x8a, 0x57, 0x1e, 0x03, 0xac, 0x9c,
            0x9e, 0xb7, 0x6f, 0xac, 0x45, 0xaf, 0x8e, 0x51,
        ];
        let mut ctr = AesCtr::new(&key, counter);
        let mut out = ctr.apply(&plain[..5]);
        out.extend(ctr.apply(&plain[5..]));
        assert_eq!(hex(&out), "874d6191b620e3261bef6864990db6ce9806f66b7970fdff8617187bb9fffdff");
    }

    #[test]
    fn reads_a_mega_file_link() {
        let (handle, key, nonce) = mega_link(SOUND_PACK_URL).unwrap();
        assert_eq!(handle, "a4IUHByK");
        assert_eq!(nonce as u64, 0);
        assert_ne!(key, [0; 16]);
        assert!(mega_link("https://mega.nz/file/a4IUHByK").is_err());
    }

    #[test]
    #[ignore]
    fn downloads_the_sound_pack_and_sasl() {
        let dir = std::env::temp_dir().join("fbw-installer-download-test");
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(mega_download(SOUND_PACK_URL, &dir.join("pack.zip")).unwrap(), SOUND_PACK_SHA256);
        let sasl = stream_to(http().get(SASL_URL).call().unwrap().into_reader(), &dir.join("sasl.zip"), |b| b.to_vec()).unwrap();
        assert_eq!(sasl, SASL_SHA256);
    }
}

#[cfg(test)]
mod a330_tests {
    use super::laminar_a330_problem;

    #[test]
    fn a_missing_or_emptied_a330_is_reported_before_any_download() {
        let x = std::env::temp_dir().join(format!("a330-check-{}", std::process::id()));
        let dir = x.join("Aircraft").join("Laminar Research").join("Airbus A330-300");
        let _ = std::fs::remove_dir_all(&x);
        assert!(laminar_a330_problem(&x).unwrap().contains("no A330.acf"));
        std::fs::create_dir_all(dir.join("airfoils")).unwrap();
        std::fs::write(dir.join("A330.acf"), "").unwrap();
        assert!(laminar_a330_problem(&x).unwrap().contains("airfoils"));
        std::fs::write(dir.join("airfoils").join("Airbus Root (high subsonic).afl"), "").unwrap();
        assert!(laminar_a330_problem(&x).is_none());
        let _ = std::fs::remove_dir_all(&x);
    }
}

#[cfg(test)]
mod build_tests {
    use super::*;

    #[test]
    fn each_choice_asks_for_its_own_pack() {
        assert!(Build::default().packs().is_empty(), "the shipped aircraft needs no pack");
        let all = Build { normals: 4096, cockpit_full: true, cabin_full: true };
        assert_eq!(all.packs(), [PACK_COCKPIT_FULL, PACK_CABIN_FULL, PACK_NORMALS_4K]);
        assert!(Build { normals: 1024, ..Default::default() }.packs().is_empty(), "1K normals are a resize, not a download");
    }

    #[test]
    fn only_turning_a_pack_off_needs_the_base_again() {
        let full = Build { normals: 4096, cockpit_full: true, cabin_full: true };
        assert!(full.needs_base_again(Build { cockpit_full: false, ..full }));
        assert!(full.needs_base_again(Build { cabin_full: false, ..full }));
        assert!(!full.needs_base_again(Build { normals: 1024, ..full }), "4K to 1K is a resize");
        assert!(!Build::default().needs_base_again(full), "turning packs on lays them over");
    }

    #[test]
    fn normal_maps_follow_their_own_choice_not_the_texture_size() {
        assert_eq!(normal_cap(2048, Build::default()), Some(2048), "no choice: as before, the texture size");
        assert_eq!(normal_cap(1024, Build { normals: 4096, ..Default::default() }), None, "4K normals stay 4K under 1K textures");
        assert_eq!(normal_cap(8192, Build { normals: 1024, ..Default::default() }), Some(1024));
    }

    #[test]
    fn a_release_without_a_pack_drops_only_that_choice() {
        let full = Build { normals: 4096, cockpit_full: true, cabin_full: true };
        assert_eq!(full.without(PACK_CABIN_FULL), Build { cabin_full: false, ..full });
        assert_eq!(full.without(PACK_NORMALS_4K).normals, 0);
    }
}
