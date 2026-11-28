//! Düğme görseli için sabit oranlı kırpma alanı (görsel piksel koordinatlarında).

use serde::{Deserialize, Serialize};

/// İlk görselin oranı; düğme her zaman bu oranda yatay görünür.
pub const RATIO: f64 = 734.0 / 314.0;
pub const MIN_WIDTH: f64 = 94.0;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Crop {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grab {
    Move,
    Corner(Corner),
    Nothing,
}

fn widest(image_w: f64, image_h: f64, ratio: f64) -> f64 {
    image_w.min(image_h * ratio)
}

impl Crop {
    /// Sol üstü ve genişliği verilen, görsele sığdırılmış alan.
    fn fitted(x: f64, y: f64, w: f64, image_w: f64, image_h: f64, ratio: f64) -> Crop {
        let most = widest(image_w, image_h, ratio);
        let w = w.clamp(MIN_WIDTH.min(most), most);
        let h = w / ratio;
        Crop {
            x: x.min(image_w - w).max(0.0),
            y: y.min(image_h - h).max(0.0),
            w,
            h,
        }
    }

    /// Ortalanmış en büyük alan.
    pub fn largest(image_w: f64, image_h: f64) -> Crop {
        Self::largest_at(image_w, image_h, RATIO)
    }

    pub fn largest_at(image_w: f64, image_h: f64, ratio: f64) -> Crop {
        let w = widest(image_w, image_h, ratio);
        Crop::fitted(
            (image_w - w) / 2.0,
            (image_h - w / ratio) / 2.0,
            w,
            image_w,
            image_h,
            ratio,
        )
    }

    /// Kayıtlı değeri bu görsele uydurur.
    pub fn clamped(self, image_w: f64, image_h: f64) -> Crop {
        Self::clamped_at(self, image_w, image_h, RATIO)
    }

    pub fn clamped_at(self, image_w: f64, image_h: f64, ratio: f64) -> Crop {
        if ![self.x, self.y, self.w].iter().all(|v| v.is_finite()) {
            return Crop::largest_at(image_w, image_h, ratio);
        }
        Crop::fitted(self.x, self.y, self.w, image_w, image_h, ratio)
    }

    pub fn with_ratio(self, image_w: f64, image_h: f64, ratio: f64) -> Crop {
        let width = self.w.min(self.h * ratio).clamp(
            MIN_WIDTH.min(widest(image_w, image_h, ratio)),
            widest(image_w, image_h, ratio),
        );
        Self::fitted(
            self.x + (self.w - width) / 2.0,
            self.y + (self.h - width / ratio) / 2.0,
            width,
            image_w,
            image_h,
            ratio,
        )
    }

    pub fn moved(self, dx: f64, dy: f64, image_w: f64, image_h: f64) -> Crop {
        let ratio = self.w / self.h;
        Crop::fitted(self.x + dx, self.y + dy, self.w, image_w, image_h, ratio)
    }

    /// `corner` köşesi (`px`, `py`) noktasına çekilir; karşı köşe yerinde kalır.
    pub fn resized(self, corner: Corner, px: f64, py: f64, image_w: f64, image_h: f64) -> Crop {
        let ratio = self.w / self.h;
        let right = matches!(corner, Corner::TopRight | Corner::BottomRight);
        let bottom = matches!(corner, Corner::BottomLeft | Corner::BottomRight);
        let anchor_x = if right { self.x } else { self.x + self.w };
        let anchor_y = if bottom { self.y } else { self.y + self.h };
        let along_x = if right { px - anchor_x } else { anchor_x - px };
        let along_y = if bottom { py - anchor_y } else { anchor_y - py };
        let room_x = if right { image_w - anchor_x } else { anchor_x };
        let room_y = if bottom { image_h - anchor_y } else { anchor_y };
        let limit = room_x.min(room_y * ratio).max(0.0);
        let least = MIN_WIDTH.min(widest(image_w, image_h, ratio)).min(limit);
        let w = along_x.max(along_y * ratio).clamp(least, limit);
        let h = w / ratio;
        Crop {
            x: if right { anchor_x } else { anchor_x - w },
            y: if bottom { anchor_y } else { anchor_y - h },
            w,
            h,
        }
    }

    /// Oranı değiştirebilen köşe tutamacı. Karşı köşe yerinde kalır.
    pub fn resized_freely(
        self,
        corner: Corner,
        point: (f64, f64),
        image: (f64, f64),
        ratios: std::ops::RangeInclusive<f64>,
    ) -> Crop {
        let right = matches!(corner, Corner::TopRight | Corner::BottomRight);
        let bottom = matches!(corner, Corner::BottomLeft | Corner::BottomRight);
        let anchor_x = if right { self.x } else { self.x + self.w };
        let anchor_y = if bottom { self.y } else { self.y + self.h };
        let direction_x = if right { 1.0 } else { -1.0 };
        let direction_y = if bottom { 1.0 } else { -1.0 };
        let room_w = if right { image.0 - anchor_x } else { anchor_x };
        let room_h = if bottom { image.1 - anchor_y } else { anchor_y };
        let max_w = room_w.min(room_h * ratios.end());
        let min_w = MIN_WIDTH.min(max_w);
        let width = ((point.0 - anchor_x) * direction_x).clamp(min_w, max_w);
        let min_h = (width / ratios.end()).min(room_h);
        let max_h = (width / ratios.start()).min(room_h).max(min_h);
        let height = ((point.1 - anchor_y) * direction_y).clamp(min_h, max_h);
        Crop {
            x: if right { anchor_x } else { anchor_x - width },
            y: if bottom { anchor_y } else { anchor_y - height },
            w: width,
            h: height,
        }
    }

    /// Merkezi koruyarak büyütür (`factor` > 1) veya küçültür.
    pub fn zoomed(self, factor: f64, image_w: f64, image_h: f64) -> Crop {
        let ratio = self.w / self.h;
        let most = widest(image_w, image_h, ratio);
        let w = (self.w * factor).clamp(MIN_WIDTH.min(most), most);
        let (cx, cy) = (self.x + self.w / 2.0, self.y + self.h / 2.0);
        Crop::fitted(cx - w / 2.0, cy - w / ratio / 2.0, w, image_w, image_h, ratio)
    }

    /// Tam sayı piksel dikdörtgeni (x, y, genişlik, yükseklik).
    pub fn pixels(self, image_w: u32, image_h: u32) -> (u32, u32, u32, u32) {
        let w = (self.w.round() as u32).clamp(1, image_w.max(1));
        let h = (self.h.round() as u32).clamp(1, image_h.max(1));
        let x = (self.x.round().max(0.0) as u32).min(image_w.saturating_sub(w));
        let y = (self.y.round().max(0.0) as u32).min(image_h.saturating_sub(h));
        (x, y, w, h)
    }

    /// Ekrandaki alanın neresinden tutulduğu; `reach` köşe tutamacının yarıçapı.
    pub fn grab(self, px: f64, py: f64, reach: f64) -> Grab {
        let corners = [
            (Corner::TopLeft, self.x, self.y),
            (Corner::TopRight, self.x + self.w, self.y),
            (Corner::BottomLeft, self.x, self.y + self.h),
            (Corner::BottomRight, self.x + self.w, self.y + self.h),
        ];
        for (corner, x, y) in corners {
            if (px - x).abs() <= reach && (py - y).abs() <= reach {
                return Grab::Corner(corner);
            }
        }
        if px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h {
            Grab::Move
        } else {
            Grab::Nothing
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(c: Crop, w: f64, h: f64) {
        assert!((c.w / c.h - RATIO).abs() < 1e-9, "oran: {c:?}");
        assert!(c.x >= -1e-9 && c.y >= -1e-9, "disarida: {c:?}");
        assert!(c.x + c.w <= w + 1e-9 && c.y + c.h <= h + 1e-9, "disarida: {c:?}");
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6
    }

    #[test]
    fn largest_crop_is_centered_in_tall_and_wide_images() {
        let tall = Crop::largest(1000.0, 1000.0);
        check(tall, 1000.0, 1000.0);
        assert!(close(tall.w, 1000.0) && close(tall.x, 0.0) && close(tall.y, (1000.0 - tall.h) / 2.0));
        let wide = Crop::largest(4000.0, 314.0);
        check(wide, 4000.0, 314.0);
        assert!(close(wide.h, 314.0) && close(wide.w, 734.0) && close(wide.x, (4000.0 - 734.0) / 2.0));
    }

    #[test]
    fn moving_stays_inside_the_image() {
        let c = Crop::largest(1000.0, 1000.0).zoomed(0.5, 1000.0, 1000.0);
        let top_left = c.moved(-5000.0, -5000.0, 1000.0, 1000.0);
        assert!(close(top_left.x, 0.0) && close(top_left.y, 0.0) && close(top_left.w, c.w));
        let bottom_right = c.moved(5000.0, 5000.0, 1000.0, 1000.0);
        assert!(close(bottom_right.x + c.w, 1000.0) && close(bottom_right.y + c.h, 1000.0));
        let nudged = c.moved(10.0, -7.0, 1000.0, 1000.0);
        assert!(close(nudged.x, c.x + 10.0) && close(nudged.y, c.y - 7.0));
    }

    #[test]
    fn dragging_a_corner_keeps_the_opposite_corner() {
        let c = Crop {
            x: 100.0,
            y: 100.0,
            w: 734.0,
            h: 314.0,
        };
        let smaller = c.resized(Corner::BottomRight, 467.0, 150.0, 2000.0, 2000.0);
        check(smaller, 2000.0, 2000.0);
        assert!(close(smaller.x, 100.0) && close(smaller.y, 100.0) && close(smaller.w, 367.0));
        let other = c.resized(Corner::TopLeft, 467.0, 400.0, 2000.0, 2000.0);
        check(other, 2000.0, 2000.0);
        assert!(close(other.x + other.w, 834.0) && close(other.y + other.h, 414.0) && close(other.w, 367.0));
    }

    #[test]
    fn resizing_is_limited_by_the_image_and_a_minimum() {
        let c = Crop {
            x: 100.0,
            y: 100.0,
            w: 734.0,
            h: 314.0,
        };
        for corner in [
            Corner::TopLeft,
            Corner::TopRight,
            Corner::BottomLeft,
            Corner::BottomRight,
        ] {
            for (px, py) in [
                (-9000.0, -9000.0),
                (9000.0, 9000.0),
                (-9000.0, 9000.0),
                (9000.0, -9000.0),
            ] {
                check(c.resized(corner, px, py, 1000.0, 600.0), 1000.0, 600.0);
            }
        }
        let tiny = c.resized(Corner::BottomRight, 100.0, 100.0, 1000.0, 600.0);
        assert!(close(tiny.w, MIN_WIDTH));
    }

    #[test]
    fn zoom_keeps_the_center_and_the_limits() {
        let c = Crop::largest(2000.0, 2000.0).zoomed(0.5, 2000.0, 2000.0);
        assert!(close(c.w, 1000.0) && close(c.x + c.w / 2.0, 1000.0) && close(c.y + c.h / 2.0, 1000.0));
        let most = c.zoomed(100.0, 2000.0, 2000.0);
        check(most, 2000.0, 2000.0);
        assert!(close(most.w, 2000.0));
        assert!(close(c.zoomed(0.0001, 2000.0, 2000.0).w, MIN_WIDTH));
    }

    #[test]
    fn images_smaller_than_the_minimum_still_work() {
        let c = Crop::largest(20.0, 20.0).zoomed(0.1, 20.0, 20.0);
        check(c, 20.0, 20.0);
        assert!(close(c.w, 20.0));
    }

    #[test]
    fn saved_crop_is_fitted_to_the_image() {
        let c = Crop {
            x: 900.0,
            y: -50.0,
            w: 5000.0,
            h: 3.0,
        }
        .clamped(1000.0, 600.0);
        check(c, 1000.0, 600.0);
    }

    #[test]
    fn pixel_rect_is_inside_and_not_empty() {
        assert_eq!(
            Crop {
                x: 0.4,
                y: 10.6,
                w: 734.0,
                h: 314.0
            }
            .pixels(734, 400),
            (0, 11, 734, 314)
        );
        let (x, y, w, h) = Crop {
            x: 0.9,
            y: 0.9,
            w: 0.1,
            h: 0.04,
        }
        .pixels(1, 1);
        assert_eq!((x, y, w, h), (0, 0, 1, 1));
    }

    #[test]
    fn grab_finds_corners_then_body() {
        let c = Crop {
            x: 10.0,
            y: 20.0,
            w: 200.0,
            h: 80.0,
        };
        assert_eq!(c.grab(12.0, 22.0, 8.0), Grab::Corner(Corner::TopLeft));
        assert_eq!(c.grab(214.0, 17.0, 8.0), Grab::Corner(Corner::TopRight));
        assert_eq!(c.grab(8.0, 103.0, 8.0), Grab::Corner(Corner::BottomLeft));
        assert_eq!(c.grab(205.0, 95.0, 8.0), Grab::Corner(Corner::BottomRight));
        assert_eq!(c.grab(100.0, 60.0, 8.0), Grab::Move);
        assert_eq!(c.grab(300.0, 60.0, 8.0), Grab::Nothing);
    }
}
