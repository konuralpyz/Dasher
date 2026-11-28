//! Yerel menüler, dosya seçicileri, ileti kutusu ve öğe düzenleme penceresi.

use dasher_core::store::{Action, Item};
use std::path::{Path, PathBuf};
use windows::core::{w, Result, HSTRING, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_INPROC_SERVER};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FileOpenDialog, IFileOpenDialog, FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::*;

pub struct MenuEntry {
    pub id: u32,
    pub label: PCWSTR,
    pub checked: bool,
}

impl MenuEntry {
    pub fn new(id: u32, label: PCWSTR) -> MenuEntry {
        MenuEntry { id, label, checked: false }
    }

    /// Kimliği 0 olan girdi ayraç çizgisidir.
    pub fn separator() -> MenuEntry {
        MenuEntry::new(0, PCWSTR::null())
    }
}

/// İmlecin üstünde açılır; seçilen kimliği, vazgeçilirse 0 döndürür.
pub fn menu(owner: HWND, entries: &[MenuEntry]) -> u32 {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return 0 };
        for entry in entries {
            let flags = match entry {
                MenuEntry { id: 0, .. } => MF_SEPARATOR,
                MenuEntry { checked: true, .. } => MF_STRING | MF_CHECKED,
                _ => MF_STRING,
            };
            let _ = AppendMenuW(menu, flags, entry.id as usize, entry.label);
        }
        let mut cursor = POINT::default();
        let _ = GetCursorPos(&mut cursor);
        let chosen = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN,
            cursor.x,
            cursor.y,
            None,
            owner,
            None,
        );
        let _ = DestroyMenu(menu);
        chosen.0 as u32
    }
}

pub fn warn(owner: Option<HWND>, message: &str) {
    unsafe {
        MessageBoxW(
            owner,
            &HSTRING::from(message),
            w!("Dasher"),
            MB_OK | MB_ICONWARNING | MB_SETFOREGROUND | MB_TOPMOST,
        );
    }
}

pub fn pick_file(owner: HWND) -> Option<PathBuf> {
    pick(owner, false, &[]).ok()
}

pub fn pick_folder(owner: HWND) -> Option<PathBuf> {
    pick(owner, true, &[]).ok()
}

pub fn pick_image(owner: HWND) -> Option<PathBuf> {
    let images = COMDLG_FILTERSPEC {
        pszName: w!("Görseller"),
        pszSpec: w!("*.png;*.jpg;*.jpeg;*.bmp;*.gif;*.tif;*.tiff;*.webp;*.mp4;*.m4v;*.mov;*.wmv;*.avi"),
    };
    pick(owner, false, &[images]).ok()
}

/// Vazgeçilirse de hata döner.
fn pick(owner: HWND, folders: bool, types: &[COMDLG_FILTERSPEC]) -> Result<PathBuf> {
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        let mut options = dialog.GetOptions()? | FOS_FORCEFILESYSTEM;
        if folders {
            options |= FOS_PICKFOLDERS;
        }
        dialog.SetOptions(options)?;
        if !types.is_empty() {
            dialog.SetFileTypes(types)?;
        }
        dialog.Show(Some(owner))?;
        let name = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let path = PathBuf::from(String::from_utf16_lossy(name.as_wide()));
        CoTaskMemFree(Some(name.0 as *const _));
        Ok(path)
    }
}

const DIALOG_ITEM: u16 = 101;
const ID_NAME: i32 = 1001;
const ID_PATH: i32 = 1002;
const ID_BROWSE: i32 = 1003;
const ID_COMMAND_LABEL: i32 = 1004;
const ID_COMMAND: i32 = 1005;
const ID_PATH_LABEL: i32 = 1006;
const DEFAULT_COMMAND: &str = "npx expo start";

struct Form {
    initial: Option<Item>,
    result: Option<Item>,
}

impl Form {
    /// Dosya ve klasör öğelerinde komut alanı yoktur.
    fn is_command(&self) -> bool {
        !matches!(&self.initial, Some(Item { action: Action::File | Action::Folder, .. }))
    }
}

/// `initial` yoksa yeni komut öğesi, varsa o öğeyi düzenleme.
pub fn edit_item(owner: HWND, initial: Option<&Item>) -> Option<Item> {
    let mut form = Form { initial: initial.cloned(), result: None };
    unsafe {
        let instance = GetModuleHandleW(None).ok()?;
        DialogBoxParamW(
            Some(instance.into()),
            PCWSTR(DIALOG_ITEM as usize as *const u16),
            Some(owner),
            Some(item_proc),
            LPARAM(&mut form as *mut Form as isize),
        );
    }
    form.result
}

unsafe fn read(dialog: HWND, id: i32) -> String {
    let Ok(control) = GetDlgItem(Some(dialog), id) else { return String::new() };
    let mut buffer = vec![0u16; GetWindowTextLengthW(control) as usize + 1];
    let length = GetWindowTextW(control, &mut buffer) as usize;
    String::from_utf16_lossy(&buffer[..length]).trim().to_string()
}

unsafe fn write(dialog: HWND, id: i32, text: &str) {
    let _ = SetDlgItemTextW(dialog, id, &HSTRING::from(text));
}

unsafe fn validate(dialog: HWND, command: bool) {
    let complete = !read(dialog, ID_PATH).is_empty() && (!command || !read(dialog, ID_COMMAND).is_empty());
    if let Ok(ok) = GetDlgItem(Some(dialog), IDOK.0) {
        let _ = EnableWindow(ok, complete);
    }
}

unsafe fn initialize(dialog: HWND, form: &Form) {
    let command = form.is_command();
    match &form.initial {
        Some(item) => {
            let _ = SetWindowTextW(dialog, w!("Düzenle"));
            write(dialog, ID_NAME, &item.name);
            write(dialog, ID_PATH, &item.path.to_string_lossy());
            if let Action::Command { command } = &item.action {
                write(dialog, ID_COMMAND, command);
            }
        }
        None => {
            let _ = SetWindowTextW(dialog, w!("Komut ekle"));
            write(dialog, ID_COMMAND, DEFAULT_COMMAND);
        }
    }
    if !command {
        write(dialog, ID_PATH_LABEL, "Yol");
        for id in [ID_COMMAND_LABEL, ID_COMMAND] {
            if let Ok(control) = GetDlgItem(Some(dialog), id) {
                let _ = ShowWindow(control, SW_HIDE);
            }
        }
    }
    validate(dialog, command);
    let _ = SetForegroundWindow(dialog);
}

unsafe fn submit(dialog: HWND, form: &mut Form) {
    let path = PathBuf::from(read(dialog, ID_PATH).trim_matches('"'));
    let mut name = read(dialog, ID_NAME);
    if name.is_empty() {
        name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
    }
    let action = match &form.initial {
        Some(item) if !form.is_command() => item.action.clone(),
        _ => Action::Command { command: read(dialog, ID_COMMAND) },
    };
    form.result = Some(Item { name, path, action });
}

unsafe extern "system" fn item_proc(dialog: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> isize {
    if message == WM_INITDIALOG {
        SetWindowLongPtrW(dialog, GWLP_USERDATA, lparam.0);
        initialize(dialog, &*(lparam.0 as *const Form));
        return 1;
    }
    // SAFETY: `edit_item` içindeki `Form`, pencere kapanana kadar yaşar.
    let Some(form) = (GetWindowLongPtrW(dialog, GWLP_USERDATA) as *mut Form).as_mut() else { return 0 };
    if message != WM_COMMAND {
        return 0;
    }
    let id = (wparam.0 & 0xffff) as i32;
    let notification = (wparam.0 >> 16) as u32;
    match id {
        ID_PATH | ID_COMMAND if notification == EN_CHANGE => validate(dialog, form.is_command()),
        ID_BROWSE => {
            let wants_file = matches!(&form.initial, Some(Item { action: Action::File, .. }));
            let picked = if wants_file { pick_file(dialog) } else { pick_folder(dialog) };
            if let Some(path) = picked {
                write(dialog, ID_PATH, &Path::new(&path).to_string_lossy());
            }
        }
        id if id == IDOK.0 => {
            submit(dialog, form);
            let _ = EndDialog(dialog, 1);
        }
        id if id == IDCANCEL.0 => {
            let _ = EndDialog(dialog, 0);
        }
        _ => return 0,
    }
    1
}
