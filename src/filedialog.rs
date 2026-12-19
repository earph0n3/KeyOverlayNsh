//! Native open/save file dialogs (Windows common dialogs).

use std::path::{Path, PathBuf};

use windows_sys::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, GetSaveFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR,
    OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST, OPENFILENAMEW,
};

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// A filter in `OPENFILENAMEW` form:
/// description, pattern, description, pattern, empty, empty.
fn filter(descriptions: &[(&str, &str)]) -> Vec<u16> {
    let mut out = Vec::new();
    for (description, pattern) in descriptions {
        out.extend(description.encode_utf16());
        out.push(0);
        out.extend(pattern.encode_utf16());
        out.push(0);
    }
    out.push(0);
    out
}

pub fn open_file(
    title: &str,
    start_dir: &Path,
    filters: &[(&str, &str)],
    default_extension: &str,
) -> Option<PathBuf> {
    let mut buffer = vec![0u16; 32768];
    let title = wide(title);
    let filter = filter(filters);
    let initial = wide(&start_dir.to_string_lossy());
    let extension = wide(default_extension);

    let mut dialog = OPENFILENAMEW::default();
    dialog.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    dialog.lpstrFilter = filter.as_ptr();
    dialog.nFilterIndex = 1;
    dialog.lpstrFile = buffer.as_mut_ptr();
    dialog.nMaxFile = buffer.len() as u32;
    dialog.lpstrInitialDir = initial.as_ptr();
    dialog.lpstrTitle = title.as_ptr();
    dialog.lpstrDefExt = extension.as_ptr();
    dialog.Flags = OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR;

    let accepted = unsafe { GetOpenFileNameW(&mut dialog) } != 0;
    if accepted {
        path_from_buffer(&buffer)
    } else {
        None
    }
}

pub fn save_file(
    title: &str,
    start_dir: &Path,
    default_name: &str,
    filters: &[(&str, &str)],
    default_extension: &str,
) -> Option<PathBuf> {
    let mut buffer = vec![0u16; 32768];
    let name: Vec<u16> = default_name.encode_utf16().collect();
    buffer[..name.len()].copy_from_slice(&name);

    let title = wide(title);
    let filter = filter(filters);
    let initial = wide(&start_dir.to_string_lossy());
    let extension = wide(default_extension);

    let mut dialog = OPENFILENAMEW::default();
    dialog.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    dialog.lpstrFilter = filter.as_ptr();
    dialog.nFilterIndex = 1;
    dialog.lpstrFile = buffer.as_mut_ptr();
    dialog.nMaxFile = buffer.len() as u32;
    dialog.lpstrInitialDir = initial.as_ptr();
    dialog.lpstrTitle = title.as_ptr();
    dialog.lpstrDefExt = extension.as_ptr();
    dialog.Flags = OFN_EXPLORER | OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR;

    let accepted = unsafe { GetSaveFileNameW(&mut dialog) } != 0;
    if accepted {
        path_from_buffer(&buffer)
    } else {
        None
    }
}

fn path_from_buffer(buffer: &[u16]) -> Option<PathBuf> {
    let len = buffer.iter().position(|&unit| unit == 0).unwrap_or(buffer.len());
    let text = String::from_utf16_lossy(&buffer[..len]);
    if text.is_empty() {
        None
    } else {
        Some(PathBuf::from(text))
    }
}
