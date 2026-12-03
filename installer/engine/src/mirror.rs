//! The release mirror (distribution/worker) in front of GitHub Releases; whatever it cannot serve comes from GitHub.

use crate::install::github_get;

pub const MIRROR: &str = "https://fbw-a380x-xp-releases.cdnv1.workers.dev";
pub const OFFICIAL_REPO: &str = "Vihaan2012-cmyk/A380-For-X-Plane-12-Based-on-The-FBW-A380";

fn used(repo: &str) -> bool {
    repo.eq_ignore_ascii_case(OFFICIAL_REPO) && std::env::var_os("FBW_XP_NO_MIRROR").is_none()
}

/// The repository's releases, newest first, in the shape of GitHub's releases API: GitHub's own, the mirror's copy when GitHub refuses (its hourly API limit).
pub fn release_list(repo: &str) -> Result<String, String> {
    let github = github_get(&format!("https://api.github.com/repos/{repo}/releases?per_page=30")).and_then(|r| r.into_string().map_err(|e| e.to_string()));
    match github {
        Ok(text) => Ok(text),
        Err(e) if used(repo) => github_get(&format!("{MIRROR}/releases.json")).and_then(|r| r.into_string().map_err(|e| e.to_string())).map_err(|_| format!("GitHub's release list: {e}")),
        Err(e) => Err(format!("GitHub's release list: {e}")),
    }
}

/// Where a release file downloads from: GitHub.
pub fn file_url(repo: &str, tag: &str, name: &str) -> String {
    format!("https://github.com/{repo}/releases/download/{tag}/{name}")
}

/// The other copy of a release file, to retry when the first fails: the mirror's for a GitHub file, GitHub's for a mirror file.
pub fn github_twin(url: &str) -> Option<String> {
    if let Some(rest) = url.strip_prefix(MIRROR).and_then(|r| r.strip_prefix("/download/")) {
        return Some(format!("https://github.com/{OFFICIAL_REPO}/releases/download/{rest}"));
    }
    let rest = url.strip_prefix(&format!("https://github.com/{OFFICIAL_REPO}/releases/download/"))?;
    used(OFFICIAL_REPO).then(|| format!("{MIRROR}/download/{rest}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_download_from_github() {
        assert_eq!(file_url(OFFICIAL_REPO, "v1.0.5", "a.zip"), format!("https://github.com/{OFFICIAL_REPO}/releases/download/v1.0.5/a.zip"));
        assert_eq!(file_url("me/fork", "v1.0.5", "a.zip"), "https://github.com/me/fork/releases/download/v1.0.5/a.zip");
    }

    #[test]
    fn github_and_the_mirror_are_each_others_fallback() {
        let gh = format!("https://github.com/{OFFICIAL_REPO}/releases/download/liveries/x.zip");
        assert_eq!(github_twin(&gh).unwrap(), format!("{MIRROR}/download/liveries/x.zip"));
        assert_eq!(github_twin(&format!("{MIRROR}/download/liveries/x.zip")).unwrap(), gh);
        assert_eq!(github_twin("https://github.com/o/r/releases/download/v1/x.zip"), None);
    }
}
