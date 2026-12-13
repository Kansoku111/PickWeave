//! Drawing in logical coordinates on a tiny-skia pixmap, with text from Windows' own fonts
//! (read at run time, nothing is shipped).  The pixel buffer is BGRA, ready for GDI: red and
//! blue are swapped when a colour is handed to tiny-skia.

use std::collections::HashMap;
use std::sync::OnceLock;

use tiny_skia::*;

// ------------------------------------------------------------------ rectangles

/// A rectangle with the slicing operations the layout is written in.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct R {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl R {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> R {
        R { x, y, w, h }
    }
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
    pub fn cx(&self) -> f32 {
        self.x + self.w * 0.5
    }
    pub fn cy(&self) -> f32 {
        self.y + self.h * 0.5
    }
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }
    pub fn reduced(&self, dx: f32, dy: f32) -> R {
        R::new(
            self.x + dx,
            self.y + dy,
            (self.w - 2.0 * dx).max(0.0),
            (self.h - 2.0 * dy).max(0.0),
        )
    }
    pub fn expanded(&self, d: f32) -> R {
        R::new(self.x - d, self.y - d, self.w + 2.0 * d, self.h + 2.0 * d)
    }
    pub fn take_left(&mut self, w: f32) -> R {
        let w = w.min(self.w);
        let cut = R::new(self.x, self.y, w, self.h);
        self.x += w;
        self.w -= w;
        cut
    }
    pub fn take_right(&mut self, w: f32) -> R {
        let w = w.min(self.w);
        self.w -= w;
        R::new(self.x + self.w, self.y, w, self.h)
    }
    pub fn take_top(&mut self, h: f32) -> R {
        let h = h.min(self.h);
        let cut = R::new(self.x, self.y, self.w, h);
        self.y += h;
        self.h -= h;
        cut
    }
    pub fn take_bottom(&mut self, h: f32) -> R {
        let h = h.min(self.h);
        self.h -= h;
        R::new(self.x, self.y + self.h, self.w, h)
    }
}

// ------------------------------------------------------------------ colours

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct C {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: f32,
}

pub const fn rgb(v: u32) -> C {
    C {
        r: (v >> 16) as u8,
        g: (v >> 8) as u8,
        b: v as u8,
        a: 1.0,
    }
}

impl C {
    pub fn a(self, a: f32) -> C {
        C {
            a: a.clamp(0.0, 1.0),
            ..self
        }
    }
    /// towards `other` by `t`
    pub fn mix(self, other: C, t: f32) -> C {
        let f = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
        C {
            r: f(self.r, other.r),
            g: f(self.g, other.g),
            b: f(self.b, other.b),
            a: self.a + (other.a - self.a) * t,
        }
    }
    fn skia(self) -> Color {
        Color::from_rgba8(
            self.b,
            self.g,
            self.r,
            (self.a.clamp(0.0, 1.0) * 255.0).round() as u8,
        )
    }
}

pub const WHITE: C = rgb(0xffffff);
pub const BLACK: C = rgb(0x000000);
pub const BG_TOP: C = rgb(0x262a31);
pub const BG_BOTTOM: C = rgb(0x101216);
pub const INK: C = rgb(0xf5f6fa);
pub const MUTED: C = rgb(0xb6bdcb);
pub const AMBER: C = rgb(0xffce78);
pub const ACCENT: C = rgb(0xfb7fa4);
pub const HIGHLIGHT: C = rgb(0xffc0cb);
pub const SHADE: C = rgb(0xd35c91);
pub const CORAL: C = rgb(0xffac7f);

// ------------------------------------------------------------------ fonts

/// Sizes are given as line heights; this turns them into the em size of Segoe UI.
const EM: f32 = 0.752;
/// baseline below the middle of the line, in em
const BASELINE: f32 = 0.36;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Face {
    Light,
    Regular,
    Semibold,
}

fn open(names: &[&str]) -> Option<fontdue::Font> {
    let dir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into()) + "\\Fonts\\";
    names.iter().find_map(|n| {
        let bytes = std::fs::read(format!("{dir}{n}")).ok()?;
        fontdue::Font::from_bytes(bytes, fontdue::FontSettings::default()).ok()
    })
}

fn latin(face: Face) -> Option<&'static fontdue::Font> {
    static FACES: [OnceLock<Option<fontdue::Font>>; 3] =
        [OnceLock::new(), OnceLock::new(), OnceLock::new()];
    let names: &[&str] = match face {
        Face::Light => &["segoeuil.ttf", "segoeui.ttf", "arial.ttf"],
        Face::Regular => &["segoeui.ttf", "arial.ttf"],
        Face::Semibold => &["seguisb.ttf", "segoeuib.ttf", "arialbd.ttf"],
    };
    FACES[face as usize].get_or_init(|| open(names)).as_ref()
}

/// Loaded when Japanese text is first drawn (tooltips, help, preset names).
fn japanese() -> Option<&'static fontdue::Font> {
    static FACE: OnceLock<Option<fontdue::Font>> = OnceLock::new();
    FACE.get_or_init(|| open(&["YuGothM.ttc", "meiryo.ttc", "msgothic.ttc"]))
        .as_ref()
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct GlyphKey {
    ch: char,
    quarter_px: u32,
    face: Face,
}

#[derive(Default)]
struct Glyphs(HashMap<GlyphKey, (fontdue::Metrics, Vec<u8>)>);

impl Glyphs {
    fn get(&mut self, ch: char, px: f32, face: Face) -> Option<&(fontdue::Metrics, Vec<u8>)> {
        let key = GlyphKey {
            ch,
            quarter_px: (px * 4.0).round() as u32,
            face,
        };
        if !self.0.contains_key(&key) {
            let first = latin(face);
            let font = match first {
                Some(f) if f.lookup_glyph_index(ch) != 0 || ch == ' ' => f,
                _ => japanese().or(first)?,
            };
            if self.0.len() > 6000 {
                self.0.clear(); // many window sizes were visited
            }
            self.0
                .insert(key, font.rasterize(ch, key.quarter_px as f32 * 0.25));
        }
        self.0.get(&key)
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Align {
    Left,
    Centre,
    Right,
}

// ------------------------------------------------------------------ paths

pub fn path(points: &[(f32, f32)], close: bool) -> Option<Path> {
    let mut pb = PathBuilder::new();
    let (first, rest) = points.split_first()?;
    pb.move_to(first.0, first.1);
    for p in rest {
        pb.line_to(p.0, p.1);
    }
    if close {
        pb.close();
    }
    pb.finish()
}

/// corner radii: top left, top right, bottom right, bottom left
pub fn rounded(r: R, k: [f32; 4]) -> Option<Path> {
    if r.w <= 0.0 || r.h <= 0.0 {
        return None;
    }
    let limit = (r.w * 0.5).min(r.h * 0.5);
    let [tl, tr, br, bl] = k.map(|v| v.min(limit).max(0.0));
    // cubic circle approximation
    const Q: f32 = 0.4477;
    let (x0, y0, x1, y1) = (r.x, r.y, r.right(), r.bottom());
    let mut pb = PathBuilder::new();
    pb.move_to(x0 + tl, y0);
    pb.line_to(x1 - tr, y0);
    pb.cubic_to(x1 - tr * Q, y0, x1, y0 + tr * Q, x1, y0 + tr);
    pb.line_to(x1, y1 - br);
    pb.cubic_to(x1, y1 - br * Q, x1 - br * Q, y1, x1 - br, y1);
    pb.line_to(x0 + bl, y1);
    pb.cubic_to(x0 + bl * Q, y1, x0, y1 - bl * Q, x0, y1 - bl);
    pb.line_to(x0, y0 + tl);
    pb.cubic_to(x0, y0 + tl * Q, x0 + tl * Q, y0, x0 + tl, y0);
    pb.close();
    pb.finish()
}

/// Angles in radians, 0 = three o'clock, clockwise on screen.
pub fn arc(cx: f32, cy: f32, radius: f32, a0: f32, a1: f32) -> Option<Path> {
    let n = (((a1 - a0).abs() / 0.06).ceil() as usize).max(2);
    let points: Vec<(f32, f32)> = (0..=n)
        .map(|i| {
            let a = a0 + (a1 - a0) * i as f32 / n as f32;
            (cx + radius * a.cos(), cy + radius * a.sin())
        })
        .collect();
    path(&points, false)
}

// ------------------------------------------------------------------ canvas

pub struct Canvas {
    pub pix: Pixmap,
    pub scale: f32,
    glyphs: Glyphs,
}

impl Canvas {
    pub fn new(width: u32, height: u32, scale: f32) -> Canvas {
        Canvas {
            pix: Pixmap::new(width.max(1), height.max(1)).expect("canvas"),
            scale,
            glyphs: Glyphs::default(),
        }
    }

    /// A new size; the glyph cache stays.
    pub fn resize(&mut self, width: u32, height: u32, scale: f32) {
        if self.pix.width() != width.max(1) || self.pix.height() != height.max(1) {
            self.pix = Pixmap::new(width.max(1), height.max(1)).expect("canvas");
        }
        self.scale = scale;
    }

    fn t(&self) -> Transform {
        Transform::from_scale(self.scale, self.scale)
    }

    fn paint(shader: Shader) -> Paint {
        Paint {
            shader,
            anti_alias: true,
            ..Default::default()
        }
    }

    pub fn fill(&mut self, p: &Path, c: C) {
        let t = self.t();
        self.pix.fill_path(
            p,
            &Self::paint(Shader::SolidColor(c.skia())),
            FillRule::Winding,
            t,
            None,
        );
    }

    /// a linear gradient from (x0, y0) to (x1, y1)
    pub fn fill_gradient(&mut self, p: &Path, from: (f32, f32), c0: C, to: (f32, f32), c1: C) {
        let shader = LinearGradient::new(
            Point::from_xy(from.0, from.1),
            Point::from_xy(to.0, to.1),
            vec![
                GradientStop::new(0.0, c0.skia()),
                GradientStop::new(1.0, c1.skia()),
            ],
            SpreadMode::Pad,
            Transform::identity(),
        )
        .unwrap_or(Shader::SolidColor(c0.skia()));
        let t = self.t();
        self.pix
            .fill_path(p, &Self::paint(shader), FillRule::Winding, t, None);
    }

    fn linear(from: (f32, f32), to: (f32, f32), stops: &[(f32, C)]) -> Shader<'static> {
        LinearGradient::new(
            Point::from_xy(from.0, from.1),
            Point::from_xy(to.0, to.1),
            stops
                .iter()
                .map(|&(at, c)| GradientStop::new(at, c.skia()))
                .collect(),
            SpreadMode::Pad,
            Transform::identity(),
        )
        .unwrap_or(Shader::SolidColor(stops[0].1.skia()))
    }

    pub fn fill_stops(&mut self, p: &Path, from: (f32, f32), to: (f32, f32), stops: &[(f32, C)]) {
        let t = self.t();
        self.pix.fill_path(
            p,
            &Self::paint(Self::linear(from, to, stops)),
            FillRule::Winding,
            t,
            None,
        );
    }

    pub fn stroke_stops(
        &mut self,
        p: &Path,
        width: f32,
        from: (f32, f32),
        to: (f32, f32),
        stops: &[(f32, C)],
    ) {
        let t = self.t();
        let s = Stroke {
            width,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Default::default()
        };
        self.pix
            .stroke_path(p, &Self::paint(Self::linear(from, to, stops)), &s, t, None);
    }

    /// a round gradient: the stops go from the centre (0) to the radius (1)
    pub fn fill_radial(&mut self, p: &Path, centre: (f32, f32), radius: f32, stops: &[(f32, C)]) {
        let point = Point::from_xy(centre.0, centre.1);
        let shader = RadialGradient::new(
            point,
            point,
            radius,
            stops
                .iter()
                .map(|&(at, c)| GradientStop::new(at, c.skia()))
                .collect(),
            SpreadMode::Pad,
            Transform::identity(),
        )
        .unwrap_or(Shader::SolidColor(stops[0].1.skia()));
        let t = self.t();
        self.pix
            .fill_path(p, &Self::paint(shader), FillRule::Winding, t, None);
    }

    /// a soft round light or shadow
    pub fn glow(&mut self, cx: f32, cy: f32, radius: f32, c: C) {
        if let Some(p) = PathBuilder::from_circle(cx, cy, radius) {
            self.fill_radial(
                &p,
                (cx, cy),
                radius,
                &[(0.0, c), (0.45, c.a(c.a * 0.5)), (1.0, c.a(0.0))],
            );
        }
    }

    /// a soft shadow under a rounded panel
    pub fn shadow(&mut self, r: R, radius: f32, strength: f32) {
        for k in (1..=7).rev() {
            let d = k as f32 * 1.6;
            self.round(
                R::new(r.x - d, r.y - d + 4.0, r.w + 2.0 * d, r.h + 2.0 * d),
                radius + d,
                BLACK.a(strength / 7.0),
            );
        }
    }

    /// Put back one part of a picture of the same size (in pixels).
    pub fn restore(&mut self, from: &Pixmap, x: i32, y: i32, w: i32, h: i32) {
        if from.width() != self.pix.width() || from.height() != self.pix.height() {
            return;
        }
        let (width, height) = (self.pix.width() as i32, self.pix.height() as i32);
        let (left, right) = (x.clamp(0, width), (x + w).clamp(0, width));
        for row in y.clamp(0, height)..(y + h).clamp(0, height) {
            let part =
                (row * width + left) as usize * 4..(row * width + right.max(left)) as usize * 4;
            self.pix.data_mut()[part.clone()].copy_from_slice(&from.data()[part]);
        }
    }

    /// An upright bar with round or square ends, shaded from top to bottom.  Written straight
    /// into the pixels: the voice is some hundreds of thin bars per frame, and paths cost far
    /// more.
    pub fn bar(&mut self, r: R, round_top: bool, round_bottom: bool, top: C, bottom: C) {
        let s = self.scale;
        let (x0, x1, y0, y1) = (r.x * s, r.right() * s, r.y * s, r.bottom() * s);
        // also false for anything that is not a number
        if !(x1 > x0 && y1 > y0) {
            return;
        }
        let half = (x1 - x0) * 0.5;
        let ends = if round_top && round_bottom { 2.0 } else { 1.0 };
        let radius = half.min((y1 - y0) / ends);
        let (width, height) = (self.pix.width() as usize, self.pix.height() as usize);
        // negative numbers become 0 here
        let columns = (x0.floor() as usize).min(width)..(x1.ceil() as usize).min(width);
        let rows = (y0.floor() as usize).min(height)..(y1.ceil() as usize).min(height);
        let data = self.pix.data_mut();
        for row in rows {
            let y = row as f32 + 0.5;
            let colour = top.mix(bottom, ((y - y0) / (y1 - y0)).clamp(0.0, 1.0));
            let cap = if round_top && y < y0 + radius {
                Some(y0 + radius)
            } else if round_bottom && y > y1 - radius {
                Some(y1 - radius)
            } else {
                None
            };
            let tall = (y1.min(row as f32 + 1.0) - y0.max(row as f32)).clamp(0.0, 1.0);
            for column in columns.clone() {
                let covered = match cap {
                    Some(centre) => {
                        let dx =
                            ((column as f32 + 0.5 - (x0 + half)).abs() - (half - radius)).max(0.0);
                        let dy = y - centre;
                        (0.5 + radius - (dx * dx + dy * dy).sqrt()).clamp(0.0, 1.0)
                    }
                    None => {
                        tall * (x1.min(column as f32 + 1.0) - x0.max(column as f32)).clamp(0.0, 1.0)
                    }
                };
                let a = (colour.a * covered * 255.0 + 0.5) as u32;
                if a == 0 {
                    continue;
                }
                let at = (row * width + column) * 4;
                // the picture is BGRA
                for (to, from) in data[at..at + 4]
                    .iter_mut()
                    .zip([colour.b, colour.g, colour.r, 255])
                {
                    *to = ((from as u32 * a + *to as u32 * (255 - a) + 127) / 255) as u8;
                }
            }
        }
    }

    /// A level picture, one pixel column at a time, written straight into the pixels (paths
    /// over hundreds of points cost far more).  `heights(x)` gives, for a logical x, the top of
    /// the band and the top of the fill below it (logical y), or None where there is nothing.
    /// The band is one colour; the fill goes from `top` at `from_y` to `bottom` at `floor`,
    /// with a line of `edge` along its top.
    #[allow(clippy::too_many_arguments)]
    pub fn columns(
        &mut self,
        x0: f32,
        x1: f32,
        from_y: f32,
        floor: f32,
        heights: impl Fn(f32) -> Option<(f32, f32)>,
        band: C,
        top: C,
        bottom: C,
        edge: C,
    ) {
        let s = self.scale;
        let (width, height) = (self.pix.width() as usize, self.pix.height() as usize);
        let floor_d = (floor * s).min(height as f32);
        if floor_d.is_nan() || floor_d <= 0.0 {
            return;
        }
        let rows = floor_d.ceil() as usize;
        // the colour of the fill on each row
        let shade: Vec<C> = (0..rows)
            .map(|row| {
                top.mix(
                    bottom,
                    (((row as f32 + 0.5) / s - from_y) / (floor - from_y)).clamp(0.0, 1.0),
                )
            })
            .collect();
        let data = self.pix.data_mut();
        let blend = |data: &mut [u8], at: usize, c: C, cover: f32| {
            let a = (c.a * cover * 255.0 + 0.5) as u32;
            if a == 0 {
                return;
            }
            // the picture is BGRA
            for (to, from) in data[at..at + 4].iter_mut().zip([c.b, c.g, c.r, 255]) {
                *to = ((from as u32 * a + *to as u32 * (255 - a) + 127) / 255) as u8;
            }
        };
        for column in
            ((x0 * s).floor().max(0.0) as usize)..((x1 * s).ceil().max(0.0) as usize).min(width)
        {
            let Some((band_top, fill_top)) = heights((column as f32 + 0.5) / s) else {
                continue;
            };
            let (a, b) = (band_top * s, fill_top.max(band_top) * s);
            if a.is_nan() || a >= floor_d {
                continue;
            }
            let first = a.max(0.0).floor() as usize;
            for (row, fill) in shade.iter().enumerate().skip(first) {
                let (y0, y1) = (row as f32, row as f32 + 1.0);
                let at = (row * width + column) * 4;
                // how much of this pixel the band and the fill cover
                let band_cover = (y1.min(b) - y0.max(a)).clamp(0.0, 1.0);
                let fill_cover = (y1 - y0.max(b)).clamp(0.0, 1.0) * (floor_d - y0).clamp(0.0, 1.0);
                if band_cover > 0.0 {
                    blend(data, at, band, band_cover);
                }
                if fill_cover > 0.0 {
                    let c = if y0 < b + s { edge } else { *fill };
                    blend(data, at, c, fill_cover);
                }
            }
        }
    }

    /// Start again from a picture of the same size.
    pub fn blit(&mut self, from: &Pixmap) {
        self.pix.data_mut().copy_from_slice(from.data());
    }

    /// Noise of one step up and down, so that the slow gradients do not show bands.
    pub fn dither(&mut self) {
        let mut seed = 0x2545_F491u32;
        for p in self.pix.data_mut().as_chunks_mut::<4>().0 {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let d = (seed % 3) as i32 - 1;
            for v in &mut p[..3] {
                *v = (*v as i32 + d).clamp(0, 255) as u8;
            }
        }
    }

    pub fn stroke(&mut self, p: &Path, c: C, width: f32) {
        let t = self.t();
        let s = Stroke {
            width,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Default::default()
        };
        self.pix
            .stroke_path(p, &Self::paint(Shader::SolidColor(c.skia())), &s, t, None);
    }

    pub fn dashed(
        &mut self,
        from: (f32, f32),
        to: (f32, f32),
        c: C,
        width: f32,
        on: f32,
        off: f32,
    ) {
        let Some(p) = path(&[from, to], false) else {
            return;
        };
        let t = self.t();
        let s = Stroke {
            width,
            dash: StrokeDash::new(vec![on, off], 0.0),
            ..Default::default()
        };
        self.pix
            .stroke_path(&p, &Self::paint(Shader::SolidColor(c.skia())), &s, t, None);
    }

    pub fn rect(&mut self, r: R, c: C) {
        if r.w <= 0.0 || r.h <= 0.0 {
            return;
        }
        if let Some(rect) = Rect::from_xywh(r.x, r.y, r.w, r.h) {
            let t = self.t();
            self.pix
                .fill_rect(rect, &Self::paint(Shader::SolidColor(c.skia())), t, None);
        }
    }

    pub fn round(&mut self, r: R, radius: f32, c: C) {
        if let Some(p) = rounded(r, [radius; 4]) {
            self.fill(&p, c);
        }
    }

    /// top to bottom
    pub fn round_gradient(&mut self, r: R, radius: f32, top: C, bottom: C) {
        if let Some(p) = rounded(r, [radius; 4]) {
            self.fill_gradient(&p, (r.x, r.y), top, (r.x, r.bottom()), bottom);
        }
    }

    pub fn outline(&mut self, r: R, radius: f32, c: C, width: f32) {
        if let Some(p) = rounded(r.reduced(width * 0.5, width * 0.5), [radius; 4]) {
            self.stroke(&p, c, width);
        }
    }

    pub fn circle(&mut self, cx: f32, cy: f32, radius: f32, c: C) {
        if let Some(p) = PathBuilder::from_circle(cx, cy, radius) {
            self.fill(&p, c);
        }
    }

    pub fn ring(&mut self, cx: f32, cy: f32, radius: f32, c: C, width: f32) {
        if let Some(p) = PathBuilder::from_circle(cx, cy, radius) {
            self.stroke(&p, c, width);
        }
    }

    // -------------------------------------------------------------- text

    pub fn text_width(&mut self, s: &str, size: f32, face: Face) -> f32 {
        let px = size * EM * self.scale;
        let w: f32 = s
            .chars()
            .filter_map(|ch| self.glyphs.get(ch, px, face).map(|g| g.0.advance_width))
            .sum();
        w / self.scale
    }

    /// One line, vertically centred in `r`; text that does not fit ends in an ellipsis.
    pub fn text(&mut self, s: &str, r: R, size: f32, face: Face, c: C, align: Align) {
        let mut shown = std::borrow::Cow::Borrowed(s);
        let mut width = self.text_width(s, size, face);
        if width > r.w + 0.5 {
            let mut chars: Vec<char> = s.chars().collect();
            while !chars.is_empty() {
                chars.pop();
                let candidate: String = chars.iter().chain(['…'].iter()).collect();
                width = self.text_width(&candidate, size, face);
                if width <= r.w + 0.5 {
                    shown = candidate.into();
                    break;
                }
            }
        }
        let x = match align {
            Align::Left => r.x,
            Align::Centre => r.cx() - width * 0.5,
            Align::Right => r.right() - width,
        };
        self.glyph_run(&shown, x, r.cy(), size, face, c, 0.0);
    }

    /// Letter-spaced capitals for names: `space` is added between the letters.
    pub fn caps(&mut self, s: &str, r: R, size: f32, c: C, align: Align, space: f32) {
        let s = s.to_uppercase();
        let width = self.text_width(&s, size, Face::Semibold)
            + space * s.chars().count().saturating_sub(1) as f32;
        let x = match align {
            Align::Left => r.x,
            Align::Centre => r.cx() - width * 0.5,
            Align::Right => r.right() - width,
        };
        self.glyph_run(&s, x, r.cy(), size, Face::Semibold, c, space);
    }

    #[allow(clippy::too_many_arguments)]
    fn glyph_run(&mut self, s: &str, x: f32, cy: f32, size: f32, face: Face, c: C, space: f32) {
        let px = size * EM * self.scale;
        let baseline = ((cy * self.scale) + BASELINE * px).round();
        let mut pen = x * self.scale;
        let (pw, ph) = (self.pix.width() as i32, self.pix.height() as i32);
        for ch in s.chars() {
            let Some((m, bitmap)) = self.glyphs.get(ch, px, face) else {
                continue;
            };
            let gx = (pen + m.xmin as f32).round() as i32;
            let gy = baseline as i32 - m.height as i32 - m.ymin;
            let data = self.pix.data_mut();
            for row in 0..m.height as i32 {
                let y = gy + row;
                if y < 0 || y >= ph {
                    continue;
                }
                for col in 0..m.width as i32 {
                    let px_x = gx + col;
                    if px_x < 0 || px_x >= pw {
                        continue;
                    }
                    let cover = bitmap[(row * m.width as i32 + col) as usize] as f32 / 255.0 * c.a;
                    if cover <= 0.0 {
                        continue;
                    }
                    let at = ((y * pw + px_x) * 4) as usize;
                    for (k, v) in [c.b, c.g, c.r].into_iter().enumerate() {
                        data[at + k] =
                            (v as f32 * cover + data[at + k] as f32 * (1.0 - cover)).round() as u8;
                    }
                    data[at + 3] =
                        (255.0 * cover + data[at + 3] as f32 * (1.0 - cover)).round() as u8;
                }
            }
            pen += m.advance_width + space * self.scale;
        }
    }

    /// Lines no wider than `max_width`.  Words in Latin script stay whole; Japanese breaks
    /// between any two characters, except before closing punctuation.
    pub fn wrap(&mut self, s: &str, size: f32, max_width: f32) -> Vec<String> {
        const NOT_FIRST: &str = "、。，．）」』】！？：；・ー%％";
        let mut lines = Vec::new();
        for paragraph in s.split('\n') {
            let mut pieces: Vec<String> = Vec::new();
            let mut word = String::new();
            for ch in paragraph.chars() {
                if ch.is_ascii() && ch != ' ' {
                    word.push(ch);
                    continue;
                }
                if !word.is_empty() {
                    pieces.push(std::mem::take(&mut word));
                }
                match pieces.last_mut() {
                    Some(last) if NOT_FIRST.contains(ch) => last.push(ch),
                    _ => pieces.push(ch.to_string()),
                }
            }
            if !word.is_empty() {
                pieces.push(word);
            }
            let mut line = String::new();
            for piece in pieces {
                let candidate = format!("{line}{piece}");
                if !line.is_empty() && self.text_width(&candidate, size, Face::Regular) > max_width
                {
                    lines.push(line.trim_end().to_string());
                    line = piece.trim_start().to_string();
                } else {
                    line = candidate;
                }
            }
            lines.push(line.trim_end().to_string());
        }
        lines
    }

    /// The picture as RGBA for a PNG file.
    pub fn to_rgba(&self) -> Pixmap {
        let mut out = self.pix.clone();
        for p in out.data_mut().as_chunks_mut::<4>().0 {
            p.swap(0, 2);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rectangles_slice_like_the_layout_expects() {
        let mut r = R::new(10.0, 20.0, 100.0, 50.0);
        assert_eq!(r.take_left(30.0), R::new(10.0, 20.0, 30.0, 50.0));
        assert_eq!(r.take_right(20.0), R::new(90.0, 20.0, 20.0, 50.0));
        assert_eq!(r.take_top(200.0), R::new(40.0, 20.0, 50.0, 50.0));
        assert_eq!(r.h, 0.0);
    }

    #[cfg(windows)]
    #[test]
    fn wrapped_japanese_stays_inside_the_width() {
        let mut c = Canvas::new(10, 10, 1.0);
        let text = "Depth: 効き具合。OTT と同じく全帯域のゲイン（上方・下方・メイクアップ）を dB で縮める。\n0% で素通し";
        let lines = c.wrap(text, 12.5, 200.0);
        assert!(lines.len() >= 4);
        for l in &lines {
            assert!(c.text_width(l, 12.5, Face::Regular) <= 215.0, "{l}");
            assert!(!l.starts_with('。') && !l.starts_with('）'), "{l}");
        }
        assert_eq!(
            lines.concat().replace(' ', ""),
            text.replace([' ', '\n'], "")
        );
    }
}
