//! `Shell_TrayWnd` içine alt pencere olarak gömülen Dasher düğmesi.

use crate::media::{self, Animation, Source};
use crate::picture;
use crate::render::{Color, Surface, Theme};
use crate::{WM_APP_HOVER, WM_APP_MENU, WM_APP_TOGGLE};
use dasher_core::banner::{self, Appearance, DEFAULT_HEIGHT};
use dasher_core::placement::Rect;
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};
use windows::core::{w, Error, Result, PCWSTR};
use windows::Win32::Foundation::{E_FAIL, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MapWindowPoints, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONULL,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows::Win32::UI::WindowsAndMessaging::*;

const CLASS: PCWSTR = w!("DasherWidget");
const RIGHT_OFFSET: i32 = 73;
// Chrome ölçümünde Explorer tam ekranda bildirim alanını 28 piksel genişletti.
// Çıkışta geri dönen geçici konumu uygulamamak için kararlı ölçüyü bekle.
const STABLE_FOR: Duration = Duration::from_secs(2);
const RESTACK_INTERVAL: Duration = Duration::from_secs(2);

pub fn window_rect(hwnd: HWND) -> Option<Rect> {
    let mut r = RECT::default();
    unsafe { GetWindowRect(hwnd, &mut r) }.ok()?;
    Some(Rect {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    })
}

fn find_taskbar() -> Option<HWND> {
    unsafe { FindWindowW(w!("Shell_TrayWnd"), None) }.ok()
}

fn child_rect(parent: HWND, class: PCWSTR) -> Option<Rect> {
    let child = unsafe { FindWindowExW(Some(parent), None, class, None) }.ok()?;
    window_rect(child)
}

pub fn fullscreen() -> bool {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_invalid() || hwnd == GetShellWindow() || IsIconic(hwnd).as_bool() {
            return false;
        }
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let mut client = RECT::default();
        if !GetMonitorInfoW(monitor, &mut info).as_bool() || GetClientRect(hwnd, &mut client).is_err() {
            return false;
        }
        let mut corners = [
            POINT {
                x: client.left,
                y: client.top,
            },
            POINT {
                x: client.right,
                y: client.bottom,
            },
        ];
        MapWindowPoints(Some(hwnd), None, &mut corners);
        let screen = info.rcMonitor;
        let covers_screen = corners[0].x <= screen.left
            && corners[0].y <= screen.top
            && corners[1].x >= screen.right
            && corners[1].y >= screen.bottom;
        if !covers_screen {
            return false;
        }
        let mut class = [0u16; 32];
        let len = GetClassNameW(hwnd, &mut class) as usize;
        class[..len] != *w!("WorkerW").as_wide() && class[..len] != *w!("Progman").as_wide()
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Anchor {
    right: i32,
    bar_height: i32,
}

pub struct Widget {
    hwnd: HWND,
    taskbar: HWND,
    placed: Rect,
    anchor: Anchor,
    candidate: Option<(Anchor, Instant)>,
    last_restack: Option<Instant>,
    surface: Option<Surface>,
    theme: Theme,
    appearance: Appearance,
    preview_visibility: Option<i32>,
    draft: Option<(Appearance, Arc<[u8]>)>,
    poster: Option<Arc<[u8]>>,
    initial_poster: Option<mpsc::Receiver<Arc<[u8]>>>,
    pending: Option<mpsc::Receiver<Result<Animation>>>,
    playback: Option<Playback>,
    pub hover: bool,
}

struct Playback {
    animation: Animation,
    index: usize,
    remaining: Duration,
    deadline: Option<Instant>,
}

impl Playback {
    fn new(animation: Animation) -> Self {
        Self {
            remaining: animation.frames[0].1,
            animation,
            index: 0,
            deadline: None,
        }
    }

    fn step(&mut self, now: Instant, paused: bool) -> (bool, Option<Duration>) {
        if paused {
            if let Some(deadline) = self.deadline.take() {
                self.remaining = deadline.saturating_duration_since(now);
            }
            return (false, None);
        }
        if self.animation.frames.len() < 2 {
            return (false, None);
        }
        let deadline = self.deadline.get_or_insert(now + self.remaining);
        if now < *deadline {
            return (false, Some(*deadline - now));
        }
        self.index = (self.index + 1) % self.animation.frames.len();
        self.remaining = self.animation.frames[self.index].1;
        *deadline = (*deadline + self.remaining).max(now + media::MIN_FRAME_INTERVAL);
        (true, Some(*deadline - now))
    }
}

pub fn register_class() -> Result<()> {
    unsafe {
        let class = WNDCLASSW {
            lpfnWndProc: Some(widget_proc),
            hInstance: GetModuleHandleW(None)?.into(),
            hCursor: LoadCursorW(None, IDC_HAND)?,
            lpszClassName: CLASS,
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(Error::from_win32());
        }
    }
    Ok(())
}

impl Widget {
    pub fn attach(controller: HWND) -> Result<Widget> {
        let taskbar = find_taskbar().ok_or_else(|| Error::new(E_FAIL, "Görev çubuğu bulunamadı"))?;
        unsafe {
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED,
                CLASS,
                w!("Dasher"),
                WS_POPUP,
                0,
                0,
                banner::DEFAULT_WIDTH,
                DEFAULT_HEIGHT,
                None,
                None,
                Some(GetModuleHandleW(None)?.into()),
                None,
            )?;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, controller.0 as isize);
            SetWindowLongPtrW(hwnd, GWL_STYLE, (WS_CHILD | WS_CLIPSIBLINGS).0 as isize);
            if let Err(error) = SetParent(hwnd, Some(taskbar)) {
                let _ = DestroyWindow(hwnd);
                return Err(error);
            }
            let (appearance, saved) = banner::load(&picture::settings_dir());
            let (poster_tx, poster_rx) = mpsc::channel();
            let pending = media::worker(move || {
                if let Some(saved) = saved {
                    let source = Source::Stored(saved.image);
                    if let Ok(animation) = media::prepare(&source, appearance, Some(saved.crop), |pixels| {
                        let _ = poster_tx.send(pixels);
                    }) {
                        return Ok(animation);
                    }
                }
                media::prepare(&Source::Original, appearance, None, |pixels| {
                    let _ = poster_tx.send(pixels);
                })
            });
            let mut widget = Widget {
                hwnd,
                taskbar,
                placed: Rect::default(),
                anchor: Anchor::default(),
                candidate: None,
                last_restack: None,
                surface: None,
                theme: Theme::current(),
                appearance,
                preview_visibility: None,
                draft: None,
                poster: None,
                initial_poster: Some(poster_rx),
                pending: Some(pending),
                playback: None,
                hover: false,
            };
            widget.refresh(true, fullscreen(), true)?;
            let _ = ShowWindow(hwnd, SW_SHOWNA);
            Ok(widget)
        }
    }

    /// Görev çubuğu yeniden kurulduysa `false` döner.
    pub fn is_alive(&self) -> bool {
        unsafe { IsWindow(Some(self.hwnd)).as_bool() && find_taskbar() == Some(self.taskbar) }
    }

    pub fn screen_rect(&self) -> Rect {
        window_rect(self.hwnd).unwrap_or_default()
    }

    pub fn dpi(&self) -> u32 {
        unsafe { GetDpiForWindow(self.taskbar) }
    }

    /// Kabuk ölçümleri değişse de tam ekranda son doğrulanmış yer korunur.
    pub fn refresh(&mut self, force: bool, fullscreen: bool, watch: bool) -> Result<()> {
        let dpi = self.dpi().max(96) as i32;
        let scale = |v: i32| (v * dpi + 48) / 96;
        let appearance = self.draft.as_ref().map_or(self.appearance, |draft| draft.0);
        let width = scale(appearance.width);
        let now = Instant::now();
        if self.surface.is_none() || (!fullscreen && watch) {
            let bar = window_rect(self.taskbar).ok_or_else(|| Error::new(E_FAIL, "Görev çubuğu okunamadı"))?;
            let bar_height = bar.bottom - bar.top;
            if bar_height <= 0 {
                return Ok(());
            }
            let tray_left = child_rect(self.taskbar, w!("TrayNotifyWnd"))
                .map(|r| r.left - bar.left)
                .unwrap_or(bar.right - bar.left);
            let right = tray_left - scale(RIGHT_OFFSET);
            let anchor = Anchor { right, bar_height };
            if self.surface.is_none() {
                self.anchor = anchor;
            } else if anchor == self.anchor {
                self.candidate = None;
            } else {
                match self.candidate {
                    Some((candidate, since)) if candidate == anchor => {
                        if now.duration_since(since) >= STABLE_FOR {
                            self.anchor = anchor;
                            self.candidate = None;
                        }
                    }
                    _ => self.candidate = Some((anchor, now)),
                }
            }
        }
        if fullscreen {
            self.candidate = None;
        }
        let x = (self.anchor.right - width).max(0);
        let height = scale(appearance.height).min(self.anchor.bar_height);
        let y = (self.anchor.bar_height - height) / 2;
        let wanted = if fullscreen && self.surface.is_some() {
            self.placed
        } else {
            Rect {
                left: x,
                right: x + width,
                top: y,
                bottom: y + height,
            }
        };
        let theme = if watch { Theme::current() } else { self.theme };
        let geometry_changed = wanted != self.placed;
        if self.surface.is_none() || geometry_changed {
            let width = wanted.right - wanted.left;
            let height = wanted.bottom - wanted.top;
            if self.surface.is_none()
                || width != self.placed.right - self.placed.left
                || height != self.placed.bottom - self.placed.top
            {
                self.surface = Some(Surface::new(width, height)?);
            }
            unsafe {
                SetWindowPos(
                    self.hwnd,
                    Some(HWND_TOP),
                    wanted.left,
                    wanted.top,
                    width,
                    height,
                    SWP_NOACTIVATE,
                )?;
            }
            self.placed = wanted;
            self.last_restack = Some(now);
        } else if !fullscreen
            && watch
            && self
                .last_restack
                .is_none_or(|last| now.duration_since(last) >= RESTACK_INTERVAL)
        {
            // Gezgin kendi XAML katmanını öne alabilir.
            unsafe {
                SetWindowPos(
                    self.hwnd,
                    Some(HWND_TOP),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
                )?;
            }
            self.last_restack = Some(now);
        }
        if force || geometry_changed || theme.light != self.theme.light {
            self.theme = theme;
            return self.paint();
        }
        Ok(())
    }

    pub fn preview_visibility(&mut self, visibility: Option<i32>) {
        self.preview_visibility = visibility;
        if let Some(surface) = &self.surface {
            let _ = surface.present_with_alpha(self.hwnd, None, self.alpha());
        }
    }

    pub fn draft_banner(&mut self, draft: Option<(Appearance, Arc<[u8]>)>) {
        self.draft = draft;
        let _ = self.refresh(true, fullscreen(), false);
    }

    pub fn apply_banner(&mut self, appearance: Appearance, animation: Animation) {
        self.appearance = appearance;
        self.draft = None;
        self.preview_visibility = None;
        self.initial_poster = None;
        self.pending = None;
        self.poster = None;
        self.playback = Some(Playback::new(animation));
    }

    pub fn tick(&mut self, now: Instant, fullscreen: bool, watch: bool) -> Option<Duration> {
        let mut repaint = false;
        if fullscreen {
            self.candidate = None;
        }
        if watch {
            if let Some(pixel) = self.initial_poster.as_ref().and_then(|rx| rx.try_iter().last()) {
                self.poster = Some(pixel);
                repaint = true;
            }
            if let Some(result) = self.pending.as_ref().map(|rx| rx.try_recv()) {
                match result {
                    Ok(Ok(animation)) => {
                        self.playback = Some(Playback::new(animation));
                        self.poster = None;
                        self.pending = None;
                        self.initial_poster = None;
                        repaint = true;
                    }
                    Err(mpsc::TryRecvError::Empty) => {}
                    _ => {
                        self.pending = None;
                        self.initial_poster = None;
                    }
                }
            }
        }
        let (changed, next) = self.playback.as_mut().map_or((false, None), |playback| {
            playback.step(now, fullscreen || self.draft.is_some())
        });
        if watch {
            let _ = self.refresh(repaint || changed, fullscreen, true);
        } else if changed {
            let _ = self.paint();
        }
        next
    }

    fn alpha(&self) -> u8 {
        ((self.preview_visibility.unwrap_or(self.appearance.visibility) * 255 + 50) / 100) as u8
    }

    fn paint(&self) -> Result<()> {
        let Some(surface) = &self.surface else { return Ok(()) };
        let (width, height) = (
            self.placed.right - self.placed.left,
            self.placed.bottom - self.placed.top,
        );
        let theme = self.theme;
        let radius = 6.0 * self.dpi().max(96) as f32 / 96.0;
        // Şeffaf görsel alanı en düşük saydamlıkta da tıklanabilsin.
        let hit_background = Color {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 12.0 / 255.0,
        };
        let (appearance, pixels) = self.draft.as_ref().map_or_else(
            || {
                (
                    self.appearance,
                    self.playback
                        .as_ref()
                        .map(|playback| &playback.animation.frames[playback.index].0)
                        .or(self.poster.as_ref()),
                )
            },
            |(appearance, pixels)| (*appearance, Some(pixels)),
        );
        surface.draw(hit_background, |painter| {
            let all = Rect {
                left: 0,
                top: 0,
                right: width,
                bottom: height,
            };
            match pixels {
                Some(pixels) => {
                    let width = appearance.width as u32;
                    let height = appearance.height as u32;
                    let source = [0.0, 0.0, width as f32, height as f32];
                    painter.picture(pixels, width, height, source, all, radius);
                }
                None => painter.fill(all, radius, theme.accent),
            }
            if self.hover {
                painter.fill(all, radius, theme.hover);
                painter.stroke(all, radius, theme.on_accent);
            }
        })?;
        surface.present_with_alpha(self.hwnd, None, self.alpha())
    }
}

impl Drop for Widget {
    fn drop(&mut self) {
        unsafe {
            if IsWindow(Some(self.hwnd)).as_bool() {
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }
}

unsafe extern "system" fn widget_proc(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let controller = HWND(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut _);
    let notify = |message: u32, value: usize| {
        let _ = PostMessageW(Some(controller), message, WPARAM(value), LPARAM(0));
    };
    match message {
        WM_MOUSEMOVE => {
            let mut track = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            let _ = TrackMouseEvent(&mut track);
            notify(WM_APP_HOVER, 1);
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            notify(WM_APP_HOVER, 0);
            LRESULT(0)
        }
        // Düğmeye tıklamak açık listeyi pasifleştirmesin; kapatmayı düğme yapar.
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_LBUTTONUP => {
            notify(WM_APP_TOGGLE, 0);
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            notify(WM_APP_MENU, 0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, message, wparam, lparam),
    }
}
