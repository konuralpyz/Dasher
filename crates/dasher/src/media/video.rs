use super::{bitmap_len, Frame, LIMIT_MS};
use crate::picture::{self, Picture};
use std::path::Path;
use windows::core::{Error, Interface, Result, HSTRING};
use windows::Win32::Foundation::E_FAIL;
use windows::Win32::Graphics::Imaging::IWICImagingFactory;
use windows::Win32::Media::MediaFoundation::*;

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;

struct MediaFoundation;

impl Drop for MediaFoundation {
    fn drop(&mut self) {
        unsafe {
            let _ = MFShutdown();
        }
    }
}

pub struct Video {
    reader: IMFSourceReader,
    factory: IWICImagingFactory,
    origin: Option<i64>,
    end: u64,
    _foundation: MediaFoundation,
}

impl Video {
    pub fn open(path: &Path) -> Result<Self> {
        unsafe {
            MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
            let foundation = MediaFoundation;
            let mut attributes = None;
            MFCreateAttributes(&mut attributes, 1)?;
            let attributes = attributes.unwrap();
            attributes.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)?;
            let reader = MFCreateSourceReaderFromURL(&HSTRING::from(path.as_os_str()), &attributes)?;
            reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
            reader.SetStreamSelection(VIDEO, true)?;
            let output = MFCreateMediaType()?;
            output.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            output.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
            reader.SetCurrentMediaType(VIDEO, None, &output)?;
            Ok(Self {
                reader,
                factory: picture::factory()?,
                origin: None,
                end: 0,
                _foundation: foundation,
            })
        }
    }

    pub fn end(&self) -> u64 {
        self.end
    }

    pub fn next(&mut self, earliest: u64) -> Result<Option<Frame>> {
        unsafe {
            loop {
                let (mut flags, mut timestamp, mut sample) = (0, 0, None);
                self.reader.ReadSample(
                    VIDEO,
                    0,
                    None,
                    Some(&mut flags),
                    Some(&mut timestamp),
                    Some(&mut sample),
                )?;
                if flags & MF_SOURCE_READERF_ERROR.0 as u32 != 0 {
                    return Err(Error::new(E_FAIL, "Video karesi okunamadı"));
                }
                if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                    return Ok(None);
                }
                if let Some(origin) = self.origin {
                    if milliseconds(timestamp.saturating_sub(origin)) >= LIMIT_MS {
                        self.end = LIMIT_MS;
                        return Ok(None);
                    }
                }
                let Some(sample) = sample else { continue };
                let origin = *self.origin.get_or_insert(timestamp);
                let time = milliseconds(timestamp.saturating_sub(origin));
                let duration = sample.GetSampleDuration().map(milliseconds).unwrap_or(0);
                self.end = self.end.max(time + duration);
                if time < earliest {
                    continue;
                }
                let format = self.reader.GetCurrentMediaType(VIDEO)?;
                let size = format.GetUINT64(&MF_MT_FRAME_SIZE)?;
                let (width, height) = ((size >> 32) as u32, size as u32);
                let buffer = sample.ConvertToContiguousBuffer()?;
                let mut pixels = vec![0; bitmap_len(width, height)?];
                let row_bytes = width as usize * 4;
                if let Ok(buffer) = buffer.cast::<IMF2DBuffer>() {
                    let (mut start, mut stride) = (std::ptr::null_mut(), 0);
                    buffer.Lock2D(&mut start, &mut stride)?;
                    if start.is_null() || (stride.unsigned_abs() as usize) < row_bytes {
                        let _ = buffer.Unlock2D();
                        return Err(Error::new(E_FAIL, "Video karesi eksik"));
                    }
                    for (y, row) in pixels.chunks_exact_mut(row_bytes).enumerate() {
                        row.copy_from_slice(std::slice::from_raw_parts(
                            start.offset(y as isize * stride as isize),
                            row_bytes,
                        ));
                    }
                    buffer.Unlock2D()?;
                } else {
                    let stride = format
                        .GetUINT32(&MF_MT_DEFAULT_STRIDE)
                        .map(|value| value as i32)
                        .or_else(|_| MFGetStrideForBitmapInfoHeader(MFVideoFormat_RGB32.data1, width))?;
                    let (mut start, mut length) = (std::ptr::null_mut(), 0);
                    buffer.Lock(&mut start, None, Some(&mut length))?;
                    let pitch = stride.unsigned_abs() as usize;
                    if start.is_null()
                        || pitch < row_bytes
                        || (height as usize - 1) * pitch + row_bytes > length as usize
                    {
                        let _ = buffer.Unlock();
                        return Err(Error::new(E_FAIL, "Video karesi eksik"));
                    }
                    let bytes = std::slice::from_raw_parts(start, length as usize);
                    for (y, row) in pixels.chunks_exact_mut(row_bytes).enumerate() {
                        let input = if stride < 0 { height as usize - 1 - y } else { y } * pitch;
                        row.copy_from_slice(&bytes[input..input + row_bytes]);
                    }
                    buffer.Unlock()?;
                }
                for pixel in pixels.chunks_exact_mut(4) {
                    pixel[3] = 255;
                }
                let picture = Picture::from_pixels(&self.factory, width, height, &pixels)?;
                return Ok(Some(Frame {
                    picture,
                    time,
                    duration,
                }));
            }
        }
    }
}

fn milliseconds(ticks: i64) -> u64 {
    (ticks.max(0) / 10_000) as u64
}
