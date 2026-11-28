#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// Düğmedeki görselin (734x314) oranını koruyan genişlik.
pub fn banner_width(height: i32) -> i32 {
    (height * 734 + 157) / 314
}

/// Düğmenin görev çubuğuna göreli x konumu: merkezi, bildirim alanının
/// `center_offset` kadar solunda.
pub fn widget_x(tray_left: i32, width: i32, center_offset: i32) -> i32 {
    (tray_left - center_offset - width / 2).max(0)
}

/// Düğmenin üstünde ortalanmış, yukarı doğru büyüyen ve çalışma alanında kalan liste
/// (ekran koordinatı).
pub fn popup_rect(anchor: Rect, work: Rect, width: i32, desired_height: i32, gap: i32) -> Rect {
    let bottom = anchor.top.min(work.bottom) - gap;
    let top = (bottom - desired_height).max(work.top + gap);
    let centered = (anchor.left + anchor.right - width) / 2;
    let left = centered.min(work.right - gap - width).max(work.left + gap);
    Rect { left, top, right: left + width, bottom }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORK: Rect = Rect { left: 0, top: 0, right: 2560, bottom: 1392 };
    const BUTTON: Rect = Rect { left: 2140, top: 1396, right: 2234, bottom: 1436 };

    #[test]
    fn image_keeps_its_ratio() {
        assert_eq!([40, 50, 60, 80].map(banner_width), [94, 117, 140, 187]);
    }

    #[test]
    fn widget_is_centered_left_of_tray() {
        assert_eq!(widget_x(2307, 94, 120), 2140);
    }

    #[test]
    fn widget_never_leaves_the_taskbar() {
        assert_eq!(widget_x(100, 94, 120), 0);
    }

    #[test]
    fn popup_grows_upward_centered_over_widget() {
        assert_eq!(
            popup_rect(BUTTON, WORK, 660, 200, 8),
            Rect { left: 1857, top: 1184, right: 2517, bottom: 1384 }
        );
    }

    #[test]
    fn tall_list_is_clamped_to_screen() {
        let r = popup_rect(BUTTON, WORK, 660, 5000, 8);
        assert_eq!((r.top, r.bottom), (8, 1384));
    }

    #[test]
    fn popup_stays_on_screen_at_both_edges() {
        let right = Rect { left: 2450, right: 2544, ..BUTTON };
        assert_eq!(popup_rect(right, WORK, 660, 200, 8).right, 2552);
        let left = Rect { left: 8, right: 102, ..BUTTON };
        assert_eq!(popup_rect(left, WORK, 660, 200, 8).left, 8);
    }
}
