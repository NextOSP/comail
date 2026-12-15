//! Gives an updated Mac copy the app's new name.
//!
//! The updater writes a new version into the bundle the old one ran from, so
//! everyone who updated from Comail still has `Comail.app`, and Finder, the
//! Dock and Launchpad show the file's name, not the name inside it. On the
//! first launch from a bundle with the old name, rename it to `Slim Email.app`
//! and start again from there. Spotlight still finds the app by "Comail"
//! (CFBundleAlternateNames in Info.plist).
//!
//! Nothing is renamed when a `Slim Email.app` sits beside it already, when
//! macOS runs the app from a translocated copy (a quarantined download opened
//! in place), or when the folder can't be written; the app then just starts.

use std::path::{Path, PathBuf};

const OLD_BUNDLE: &str = "Comail.app";
const NEW_BUNDLE: &str = "Slim Email.app";

/// The bundle to rename and its new path, for the executable at `exe`
/// (`…/Comail.app/Contents/MacOS/comail`), or None when it keeps its name.
fn rename_target(exe: &Path) -> Option<(PathBuf, PathBuf)> {
    let bundle = exe.parent()?.parent()?.parent()?;
    if bundle.file_name()? != OLD_BUNDLE
        || bundle
            .components()
            .any(|c| c.as_os_str() == "AppTranslocation")
    {
        return None;
    }
    Some((bundle.to_path_buf(), bundle.with_file_name(NEW_BUNDLE)))
}

/// Renames an old-named bundle and starts the app again from the new name
/// once this process has exited. True means the caller must exit now.
pub fn rename_and_relaunch() -> bool {
    // A development build never renames itself, unless asked to for a test.
    if cfg!(debug_assertions) && std::env::var_os("SLIM_EMAIL_TEST_RENAME").is_none() {
        return false;
    }
    let Some((old, new)) = std::env::current_exe().ok().and_then(|e| rename_target(&e)) else {
        return false;
    };
    if new.exists() {
        tracing::info!(old = %old.display(), "bundle rename skipped: {NEW_BUNDLE} exists");
        return false;
    }
    if let Err(e) = std::fs::rename(&old, &new) {
        tracing::warn!(old = %old.display(), "could not rename the app bundle: {e}");
        return false;
    }
    // `open` would only bring this copy forward while it runs (same bundle
    // id), so wait for it to exit first. The launch's arguments (the login
    // item's --autostart) go along.
    let relaunch = std::process::Command::new("/bin/sh")
        .arg("-c")
        .arg(r#"while kill -0 "$1" 2>/dev/null; do sleep 0.1; done; app=$2; shift 2; exec /usr/bin/open "$app" --args "$@""#)
        .arg("sh")
        .arg(std::process::id().to_string())
        .arg(&new)
        .args(std::env::args_os().skip(1))
        .spawn();
    match relaunch {
        Ok(_) => {
            tracing::info!(new = %new.display(), "renamed the app bundle; starting again from it");
            true
        }
        Err(e) => {
            // Renamed but can't restart: keep running from the moved bundle,
            // which works; the new name shows from the next launch.
            tracing::warn!("renamed the app bundle but could not relaunch: {e}");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renames_only_the_old_bundle_name() {
        let (old, new) =
            rename_target(Path::new("/Applications/Comail.app/Contents/MacOS/comail")).unwrap();
        assert_eq!(old, Path::new("/Applications/Comail.app"));
        assert_eq!(new, Path::new("/Applications/Slim Email.app"));

        let user = rename_target(Path::new(
            "/Users/a/Applications/Comail.app/Contents/MacOS/comail",
        ));
        assert_eq!(
            user.unwrap().1,
            Path::new("/Users/a/Applications/Slim Email.app")
        );

        for kept in [
            "/Applications/Slim Email.app/Contents/MacOS/comail",
            "/Applications/My Comail.app/Contents/MacOS/comail",
            "/private/var/folders/x/T/AppTranslocation/ABC/d/Comail.app/Contents/MacOS/comail",
            "/usr/bin/comail",
            "comail",
        ] {
            assert!(rename_target(Path::new(kept)).is_none(), "{kept}");
        }
    }
}
