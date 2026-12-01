//! The release mirror (distribution/worker) in front of GitHub Releases; whatever it cannot serve comes from GitHub.

use crate::install::github_get;

pub const MIRROR: &str = "https://fbw-a380x-xp-releases.cdnv1.workers.dev";
pub const OFFICIAL_REPO: &str = "Vihaan2012-cmyk/A380-For-X-Plane-12-Based-on-The-FBW-A380";

fn used(repo: &str) -> bool {
    repo.eq_ignore_ascii_case(OFFICIAL_REPO) && std::env::var_os("FBW_XP_NO_MIRROR").is_none()
}

/// The repository's releases, newest first, in the shape of GitHub's releases API.
pub fn release_list(repo: &str) -> Result<String, String> {
    if used(repo) {
        if let Ok(text) = github_get(&format!("{MIRROR}/releases.json")).and_then(|r| r.into_string().map_err(|e| e.to_string())) {
            return Ok(text);
        }
    }
    github_get(&format!("https://api.github.com/repos/{repo}/releases?per_page=30"))?
        .into_string()
        .map_err(|e| format!("GitHub's release list: {e}"))
}

/// Where a release file downloads from.
pub fn file_url(repo: &str, tag: &str, name: &str) -> String {
    if used(repo) {
        format!("{MIRROR}/download/{tag}/{name}")
    } else {
        format!("https://github.com/{repo}/releases/download/{tag}/{name}")
    }
}

/// The GitHub URL of a file the mirror serves, to retry when the mirror fails.
pub fn github_twin(url: &str) -> Option<String> {
    let rest = url.strip_prefix(MIRROR)?.strip_prefix("/download/")?;
    Some(format!("https://github.com/{OFFICIAL_REPO}/releases/download/{rest}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_official_repository_goes_through_the_mirror() {
        assert_eq!(file_url(OFFICIAL_REPO, "v1.0.5", "a.zip"), format!("{MIRROR}/download/v1.0.5/a.zip"));
        assert_eq!(file_url("me/fork", "v1.0.5", "a.zip"), "https://github.com/me/fork/releases/download/v1.0.5/a.zip");
    }

    #[test]
    fn a_mirror_url_falls_back_to_the_same_file_on_github() {
        let twin = github_twin(&format!("{MIRROR}/download/liveries/x.zip")).unwrap();
        assert_eq!(twin, format!("https://github.com/{OFFICIAL_REPO}/releases/download/liveries/x.zip"));
        assert_eq!(github_twin("https://github.com/o/r/releases/download/v1/x.zip"), None);
    }
}
