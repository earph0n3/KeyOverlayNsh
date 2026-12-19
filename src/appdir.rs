//! Writable data directory and first-run migration.
//!
//! Presets, background images, hotkeys and saved window state live under
//! `%APPDATA%\KeyOverlay` (falling back to `%LOCALAPPDATA%` or the executable's
//! directory). An installed app cannot write next to its executable, and the
//! old layout (presets/Resources beside the executable) is migrated on the
//! first run.

use std::path::{Path, PathBuf};

const DIR_NAME: &str = "KeyOverlay";

pub fn data_dir() -> PathBuf {
    for variable in ["APPDATA", "LOCALAPPDATA"] {
        if let Some(base) = std::env::var_os(variable)
            && !base.is_empty()
        {
            return PathBuf::from(base).join(DIR_NAME);
        }
    }
    std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Creates the data directory and imports any legacy files next to the
/// executable on the first run.
pub fn prepare(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir.join("presets"))
        .map_err(|error| format!("Could not create {}: {error}", dir.display()))?;
    std::fs::create_dir_all(dir.join("Resources"))
        .map_err(|error| format!("Could not create {}: {error}", dir.display()))?;

    let presets = dir.join("presets");
    let has_presets = std::fs::read_dir(&presets)
        .map(|entries| {
            entries.filter_map(Result::ok).any(|entry| {
                entry
                    .path()
                    .extension()
                    .and_then(|extension| extension.to_str())
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("toml"))
            })
        })
        .unwrap_or(false);
    if has_presets {
        return Ok(());
    }

    let Some(exe_dir) = std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(Path::to_path_buf))
    else {
        return Ok(());
    };
    let same = std::fs::canonicalize(&exe_dir).ok() == std::fs::canonicalize(dir).ok();
    if same {
        return Ok(());
    }

    if exe_dir.join("config.toml").is_file() && !dir.join("config.toml").exists() {
        copy_if_missing(&exe_dir.join("config.toml"), &dir.join("config.toml"));
    }
    copy_directory(&exe_dir.join("presets"), &presets, &["toml"]);
    copy_directory(
        &exe_dir.join("Resources"),
        &dir.join("Resources"),
        &["png", "jpg", "jpeg"],
    );
    Ok(())
}

fn copy_directory(from: &Path, to: &Path, extensions: &[&str]) {
    let Ok(entries) = std::fs::read_dir(from) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let source = entry.path();
        if !source.is_file() {
            continue;
        }
        let allowed = source
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| {
                extensions
                    .iter()
                    .any(|allowed| extension.eq_ignore_ascii_case(allowed))
            });
        if allowed {
            copy_if_missing(&source, &to.join(entry.file_name()));
        }
    }
}

fn copy_if_missing(source: &Path, target: &Path) {
    if target.exists() {
        return;
    }
    if let Err(error) = std::fs::copy(source, target) {
        log::warn!(
            "could not migrate {} to {}: {error}",
            source.display(),
            target.display()
        );
    }
}
