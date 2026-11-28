//! Windows çözücüleri ve görev çubuğuna uygun, bellekteki küçük kareler.

mod gif;
mod video;

use crate::picture::{self, Picture};
use dasher_core::banner::{Appearance, MAX_FILE_SIZE};
use dasher_core::crop::Crop;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc};
use std::time::Duration;
use tempfile::TempPath;
use windows::core::{Error, Result, HSTRING};
use windows::Win32::Foundation::{E_FAIL, GENERIC_READ};
use windows::Win32::Graphics::Imaging::{GUID_ContainerFormatGif, WICDecodeMetadataCacheOnDemand};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

const LIMIT_MS: u64 = 30_000;
const FRAME_MS: u64 = 50;
pub const MIN_FRAME_INTERVAL: Duration = Duration::from_millis(FRAME_MS);

#[derive(Clone, Default)]
pub enum Source {
    #[default]
    Original,
    Stored(PathBuf),
    Picked(Arc<TempPath>),
}

impl Source {
    pub fn path(&self) -> Option<&Path> {
        match self {
            Self::Original => None,
            Self::Stored(path) => Some(path),
            Self::Picked(path) => Some(path.as_ref().as_ref()),
        }
    }

    pub fn stage_default() -> Result<Self> {
        use std::io::Write;
        let dir = picture::settings_dir();
        fs::create_dir_all(&dir)?;
        let mut snapshot = tempfile::Builder::new()
            .prefix("banner-pick-")
            .suffix(".png")
            .tempfile_in(dir)?;
        snapshot.write_all(picture::DEFAULT)?;
        Ok(Self::Picked(Arc::new(snapshot.into_temp_path())))
    }

    pub fn stage(path: &Path) -> Result<Self> {
        let file = File::open(path)?;
        check_size(file.metadata()?.len())?;
        let dir = picture::settings_dir();
        fs::create_dir_all(&dir)?;
        let extension = path
            .extension()
            .and_then(|ext| ext.to_str())
            .filter(|ext| ext.len() <= 5 && ext.bytes().all(|c| c.is_ascii_alphanumeric()))
            .unwrap_or("img")
            .to_ascii_lowercase();
        let mut snapshot = tempfile::Builder::new()
            .prefix("banner-pick-")
            .suffix(&format!(".{extension}"))
            .tempfile_in(dir)?;
        check_size(io::copy(&mut file.take(MAX_FILE_SIZE + 1), snapshot.as_file_mut())?)?;
        Ok(Self::Picked(Arc::new(snapshot.into_temp_path())))
    }
}

fn check_size(size: u64) -> Result<()> {
    if size > MAX_FILE_SIZE {
        return Err(Error::new(E_FAIL, "Dosya 200 MB sınırını aşıyor"));
    }
    Ok(())
}

pub fn worker<T: Send + 'static>(work: impl FnOnce() -> Result<T> + Send + 'static) -> mpsc::Receiver<Result<T>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let result = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok() };
        let result = result.and_then(|()| {
            let result = work();
            unsafe { CoUninitialize() };
            result
        });
        let _ = tx.send(result);
    });
    rx
}

struct Frame {
    picture: Picture,
    time: u64,
    duration: u64,
}

enum Decoder {
    Still(Option<Picture>),
    Gif(gif::Gif),
    Video(video::Video),
}

impl Decoder {
    fn open(source: &Source) -> Result<Self> {
        let Some(path) = source.path() else {
            return Ok(Self::Still(Some(Picture::decode(picture::DEFAULT)?)));
        };
        check_size(fs::metadata(path)?.len())?;
        let extension = path
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if matches!(extension.as_str(), "mp4" | "m4v" | "mov" | "wmv" | "avi") {
            return Ok(Self::Video(video::Video::open(path)?));
        }
        unsafe {
            let factory = picture::factory()?;
            let decoder = factory.CreateDecoderFromFilename(
                &HSTRING::from(path.as_os_str()),
                None,
                GENERIC_READ,
                WICDecodeMetadataCacheOnDemand,
            )?;
            if decoder.GetContainerFormat()? == GUID_ContainerFormatGif {
                return Ok(Self::Gif(gif::Gif::new(factory, decoder)?));
            }
            Ok(Self::Still(Some(Picture::from_source(
                &factory,
                &decoder.GetFrame(0)?.into(),
            )?)))
        }
    }

    fn next(&mut self, earliest: u64) -> Result<Option<Frame>> {
        match self {
            Self::Still(picture) => Ok(picture.take().map(|picture| Frame {
                picture,
                time: 0,
                duration: 0,
            })),
            Self::Gif(decoder) => decoder.next(earliest),
            Self::Video(decoder) => decoder.next(earliest),
        }
    }

    fn end(&self) -> u64 {
        match self {
            Self::Still(_) => 0,
            Self::Gif(gif) => gif.end(),
            Self::Video(video) => video.end(),
        }
    }
}

pub fn first_picture(source: &Source) -> Result<Picture> {
    Decoder::open(source)?
        .next(0)?
        .map(|frame| frame.picture)
        .ok_or_else(|| Error::new(E_FAIL, "Görselde kare bulunamadı"))
}

pub struct Animation {
    pub frames: Vec<(Arc<[u8]>, Duration)>,
}

pub fn prepare(
    source: &Source,
    appearance: Appearance,
    crop: Option<Crop>,
    first: impl FnOnce(Arc<[u8]>),
) -> Result<Animation> {
    let mut decoder = Decoder::open(source)?;
    let frame = decoder
        .next(0)?
        .ok_or_else(|| Error::new(E_FAIL, "Görselde kare bulunamadı"))?;
    let (width, height) = frame.picture.size();
    let crop = crop.map_or_else(
        || Crop::largest_at(width, height, appearance.ratio()),
        |crop| crop.clamped_at(width, height, appearance.ratio()),
    );
    let render = |picture: &Picture| {
        picture
            .render(crop, appearance.width as u32, appearance.height as u32)
            .map(Arc::<[u8]>::from)
    };
    let pixels = render(&frame.picture)?;
    first(pixels.clone());
    let mut frames = vec![(pixels, Duration::ZERO)];
    let mut start = 0;
    let mut end = frame.duration;
    while let Some(frame) = decoder.next(start + FRAME_MS)? {
        frames.last_mut().unwrap().1 = Duration::from_millis(frame.time - start);
        start = frame.time;
        end = start + frame.duration;
        frames.push((render(&frame.picture)?, Duration::ZERO));
    }
    let end = end.max(decoder.end()).min(LIMIT_MS);
    frames.last_mut().unwrap().1 = Duration::from_millis(end.saturating_sub(start));
    // Döngü sınırında da iki kare arasında en az 50 ms kalır.
    if frames.len() > 1 && end.saturating_sub(start) < FRAME_MS {
        if let Some((_, duration)) = frames.pop() {
            frames.last_mut().unwrap().1 += duration;
        }
    }
    Ok(Animation { frames })
}

fn bitmap_len(width: u32, height: u32) -> Result<usize> {
    let len = u64::from(width) * u64::from(height);
    if len == 0 || len > 4096 * 4096 {
        return Err(Error::new(E_FAIL, "Kare boyutu desteklenmiyor"));
    }
    Ok(len as usize * 4)
}
