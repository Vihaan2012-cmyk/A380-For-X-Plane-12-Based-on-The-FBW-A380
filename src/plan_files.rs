//! RTE SEL on the MFD's INIT page: X-Plane's flight plans (`Output/FMS plans/*.fms`), the one
//! being loaded, and the footer messages about how it went.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use fms_host::PlanFileResult;

const FOLDER: &str = "Output/FMS plans";
/// The newest plans; the menu scrolls, but not through years of them.
const MAX_LISTED: usize = 40;
const MAX_NAME: usize = 24;
/// Real plans are a few kilobytes.
const MAX_BYTES: u64 = 1024 * 1024;
/// The FMS restarts after a crash and forgets what it was asked.
const TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Default)]
pub struct PlanFiles {
    paths: Vec<PathBuf>,
    names: Vec<String>,
    messages: Vec<String>,
    waiting: Option<(u64, Instant)>,
}

/// The `.fms` files in `folder`, newest first.
fn newest(folder: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(folder) else { return Vec::new() };
    let mut files: Vec<_> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("fms")))
        .filter_map(|p| {
            let m = std::fs::metadata(&p).ok().filter(|m| m.is_file())?;
            Some((m.modified().ok(), p))
        })
        .collect();
    files.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    files.truncate(MAX_LISTED);
    files.into_iter().map(|(_, p)| p).collect()
}

fn name(path: &Path) -> String {
    path.file_stem().unwrap_or_default().to_string_lossy().to_uppercase().chars().take(MAX_NAME).collect()
}

fn read_plan(path: &Path) -> Result<String, String> {
    let size = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    if size > MAX_BYTES {
        return Err(format!("{size} bytes is too large for a flight plan"));
    }
    std::fs::read(path).map(|b| String::from_utf8_lossy(&b).into_owned()).map_err(|e| e.to_string())
}

impl PlanFiles {
    /// Reads the folder again.
    pub fn list(&mut self) {
        if let Some(root) = crate::xp::system_path() {
            self.list_in(&root.join(FOLDER));
        }
    }

    fn list_in(&mut self, folder: &Path) {
        self.messages.clear();
        self.paths = newest(folder);
        self.names = self.paths.iter().map(|p| name(p)).collect();
        if self.paths.is_empty() {
            crate::log(&format!("native mfd: RTE SEL: no .fms files in {}", folder.display()));
            self.messages.push("NO FMS PLANS FOUND".into());
        }
    }

    pub fn names(&self) -> &[String] {
        &self.names
    }

    pub fn messages(&self) -> &[String] {
        &self.messages
    }

    pub fn clear_messages(&mut self) {
        self.messages.clear();
    }

    /// The text of the listed file `i`.
    pub fn read(&mut self, i: usize) -> Option<String> {
        self.messages.clear();
        let path = self.paths.get(i)?;
        match read_plan(path) {
            Ok(text) => {
                crate::log(&format!("native mfd: RTE SEL: loading {}", path.display()));
                Some(text)
            }
            Err(e) => {
                crate::log(&format!("native mfd: RTE SEL: {}: {e}", path.display()));
                self.messages.push("FMS PLAN NOT LOADED".into());
                None
            }
        }
    }

    pub fn sent(&mut self, id: u64) {
        self.waiting = Some((id, Instant::now()));
    }

    /// Whether the plan sent to the FMS was loaded, once the FMS has answered.
    pub fn poll(&mut self, result: Option<&PlanFileResult>) -> Option<bool> {
        let (id, since) = self.waiting?;
        let result = match result.filter(|r| r.id == id) {
            Some(r) => r.clone(),
            None if since.elapsed() > TIMEOUT => PlanFileResult { id, error: Some("the FMS did not answer".into()), skipped: Vec::new() },
            None => return None,
        };
        self.waiting = None;
        if let Some(e) = result.error {
            crate::log(&format!("native mfd: RTE SEL: plan not loaded: {e}"));
            self.messages.push("FMS PLAN NOT LOADED".into());
            return Some(false);
        }
        for s in &result.skipped {
            crate::log(&format!("native mfd: RTE SEL: not in the navigation database: {s}"));
            self.messages.push(format!("{s} NOT LOADED"));
        }
        Some(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_only_fms_files_newest_first() {
        let dir = std::env::temp_dir().join(format!("fbw-plan-files-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("folder.fms")).unwrap();
        for (i, f) in ["old.fms", "new one.FMS", "notes.txt"].iter().enumerate() {
            let file = std::fs::File::create(dir.join(f)).unwrap();
            file.set_modified(std::time::UNIX_EPOCH + Duration::from_secs(1000 + i as u64)).unwrap();
        }
        let mut p = PlanFiles::default();
        p.list_in(&dir);
        assert_eq!(p.names(), ["NEW ONE", "OLD"]);
        assert!(p.messages().is_empty());
        assert!(p.read(1).is_some());
        assert!(p.read(9).is_none());
        std::fs::remove_dir_all(&dir).unwrap();
        p.list_in(&dir);
        assert!(p.names().is_empty());
        assert_eq!(p.messages(), ["NO FMS PLANS FOUND"]);
    }

    #[test]
    fn only_the_answer_to_the_last_plan_counts() {
        let mut p = PlanFiles::default();
        assert_eq!(p.poll(Some(&PlanFileResult::default())), None);
        p.sent(7);
        assert_eq!(p.poll(None), None);
        assert_eq!(p.poll(Some(&PlanFileResult { id: 6, ..Default::default() })), None);
        assert_eq!(p.poll(Some(&PlanFileResult { id: 7, error: None, skipped: vec!["SID CPT3G".into()] })), Some(true));
        assert_eq!(p.messages(), ["SID CPT3G NOT LOADED"]);
        p.sent(8);
        p.clear_messages();
        assert_eq!(p.poll(Some(&PlanFileResult { id: 8, error: Some("bad".into()), skipped: vec![] })), Some(false));
        assert_eq!(p.messages(), ["FMS PLAN NOT LOADED"]);
    }
}
