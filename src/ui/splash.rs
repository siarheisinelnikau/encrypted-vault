//! Composes the startup artwork and moving vault mechanism with CPU GDI.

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

const ARTWORK: &[u8] = include_bytes!("../../assets/splash-vault.jpg");
const STEEL_DARK: u32 = rgb(19, 30, 43);
const STEEL_PANEL: u32 = rgb(28, 42, 58);
const STEEL_EDGE: u32 = rgb(89, 113, 141);
const ICE: u32 = rgb(181, 207, 231);

struct Artwork {
    pixels: Vec<u8>,
    width: i32,
    height: i32,
}

fn artwork() -> Option<&'static Artwork> {
    static IMAGE: OnceLock<Option<Artwork>> = OnceLock::new();
    IMAGE
        .get_or_init(|| {
            let options = DecoderOptions::default()
                .set_max_width(1024)
                .set_max_height(1024)
                .jpeg_set_out_colorspace(ColorSpace::RGB);
            let mut decoder = JpegDecoder::new_with_options(ZCursor::new(ARTWORK), options);
            let rgb = decoder.decode().ok()?;
            let info = decoder.info()?;
            let (colors, tail) = rgb.as_chunks::<3>();
            if !tail.is_empty()
                || colors.len() != usize::from(info.width) * usize::from(info.height)
            {
                return None;
            }
            let pixels = colors
                .iter()
                .flat_map(|&[r, g, b]| [b, g, r, 255])
                .collect();
            Some(Artwork {
                pixels,
                width: i32::from(info.width),
                height: i32::from(info.height),
            })
        })
        .as_ref()
}

#[derive(Clone, Copy)]
struct Pose {
    reveal: f32,
    intake: f32,
    handoff: f32,
    turn: f32,
}

impl Pose {
    fn at(time: Duration) -> Self {
        let ms = time.as_secs_f32() * 1000.0;
        Self {
            reveal: ease(ms, 130.0, 900.0),
            intake: ease(ms, 180.0, 790.0),
            handoff: ease(ms, 970.0, 1320.0),
            turn: ease(ms, 510.0, 925.0),
        }
    }
}

fn ease(value: f32, from: f32, to: f32) -> f32 {
    let t = ((value - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

const fn rgb(r: u32, g: u32, b: u32) -> u32 {
    r | (g << 8) | (b << 16)
}

pub(super) fn paint_buffered(ui: &mut Ui, dc: HDC) {
    let mut bounds = RECT::default();
    // SAFETY: all GDI objects belong to the current paint call. The selected bitmap is
    // restored before either GDI object is destroyed.
    unsafe {
        GetClientRect(ui.hwnd, &mut bounds);
        let memory = CreateCompatibleDC(dc);
        let bitmap = CreateCompatibleBitmap(dc, bounds.right, bounds.bottom);
        if memory.is_null() || bitmap.is_null() {
            ui.draw_background(dc);
        } else {
            let old = SelectObject(memory, bitmap);
            ui.draw_background(memory);
            BitBlt(dc, 0, 0, bounds.right, bounds.bottom, memory, 0, 0, SRCCOPY);
            SelectObject(memory, old);
        }
        if !memory.is_null() {
            DeleteDC(memory);
        }
        if !bitmap.is_null() {
            DeleteObject(bitmap);
        }
    }
}

pub(super) fn draw(ui: &Ui, dc: HDC, client: RECT, time: Duration) {
    let pose = Pose::at(time);
    let top = ui.scale(111);
    let max_height = (client.bottom - top - ui.scale(118)).max(1);
    let width = ((client.right - ui.scale(56)).min(max_height * 4 / 3)).max(1);
    let left = (client.right - width) / 2;
    let right = left + width;
    let height = (width * 3 / 4).max(1);
    let visible_height = (height as f32 * (1.0 - 0.82 * pose.handoff)) as i32;
    let frame = RECT {
        left,
        top,
        right,
        bottom: top + visible_height.max(1),
    };
    let travel = (height as f32 * pose.handoff * 0.33) as i32;
    let plate = RECT {
        top: top - travel,
        bottom: top + height - travel,
        ..frame
    };

    // SAFETY: the HDC and fonts are owned by this UI paint. The clip and selected GDI
    // objects are scoped to this function. The embedded bitmap stays alive for the process.
    unsafe {
        let saved = SaveDC(dc);
        if saved != 0 {
            IntersectClipRect(dc, frame.left, frame.top, frame.right, frame.bottom);
            fill(dc, frame, STEEL_DARK);
            if let Some(art) = artwork() {
                draw_artwork(dc, plate, art);
            }
            draw_seal(ui, dc, plate, pose);
            draw_shutters(ui, dc, frame, pose.reveal);
            RestoreDC(dc, saved);
        }
        let edge_height = ui.scale(3).max(1);
        fill(
            dc,
            RECT {
                top: frame.bottom,
                bottom: frame.bottom + edge_height,
                ..frame
            },
            ui.palette().line,
        );
        let travel = 0.22 + 0.78 * pose.reveal;
        fill(
            dc,
            RECT {
                right: frame.left + ((frame.right - frame.left) as f32 * travel) as i32,
                top: frame.bottom,
                bottom: frame.bottom + edge_height,
                ..frame
            },
            ui.palette().accent,
        );
        let status = RECT {
            top: frame.bottom + ui.scale(24),
            bottom: frame.bottom + ui.scale(52),
            ..frame
        };
        label(dc, status, ui.font, ui.palette().text, ui.t("starting"));
        if ui.motion_enabled() || ui.capture_mode {
            let hint = RECT {
                top: client.bottom - ui.scale(38),
                bottom: client.bottom - ui.scale(10),
                ..frame
            };
            label(
                dc,
                hint,
                ui.small_font,
                ui.palette().muted,
                ui.t("splash_skip"),
            );
        }
    }
}

unsafe fn draw_artwork(dc: HDC, rect: RECT, art: &Artwork) {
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
        SetStretchBltMode(dc, HALFTONE);
        SetBrushOrgEx(dc, 0, 0, std::ptr::null_mut());
        StretchDIBits(
            dc,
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

unsafe fn draw_shutters(ui: &Ui, dc: HDC, frame: RECT, reveal: f32) {
    let width = ((frame.right - frame.left) as f32 * 0.245 * (1.0 - reveal)) as i32;
    if width == 0 {
        return;
    }
    let left = RECT {
        right: frame.left + width,
        ..frame
    };
    let right = RECT {
        left: frame.right - width,
        ..frame
    };
    let rail = ui.scale(3).max(1);
    unsafe {
        fill(dc, left, STEEL_PANEL);
        fill(dc, right, STEEL_PANEL);
        fill(
            dc,
            RECT {
                left: left.right - rail,
                ..left
            },
            STEEL_EDGE,
        );
        fill(
            dc,
            RECT {
                right: right.left + rail,
                ..right
            },
            STEEL_EDGE,
        );
        let middle = frame.top + (frame.bottom - frame.top) * 46 / 100;
        for offset in [-ui.scale(16), 0, ui.scale(16)] {
            let y = middle + offset;
            fill(
                dc,
                RECT {
                    top: y,
                    bottom: y + 1,
                    ..left
                },
                STEEL_EDGE,
            );
            fill(
                dc,
                RECT {
                    top: y,
                    bottom: y + 1,
                    ..right
                },
                STEEL_EDGE,
            );
        }
    }
}

unsafe fn draw_seal(ui: &Ui, dc: HDC, plate: RECT, pose: Pose) {
    let width = plate.right - plate.left;
    let cx = plate.left + width / 2;
    let cy = plate.top + (plate.bottom - plate.top) * 46 / 100;
    let radius = width as f32 * 0.089;
    let turn = -1.65 + pose.turn * 1.14;
    let pen = unsafe { CreatePen(PS_SOLID, ui.scale(2).max(1), ICE) };
    let previous = unsafe { SelectObject(dc, pen) };
    for arm in 0..3 {
        let base = turn + arm as f32 * std::f32::consts::TAU / 3.0;
        let points: [POINT; 12] = std::array::from_fn(|step| {
            let angle = base + step as f32 * 0.074;
            POINT {
                x: cx + (angle.cos() * radius) as i32,
                y: cy + (angle.sin() * radius) as i32,
            }
        });
        unsafe { Polyline(dc, points.as_ptr(), points.len() as i32) };
    }
    unsafe {
        SelectObject(dc, previous);
        DeleteObject(pen);
    }
    let half_width = ui.scale(16);
    let half_height = ui.scale(20);
    // Three files enter the aperture before the tumblers finish settling around them.
    for (layer, origin) in [(2, 92), (1, -92), (0, 0)] {
        let travel = 1.0 - pose.intake;
        let spread = ui.scale((origin as f32 * travel + layer as f32 * 6.0) as i32);
        let approach = ((plate.bottom - plate.top) as f32 * 0.30 * travel) as i32;
        let y = cy + approach - ui.scale(layer * 3);
        unsafe {
            let card = RECT {
                left: cx - half_width + spread,
                top: y - half_height,
                right: cx + half_width + spread,
                bottom: y + half_height,
            };
            fill(
                dc,
                card,
                if layer == 0 || pose.intake < 0.6 {
                    ICE
                } else {
                    STEEL_EDGE
                },
            );
            if layer == 0 || pose.intake < 0.6 {
                for row in [-7, 0, 7] {
                    let y = y + ui.scale(row);
                    fill(
                        dc,
                        RECT {
                            left: card.left + ui.scale(6),
                            top: y,
                            right: card.right - ui.scale(if row == 7 { 12 } else { 6 }),
                            bottom: y + ui.scale(2).max(1),
                        },
                        STEEL_PANEL,
                    );
                }
            }
        }
    }
}

unsafe fn fill(dc: HDC, rect: RECT, color: u32) {
    unsafe {
        let brush = CreateSolidBrush(color);
        FillRect(dc, &rect, brush);
        DeleteObject(brush);
    }
}

unsafe fn label(dc: HDC, mut bounds: RECT, font: HFONT, color: u32, text: &str) {
    unsafe {
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, color);
        SelectObject(dc, font);
        DrawTextW(
            dc,
            wide(text).as_ptr(),
            -1,
            &mut bounds,
            DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_vault_artwork_decodes_to_gdi_pixels() {
        let art = artwork().unwrap();
        assert_eq!((art.width, art.height), (840, 630));
        assert_eq!(art.pixels.len(), (art.width * art.height * 4) as usize);
        assert!(art.pixels.windows(4).any(|pixel| pixel[0] > 170));
    }

    #[test]
    fn reveal_settles_before_the_panel_retracts() {
        let open = Pose::at(Duration::ZERO);
        let reveal = Pose::at(Duration::from_millis(940));
        let handoff = Pose::at(Duration::from_millis(1210));
        assert!(open.reveal < reveal.reveal);
        assert_eq!(reveal.handoff, 0.0);
        assert_eq!(handoff.reveal, reveal.reveal);
        assert!(handoff.handoff > 0.5);
    }
}
