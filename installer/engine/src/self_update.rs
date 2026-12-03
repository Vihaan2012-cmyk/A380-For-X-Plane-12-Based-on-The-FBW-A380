//! The installer updating itself: CI attaches `installer.json` ({"version"}) next to the installer files of each release.

use std::io::Read;
use std::path::{Path, PathBuf};

use crate::install::github_get;

pub const MARKER: &str = "installer.json";

fn parse(v: &str) -> Vec<u64> {
    v.trim().trim_start_matches('v').split('.').map(|p| p.parse().unwrap_or(0)).collect()
}

/// True when `candidate` is a later version than `current`.
pub fn newer(candidate: &str, current: &str) -> bool {
    parse(candidate) > parse(current)
}

/// The newest installer `asset` newer than `current`: (version, download URL).
pub fn available(repo: &str, current: &str, asset: &str) -> Result<Option<(String, String)>, String> {
    let list = github_get(&format!("https://api.github.com/repos/{repo}/releases?per_page=10"))?.into_string().map_err(|e| e.to_string())?;
    let releases: serde_json::Value = serde_json::from_str(&list).map_err(|e| format!("release list: {e}"))?;
    for r in releases.as_array().into_iter().flatten().filter(|r| !r["draft"].as_bool().unwrap_or(false) && !r["prerelease"].as_bool().unwrap_or(false)) {
        let url_of = |name: &str| r["assets"].as_array().into_iter().flatten().find(|a| a["name"] == name).and_then(|a| a["browser_download_url"].as_str()).map(str::to_string);
        let (Some(marker), Some(exe)) = (url_of(MARKER), url_of(asset)) else { continue };
        let info: serde_json::Value = serde_json::from_str(&github_get(&marker)?.into_string().map_err(|e| e.to_string())?).map_err(|e| format!("{MARKER}: {e}"))?;
        let version = info["version"].as_str().unwrap_or("").to_string();
        return Ok(newer(&version, current).then_some((version, exe)));
    }
    Ok(None)
}

/// The previous copy a finished update leaves next to the running installer.
pub fn old_copy(exe: &Path) -> PathBuf {
    exe.with_extension("old")
}

/// Downloads the new installer, puts it in place of `exe` (Windows lets a running exe be renamed) and returns its path.
pub fn install(url: &str, exe: &Path) -> Result<PathBuf, String> {
    let mut bytes = Vec::new();
    github_get(url)?.into_reader().take(256 << 20).read_to_end(&mut bytes).map_err(|e| format!("download: {e}"))?;
    if bytes.len() < 100_000 {
        return Err(format!("download: only {} bytes", bytes.len()));
    }
    let new = exe.with_extension("new");
    std::fs::write(&new, &bytes).map_err(|e| format!("{}: {e}", new.display()))?;
    let old = old_copy(exe);
    let _ = std::fs::remove_file(&old);
    std::fs::rename(exe, &old).map_err(|e| format!("{}: {e}", exe.display()))?;
    if let Err(e) = std::fs::rename(&new, exe) {
        let _ = std::fs::rename(&old, exe);
        return Err(format!("{}: {e}", exe.display()));
    }
    Ok(exe.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_by_number() {
        assert!(newer("0.3.1", "0.3.0"));
        assert!(newer("0.10.0", "0.9.9"));
        assert!(newer("v1.0", "0.3.0"));
        assert!(!newer("0.3.0", "0.3.0"));
        assert!(!newer("0.2.9", "0.3.0"));
    }

    #[test]
    fn an_update_swaps_the_file_and_keeps_the_old_copy() {
        let dir = std::env::temp_dir().join(format!("self-update-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("A380-for-X-Plane-Installer.exe");
        std::fs::write(&exe, b"old").unwrap();
        std::fs::write(exe.with_extension("new"), b"new").unwrap();
        std::fs::rename(&exe, old_copy(&exe)).unwrap();
        std::fs::rename(exe.with_extension("new"), &exe).unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"new");
        assert_eq!(std::fs::read(old_copy(&exe)).unwrap(), b"old");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
