//! "Ayrıntılar" görünümündeki sütunların dosya bilgileri.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows::Win32::Storage::FileSystem::GetDriveTypeW;
use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};

#[derive(Debug, PartialEq, Eq)]
pub struct Details {
    pub exists: bool,
    pub modified: Option<SystemTime>,
}

const DRIVE_REMOTE: u32 = 4;

/// Ağ yollarına dokunulmaz: ulaşılamayan bir sunucu arayüzü (ve görev çubuğunu) bekletir.
pub fn is_network(path: &Path) -> bool {
    is_network_with(path, |root| {
        let wide: Vec<u16> = root.encode_utf16().chain(Some(0)).collect();
        // SAFETY: Sıfır sonlu dizgi. Sürücü türü yerel eşlemeden okunur, sunucuya gidilmez.
        unsafe { GetDriveTypeW(PCWSTR(wide.as_ptr())) }
    })
}

/// `\sunucu\...` yolları ve ağ sürücüsüne bağlanmış harfler (`Z:\...`).
fn is_network_with(path: &Path, drive_type: impl Fn(&str) -> u32) -> bool {
    let text = path.as_os_str().to_string_lossy();
    if text.starts_with(r"\\") {
        return true;
    }
    let mut chars = text.chars();
    match (chars.next(), chars.next()) {
        (Some(letter), Some(':')) if letter.is_ascii_alphabetic() => {
            drive_type(&format!("{letter}:\\")) == DRIVE_REMOTE
        }
        _ => false,
    }
}

pub fn read(path: &Path) -> Details {
    if is_network(path) {
        return Details { exists: true, modified: None };
    }
    match std::fs::metadata(path) {
        Ok(metadata) => Details { exists: true, modified: metadata.modified().ok() },
        Err(_) => Details { exists: false, modified: None },
    }
}

fn format_parts(year: u16, month: u16, day: u16, hour: u16, minute: u16) -> String {
    format!("{day:02}.{month:02}.{year} {hour:02}:{minute:02}")
}

/// Yerel saatle "gg.aa.yyyy ss:dd".
pub fn format_date(time: SystemTime) -> Option<String> {
    // FILETIME 1601'den beri 100 ns sayar.
    const UNIX_AS_FILETIME: u64 = 116_444_736_000_000_000;
    let ticks = UNIX_AS_FILETIME + (time.duration_since(UNIX_EPOCH).ok()?.as_nanos() / 100) as u64;
    let file_time = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
    let (mut utc, mut local) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    // SAFETY: Tüm işaretçiler yerel değişkenleri gösteriyor.
    unsafe {
        FileTimeToSystemTime(&file_time, &mut utc).ok()?;
        SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).ok()?;
    }
    Some(format_parts(local.wYear, local.wMonth, local.wDay, local.wHour, local.wMinute))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::Path;
    use std::time::SystemTime;

    #[test]
    fn date_uses_turkish_order() {
        assert_eq!(format_parts(2026, 11, 28, 7, 5), "28.11.2026 07:05");
    }

    #[test]
    fn local_date_is_converted() {
        let text = format_date(SystemTime::now()).unwrap();
        assert_eq!(text.len(), 16, "{text}");
        assert_eq!(&text[2..3], ".");
    }

    #[test]
    fn reads_files_folders_and_missing_paths() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.txt");
        fs::write(&file, "abc").unwrap();

        let details = read(&file);
        assert!(details.exists && details.modified.is_some());
        let details = read(dir.path());
        assert!(details.exists && details.modified.is_some());
        assert!(!read(&dir.path().join("yok")).exists);
    }

    #[test]
    fn mapped_drives_count_as_network() {
        let kind = |root: &str| if root == r"Z:\" { DRIVE_REMOTE } else { 3 };
        assert!(is_network_with(Path::new(r"Z:\Proje"), kind));
        assert!(is_network_with(Path::new(r"\\sunucu\paylasim"), kind));
        assert!(!is_network_with(Path::new(r"C:\Proje"), kind));
        assert!(!is_network_with(Path::new("Masaüstü"), kind));
    }

    #[test]
    fn network_paths_are_not_touched() {
        let details = read(Path::new(r"\\yok-sunucu\paylasim"));
        assert_eq!(details, Details { exists: true, modified: None });
    }
}
