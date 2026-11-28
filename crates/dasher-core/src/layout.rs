//! Açılır listenin ölçüleri: üstte ve altta ince boşluk, arada kayan satırlar.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Row(usize),
    None,
}

#[derive(Debug, Clone, Copy)]
pub struct ListLayout {
    pub rows: usize,
    pub row_h: i32,
    /// İlk satırın üstündeki ve son satırın altındaki boşluk.
    pub pad: i32,
    pub view_h: i32,
    pub scroll: i32,
}

/// Boş listede bilgi yazısı için de bir satırlık yer ayrılır.
pub fn desired_height(rows: usize, row_h: i32, pad: i32) -> i32 {
    rows.max(1) as i32 * row_h + 2 * pad
}

impl ListLayout {
    /// Satırların göründüğü bölümün yüksekliği.
    pub fn rows_height(&self) -> i32 {
        (self.view_h - 2 * self.pad).max(0)
    }

    pub fn hit(&self, width: i32, x: i32, y: i32) -> Hit {
        if x < 0 || x >= width || y < self.pad || y >= self.view_h - self.pad {
            return Hit::None;
        }
        let row = ((y - self.pad + self.scroll) / self.row_h) as usize;
        if row < self.rows {
            Hit::Row(row)
        } else {
            Hit::None
        }
    }

    /// Artı değer aşağıdaki satırlara kaydırır.
    pub fn scroll_by(&mut self, delta: i32) {
        let longest = (self.rows as i32 * self.row_h - self.rows_height()).max(0);
        self.scroll = self.scroll.saturating_add(delta).clamp(0, longest);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(rows: usize, view_h: i32) -> ListLayout {
        ListLayout { rows, row_h: 40, pad: 4, view_h, scroll: 0 }
    }

    #[test]
    fn height_is_rows_plus_padding() {
        assert_eq!(desired_height(0, 40, 4), 48);
        assert_eq!(desired_height(3, 40, 4), 128);
    }

    #[test]
    fn hit_rows_between_the_paddings() {
        let l = list(3, 128);
        assert_eq!(l.hit(300, 10, 3), Hit::None);
        assert_eq!(l.hit(300, 10, 4), Hit::Row(0));
        assert_eq!(l.hit(300, 10, 45), Hit::Row(1));
        assert_eq!(l.hit(300, 299, 123), Hit::Row(2));
        assert_eq!(l.hit(300, 10, 124), Hit::None);
        assert_eq!(l.hit(300, -1, 40), Hit::None);
        assert_eq!(l.hit(300, 300, 40), Hit::None);
    }

    #[test]
    fn empty_placeholder_row_is_not_clickable() {
        assert_eq!(list(0, 48).hit(300, 10, 20), Hit::None);
    }

    #[test]
    fn scroll_is_clamped_and_shifts_hits() {
        let mut l = list(30, 408);
        l.scroll_by(100_000);
        assert_eq!(l.scroll, 30 * 40 - 400);
        assert_eq!(l.hit(300, 10, 403), Hit::Row(29));
        l.scroll_by(-100_000);
        assert_eq!(l.scroll, 0);
    }

    #[test]
    fn short_list_does_not_scroll() {
        let mut l = list(2, 88);
        l.scroll_by(40);
        assert_eq!(l.scroll, 0);
    }
}
