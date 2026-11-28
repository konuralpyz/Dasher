//! "Windows ile başlat": HKCU `Run` anahtarındaki `Dasher` değeri.

use windows::core::{w, Result, HSTRING, PCWSTR};
use windows::Win32::System::Registry::{
    RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ,
};

const RUN: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const VALUE: PCWSTR = w!("Dasher");

pub fn is_enabled() -> bool {
    unsafe { RegGetValueW(HKEY_CURRENT_USER, RUN, VALUE, RRF_RT_REG_SZ, None, None, None) }.is_ok()
}

pub fn set(enabled: bool) -> Result<()> {
    if !enabled {
        return unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, VALUE) }.ok();
    }
    let exe = std::env::current_exe()?;
    let command = HSTRING::from(format!("\"{}\"", exe.display()));
    // Boyut bayt cinsindendir ve sondaki sıfırı kapsar.
    let bytes = (command.len() as u32 + 1) * 2;
    unsafe {
        RegSetKeyValueW(HKEY_CURRENT_USER, RUN, VALUE, REG_SZ.0, Some(command.as_ptr().cast()), bytes)
    }
    .ok()
}
