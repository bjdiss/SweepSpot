//! Ceiling profiles, height/gradient queries, planes, and slope-angle conversions.

use super::{Ceiling, Point3, RidgeAxis, RoomDims, RoomPlane, RoomPlaneKind, SlopeWall};

impl RoomDims {
    /// True if the ceiling is flat (either `Ceiling::Flat` or zero slope difference).
    pub fn is_flat(&self) -> bool {
        match self.ceiling {
            Ceiling::Flat => true,
            Ceiling::Slanted { high_height, .. } => (high_height - self.height).abs() < 1e-4,
            Ceiling::Gable { peak_height, .. } => (peak_height - self.height).abs() < 1e-4,
            Ceiling::DoubleGable { flat_height, slope_run } => {
                (flat_height - self.height).abs() < 1e-4 || (slope_run > 0.0 && slope_run <= 1e-4)
            }
        }
    }

    /// Lowest ceiling height anywhere in the room, m.
    pub fn min_height(&self) -> f64 {
        match self.ceiling {
            Ceiling::Flat => self.height,
            Ceiling::Slanted { high_height, .. } => self.height.min(high_height),
            Ceiling::Gable { peak_height, .. } => self.height.min(peak_height),
            Ceiling::DoubleGable { flat_height, .. } => self.height.min(flat_height),
        }
    }

    /// Highest ceiling height anywhere in the room, m.
    pub fn max_height(&self) -> f64 {
        match self.ceiling {
            Ceiling::Flat => self.height,
            Ceiling::Slanted { high_height, .. } => self.height.max(high_height),
            Ceiling::Gable { peak_height, .. } => self.height.max(peak_height),
            Ceiling::DoubleGable { flat_height, .. } => self.height.max(flat_height),
        }
    }

    /// Volume-averaged ceiling height, m.
    pub fn mean_height(&self) -> f64 {
        let area = self.floor_area().max(1e-6);
        self.volume() / area
    }

    /// Exact flat centre deck rectangle `[x0, y0, x1, y1]` for a [`Ceiling::DoubleGable`] room,
    /// or `None` for other ceiling types (or when slopes meet at a ridge/apex).
    pub fn flat_deck_rect(&self) -> Option<[f64; 4]> {
        if let Some(s) = self.bay_split() {
            let [ox, oy] = s.origin;
            return s.main.flat_deck_rect().map(|[a, b, c, d]| [a + ox, b + oy, c + ox, d + oy]);
        }
        let r = self.normalized();
        let Ceiling::DoubleGable { slope_run, .. } = r.ceiling else {
            return None;
        };
        let x0 = slope_run;
        let x1 = r.width - slope_run;
        let y0 = slope_run;
        let y1 = r.length - slope_run;
        if x1 > x0 + 1e-4 && y1 > y0 + 1e-4 {
            Some([x0, y0, x1, y1])
        } else {
            None
        }
    }

    /// Exact ceiling height above the floor at `(x, y)`, m. With a bay, the main room's ceiling
    /// is the one it has without the bay (worked out over [`Self::main_box`]) and the bay's
    /// ceiling is flat (see [`Self::bay_header`]).
    pub fn ceiling_height_at(&self, x: f64, y: f64) -> f64 {
        if let Some(s) = self.bay_split() {
            return s.height_at(x, y);
        }
        let w = self.width.max(1e-6);
        let l = self.length.max(1e-6);
        match self.ceiling {
            Ceiling::Flat => self.height,
            Ceiling::Slanted { high_wall, high_height } => {
                let t = match high_wall {
                    SlopeWall::Back => (y / l).clamp(0.0, 1.0),
                    SlopeWall::Front => (1.0 - y / l).clamp(0.0, 1.0),
                    SlopeWall::Right => (x / w).clamp(0.0, 1.0),
                    SlopeWall::Left => (1.0 - x / w).clamp(0.0, 1.0),
                };
                self.height + (high_height - self.height) * t
            }
            Ceiling::Gable { ridge, peak_height } => {
                let (lo, hi) =
                    if peak_height < self.height { (peak_height, self.height) } else { (self.height, peak_height) };
                let u = match ridge {
                    RidgeAxis::FrontToBack => (x / w).clamp(0.0, 1.0),
                    RidgeAxis::LeftToRight => (y / l).clamp(0.0, 1.0),
                };
                let t = 1.0 - (2.0 * u - 1.0).abs();
                lo + (hi - lo) * t
            }
            Ceiling::DoubleGable { flat_height, slope_run } => {
                let (lo, hi) =
                    if flat_height < self.height { (flat_height, self.height) } else { (self.height, flat_height) };
                let max_run = (0.5 * w.min(l)).max(0.1);
                let min_run = 0.10_f64.min(max_run);
                let r = if !slope_run.is_finite() || slope_run <= 0.0 {
                    (0.25 * w.min(l)).clamp(min_run, max_run)
                } else {
                    slope_run.clamp(min_run, max_run)
                }
                .max(1e-6);
                let dx = x.clamp(0.0, w).min((w - x).clamp(0.0, w));
                let dy = y.clamp(0.0, l).min((l - y).clamp(0.0, l));
                let t = (dx.min(dy) / r).clamp(0.0, 1.0);
                lo + (hi - lo) * t
            }
        }
    }

    /// Exact weak gradient `(∂h/∂x, ∂h/∂y)` of the ceiling height at `(x, y)`.
    pub fn ceiling_gradient_at(&self, x: f64, y: f64) -> (f64, f64) {
        if let Some(s) = self.bay_split() {
            let [ox, oy] = s.origin;
            return if s.in_bay(x, y) { (0.0, 0.0) } else { s.main.ceiling_gradient_at(x - ox, y - oy) };
        }
        let r = self.normalized();
        let w = r.width.max(1e-6);
        let l = r.length.max(1e-6);
        match r.ceiling {
            Ceiling::Flat => (0.0, 0.0),
            Ceiling::Slanted { high_wall, high_height } => {
                let dh = high_height - r.height;
                match high_wall {
                    SlopeWall::Back => (0.0, dh / l),
                    SlopeWall::Front => (0.0, -dh / l),
                    SlopeWall::Right => (dh / w, 0.0),
                    SlopeWall::Left => (-dh / w, 0.0),
                }
            }
            Ceiling::Gable { ridge, peak_height } => {
                let dh = peak_height - r.height;
                match ridge {
                    RidgeAxis::FrontToBack => {
                        let s = dh / (0.5 * w);
                        if x <= 0.5 * w {
                            (s, 0.0)
                        } else {
                            (-s, 0.0)
                        }
                    }
                    RidgeAxis::LeftToRight => {
                        let s = dh / (0.5 * l);
                        if y <= 0.5 * l {
                            (0.0, s)
                        } else {
                            (0.0, -s)
                        }
                    }
                }
            }
            Ceiling::DoubleGable { flat_height, slope_run } => {
                let run = slope_run.max(1e-6);
                let s = (flat_height - r.height) / run;
                let dx = x.min(w - x);
                let dy = y.min(l - y);
                let d = dx.min(dy);
                if d >= run {
                    (0.0, 0.0)
                } else if dx <= dy {
                    (if x <= 0.5 * w { s } else { -s }, 0.0)
                } else {
                    (0.0, if y <= 0.5 * l { s } else { -s })
                }
            }
        }
    }

    /// Lowest ceiling height anywhere over the axis-aligned rectangle `[x0, x1] × [y0, y1]`, m.
    ///
    /// Because all supported ceilings are concave piecewise-linear functions of `(x, y)`, the
    /// minimum over a rectangle is always attained at one of its four corners. With a bay, that
    /// holds for the part over the main room, and a rectangle reaching into the bay also has the
    /// bay's flat ceiling over it.
    pub fn min_ceiling_over_rect(&self, x0: f64, y0: f64, x1: f64, y1: f64) -> f64 {
        if let Some(s) = self.bay_split() {
            let [ox, oy] = s.origin;
            let (mw, ml) = (s.main.width, s.main.length);
            let (ax0, ay0, ax1, ay1) = ((x0 - ox).max(0.0), (y0 - oy).max(0.0), (x1 - ox).min(mw), (y1 - oy).min(ml));
            let mut h =
                if ax0 <= ax1 && ay0 <= ay1 { s.main.min_ceiling_over_rect(ax0, ay0, ax1, ay1) } else { f64::INFINITY };
            for b in s.bays.into_iter().flatten() {
                if b.rect_reaches_bay(x0, y0, x1, y1) {
                    h = h.min(b.height);
                }
            }
            if !h.is_finite() {
                h = s.bays.into_iter().flatten().map(|b| b.height).fold(s.main.min_height(), f64::min);
            }
            return h;
        }
        self.ceiling_height_at(x0, y0)
            .min(self.ceiling_height_at(x1, y0))
            .min(self.ceiling_height_at(x0, y1))
            .min(self.ceiling_height_at(x1, y1))
    }

    /// Perpendicular distance from `p` to the nearest ceiling plane, m (`0` if on or above it).
    pub fn ceiling_clearance(&self, p: Point3) -> f64 {
        if let Some(s) = self.bay_split() {
            let [ox, oy] = s.origin;
            return match s.bay_at(p.x, p.y) {
                Some(b) => (b.height - p.z).max(0.0),
                None => s.main.ceiling_clearance(Point3 { x: p.x - ox, y: p.y - oy, z: p.z }),
            };
        }
        let q = [p.x, p.y, p.z];
        self.ceiling_planes().into_iter().map(|pl| pl.signed_dist(q)).fold(f64::INFINITY, f64::min).max(0.0)
    }

    /// Whether a point at `(x, y, z)` fits under the ceiling with at least `margin` vertical clearance.
    pub fn fits_under_ceiling(&self, x: f64, y: f64, z: f64, margin: f64) -> bool {
        z <= self.ceiling_height_at(x, y) - margin
    }

    /// Inward-facing ceiling plane(s) (1 for flat/slanted, 2 for gable, 5 for double gable).
    ///
    /// With a bay: the main room's planes, then the bay's flat ceiling unless one of those is
    /// already that plane (a flat ceiling). Each runs on past its own part of the room;
    /// [`Self::on_ceiling`] tells whether a point on one is on the ceiling.
    pub fn ceiling_planes(&self) -> Vec<RoomPlane> {
        if let Some(s) = self.bay_split() {
            let [ox, oy] = s.origin;
            let mut planes: Vec<RoomPlane> = s
                .main
                .ceiling_planes()
                .into_iter()
                .map(|p| RoomPlane { offset: p.offset - p.normal[0] * ox - p.normal[1] * oy, ..p })
                .collect();
            let mut next_idx = planes
                .iter()
                .filter_map(|p| match p.kind {
                    RoomPlaneKind::Ceiling(i) => Some(i + 1),
                    _ => None,
                })
                .max()
                .unwrap_or(0);
            for b in s.bays.into_iter().flatten() {
                let level = |p: &RoomPlane| p.normal == [0.0, 0.0, -1.0] && (p.offset - b.height).abs() < 1e-12;
                if !planes.iter().any(level) {
                    let kind = RoomPlaneKind::Ceiling(next_idx);
                    next_idx += 1;
                    planes.push(RoomPlane { normal: [0.0, 0.0, -1.0], offset: b.height, kind });
                }
            }
            return planes;
        }
        let r = self.normalized();
        if r.is_flat() {
            return vec![RoomPlane { normal: [0.0, 0.0, -1.0], offset: r.height, kind: RoomPlaneKind::Ceiling(0) }];
        }
        let w = r.width.max(1e-6);
        let l = r.length.max(1e-6);
        match r.ceiling {
            Ceiling::Flat => {
                vec![RoomPlane { normal: [0.0, 0.0, -1.0], offset: r.height, kind: RoomPlaneKind::Ceiling(0) }]
            }
            Ceiling::Slanted { high_wall, high_height } => {
                let dh = high_height - r.height;
                let (nx, ny, off) = match high_wall {
                    SlopeWall::Back => {
                        let s = dh / l;
                        let inv = 1.0 / (1.0 + s * s).sqrt();
                        (0.0, s * inv, r.height * inv)
                    }
                    SlopeWall::Front => {
                        let s = dh / l;
                        let inv = 1.0 / (1.0 + s * s).sqrt();
                        (0.0, -s * inv, high_height * inv)
                    }
                    SlopeWall::Right => {
                        let s = dh / w;
                        let inv = 1.0 / (1.0 + s * s).sqrt();
                        (s * inv, 0.0, r.height * inv)
                    }
                    SlopeWall::Left => {
                        let s = dh / w;
                        let inv = 1.0 / (1.0 + s * s).sqrt();
                        (-s * inv, 0.0, high_height * inv)
                    }
                };
                let nz = -(1.0 - nx * nx - ny * ny).max(0.0).sqrt();
                vec![RoomPlane { normal: [nx, ny, nz], offset: off, kind: RoomPlaneKind::Ceiling(0) }]
            }
            Ceiling::Gable { ridge, peak_height } => {
                let dh = peak_height - r.height;
                match ridge {
                    RidgeAxis::FrontToBack => {
                        let s = dh / (0.5 * w);
                        let inv = 1.0 / (1.0 + s * s).sqrt();
                        vec![
                            RoomPlane {
                                normal: [s * inv, 0.0, -inv],
                                offset: r.height * inv,
                                kind: RoomPlaneKind::Ceiling(0),
                            },
                            RoomPlane {
                                normal: [-s * inv, 0.0, -inv],
                                offset: (r.height + s * w) * inv,
                                kind: RoomPlaneKind::Ceiling(1),
                            },
                        ]
                    }
                    RidgeAxis::LeftToRight => {
                        let s = dh / (0.5 * l);
                        let inv = 1.0 / (1.0 + s * s).sqrt();
                        vec![
                            RoomPlane {
                                normal: [0.0, s * inv, -inv],
                                offset: r.height * inv,
                                kind: RoomPlaneKind::Ceiling(0),
                            },
                            RoomPlane {
                                normal: [0.0, -s * inv, -inv],
                                offset: (r.height + s * l) * inv,
                                kind: RoomPlaneKind::Ceiling(1),
                            },
                        ]
                    }
                }
            }
            Ceiling::DoubleGable { flat_height, slope_run } => {
                let run = slope_run.max(1e-6);
                let s = (flat_height - r.height) / run;
                let inv = 1.0 / (1.0 + s * s).sqrt();
                let mut planes = vec![
                    RoomPlane { normal: [s * inv, 0.0, -inv], offset: r.height * inv, kind: RoomPlaneKind::Ceiling(1) },
                    RoomPlane {
                        normal: [-s * inv, 0.0, -inv],
                        offset: (r.height + s * w) * inv,
                        kind: RoomPlaneKind::Ceiling(2),
                    },
                    RoomPlane { normal: [0.0, s * inv, -inv], offset: r.height * inv, kind: RoomPlaneKind::Ceiling(3) },
                    RoomPlane {
                        normal: [0.0, -s * inv, -inv],
                        offset: (r.height + s * l) * inv,
                        kind: RoomPlaneKind::Ceiling(4),
                    },
                ];
                if r.flat_deck_rect().is_some() {
                    planes.insert(
                        0,
                        RoomPlane { normal: [0.0, 0.0, -1.0], offset: flat_height, kind: RoomPlaneKind::Ceiling(0) },
                    );
                }
                planes
            }
        }
    }

    /// All inward-facing boundary planes of the room (walls + floor + ceiling planes).
    pub fn all_planes(&self) -> Vec<RoomPlane> {
        let mut out: Vec<RoomPlane> = self.wall_segments().into_iter().map(|s| s.to_plane()).collect();
        out.push(RoomPlane { normal: [0.0, 0.0, 1.0], offset: 0.0, kind: RoomPlaneKind::Floor });
        out.extend(self.ceiling_planes());
        out
    }

    /// Horizontal distance over which the ceiling rises from low to high (full wall-to-wall span
    /// for a slanted ceiling, half-span to the centre ridge for a symmetric gable, or the
    /// horizontal slope run from each wall for a double gable), m.
    pub fn slope_run(&self) -> f64 {
        if let Some(s) = self.bay_split() {
            return s.main.slope_run();
        }
        match self.ceiling {
            Ceiling::Flat => 0.0,
            Ceiling::Slanted { high_wall, .. } => match high_wall {
                SlopeWall::Front | SlopeWall::Back => self.length,
                SlopeWall::Left | SlopeWall::Right => self.width,
            },
            Ceiling::Gable { ridge, .. } => match ridge {
                RidgeAxis::FrontToBack => 0.5 * self.width,
                RidgeAxis::LeftToRight => 0.5 * self.length,
            },
            Ceiling::DoubleGable { slope_run, .. } => slope_run.clamp(0.0, 0.5 * self.width.min(self.length)),
        }
    }

    /// Full horizontal wall-to-wall span along the ceiling's sloped axis, m (`0` when flat).
    pub fn slope_span(&self) -> f64 {
        if let Some(s) = self.bay_split() {
            return s.main.slope_span();
        }
        match self.ceiling {
            Ceiling::Flat => 0.0,
            Ceiling::Slanted { high_wall, .. } => match high_wall {
                SlopeWall::Front | SlopeWall::Back => self.length,
                SlopeWall::Left | SlopeWall::Right => self.width,
            },
            Ceiling::Gable { ridge, .. } => match ridge {
                RidgeAxis::FrontToBack => self.width,
                RidgeAxis::LeftToRight => self.length,
            },
            Ceiling::DoubleGable { .. } => self.width.min(self.length),
        }
    }

    /// Ceiling pitch angle from horizontal, degrees (`0.0` when flat).
    pub fn slope_angle_deg(&self) -> f64 {
        let run = self.slope_run();
        if run <= 1e-6 || self.is_flat() {
            return 0.0;
        }
        (self.max_height() - self.min_height()).atan2(run).to_degrees()
    }

    /// Copy with the ceiling recalculated from `angle_deg` (degrees from horizontal, `0..=75°`).
    /// For slanted/gable, recomputes the high/peak height keeping the low wall fixed.
    /// For double gable (attic), recomputes `slope_run` keeping eave and flat-top heights fixed
    /// (lowering `flat_height` only if the slope is too shallow to reach it before mid-room).
    pub fn with_slope_angle_deg(&self, angle_deg: f64, max_height: f64) -> Option<Self> {
        if !angle_deg.is_finite() || !(0.0..=75.0).contains(&angle_deg) {
            return None;
        }
        if !max_height.is_finite() {
            return None;
        }
        let r = self.normalized();
        let lo = r.min_height();
        let hi_lo = lo.max(1.5);
        let hi_max = max_height.max(hi_lo);
        let tan = angle_deg.to_radians().tan();
        let next = match r.ceiling {
            Ceiling::Flat => return None,
            Ceiling::Slanted { high_wall, .. } => {
                let run = r.slope_run();
                if run <= 1e-6 {
                    return None;
                }
                let hi = (lo + run * tan).clamp(hi_lo, hi_max);
                Self::slanted(r.width, r.length, lo, hi, high_wall).with_shape_from(r)
            }
            Ceiling::Gable { ridge, .. } => {
                let run = r.slope_run();
                if run <= 1e-6 {
                    return None;
                }
                let hi = (lo + run * tan).clamp(hi_lo, hi_max);
                Self::gable(r.width, r.length, lo, hi, ridge).with_shape_from(r)
            }
            Ceiling::DoubleGable { flat_height, slope_run } => {
                // The slopes start at the main room's walls (the whole box without a bay).
                let [mx0, my0, mx1, my1] = r.main_box_raw();
                let max_run = (0.5 * (mx1 - mx0).min(my1 - my0)).max(0.1);
                let dh = (flat_height - lo).max(0.0);
                let (hi, new_run) = if tan <= 1e-4 {
                    (hi_lo, max_run)
                } else if dh <= 1e-4 {
                    let hi = (lo + slope_run * tan).clamp(hi_lo, hi_max);
                    (hi, slope_run)
                } else {
                    let wanted_run = dh / tan;
                    if wanted_run <= max_run {
                        (flat_height, wanted_run.clamp(0.10_f64.min(max_run), max_run))
                    } else {
                        // Angle too shallow to reach flat_height before mid-room: clamp run to max_run
                        // and lower flat_height to match the requested pitch angle.
                        let hi = (lo + max_run * tan).clamp(hi_lo, hi_max);
                        (hi, max_run)
                    }
                };
                Self::double_gable(r.width, r.length, lo, hi, new_run).with_shape_from(r)
            }
        }
        .normalized();
        next.is_valid().then_some(next)
    }

    /// Copy with a new horizontal `slope_run` for a [`Ceiling::DoubleGable`] room.
    pub fn with_double_gable_run(&self, slope_run: f64) -> Option<Self> {
        if !slope_run.is_finite() || slope_run <= 0.0 {
            return None;
        }
        let r = self.normalized();
        let Ceiling::DoubleGable { flat_height, .. } = r.ceiling else {
            return None;
        };
        let next =
            Self::double_gable(r.width, r.length, r.height, flat_height, slope_run).with_shape_from(r).normalized();
        next.is_valid().then_some(next)
    }

    /// Describe the 2D cross-section along the sloped axis, if rectangular and separable:
    /// `(slope_axis: 0=x | 1=y, span, h0, h1, is_gable)`.
    pub(crate) fn sloped_section(&self) -> Option<(usize, f64, f64, f64, bool)> {
        if !self.is_rectangular() || self.is_flat() {
            return None;
        }
        match self.ceiling {
            Ceiling::Flat | Ceiling::DoubleGable { .. } => None,
            Ceiling::Slanted { high_wall, high_height } => match high_wall {
                SlopeWall::Back => Some((1, self.length, self.height, high_height, false)),
                SlopeWall::Front => Some((1, self.length, high_height, self.height, false)),
                SlopeWall::Right => Some((0, self.width, self.height, high_height, false)),
                SlopeWall::Left => Some((0, self.width, high_height, self.height, false)),
            },
            Ceiling::Gable { ridge, peak_height } => {
                let (eave, peak) = (self.height.min(peak_height), self.height.max(peak_height));
                match ridge {
                    RidgeAxis::FrontToBack => Some((0, self.width, eave, peak, true)),
                    RidgeAxis::LeftToRight => Some((1, self.length, eave, peak, true)),
                }
            }
        }
    }
}
