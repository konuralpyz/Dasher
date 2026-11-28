//! Katmanlı pencereler için Direct2D + DirectWrite ile piksel başına saydam çizim.

use dasher_core::placement::Rect;
use std::mem::ManuallyDrop;
use windows::core::{w, Result, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows::Win32::UI::WindowsAndMessaging::{DrawIconEx, UpdateLayeredWindow, DI_NORMAL, HICON, ULW_ALPHA};
use windows_numerics::Matrix3x2;

pub type Color = D2D1_COLOR_F;

const fn rgba(hex: u32, a: f32) -> Color {
    Color {
        r: ((hex >> 16) & 0xff) as f32 / 255.0,
        g: ((hex >> 8) & 0xff) as f32 / 255.0,
        b: (hex & 0xff) as f32 / 255.0,
        a,
    }
}

#[derive(Clone, Copy)]
pub struct Theme {
    pub light: bool,
    pub panel: Color,
    pub border: Color,
    pub text: Color,
    pub muted: Color,
    pub hover: Color,
    pub accent: Color,
    pub on_accent: Color,
}

impl Theme {
    pub fn current() -> Theme {
        if system_uses_light_theme() {
            Theme {
                light: true,
                panel: rgba(0xffffff, 1.0),
                border: rgba(0x000000, 0.14),
                text: rgba(0x1a1a1e, 1.0),
                muted: rgba(0x66666f, 1.0),
                hover: rgba(0x0078d4, 0.12),
                accent: rgba(0x4f6bed, 1.0),
                on_accent: rgba(0xffffff, 1.0),
            }
        } else {
            Theme {
                light: false,
                panel: rgba(0x191919, 1.0),
                border: rgba(0xffffff, 0.12),
                text: rgba(0xf4f4f6, 1.0),
                muted: rgba(0x9d9da8, 1.0),
                hover: rgba(0xffffff, 0.12),
                accent: rgba(0x6c86ff, 1.0),
                on_accent: rgba(0xffffff, 1.0),
            }
        }
    }
}

fn system_uses_light_theme() -> bool {
    let mut value = 0u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("SystemUsesLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut value as *mut u32 as *mut _),
            Some(&mut size),
        )
    };
    status.is_ok() && value != 0
}

#[derive(Clone, Copy, PartialEq)]
pub enum Font {
    Text,
    Bold,
    Icon,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Align {
    Left,
    Center,
}

// Fabrikalar bilerek hiç bırakılmaz: süreç kapanırken iş parçacığı yıkıcısında
// `Release` çağırmak d2d1.dll içinde erişim ihlaline yol açıyor.
thread_local! {
    static D2D: ManuallyDrop<Result<ID2D1Factory>> =
        ManuallyDrop::new(unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None) });
    static DWRITE: ManuallyDrop<Result<IDWriteFactory>> =
        ManuallyDrop::new(unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) });
}

fn rect_f(r: Rect) -> D2D_RECT_F {
    D2D_RECT_F {
        left: r.left as f32,
        top: r.top as f32,
        right: r.right as f32,
        bottom: r.bottom as f32,
    }
}

pub struct Painter<'a> {
    target: &'a ID2D1DCRenderTarget,
}

impl Painter<'_> {
    pub fn fill(&self, r: Rect, radius: f32, color: Color) {
        unsafe {
            if let Ok(brush) = self.target.CreateSolidColorBrush(&color, None) {
                let rounded = D2D1_ROUNDED_RECT {
                    rect: rect_f(r),
                    radiusX: radius,
                    radiusY: radius,
                };
                self.target.FillRoundedRectangle(&rounded, &brush);
            }
        }
    }

    /// 1 piksellik çerçeve.
    pub fn stroke(&self, r: Rect, radius: f32, color: Color) {
        unsafe {
            if let Ok(brush) = self.target.CreateSolidColorBrush(&color, None) {
                let mut rect = rect_f(r);
                rect.left += 0.5;
                rect.top += 0.5;
                rect.right -= 0.5;
                rect.bottom -= 0.5;
                let rounded = D2D1_ROUNDED_RECT {
                    rect,
                    radiusX: radius,
                    radiusY: radius,
                };
                self.target.DrawRoundedRectangle(&rounded, &brush, 1.0, None);
            }
        }
    }

    /// Tek satır, dikeyde ortalı; sığmayan metin "…" ile kısaltılır.
    pub fn text(&self, text: &str, r: Rect, font: Font, size: f32, align: Align, color: Color) {
        let family: PCWSTR = if font == Font::Icon {
            w!("Segoe Fluent Icons")
        } else {
            w!("Segoe UI")
        };
        let weight = if font == Font::Bold {
            DWRITE_FONT_WEIGHT_SEMI_BOLD
        } else {
            DWRITE_FONT_WEIGHT_NORMAL
        };
        let wide: Vec<u16> = text.encode_utf16().collect();
        DWRITE.with(|factory| unsafe {
            let Ok(factory) = &**factory else { return };
            let Ok(format) = factory.CreateTextFormat(
                family,
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!("tr-TR"),
            ) else {
                return;
            };
            let _ = format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            let _ = format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            let _ = format.SetTextAlignment(match align {
                Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
                Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
            });
            if let Ok(sign) = factory.CreateEllipsisTrimmingSign(&format) {
                let trimming = DWRITE_TRIMMING {
                    granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                    delimiter: 0,
                    delimiterCount: 0,
                };
                let _ = format.SetTrimming(&trimming, &sign);
            }
            if let Ok(brush) = self.target.CreateSolidColorBrush(&color, None) {
                self.target.DrawText(
                    &wide,
                    &format,
                    &rect_f(r),
                    &brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        });
    }

    /// Ön çarpımlı BGRA görselin `source` (x, y, en, boy) bölümünü `r` içine, istenirse
    /// yuvarlak köşeli basar.
    pub fn picture(&self, pixels: &[u8], width: u32, height: u32, source: [f32; 4], r: Rect, radius: f32) {
        self.picture_with_opacity(pixels, width, height, source, r, radius, 1.0);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn picture_with_opacity(
        &self,
        pixels: &[u8],
        width: u32,
        height: u32,
        source: [f32; 4],
        r: Rect,
        radius: f32,
        opacity: f32,
    ) {
        if pixels.len() < width as usize * height as usize * 4 || source[2] <= 0.0 || source[3] <= 0.0 {
            return;
        }
        let properties = D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
        };
        let sx = (r.right - r.left) as f32 / source[2];
        let sy = (r.bottom - r.top) as f32 / source[3];
        let placement = D2D1_BRUSH_PROPERTIES {
            opacity,
            transform: Matrix3x2 {
                M11: sx,
                M12: 0.0,
                M21: 0.0,
                M22: sy,
                M31: r.left as f32 - source[0] * sx,
                M32: r.top as f32 - source[1] * sy,
            },
        };
        unsafe {
            let size = D2D_SIZE_U { width, height };
            let Ok(bitmap) = self
                .target
                .CreateBitmap(size, Some(pixels.as_ptr().cast()), width * 4, &properties)
            else {
                return;
            };
            if let Ok(brush) = self.target.CreateBitmapBrush(&bitmap, None, Some(&placement)) {
                let rounded = D2D1_ROUNDED_RECT {
                    rect: rect_f(r),
                    radiusX: radius,
                    radiusY: radius,
                };
                self.target.FillRoundedRectangle(&rounded, &brush);
            }
        }
    }

    /// `r` dışına çizimi engeller.
    pub fn clipped(&self, r: Rect, draw: impl FnOnce(&Painter)) {
        unsafe { self.target.PushAxisAlignedClip(&rect_f(r), D2D1_ANTIALIAS_MODE_ALIASED) };
        draw(self);
        unsafe { self.target.PopAxisAlignedClip() };
    }
}

pub struct Surface {
    width: i32,
    height: i32,
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    /// DIB pikselleri: satır satır, 4 bayt (BGRA).
    bits: *mut u8,
    target: ID2D1DCRenderTarget,
}

impl Surface {
    pub fn new(width: i32, height: i32) -> Result<Surface> {
        let target = D2D.with(|factory| unsafe {
            let properties = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                ..Default::default()
            };
            (**factory)
                .as_ref()
                .map_err(Clone::clone)?
                .CreateDCRenderTarget(&properties)
        })?;
        unsafe {
            let dc = CreateCompatibleDC(None);
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    biHeight: -height,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let bitmap = match CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) {
                Ok(bitmap) => bitmap,
                Err(error) => {
                    let _ = DeleteDC(dc);
                    return Err(error);
                }
            };
            let previous = SelectObject(dc, bitmap.into());
            Ok(Surface {
                width,
                height,
                dc,
                bitmap,
                previous,
                bits: bits.cast(),
                target,
            })
        }
    }

    pub fn draw(&self, background: Color, paint: impl FnOnce(&Painter)) -> Result<()> {
        unsafe {
            let bounds = RECT {
                left: 0,
                top: 0,
                right: self.width,
                bottom: self.height,
            };
            self.target.BindDC(self.dc, &bounds)?;
            self.target.BeginDraw();
            self.target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            self.target.Clear(Some(&background));
            paint(&Painter { target: &self.target });
            self.target.EndDraw(None, None)
        }
    }

    /// Kabuk simgesini `draw` sonrasında GDI ile basar. Yalnız opak zemin üzerinde kullanılır.
    pub fn icon(&self, icon: HICON, x: i32, y: i32, size: i32, clip: Rect) {
        let left = x.max(clip.left).max(0);
        let top = y.max(clip.top).max(0);
        let right = (x + size).min(clip.right).min(self.width);
        let bottom = (y + size).min(clip.bottom).min(self.height);
        if left >= right || top >= bottom {
            return;
        }
        unsafe {
            let saved = SaveDC(self.dc);
            IntersectClipRect(self.dc, left, top, right, bottom);
            let _ = DrawIconEx(self.dc, x, y, icon, size, size, 0, None, DI_NORMAL);
            let _ = RestoreDC(self.dc, saved);
            let _ = GdiFlush();
            // Maskeli eski simgeler alfayı sıfırlayıp pencerede delik açar.
            for row in top..bottom {
                for column in left..right {
                    *self.bits.add(((row * self.width + column) * 4 + 3) as usize) = 255;
                }
            }
        }
    }

    /// Çizileni olağan bir pencereye kopyalar.
    pub fn blit(&self, target: HDC) {
        unsafe {
            let _ = BitBlt(target, 0, 0, self.width, self.height, Some(self.dc), 0, 0, SRCCOPY);
        }
    }

    /// `position` yalnız üst düzey pencerelerde verilir (ekran koordinatı).
    pub fn present(&self, hwnd: HWND, position: Option<POINT>) -> Result<()> {
        self.present_with_alpha(hwnd, position, 255)
    }

    pub fn present_with_alpha(&self, hwnd: HWND, position: Option<POINT>, alpha: u8) -> Result<()> {
        let size = SIZE {
            cx: self.width,
            cy: self.height,
        };
        let source = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: alpha,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        unsafe {
            UpdateLayeredWindow(
                hwnd,
                None,
                position.as_ref().map(|p| p as *const POINT),
                Some(&size),
                Some(self.dc),
                Some(&source),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
        }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.previous);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.dc);
        }
    }
}
