//! Unread count on the tray icon: drawn onto the icon on Windows and Linux
//! (macOS uses a monochrome template image there and has the Dock badge), and
//! added to the tooltip everywhere. Driven by the frontend, which already
//! tracks the count for the Dock badge.

use std::sync::Mutex;
use tauri::image::Image;
use tauri::{AppHandle, Manager};

pub(crate) const TRAY_ID: &str = "comail-tray";

/// The plain tray icon and what the tray shows now, so repeated updates with
/// the same count don't rebuild the icon.
#[derive(Default)]
pub(crate) struct TrayBadge {
    base: Mutex<Option<Image<'static>>>,
    shown: Mutex<Option<(u32, String)>>,
}

impl TrayBadge {
    // macOS keeps its template icon plain (count in the tooltip only).
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub(crate) fn set_base(&self, icon: Image<'static>) {
        *self.base.lock().unwrap() = Some(icon);
    }
}

/// Show `count` unread on the tray (0 restores the plain icon) with `tooltip`.
pub(crate) fn update(app: &AppHandle, count: u32, tooltip: String) {
    let state = app.state::<TrayBadge>();
    {
        let mut shown = state.shown.lock().unwrap();
        if shown.as_ref() == Some(&(count, tooltip.clone())) {
            return;
        }
        *shown = Some((count, tooltip.clone()));
    }
    let Some(tray) = app.tray_by_id(TRAY_ID) else {
        return;
    };
    let _ = tray.set_tooltip(Some(&tooltip));
    if cfg!(target_os = "macos") {
        return;
    }
    let Some(base) = state.base.lock().unwrap().clone() else {
        return;
    };
    let icon = if count == 0 {
        base
    } else {
        let rgba = draw_badge(base.rgba(), base.width(), base.height(), &label(count));
        Image::new_owned(rgba, base.width(), base.height())
    };
    if let Err(e) = tray.set_icon(Some(icon)) {
        tracing::warn!("tray badge: {e}");
    }
}

/// The text on the badge, capped at "99+".
pub(crate) fn label(count: u32) -> String {
    if count > 99 {
        "99+".into()
    } else {
        count.to_string()
    }
}

/// 5x7 bitmap glyphs (one row per byte, low 5 bits, MSB on the left).
fn glyph(c: char) -> [u8; 7] {
    match c {
        '0' => [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
        '1' => [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
        '2' => [0x0E, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1F],
        '3' => [0x1F, 0x02, 0x04, 0x02, 0x01, 0x11, 0x0E],
        '4' => [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
        '5' => [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
        '6' => [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E],
        '7' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        '8' => [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
        '9' => [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C],
        '+' => [0x00, 0x04, 0x04, 0x1F, 0x04, 0x04, 0x00],
        _ => [0; 7],
    }
}

const BADGE_RGB: [u8; 3] = [0xE5, 0x48, 0x4D];

/// A red pill with `text` in white over the bottom-right of an RGBA icon,
/// with a transparent ring cut around it so it reads against any icon.
/// Sized relative to the icon, so it works for any source resolution.
pub(crate) fn draw_badge(rgba: &[u8], width: u32, height: u32, text: &str) -> Vec<u8> {
    let mut out = rgba.to_vec();
    let size = width.min(height) as f32;
    let chars: Vec<char> = text.chars().collect();
    let n = chars.len().max(1) as f32;

    // Pill height; glyphs scaled to whole pixels so they stay crisp, as large
    // as the pill allows (they shrink until the text fits the icon's width).
    let pill_h = (size * 0.62).round().max(8.0);
    let mut scale = ((pill_h * 0.72) / 7.0).floor().max(1.0);
    let text_w = |s: f32| (n * 5.0 + (n - 1.0)) * s;
    let pill_w = |s: f32| (text_w(s) + pill_h * 0.5).max(pill_h);
    while scale > 1.0 && pill_w(scale) > width as f32 {
        scale -= 1.0;
    }
    let pw = pill_w(scale).min(width as f32);
    let r = pill_h / 2.0;
    let ring = (size / 16.0).max(1.0);
    // Bottom-right corner of the icon.
    let left = width as f32 - pw;
    let top = height as f32 - pill_h;
    let (cy, x1, x2) = (top + r, left + r, left + pw - r);

    let blend = |px: &mut [u8], rgb: [u8; 3], a: f32| {
        let da = px[3] as f32 / 255.0;
        let oa = a + da * (1.0 - a);
        if oa <= 0.0 {
            px.copy_from_slice(&[0, 0, 0, 0]);
            return;
        }
        for i in 0..3 {
            let c = (rgb[i] as f32 * a + px[i] as f32 * da * (1.0 - a)) / oa;
            px[i] = c.round().clamp(0.0, 255.0) as u8;
        }
        px[3] = (oa * 255.0).round() as u8;
    };

    let x_from = (left - ring).floor().max(0.0) as u32;
    let y_from = (top - ring).floor().max(0.0) as u32;
    for y in y_from..height {
        for x in x_from..width {
            let (px_x, px_y) = (x as f32 + 0.5, y as f32 + 0.5);
            let dx = if px_x < x1 {
                x1 - px_x
            } else if px_x > x2 {
                px_x - x2
            } else {
                0.0
            };
            let d = (dx * dx + (px_y - cy) * (px_y - cy)).sqrt();
            let i = ((y * width + x) * 4) as usize;
            let px = &mut out[i..i + 4];
            // Cut the ring: fade the icon out just around the pill.
            let cut = (r + ring - d + 0.5).clamp(0.0, 1.0);
            px[3] = (px[3] as f32 * (1.0 - cut)).round() as u8;
            let fill = (r - d + 0.5).clamp(0.0, 1.0);
            if fill > 0.0 {
                blend(px, BADGE_RGB, fill);
            }
        }
    }

    // Text, centered in the pill.
    let tx = left + (pw - text_w(scale)) / 2.0;
    let ty = top + (pill_h - 7.0 * scale) / 2.0;
    let s = scale as i64;
    for (ci, c) in chars.iter().enumerate() {
        let rows = glyph(*c);
        let gx = (tx + ci as f32 * 6.0 * scale).round() as i64;
        for (row, bits) in rows.iter().enumerate() {
            for col in 0..5 {
                if bits & (0x10 >> col) == 0 {
                    continue;
                }
                for sy in 0..s {
                    for sx in 0..s {
                        let x = gx + col as i64 * s + sx;
                        let y = ty.round() as i64 + row as i64 * s + sy;
                        if x < 0 || y < 0 || x >= width as i64 || y >= height as i64 {
                            continue;
                        }
                        let i = ((y as u32 * width + x as u32) * 4) as usize;
                        out[i..i + 4].copy_from_slice(&[255, 255, 255, 255]);
                    }
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn label_caps_at_99_plus() {
        assert_eq!(label(1), "1");
        assert_eq!(label(99), "99");
        assert_eq!(label(100), "99+");
        assert_eq!(label(12_345), "99+");
    }

    fn pixel(rgba: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * width + x) * 4) as usize;
        rgba[i..i + 4].try_into().unwrap()
    }

    #[test]
    fn badge_goes_bottom_right_and_keeps_the_rest() {
        for size in [16u32, 32, 256] {
            let icon = vec![10u8; (size * size * 4) as usize];
            for text in ["7", "42", "99+"] {
                let out = draw_badge(&icon, size, size, text);
                assert_eq!(out.len(), icon.len());
                // Top-left stays the icon; the pill covers the bottom-right.
                assert_eq!(pixel(&out, size, 0, 0), [10, 10, 10, 10]);
                // The middle of the pill's right end (pill height ~62%).
                let at = size - 1 - (size as f32 * 0.31) as u32;
                let inside = pixel(&out, size, at, at);
                assert_eq!(inside[3], 255, "{size}px {text}: pill is opaque");
                // A pixel of the red fill, between the glyphs and the edge.
                assert!(
                    out.chunks(4).any(|p| p == [0xE5, 0x48, 0x4D, 255]),
                    "{size}px {text}: red fill"
                );
                // Some white text pixels were drawn.
                assert!(
                    out.chunks(4).any(|p| p == [255, 255, 255, 255]),
                    "{size}px {text}"
                );
            }
        }
    }
}
