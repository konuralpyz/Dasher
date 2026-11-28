//! Düğme görselini ve görünümünü değiştirme penceresi.

use crate::dialogs;
use crate::media::{self, Animation, Source};
use crate::picture;
use crate::render::{Align, Color, Font, Surface, Theme};
use crate::WM_APP_BANNER;
use dasher_core::banner::{self, Appearance, MAX_WIDTH, MIN_VISIBILITY, MIN_WIDTH};
use dasher_core::crop::{Corner, Crop, Grab};
use dasher_core::placement::Rect;
use std::cell::{Cell, RefCell};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::Arc;
use windows::core::{w, Error, Result, HSTRING, PCWSTR};
use windows::Win32::Foundation::E_FAIL;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::HiDpi::AdjustWindowRectExForDpi;
use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::Win32::UI::WindowsAndMessaging::*;

const CLASS: PCWSTR = w!("DasherEditor");
const CLIENT_W: i32 = 760;
const CLIENT_H: i32 = 592;
/// Görselin sığdırıldığı bölüm (mantıksal piksel).
const IMAGE_AREA: Rect = Rect {
    left: 16,
    top: 16,
    right: 744,
    bottom: 448,
};
const ID_VISIBILITY: i32 = 104;
const VISIBILITY_ROW: i32 = 478;
const TIMER_WORK: usize = 1;
// Trackbar başlığındaki TBM_GETPOS, windows crate bağlamasında yok.
const TBM_GETPOS: u32 = WM_USER;
const ID_PICK: i32 = 101;
const ID_DEFAULT: i32 = 102;

/// Seçilen görsel ve penceredeki hali.
struct Loaded {
    source: Source,
    size: (f64, f64),
    /// Görselin pencerede kapladığı dikdörtgen.
    view: Rect,
    /// `view` boyutuna ölçeklenmiş pikseller.
    shown: Vec<u8>,
    crop: Crop,
}

impl Loaded {
    fn new(source: Source, saved: Option<Crop>, scale: f32, appearance: Appearance) -> Result<Self> {
        let picture = media::first_picture(&source)?;
        let (image_w, image_h) = picture.size();
        let px = |v: i32| (v as f32 * scale).round() as i32;
        let (area_w, area_h) = (
            px(IMAGE_AREA.right - IMAGE_AREA.left),
            px(IMAGE_AREA.bottom - IMAGE_AREA.top),
        );
        let fit = (area_w as f64 / image_w).min(area_h as f64 / image_h);
        let (w, h) = (
            ((image_w * fit).round() as i32).max(1),
            ((image_h * fit).round() as i32).max(1),
        );
        let (left, top) = (
            px(IMAGE_AREA.left) + (area_w - w) / 2,
            px(IMAGE_AREA.top) + (area_h - h) / 2,
        );
        let whole = Crop {
            x: 0.0,
            y: 0.0,
            w: image_w,
            h: image_h,
        };
        let shown = picture.render(whole, w as u32, h as u32)?;
        let crop = saved.map_or_else(
            || Crop::largest_at(image_w, image_h, appearance.ratio()),
            |c| c.clamped_at(image_w, image_h, appearance.ratio()),
        );
        let view = Rect {
            left,
            top,
            right: left + w,
            bottom: top + h,
        };
        Ok(Self {
            source,
            size: (image_w, image_h),
            view,
            shown,
            crop,
        })
    }

    /// Görsel pikseli başına pencere pikseli.
    fn zoom(&self) -> (f64, f64) {
        let (image_w, image_h) = self.size;
        (
            (self.view.right - self.view.left) as f64 / image_w,
            (self.view.bottom - self.view.top) as f64 / image_h,
        )
    }

    fn to_image(&self, x: i32, y: i32) -> (f64, f64) {
        let (zx, zy) = self.zoom();
        ((x - self.view.left) as f64 / zx, (y - self.view.top) as f64 / zy)
    }

    /// Kırpma alanının penceredeki yeri.
    fn crop_on_screen(&self) -> Crop {
        let (zx, zy) = self.zoom();
        Crop {
            x: self.view.left as f64 + self.crop.x * zx,
            y: self.view.top as f64 + self.crop.y * zy,
            w: self.crop.w * zx,
            h: self.crop.h * zy,
        }
    }
}

#[derive(Clone, Copy)]
struct Drag {
    grab: Grab,
    /// Tutulduğu andaki fare konumu (görsel koordinatı) ve alan.
    from: (f64, f64),
    crop: Crop,
}

struct Editor {
    controller: HWND,
    scale: f32,
    loaded: Option<Loaded>,
    loading: Option<Receiver<Result<Loaded>>>,
    saving: Option<Receiver<Result<Animation>>>,
    poster: Option<Receiver<Arc<[u8]>>>,
    appearance: Appearance,
    drag: Option<Drag>,
    surface: Surface,
    font: HFONT,
}

thread_local! {
    static EDITOR: RefCell<Option<Editor>> = const { RefCell::new(None) };
    static WINDOW: Cell<isize> = const { Cell::new(0) };
    /// Dosya seçici veya uyarı açıkken pencere kapanmaz, düğmeler yok sayılır.
    static BUSY: Cell<bool> = const { Cell::new(false) };
}

/// Açık pencere; ana döngü klavye gezinmesi için kullanır.
pub fn window() -> Option<HWND> {
    let handle = WINDOW.get();
    (handle != 0).then_some(HWND(handle as *mut _))
}

pub fn register_class() -> Result<()> {
    unsafe {
        let instance = GetModuleHandleW(None)?;
        let class = WNDCLASSW {
            lpfnWndProc: Some(editor_proc),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            // `dasher.rc` içindeki 1 numaralı simge.
            hIcon: LoadIconW(Some(instance.into()), PCWSTR(std::ptr::without_provenance(1)))?,
            lpszClassName: CLASS,
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(Error::from_win32());
        }
    }
    Ok(())
}

/// Kayıtlı seçim, o okunamazsa ilk görsel.
fn current(scale: f32, appearance: Appearance, saved: Option<banner::Banner>) -> Result<Loaded> {
    if let Some(saved) = saved {
        if let Ok(loaded) = Loaded::new(Source::Stored(saved.image), Some(saved.crop), scale, appearance) {
            return Ok(loaded);
        }
    }
    Loaded::new(Source::Original, None, scale, appearance)
}

pub fn open(controller: HWND, dpi: u32) {
    if let Some(window) = window() {
        unsafe {
            let _ = SetForegroundWindow(window);
        }
        return;
    }
    if let Err(error) = create(controller, dpi.max(96)) {
        dialogs::warn(None, &format!("Pencere açılamadı: {error}"));
    }
}

fn create(controller: HWND, dpi: u32) -> Result<()> {
    let scale = dpi as f32 / 96.0;
    let px = |v: i32| (v as f32 * scale).round() as i32;
    let (appearance, saved) = banner::load(&picture::settings_dir());
    let surface = Surface::new(px(CLIENT_W), px(CLIENT_H))?;
    let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_CLIPCHILDREN;
    unsafe {
        let mut frame = RECT {
            left: 0,
            top: 0,
            right: px(CLIENT_W),
            bottom: px(CLIENT_H),
        };
        AdjustWindowRectExForDpi(&mut frame, style, false, WINDOW_EX_STYLE(0), dpi)?;
        let (width, height) = (frame.right - frame.left, frame.bottom - frame.top);
        let mut work = RECT::default();
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some(&mut work as *mut RECT as *mut _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )?;
        let instance = GetModuleHandleW(None)?;
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            CLASS,
            w!("Dasher görseli — genişliği ayarlamak için kırpma alanının köşesini sürükle"),
            style,
            (work.left + work.right - width) / 2,
            (work.top + work.bottom - height) / 2,
            width,
            height,
            None,
            None,
            Some(instance.into()),
            None,
        )?;
        let font = CreateFontW(
            -px(12),
            0,
            0,
            0,
            FW_NORMAL.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            0,
            w!("Segoe UI"),
        );
        let buttons = [
            (ID_PICK, "Görsel seç…", 300, 130),
            (ID_DEFAULT, "Varsayılan görsel", 440, 130),
            (IDOK.0, "Kaydet", 580, 78),
            (IDCANCEL.0, "Vazgeç", 666, 78),
        ];
        for (id, label, x, w) in buttons {
            let kind = if id == IDOK.0 { BS_DEFPUSHBUTTON } else { BS_PUSHBUTTON };
            let button = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("BUTTON"),
                &HSTRING::from(label),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(kind as u32),
                px(x),
                px(548),
                px(w),
                px(32),
                Some(hwnd),
                Some(HMENU(std::ptr::without_provenance_mut(id as usize))),
                Some(instance.into()),
                None,
            )?;
            SendMessageW(button, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));
        }
        InitCommonControlsEx(&INITCOMMONCONTROLSEX {
            dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_BAR_CLASSES,
        })
        .ok()?;
        {
            let (id, label, y, low, high, initial) = (
                ID_VISIBILITY,
                w!("Saydamlık"),
                VISIBILITY_ROW,
                MIN_VISIBILITY,
                100,
                appearance.visibility,
            );
            let label = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                label,
                WS_CHILD | WS_VISIBLE,
                px(350),
                px(y + 6),
                px(80),
                px(20),
                Some(hwnd),
                None,
                Some(instance.into()),
                None,
            )?;
            SendMessageW(label, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));
            let slider = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                TRACKBAR_CLASSW,
                None,
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(TBS_NOTICKS),
                px(434),
                px(y),
                px(250),
                px(30),
                Some(hwnd),
                Some(HMENU(std::ptr::without_provenance_mut(id as usize))),
                Some(instance.into()),
                None,
            )?;
            SendMessageW(
                slider,
                TBM_SETRANGE,
                Some(WPARAM(1)),
                Some(LPARAM((high << 16 | low) as isize)),
            );
            SendMessageW(slider, TBM_SETPOS, Some(WPARAM(1)), Some(LPARAM(initial as isize)));
        }
        EDITOR.with(|slot| {
            *slot.borrow_mut() = Some(Editor {
                controller,
                scale,
                loaded: None,
                loading: None,
                saving: None,
                poster: None,
                appearance,
                drag: None,
                surface,
                font,
            });
        });
        start_load(hwnd, media::worker(move || current(scale, appearance, saved)));
        WINDOW.set(hwnd.0 as isize);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
    }
    Ok(())
}

impl Editor {
    fn paint(&self) -> Result<()> {
        let theme = Theme::current();
        let s = self.scale;
        let px = |v: i32| (v as f32 * s).round() as i32;
        let labels = |painter: &crate::render::Painter| {
            let rect = Rect {
                left: px(684),
                top: px(VISIBILITY_ROW),
                right: px(744),
                bottom: px(VISIBILITY_ROW + 30),
            };
            painter.text(
                &format!("%{}", self.appearance.visibility),
                rect,
                Font::Text,
                12.0 * s,
                Align::Center,
                theme.text,
            );
        };
        let Some(loaded) = &self.loaded else {
            return self.surface.draw(theme.panel, |painter| {
                labels(painter);
                let area = Rect {
                    left: px(16),
                    top: px(16),
                    right: px(744),
                    bottom: px(448),
                };
                painter.text(
                    "Görsel açılıyor…",
                    area,
                    Font::Text,
                    14.0 * s,
                    Align::Center,
                    theme.text,
                );
            });
        };
        let view = loaded.view;
        let (view_w, view_h) = ((view.right - view.left) as u32, (view.bottom - view.top) as u32);
        let on_screen = loaded.crop_on_screen();
        let crop = Rect {
            left: on_screen.x.round() as i32,
            top: on_screen.y.round() as i32,
            right: (on_screen.x + on_screen.w).round() as i32,
            bottom: (on_screen.y + on_screen.h).round() as i32,
        };
        let shade = Color {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 0.6,
        };
        let white = Color {
            r: 1.0,
            g: 1.0,
            b: 1.0,
            a: 1.0,
        };
        let black = Color {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 0.8,
        };
        self.surface.draw(theme.panel, |painter| {
            labels(painter);
            let whole = [0.0, 0.0, view_w as f32, view_h as f32];
            painter.picture(&loaded.shown, view_w, view_h, whole, view, 0.0);
            // Seçilmeyen kısım karartılır.
            painter.fill(
                Rect {
                    bottom: crop.top,
                    ..view
                },
                0.0,
                shade,
            );
            painter.fill(
                Rect {
                    top: crop.bottom,
                    ..view
                },
                0.0,
                shade,
            );
            painter.fill(
                Rect {
                    left: view.left,
                    top: crop.top,
                    right: crop.left,
                    bottom: crop.bottom,
                },
                0.0,
                shade,
            );
            painter.fill(
                Rect {
                    left: crop.right,
                    top: crop.top,
                    right: view.right,
                    bottom: crop.bottom,
                },
                0.0,
                shade,
            );
            let outer = Rect {
                left: crop.left - 1,
                top: crop.top - 1,
                right: crop.right + 1,
                bottom: crop.bottom + 1,
            };
            painter.stroke(outer, 0.0, black);
            painter.stroke(crop, 0.0, white);
            let half = px(5);
            for (x, y) in [
                (crop.left, crop.top),
                (crop.right, crop.top),
                (crop.left, crop.bottom),
                (crop.right, crop.bottom),
            ] {
                let handle = Rect {
                    left: x - half,
                    top: y - half,
                    right: x + half,
                    bottom: y + half,
                };
                painter.fill(handle, 1.5 * s, white);
                painter.stroke(handle, 1.5 * s, black);
            }
            // Görev çubuğunda nasıl görüneceği.
            let height = px(self.appearance.height);
            let (left, top) = (px(16), px(460));
            let preview = Rect {
                left,
                top,
                right: left + px(self.appearance.width),
                bottom: top + height,
            };
            let source = [
                (on_screen.x - view.left as f64) as f32,
                (on_screen.y - view.top as f64) as f32,
                on_screen.w as f32,
                on_screen.h as f32,
            ];
            let measurement = Rect {
                left,
                top: preview.bottom + px(4),
                right: left + px(320),
                bottom: preview.bottom + px(24),
            };
            painter.text(
                &format!("{} px", self.appearance.width),
                measurement,
                Font::Text,
                12.0 * s,
                Align::Left,
                theme.muted,
            );
            painter.picture_with_opacity(
                &loaded.shown,
                view_w,
                view_h,
                source,
                preview,
                6.0 * s,
                self.appearance.visibility as f32 / 100.0,
            );
        })
    }
}

fn redraw(hwnd: HWND) {
    unsafe {
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
}

fn with_editor<T>(change: impl FnOnce(&mut Editor) -> T) -> Option<T> {
    EDITOR.with(|slot| slot.borrow_mut().as_mut().map(change))
}

fn controls(hwnd: HWND, loading: bool, saving: bool, loaded: bool) {
    unsafe {
        let _ = SetWindowTextW(
            hwnd,
            if saving {
                w!("Dasher — Kareler hazırlanıyor…")
            } else {
                w!("Dasher görseli — genişliği ayarlamak için kırpma alanının köşesini sürükle")
            },
        );
        for (id, enabled) in [
            (ID_PICK, !loading && !saving),
            (ID_DEFAULT, !loading && !saving),
            (ID_VISIBILITY, !saving),
            (IDOK.0, loaded && !loading && !saving),
            (IDCANCEL.0, !saving),
        ] {
            if let Ok(control) = GetDlgItem(Some(hwnd), id) {
                let _ = EnableWindow(control, enabled);
            }
        }
    }
}

fn start_load(hwnd: HWND, worker: Receiver<Result<Loaded>>) {
    with_editor(|editor| {
        editor.loading = Some(worker);
        editor.drag = None;
    });
    controls(hwnd, true, false, false);
    unsafe {
        SetTimer(Some(hwnd), TIMER_WORK, 75, None);
    }
}

fn pick(hwnd: HWND) {
    let Some((scale, appearance)) = with_editor(|editor| (editor.scale, editor.appearance)) else {
        return;
    };
    BUSY.set(true);
    let path = dialogs::pick_image(hwnd);
    BUSY.set(false);
    if let Some(path) = path {
        start_load(
            hwnd,
            media::worker(move || Loaded::new(Source::stage(&path)?, None, scale, appearance)),
        );
    }
}

fn save(hwnd: HWND) {
    let Some(Some((source, size, crop, appearance))) = with_editor(|editor| {
        if editor.loading.is_some() || editor.saving.is_some() {
            return None;
        }
        editor
            .loaded
            .as_ref()
            .map(|loaded| (loaded.source.clone(), loaded.size, loaded.crop, editor.appearance))
    }) else {
        return;
    };
    let (poster_tx, poster_rx) = mpsc::channel();
    let worker = media::worker(move || {
        let default_crop = Crop::largest_at(size.0, size.1, appearance.ratio());
        let source = if matches!(source, Source::Original) && crop != default_crop {
            Source::stage_default()?
        } else {
            source
        };
        let animation = media::prepare(&source, appearance, Some(crop), |pixels| {
            let _ = poster_tx.send(pixels);
        })?;
        banner::save(
            &picture::settings_dir(),
            appearance,
            source.path().map(|path| (path, crop)),
        )?;
        Ok(animation)
    });
    with_editor(|editor| {
        editor.saving = Some(worker);
        editor.poster = Some(poster_rx);
        editor.drag = None;
    });
    controls(hwnd, false, true, true);
    redraw(hwnd);
    unsafe {
        SetTimer(Some(hwnd), TIMER_WORK, 75, None);
    }
}

fn receive<T>(pending: &mut Option<Receiver<Result<T>>>) -> Option<Result<T>> {
    let result = match pending.as_ref()?.try_recv() {
        Err(TryRecvError::Empty) => return None,
        Err(TryRecvError::Disconnected) => Err(Error::new(E_FAIL, "Görsel işlemi tamamlanamadı")),
        Ok(result) => result,
    };
    pending.take();
    Some(result)
}

fn poll(hwnd: HWND) {
    let Some((loaded, saved, poster)) = with_editor(|editor| {
        let loaded = receive(&mut editor.loading);
        let saved = receive(&mut editor.saving);
        let poster = if saved.is_some() {
            editor.poster = None;
            None
        } else {
            editor
                .poster
                .as_ref()
                .and_then(|rx| rx.try_recv().ok())
                .map(|pixels| (editor.appearance, pixels))
        };
        (loaded, saved, poster)
    }) else {
        return;
    };
    if let Some(poster) = poster {
        crate::draft_banner(Some(poster));
    }
    if loaded.is_none() && saved.is_none() {
        return;
    }
    unsafe {
        let _ = KillTimer(Some(hwnd), TIMER_WORK);
    }
    let mut warning = None;
    if let Some(loaded) = loaded {
        match loaded {
            Ok(loaded) => {
                with_editor(|editor| editor.loaded = Some(loaded));
            }
            Err(error) => warning = Some(format!("Görsel açılamadı: {error}")),
        }
    }
    if let Some(saved) = saved {
        match saved {
            Ok(animation) => {
                if let Some((controller, appearance)) = with_editor(|editor| (editor.controller, editor.appearance)) {
                    crate::apply_banner(controller, appearance, animation);
                }
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
                return;
            }
            Err(error) => {
                crate::draft_banner(None);
                warning = Some(format!("Görsel kaydedilemedi: {error}"));
            }
        }
    }
    controls(
        hwnd,
        false,
        false,
        with_editor(|editor| editor.loaded.is_some()) == Some(true),
    );
    redraw(hwnd);
    if let Some(warning) = warning {
        BUSY.set(true);
        dialogs::warn(Some(hwnd), &warning);
        BUSY.set(false);
    }
}

fn slider_changed(hwnd: HWND, slider: HWND) {
    let (id, value) = unsafe {
        (
            GetDlgCtrlID(slider),
            SendMessageW(slider, TBM_GETPOS, None, None).0 as i32,
        )
    };
    let update = with_editor(|editor| match id {
        ID_VISIBILITY => {
            editor.appearance.visibility = value;
            Some(editor.controller)
        }
        _ => None,
    })
    .flatten();
    if let Some(controller) = update {
        unsafe {
            let _ = PostMessageW(Some(controller), WM_APP_BANNER, WPARAM(value as usize), LPARAM(0));
        }
    }
    redraw(hwnd);
}

fn point(lparam: LPARAM) -> (i32, i32) {
    (
        (lparam.0 & 0xffff) as i16 as i32,
        ((lparam.0 >> 16) & 0xffff) as i16 as i32,
    )
}

fn grab_at(editor: &Editor, x: i32, y: i32) -> Grab {
    editor
        .loaded
        .as_ref()
        .filter(|_| editor.loading.is_none() && editor.saving.is_none())
        .map_or(Grab::Nothing, |loaded| {
            loaded
                .crop_on_screen()
                .grab(x as f64, y as f64, 10.0 * editor.scale as f64)
        })
}

fn drag_to(editor: &mut Editor, x: i32, y: i32) -> bool {
    let Some(drag) = editor.drag else { return false };
    let Some(loaded) = &mut editor.loaded else { return false };
    let (image_w, image_h) = loaded.size;
    let (ix, iy) = loaded.to_image(x, y);
    let (dx, dy) = (ix - drag.from.0, iy - drag.from.1);
    let start = drag.crop;
    loaded.crop = match drag.grab {
        Grab::Move => start.moved(dx, dy, image_w, image_h),
        Grab::Corner(corner) => {
            let right = matches!(corner, Corner::TopRight | Corner::BottomRight);
            let bottom = matches!(corner, Corner::BottomLeft | Corner::BottomRight);
            let from_x = if right { start.x + start.w } else { start.x };
            let from_y = if bottom { start.y + start.h } else { start.y };
            let height = f64::from(editor.appearance.height);
            let crop = start.resized_freely(
                corner,
                (from_x + dx, from_y + dy),
                (image_w, image_h),
                f64::from(MIN_WIDTH) / height..=f64::from(MAX_WIDTH) / height,
            );
            editor.appearance.width = ((crop.w / crop.h * height).round() as i32).clamp(MIN_WIDTH, MAX_WIDTH);
            crop
        }
        Grab::Nothing => start,
    };
    true
}

unsafe extern "system" fn editor_proc(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_PAINT => {
            let mut paint = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut paint);
            with_editor(|editor| {
                if editor.paint().is_ok() {
                    editor.surface.blit(dc);
                }
            });
            let _ = EndPaint(hwnd, &paint);
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_LBUTTONDOWN => {
            let (x, y) = point(lparam);
            let held = with_editor(|editor| {
                let grab = grab_at(editor, x, y);
                editor.drag = editor
                    .loaded
                    .as_ref()
                    .filter(|_| grab != Grab::Nothing)
                    .map(|loaded| Drag {
                        grab,
                        from: loaded.to_image(x, y),
                        crop: loaded.crop,
                    });
                editor.drag.is_some()
            });
            if held == Some(true) {
                SetCapture(hwnd);
            }
        }
        WM_MOUSEMOVE => {
            let (x, y) = point(lparam);
            if with_editor(|editor| drag_to(editor, x, y)) == Some(true) {
                redraw(hwnd);
            }
        }
        WM_LBUTTONUP => {
            with_editor(|editor| editor.drag = None);
            let _ = ReleaseCapture();
        }
        WM_CAPTURECHANGED => {
            with_editor(|editor| editor.drag = None);
        }
        WM_MOUSEWHEEL => {
            let notches = ((wparam.0 >> 16) & 0xffff) as i16 as f64 / 120.0;
            with_editor(|editor| {
                if let Some(loaded) = editor
                    .loaded
                    .as_mut()
                    .filter(|_| editor.loading.is_none() && editor.saving.is_none())
                {
                    let (image_w, image_h) = loaded.size;
                    loaded.crop = loaded.crop.zoomed(0.92f64.powf(notches), image_w, image_h);
                }
            });
            redraw(hwnd);
        }
        WM_SETCURSOR if wparam.0 == hwnd.0 as usize && (lparam.0 & 0xffff) as u32 == HTCLIENT => {
            let mut cursor = POINT::default();
            let _ = GetCursorPos(&mut cursor);
            let _ = ScreenToClient(hwnd, &mut cursor);
            let shape = match with_editor(|editor| grab_at(editor, cursor.x, cursor.y)) {
                Some(Grab::Move) => IDC_SIZEALL,
                Some(Grab::Corner(Corner::TopLeft | Corner::BottomRight)) => IDC_SIZENWSE,
                Some(Grab::Corner(_)) => IDC_SIZENESW,
                _ => IDC_ARROW,
            };
            if let Ok(shape) = LoadCursorW(None, shape) {
                SetCursor(Some(shape));
            }
            return LRESULT(1);
        }
        WM_HSCROLL if !BUSY.get() => slider_changed(hwnd, HWND(lparam.0 as *mut _)),
        WM_TIMER if wparam.0 == TIMER_WORK && !BUSY.get() => poll(hwnd),
        WM_COMMAND if !BUSY.get() => match (wparam.0 & 0xffff) as i32 {
            ID_PICK => pick(hwnd),
            ID_DEFAULT => {
                if let Some((scale, appearance)) = with_editor(|editor| (editor.scale, editor.appearance)) {
                    start_load(
                        hwnd,
                        media::worker(move || Loaded::new(Source::Original, None, scale, appearance)),
                    );
                }
            }
            id if id == IDOK.0 => save(hwnd),
            id if id == IDCANCEL.0 => {
                let _ = SendMessageW(hwnd, WM_CLOSE, None, None);
            }
            _ => {}
        },
        WM_CLOSE => {
            if !BUSY.get() && with_editor(|editor| editor.saving.is_none()) == Some(true) {
                let _ = DestroyWindow(hwnd);
            }
        }
        WM_NCDESTROY => {
            WINDOW.set(0);
            if let Some(editor) = EDITOR.with(|slot| slot.borrow_mut().take()) {
                let _ = DeleteObject(editor.font.into());
                let _ = PostMessageW(Some(editor.controller), WM_APP_BANNER, WPARAM(0), LPARAM(0));
            }
            return DefWindowProcW(hwnd, message, wparam, lparam);
        }
        _ => return DefWindowProcW(hwnd, message, wparam, lparam),
    }
    LRESULT(0)
}
