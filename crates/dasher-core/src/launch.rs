//! Bir öğeye tıklanınca ne yapılacağı.

use crate::store::{Action, Item};
use std::fmt;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use windows::core::{w, PCWSTR};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchPlan {
    /// Dosyayı varsayılan programla, klasörü Gezgin'de açar.
    Open(PathBuf),
    /// Klasörde görünür bir `cmd.exe` penceresi açar.
    Terminal { dir: PathBuf, raw_args: String },
}

#[derive(Debug, PartialEq, Eq)]
pub struct Missing(pub PathBuf);

impl fmt::Display for Missing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Bulunamadı: {}", self.0.display())
    }
}

pub fn plan(item: &Item) -> Result<LaunchPlan, Missing> {
    let path = item.path.clone();
    match &item.action {
        Action::File | Action::Folder if path.exists() => Ok(LaunchPlan::Open(path)),
        // /s ile cmd yalnız en dıştaki tırnakları atar; komuttaki tırnaklar korunur.
        Action::Command { command } if path.is_dir() => {
            Ok(LaunchPlan::Terminal { dir: path, raw_args: format!("/d /s /k \"{command}\"") })
        }
        _ => Err(Missing(path)),
    }
}

pub fn execute(plan: &LaunchPlan) -> io::Result<()> {
    match plan {
        LaunchPlan::Open(path) => open(path),
        // Yeni konsol, Windows 11'de varsayılan terminalde açılır.
        LaunchPlan::Terminal { dir, raw_args } => Command::new("cmd.exe")
            .current_dir(dir)
            .raw_arg(raw_args)
            .creation_flags(CREATE_NEW_CONSOLE)
            .spawn()
            .map(drop),
    }
}

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain(Some(0)).collect()
}

fn open(path: &Path) -> io::Result<()> {
    let target = wide(path);
    let directory = path.parent().map(wide);
    let directory = directory.as_ref().map_or(PCWSTR::null(), |d| PCWSTR(d.as_ptr()));
    // SAFETY: Dizgiler sıfır sonlu ve çağrı boyunca canlı.
    let result = unsafe {
        ShellExecuteW(None, w!("open"), PCWSTR(target.as_ptr()), PCWSTR::null(), directory, SW_SHOWNORMAL)
    };
    // 32 ve altındaki değerler hata kodudur.
    if result.0 as usize > 32 {
        Ok(())
    } else {
        Err(io::Error::other(format!("Açılamadı (kod {}): {}", result.0 as usize, path.display())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{Action, Item};
    use std::fs;
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    fn item(path: PathBuf, action: Action) -> Item {
        Item { name: "x".into(), path, action }
    }

    fn special_dir() -> (tempfile::TempDir, PathBuf) {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("Masaüstü & Test AI");
        fs::create_dir(&dir).unwrap();
        (root, dir)
    }

    #[test]
    fn file_and_folder_open() {
        let (_root, dir) = special_dir();
        let file = dir.join("a.txt");
        fs::write(&file, "a").unwrap();
        assert_eq!(plan(&item(dir.clone(), Action::Folder)), Ok(LaunchPlan::Open(dir.clone())));
        assert_eq!(plan(&item(file.clone(), Action::File)), Ok(LaunchPlan::Open(file)));
    }

    #[test]
    fn command_keeps_terminal_open_in_dir() {
        let (_root, dir) = special_dir();
        let action = Action::Command { command: "npx expo start".into() };
        assert_eq!(
            plan(&item(dir.clone(), action)),
            Ok(LaunchPlan::Terminal { dir, raw_args: r#"/d /s /k "npx expo start""#.into() })
        );
    }

    #[test]
    fn missing_target_is_reported() {
        let (_root, dir) = special_dir();
        let gone = dir.join("silindi");
        for action in [Action::File, Action::Folder, Action::Command { command: "dir".into() }] {
            let error = plan(&item(gone.clone(), action)).unwrap_err();
            assert_eq!(error.to_string(), format!("Bulunamadı: {}", gone.display()));
        }
    }

    #[test]
    fn command_on_a_file_path_is_missing() {
        let (_root, dir) = special_dir();
        let file = dir.join("a.txt");
        fs::write(&file, "a").unwrap();
        assert!(plan(&item(file, Action::Command { command: "dir".into() })).is_err());
    }

    #[test]
    fn execute_runs_in_special_dir() {
        let (_root, dir) = special_dir();
        let plan = LaunchPlan::Terminal { dir: dir.clone(), raw_args: r#"/d /s /c "cd > out.txt""#.into() };
        execute(&plan).unwrap();
        let started = Instant::now();
        while !dir.join("out.txt").exists() {
            assert!(started.elapsed() < Duration::from_secs(10), "komut bu klasörde çalışmadı");
            std::thread::sleep(Duration::from_millis(50));
        }
        // cmd dosyayı kapatana kadar geçici klasör silinemez.
        std::thread::sleep(Duration::from_millis(500));
    }
}
