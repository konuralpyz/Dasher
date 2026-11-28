//! Düğmenin üstünde yukarı doğru açılan dikey liste.

use crate::dialogs::{self, MenuEntry};
use crate::render::{Align, Color, Font, Surface, Theme};
use crate::rows::Row;
use dasher_core::launch;
use dasher_core::layout::{desired_height, Hit, ListLayout};
use dasher_core::placement::{popup_rect, Rect};
use dasher_core::store::{self, Config, Item};
use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};
use windows::core::{w, Error, Result, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_ESCAPE};
use windows::Win32::UI::WindowsAndMessaging::*;

const CLASS: PCWSTR = w!("DasherPopup");
const WIDTH: i32 = 490;
const ROW: i32 = 28;
const PAD: i32 = 5;
/// Sütunların (ad, değiştirme tarihi, tür) sol kenarları, mantıksal piksel.
const COLUMNS: [i32; 3] = [0, 230, 360];
const GAP: i32 = 10;
const ADD_FILE: u32 = 1;
const ADD_FOLDER: u32 = 2;
const ADD_COMMAND: u32 = 3;
const EDIT: u32 = 4;
const REMOVE: u32 = 5;
/// Düğmeye basınca liste kapanıp hemen yeniden açılmasın.
const REOPEN_GUARD: Duration = Duration::from_millis(200);

struct Popup {
    hwnd: HWND,
    anchor: Rect,
    scale: f32,
    rows: Vec<Row>,
    layout: ListLayout,
    width: i32,
    hover: Hit,
    surface: Surface,
    position: POINT,
}

thread_local! {
    static POPUP: RefCell<Option<Popup>> = const { RefCell::new(None) };
    static BUSY: Cell<bool> = const { Cell::new(false) };
    static CLOSED_AT: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// Menü veya iletişim kutusu açıkken liste kapanmaz.
struct Busy;

impl Busy {
    fn begin() -> Busy {
        BUSY.set(true);
        Busy
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        BUSY.set(false);
    }
}

pub fn is_busy() -> bool {
    BUSY.get()
}

pub fn register_class() -> Result<()> {
    unsafe {
        let class = WNDCLASSW {
            lpfnWndProc: Some(popup_proc),
            hInstance: GetModuleHandleW(None)?.into(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: CLASS,
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(Error::from_win32());
        }
    }
    Ok(())
}

/// `anchor`: düğmenin ekran dikdörtgeni.
pub fn toggle(anchor: Rect, dpi: u32) {
    if is_busy() {
        return;
    }
    if POPUP.with(|popup| popup.borrow().is_some()) {
        close();
        return;
    }
    if CLOSED_AT.get().is_some_and(|at| at.elapsed() < REOPEN_GUARD) {
        return;
    }
    if let Err(error) = open(anchor, dpi.max(96) as f32 / 96.0) {
        dialogs::warn(None, &format!("Liste açılamadı: {error}"));
    }
}

pub fn close() {
    let popup = POPUP.with(|popup| popup.borrow_mut().take());
    if let Some(popup) = popup {
        CLOSED_AT.set(Some(Instant::now()));
        unsafe {
            let _ = DestroyWindow(popup.hwnd);
        }
    }
}

fn load_rows() -> Option<Vec<Row>> {
    match store::load(&store::default_path()) {
        Ok(config) => Some(config.items.into_iter().map(Row::new).collect()),
        Err(error) => {
            dialogs::warn(None, &error.to_string());
            None
        }
    }
}

fn work_area() -> Rect {
    let mut area = RECT::default();
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some(&mut area as *mut RECT as *mut _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
    }
    Rect { left: area.left, top: area.top, right: area.right, bottom: area.bottom }
}

/// Öğe sayısına göre boyutu, konumu ve çizim yüzeyini hesaplar.
fn arrange(anchor: Rect, scale: f32, rows: usize, scroll: i32) -> Result<(ListLayout, i32, Surface, POINT)> {
    let px = |v: i32| (v as f32 * scale).round() as i32;
    let (row_h, pad) = (px(ROW), px(PAD));
    let desired = desired_height(rows, row_h, pad);
    let work = work_area();
    let width = px(WIDTH).min(work.right - work.left - 2 * px(GAP));
    let rect = popup_rect(anchor, work, width, desired, px(GAP));
    let mut layout = ListLayout { rows, row_h, pad, view_h: rect.bottom - rect.top, scroll: 0 };
    layout.scroll_by(scroll);
    let surface = Surface::new(rect.right - rect.left, layout.view_h)?;
    Ok((layout, rect.right - rect.left, surface, POINT { x: rect.left, y: rect.top }))
}

fn open(anchor: Rect, scale: f32) -> Result<()> {
    let Some(rows) = load_rows() else { return Ok(()) };
    let (layout, width, surface, position) = arrange(anchor, scale, rows.len(), 0)?;
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_LAYERED,
            CLASS,
            w!("Dasher"),
            WS_POPUP,
            position.x,
            position.y,
            width,
            layout.view_h,
            None,
            None,
            Some(GetModuleHandleW(None)?.into()),
            None,
        )?
    };
    let popup = Popup { hwnd, anchor, scale, rows, layout, width, hover: Hit::None, surface, position };
    popup.paint();
    POPUP.with(|slot| *slot.borrow_mut() = Some(popup));
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
    }
    Ok(())
}

/// Ayar dosyasını yeniden okuyup açık listeyi günceller.
fn reload() {
    let Some(rows) = load_rows() else {
        close();
        return;
    };
    let Some((anchor, scale, scroll, hwnd)) = POPUP
        .with(|popup| popup.borrow().as_ref().map(|p| (p.anchor, p.scale, p.layout.scroll, p.hwnd)))
    else {
        return;
    };
    let Ok((layout, width, surface, position)) = arrange(anchor, scale, rows.len(), scroll) else {
        close();
        return;
    };
    let height = layout.view_h;
    POPUP.with(|popup| {
        if let Some(p) = popup.borrow_mut().as_mut() {
            p.rows = rows;
            p.layout = layout;
            p.width = width;
            p.surface = surface;
            p.position = position;
            p.hover = Hit::None;
        }
    });
    unsafe {
        let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), position.x, position.y, width, height, SWP_NOACTIVATE);
    }
    repaint();
    unsafe {
        let _ = SetForegroundWindow(hwnd);
    }
}

fn repaint() {
    POPUP.with(|popup| {
        if let Some(popup) = popup.borrow().as_ref() {
            popup.paint();
        }
    });
}

impl Popup {
    fn paint(&self) {
        let theme = Theme::current();
        let s = self.scale;
        let px = |v: i32| (v as f32 * s).round() as i32;
        let (width, height) = (self.width, self.layout.view_h);
        let pad = self.layout.pad;
        let body = Rect { left: 0, top: pad, right: width, bottom: height - pad };
        let row_top = |index: usize| pad + index as i32 * self.layout.row_h - self.layout.scroll;
        let visible = |index: &usize| {
            row_top(*index) + self.layout.row_h > body.top && row_top(*index) < body.bottom
        };
        // `column` sütununun metin alanı.
        let cell = |column: usize, top: i32, bottom: i32| {
            let left = px(COLUMNS[column]) + px(10);
            let right = COLUMNS.get(column + 1).map_or(width, |next| px(*next)) - px(6);
            Rect { left, top, right: right.min(width - px(6)), bottom }
        };
        let clear = Color { r: 0.0, g: 0.0, b: 0.0, a: 0.0 };
        let drawn = self.surface.draw(clear, |painter| {
            let all = Rect { left: 0, top: 0, right: width, bottom: height };
            painter.fill(all, 8.0 * s, theme.panel);
            painter.stroke(all, 8.0 * s, theme.border);

            painter.clipped(body, |painter| {
                if self.rows.is_empty() {
                    painter.text("Eklemek için sağ tıkla", body, Font::Text, 12.5 * s, Align::Center, theme.muted);
                }
                for index in (0..self.rows.len()).filter(visible) {
                    let row = &self.rows[index];
                    let (top, bottom) = (row_top(index), row_top(index) + self.layout.row_h);
                    if self.hover == Hit::Row(index) {
                        let highlight = Rect { left: px(3), top, right: width - px(3), bottom };
                        painter.fill(highlight, 3.0 * s, theme.hover);
                    }
                    let mut name = cell(0, top, bottom);
                    name.left = px(34);
                    painter.text(&row.item.name, name, Font::Text, 12.5 * s, Align::Left, theme.text);
                    for (column, text) in [(1, &row.modified), (2, &row.kind)] {
                        painter.text(text, cell(column, top, bottom), Font::Text, 12.0 * s, Align::Left, theme.muted);
                    }
                }
            });

            // Liste sığmıyorsa sağda ince kaydırma göstergesi.
            let rows_height = self.layout.rows_height();
            let total = self.rows.len() as i32 * self.layout.row_h;
            if total > rows_height && rows_height > 0 {
                let thumb = (rows_height * rows_height / total).max(px(24));
                let top = pad + self.layout.scroll * (rows_height - thumb) / (total - rows_height);
                let bar = Rect { left: width - px(5), top, right: width - px(2), bottom: top + thumb };
                painter.fill(bar, 1.5 * s, theme.muted);
            }
        });
        if drawn.is_ok() {
            for index in (0..self.rows.len()).filter(visible) {
                if let Some(icon) = &self.rows[index].icon {
                    let y = row_top(index) + (self.layout.row_h - px(16)) / 2;
                    self.surface.icon(icon.0, px(11), y, px(16), body);
                }
            }
            let _ = self.surface.present(self.hwnd, Some(self.position));
        }
    }
}

fn set_hover(x: i32, y: i32) {
    let changed = POPUP.with(|popup| {
        let mut popup = popup.borrow_mut();
        let Some(p) = popup.as_mut() else { return false };
        let hit = p.layout.hit(p.width, x, y);
        let changed = hit != p.hover;
        p.hover = hit;
        changed
    });
    if changed {
        repaint();
    }
}

fn hit_at(x: i32, y: i32) -> Option<(Hit, Option<Item>)> {
    POPUP.with(|popup| {
        popup.borrow().as_ref().map(|p| {
            let hit = p.layout.hit(p.width, x, y);
            let item = match hit {
                Hit::Row(index) => p.rows.get(index).map(|row| row.item.clone()),
                _ => None,
            };
            (hit, item)
        })
    })
}

/// Açma işlemi ayrı iş parçacığında yapılır: düğme görev çubuğunun içinde olduğu için
/// arayüz iş parçacığının beklemesi çubuğu da bekletir.
fn run(item: Item) {
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
    std::thread::spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        let result = match launch::plan(&item) {
            Ok(plan) => launch::execute(&plan).map_err(|error| error.to_string()),
            Err(missing) => Err(missing.to_string()),
        };
        if let Err(message) = result {
            dialogs::warn(None, &message);
        }
    });
    close();
}

fn save(owner: HWND, change: impl FnOnce(&mut Config)) {
    if let Err(error) = store::update(&store::default_path(), change) {
        dialogs::warn(Some(owner), &error.to_string());
    }
}

#[derive(Debug, PartialEq)]
enum AfterModal {
    Close,
    Reload,
    Keep,
}

/// Menü dışarı tıklanarak kapatıldıysa liste artık önde değildir; açık kalırsa
/// ne dışarı tıklama ne Esc onu kapatabilir.
fn after_modal(list: HWND, foreground: HWND, changed: bool) -> AfterModal {
    if foreground != list {
        AfterModal::Close
    } else if changed {
        AfterModal::Reload
    } else {
        AfterModal::Keep
    }
}

fn finish_modal(owner: HWND, changed: bool) {
    let foreground = unsafe { GetForegroundWindow() };
    match after_modal(owner, foreground, changed) {
        AfterModal::Close => close(),
        AfterModal::Reload => reload(),
        AfterModal::Keep => {}
    }
}

fn add_item(owner: HWND, choice: u32) {
    let picked = match choice {
        ADD_FILE => dialogs::pick_file(owner),
        ADD_FOLDER => dialogs::pick_folder(owner),
        _ => None,
    };
    let item = match (choice, picked) {
        (ADD_COMMAND, _) => dialogs::edit_item(owner, None),
        (_, Some(path)) => match store::item_from_path(&path) {
            Ok(item) => Some(item),
            Err(error) => {
                dialogs::warn(Some(owner), &error.to_string());
                None
            }
        },
        _ => None,
    };
    if let Some(item) = item {
        save(owner, |config| {
            config.add(item);
        });
    }
}

/// Dosya bu arada başka bir süreçte değişmiş olabilir; öğe sırasıyla değil içeriğiyle bulunur.
fn position_of(config: &Config, item: &Item) -> Option<usize> {
    config.items.iter().position(|other| other == item)
}

/// Sağ tıklama menüsü: ekleme her yerde, düzenleme ve kaldırma yalnız satır üstünde.
fn context_menu(owner: HWND, item: Option<Item>) {
    let busy = Busy::begin();
    let mut entries = vec![
        MenuEntry::new(ADD_FILE, w!("Dosya ekle…")),
        MenuEntry::new(ADD_FOLDER, w!("Klasör ekle…")),
        MenuEntry::new(ADD_COMMAND, w!("Komut ekle…")),
    ];
    if item.is_some() {
        entries.push(MenuEntry::separator());
        entries.push(MenuEntry::new(EDIT, w!("Düzenle…")));
        entries.push(MenuEntry::new(REMOVE, w!("Kaldır")));
    }
    let choice = dialogs::menu(owner, &entries);
    match (choice, item) {
        (ADD_FILE | ADD_FOLDER | ADD_COMMAND, _) => add_item(owner, choice),
        (EDIT, Some(item)) => {
            if let Some(edited) = dialogs::edit_item(owner, Some(&item)) {
                save(owner, |config| {
                    if let Some(index) = position_of(config, &item) {
                        config.replace(index, edited);
                    }
                });
            }
        }
        (REMOVE, Some(item)) => save(owner, |config| {
            if let Some(index) = position_of(config, &item) {
                config.remove(index);
            }
        }),
        _ => {}
    }
    drop(busy);
    finish_modal(owner, choice != 0);
}

/// İleti parametresindeki işaretli x ve y.
fn point(lparam: LPARAM) -> (i32, i32) {
    ((lparam.0 & 0xffff) as i16 as i32, ((lparam.0 >> 16) & 0xffff) as i16 as i32)
}

unsafe extern "system" fn popup_proc(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_MOUSEMOVE => {
            let mut track = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            let _ = TrackMouseEvent(&mut track);
            let (x, y) = point(lparam);
            set_hover(x, y);
        }
        WM_MOUSELEAVE => {
            if !is_busy() {
                set_hover(-1, -1);
            }
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xffff) as i16 as i32;
            POPUP.with(|popup| {
                if let Some(p) = popup.borrow_mut().as_mut() {
                    p.layout.scroll_by(-delta * p.layout.row_h * 3 / 120);
                    p.hover = Hit::None;
                }
            });
            // Tekerlek iletisinde koordinat ekrana göredir.
            let (x, y) = point(lparam);
            let mut cursor = POINT { x, y };
            let _ = ScreenToClient(hwnd, &mut cursor);
            set_hover(cursor.x, cursor.y);
            repaint();
        }
        WM_LBUTTONUP if !is_busy() => {
            let (x, y) = point(lparam);
            if let Some((Hit::Row(_), Some(item))) = hit_at(x, y) {
                run(item);
            }
        }
        WM_RBUTTONUP if !is_busy() => {
            let (x, y) = point(lparam);
            if let Some((_, item)) = hit_at(x, y) {
                context_menu(hwnd, item);
            }
        }
        WM_KEYDOWN if wparam.0 == VK_ESCAPE.0 as usize => close(),
        // Pencere, etkinlik değişimi sürerken yok edilmesin diye kapatma sıraya konur.
        WM_ACTIVATE if (wparam.0 & 0xffff) as u32 == WA_INACTIVE && !is_busy() => {
            let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        WM_CLOSE => {
            if !is_busy() {
                close();
            }
        }
        _ => return DefWindowProcW(hwnd, message, wparam, lparam),
    }
    LRESULT(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(id: usize) -> HWND {
        HWND(std::ptr::without_provenance_mut(id))
    }

    #[test]
    fn list_closes_when_a_menu_left_focus_elsewhere() {
        let (list, other) = (window(1), window(2));
        assert_eq!(after_modal(list, other, false), AfterModal::Close);
        assert_eq!(after_modal(list, other, true), AfterModal::Close);
        assert_eq!(after_modal(list, list, true), AfterModal::Reload);
        assert_eq!(after_modal(list, list, false), AfterModal::Keep);
    }
}
