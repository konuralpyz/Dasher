//! Görev çubuğu görseli ve görünüm ayarları.

use crate::crop::Crop;
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

pub const DEFAULT_HEIGHT: i32 = 40;
pub const MIN_HEIGHT: i32 = 16;
pub const MAX_HEIGHT: i32 = 96;
pub const DEFAULT_WIDTH: i32 = 94;
pub const MIN_WIDTH: i32 = 40;
pub const MAX_WIDTH: i32 = 320;
pub const MIN_VISIBILITY: i32 = 10;
pub const MAX_FILE_SIZE: u64 = 200_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Appearance {
    pub width: i32,
    pub height: i32,
    pub visibility: i32,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            width: DEFAULT_WIDTH,
            height: DEFAULT_HEIGHT,
            visibility: 100,
        }
    }
}

impl Appearance {
    pub fn ratio(self) -> f64 {
        self.width as f64 / self.height as f64
    }
}

#[derive(Debug, PartialEq)]
pub struct Banner {
    pub image: PathBuf,
    pub crop: Crop,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Stored {
    image: Option<String>,
    crop: Option<Crop>,
    #[serde(flatten)]
    appearance: Appearance,
}

fn settings(dir: &Path) -> PathBuf {
    dir.join("banner.json")
}

fn stored(dir: &Path) -> Stored {
    fs::read_to_string(settings(dir))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn copy_path(dir: &Path, image: Option<&str>) -> Option<PathBuf> {
    Path::new(image?).file_name().map(|name| dir.join(name))
}

pub fn load(dir: &Path) -> (Appearance, Option<Banner>) {
    let stored = stored(dir);
    let appearance = Appearance {
        width: stored.appearance.width.clamp(MIN_WIDTH, MAX_WIDTH),
        height: stored.appearance.height.clamp(MIN_HEIGHT, MAX_HEIGHT),
        visibility: stored.appearance.visibility.clamp(MIN_VISIBILITY, 100),
    };
    let selection = stored
        .crop
        .zip(copy_path(dir, stored.image.as_deref()))
        .filter(|(_, image)| image.is_file())
        .map(|(crop, image)| Banner { image, crop });
    (appearance, selection)
}

/// Ayar kaydı tamamlanana kadar önceki kopya kullanılabilir kalır.
pub fn save(dir: &Path, appearance: Appearance, image: Option<(&Path, Crop)>) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let previous = copy_path(dir, stored(dir).image.as_deref());
    let mut copied = None;
    let mut next = Stored {
        appearance,
        ..Stored::default()
    };
    if let Some((path, crop)) = image {
        let destination = if previous.as_deref() == Some(path) {
            path
        } else {
            let suffix = path
                .extension()
                .and_then(|s| s.to_str())
                .filter(|e| e.len() <= 5 && e.bytes().all(|c| c.is_ascii_alphanumeric()))
                .map_or_else(|| ".img".into(), |e| format!(".{}", e.to_ascii_lowercase()));
            let mut temp = tempfile::Builder::new()
                .prefix("banner-image-")
                .suffix(&suffix)
                .tempfile_in(dir)?;
            let file = File::open(path)?;
            if file.metadata()?.len() > MAX_FILE_SIZE {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Dosya 200 MB sınırını aşıyor",
                ));
            }
            if io::copy(&mut io::Read::take(file, MAX_FILE_SIZE + 1), temp.as_file_mut())? > MAX_FILE_SIZE {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Dosya 200 MB sınırını aşıyor",
                ));
            }
            temp.as_file().sync_all()?;
            copied = Some(temp.into_temp_path());
            let destination: &Path = copied.as_ref().unwrap().as_ref();
            destination
        };
        next.image = destination.file_name().map(|name| name.to_string_lossy().into_owned());
        next.crop = Some(crop);
    }

    let mut pending = tempfile::NamedTempFile::new_in(dir)?;
    serde_json::to_writer_pretty(pending.as_file_mut(), &next)?;
    pending.as_file().sync_all()?;
    // Kopya artık ayar tarafından kullanılabilir. Ayar değişimi başarısızsa temizlenir.
    let new_copy = copied.map(|path| path.keep()).transpose().map_err(|e| e.error)?;
    if let Err(error) = pending.persist(settings(dir)) {
        if let Some(path) = new_copy {
            let _ = fs::remove_file(path);
        }
        return Err(error.error);
    }
    if let Some(old) = previous.filter(|old| Some(old.as_path()) != image.map(|(path, _)| path)) {
        let _ = fs::remove_file(old);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn crop() -> Crop {
        Crop {
            x: 1.0,
            y: 2.0,
            w: 734.0,
            h: 314.0,
        }
    }

    fn source(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
        let path = dir.join(name);
        fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn no_choice_means_default() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(load(dir.path()), (Appearance::default(), None));
    }

    #[test]
    fn saved_choice_is_a_copy_that_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("Dasher");
        let original = source(dir.path(), "original.PNG", b"resim");
        let appearance = Appearance {
            width: 180,
            height: 30,
            visibility: 35,
        };
        save(&home, appearance, Some((&original, crop()))).unwrap();
        fs::remove_file(original).unwrap();
        let (loaded, banner) = load(&home);
        let banner = banner.unwrap();
        assert_eq!(loaded, appearance);
        assert_eq!(banner.crop, crop());
        assert_eq!(fs::read(banner.image).unwrap(), b"resim");
    }

    #[test]
    fn a_new_image_replaces_the_old_copy() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("Dasher");
        let original = source(dir.path(), "original.gif", b"bir");
        let appearance = Appearance::default();
        save(&home, appearance, Some((&original, crop()))).unwrap();
        let first = load(&home).1.unwrap().image;
        fs::write(&original, b"iki").unwrap();
        save(&home, appearance, Some((&original, crop()))).unwrap();
        let second = load(&home).1.unwrap().image;
        assert_eq!(fs::read(second).unwrap(), b"iki");
        assert!(!first.exists());
    }

    #[test]
    fn recropping_the_stored_copy_keeps_it() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("Dasher");
        let original = source(dir.path(), "original.png", b"bir");
        let appearance = Appearance::default();
        save(&home, appearance, Some((&original, crop()))).unwrap();
        let first = load(&home).1.unwrap().image;
        save(&home, appearance, Some((&first, Crop { x: 9.0, ..crop() }))).unwrap();
        let banner = load(&home).1.unwrap();
        assert_eq!(banner.image, first);
        assert_eq!((banner.crop.x, fs::read(banner.image).unwrap()), (9.0, b"bir".to_vec()));
    }

    #[test]
    fn odd_extensions_cannot_escape_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("Dasher");
        let original = source(dir.path(), "original.long-extension", b"x");
        save(&home, Appearance::default(), Some((&original, crop()))).unwrap();
        let image = load(&home).1.unwrap().image;
        assert_eq!(image.parent(), Some(home.as_path()));
        assert_eq!(image.extension().unwrap(), "img");
    }

    #[test]
    fn broken_or_incomplete_choice_falls_back_to_default() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("banner.json"), "{bozuk").unwrap();
        assert_eq!(load(dir.path()).1, None);
        let original = source(dir.path(), "original.png", b"x");
        save(dir.path(), Appearance::default(), Some((&original, crop()))).unwrap();
        fs::remove_file(load(dir.path()).1.unwrap().image).unwrap();
        assert_eq!(load(dir.path()).1, None);
    }

    #[test]
    fn reset_removes_the_choice_and_the_copy() {
        let dir = tempfile::tempdir().unwrap();
        let original = source(dir.path(), "original.png", b"x");
        let appearance = Appearance {
            width: 40,
            height: 24,
            visibility: 10,
        };
        save(dir.path(), appearance, Some((&original, crop()))).unwrap();
        let image = load(dir.path()).1.unwrap().image;
        save(dir.path(), appearance, None).unwrap();
        assert_eq!(load(dir.path()), (appearance, None));
        assert!(!image.exists());
    }

    #[test]
    fn old_settings_keep_the_saved_choice_and_use_default_height() {
        let dir = tempfile::tempdir().unwrap();
        let image = source(dir.path(), "banner-image.png", b"x");
        let stored = serde_json::json!({ "image": "banner-image.png", "crop": crop(), "width": 200, "visibility": 60 });
        fs::write(settings(dir.path()), stored.to_string()).unwrap();
        assert_eq!(
            load(dir.path()),
            (
                Appearance {
                    width: 200,
                    height: DEFAULT_HEIGHT,
                    visibility: 60
                },
                Some(Banner { image, crop: crop() })
            )
        );
    }

    #[test]
    fn oversized_replacement_keeps_the_previous_selection() {
        let dir = tempfile::tempdir().unwrap();
        let original = source(dir.path(), "original.png", b"x");
        let appearance = Appearance::default();
        save(dir.path(), appearance, Some((&original, crop()))).unwrap();
        let before = load(dir.path());
        let large = dir.path().join("large.mp4");
        File::create(&large).unwrap().set_len(MAX_FILE_SIZE + 1).unwrap();
        assert!(save(dir.path(), appearance, Some((&large, crop()))).is_err());
        assert_eq!(load(dir.path()), before);
    }
}
