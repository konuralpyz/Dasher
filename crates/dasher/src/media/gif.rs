use super::{bitmap_len, Frame, LIMIT_MS};
use crate::picture::Picture;
use windows::core::{w, Result, PCWSTR};
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PropVariantToUInt32WithDefault, PROPVARIANT};

pub struct Gif {
    factory: IWICImagingFactory,
    decoder: IWICBitmapDecoder,
    width: u32,
    height: u32,
    count: u32,
    index: u32,
    elapsed: u64,
    canvas: Vec<u8>,
    background: [u8; 4],
}

fn metadata(reader: &IWICMetadataQueryReader, name: PCWSTR, default: u32) -> u32 {
    unsafe {
        let mut value = PROPVARIANT::default();
        let result = reader
            .GetMetadataByName(name, &mut value)
            .map(|()| PropVariantToUInt32WithDefault(&value, default))
            .unwrap_or(default);
        let _ = PropVariantClear(&mut value);
        result
    }
}

impl Gif {
    pub fn new(factory: IWICImagingFactory, decoder: IWICBitmapDecoder) -> Result<Self> {
        unsafe {
            let reader = decoder.GetMetadataQueryReader()?;
            let width = metadata(&reader, w!("/logscrdesc/Width"), 0);
            let height = metadata(&reader, w!("/logscrdesc/Height"), 0);
            let background_index = metadata(&reader, w!("/logscrdesc/BackgroundColorIndex"), 256);
            let mut background = [0; 4];
            let palette = factory.CreatePalette()?;
            if decoder.CopyPalette(&palette).is_ok() {
                let mut colors = [0; 256];
                let mut count = 0;
                palette.GetColors(&mut colors, &mut count)?;
                if background_index < count {
                    background = colors[background_index as usize].to_le_bytes();
                }
            }
            let canvas = vec![0; bitmap_len(width, height)?];
            let count = decoder.GetFrameCount()?;
            Ok(Self {
                factory,
                decoder,
                width,
                height,
                count,
                index: 0,
                elapsed: 0,
                canvas,
                background,
            })
        }
    }

    pub fn end(&self) -> u64 {
        self.elapsed
    }

    pub fn next(&mut self, earliest: u64) -> Result<Option<Frame>> {
        unsafe {
            while self.index < self.count && self.elapsed < LIMIT_MS {
                let frame = self.decoder.GetFrame(self.index)?;
                let reader = frame.GetMetadataQueryReader()?;
                let left = metadata(&reader, w!("/imgdesc/Left"), 0);
                let top = metadata(&reader, w!("/imgdesc/Top"), 0);
                let delay = metadata(&reader, w!("/grctlext/Delay"), 0);
                let disposal = metadata(&reader, w!("/grctlext/Disposal"), 0);
                let transparent = metadata(&reader, w!("/grctlext/TransparencyFlag"), 0) != 0;
                let background = if transparent { [0; 4] } else { self.background };
                if self.index == 0 && !transparent {
                    for pixel in self.canvas.chunks_exact_mut(4) {
                        pixel.copy_from_slice(&background);
                    }
                }

                let (mut width, mut height) = (0, 0);
                frame.GetSize(&mut width, &mut height)?;
                let mut pixels = vec![0; bitmap_len(width, height)?];
                let converter = Picture::converter(&self.factory, &frame)?;
                converter.CopyPixels(std::ptr::null(), width * 4, &mut pixels)?;

                let previous = (disposal == 3).then(|| self.canvas.clone());
                let stride = self.width as usize * 4;
                let columns = width.min(self.width.saturating_sub(left)) as usize;
                let rows = height.min(self.height.saturating_sub(top)) as usize;
                for y in 0..rows {
                    let offset = (top as usize + y) * stride + left as usize * 4;
                    let source = y * width as usize * 4;
                    for x in 0..columns {
                        let pixel = &pixels[source + x * 4..source + x * 4 + 4];
                        if pixel[3] != 0 {
                            self.canvas[offset + x * 4..offset + x * 4 + 4].copy_from_slice(pixel);
                        }
                    }
                }

                let time = self.elapsed;
                // GIF'te sıfır gecikme belirtilmemiş süreyi temsil eder.
                let duration = if delay == 0 { 100 } else { u64::from(delay) * 10 };
                let picture = if time >= earliest {
                    Some(Picture::from_pixels(
                        &self.factory,
                        self.width,
                        self.height,
                        &self.canvas,
                    )?)
                } else {
                    None
                };

                if let Some(previous) = previous {
                    self.canvas = previous;
                } else if disposal == 2 && columns != 0 {
                    for y in 0..rows {
                        let offset = (top as usize + y) * stride + left as usize * 4;
                        for pixel in self.canvas[offset..offset + columns * 4].chunks_exact_mut(4) {
                            pixel.copy_from_slice(&background);
                        }
                    }
                }
                self.index += 1;
                self.elapsed += duration;
                if let Some(picture) = picture {
                    return Ok(Some(Frame {
                        picture,
                        time,
                        duration,
                    }));
                }
            }
            Ok(None)
        }
    }
}
