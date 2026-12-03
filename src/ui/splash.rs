//! Production GDI composition for the vault intake, bolt and handoff.

use super::{Ui, wide};
use std::{mem::size_of, sync::OnceLock, time::Duration};
use windows_sys::Win32::{
    Foundation::{POINT, RECT},
    Graphics::Gdi::*,
    UI::WindowsAndMessaging::GetClientRect,
};
use zune_jpeg::{
    JpegDecoder,
    zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions},
};

// Artwork and geometry share the 3:2 coordinate space of the chamber plate.
const WIDTH: f32 = 900.0;
const HEIGHT: f32 = 600.0;
const STEEL_DARK: u32 = rgb(15, 23, 33);
const STEEL_PANEL: u32 = rgb(42, 60, 77);
const STEEL_EDGE: u32 = rgb(88, 112, 134);
const ICE: u32 = rgb(163, 187, 207);
const SEA_GLASS: u32 = rgb(145, 182, 170);

struct Artwork {
    pixels: Vec<u8>,
    width: i32,
    height: i32,
}

fn decode(bytes: &[u8]) -> Option<Artwork> {
    let options = DecoderOptions::default()
        .set_max_width(1024)
        .set_max_height(1024)
        .jpeg_set_out_colorspace(ColorSpace::RGB);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(bytes), options);
    let rgb = decoder.decode().ok()?;
    let info = decoder.info()?;
    let (colors, tail) = rgb.as_chunks::<3>();
    if !tail.is_empty() || colors.len() != usize::from(info.width) * usize::from(info.height) {
        return None;
    }
    Some(Artwork {
        pixels: colors
            .iter()
            .flat_map(|&[r, g, b]| [b, g, r, 255])
            .collect(),
        width: i32::from(info.width),
        height: i32::from(info.height),
    })
}

fn chamber() -> Option<&'static Artwork> {
    static IMAGE: OnceLock<Option<Artwork>> = OnceLock::new();
    IMAGE
        .get_or_init(|| decode(include_bytes!("../../assets/splash-chamber.jpg")))
        .as_ref()
}

fn door_finish() -> Option<&'static Artwork> {
    static IMAGE: OnceLock<Option<Artwork>> = OnceLock::new();
    IMAGE
        .get_or_init(|| decode(include_bytes!("../../assets/splash-doors.jpg")))
        .as_ref()
}

fn ramp(value: f32, from: f32, to: f32) -> f32 {
    ((value - from) / (to - from)).clamp(0.0, 1.0)
}

fn ease(value: f32, from: f32, to: f32) -> f32 {
    let t = ramp(value, from, to);
    t * t * (3.0 - 2.0 * t)
}

const fn rgb(r: u32, g: u32, b: u32) -> u32 {
    r | (g << 8) | (b << 16)
}

pub(super) fn paint_buffered(ui: &mut Ui, dc: HDC) -> bool {
    let mut bounds = RECT::default();
    // SAFETY: all GDI objects belong to this paint call. The selected bitmap is
    // restored before either GDI object is destroyed.
    unsafe {
        GetClientRect(ui.hwnd, &mut bounds);
        if bounds.right <= 0 || bounds.bottom <= 0 {
            return false;
        }
        let memory = CreateCompatibleDC(dc);
        let bitmap = CreateCompatibleBitmap(dc, bounds.right, bounds.bottom);
        let painted = if memory.is_null() || bitmap.is_null() {
            ui.draw_background(dc);
            true
        } else {
            let previous = SelectObject(memory, bitmap);
            ui.draw_background(memory);
            let copied = BitBlt(dc, 0, 0, bounds.right, bounds.bottom, memory, 0, 0, SRCCOPY) != 0;
            SelectObject(memory, previous);
            copied
        };
        if !memory.is_null() {
            DeleteDC(memory);
        }
        if !bitmap.is_null() {
            DeleteObject(bitmap);
        }
        painted
    }
}

pub(super) fn draw(ui: &Ui, dc: HDC, client: RECT, time: Duration) {
    let ms = time.as_secs_f32() * 1000.0;
    let handoff = ease(ms, 1770.0, 2040.0);
    let top = ui.scale(111);
    let width = (client.right - ui.scale(56))
        .min((client.bottom - top - ui.scale(116)) * 3 / 2)
        .max(1);
    let height = (width * 2 / 3).max(1);
    let left = (client.right - width) / 2;
    let frame = RECT {
        left,
        top,
        right: left + width,
        bottom: top + ((1.0 - handoff) * height as f32).round() as i32,
    };

    // SAFETY: the HDC and fonts belong to this UI paint. The clip and selected GDI
    // objects are scoped to this function. The embedded bitmaps are static.
    unsafe {
        let saved = SaveDC(dc);
        if saved != 0 && frame.bottom > top {
            IntersectClipRect(dc, frame.left, frame.top, frame.right, frame.bottom);
            let rising_top = top - (height as f32 * handoff * 0.43) as i32;
            let canvas = Canvas {
                dc,
                left,
                top: rising_top,
                scale: width as f32 / WIDTH,
            };
            canvas.panel(0.0, 0.0, WIDTH, HEIGHT, STEEL_DARK);
            canvas.bitmap(0.0, 0.0, WIDTH, HEIGHT, chamber());
            draw_intake(&canvas, ms);
            draw_doors(&canvas, ms);
        }
        if saved != 0 {
            RestoreDC(dc, saved);
        }
        if ms < 1900.0 {
            label(
                dc,
                RECT {
                    top: frame.bottom + ui.scale(22),
                    bottom: frame.bottom + ui.scale(50),
                    ..frame
                },
                ui.font,
                ui.palette().text,
                ui.t("starting"),
            );
            label(
                dc,
                RECT {
                    top: client.bottom - ui.scale(38),
                    bottom: client.bottom - ui.scale(10),
                    ..frame
                },
                ui.small_font,
                ui.palette().muted,
                ui.t("splash_skip"),
            );
        }
    }
}

fn draw_intake(canvas: &Canvas, ms: f32) {
    // Each sheet starts fully visible, sweeps upward, then shrinks and darkens into the chamber.
    for (x, y, tilt, start, end) in [
        (142.0, 428.0, -0.22, 35.0, 625.0),
        (757.0, 438.0, 0.22, 175.0, 835.0),
        (450.0, 501.0, -0.05, 380.0, 1050.0),
    ] {
        let depth = ease(ms, start, end);
        if depth >= 1.0 {
            continue;
        }
        let x = x + (450.0 - x) * depth;
        let y = y + (250.0 - y) * depth - 55.0 * (std::f32::consts::PI * depth).sin();
        let size = 1.05 - 0.91 * depth;
        let angle = tilt * (1.0 - depth) + 0.18 * (std::f32::consts::PI * depth).sin();
        let (sin, cos) = angle.sin_cos();
        let paper = Paper {
            x,
            y,
            sine: sin * size,
            cosine: cos * size,
        };
        let page = [
            (-68.0, -85.0),
            (33.0, -85.0),
            (68.0, -50.0),
            (68.0, 85.0),
            (-68.0, 85.0),
        ];
        let shadow = page.map(|(u, v)| (u + 5.0, v + 9.0));
        let shade = |from: u32, to: u32| blend(from, to, ramp(depth, 0.38, 1.0));
        canvas.polygon(&paper.place(shadow), rgb(8, 16, 25), rgb(8, 16, 25));
        canvas.polygon(
            &paper.place(page),
            shade(rgb(219, 232, 241), STEEL_DARK),
            shade(ICE, STEEL_DARK),
        );
        canvas.polygon(
            &paper.place([(33.0, -85.0), (68.0, -50.0), (33.0, -50.0)]),
            shade(rgb(135, 162, 184), STEEL_DARK),
            shade(rgb(135, 162, 184), STEEL_DARK),
        );
        for (row, length) in [(-23.0, 91.0), (1.0, 88.0), (23.0, 91.0), (45.0, 57.0)] {
            let ink = shade(rgb(87, 115, 139), STEEL_DARK);
            canvas.polygon(
                &paper.place([
                    (-45.0, row),
                    (-45.0 + length, row),
                    (-45.0 + length, row + 5.0),
                    (-45.0, row + 5.0),
                ]),
                ink,
                ink,
            );
        }
    }
}

struct Paper {
    x: f32,
    y: f32,
    sine: f32,
    cosine: f32,
}

impl Paper {
    fn place<const N: usize>(&self, vertices: [(f32, f32); N]) -> [(f32, f32); N] {
        vertices.map(|(x, y)| {
            (
                self.x + x * self.cosine - y * self.sine,
                self.y + x * self.sine + y * self.cosine,
            )
        })
    }
}

fn draw_doors(canvas: &Canvas, ms: f32) {
    if ms <= 974.0 {
        return;
    }
    let close = ease(ms, 974.0, 1410.0);
    let lock = ease(ms, 1420.0, 1690.0);
    let secured = ramp(ms, 1675.0, 1710.0);
    let dc = canvas.dc;
    // The jamb hides both leaves until they slide into the open chamber.
    let saved = unsafe { SaveDC(dc) };
    if saved == 0 {
        return;
    }
    let aperture = canvas.rect(228.0, 112.0, 672.0, 454.0);
    unsafe {
        IntersectClipRect(
            dc,
            aperture.left,
            aperture.top,
            aperture.right,
            aperture.bottom,
        );
    }
    let seam = 450.0;
    let leaf_width = 232.0;
    let left = seam - leaf_width - 223.0 * (1.0 - close);
    let right = seam + 223.0 * (1.0 - close);
    for (x, inner_edge) in [(left, left + leaf_width - 12.0), (right, right)] {
        canvas.panel(x, 108.0, x + leaf_width, 458.0, STEEL_PANEL);
        canvas.bitmap(x, 108.0, x + leaf_width, 458.0, door_finish());
        canvas.panel(x, 112.0, x + leaf_width, 122.0, STEEL_EDGE);
        canvas.panel(x, 435.0, x + leaf_width, 454.0, STEEL_DARK);
        canvas.panel(inner_edge, 122.0, inner_edge + 12.0, 435.0, STEEL_DARK);
        canvas.panel(inner_edge + 3.0, 126.0, inner_edge + 6.0, 434.0, STEEL_EDGE);
    }

    let cy = 275.0;
    let dial_x = right + 26.0;
    // Both visible bars travel into the jamb when the central dial turns.
    for (hub, direction) in [(left + 107.0, -1.0_f32), (right + 121.0, 1.0)] {
        for y in [cy - 61.0, cy + 61.0] {
            let socket = hub + direction * 92.0;
            canvas.panel(socket - 27.0, y - 11.0, socket + 27.0, y + 11.0, STEEL_DARK);
            let tip = hub + direction * (47.0 + 92.0 * lock);
            canvas.panel(hub.min(tip), y - 6.0, hub.max(tip), y + 7.0, STEEL_EDGE);
            canvas.panel(hub.min(tip), y - 6.0, hub.max(tip), y - 3.0, ICE);
        }
    }

    canvas.disc(dial_x, cy, 63.0, STEEL_DARK, STEEL_EDGE);
    canvas.disc(dial_x, cy, 55.0, STEEL_EDGE, ICE);
    canvas.disc(dial_x, cy, 46.0, STEEL_DARK, STEEL_PANEL);
    for arm in 0..3 {
        let angle = -1.84 + 1.53 * lock + arm as f32 * std::f32::consts::TAU / 3.0;
        let (sin, cos) = angle.sin_cos();
        let spoke = |r: f32, w: f32| (dial_x + cos * r - sin * w, cy + sin * r + cos * w);
        canvas.polygon(
            &[
                spoke(8.0, -8.0),
                spoke(46.0, -6.0),
                spoke(46.0, 6.0),
                spoke(8.0, 8.0),
            ],
            ICE,
            STEEL_EDGE,
        );
    }
    canvas.disc(dial_x, cy, 16.0, STEEL_EDGE, ICE);
    canvas.disc(dial_x, cy, 7.0, blend(ICE, SEA_GLASS, secured), STEEL_DARK);
    canvas.panel(dial_x - 17.0, 367.0, dial_x + 17.0, 376.0, STEEL_DARK);
    canvas.panel(
        dial_x - 13.0,
        369.0,
        dial_x + 13.0,
        374.0,
        blend(STEEL_EDGE, SEA_GLASS, secured),
    );
    unsafe { RestoreDC(dc, saved) };
}

fn blend(from: u32, to: u32, amount: f32) -> u32 {
    let channel = |shift: u32| {
        let a = ((from >> shift) & 255) as f32;
        let b = ((to >> shift) & 255) as f32;
        (a + (b - a) * amount).round() as u32
    };
    rgb(channel(0), channel(8), channel(16))
}

struct Canvas {
    dc: HDC,
    left: i32,
    top: i32,
    scale: f32,
}

impl Canvas {
    fn point(&self, x: f32, y: f32) -> POINT {
        POINT {
            x: self.left + (x * self.scale).round() as i32,
            y: self.top + (y * self.scale).round() as i32,
        }
    }

    fn rect(&self, x1: f32, y1: f32, x2: f32, y2: f32) -> RECT {
        let first = self.point(x1, y1);
        let last = self.point(x2, y2);
        RECT {
            left: first.x,
            top: first.y,
            right: last.x,
            bottom: last.y,
        }
    }

    fn panel(&self, x1: f32, y1: f32, x2: f32, y2: f32, color: u32) {
        unsafe {
            let brush = CreateSolidBrush(color);
            FillRect(self.dc, &self.rect(x1, y1, x2, y2), brush);
            DeleteObject(brush);
        }
    }

    fn bitmap(&self, x1: f32, y1: f32, x2: f32, y2: f32, art: Option<&Artwork>) {
        let Some(art) = art else { return };
        let rect = self.rect(x1, y1, x2, y2);
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: art.width,
                biHeight: -art.height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        unsafe {
            SetStretchBltMode(self.dc, HALFTONE);
            SetBrushOrgEx(self.dc, 0, 0, std::ptr::null_mut());
            StretchDIBits(
                self.dc,
                rect.left,
                rect.top,
                rect.right - rect.left,
                rect.bottom - rect.top,
                0,
                0,
                art.width,
                art.height,
                art.pixels.as_ptr().cast(),
                &info,
                DIB_RGB_COLORS,
                SRCCOPY,
            );
        }
    }

    fn polygon<const N: usize>(&self, vertices: &[(f32, f32); N], color: u32, edge: u32) {
        let points = vertices.map(|(x, y)| self.point(x, y));
        self.shape(color, edge, |dc| unsafe {
            Polygon(dc, points.as_ptr(), points.len() as i32)
        });
    }

    fn disc(&self, x: f32, y: f32, radius: f32, color: u32, edge: u32) {
        let r = self.rect(x - radius, y - radius, x + radius, y + radius);
        self.shape(color, edge, |dc| unsafe {
            Ellipse(dc, r.left, r.top, r.right, r.bottom)
        });
    }

    fn shape(&self, color: u32, edge: u32, draw: impl FnOnce(HDC) -> i32) {
        // SAFETY: the HDC is borrowed for this paint. Restore both objects before deletion.
        unsafe {
            let brush = CreateSolidBrush(color);
            let pen = CreatePen(PS_SOLID, self.scale.round().max(1.0) as i32, edge);
            let previous_brush = SelectObject(self.dc, brush);
            let previous_pen = SelectObject(self.dc, pen);
            draw(self.dc);
            SelectObject(self.dc, previous_pen);
            SelectObject(self.dc, previous_brush);
            DeleteObject(brush);
            DeleteObject(pen);
        }
    }
}

unsafe fn label(dc: HDC, mut bounds: RECT, font: HFONT, color: u32, text: &str) {
    unsafe {
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, color);
        let previous = SelectObject(dc, font);
        DrawTextW(
            dc,
            wide(text).as_ptr(),
            -1,
            &mut bounds,
            DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
        SelectObject(dc, previous);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_vault_layers_decode_to_gdi_pixels() {
        for (art, size) in [(chamber(), (900, 600)), (door_finish(), (300, 450))] {
            let art = art.unwrap();
            assert_eq!((art.width, art.height), size);
            assert_eq!(art.pixels.len(), (art.width * art.height * 4) as usize);
            assert!(art.pixels.iter().step_by(4).any(|&blue| blue > 110));
        }
    }
}
