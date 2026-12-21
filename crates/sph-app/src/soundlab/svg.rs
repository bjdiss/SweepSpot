//! Reusable SVG path & bilinear wave-field primitives shared across all Learning labs.

use std::fmt::Write;

use slint::{Color, Image, Rgba8Pixel, SharedPixelBuffer};

use super::catalog::{Pal, MINI_H, MINI_W, STAGE_H, STAGE_W};
use crate::{LearningLayer, LearningNode, LearningPill, LearningTick};

#[derive(Default)]
pub struct SvgBuf {
    s: String,
}

impl SvgBuf {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_capacity(cap: usize) -> Self {
        Self { s: String::with_capacity(cap) }
    }

    pub fn move_to(&mut self, x: f64, y: f64) {
        let _ = write!(self.s, "M {:.1} {:.1} ", x, y);
    }

    pub fn line_to(&mut self, x: f64, y: f64) {
        let _ = write!(self.s, "L {:.1} {:.1} ", x, y);
    }

    pub fn line(&mut self, x0: f64, y0: f64, x1: f64, y1: f64) {
        self.move_to(x0, y0);
        self.line_to(x1, y1);
    }

    pub fn rect(&mut self, x: f64, y: f64, w: f64, h: f64) {
        let _ = write!(
            self.s,
            "M {:.1} {:.1} L {:.1} {:.1} L {:.1} {:.1} L {:.1} {:.1} Z ",
            x,
            y,
            x + w,
            y,
            x + w,
            y + h,
            x,
            y + h
        );
    }

    pub fn dashed_line(&mut self, x0: f64, y0: f64, x1: f64, y1: f64, dash: f64, gap: f64) {
        let dx = x1 - x0;
        let dy = y1 - y0;
        let len = dx.hypot(dy);
        if len < 0.5 {
            return;
        }
        let ux = dx / len;
        let uy = dy / len;
        let mut t = 0.0;
        let step = (dash + gap).max(1.0);
        while t < len {
            let t1 = (t + dash).min(len);
            self.line(x0 + ux * t, y0 + uy * t, x0 + ux * t1, y0 + uy * t1);
            t += step;
        }
    }

    /// Draw a smooth continuous circle (or clipped to `[xmin..=xmax, ymin..=ymax]`).
    /// Sound waves stay clean solid translucent strokes rather than stippled/checkered dashes.
    pub fn circle_clipped(&mut self, cx: f64, cy: f64, r: f64, segs: usize, _dashed: bool, clip: (f64, f64, f64, f64)) {
        if r < 2.0 {
            return;
        }
        let (x0, y0, x1, y1) = clip;
        let segs = segs.max(72);
        let mut drawing = false;
        for i in 0..=segs {
            let a = (i as f64 / segs as f64) * std::f64::consts::TAU;
            let px = cx + r * a.cos();
            let py = cy + r * a.sin();
            let inside = px >= x0 && px <= x1 && py >= y0 && py <= y1;
            if inside {
                if !drawing {
                    self.move_to(px, py);
                    drawing = true;
                } else {
                    self.line_to(px, py);
                }
            } else {
                drawing = false;
            }
        }
    }

    pub fn circle(&mut self, cx: f64, cy: f64, r: f64, segs: usize) {
        let mut started = false;
        for i in 0..=segs {
            let a = (i as f64 / segs as f64) * std::f64::consts::TAU;
            let px = cx + r * a.cos();
            let py = cy + r * a.sin();
            if !started {
                self.move_to(px, py);
                started = true;
            } else {
                self.line_to(px, py);
            }
        }
    }

    /// Smooth continuous sine wave ribbon inside a horizontal plot box.
    #[allow(clippy::too_many_arguments)]
    pub fn sine_wave(
        &mut self,
        x0: f64,
        x1: f64,
        mid_y: f64,
        amp_px: f64,
        cycles: f64,
        phase: f64,
        steps: usize,
        _dashed: bool,
    ) {
        let w = x1 - x0;
        for i in 0..=steps {
            let t = i as f64 / steps as f64;
            let px = x0 + t * w;
            let py = mid_y - (t * std::f64::consts::TAU * cycles - phase).sin() * amp_px;
            if i == 0 {
                self.move_to(px, py);
            } else {
                self.line_to(px, py);
            }
        }
    }

    pub fn polyline(&mut self, pts: &[(f64, f64)], dashed: bool) {
        if pts.is_empty() {
            return;
        }
        let mut drawing = false;
        for (i, &(x, y)) in pts.iter().enumerate() {
            let on = !dashed || (i % 3 != 2);
            if on {
                if !drawing {
                    self.move_to(x, y);
                    drawing = true;
                } else {
                    self.line_to(x, y);
                }
            } else {
                drawing = false;
            }
        }
    }

    pub fn hatch_top_wall(&mut self, x0: f64, x1: f64, y_face: f64, size: f64, step: f64) {
        let mut x = x0;
        while x < x1 {
            self.line(x, y_face, x + size, y_face - size);
            x += step;
        }
    }

    pub fn hatch_left_wall(&mut self, y0: f64, y1: f64, x_face: f64, size: f64, step: f64) {
        let mut y = y0;
        while y < y1 {
            self.line(x_face, y, x_face - size, y + size);
            y += step;
        }
    }

    pub fn grid(&mut self, x0: f64, y0: f64, x1: f64, y1: f64, step: f64) {
        let mut x = x0;
        while x <= x1 + 0.1 {
            self.line(x, y0, x, y1);
            x += step;
        }
        let mut y = y0;
        while y <= y1 + 0.1 {
            self.line(x0, y, x1, y);
            y += step;
        }
    }

    pub fn finish(self) -> String {
        self.s
    }
}

pub fn stroke_layer(commands: String, stroke: Color, width: f32, opacity: f32) -> LearningLayer {
    LearningLayer { commands: commands.into(), stroke, fill: Pal::transparent(), stroke_width: width, opacity }
}

pub fn fill_layer(commands: String, fill: Color, opacity: f32) -> LearningLayer {
    LearningLayer { commands: commands.into(), stroke: Pal::transparent(), fill, stroke_width: 0.0, opacity }
}

#[allow(clippy::too_many_arguments)]
pub fn stage_node(
    kind: i32,
    px: f64,
    py: f64,
    pw: f64,
    ph: f64,
    label: &str,
    tint: Color,
    pulse: f64,
    opacity: f64,
) -> LearningNode {
    LearningNode {
        kind,
        nx: (px / STAGE_W) as f32,
        ny: (py / STAGE_H) as f32,
        nw: (pw / STAGE_W) as f32,
        nh: (ph / STAGE_H) as f32,
        label: label.into(),
        tint,
        pulse: pulse as f32,
        opacity: opacity as f32,
    }
}

pub fn stage_pill(px: f64, py: f64, text: impl Into<slint::SharedString>, tint: Color) -> LearningPill {
    LearningPill { nx: (px / STAGE_W) as f32, ny: (py / STAGE_H) as f32, text: text.into(), tint, align_right: false }
}

pub fn x_tick(px: f64, label: impl Into<slint::SharedString>) -> LearningTick {
    LearningTick { pos: (px / MINI_W) as f32, label: label.into() }
}

pub fn y_tick(py: f64, label: impl Into<slint::SharedString>) -> LearningTick {
    LearningTick { pos: (py / MINI_H) as f32, label: label.into() }
}

/// Draw standard mini chart frame (left pad 32, right 10, top 10, bottom 18 in 440×120 viewbox).
pub fn chart_frame() -> (f64, f64, f64, f64) {
    (34.0, 10.0, MINI_W - 10.0, MINI_H - 20.0)
}

pub fn blend_rgb(base: (u8, u8, u8), tint: Color, alpha: f64) -> Rgba8Pixel {
    let a = alpha.clamp(0.0, 1.0);
    let r = (base.0 as f64 * (1.0 - a) + tint.red() as f64 * a).round() as u8;
    let g = (base.1 as f64 * (1.0 - a) + tint.green() as f64 * a).round() as u8;
    let b = (base.2 as f64 * (1.0 - a) + tint.blue() as f64 * a).round() as u8;
    Rgba8Pixel { r, g, b, a: 255 }
}

pub fn new_field_image(w: u32, h: u32, fill: impl Fn(f64, f64) -> Rgba8Pixel) -> Image {
    let mut buf = SharedPixelBuffer::<Rgba8Pixel>::new(w, h);
    let slice = buf.make_mut_slice();
    for y in 0..h {
        let ny = (y as f64 + 0.5) / h as f64;
        for x in 0..w {
            let nx = (x as f64 + 0.5) / w as f64;
            slice[(y * w + x) as usize] = fill(nx, ny);
        }
    }
    Image::from_rgba8(buf)
}
