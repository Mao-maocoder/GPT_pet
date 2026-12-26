use std::path::{Path, PathBuf};

// Finder can launch apps without Homebrew or npm in PATH. Only extend
// the environment of the child processes that this application starts.
pub(super) fn search_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(path) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&path).filter(|p| p.is_absolute()));
    }
    if let Some(home) = std::env::var_os("HOME") {
        for sub in [".local/bin", ".volta/bin", ".npm-global/bin"] {
            dirs.push(Path::new(&home).join(sub));
        }
    }
    for path in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"] {
        dirs.push(path.into());
    }
    dirs
}

pub(super) fn cli_path(path: &Path) -> PathBuf {
    if path.extension().is_some_and(|ext| ext == "app") {
        return path.join("Contents/Resources/codex");
    }
    // The main Electron process is also named Codex. Do not relaunch it
    // as an app-server, even if the bundled CLI is missing.
    if path.ends_with("Contents/MacOS/Codex") || path.ends_with("Contents/MacOS/codex") {
        return path
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("Resources/codex");
    }
    path.to_owned()
}

#[cfg(target_os = "macos")]
pub(super) fn executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata()
        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(target_os = "macos")]
pub(super) fn installed_cli() -> Option<PathBuf> {
    let mut apps = vec![PathBuf::from("/Applications/Codex.app")];
    if let Some(home) = std::env::var_os("HOME") {
        apps.push(Path::new(&home).join("Applications/Codex.app"));
    }
    apps.iter()
        .map(|p| cli_path(p))
        .chain(search_dirs().into_iter().map(|dir| dir.join("codex")))
        .find(|path| executable(path))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gui_and_bundle_resolve_to_cli() {
        let cli = Path::new("/Users/Mac User/Applications/Codex.app/Contents/Resources/codex");
        assert_eq!(
            cli_path(Path::new("/Users/Mac User/Applications/Codex.app")),
            cli
        );
        assert_eq!(
            cli_path(Path::new(
                "/Users/Mac User/Applications/Codex.app/Contents/MacOS/Codex"
            )),
            cli
        );
        assert_eq!(cli_path(cli), cli);
        assert_eq!(
            cli_path(Path::new("/opt/homebrew/bin/codex")),
            Path::new("/opt/homebrew/bin/codex")
        );
    }

    #[test]
    fn both_homebrew_prefixes_are_searched() {
        let paths = search_dirs();
        assert!(paths.contains(&PathBuf::from("/opt/homebrew/bin")));
        assert!(paths.contains(&PathBuf::from("/usr/local/bin")));
    }
}
