//! GDI+ drawing for the startup scene: antialiased shapes, gradients, images and text in
//! logical pixels, on a 32-bit DIB back buffer.

use super::{
    raster::{Iris, Pixels},
    wide,
};
use std::{collections::HashMap, ptr::null_mut};
use windows_sys::Win32::Graphics::{Gdi::*, GdiPlus::*};

/// A GDI+ colour, 0xAARRGGBB.
pub(super) type Color = u32;

pub(super) const WHITE: Color = 0xffff_ffff;
pub(super) const BLACK: Color = 0xff00_0000;
// The GDI+ pixel format of premultiplied ARGB.
const PIXEL_FORMAT_32BPP_PARGB: i32 = 0x000e_200b;

/// Converts a GDI COLORREF (0x00BBGGRR) to an opaque GDI+ colour.
pub(super) const fn opaque(colorref: u32) -> Color {
    0xff00_0000 | ((colorref & 0xff) << 16) | (colorref & 0xff00) | ((colorref >> 16) & 0xff)
}

pub(super) const fn rgb(rgb: u32) -> Color {
    0xff00_0000 | rgb
}

pub(super) fn alpha(color: Color, opacity: f32) -> Color {
    let opacity = ((color >> 24) as f32 * opacity.clamp(0.0, 1.0)).round() as u32;
    (color & 0x00ff_ffff) | (opacity << 24)
}

pub(super) fn mix(from: Color, to: Color, fraction: f32) -> Color {
    let fraction = fraction.clamp(0.0, 1.0);
    [0, 8, 16, 24].into_iter().fold(0, |color, shift| {
        let a = ((from >> shift) & 255) as f32;
        let b = ((to >> shift) & 255) as f32;
        color | (((a + (b - a) * fraction).round() as u32) << shift)
    })
}

/// Multiplies the colour channels by the tint, keeping the colour's alpha.
pub(super) fn multiply(color: Color, tint: Color) -> Color {
    [0, 8, 16]
        .into_iter()
        .fold(color & 0xff00_0000, |result, shift| {
            result | ((((color >> shift) & 255) * ((tint >> shift) & 255) / 255) << shift)
        })
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Area {
    pub(super) x: f32,
    pub(super) y: f32,
    pub(super) w: f32,
    pub(super) h: f32,
}

impl Area {
    pub(super) const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub(super) fn around((x, y): (f32, f32), radius: f32) -> Self {
        Self::new(x - radius, y - radius, radius * 2.0, radius * 2.0)
    }

    pub(super) fn inset(self, by: f32) -> Self {
        Self::new(
            self.x + by,
            self.y + by,
            self.w - 2.0 * by,
            self.h - 2.0 * by,
        )
    }

    fn native(self) -> RectF {
        RectF {
            X: self.x,
            Y: self.y,
            Width: self.w,
            Height: self.h,
        }
    }
}

fn point((x, y): (f32, f32)) -> PointF {
    PointF { X: x, Y: y }
}

/// Keeps GDI+ running for the lifetime of the window thread.
pub(super) struct GdiPlus(usize);

impl GdiPlus {
    pub(super) fn start() -> Option<Self> {
        let mut token = 0;
        let input = GdiplusStartupInput {
            GdiplusVersion: 1,
            ..Default::default()
        };
        // SAFETY: the input and token are valid for the call; no output structure is requested.
        (unsafe { GdiplusStartup(&mut token, &input, null_mut()) } == 0).then_some(Self(token))
    }
}

impl Drop for GdiPlus {
    fn drop(&mut self) {
        // SAFETY: the token came from a successful GdiplusStartup on this thread.
        unsafe { GdiplusShutdown(self.0) };
    }
}

/// A top-down 32-bit DIB selected into its own memory DC.
pub(super) struct Surface {
    dc: HDC,
    bitmap: HBITMAP,
    original: HGDIOBJ,
    pixels: *mut u8,
    pub(super) width: i32,
    pub(super) height: i32,
}

impl Surface {
    pub(super) fn new(width: i32, height: i32) -> Option<Self> {
        if !(1..=8192).contains(&width) || !(1..=8192).contains(&height) {
            return None;
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        // SAFETY: own each allocation and release it at once if a later step fails.
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            if dc.is_null() {
                return None;
            }
            let mut pixels = null_mut();
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut pixels, null_mut(), 0);
            if bitmap.is_null() || pixels.is_null() {
                DeleteDC(dc);
                return None;
            }
            let original = SelectObject(dc, bitmap);
            Some(Self {
                dc,
                bitmap,
                original,
                pixels: pixels.cast(),
                width,
                height,
            })
        }
    }

    pub(super) fn dc(&self) -> HDC {
        self.dc
    }

    /// The pixels as BGRx bytes, top row first.
    pub(super) fn pixels(&self) -> &[u8] {
        // SAFETY: the live DIB owns width * height * 4 bytes; pending GDI drawing is flushed.
        unsafe {
            GdiFlush();
            std::slice::from_raw_parts(self.pixels, (self.width * self.height * 4) as usize)
        }
    }

    pub(super) fn blit(&self, target: HDC) -> bool {
        // SAFETY: the bitmap stays selected into this live memory DC during the copy.
        unsafe {
            GdiFlush();
            BitBlt(
                target,
                0,
                0,
                self.width,
                self.height,
                self.dc,
                0,
                0,
                SRCCOPY,
            ) != 0
        }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        // SAFETY: deselect the bitmap from the owned DC before deleting both.
        unsafe {
            GdiFlush();
            SelectObject(self.dc, self.original);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}

pub(super) struct Gradient(*mut GpBrush);

impl Gradient {
    pub(super) fn linear<const N: usize>(
        from: (f32, f32),
        to: (f32, f32),
        stops: [(f32, Color); N],
    ) -> Option<Self> {
        let mut brush = null_mut();
        // SAFETY: the points and stop arrays outlive the calls; the brush is owned by Self.
        unsafe {
            if GdipCreateLineBrush(
                &point(from),
                &point(to),
                stops[0].1,
                stops[N - 1].1,
                WrapModeTileFlipXY,
                &mut brush,
            ) != 0
            {
                return None;
            }
            let gradient = Self(brush.cast());
            if N > 2 {
                let colors = stops.map(|(_, color)| color);
                let positions = stops.map(|(position, _)| position);
                if GdipSetLinePresetBlend(brush, colors.as_ptr(), positions.as_ptr(), N as i32) != 0
                {
                    return None;
                }
            }
            Some(gradient)
        }
    }
}

impl Drop for Gradient {
    fn drop(&mut self) {
        // SAFETY: this value owns the brush.
        unsafe { GdipDeleteBrush(self.0) };
    }
}

/// The pixels that the canvas draws on, so soft lights can be written into them directly.
#[derive(Clone, Copy)]
struct Target {
    data: *mut u8,
    width: i32,
    height: i32,
    premultiplied: bool,
}

/// An iris in drawing space: a round opening of `radius` around `center` whose inner `clear`
/// share shows `page`, which stands back by `scale` around the centre.
pub(super) struct Opening<'a> {
    pub(super) center: (f32, f32),
    pub(super) radius: f32,
    pub(super) clear: f32,
    pub(super) page: &'a Surface,
    pub(super) scale: f32,
}

pub(super) struct Canvas {
    graphics: *mut GpGraphics,
    target: Target,
    family: *mut GpFontFamily,
    fonts: HashMap<(u32, bool), *mut GpFont>,
    format: *mut GpStringFormat,
    brush: *mut GpSolidFill,
    pen: *mut GpPen,
    path: *mut GpPath,
}

impl Canvas {
    /// Draws on the surface, which must outlive the canvas.
    pub(super) fn open(surface: &Surface) -> Option<Self> {
        let mut canvas = Self {
            graphics: null_mut(),
            target: Target {
                data: surface.pixels,
                width: surface.width,
                height: surface.height,
                premultiplied: false,
            },
            family: null_mut(),
            fonts: HashMap::new(),
            format: null_mut(),
            brush: null_mut(),
            pen: null_mut(),
            path: null_mut(),
        };
        let family = wide("Segoe UI");
        // SAFETY: every object created here is owned by the canvas and released by Drop.
        unsafe {
            if GdipCreateFromHDC(surface.dc, &mut canvas.graphics) != 0 {
                return None;
            }
            GdipCreateFontFamilyFromName(family.as_ptr(), null_mut(), &mut canvas.family);
            if GdipCreateSolidFill(WHITE, &mut canvas.brush) != 0
                || GdipCreatePen1(WHITE, 1.0, UnitPixel, &mut canvas.pen) != 0
                || GdipCreatePath(FillModeWinding, &mut canvas.path) != 0
                || GdipCreateStringFormat(
                    StringFormatFlagsNoWrap | StringFormatFlagsLineLimit,
                    0,
                    &mut canvas.format,
                ) != 0
            {
                return None;
            }
            GdipSetStringFormatTrimming(canvas.format, StringTrimmingEllipsisCharacter);
            GdipSetStringFormatAlign(canvas.format, StringAlignmentCenter);
            GdipSetStringFormatLineAlign(canvas.format, StringAlignmentCenter);
            GdipSetTextRenderingHint(canvas.graphics, TextRenderingHintAntiAliasGridFit);
            quality(canvas.graphics);
        }
        Some(canvas)
    }

    /// Starts a frame in logical pixels that are `scale` device pixels wide.
    pub(super) fn begin(&mut self, scale: f32) {
        // SAFETY: the graphics object is live.
        unsafe {
            GdipResetClip(self.graphics);
            GdipResetWorldTransform(self.graphics);
            GdipScaleWorldTransform(self.graphics, scale, scale, MatrixOrderAppend);
        }
    }

    /// Lets everything drawn so far reach the surface.
    pub(super) fn finish(&self) {
        // SAFETY: the graphics object is live.
        unsafe { GdipFlush(self.graphics, FlushIntentionSync) };
    }

    /// Draws into an offscreen layer and blends it at `opacity`, so overlapping parts fade
    /// together as one picture instead of showing through each other. Only `bounds` is drawn.
    pub(super) fn faded(&mut self, bounds: Area, opacity: f32, draw: impl FnOnce(&mut Self)) {
        if opacity >= 0.999 {
            draw(self);
            return;
        }
        if opacity <= 0.0 {
            return;
        }
        // The layer covers the bounds in device pixels, clipped to the surface.
        let mut corners = [
            point((bounds.x, bounds.y)),
            point((bounds.x + bounds.w, bounds.y)),
            point((bounds.x, bounds.y + bounds.h)),
            point((bounds.x + bounds.w, bounds.y + bounds.h)),
        ];
        // SAFETY: the points are writable for the call.
        unsafe {
            GdipTransformPoints(
                self.graphics,
                CoordinateSpaceDevice,
                CoordinateSpaceWorld,
                corners.as_mut_ptr(),
                4,
            );
        }
        let left = corners
            .iter()
            .map(|p| p.X)
            .fold(f32::MAX, f32::min)
            .floor()
            .max(0.0);
        let top = corners
            .iter()
            .map(|p| p.Y)
            .fold(f32::MAX, f32::min)
            .floor()
            .max(0.0);
        let right = corners.iter().map(|p| p.X).fold(f32::MIN, f32::max).ceil();
        let bottom = corners.iter().map(|p| p.Y).fold(f32::MIN, f32::max).ceil();
        let width = (right.min(self.target.width as f32) - left) as i32;
        let height = (bottom.min(self.target.height as f32) - top) as i32;
        if width <= 0 || height <= 0 {
            return;
        }
        let mut pixels = vec![0u8; (width * height * 4) as usize];
        let (mut bitmap, mut layer, mut transform) = (null_mut(), null_mut(), null_mut());
        // SAFETY: the layer bitmap wraps `pixels`, which outlive it; the bitmap, its graphics
        // and the matrix are released before returning. The canvas draws on the layer only
        // while `draw` runs.
        unsafe {
            if GdipCreateBitmapFromScan0(
                width,
                height,
                width * 4,
                PIXEL_FORMAT_32BPP_PARGB,
                pixels.as_mut_ptr(),
                &mut bitmap,
            ) != 0
            {
                return;
            }
            if GdipGetImageGraphicsContext(bitmap.cast(), &mut layer) != 0 {
                GdipDisposeImage(bitmap.cast());
                return;
            }
            quality(layer);
            if GdipCreateMatrix(&mut transform) == 0 {
                GdipGetWorldTransform(self.graphics, transform);
                GdipSetWorldTransform(layer, transform);
                GdipDeleteMatrix(transform);
            }
            GdipTranslateWorldTransform(layer, -left, -top, MatrixOrderAppend);
            let main = std::mem::replace(&mut self.graphics, layer);
            let target = std::mem::replace(
                &mut self.target,
                Target {
                    data: pixels.as_mut_ptr(),
                    width,
                    height,
                    premultiplied: true,
                },
            );
            draw(self);
            GdipFlush(layer, FlushIntentionSync);
            self.graphics = main;
            self.target = target;
            GdipDeleteGraphics(layer);

            let mut fade = ColorMatrix { m: [0.0; 25] };
            for diagonal in [0, 6, 12, 24] {
                fade.m[diagonal] = 1.0;
            }
            fade.m[18] = opacity;
            let mut attributes = null_mut();
            if GdipCreateImageAttributes(&mut attributes) == 0 {
                GdipSetImageAttributesColorMatrix(
                    attributes,
                    ColorAdjustTypeDefault,
                    1,
                    &fade,
                    null_mut(),
                    ColorMatrixFlagsDefault,
                );
                let mut state = 0;
                GdipSaveGraphics(self.graphics, &mut state);
                GdipResetWorldTransform(self.graphics);
                GdipDrawImageRectRect(
                    self.graphics,
                    bitmap.cast(),
                    left,
                    top,
                    width as f32,
                    height as f32,
                    0.0,
                    0.0,
                    width as f32,
                    height as f32,
                    UnitPixel,
                    attributes,
                    0,
                    null_mut(),
                );
                GdipRestoreGraphics(self.graphics, state);
                GdipDisposeImageAttributes(attributes);
            }
            GdipDisposeImage(bitmap.cast());
        }
    }

    /// Maps points from the current drawing space to target pixels.
    fn to_device<const N: usize>(&self, points: [(f32, f32); N]) -> [(f32, f32); N] {
        let mut native = points.map(point);
        // SAFETY: the points are writable for the call.
        unsafe {
            GdipTransformPoints(
                self.graphics,
                CoordinateSpaceDevice,
                CoordinateSpaceWorld,
                native.as_mut_ptr(),
                N as i32,
            );
        }
        native.map(|p| (p.X, p.Y))
    }

    /// The target pixels, after everything drawn so far has reached them.
    fn pixels(&self) -> Pixels<'_> {
        let Target {
            data,
            width,
            height,
            premultiplied,
        } = self.target;
        // SAFETY: the target owns width * height * 4 bytes for the life of the canvas, and no
        // other reference to them is alive while GDI+ and GDI are flushed and idle.
        unsafe {
            GdipFlush(self.graphics, FlushIntentionSync);
            GdiFlush();
            Pixels {
                data: std::slice::from_raw_parts_mut(data, (width * height * 4) as usize),
                width: width as usize,
                height: height as usize,
                premultiplied,
            }
        }
    }

    /// Covers the target with the backdrop: `window` lit by the lights of `rooms` at the given
    /// strengths, with the iris open onto its page when there is one.
    pub(super) fn backdrop(
        &self,
        rooms: (&[u8], &[u8]),
        window: Color,
        strengths: (f32, f32),
        iris: Option<Opening<'_>>,
    ) {
        let iris = iris.map(|opening| {
            let (center, radius) = (opening.center, opening.radius);
            let [middle, edge] = self.to_device([center, (center.0 + radius, center.1)]);
            Iris {
                center: middle,
                radius: (edge.0 - middle.0).hypot(edge.1 - middle.1),
                clear: opening.clear,
                page: opening.page.pixels(),
                width: opening.page.width as usize,
                height: opening.page.height as usize,
                scale: opening.scale,
            }
        });
        let mut pixels = self.pixels();
        let fits = |data: &[u8]| data.len() == pixels.data.len();
        if fits(rooms.0) && fits(rooms.1) && iris.as_ref().is_none_or(|iris| fits(iris.page)) {
            pixels.backdrop(rooms, window, strengths, iris.as_ref());
        } else {
            pixels.fill(window);
        }
    }

    fn saved(&mut self, setup: impl FnOnce(*mut GpGraphics), draw: impl FnOnce(&mut Self)) {
        let mut state = 0;
        // SAFETY: the saved state is restored on the same graphics object below.
        unsafe {
            if GdipSaveGraphics(self.graphics, &mut state) != 0 {
                return;
            }
        }
        setup(self.graphics);
        draw(self);
        // SAFETY: restores the state saved above.
        unsafe { GdipRestoreGraphics(self.graphics, state) };
    }

    /// Draws with `(x, y)` as the new origin after scaling around `pivot`.
    pub(super) fn transformed(
        &mut self,
        (x, y): (f32, f32),
        (sx, sy): (f32, f32),
        (px, py): (f32, f32),
        draw: impl FnOnce(&mut Self),
    ) {
        self.saved(
            // SAFETY: prepend the local transform to the live world transform.
            |graphics| unsafe {
                GdipTranslateWorldTransform(graphics, x, y, MatrixOrderPrepend);
                GdipScaleWorldTransform(graphics, sx, sy, MatrixOrderPrepend);
                GdipTranslateWorldTransform(graphics, -px, -py, MatrixOrderPrepend);
            },
            draw,
        );
    }

    /// Draws rotated clockwise by `degrees` around the origin.
    pub(super) fn rotated(&mut self, degrees: f32, draw: impl FnOnce(&mut Self)) {
        self.saved(
            // SAFETY: prepend the rotation to the live world transform.
            |graphics| unsafe {
                GdipRotateWorldTransform(graphics, degrees, MatrixOrderPrepend);
            },
            draw,
        );
    }

    /// A radial gradient over the ellipse `area`; stop 0 is at `center`, stop 1 at the edge.
    pub(super) fn radial<const N: usize>(
        &self,
        area: Area,
        center: (f32, f32),
        stops: [(f32, Color); N],
    ) -> Option<Gradient> {
        let mut brush = null_mut();
        // SAFETY: the shared path is reset for this brush; the arrays outlive the calls.
        unsafe {
            GdipResetPath(self.path);
            GdipAddPathEllipse(self.path, area.x, area.y, area.w, area.h);
            if GdipCreatePathGradientFromPath(self.path, &mut brush) != 0 {
                return None;
            }
            let gradient = Gradient(brush.cast());
            // GDI+ orders radial stops from the boundary towards the centre.
            let colors: [Color; N] = std::array::from_fn(|i| stops[N - 1 - i].1);
            let positions: [f32; N] = std::array::from_fn(|i| 1.0 - stops[N - 1 - i].0);
            if GdipSetPathGradientCenterPoint(brush, &point(center)) != 0
                || GdipSetPathGradientPresetBlend(
                    brush,
                    colors.as_ptr(),
                    positions.as_ptr(),
                    N as i32,
                ) != 0
            {
                return None;
            }
            Some(gradient)
        }
    }

    /// A soft round light of `radius` around `center`; stop 0 is at the centre.
    pub(super) fn glow<const N: usize>(
        &self,
        center: (f32, f32),
        radius: f32,
        stops: [(f32, Color); N],
    ) {
        if radius <= 0.0 {
            return;
        }
        let [middle, across, down] = self.to_device([
            center,
            (center.0 + radius, center.1),
            (center.0, center.1 + radius),
        ]);
        let radii = (
            (across.0 - middle.0).hypot(across.1 - middle.1),
            (down.0 - middle.0).hypot(down.1 - middle.1),
        );
        self.pixels().light(middle, radii, &stops);
    }

    pub(super) fn fill_ellipse(&self, area: Area, gradient: &Gradient) {
        // SAFETY: the graphics object and brush are live.
        unsafe { GdipFillEllipse(self.graphics, gradient.0, area.x, area.y, area.w, area.h) };
    }

    pub(super) fn ellipse(&self, area: Area, color: Color) {
        // SAFETY: the canvas owns the solid brush.
        unsafe {
            GdipSetSolidFillColor(self.brush, color);
            GdipFillEllipse(
                self.graphics,
                self.brush.cast(),
                area.x,
                area.y,
                area.w,
                area.h,
            );
        }
    }

    pub(super) fn fill_polygon(&self, points: &[(f32, f32)], gradient: &Gradient) {
        let points: Vec<_> = points.iter().copied().map(point).collect();
        // SAFETY: the points outlive the call.
        unsafe {
            GdipFillPolygon(
                self.graphics,
                gradient.0,
                points.as_ptr(),
                points.len() as i32,
                FillModeWinding,
            );
        }
    }

    pub(super) fn polygon(&self, points: &[(f32, f32)], color: Color) {
        let points: Vec<_> = points.iter().copied().map(point).collect();
        // SAFETY: the points outlive the call; the canvas owns the solid brush.
        unsafe {
            GdipSetSolidFillColor(self.brush, color);
            GdipFillPolygon(
                self.graphics,
                self.brush.cast(),
                points.as_ptr(),
                points.len() as i32,
                FillModeWinding,
            );
        }
    }

    fn rounded_path(&self, area: Area, radius: f32) {
        let d = (radius * 2.0).min(area.w).min(area.h);
        // SAFETY: the canvas owns the shared path.
        unsafe {
            GdipResetPath(self.path);
            if d <= 0.0 {
                GdipAddPathRectangle(self.path, area.x, area.y, area.w, area.h);
                return;
            }
            let right = area.x + area.w - d;
            let bottom = area.y + area.h - d;
            for (x, y, angle) in [
                (area.x, area.y, 180.0),
                (right, area.y, 270.0),
                (right, bottom, 0.0),
                (area.x, bottom, 90.0),
            ] {
                GdipAddPathArc(self.path, x, y, d, d, angle, 90.0);
            }
            GdipClosePathFigure(self.path);
        }
    }

    pub(super) fn fill_rounded(&self, area: Area, radius: f32, gradient: &Gradient) {
        self.rounded_path(area, radius);
        // SAFETY: the shared path was just built.
        unsafe { GdipFillPath(self.graphics, gradient.0, self.path) };
    }

    pub(super) fn rounded(&self, area: Area, radius: f32, color: Color) {
        self.rounded_path(area, radius);
        // SAFETY: the shared path was just built; the canvas owns the solid brush.
        unsafe {
            GdipSetSolidFillColor(self.brush, color);
            GdipFillPath(self.graphics, self.brush.cast(), self.path);
        }
    }

    fn stroke(&self, color: Color, width: f32, round: bool) {
        let cap = if round { LineCapRound } else { LineCapFlat };
        // SAFETY: the canvas owns the pen.
        unsafe {
            GdipSetPenColor(self.pen, color);
            GdipSetPenWidth(self.pen, width);
            GdipSetPenStartCap(self.pen, cap);
            GdipSetPenEndCap(self.pen, cap);
        }
    }

    pub(super) fn line(&self, a: (f32, f32), b: (f32, f32), color: Color, width: f32) {
        self.stroke(color, width, true);
        // SAFETY: the pen was just configured.
        unsafe { GdipDrawLine(self.graphics, self.pen, a.0, a.1, b.0, b.1) };
    }

    /// A circle outline of `radius` around `center`.
    pub(super) fn ring(&self, center: (f32, f32), radius: f32, width: f32, color: Color) {
        let area = Area::around(center, radius);
        self.stroke(color, width, false);
        // SAFETY: the pen was just configured.
        unsafe { GdipDrawEllipse(self.graphics, self.pen, area.x, area.y, area.w, area.h) };
    }

    /// An arc with flat ends, `start` and `sweep` in degrees clockwise from the +x axis.
    pub(super) fn arc(
        &self,
        center: (f32, f32),
        radius: f32,
        start: f32,
        sweep: f32,
        width: f32,
        color: Color,
    ) {
        let area = Area::around(center, radius);
        self.stroke(color, width, false);
        // SAFETY: the pen was just configured.
        unsafe {
            GdipDrawArc(
                self.graphics,
                self.pen,
                area.x,
                area.y,
                area.w,
                area.h,
                start,
                sweep,
            );
        }
    }

    /// One line of text centred in `area`, cut with an ellipsis when it does not fit.
    pub(super) fn text(&mut self, area: Area, text: &str, size: f32, bold: bool, color: Color) {
        if text.is_empty() || area.w <= 0.0 || area.h <= 0.0 || self.family.is_null() {
            return;
        }
        let family = self.family;
        let font = *self.fonts.entry((size.to_bits(), bold)).or_insert_with(|| {
            let mut font = null_mut();
            let style = if bold {
                FontStyleBold
            } else {
                FontStyleRegular
            };
            // SAFETY: the family is live; a failure leaves the font null.
            unsafe { GdipCreateFont(family, size, style, UnitPixel, &mut font) };
            font
        });
        if font.is_null() {
            return;
        }
        let text: Vec<u16> = text.encode_utf16().collect();
        // SAFETY: the text, font, format and brush are live for the call.
        unsafe {
            GdipSetSolidFillColor(self.brush, color);
            GdipDrawString(
                self.graphics,
                text.as_ptr(),
                text.len() as i32,
                font,
                &area.native(),
                self.format,
                self.brush.cast(),
            );
        }
    }
}

/// Antialiased shapes with exact pixel centres.
unsafe fn quality(graphics: *mut GpGraphics) {
    // SAFETY: the caller passes a live graphics object.
    unsafe {
        GdipSetSmoothingMode(graphics, SmoothingModeAntiAlias);
        GdipSetPixelOffsetMode(graphics, PixelOffsetModeHalf);
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        // SAFETY: the canvas owns every non-null object below.
        unsafe {
            for (_, font) in self.fonts.drain() {
                if !font.is_null() {
                    GdipDeleteFont(font);
                }
            }
            if !self.family.is_null() {
                GdipDeleteFontFamily(self.family);
            }
            if !self.format.is_null() {
                GdipDeleteStringFormat(self.format);
            }
            if !self.path.is_null() {
                GdipDeletePath(self.path);
            }
            if !self.pen.is_null() {
                GdipDeletePen(self.pen);
            }
            if !self.brush.is_null() {
                GdipDeleteBrush(self.brush.cast());
            }
            if !self.graphics.is_null() {
                GdipDeleteGraphics(self.graphics);
            }
        }
    }
}
