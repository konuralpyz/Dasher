//! `items.json` okuma ve yazma. Aynı anda birden çok Dasher süreci yazabilir.

use serde::{Deserialize, Serialize};
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Action {
    File,
    Folder,
    Command { command: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    pub name: String,
    pub path: PathBuf,
    #[serde(flatten)]
    pub action: Action,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Config {
    pub items: Vec<Item>,
}

impl Config {
    /// Aynı yol ve eylem zaten varsa eklemez ve `false` döner.
    pub fn add(&mut self, item: Item) -> bool {
        let key = |item: &Item| item.path.to_string_lossy().to_lowercase();
        let exists = self.items.iter().any(|other| other.action == item.action && key(other) == key(&item));
        if !exists {
            self.items.push(item);
        }
        !exists
    }

    pub fn remove(&mut self, index: usize) {
        if index < self.items.len() {
            self.items.remove(index);
        }
    }

    pub fn replace(&mut self, index: usize, item: Item) {
        if let Some(slot) = self.items.get_mut(index) {
            *slot = item;
        }
    }
}

#[derive(Debug)]
pub enum StoreError {
    /// Dosya okunamayacak kadar bozuk; üzerine yazılmaz.
    Corrupt(PathBuf),
    Io(io::Error),
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StoreError::Corrupt(path) => write!(
                f,
                "Ayar dosyası bozuk, değiştirilmedi:\n{}\n\nDosyayı düzeltin veya silin.",
                path.display()
            ),
            StoreError::Io(error) => write!(f, "Ayar dosyasına erişilemedi: {error}"),
        }
    }
}

impl From<io::Error> for StoreError {
    fn from(error: io::Error) -> Self {
        StoreError::Io(error)
    }
}

/// `%LOCALAPPDATA%\Dasher\items.json`
pub fn default_path() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_default();
    base.join("Dasher").join("items.json")
}

pub fn load(file: &Path) -> Result<Config, StoreError> {
    let text = match fs::read_to_string(file) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Config::default()),
        Err(error) if error.kind() == io::ErrorKind::InvalidData => {
            return Err(StoreError::Corrupt(file.to_path_buf()))
        }
        Err(error) => return Err(error.into()),
    };
    serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|_| StoreError::Corrupt(file.to_path_buf()))
}

/// Kilit altında okur, değiştirir ve tek adımda yerine koyar.
pub fn update(file: &Path, change: impl FnOnce(&mut Config)) -> Result<Config, StoreError> {
    if let Some(parent) = file.parent() {
        fs::create_dir_all(parent)?;
    }
    let lock = fs::File::options().create(true).truncate(false).write(true).open(file.with_extension("lock"))?;
    lock.lock()?;
    let mut config = load(file)?;
    change(&mut config);
    let text = serde_json::to_string_pretty(&config).map_err(io::Error::from)?;
    let temporary = file.with_extension("tmp");
    fs::write(&temporary, text)?;
    fs::rename(&temporary, file)?;
    Ok(config)
}

/// Var olan bir dosya veya klasörden, son yol parçasını ad olarak kullanan öğe üretir.
pub fn item_from_path(path: &Path) -> Result<Item, StoreError> {
    let metadata = fs::metadata(path)?;
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    let action = if metadata.is_dir() { Action::Folder } else { Action::File };
    Ok(Item { name, path: path.to_path_buf(), action })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    fn folder(path: &str) -> Item {
        Item { name: "x".into(), path: PathBuf::from(path), action: Action::Folder }
    }

    fn command(path: &str, command: &str) -> Item {
        Item { name: "x".into(), path: PathBuf::from(path), action: Action::Command { command: command.into() } }
    }

    #[test]
    fn missing_file_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        assert!(load(&dir.path().join("items.json")).unwrap().items.is_empty());
    }

    #[test]
    fn update_round_trips_turkish_paths() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("alt").join("items.json");
        let item = command(r"C:\Users\k\Masaüstü\MyFantasticBrush AI\MyFantasticBrush", "npx expo start --go --port 8083");
        update(&file, |c| {
            c.add(item.clone());
        })
        .unwrap();
        assert_eq!(load(&file).unwrap().items, vec![item]);
    }

    #[test]
    fn add_ignores_same_path_and_action_case_insensitively() {
        let mut c = Config::default();
        assert!(c.add(folder(r"C:\Ağ")));
        assert!(!c.add(folder(r"c:\AĞ")));
        assert!(c.add(command(r"C:\Ağ", "npx expo start")));
        assert_eq!(c.items.len(), 2);
    }

    #[test]
    fn remove_and_replace_ignore_out_of_range() {
        let mut c = Config::default();
        c.add(folder(r"C:\A"));
        c.remove(5);
        c.replace(5, folder(r"C:\B"));
        assert_eq!(c.items.len(), 1);
        c.replace(0, folder(r"C:\B"));
        assert_eq!(c.items[0].path, PathBuf::from(r"C:\B"));
        c.remove(0);
        assert!(c.items.is_empty());
    }

    #[test]
    fn corrupt_file_is_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("items.json");
        fs::write(&file, "{bozuk").unwrap();
        let result = update(&file, |c| {
            c.add(folder(r"C:\A"));
        });
        assert!(matches!(result, Err(StoreError::Corrupt(_))));
        assert_eq!(fs::read_to_string(&file).unwrap(), "{bozuk");
    }

    #[test]
    fn hand_edited_file_with_bom_is_read() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("items.json");
        fs::write(&file, "\u{feff}{\"items\":[{\"name\":\"a\",\"path\":\"C:\\\\a\",\"kind\":\"file\"}]}").unwrap();
        assert_eq!(load(&file).unwrap().items[0].action, Action::File);
    }

    #[test]
    fn item_from_path_detects_kind_and_names_it() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("Proje & Dosya");
        fs::create_dir(&sub).unwrap();
        let note = sub.join("plan.md");
        fs::write(&note, "x").unwrap();

        let item = item_from_path(&sub).unwrap();
        assert_eq!((item.name.as_str(), item.action), ("Proje & Dosya", Action::Folder));
        let item = item_from_path(&note).unwrap();
        assert_eq!((item.name.as_str(), item.action), ("plan.md", Action::File));
        assert_eq!(item_from_path(Path::new(r"C:\")).unwrap().name, r"C:\");
        assert!(item_from_path(&sub.join("yok")).is_err());
    }

    #[test]
    fn parallel_updates_keep_all_items() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("items.json");
        std::thread::scope(|scope| {
            for i in 0..8 {
                let file = &file;
                scope.spawn(move || {
                    update(file, |c| {
                        c.add(folder(&format!(r"C:\{i}")));
                    })
                    .unwrap();
                });
            }
        });
        assert_eq!(load(&file).unwrap().items.len(), 8);
    }
}
