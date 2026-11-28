//! "Ayrıntılar" görünümünün bir satırı: sütun metinleri ve Gezgin'deki simge.

use dasher_core::details::{self, format_date};
use dasher_core::store::{Action, Item};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use windows::core::PCWSTR;
use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL};
use windows::Win32::UI::Shell::{
    SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_SMALLICON, SHGFI_TYPENAME, SHGFI_USEFILEATTRIBUTES,
};
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, HICON};

pub struct Icon(pub HICON);

impl Drop for Icon {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyIcon(self.0);
        }
    }
}

pub struct Row {
    pub item: Item,
    pub modified: String,
    pub kind: String,
    pub icon: Option<Icon>,
}

impl Row {
    pub fn new(item: Item) -> Row {
        let details = details::read(&item.path);
        let offline = !details.exists || details::is_network(&item.path);
        let folder = !matches!(item.action, Action::File);
        let (mut icon, type_name) = shell_info(&item.path, offline, folder);
        let kind = match &item.action {
            // Komut satırları Gezgin'deki komut istemi simgesiyle gösterilir.
            Action::Command { command } => {
                let shell = std::env::var_os("ComSpec").map(PathBuf::from).unwrap_or_default();
                icon = shell_info(&shell, false, false).0;
                command.clone()
            }
            _ => type_name,
        };
        Row {
            modified: details.modified.and_then(format_date).unwrap_or_default(),
            kind: if details.exists { kind } else { "Bulunamadı".into() },
            icon,
            item,
        }
    }
}

/// Simge ve Gezgin'in tür adı. `offline` ise diske bakılmadan uzantıdan tahmin edilir.
fn shell_info(path: &Path, offline: bool, folder: bool) -> (Option<Icon>, String) {
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut info = SHFILEINFOW::default();
    let mut flags = SHGFI_ICON | SHGFI_SMALLICON | SHGFI_TYPENAME;
    if offline {
        flags |= SHGFI_USEFILEATTRIBUTES;
    }
    let attributes = if folder { FILE_ATTRIBUTE_DIRECTORY } else { FILE_ATTRIBUTE_NORMAL };
    // SAFETY: Yol sıfır sonlu, `info` bildirilen boyutta.
    let found = unsafe {
        SHGetFileInfoW(
            PCWSTR(wide.as_ptr()),
            attributes,
            Some(&mut info),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            flags,
        )
    };
    if found == 0 {
        return (None, String::new());
    }
    let type_name = info.szTypeName;
    let length = type_name.iter().position(|c| *c == 0).unwrap_or(type_name.len());
    let icon = (!info.hIcon.is_invalid()).then(|| Icon(info.hIcon));
    (icon, String::from_utf16_lossy(&type_name[..length]))
}
