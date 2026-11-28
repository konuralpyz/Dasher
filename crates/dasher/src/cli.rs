//! Komut satırı: sağ tık menüsü `--add`, kurulum betiği `--add-command` kullanır.

use dasher_core::store::{self, Action, Item, StoreError};
use std::ffi::OsString;
use std::path::PathBuf;

#[derive(Debug, PartialEq, Eq)]
pub enum Cli {
    Run,
    Add(Vec<PathBuf>),
    AddCommand { name: String, dir: PathBuf, command: String },
}

pub fn parse(args: &[OsString]) -> Cli {
    match args {
        [flag, paths @ ..] if flag == "--add" && !paths.is_empty() => {
            Cli::Add(paths.iter().map(PathBuf::from).collect())
        }
        [flag, name, dir, command] if flag == "--add-command" => Cli::AddCommand {
            name: name.to_string_lossy().into_owned(),
            dir: PathBuf::from(dir),
            command: command.to_string_lossy().into_owned(),
        },
        _ => Cli::Run,
    }
}

/// Sağ tık menüsünden başlayan süreç paket kimliği taşır; öyle kalırsa açtığı terminaller
/// de pakete ait olur ve yeniden kurulumda kapatılır. Arayüz kimliksiz yeniden başlatılır.
pub fn should_hand_off(cli: &Cli, packaged: bool) -> bool {
    packaged && matches!(cli, Cli::Add(_))
}

/// Var olan yolları ekler. Okunamayanlar hata olarak döner, kalanlar yine eklenir.
pub fn add_paths(paths: &[PathBuf]) -> Result<(), String> {
    let mut items = Vec::new();
    let mut failed = Vec::new();
    for path in paths {
        match store::item_from_path(path) {
            Ok(item) => items.push(item),
            Err(_) => failed.push(format!("Eklenemedi: {}", path.display())),
        }
    }
    save(items).map_err(|error| error.to_string())?;
    if failed.is_empty() {
        Ok(())
    } else {
        Err(failed.join("\n"))
    }
}

pub fn add_command(name: String, dir: PathBuf, command: String) -> Result<(), String> {
    save(vec![Item { name, path: dir, action: Action::Command { command } }]).map_err(|error| error.to_string())
}

fn save(items: Vec<Item>) -> Result<(), StoreError> {
    store::update(&store::default_path(), |config| {
        for item in items {
            config.add(item);
        }
    })
    .map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;
    use std::path::PathBuf;

    fn os(args: &[&str]) -> Vec<OsString> {
        args.iter().map(OsString::from).collect()
    }

    #[test]
    fn parses_multiple_paths_with_spaces() {
        assert_eq!(
            parse(&os(&["--add", r"C:\Masaüstü & AI", r"C:\B C"])),
            Cli::Add(vec![PathBuf::from(r"C:\Masaüstü & AI"), PathBuf::from(r"C:\B C")])
        );
    }

    #[test]
    fn parses_command() {
        assert_eq!(
            parse(&os(&["--add-command", "notz", r"C:\Masaüstü\notez", "npx expo start"])),
            Cli::AddCommand {
                name: "notz".into(),
                dir: PathBuf::from(r"C:\Masaüstü\notez"),
                command: "npx expo start".into(),
            }
        );
    }

    #[test]
    fn only_a_packaged_menu_launch_is_handed_off() {
        let add = Cli::Add(vec![PathBuf::from(r"C:\a")]);
        assert!(should_hand_off(&add, true));
        assert!(!should_hand_off(&add, false));
        // Yeniden başlatılan kopya argümansızdır; döngü oluşamaz.
        assert!(!should_hand_off(&Cli::Run, true));
    }

    #[test]
    fn no_or_incomplete_args_just_run() {
        assert_eq!(parse(&[]), Cli::Run);
        assert_eq!(parse(&os(&["--add"])), Cli::Run);
        assert_eq!(parse(&os(&["--add-command", "notz", r"C:\a"])), Cli::Run);
        assert_eq!(parse(&os(&["--bilinmeyen", "x"])), Cli::Run);
    }
}
