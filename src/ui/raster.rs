//! Software compositing for the startup scene: soft round lights and the iris, dithered and
//! written straight into 32-bit BGRA pixels. GDI+ path gradients are far too slow for lights
//! that cover the whole window on every frame.

use super::canvas::Color;

/// 32-bit pixels, top row first, in GDI byte order: blue, green, red, then alpha or unused.
pub(super) struct Pixels<'a> {
    pub(super) data: &'a mut [u8],
    pub(super) width: usize,
    pub(super) height: usize,
    /// Premultiplied BGRA with real alpha; otherwise an opaque BGRx picture.
    pub(super) premultiplied: bool,
}

// A 4x4 ordered dither spreads the rounding of faint gradients so they do not band.
const DITHER: [[f32; 4]; 4] = [
    [0.0, 8.0, 2.0, 10.0],
    [12.0, 4.0, 14.0, 6.0],
    [3.0, 11.0, 1.0, 9.0],
    [15.0, 7.0, 13.0, 5.0],
];

fn dither(x: usize, y: usize) -> f32 {
    (DITHER[y & 3][x & 3] + 0.5) / 16.0
}

/// A colour as premultiplied blue, green, red and alpha, each 0..255.
fn premultiplied(color: Color) -> [f32; 4] {
    let alpha = (color >> 24) as f32 / 255.0;
    [
        (color & 255) as f32 * alpha,
        ((color >> 8) & 255) as f32 * alpha,
        ((color >> 16) & 255) as f32 * alpha,
        alpha * 255.0,
    ]
}

fn sample(stops: &[(f32, [f32; 4])], position: f32) -> [f32; 4] {
    let mut previous = stops[0];
    if position <= previous.0 {
        return previous.1;
    }
    for &stop in &stops[1..] {
        if position <= stop.0 {
            let share = (position - previous.0) / (stop.0 - previous.0).max(1e-6);
            return std::array::from_fn(|i| previous.1[i] + (stop.1[i] - previous.1[i]) * share);
        }
        previous = stop;
    }
    previous.1
}

impl Pixels<'_> {
    fn blend(&mut self, x: usize, y: usize, source: [f32; 4]) {
        let coverage = source[3] / 255.0;
        if coverage <= 0.0 {
            return;
        }
        let offset = (y * self.width + x) * 4;
        let threshold = dither(x, y);
        let pixel = &mut self.data[offset..offset + 4];
        for channel in 0..3 {
            let value = source[channel] + pixel[channel] as f32 * (1.0 - coverage);
            pixel[channel] = (value + threshold).clamp(0.0, 255.0) as u8;
        }
        if self.premultiplied {
            let value = source[3] + pixel[3] as f32 * (1.0 - coverage);
            pixel[3] = (value + threshold).clamp(0.0, 255.0) as u8;
        }
    }

    /// A soft round light over the ellipse with `radii` around `center`, in device pixels.
    /// Stop 0 is at the centre and stop 1 at the edge; positions must ascend.
    pub(super) fn light(&mut self, center: (f32, f32), radii: (f32, f32), stops: &[(f32, Color)]) {
        if radii.0 <= 0.0 || radii.1 <= 0.0 || stops.iter().all(|(_, color)| color >> 24 == 0) {
            return;
        }
        let stops: Vec<_> = stops
            .iter()
            .map(|&(position, color)| (position, premultiplied(color)))
            .collect();
        let clip = |low: f32, high: f32, size: usize| {
            (
                low.floor().max(0.0) as usize,
                (high.ceil().max(0.0) as usize).min(size),
            )
        };
        let (left, right) = clip(center.0 - radii.0, center.0 + radii.0, self.width);
        let (top, bottom) = clip(center.1 - radii.1, center.1 + radii.1, self.height);
        for y in top..bottom {
            let dy = (y as f32 + 0.5 - center.1) / radii.1;
            for x in left..right {
                let dx = (x as f32 + 0.5 - center.0) / radii.0;
                let distance = dx * dx + dy * dy;
                if distance < 1.0 {
                    self.blend(x, y, sample(&stops, distance.sqrt()));
                }
            }
        }
    }

    pub(super) fn fill(&mut self, color: Color) {
        let [blue, green, red, _] = premultiplied(color | 0xff00_0000);
        for pixel in self.data.as_chunks_mut::<4>().0 {
            *pixel = [blue as u8, green as u8, red as u8, 255];
        }
    }

    /// Covers the picture with the backdrop: `window` lit by the lights of `room` at `lit`
    /// strength, and by the extra light of `charged` at `charge` strength. With an iris, the
    /// backdrop opens onto its page instead. Runs in fixed point: it touches every pixel.
    pub(super) fn backdrop(
        &mut self,
        (room, charged): (&[u8], &[u8]),
        window: Color,
        (lit, charge): (f32, f32),
        iris: Option<&Iris<'_>>,
    ) {
        let window = [window & 255, (window >> 8) & 255, (window >> 16) & 255].map(|c| c as i32);
        let lit = (lit.clamp(0.0, 1.0) * 256.0) as i32;
        let charge = (charge.clamp(0.0, 1.0) * 256.0) as i32;
        let plain = lit >= 256 && charge <= 0;
        if iris.is_none() && plain {
            self.data.copy_from_slice(&room[..self.data.len()]);
            return;
        }
        for y in 0..self.height {
            let row = iris.map(|iris| iris.row(y));
            for x in 0..self.width {
                let offset = (y * self.width + x) * 4;
                let cover = row.as_ref().map_or(256, |row| row.cover(x));
                let page = match &row {
                    Some(row) if cover < 256 => row.sample(x, window),
                    _ => [0; 3],
                };
                if cover == 0 {
                    // Inside the clear opening only the page shows.
                    for (channel, value) in page.into_iter().enumerate() {
                        self.data[offset + channel] = value.clamp(0, 255) as u8;
                    }
                    continue;
                }
                let dither = (DITHER[y & 3][x & 3] as i32) * 16 + 8;
                for channel in 0..3 {
                    let backdrop = if plain {
                        room[offset + channel] as i32
                    } else {
                        let lights = room[offset + channel] as i32;
                        let extra = charged[offset + channel] as i32 - lights;
                        window[channel]
                            + (((lights - window[channel]) * lit + extra * charge + dither) >> 8)
                    };
                    let value = if cover >= 256 {
                        backdrop
                    } else {
                        page[channel] + (((backdrop - page[channel]) * cover + dither) >> 8)
                    };
                    self.data[offset + channel] = value.clamp(0, 255) as u8;
                }
            }
        }
    }
}

/// A round opening onto a page: inside the `clear` share of its radius the page shows, and the
/// rest of the radius fades into the backdrop. The page stands back by `scale` around the centre.
pub(super) struct Iris<'a> {
    pub(super) center: (f32, f32),
    pub(super) radius: f32,
    pub(super) clear: f32,
    /// BGRx pixels of the page, the same size as the picture.
    pub(super) page: &'a [u8],
    pub(super) width: usize,
    pub(super) height: usize,
    pub(super) scale: f32,
}

/// One row of the iris, with what does not change along it worked out once.
struct IrisRow<'a> {
    iris: &'a Iris<'a>,
    dy2: f32,
    /// The page row above the sample, and the share of the row below, in 1/256.
    source: (f32, i32),
}

impl<'a> Iris<'a> {
    fn row(&'a self, y: usize) -> IrisRow<'a> {
        let dy = y as f32 + 0.5 - self.center.1;
        let sy = self.center.1 + dy / self.scale - 0.5;
        let top = sy.floor();
        IrisRow {
            iris: self,
            dy2: dy * dy,
            source: (top, ((sy - top) * 256.0) as i32),
        }
    }
}

impl IrisRow<'_> {
    /// How far the backdrop covers the page at this column, in 1/256.
    fn cover(&self, x: usize) -> i32 {
        let iris = self.iris;
        let dx = x as f32 + 0.5 - iris.center.0;
        let distance = dx * dx + self.dy2;
        let inner = iris.radius * iris.clear;
        if distance <= inner * inner {
            0
        } else if distance >= iris.radius * iris.radius {
            256
        } else {
            let share = (distance.sqrt() - inner) / (iris.radius - inner);
            (share * 256.0) as i32
        }
    }

    /// The page at this column, filtered between its four nearest pixels.
    fn sample(&self, x: usize, around: [i32; 3]) -> [i32; 3] {
        let iris = self.iris;
        let sx = iris.center.0 + (x as f32 + 0.5 - iris.center.0) / iris.scale - 0.5;
        let left = sx.floor();
        let fx = ((sx - left) * 256.0) as i32;
        let (top, fy) = self.source;
        let tap = |column: f32, row: f32| -> [i32; 3] {
            if column < 0.0 || row < 0.0 {
                return around;
            }
            let (column, row) = (column as usize, row as usize);
            if column >= iris.width || row >= iris.height {
                return around;
            }
            let offset = (row * iris.width + column) * 4;
            std::array::from_fn(|channel| iris.page[offset + channel] as i32)
        };
        // Close to its full size the page needs no filtering, which keeps the last frames fast.
        if (iris.scale - 1.0).abs() < 0.012 {
            return tap(sx.round(), (top + fy as f32 / 256.0).round());
        }
        let (a, b) = (tap(left, top), tap(left + 1.0, top));
        if fy == 0 && fx == 0 {
            return a;
        }
        let (c, d) = (tap(left, top + 1.0), tap(left + 1.0, top + 1.0));
        std::array::from_fn(|channel| {
            let upper = a[channel] * 256 + (b[channel] - a[channel]) * fx;
            let lower = c[channel] * 256 + (d[channel] - c[channel]) * fx;
            (upper * 256 + (lower - upper) * fy + 32768) >> 16
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pixels(data: &mut [u8], size: usize) -> Pixels<'_> {
        Pixels {
            data,
            width: size,
            height: size,
            premultiplied: false,
        }
    }

    #[test]
    fn a_light_is_brightest_at_its_centre_and_stays_inside_its_circle() {
        let mut data = vec![0; 21 * 21 * 4];
        let mut picture = pixels(&mut data, 21);
        picture.fill(0xff00_0000);
        picture.light(
            (10.5, 10.5),
            (8.0, 8.0),
            &[(0.0, 0xffff_ffff), (1.0, 0x00ff_ffff)],
        );
        let at = |x: usize, y: usize| data[(y * 21 + x) * 4];
        assert!(at(10, 10) > 230);
        assert!(at(10, 10) > at(14, 10) && at(14, 10) > at(17, 10));
        assert_eq!(at(0, 0), 0);
        assert_eq!(at(20, 10), 0);
    }

    #[test]
    fn the_iris_shows_the_page_inside_and_the_backdrop_outside() {
        let mut data = vec![0; 41 * 41 * 4];
        let room = vec![40; 41 * 41 * 4];
        let page = vec![200; 41 * 41 * 4];
        let iris = Iris {
            center: (20.5, 20.5),
            radius: 16.0,
            clear: 0.68,
            page: &page,
            width: 41,
            height: 41,
            scale: 1.0,
        };
        pixels(&mut data, 41).backdrop((&room, &room), 0xff10_1010, (1.0, 0.0), Some(&iris));
        let at = |x: usize, y: usize| data[(y * 41 + x) * 4];
        assert_eq!(at(20, 20), 200);
        assert_eq!(at(0, 0), 40);
        // The soft edge runs between the clear share of the radius and the radius.
        let edge = at(20 + 14, 20);
        assert!(40 < edge && edge < 200);
    }

    #[test]
    fn the_backdrop_dims_its_lights_with_their_strength() {
        let mut data = vec![0; 4 * 4 * 4];
        let room = vec![100; 4 * 4 * 4];
        let charged = vec![180; 4 * 4 * 4];
        let all = |data: &[u8], range: std::ops::RangeInclusive<u8>| {
            data.as_chunks::<4>()
                .0
                .iter()
                .all(|pixel| range.contains(&pixel[0]))
        };
        pixels(&mut data, 4).backdrop((&room, &charged), 0xff00_0000, (0.5, 0.0), None);
        assert!(all(&data, 49..=51));
        pixels(&mut data, 4).backdrop((&room, &charged), 0xff00_0000, (1.0, 0.5), None);
        assert!(all(&data, 139..=141));
    }
}
