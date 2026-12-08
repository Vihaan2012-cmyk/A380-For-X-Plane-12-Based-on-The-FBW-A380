use a380x_xp_engine::{amdb, install, liveries, textures, DEFAULT_REPO};

use std::path::PathBuf;

use install::{Answers, Ctx, Remembered};

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

fn repo(args: &[String]) -> String {
    arg(args, "--repo").or_else(|| std::env::var("FBW_XP_REPO").ok()).unwrap_or_else(|| DEFAULT_REPO.to_owned())
}

/// `--normals 1024|4096`, `--cockpit full|decimated`, `--cabin full|decimated`; None when none is given.
fn build(args: &[String]) -> Option<install::Build> {
    let normals = arg(args, "--normals").and_then(|n| n.parse().ok());
    let cockpit = arg(args, "--cockpit").map(|v| v.eq_ignore_ascii_case("full"));
    let cabin = arg(args, "--cabin").map(|v| v.eq_ignore_ascii_case("full"));
    if normals.is_none() && cockpit.is_none() && cabin.is_none() {
        return None;
    }
    let mut b = install::Build::default();
    b.normals = normals.unwrap_or(0);
    b.cockpit_full = cockpit.unwrap_or(false);
    b.cabin_full = cabin.unwrap_or(false);
    Some(b)
}

fn xplane(args: &[String]) -> Option<PathBuf> {
    arg(args, "--xplane")
        .map(PathBuf::from)
        .or_else(|| Remembered::load().xplane.filter(|p| p.join("Aircraft").is_dir()))
        .or_else(install::detect_xplane)
}

fn usage() -> ! {
    eprintln!(
        "usage (any command takes --sim xp11 for the X-Plane 11 aircraft, and --channel dev or --channel experimental for a test build):\n  engine detect\n  engine status [--xplane DIR] [--repo OWNER/NAME]\n  engine install --xplane DIR [--xplane12 DIR] [--clean] [--cockpit-cap PX] [--textures 2048|4096|8192] [--sasl ZIP] [--sound-pack ZIP] [--sounds fbw|ftsim [--sounds-apply]] [--normals 1024|4096] [--cockpit full|decimated] [--cabin full|decimated] [--converter DIR] [--repo OWNER/NAME]\n  engine uninstall --xplane DIR\n  engine amdb-status\n  engine liveries [--xplane DIR] [--repo OWNER/NAME]\n  engine livery-install --xplane DIR --id ID --edition 2K|4K [--repo OWNER/NAME]\n  engine livery-remove --xplane DIR --folder NAME\n  engine --takeover DIR\n  engine --cockpit-textures PX DIR
  engine --all-textures PX DIR"
    );
    std::process::exit(2);
}

/// Lines for the installer's window, or plain text for a person (`FBW_XP_PLAIN`).
fn ctx() -> Ctx {
    Ctx { json: std::env::var_os("FBW_XP_PLAIN").is_none(), sink: None }
}

fn finish(result: Result<String, String>) {
    let ok = result.is_ok();
    ctx().send(install::Msg::Done(result));
    if !ok {
        std::process::exit(1);
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    install::set_xp11(arg(&args, "--sim").or_else(|| std::env::var("FBW_XP_SIM").ok()).is_some_and(|s| s.eq_ignore_ascii_case("xp11")));
    install::set_channel(arg(&args, "--channel").or_else(|| std::env::var("FBW_XP_CHANNEL").ok()).map_or(install::Channel::Stable, |c| install::channel_from_name(&c)));
    if let Some(i) = args.iter().position(|a| a == "--cockpit-textures") {
        let cap = args.get(i + 1).and_then(|c| c.parse().ok()).unwrap_or(textures::COCKPIT_REDUCED);
        let Some(aircraft) = args.get(i + 2).map(PathBuf::from) else { usage() };
        match textures::cap_cockpit(&aircraft, cap, |_, _| {}) {
            Ok(s) => println!("{} resized to {cap} px ({} -> {} bytes), {} kept", s.resized, s.bytes_before, s.bytes_after, s.kept),
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
        return;
    }
    if let Some(i) = args.iter().position(|a| a == "--all-textures") {
        let Some(cap) = args.get(i + 1).and_then(|c| c.parse().ok()) else { usage() };
        let Some(aircraft) = args.get(i + 2).map(PathBuf::from) else { usage() };
        match textures::cap_all(&aircraft, cap, |_, _| {}) {
            Ok(s) => println!("{} resized to {cap} px ({} -> {} bytes), {} kept", s.resized, s.bytes_before, s.bytes_after, s.kept),
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
        return;
    }
    if let Some(i) = args.iter().position(|a| a == "--takeover") {
        let Some(xplane) = args.get(i + 1).map(PathBuf::from) else { usage() };
        match install::takeover(xplane) {
            Ok(s) => println!("{s}"),
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
        return;
    }
    match args.get(1).map(String::as_str) {
        Some("detect") => {
            let found = xplane(&args);
            println!("{}", serde_json::json!({ "xplane": found, "soundPack": install::detect_sound_pack() }));
        }
        Some("status") => {
            let found = xplane(&args);
            let installed = found.as_deref().and_then(install::installed_version);
            let textures = found.as_deref().and_then(install::installed_textures);
            let (latest, notes, error) = match install::latest_release(&repo(&args)) {
                Ok(r) => (Some(r.version), r.notes, None),
                Err(e) => (None, String::new(), Some(e)),
            };
            println!(
                "{}",
                serde_json::json!({ "xplane": found, "installed": installed, "textures": textures, "latest": latest, "notes": notes, "error": error })
            );
        }
        Some("install") => {
            let Some(xplane) = arg(&args, "--xplane").map(PathBuf::from) else { usage() };
            if !xplane.join("Aircraft").is_dir() {
                return finish(Err(format!("{} has no Aircraft folder. Check the X-Plane folder in Settings.", xplane.display())));
            }
            let answers = Answers {
                xplane,
                msfs_package: install::detect_fbw_package(),
                livery: None,
                sasl: arg(&args, "--sasl").map(PathBuf::from),
                sound_pack: arg(&args, "--sound-pack").map(PathBuf::from).or_else(install::detect_sound_pack),
                converter: arg(&args, "--converter").map(PathBuf::from),
                repo: repo(&args),
                cockpit_cap: arg(&args, "--cockpit-cap").and_then(|c| c.parse().ok()),
                textures: arg(&args, "--textures").and_then(|c| c.parse().ok()),
                clean: args.iter().any(|a| a == "--clean"),
                xplane12: arg(&args, "--xplane12").map(PathBuf::from),
                sounds: arg(&args, "--sounds").as_deref().and_then(install::Sounds::parse),
                sounds_apply: args.iter().any(|a| a == "--sounds-apply"),
                build: build(&args),
            };
            if !install::run(answers, &ctx()) {
                std::process::exit(1);
            }
        }
        Some("uninstall") => {
            let Some(xplane) = arg(&args, "--xplane").map(PathBuf::from) else { usage() };
            finish(install::uninstall(&xplane, &ctx()));
        }
        Some("liveries") => {
            let found = xplane(&args);
            let dir = found.as_deref().map(liveries::liveries_dir);
            let (list, error) = match liveries::available(&repo(&args)) {
                Ok(mut l) => {
                    if let Some(d) = &dir {
                        liveries::mark_installed(&mut l, d);
                    }
                    (l, None)
                }
                Err(e) => (Vec::new(), Some(e)),
            };
            let folders = dir.as_deref().map(liveries::installed_folders).unwrap_or_default();
            println!("{}", serde_json::json!({ "xplane": found, "liveries": list, "installedFolders": folders, "error": error }));
        }
        Some("liveries-list") => match liveries::available(&repo(&args)) {
            Ok(list) => {
                for l in list {
                    println!("{}\t{}\t{}\t{}\t{}", l.id, l.airline, l.name, l.engines, l.editions.keys().cloned().collect::<Vec<_>>().join("/"));
                }
            }
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        },
        Some("livery-install") => {
            let (Some(xplane), Some(id), Some(edition)) = (arg(&args, "--xplane").map(PathBuf::from), arg(&args, "--id"), arg(&args, "--edition")) else { usage() };
            finish(liveries::install(&xplane, &repo(&args), &id, &edition, &ctx()));
        }
        Some("livery-remove") => {
            let (Some(xplane), Some(folder)) = (arg(&args, "--xplane").map(PathBuf::from), arg(&args, "--folder")) else { usage() };
            finish(liveries::remove(&xplane, &folder));
        }
        Some("amdb-status") => {
            let (latest, page, notes, error) = match amdb::latest() {
                Ok(l) => (Some(l.version), Some(l.page), l.notes, None),
                Err(e) => (None, None, String::new(), Some(e)),
            };
            println!(
                "{}",
                serde_json::json!({ "installed": amdb::installed(), "running": amdb::running(), "latest": latest, "page": page, "notes": notes, "error": error })
            );
        }
        _ => usage(),
    }
}
