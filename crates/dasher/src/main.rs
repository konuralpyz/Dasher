#![windows_subsystem = "windows"]

mod autostart;
mod cli;
mod dialogs;
mod editor;
mod media;
mod picture;
mod popup;
mod render;
mod rows;
mod taskbar;

use cli::Cli;
use dasher_core::banner::Appearance;
use dialogs::MenuEntry;
use std::cell::{Cell, RefCell};
use std::ffi::OsString;
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::core::{w, Result};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, APPMODEL_ERROR_NO_PACKAGE, ERROR_ALREADY_EXISTS, HWND, LPARAM, LRESULT, WPARAM,
};
use windows::Win32::Storage::Packaging::Appx::GetCurrentPackageFullName;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const WM_APP_TOGGLE: u32 = WM_APP + 1;
pub const WM_APP_MENU: u32 = WM_APP + 2;
pub const WM_APP_HOVER: u32 = WM_APP + 3;
/// Görsel düzenleme penceresini açar.
pub const WM_APP_EDIT: u32 = WM_APP + 4;
/// Düğmede saydamlık önizlemesi.
pub const WM_APP_BANNER: u32 = WM_APP + 5;
const TIMER_WATCH: usize = 1;
const TIMER_ANIMATION: usize = 2;

thread_local! {
    static WIDGET: RefCell<Option<taskbar::Widget>> = const { RefCell::new(None) };
    static TASKBAR_CREATED: Cell<u32> = const { Cell::new(0) };
}

fn main() -> Result<()> {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let command = cli::parse(&args);
    let hand_off = cli::should_hand_off(&command, is_packaged());
    let added = match command {
        Cli::Run => Ok(()),
        Cli::Add(paths) => cli::add_paths(&paths),
        // Kurulum betiği için: ekler ve çıkar.
        Cli::AddCommand { name, dir, command } => {
            let result = cli::add_command(name, dir, command);
            if let Err(message) = &result {
                dialogs::warn(None, message);
                std::process::exit(1);
            }
            return Ok(());
        }
    };
    if let Err(message) = added {
        dialogs::warn(None, &message);
    }

    unsafe {
        let mutex = CreateMutexW(None, false, w!(r"Local\DasherInstance"))?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return Ok(());
        }
        if hand_off {
            // Yeni kopya başlamadan tek örnek kilidi bırakılır.
            CloseHandle(mutex)?;
            std::process::Command::new("explorer.exe")
                .arg(std::env::current_exe()?)
                .spawn()?;
            return Ok(());
        }
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        taskbar::register_class()?;
        popup::register_class()?;
        editor::register_class()?;
        let controller = create_controller()?;
        ensure_widget(controller);
        SetTimer(Some(controller), TIMER_WATCH, 250, None);

        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            // Görsel penceresinde Tab, Enter ve Esc çalışsın.
            if editor::window().is_some_and(|window| IsDialogMessageW(window, &message).as_bool()) {
                continue;
            }
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        popup::close();
        drop(WIDGET.with(|widget| widget.borrow_mut().take()));
    }
    Ok(())
}

fn is_packaged() -> bool {
    let mut length = 0;
    // SAFETY: Yalnız gereken uzunluk sorulur.
    unsafe { GetCurrentPackageFullName(&mut length, None) != APPMODEL_ERROR_NO_PACKAGE }
}

/// `TaskbarCreated` yayınını alabilmek için gizli ama üst düzey bir pencere.
unsafe fn create_controller() -> Result<HWND> {
    let instance = GetModuleHandleW(None)?;
    let class = WNDCLASSW {
        lpfnWndProc: Some(controller_proc),
        hInstance: instance.into(),
        lpszClassName: w!("DasherController"),
        ..Default::default()
    };
    RegisterClassW(&class);
    TASKBAR_CREATED.set(RegisterWindowMessageW(w!("TaskbarCreated")));
    CreateWindowExW(
        WS_EX_TOOLWINDOW,
        w!("DasherController"),
        w!("Dasher"),
        WS_POPUP,
        0,
        0,
        0,
        0,
        None,
        None,
        Some(instance.into()),
        None,
    )
}

/// Düğme üzerinde çalışır. Pencere işlemleri ileti gönderebildiği için
/// ödünç alma onlar sırasında tutulmaz.
fn with_widget(change: impl FnOnce(Option<taskbar::Widget>) -> Option<taskbar::Widget>) {
    let current = WIDGET.with(|widget| widget.borrow_mut().take());
    let next = change(current);
    WIDGET.with(|widget| *widget.borrow_mut() = next);
}

/// Düğme yoksa veya görev çubuğu değiştiyse yeniden kurar. Hata olursa zamanlayıcı tekrar dener.
fn ensure_widget(controller: HWND) {
    with_widget(|current| match current {
        Some(widget) if widget.is_alive() => Some(widget),
        stale => {
            drop(stale);
            taskbar::Widget::attach(controller).ok()
        }
    });
    tick_widget(controller, true);
}

fn tick_widget(controller: HWND, watch: bool) {
    let mut next = None;
    with_widget(|current| {
        current.map(|mut widget| {
            next = widget.tick(Instant::now(), taskbar::fullscreen(), watch);
            widget
        })
    });
    schedule_frame(controller, next);
}

fn schedule_frame(controller: HWND, next: Option<Duration>) {
    unsafe {
        if let Some(after) = next {
            let delay = after.as_nanos().div_ceil(1_000_000).max(1) as u32;
            SetTimer(Some(controller), TIMER_ANIMATION, delay, None);
        } else {
            let _ = KillTimer(Some(controller), TIMER_ANIMATION);
        }
    }
}

fn set_hover(hover: bool) {
    with_widget(|current| {
        current.map(|mut widget| {
            if widget.hover != hover {
                widget.hover = hover;
                let _ = widget.refresh(true, taskbar::fullscreen(), false);
            }
            widget
        })
    });
}

fn toggle_popup() {
    let placement = WIDGET.with(|widget| widget.borrow().as_ref().map(|w| (w.screen_rect(), w.dpi())));
    if let Some((anchor, dpi)) = placement {
        popup::toggle(anchor, dpi);
    }
}

fn edit_banner(controller: HWND) {
    popup::close();
    let dpi = WIDGET.with(|widget| widget.borrow().as_ref().map_or(96, |w| w.dpi()));
    editor::open(controller, dpi);
}

fn preview_visibility(visibility: Option<i32>) {
    with_widget(|current| {
        current.map(|mut widget| {
            widget.preview_visibility(visibility);
            widget
        })
    });
}

fn draft_banner(draft: Option<(Appearance, Arc<[u8]>)>) {
    with_widget(|current| {
        current.map(|mut widget| {
            widget.draft_banner(draft);
            widget
        })
    });
}

fn apply_banner(controller: HWND, appearance: Appearance, animation: media::Animation) {
    with_widget(|current| {
        current.map(|mut widget| {
            widget.apply_banner(appearance, animation);
            let _ = widget.refresh(true, taskbar::fullscreen(), false);
            widget
        })
    });
    tick_widget(controller, false);
}

/// Düğmeye sağ tıklama menüsü.
fn widget_menu(controller: HWND) {
    if popup::is_busy() {
        return;
    }
    popup::close();
    unsafe {
        // Menünün dışarı tıklayınca kapanması için sahibi önde olmalı.
        let _ = SetForegroundWindow(controller);
    }
    let enabled = autostart::is_enabled();
    let mut startup = MenuEntry::new(1, w!("Windows ile başlat"));
    startup.checked = enabled;
    let entries = [
        MenuEntry::new(3, w!("Düzenle…")),
        startup,
        MenuEntry::separator(),
        MenuEntry::new(2, w!("Çıkış")),
    ];
    match dialogs::menu(controller, &entries) {
        1 => {
            if let Err(error) = autostart::set(!enabled) {
                dialogs::warn(None, &format!("Ayar değiştirilemedi: {error}"));
            }
        }
        2 => unsafe { PostQuitMessage(0) },
        3 => edit_banner(controller),
        _ => {}
    }
}

unsafe extern "system" fn controller_proc(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if message != 0 && message == TASKBAR_CREATED.get() {
        ensure_widget(hwnd);
        return LRESULT(0);
    }
    match message {
        WM_TIMER if wparam.0 == TIMER_WATCH => ensure_widget(hwnd),
        WM_TIMER if wparam.0 == TIMER_ANIMATION => tick_widget(hwnd, false),
        WM_APP_HOVER => set_hover(wparam.0 != 0),
        WM_APP_TOGGLE => toggle_popup(),
        WM_APP_MENU => widget_menu(hwnd),
        WM_APP_EDIT => edit_banner(hwnd),
        WM_APP_BANNER => preview_visibility((wparam.0 != 0).then_some(wparam.0 as i32)),
        _ => return DefWindowProcW(hwnd, message, wparam, lparam),
    }
    LRESULT(0)
}
