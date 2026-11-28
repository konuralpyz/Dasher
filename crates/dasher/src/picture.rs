//! WIC ile görsel çözme, kırpma ve ölçekleme.

use dasher_core::crop::Crop;
use dasher_core::store;
use std::path::PathBuf;
use windows::core::Result;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};

pub const DEFAULT: &[u8] = include_bytes!("../assets/banner-source.png");

pub fn settings_dir() -> PathBuf {
    store::default_path().parent().map(PathBuf::from).unwrap_or_default()
}

pub fn factory() -> Result<IWICImagingFactory> {
    unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
}

pub struct Picture {
    pub width: u32,
    pub height: u32,
    bitmap: IWICBitmap,
}

impl Picture {
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        unsafe {
            let factory = factory()?;
            let stream = factory.CreateStream()?;
            stream.InitializeFromMemory(bytes)?;
            let decoder = factory.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?;
            Self::from_source(&factory, &decoder.GetFrame(0)?.into())
        }
    }

    pub fn converter(factory: &IWICImagingFactory, source: &IWICBitmapSource) -> Result<IWICFormatConverter> {
        unsafe {
            let converter = factory.CreateFormatConverter()?;
            converter.Initialize(
                source,
                &GUID_WICPixelFormat32bppPBGRA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeCustom,
            )?;
            Ok(converter)
        }
    }

    pub fn from_source(factory: &IWICImagingFactory, source: &IWICBitmapSource) -> Result<Self> {
        unsafe {
            let converter = Self::converter(factory, source)?;
            let bitmap = factory.CreateBitmapFromSource(&converter, WICBitmapCacheOnLoad)?;
            let (mut width, mut height) = (0, 0);
            bitmap.GetSize(&mut width, &mut height)?;
            Ok(Self { width, height, bitmap })
        }
    }

    pub fn from_pixels(factory: &IWICImagingFactory, width: u32, height: u32, pixels: &[u8]) -> Result<Self> {
        let bitmap = unsafe {
            factory.CreateBitmapFromMemory(width, height, &GUID_WICPixelFormat32bppPBGRA, width * 4, pixels)?
        };
        Ok(Self { width, height, bitmap })
    }

    pub fn size(&self) -> (f64, f64) {
        (self.width as f64, self.height as f64)
    }

    pub fn render(&self, crop: Crop, width: u32, height: u32) -> Result<Vec<u8>> {
        let (x, y, w, h) = crop.pixels(self.width, self.height);
        unsafe {
            let factory = factory()?;
            let clipper = factory.CreateBitmapClipper()?;
            clipper.Initialize(
                &self.bitmap,
                &WICRect {
                    X: x as i32,
                    Y: y as i32,
                    Width: w as i32,
                    Height: h as i32,
                },
            )?;
            let scaler = factory.CreateBitmapScaler()?;
            scaler.Initialize(&clipper, width, height, WICBitmapInterpolationModeFant)?;
            let mut pixels = vec![0u8; width as usize * height as usize * 4];
            scaler.CopyPixels(std::ptr::null(), width * 4, &mut pixels)?;
            Ok(pixels)
        }
    }
}
