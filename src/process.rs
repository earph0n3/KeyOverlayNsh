//! Foreground process lookup for the auto-show feature.
//!
//! The overlay only needs the executable name of the current foreground
//! window. Polling is throttled by the caller; this module does a single
//! lookup per call.

/// Returns whether auto-show is configured with a usable process name.
pub fn auto_show_active(enabled: bool, target: &str) -> bool {
    enabled && !normalize(target).is_empty()
}

/// Combines the manual master switch, auto-show settings and the latest
/// foreground match into the effective overlay visibility.
pub fn desired_overlay_visible(
    master_visible: bool,
    auto_active: bool,
    process_matched: bool,
) -> bool {
    master_visible && (!auto_active || process_matched)
}

/// Compares a configured process name with an executable path or file name.
///
/// Matching is case-insensitive, accepts the `.exe` suffix on either side,
/// and ignores any directory part in either argument.
pub fn matches_target(target: &str, process: &str) -> bool {
    let target = normalize(target);
    let process = normalize(process);
    if target.is_empty() || process.is_empty() {
        return false;
    }
    if target.ends_with(".exe") {
        process == target
    } else {
        process.strip_suffix(".exe").unwrap_or(&process) == target
    }
}

fn normalize(value: &str) -> String {
    let trimmed = value.trim().trim_matches('"');
    trimmed
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(trimmed)
        .trim()
        .to_ascii_lowercase()
}

/// Whether the current foreground process matches `target`.
pub fn foreground_process_matches(target: &str) -> bool {
    foreground_process_name()
        .as_deref()
        .is_some_and(|process| matches_target(target, process))
}

#[cfg(target_os = "windows")]
fn foreground_process_name() -> Option<String> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowThreadProcessId,
    };

    // SAFETY: plain Win32 queries with a stack buffer and a handle closed
    // before returning.
    unsafe {
        let window = GetForegroundWindow();
        if window.is_null() {
            return None;
        }
        let mut pid = 0u32;
        if GetWindowThreadProcessId(window, &mut pid) == 0 || pid == 0 {
            return None;
        }
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return None;
        }
        let mut buffer = [0u16; 1024];
        let mut len = buffer.len() as u32;
        let ok = QueryFullProcessImageNameW(process, 0, buffer.as_mut_ptr(), &mut len);
        CloseHandle(process);
        if ok == 0 || len == 0 {
            return None;
        }
        Some(String::from_utf16_lossy(&buffer[..len as usize]))
    }
}

#[cfg(not(target_os = "windows"))]
fn foreground_process_name() -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn process_names_match_case_insensitively_with_or_without_exe_or_path() {
        assert!(matches_target("osu!.exe", "osu!.exe"));
        assert!(matches_target("OSU!.EXE", r"C:\Games\osu!\osu!.exe"));
        assert!(matches_target("osu!", "osu!.exe"));
        assert!(matches_target(r"C:\Games\osu!\osu!.exe", "osu!.exe"));
        assert!(matches_target("  \"osu!\"  ", "osu!.exe"));
        assert!(!matches_target("osu!.exe", "notepad.exe"));
        assert!(!matches_target("osu", "osu!.exe"));
        assert!(!matches_target("", "osu!.exe"));
        assert!(!matches_target("osu!.exe", ""));
    }

    #[test]
    fn visibility_combines_master_switch_and_process_match() {
        assert!(desired_overlay_visible(true, false, false));
        assert!(!desired_overlay_visible(false, false, true));
        assert!(desired_overlay_visible(true, true, true));
        assert!(!desired_overlay_visible(true, true, false));
        assert!(!desired_overlay_visible(false, true, true));
    }

    #[test]
    fn auto_show_requires_enabled_and_a_non_empty_process() {
        assert!(auto_show_active(true, "osu!.exe"));
        assert!(!auto_show_active(false, "osu!.exe"));
        assert!(!auto_show_active(true, "   "));
        assert!(!auto_show_active(true, ""));
    }
}
