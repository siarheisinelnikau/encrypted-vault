//! Production GDI composition for the vault intake, bolt and handoff.

use super::{SPLASH_DURATION, Splash, Ui, wide};
use std::{mem::size_of, sync::OnceLock, time::Instant};
use windows_sys::Win32::{
    Foundation::{POINT, RECT},
    Graphics::Gdi::*,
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

pub(super) fn paint(ui: &Ui, dc: HDC, client: RECT, playback: Splash) -> bool {
    let width = client.right;
    let height = client.bottom;
    if width <= 0 || height <= 0 {
        return false;
    }

    let ms = playback.time(Instant::now()).as_secs_f32() * 1000.0;
    let fade = ease(ms, 1750.0, SPLASH_DURATION.as_millis() as f32);
    let Some(scene) = Buffer::new(dc, width, height) else {
        draw_scene(ui, dc, client, ms);
        return true;
    };
    draw_scene(ui, scene.dc, client, ms);

    // Stage both layers offscreen, so the real workspace replaces the scene in a single paint.
    let workspace = if fade > 0.0 {
        Buffer::new(dc, width, height).filter(|workspace| {
            ui.draw_workspace_background(workspace.dc, client, playback.target_page(ui.page));
            // SAFETY: both bitmaps are live and selected into distinct memory device contexts.
            (unsafe {
                GdiAlphaBlend(
                    workspace.dc,
                    0,
                    0,
                    width,
                    height,
                    scene.dc,
                    0,
                    0,
                    width,
                    height,
                    BLENDFUNCTION {
                        BlendOp: AC_SRC_OVER as u8,
                        BlendFlags: 0,
                        SourceConstantAlpha: ((1.0 - fade) * 255.0).round() as u8,
                        AlphaFormat: 0,
                    },
                )
            }) != 0
        })
    } else {
        None
    };

    let frame = workspace.as_ref().unwrap_or(&scene);
    // SAFETY: the back buffer remains selected and alive until this copy returns.
    (unsafe { BitBlt(dc, 0, 0, width, height, frame.dc, 0, 0, SRCCOPY) }) != 0
}

struct Buffer {
    dc: HDC,
    bitmap: HBITMAP,
    original: HGDIOBJ,
}

impl Buffer {
    fn new(reference: HDC, width: i32, height: i32) -> Option<Self> {
        // SAFETY: own each allocation and immediately release resources if either one fails.
        unsafe {
            let dc = CreateCompatibleDC(reference);
            if dc.is_null() {
                return None;
            }
            let bitmap = CreateCompatibleBitmap(reference, width, height);
            if bitmap.is_null() {
                DeleteDC(dc);
                return None;
            }
            let original = SelectObject(dc, bitmap);
            if original.is_null() {
                DeleteObject(bitmap);
                DeleteDC(dc);
                return None;
            }
            Some(Self {
                dc,
                bitmap,
                original,
            })
        }
    }
}

impl Drop for Buffer {
    fn drop(&mut self) {
        // SAFETY: release the bitmap after deselecting it from the owned memory DC.
        unsafe {
            SelectObject(self.dc, self.original);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}

fn draw_scene(ui: &Ui, dc: HDC, client: RECT, ms: f32) {
    // Crop from the centre, so the facade reaches all four client edges without distortion.
    let scale = (client.right as f32 / WIDTH).max(client.bottom as f32 / HEIGHT);
    let canvas = Canvas {
        dc,
        left: ((client.right as f32 - WIDTH * scale) * 0.5).round() as i32,
        top: ((client.bottom as f32 - HEIGHT * scale) * 0.5).round() as i32,
        scale,
    };
    canvas.panel(0.0, 0.0, WIDTH, HEIGHT, STEEL_DARK);
    canvas.bitmap(0.0, 0.0, WIDTH, HEIGHT, chamber());
    draw_intake(
        &canvas,
        ms,
        client.right as f32 / scale,
        client.bottom as f32 / scale,
    );
    draw_doors(&canvas, ms);

    if ms < 1750.0 {
        // A one-pixel shadow keeps the hint readable on the steel at either aspect ratio.
        let hint = RECT {
            left: ui.scale(16),
            top: client.bottom - ui.scale(28),
            right: client.right - ui.scale(16),
            bottom: client.bottom - ui.scale(8),
        };
        let shadow = RECT {
            top: hint.top + 1,
            right: hint.right + 1,
            bottom: hint.bottom + 1,
            ..hint
        };
        let text = ui.t("splash_skip");
        // SAFETY: this paint owns the memory DC and the main window owns the font.
        unsafe {
            label(dc, shadow, ui.small_font, STEEL_DARK, text);
            label(dc, hint, ui.small_font, rgb(221, 231, 240), text);
        }
    }
}

fn draw_intake(canvas: &Canvas, ms: f32, visible_width: f32, visible_height: f32) {
    // Keep the starting sheets inside the crop, including on narrow or maximized windows.
    let spread = (visible_width * 0.5 - 103.0).clamp(0.0, 307.0);
    let floor = (HEIGHT + visible_height) * 0.5;
    // Each sheet starts fully visible, sweeps upward, then shrinks and darkens into the chamber.
    for (x, y, tilt, start, end) in [
        (
            450.0 - spread,
            428.0_f32.min(floor - 142.0),
            -0.22,
            35.0,
            625.0,
        ),
        (
            450.0 + spread,
            438.0_f32.min(floor - 142.0),
            0.22,
            175.0,
            835.0,
        ),
        (450.0, 501.0_f32.min(floor - 108.0), -0.05, 380.0, 1050.0),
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
            DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX | DT_RIGHT,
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
