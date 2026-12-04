//! The startup scene: a round steel vault door is unlocked and swings open onto the workspace.
//!
//! The door arrives closed. Its combination dial spins one way and back and settles, the spoked
//! wheel turns, and the bolts around the rim retract into the frame one after another while
//! light leaks through the seam. The steel charges in the accent and two rings leave the hub.
//! The door then swings open on its hinge and flies past the viewer while an iris opens from
//! the hub onto the real workspace, which steps forward into place. A click or a key runs that
//! ending at once.

use super::{
    Ui,
    canvas::{
        Area, BLACK, Canvas, Color, Gradient, Opening, Surface, WHITE, alpha, mix, multiply,
        opaque, rgb,
    },
    raster::Pixels,
};
use crate::preferences::Theme;
use windows_sys::Win32::{Foundation::RECT, Graphics::Gdi::HDC};

// The timeline in milliseconds of artwork time. The first frame shows the door arriving.
const ARTWORK_START: f32 = 120.0;
const ARTWORK_END: f32 = 1720.0;
/// How long the scene plays from its first frame.
pub(super) const DURATION_MS: f32 = ARTWORK_END - ARTWORK_START;
/// A click or a key runs the ending over this time.
pub(super) const DISMISS_MS: f32 = 340.0;
const REVEAL: (f32, f32) = (0.0, 300.0);
const ARRIVE: (f32, f32) = (0.0, 440.0);
const DIAL_SPIN: (f32, f32) = (120.0, 360.0);
const DIAL_RETURN: (f32, f32) = (360.0, 600.0);
const CLICK: (f32, f32) = (590.0, 790.0);
const WHEEL_TURN: (f32, f32) = (560.0, 800.0);
const BOLTS_START: f32 = 600.0;
const BOLT_STAGGER: f32 = 20.0;
const BOLT_TRAVEL: f32 = 200.0;
const UNLOCKED: (f32, f32) = (840.0, 1080.0);
const GLINT: (f32, f32) = (380.0, 1080.0);
const CHARGE: [f32; 4] = [820.0, 920.0, 960.0, 1140.0];
/// Each ring of the door charges this much later than the one inside it.
const CHARGE_STAGGER: f32 = 25.0;
const PULSES: [(f32, f32); 2] = [(840.0, 1.0), (960.0, 0.7)];
const PULSE_LENGTH: f32 = 420.0;
const TITLE: (f32, f32) = (220.0, 520.0);
const RULE: (f32, f32) = (420.0, 700.0);
const POINTER: (f32, f32) = (450.0, 780.0);
const CAPTION: (f32, f32) = (500.0, 760.0);
/// The workspace is printed during the still moment before the door opens.
const PREPARE: f32 = 1100.0;
const SWING: (f32, f32) = (1160.0, 1440.0);
const TEXT_OUT: (f32, f32) = (1210.0, 1380.0);
const EXIT: (f32, f32) = (1320.0, 1640.0);
const OPEN_START: f32 = 1380.0;

/// The share of the iris that is clear; the rest is its soft edge.
const IRIS_CLEAR: f32 = 0.68;
/// How far the workspace stands back behind the scene.
const CONTENT_DEPTH: f32 = 0.08;
/// How much the door grows as it flies past the viewer.
const FLIGHT: f32 = 0.32;
const CHARGE_DEPTH: f32 = 0.82;

// The door in its own units, centred on the hub of the wheel.
const FRAME: f32 = 80.0;
const SEAM: f32 = 61.0;
const DOOR: f32 = 60.0;
const RIM: f32 = 51.0;
const COLLAR: f32 = 21.0;
const DIAL: f32 = 18.5;
const KNOB: f32 = 9.0;
const SPOKE: (f32, f32) = (18.0, 37.0);
const BALL: (f32, f32) = (41.5, 5.0);
const BOLTS: usize = 8;
/// Bolts span the seam while locked and slide into the frame by this much.
const BOLT_REACH: (f32, f32) = (52.0, 16.0);
const BOLT_THROW: f32 = 11.0;
const BOLT_WIDTH: f32 = 7.0;
const THICKNESS: f32 = 11.0;
/// The final angle of the dial in degrees; the rule under the name settles on it.
const DIAL_FINAL: f32 = 135.0;

// The scene in logical pixels. The door is drawn this much larger than its own units.
const MARK: f32 = 1.27;
const MARK_RADIUS: f32 = FRAME * MARK;
const TITLE_HEIGHT: f32 = 30.0;
const CAPTION_HEIGHT: f32 = 18.0;
const BLOCK: f32 = 2.0 * MARK_RADIUS + 22.0 + TITLE_HEIGHT + 19.0 + 12.0 + CAPTION_HEIGHT;
const RULE_HALF: f32 = 96.0;

const COOL: Color = rgb(0xb5cfff);
const WARM: Color = rgb(0xe1c992);

#[derive(Clone, Copy)]
struct Curve(f32, f32, f32, f32);

const STANDARD: Curve = Curve(0.4, 0.0, 0.2, 1.0);
const DECELERATE: Curve = Curve(0.0, 0.0, 0.2, 1.0);
const ACCELERATE: Curve = Curve(0.4, 0.0, 1.0, 1.0);
const SPRING: Curve = Curve(0.22, 1.18, 0.36, 1.0);
const BACK: Curve = Curve(0.34, 1.56, 0.64, 1.0);

impl Curve {
    /// A cubic Bézier timing curve from (0, 0) to (1, 1), as in CSS.
    fn at(self, x: f32) -> f32 {
        if x <= 0.0 || x >= 1.0 {
            return x.clamp(0.0, 1.0);
        }
        let value = |t: f32, p: f32, q: f32| {
            let u = 1.0 - t;
            3.0 * u * u * t * p + 3.0 * u * t * t * q + t * t * t
        };
        let (mut low, mut high) = (0.0, 1.0);
        for _ in 0..18 {
            let middle = (low + high) * 0.5;
            if value(middle, self.0, self.2) < x {
                low = middle;
            } else {
                high = middle;
            }
        }
        value((low + high) * 0.5, self.1, self.3)
    }
}

fn span(t: f32, (from, to): (f32, f32)) -> f32 {
    ((t - from) / (to - from)).clamp(0.0, 1.0)
}

fn ease(t: f32, range: (f32, f32)) -> f32 {
    STANDARD.at(span(t, range))
}

fn charge(t: f32) -> f32 {
    ease(t, (CHARGE[0], CHARGE[1])) * (1.0 - ease(t, (CHARGE[2], CHARGE[3])))
}

/// A quick rise and a slower fall over 0..1, for a click or a beat.
fn bump(x: f32) -> f32 {
    if x <= 0.0 || x >= 1.0 {
        0.0
    } else if x < 0.3 {
        STANDARD.at(x / 0.3)
    } else {
        ((1.0 - x) / 0.7).powi(2)
    }
}

/// The dial turns one way, then back past its mark, and settles.
fn dial_angle(t: f32) -> f32 {
    300.0 * STANDARD.at(span(t, DIAL_SPIN)) - (300.0 - DIAL_FINAL) * BACK.at(span(t, DIAL_RETURN))
}

/// The wheel turns from an X to a cross.
fn wheel_angle(t: f32) -> f32 {
    45.0 - 45.0 * SPRING.at(span(t, WHEEL_TURN))
}

fn bolt_start(index: usize) -> f32 {
    BOLTS_START + index as f32 * BOLT_STAGGER
}

/// Bolts are numbered clockwise from the top.
fn bolt_angle(index: usize) -> f32 {
    -67.5 + 45.0 * index as f32
}

fn bolt_throw(t: f32, index: usize) -> f32 {
    let start = bolt_start(index);
    BACK.at(span(t, (start, start + BOLT_TRAVEL)))
}

/// How much light comes through the seam behind a bolt once it clears the seam.
fn bolt_light(t: f32, index: usize) -> f32 {
    let start = bolt_start(index);
    ease(t, (start + 50.0, start + BOLT_TRAVEL + 60.0))
}

fn polar(radius: f32, degrees: f32) -> (f32, f32) {
    let (sin, cos) = degrees.to_radians().sin_cos();
    (radius * cos, radius * sin)
}

/// The colours of the scene for the current theme.
struct Look {
    window: Color,
    text: Color,
    muted: Color,
    accent: Color,
    /// The light from inside the vault.
    light: Color,
    shadow: f32,
    /// How strongly the accent lights the room; a light window needs less to show it.
    bloom: f32,
    steel: Steel,
}

impl Look {
    fn new(ui: &Ui) -> Self {
        let palette = ui.palette();
        let window = opaque(palette.background);
        let text = opaque(palette.text);
        let muted = opaque(palette.muted);
        let accent = opaque(palette.accent);
        let line = opaque(palette.line);
        if ui.snapshot.preferences.theme == Theme::Light {
            Self {
                window,
                text,
                muted,
                accent,
                light: mix(accent, WHITE, 0.72),
                shadow: 0.24,
                bloom: 0.6,
                steel: Steel {
                    dark: mix(text, accent, 0.25),
                    body: mix(muted, accent, 0.30),
                    light: mix(accent, window, 0.48),
                    accent,
                },
            }
        } else {
            let steel = mix(muted, line, 0.30);
            Self {
                window,
                text,
                muted,
                accent,
                light: mix(accent, WHITE, 0.35),
                shadow: 0.65,
                bloom: 1.0,
                steel: Steel {
                    dark: mix(mix(steel, window, 0.78), accent, 0.12),
                    body: mix(steel, window, 0.32),
                    light: mix(steel, WHITE, 0.86),
                    accent,
                },
            }
        }
    }
}

/// Three steel tones, from the deepest shadow to the brightest edge.
struct Steel {
    dark: Color,
    body: Color,
    light: Color,
    accent: Color,
}

impl Steel {
    /// The tone at `level` 0..1; `charge` tints it by the accent, as if lit by it.
    fn tone(&self, level: f32, charge: f32) -> Color {
        let base = if level < 0.5 {
            mix(self.dark, self.body, level * 2.0)
        } else {
            mix(self.body, self.light, (level - 0.5) * 2.0)
        };
        mix(base, multiply(base, self.accent), charge * CHARGE_DEPTH)
    }
}

/// One part of the door: its steel at the part's own charge and opacity.
#[derive(Clone, Copy)]
struct Finish<'a> {
    steel: &'a Steel,
    charge: f32,
    opacity: f32,
}

impl Finish<'_> {
    fn tone(self, level: f32, opacity: f32) -> Color {
        alpha(self.steel.tone(level, self.charge), opacity * self.opacity)
    }

    /// Polished steel lit from the upper left across a square of `radius`.
    fn bevel(self, radius: f32, stops: &[(f32, f32); 5]) -> Option<Gradient> {
        Gradient::linear(
            (-radius, -radius),
            (radius, radius),
            stops.map(|(position, level)| (position, self.tone(level, 1.0))),
        )
    }

    /// The shading across a round bar between `from` and `to`.
    fn bar(self, from: (f32, f32), to: (f32, f32)) -> Option<Gradient> {
        Gradient::linear(
            from,
            to,
            [
                (0.0, self.tone(0.30, 1.0)),
                (0.22, self.tone(0.96, 1.0)),
                (0.48, self.tone(0.74, 1.0)),
                (0.80, self.tone(0.28, 1.0)),
                (1.0, self.tone(0.10, 1.0)),
            ],
        )
    }

    /// A polished ball or cap of `radius` at `center`, its highlight towards the upper left.
    fn ball(self, canvas: &Canvas, center: (f32, f32), radius: f32) {
        let highlight = (center.0 - radius * 0.32, center.1 - radius * 0.38);
        let stops = [(0.0, 1.0), (0.55, 0.66), (1.0, 0.16)]
            .map(|(position, level)| (position, self.tone(level, 1.0)));
        if let Some(gloss) = canvas.radial(Area::around(highlight, radius * 1.45), highlight, stops)
        {
            canvas.fill_ellipse(Area::around(center, radius), &gloss);
        }
    }
}

const DOOR_BEVEL: [(f32, f32); 5] = [
    (0.0, 1.0),
    (0.38, 0.80),
    (0.57, 0.30),
    (0.72, 0.97),
    (1.0, 0.56),
];
const FRAME_BEVEL: [(f32, f32); 5] = [
    (0.0, 0.80),
    (0.34, 0.50),
    (0.55, 0.16),
    (0.76, 0.66),
    (1.0, 0.30),
];
const RECESS: [(f32, f32); 5] = [
    (0.0, 0.30),
    (0.30, 0.46),
    (0.52, 0.62),
    (0.70, 0.52),
    (1.0, 0.86),
];

/// One frame of the scene.
pub(super) struct Scene {
    t: f32,
    dismissed: f32,
    width: f32,
    height: f32,
    top: f32,
}

impl Scene {
    /// The scene `elapsed` milliseconds after its first frame, in a client area of logical size
    /// `width` x `height`; `dismissed` runs a skipped ending from 0 to 1.
    pub(super) fn new(elapsed: f32, dismissed: f32, width: f32, height: f32) -> Self {
        Self {
            t: ARTWORK_START + elapsed.clamp(0.0, DURATION_MS),
            dismissed: dismissed.clamp(0.0, 1.0),
            width,
            height,
            top: ((height - BLOCK) * 0.5).max(0.0),
        }
    }

    /// The focal point of the scene: the hub of the wheel.
    fn hub(&self) -> (f32, f32) {
        (self.width * 0.5, self.top + MARK_RADIUS)
    }

    fn open(&self) -> f32 {
        span(self.t, (OPEN_START, ARTWORK_END)).max(self.dismissed)
    }

    fn leave(&self) -> f32 {
        span(self.t, EXIT).max(self.dismissed)
    }

    /// Where and how far the workspace shows: its pivot and scale, once the iris opens.
    pub(super) fn content(&self) -> Option<((f32, f32), f32)> {
        let open = self.open();
        (open > 0.0).then(|| {
            (
                self.hub(),
                1.0 - CONTENT_DEPTH + CONTENT_DEPTH * DECELERATE.at(open),
            )
        })
    }

    /// Whether the scene will soon show the workspace, so it should be printed now.
    pub(super) fn needs_workspace(&self) -> bool {
        self.t >= PREPARE || self.dismissed > 0.0
    }

    fn draw(
        &self,
        canvas: &mut Canvas,
        look: &Look,
        text: (&str, &str),
        rooms: (&[u8], &[u8]),
        workspace: Option<&Surface>,
    ) {
        let open = STANDARD.at(self.open());
        let leave = self.leave();
        let out = 1.0 - STANDARD.at(leave);
        let reveal = ease(self.t, REVEAL);
        // The backdrop with its quiet corner lights covers the window, then opens as an iris
        // from the hub onto the workspace, which steps forward into place.
        let lit = reveal * out * (1.0 - open);
        let mut iris = None;
        if let (Some((focal, scale)), Some(workspace)) = (self.content(), workspace) {
            let reach = focal
                .0
                .max(self.width - focal.0)
                .hypot(focal.1.max(self.height - focal.1));
            let radius = (reach * open / IRIS_CLEAR).max(1.0);
            iris = Some(Opening {
                center: focal,
                radius,
                clear: IRIS_CLEAR,
                page: workspace,
                scale,
            });
        }
        canvas.backdrop(rooms, look.window, (lit, charge(self.t)), iris);
        if out <= 0.0 || reveal <= 0.0 {
            return;
        }
        let (title, caption) = text;

        let hub = self.hub();
        let flight = 1.0 + FLIGHT * ACCELERATE.at(leave);
        canvas.transformed(hub, (flight, flight), hub, |canvas| {
            // The door is gone by the time the iris shows the workspace around it.
            self.foreground(
                canvas,
                look,
                title,
                caption,
                reveal * out * (1.0 - open).powi(2),
                out,
            );
        });
    }

    fn foreground(
        &self,
        canvas: &mut Canvas,
        look: &Look,
        title: &str,
        caption: &str,
        opacity: f32,
        out: f32,
    ) {
        let t = self.t;
        let hub = self.hub();
        let charge_now = charge(t);
        let arrive = SPRING.at(span(t, ARRIVE));
        // The door gives a small thump outwards as its last bolt lets go.
        let thump = 0.03 * bump(span(t, UNLOCKED));
        let size = MARK * (0.86 + 0.14 * arrive + thump);
        let origin = (hub.0, hub.1 + 6.0 * (1.0 - ease(t, REVEAL)));
        canvas.transformed(origin, (size, size), (0.0, 0.0), |canvas| {
            // The door fades as one picture, so its parts never show through each other.
            canvas.faded(Area::around((0.0, 0.0), FRAME + 14.0), opacity, |canvas| {
                self.door(canvas, look, 1.0)
            });
        });

        for (begin, brightness) in PULSES {
            let pulse = span(t, (begin, begin + PULSE_LENGTH));
            if pulse > 0.0 && pulse < 1.0 {
                canvas.ring(
                    hub,
                    MARK * COLLAR + 2.0 * MARK_RADIUS * 1.05 * STANDARD.at(pulse),
                    1.5,
                    alpha(look.accent, 0.5 * (1.0 - pulse).powi(2) * brightness * out),
                );
            }
        }

        // Clear the text before the workspace shows through the iris.
        let text_opacity = (1.0 - ease(t, TEXT_OUT)) * (1.0 - STANDARD.at(self.dismissed));
        let shown = ease(t, TITLE);
        if shown > 0.0 && text_opacity > 0.0 {
            let top = self.top + 2.0 * MARK_RADIUS + 22.0 + 6.0 * (1.0 - shown);
            canvas.text(
                Area::new(16.0, top, self.width - 32.0, TITLE_HEIGHT),
                title,
                24.0,
                true,
                alpha(
                    mix(look.text, look.accent, charge_now * 0.85),
                    shown * text_opacity,
                ),
            );
        }
        let rule_y = self.top + 2.0 * MARK_RADIUS + 22.0 + TITLE_HEIGHT + 19.0;
        self.rule(canvas, look, rule_y, charge_now, text_opacity);
        let shown = ease(t, CAPTION);
        if shown > 0.0 && text_opacity > 0.0 {
            canvas.text(
                Area::new(
                    16.0,
                    rule_y + 12.0 + 6.0 * (1.0 - shown),
                    self.width - 32.0,
                    CAPTION_HEIGHT,
                ),
                caption,
                14.0,
                false,
                alpha(look.muted, shown * text_opacity),
            );
        }
    }

    /// The rule under the name: the scale of the dial seen edge on. It draws out from the
    /// centre, runs with the dial and settles under a fixed pointer.
    fn rule(&self, canvas: &Canvas, look: &Look, y: f32, charge_now: f32, out: f32) {
        let t = self.t;
        let drawn = ease(t, RULE);
        if drawn <= 0.0 || out <= 0.0 {
            return;
        }
        let center = self.width * 0.5;
        let tint = alpha(look.accent, (0.55 + 0.45 * charge_now) * out);
        if let Some(rule) = Gradient::linear(
            (center - RULE_HALF, 0.0),
            (center + RULE_HALF, 0.0),
            [
                (0.0, alpha(tint, 0.0)),
                (0.5, tint),
                (1.0, alpha(tint, 0.0)),
            ],
        ) {
            canvas.fill_rounded(
                Area::new(center - RULE_HALF * drawn, y, 2.0 * RULE_HALF * drawn, 2.0),
                0.0,
                &rule,
            );
        }
        const SPACING: f32 = 7.0;
        let offset = (dial_angle(t) - DIAL_FINAL) * 0.32;
        let first = ((-RULE_HALF - offset) / SPACING).ceil() as i32;
        let last = ((RULE_HALF - offset) / SPACING).floor() as i32;
        for tick in first..=last {
            let x = offset + tick as f32 * SPACING;
            let distance = x.abs() / RULE_HALF;
            let appear = ((drawn - distance) * 6.0).clamp(0.0, 1.0);
            if appear <= 0.0 {
                continue;
            }
            let major = tick % 5 == 0;
            canvas.line(
                (center + x, y - if major { 8.0 } else { 4.5 }),
                (center + x, y - 1.5),
                alpha(
                    look.accent,
                    (if major { 0.6 } else { 0.34 }) * (1.0 - distance * distance) * appear * out,
                ),
                if major { 1.3 } else { 1.0 },
            );
        }
        let visible = ease(t, POINTER) * out;
        if visible <= 0.0 {
            return;
        }
        let click = bump(span(t, CLICK));
        let drop = 7.0 * (1.0 - BACK.at(span(t, POINTER)));
        canvas.glow(
            (center, y - 6.0),
            16.0,
            [
                (
                    0.0,
                    alpha(
                        look.accent,
                        0.45 * (0.4 + 0.3 * click + 0.6 * charge_now).min(1.0) * visible,
                    ),
                ),
                (1.0, 0),
            ],
        );
        let tip = y - 9.5 - drop;
        canvas.polygon(
            &[
                (center - 4.2, tip - 6.0),
                (center + 4.2, tip - 6.0),
                (center, tip),
            ],
            alpha(mix(WHITE, look.accent, 0.55 + 0.45 * charge_now), visible),
        );
    }

    /// The door, its frame and its light, in door units around the hub.
    fn door(&self, canvas: &mut Canvas, look: &Look, opacity: f32) {
        let t = self.t;
        let steel = &look.steel;
        let part = |ring: f32| Finish {
            steel,
            charge: charge(t - ring * CHARGE_STAGGER),
            opacity,
        };
        let frame = part(3.0);
        let swing = STANDARD.at(span(t, SWING).max(self.dismissed));

        // A soft shadow behind the frame lifts the door off the backdrop.
        canvas.glow(
            (0.0, 3.0),
            FRAME + 9.0,
            [
                (0.0, alpha(BLACK, 0.5 * look.shadow * opacity)),
                (0.84, alpha(BLACK, 0.42 * look.shadow * opacity)),
                (1.0, 0),
            ],
        );
        if let Some(bevel) = frame.bevel(FRAME, &FRAME_BEVEL) {
            canvas.fill_ellipse(Area::around((0.0, 0.0), FRAME), &bevel);
        }
        canvas.ring((0.0, 0.0), FRAME - 0.4, 0.7, frame.tone(0.98, 0.55));
        canvas.ring((0.0, 0.0), 71.0, 0.6, frame.tone(0.05, 0.35));
        canvas.ring((0.0, 0.0), 71.7, 0.5, frame.tone(0.98, 0.22));
        for index in 0..BOLTS {
            canvas.rotated(bolt_angle(index), |canvas| {
                canvas.rounded(
                    Area::new(SEAM - 0.6, -4.3, FRAME - SEAM - 0.8, 8.6),
                    4.3,
                    frame.tone(0.02, 0.92),
                );
            });
        }

        // The vault behind the door: dark until light leaks through the seam and the door opens.
        let leak = (0..BOLTS).map(|index| bolt_light(t, index)).sum::<f32>() / BOLTS as f32;
        // The light inside clears as the iris opens through the doorway.
        let inside = (0.5 * leak).max(ease(swing, (0.0, 0.55))) * (1.0 - STANDARD.at(self.open()));
        canvas.ellipse(
            Area::around((0.0, 0.0), SEAM + 1.2),
            alpha(mix(look.window, BLACK, 0.45), opacity),
        );
        if inside > 0.0 {
            canvas.glow(
                (0.0, 0.0),
                SEAM + 1.2,
                [
                    (0.0, alpha(mix(look.light, WHITE, 0.45), inside * opacity)),
                    (0.55, alpha(look.light, 0.9 * inside * opacity)),
                    (
                        1.0,
                        alpha(mix(look.light, look.window, 0.45), 0.8 * inside * opacity),
                    ),
                ],
            );
        }

        if swing > 0.0 {
            self.bolts(canvas, frame);
        }
        let angle = (84.0 * swing).to_radians();
        let width = angle.cos();
        if swing > 0.0 {
            // The thickness of the door shows on its free edge as it swings towards the viewer.
            let face = -DOOR + DOOR * width;
            let back = face + THICKNESS * angle.sin();
            let radius = DOOR * width;
            let door = part(2.0);
            if let Some(edge) = Gradient::linear(
                (face, 0.0),
                (back + radius, 0.0),
                [
                    (0.0, door.tone(0.55, 1.0)),
                    (0.6, door.tone(0.32, 1.0)),
                    (1.0, door.tone(0.12, 1.0)),
                ],
            ) {
                canvas.fill_rounded(Area::new(face, -DOOR, back - face, 2.0 * DOOR), 0.0, &edge);
                canvas.fill_ellipse(
                    Area::new(back - radius, -DOOR, 2.0 * radius, 2.0 * DOOR),
                    &edge,
                );
            }
        }
        canvas.transformed((-DOOR, 0.0), (width, 1.0), (-DOOR, 0.0), |canvas| {
            self.face(canvas, look, &part);
        });
        if swing == 0.0 {
            // The seam is a deep groove that keeps the steel around it in shadow.
            canvas.ring((0.0, 0.0), SEAM, 6.0, alpha(BLACK, 0.22 * opacity));
            canvas.ring((0.0, 0.0), SEAM, 3.0, alpha(BLACK, 0.3 * opacity));
            self.bolts(canvas, frame);
            self.seam(canvas, look, opacity);
        }

        let glint = span(t, GLINT);
        if glint > 0.0 && glint < 1.0 {
            // One stripe along the 30:-17 axis, with clear padding so the brush never tiles.
            let length = 30.0_f32.hypot(17.0);
            let axis = (30.0 / length, -17.0 / length);
            let reach = 150.0;
            let at = (-100.0 + 200.0 * glint + reach) / (2.0 * reach);
            let half = 18.0 / (2.0 * reach);
            let shine = alpha(
                mix(WHITE, look.accent, 0.10),
                (0.55 - 0.25 * charge(t)) * opacity,
            );
            let clear = alpha(shine, 0.0);
            if let Some(stripe) = Gradient::linear(
                (-axis.0 * reach, -axis.1 * reach),
                (axis.0 * reach, axis.1 * reach),
                [
                    (0.0, clear),
                    (at - half, clear),
                    (at, shine),
                    (at + half, clear),
                    (1.0, clear),
                ],
            ) {
                canvas.fill_ellipse(Area::around((0.0, 0.0), FRAME), &stripe);
            }
        }
    }

    /// The face of the door: its bevelled rim, the turned recess, the sockets of the bolts,
    /// the wheel and the dial.
    fn face<'a>(&self, canvas: &mut Canvas, look: &Look, part: &impl Fn(f32) -> Finish<'a>) {
        let t = self.t;
        let door = part(2.0);
        let wheel = part(1.0);
        let dial = part(0.0);
        if let Some(bevel) = door.bevel(DOOR, &DOOR_BEVEL) {
            canvas.fill_ellipse(Area::around((0.0, 0.0), DOOR), &bevel);
        }
        canvas.ring((0.0, 0.0), DOOR - 0.35, 0.6, door.tone(1.0, 0.6));
        if let Some(recess) = door.bevel(RIM, &RECESS) {
            canvas.fill_ellipse(Area::around((0.0, 0.0), RIM), &recess);
        }
        canvas.ring((0.0, 0.0), RIM, 1.0, door.tone(0.04, 0.8));
        canvas.ring((0.0, 0.0), RIM + 0.9, 0.5, door.tone(1.0, 0.4));
        for (radius, level, strength) in [
            (22.0, 1.0, 0.16),
            (28.5, 0.0, 0.14),
            (35.0, 1.0, 0.14),
            (43.0, 0.0, 0.16),
            (47.5, 1.0, 0.12),
        ] {
            canvas.ring((0.0, 0.0), radius, 0.6, door.tone(level, strength));
        }

        // Sockets in the rim take the bolts; once a bolt leaves, the light shows through.
        for index in 0..BOLTS {
            let light = bolt_light(t, index);
            canvas.rotated(bolt_angle(index), |canvas| {
                let socket = Area::new(BOLT_REACH.0 - 0.4, -3.9, DOOR - BOLT_REACH.0 + 1.6, 7.8);
                canvas.rounded(socket, 3.9, door.tone(0.0, 0.95));
                if light > 0.0 {
                    let strength = light * door.opacity;
                    canvas.glow(
                        (socket.x + socket.w * 0.5, 0.0),
                        12.0,
                        [(0.0, alpha(look.accent, 0.55 * strength)), (1.0, 0)],
                    );
                    canvas.rounded(socket.inset(0.9), 3.0, alpha(look.light, strength));
                    canvas.rounded(
                        socket.inset(2.0),
                        1.6,
                        alpha(mix(look.light, WHITE, 0.7), 0.9 * strength),
                    );
                }
            });
        }

        // The wheel turns from an X to a cross. Its shadow falls down and to the right.
        let turn = wheel_angle(t);
        for spoke in 0..4 {
            let angle = turn + 90.0 * spoke as f32;
            let (along, across) = (polar(1.0, angle), polar(1.0, angle + 90.0));
            let at = |r: f32, w: f32, shift: (f32, f32)| {
                (
                    along.0 * r + across.0 * w + shift.0,
                    along.1 * r + across.1 * w + shift.1,
                )
            };
            let shadow = (1.4, 2.6);
            canvas.polygon(
                &[
                    at(SPOKE.0, -3.0, shadow),
                    at(SPOKE.1, -2.2, shadow),
                    at(SPOKE.1, 2.2, shadow),
                    at(SPOKE.0, 3.0, shadow),
                ],
                alpha(BLACK, 0.4 * wheel.opacity),
            );
            canvas.ellipse(
                Area::around(at(BALL.0, 0.0, shadow), BALL.1),
                alpha(BLACK, 0.4 * wheel.opacity),
            );
        }
        for spoke in 0..4 {
            let angle = turn + 90.0 * spoke as f32;
            let (along, across) = (polar(1.0, angle), polar(1.0, angle + 90.0));
            let at = |r: f32, w: f32| (along.0 * r + across.0 * w, along.1 * r + across.1 * w);
            // Light from the upper left: shade each bar across from its lit side.
            let lit = if across.0 + across.1 < 0.0 { 1.0 } else { -1.0 };
            if let Some(bar) = wheel.bar(at(SPOKE.0, 3.0 * lit), at(SPOKE.0, -3.0 * lit)) {
                canvas.fill_polygon(
                    &[
                        at(SPOKE.0, -2.9),
                        at(SPOKE.1, -2.1),
                        at(SPOKE.1, 2.1),
                        at(SPOKE.0, 2.9),
                    ],
                    &bar,
                );
            }
            wheel.ball(canvas, at(BALL.0, 0.0), BALL.1);
        }

        // The combination dial at the hub, on a collar of the wheel.
        canvas.glow(
            (0.8, 1.8),
            COLLAR + 2.5,
            [
                (0.0, alpha(BLACK, 0.5 * wheel.opacity)),
                (0.8, alpha(BLACK, 0.35 * wheel.opacity)),
                (1.0, 0),
            ],
        );
        if let Some(bevel) = wheel.bevel(COLLAR, &FRAME_BEVEL) {
            canvas.fill_ellipse(Area::around((0.0, 0.0), COLLAR), &bevel);
        }
        canvas.ring((0.0, 0.0), COLLAR - 0.3, 0.5, wheel.tone(1.0, 0.5));
        if let Some(bevel) = dial.bevel(DIAL, &DOOR_BEVEL) {
            canvas.fill_ellipse(Area::around((0.0, 0.0), DIAL), &bevel);
        }
        canvas.ring((0.0, 0.0), DIAL, 0.6, dial.tone(0.05, 0.7));
        let turned = dial_angle(t);
        let speed = (turned - dial_angle(t - 16.0)).abs();
        // Fast turns blur the fine ticks, as a camera would.
        let sharp = (1.0 - speed / 28.0).clamp(0.25, 1.0);
        for tick in 0..40 {
            let major = tick % 5 == 0;
            let angle = turned - 90.0 + 9.0 * tick as f32;
            canvas.line(
                polar(DIAL - if major { 5.4 } else { 3.4 }, angle),
                polar(DIAL - 1.0, angle),
                dial.tone(0.04, if major { 0.9 } else { 0.65 * sharp }),
                if major { 1.0 } else { 0.55 },
            );
        }
        for (lag, strength) in [(0.0, 1.0), (7.0, 0.32), (14.0, 0.16)] {
            let angle = (if lag == 0.0 {
                turned
            } else {
                dial_angle(t - lag)
            }) - 90.0;
            if lag > 0.0 && (angle + 90.0 - turned).abs() < 3.0 {
                continue;
            }
            // The zero of the dial: a bright mark that shows every turn, with a short trail.
            canvas.line(
                polar(KNOB + 0.8, angle),
                polar(DIAL - 0.6, angle),
                alpha(mix(WHITE, look.accent, 0.35), strength * dial.opacity),
                2.0,
            );
        }
        dial.ball(canvas, (0.0, 0.0), KNOB);
        let grip = turned - 90.0;
        canvas.line(
            polar(1.8, grip),
            polar(KNOB - 1.2, grip),
            dial.tone(0.08, 0.75),
            1.5,
        );
        canvas.line(
            polar(1.8, grip + 7.0),
            polar(KNOB - 1.2, grip + 2.0),
            dial.tone(1.0, 0.35),
            0.5,
        );

        // The fixed index on the collar, lit by the click of the settling dial.
        let click = bump(span(t, CLICK));
        let charge_now = charge(t);
        let index_light = (0.35 + 0.65 * click.max(charge_now)) * dial.opacity;
        canvas.glow(
            (0.0, -COLLAR + 1.0),
            7.0,
            [(0.0, alpha(look.accent, 0.55 * index_light)), (1.0, 0)],
        );
        canvas.polygon(
            &[
                (-2.4, -COLLAR - 0.6),
                (2.4, -COLLAR - 0.6),
                (0.0, -DIAL + 0.4),
            ],
            alpha(
                mix(WHITE, look.accent, 0.55 + 0.45 * charge_now),
                dial.opacity,
            ),
        );
    }

    /// The bolts in the frame: they bridge the seam while locked and slide out into the frame.
    fn bolts(&self, canvas: &mut Canvas, frame: Finish<'_>) {
        for index in 0..BOLTS {
            let throw = bolt_throw(self.t, index);
            let angle = bolt_angle(index);
            let start = BOLT_REACH.0 + BOLT_THROW * throw;
            // The shadow falls down and to the right in screen space.
            let (sin, cos) = (-angle).to_radians().sin_cos();
            let shadow = (0.9 * cos - 1.6 * sin, 0.9 * sin + 1.6 * cos);
            canvas.rotated(angle, |canvas| {
                let body = Area::new(start, -BOLT_WIDTH * 0.5, BOLT_REACH.1, BOLT_WIDTH);
                canvas.rounded(
                    Area::new(body.x + shadow.0, body.y + shadow.1, body.w, body.h),
                    BOLT_WIDTH * 0.5,
                    alpha(BLACK, 0.45 * frame.opacity),
                );
                if let Some(bar) = frame.bar((0.0, -BOLT_WIDTH * 0.5), (0.0, BOLT_WIDTH * 0.5)) {
                    canvas.fill_rounded(body, BOLT_WIDTH * 0.5, &bar);
                }
                canvas.line(
                    (start + 2.4, -1.4),
                    (start + BOLT_REACH.1 - 2.4, -1.4),
                    frame.tone(1.0, 0.45),
                    0.6,
                );
            });
        }
    }

    /// Light leaking through the seam around the door, spreading from each released bolt.
    fn seam(&self, canvas: &Canvas, look: &Look, opacity: f32) {
        const SEGMENTS: usize = 48;
        let lights: Vec<f32> = (0..BOLTS).map(|index| bolt_light(self.t, index)).collect();
        if lights.iter().all(|light| *light <= 0.0) {
            return;
        }
        let sweep = 360.0 / SEGMENTS as f32;
        for segment in 0..SEGMENTS {
            let middle = -90.0 + (segment as f32 + 0.5) * sweep;
            // Each bolt lights the seam around it; the shares of neighbouring bolts add up to one.
            let light: f32 = lights
                .iter()
                .enumerate()
                .map(|(index, light)| {
                    let distance =
                        ((middle - bolt_angle(index) + 540.0).rem_euclid(360.0) - 180.0).abs();
                    let share = if distance < 45.0 {
                        (distance / 45.0 * std::f32::consts::FRAC_PI_2)
                            .cos()
                            .powi(2)
                    } else {
                        0.0
                    };
                    light * share
                })
                .sum();
            if light <= 0.0 {
                continue;
            }
            let start = middle - sweep * 0.5;
            for (width, strength, color) in [
                (22.0, 0.30, look.accent),
                (9.0, 0.45, look.light),
                (3.6, 0.65, look.light),
                (1.8, 1.0, mix(look.light, WHITE, 0.75)),
            ] {
                canvas.arc(
                    (0.0, 0.0),
                    SEAM,
                    start,
                    sweep,
                    width,
                    alpha(color, strength * light * opacity),
                );
            }
        }
    }
}

/// Paints one frame of the scene. Answers whether the frame reached the window.
/// What the scene keeps between frames: its back buffer with its canvas, and the backdrop.
#[derive(Default)]
pub(super) struct Stage {
    // The canvas draws on the surface, so it goes first.
    frame: Option<(Canvas, Surface)>,
    rooms: Option<(RoomKey, Vec<u8>, Vec<u8>)>,
}

type RoomKey = (i32, i32, u32, Color, Color);

impl Stage {
    /// The backdrop at full strength: the corner lights, the halo behind the door and its
    /// shadow on the ground; then the same with the bloom of the charge added.
    fn rooms(
        &mut self,
        scene: &Scene,
        look: &Look,
        (width, height): (i32, i32),
        scale: f32,
    ) -> (&[u8], &[u8]) {
        let key = (width, height, scale.to_bits(), look.window, look.accent);
        if self.rooms.as_ref().is_none_or(|(built, ..)| *built != key) {
            let mut room = vec![0; (width * height * 4) as usize];
            let mut pixels = Pixels {
                data: &mut room,
                width: width as usize,
                height: height as usize,
                premultiplied: false,
            };
            pixels.fill(look.window);
            let (w, h) = (width as f32, height as f32);
            let edge = w.min(h);
            pixels.light(
                (w * 0.94, h * 0.06),
                (edge * 1.10, edge * 1.10),
                &[
                    (0.0, alpha(COOL, 0.09)),
                    (0.5, alpha(COOL, 0.025)),
                    (1.0, 0),
                ],
            );
            pixels.light(
                (w * 0.03, h * 0.98),
                (edge * 0.85, edge * 0.85),
                &[(0.0, alpha(WARM, 0.035)), (1.0, 0)],
            );
            let hub = (scene.hub().0 * scale, scene.hub().1 * scale);
            let halo = 2.0 * MARK_RADIUS * 1.25 * scale;
            pixels.light(
                hub,
                (halo, halo),
                &[
                    (0.0, mix(look.window, look.accent, 0.30 * look.bloom)),
                    (
                        0.5,
                        alpha(mix(look.window, look.accent, 0.13 * look.bloom), 0.64),
                    ),
                    (1.0, 0),
                ],
            );
            let ground = MARK_RADIUS * 0.78 * scale;
            pixels.light(
                (hub.0, hub.1 + (MARK_RADIUS + 7.0) * scale),
                (ground, ground * 0.09),
                &[(0.0, alpha(BLACK, look.shadow)), (1.0, 0)],
            );
            let mut charged = room.clone();
            let mut pixels = Pixels {
                data: &mut charged,
                width: width as usize,
                height: height as usize,
                premultiplied: false,
            };
            pixels.light(
                hub,
                (halo * 0.9, halo * 0.9),
                &[(0.0, alpha(look.accent, 0.42 * look.bloom)), (1.0, 0)],
            );
            self.rooms = Some((key, room, charged));
        }
        self.rooms
            .as_ref()
            .map_or((&[], &[]), |(_, room, charged)| (room, charged))
    }
}

/// Paints one frame of the scene. Answers whether the frame reached the window.
pub(super) fn paint(ui: &Ui, stage: &mut Stage, dc: HDC, client: RECT, scene: &Scene) -> bool {
    let size = (client.right, client.bottom);
    let scale = ui.dpi_scale();
    let (mut canvas, surface) = match stage.frame.take() {
        Some(frame) if (frame.1.width, frame.1.height) == size => frame,
        _ => {
            let Some(surface) = Surface::new(size.0, size.1) else {
                return false;
            };
            let Some(canvas) = Canvas::open(&surface) else {
                return false;
            };
            (canvas, surface)
        }
    };
    let look = Look::new(ui);
    canvas.begin(scale);
    scene.draw(
        &mut canvas,
        &look,
        (ui.t("app_title"), ui.t("tagline")),
        stage.rooms(scene, &look, size, scale),
        ui.workspace.as_ref(),
    );
    canvas.finish();
    let presented = surface.blit(dc);
    stage.frame = Some((canvas, surface));
    presented
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::presentation::Splash;
    use std::time::{Duration, Instant};

    const SIZES: [(f32, f32); 3] = [(680.0, 720.0), (1280.0, 900.0), (520.0, 300.0)];

    #[test]
    fn the_workspace_stays_hidden_until_the_iris() {
        for (width, height) in SIZES {
            for elapsed in [0.0, 15.0, 400.0, 900.0, OPEN_START - ARTWORK_START - 1.0] {
                assert!(Scene::new(elapsed, 0.0, width, height).content().is_none());
            }
            let (_, scale) = Scene::new(1450.0, 0.0, width, height).content().unwrap();
            assert!((1.0 - CONTENT_DEPTH..1.0).contains(&scale));
            let (hub, scale) = Scene::new(DURATION_MS, 0.0, width, height)
                .content()
                .unwrap();
            assert_eq!((hub.0, scale), (width * 0.5, 1.0));
        }
    }

    #[test]
    fn the_scene_stays_centred_in_any_window() {
        for (width, height) in SIZES {
            let scene = Scene::new(0.0, 0.0, width, height);
            assert_eq!(scene.hub().0, width * 0.5);
            if height >= BLOCK {
                assert!((2.0 * scene.top + BLOCK - height).abs() < 0.01);
            } else {
                assert_eq!(scene.top, 0.0);
            }
        }
    }

    #[test]
    fn a_late_paint_does_not_extend_the_intro() {
        let start = Instant::now();
        let splash = Splash::Live {
            first_frame: Some(start),
            dismissed: None,
        };
        assert!(!splash.finished(start + Duration::from_millis(250)));
        assert!(!splash.finished(start + Duration::from_millis(DURATION_MS as u64 - 1)));
        assert!(splash.finished(start + Duration::from_millis(DURATION_MS as u64)));
        // A frame painted long after the end shows the end, not a later stage.
        let late = splash.time(start + Duration::from_secs(3)).as_secs_f32() * 1000.0;
        let (_, scale) = Scene::new(late, 0.0, 680.0, 720.0).content().unwrap();
        assert_eq!(scale, 1.0);
    }

    #[test]
    fn a_click_runs_the_ending_at_once() {
        let start = Instant::now();
        let mut splash = Splash::Live {
            first_frame: Some(start),
            dismissed: None,
        };
        let click = start + Duration::from_millis(300);
        splash.dismiss(click);
        // A second click does not restart the ending.
        splash.dismiss(click + Duration::from_millis(100));
        let halfway = click + Duration::from_millis(DISMISS_MS as u64 / 2);
        let dismissed = splash.dismissal(halfway);
        assert!((0.4..0.6).contains(&dismissed));
        let elapsed = splash.time(halfway).as_secs_f32() * 1000.0;
        let (_, scale) = Scene::new(elapsed, dismissed, 680.0, 720.0)
            .content()
            .unwrap();
        assert!((1.0 - CONTENT_DEPTH..1.0).contains(&scale));
        assert!(!splash.finished(click + Duration::from_millis(DISMISS_MS as u64 - 1)));
        assert!(splash.finished(click + Duration::from_millis(DISMISS_MS as u64)));
    }

    #[test]
    fn the_door_unlocks_before_it_charges_and_opens() {
        // Every bolt has left the seam by the time the steel is fully charged.
        for index in 0..BOLTS {
            assert!(bolt_start(index) + BOLT_TRAVEL <= CHARGE[1] + 40.0);
        }
        assert_eq!(dial_angle(DIAL_RETURN.1), DIAL_FINAL);
        assert_eq!(wheel_angle(WHEEL_TURN.1), 0.0);
        assert!(CHARGE[3] <= SWING.0 && SWING.0 < OPEN_START);
    }
}
