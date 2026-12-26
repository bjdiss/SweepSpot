//! Room dimension normalization, validation, and point/rectangle clamping.

use super::{
    bay_xy, Bay, Ceiling, CutoutCorner, Footprint, Point3, RoomDims, SlopeWall, BAY_OPENING_MARGIN_M, MIN_BAY_DEPTH_M,
    MIN_BAY_FRONT_M, MIN_BAY_OPENING_M, MIN_CUTOUT_M, MIN_MAIN_M, MIN_WING_M,
};

impl RoomDims {
    fn normalize_polygon(&mut self) {
        if let Footprint::Polygon(poly) = self.footprint {
            self.extra_notches = [None; 4];
            self.bay = None;
            self.extra_bays = [None; 4];
            if let Some((norm_poly, _, _, pw, pl)) = poly.normalized_with_shift() {
                // Scale polygon linearly if room width/length was resized externally.
                let sx = if self.width.is_finite() && self.width > 1e-3 { self.width / pw } else { 1.0 };
                let sy = if self.length.is_finite() && self.length > 1e-3 { self.length / pl } else { 1.0 };
                let mut scaled = norm_poly;
                if (sx - 1.0).abs() > 1e-6 || (sy - 1.0).abs() > 1e-6 {
                    let n = scaled.len();
                    for p in &mut scaled.verts[..n] {
                        p[0] *= sx;
                        p[1] *= sy;
                    }
                    self.width = pw * sx;
                    self.length = pl * sy;
                } else {
                    self.width = pw;
                    self.length = pl;
                }
                self.footprint = Footprint::Polygon(scaled);
            }
        }
    }

    /// Return a copy with heights ordered (`low <= high`) and cutout/slope dimensions clamped
    /// into legal ranges for `(width, length)`.
    pub fn normalized(&self) -> Self {
        let mut r = *self;
        if r.is_polygon() {
            r.normalize_polygon();
        }
        let w = r.width.max(1e-3);
        let l = r.length.max(1e-3);
        // Normalize all active bay depths so main room stays >= MIN_MAIN_M on both axes.
        let mut bays = r.all_bays();
        for wall in SlopeWall::ALL {
            if let Some(b) = bays[wall.index()] {
                let [along, perp] = bay_xy(wall, w, l);
                bays[wall.index()] = Some(b.normalized(along, perp));
            }
        }
        // Clamp opposing bay depths so front+back <= l - MIN_MAIN_M and left+right <= w - MIN_MAIN_M.
        for (a, b_w, span) in [(SlopeWall::Front, SlopeWall::Back, l), (SlopeWall::Left, SlopeWall::Right, w)] {
            if let (Some(mut ba), Some(mut bb)) = (bays[a.index()], bays[b_w.index()]) {
                let max_sum = (span - MIN_MAIN_M).max(2.0 * MIN_BAY_DEPTH_M);
                if ba.depth + bb.depth > max_sum {
                    let scale = max_sum / (ba.depth + bb.depth);
                    let max_one = (max_sum - MIN_BAY_DEPTH_M).max(MIN_BAY_DEPTH_M);
                    ba.depth = (ba.depth * scale).clamp(MIN_BAY_DEPTH_M, max_one);
                    bb.depth = (max_sum - ba.depth).clamp(MIN_BAY_DEPTH_M, max_one);
                    bays[a.index()] = Some(ba);
                    bays[b_w.index()] = Some(bb);
                }
            }
        }
        r = r.with_bays(bays);
        // A double gable's slopes start at the main room's walls (the whole box without bays).
        let [mx0, my0, mx1, my1] = r.main_box_raw();
        let (cw, cl) = ((mx1 - mx0).max(1e-3), (my1 - my0).max(1e-3));
        match r.ceiling {
            Ceiling::Flat => {}
            Ceiling::Slanted { high_wall, high_height } if high_height < r.height => {
                r.ceiling = Ceiling::Slanted { high_wall: high_wall.opposite(), high_height: r.height };
                r.height = high_height;
            }
            Ceiling::Gable { ridge, peak_height } if peak_height < r.height => {
                r.ceiling = Ceiling::Gable { ridge, peak_height: r.height };
                r.height = peak_height;
            }
            Ceiling::DoubleGable { mut flat_height, mut slope_run } => {
                if flat_height < r.height {
                    std::mem::swap(&mut r.height, &mut flat_height);
                }
                let max_run = (0.5 * cw.min(cl)).max(0.1);
                let min_run = 0.10_f64.min(max_run);
                if !slope_run.is_finite() || slope_run <= 0.0 {
                    slope_run = (0.25 * cw.min(cl)).clamp(min_run, max_run);
                } else {
                    slope_run = slope_run.clamp(min_run, max_run);
                }
                r.ceiling = Ceiling::DoubleGable { flat_height, slope_run };
            }
            _ => {}
        }
        if r.is_polygon() {
            return r;
        }
        // Normalize L-shape corner cutout (if any) and all wall notches inside the main room.
        let (mw, ml) = (cw, cl);
        let mut l_cut = None;
        if let Footprint::LShape { corner, cut_width, cut_length } = r.footprint {
            let max_cw = (mw - MIN_WING_M).max(0.1);
            let max_cl = (ml - MIN_WING_M).max(0.1);
            let cw_v = if cut_width.is_finite() { cut_width.clamp(MIN_CUTOUT_M.min(max_cw), max_cw) } else { 0.4 * mw };
            let cl_v =
                if cut_length.is_finite() { cut_length.clamp(MIN_CUTOUT_M.min(max_cl), max_cl) } else { 0.4 * ml };
            r.footprint = Footprint::LShape { corner, cut_width: cw_v, cut_length: cl_v };
            l_cut = Some(match corner {
                CutoutCorner::FrontLeft => [0.0, 0.0, cw_v, cl_v],
                CutoutCorner::FrontRight => [mw - cw_v, 0.0, mw, cl_v],
                CutoutCorner::BackLeft => [0.0, ml - cl_v, cw_v, ml],
                CutoutCorner::BackRight => [mw - cw_v, ml - cl_v, mw, ml],
            });
        }
        let mut notches = r.all_notches();
        super::multi::resolve_notch_conflicts(mw, ml, l_cut, &mut notches);
        match r.footprint {
            Footprint::Polygon(_) => {}
            Footprint::LShape { .. } => {
                r.extra_notches = notches;
            }
            Footprint::UShape { side, .. } => {
                if let Some(n) = notches[side.index()].take() {
                    r.footprint =
                        Footprint::UShape { side, notch_width: n.width, notch_depth: n.depth, notch_offset: n.offset };
                    r.extra_notches = notches;
                } else if let Some(pw) = SlopeWall::ALL.into_iter().find(|w| notches[w.index()].is_some()) {
                    let n = notches[pw.index()].take().unwrap();
                    r.footprint = Footprint::UShape {
                        side: pw,
                        notch_width: n.width,
                        notch_depth: n.depth,
                        notch_offset: n.offset,
                    };
                    r.extra_notches = notches;
                } else {
                    r.footprint = Footprint::Rectangle;
                    r.extra_notches = [None; 4];
                }
            }
            Footprint::Rectangle => {
                if let Some(pw) = SlopeWall::ALL.into_iter().find(|w| notches[w.index()].is_some()) {
                    let n = notches[pw.index()].take().unwrap();
                    r.footprint = Footprint::UShape {
                        side: pw,
                        notch_width: n.width,
                        notch_depth: n.depth,
                        notch_offset: n.offset,
                    };
                    r.extra_notches = notches;
                } else {
                    r.extra_notches = [None; 4];
                }
            }
        }
        // Fit every active bay's opening, front pane and offset to its available wall stretch.
        let mut fitted_bays = r.all_bays();
        for wall in SlopeWall::ALL {
            if let Some(b) = fitted_bays[wall.index()] {
                let along = match wall {
                    SlopeWall::Front | SlopeWall::Back => mw,
                    SlopeWall::Left | SlopeWall::Right => ml,
                };
                let b = Bay { opening: b.opening.min((along - BAY_OPENING_MARGIN_M).max(MIN_BAY_OPENING_M)), ..b };
                fitted_bays[wall.index()] = r.fit_bay(b);
            }
        }
        r = r.with_bays(fitted_bays);
        r
    }

    /// `p` moved inside the room, at least `margin` from every wall (including L/U inner walls),
    /// the floor and the ceiling.
    pub fn clamp(&self, p: Point3, margin: f64) -> Point3 {
        let c = |v: f64, lo: f64, hi: f64| {
            if !v.is_finite() || lo > hi {
                0.5 * (lo + hi)
            } else {
                v.clamp(lo, hi)
            }
        };
        let (x, y) = if let Footprint::Polygon(poly) = &self.footprint {
            poly.clamp_point(p.x, p.y, margin)
        } else if self.is_rectangular() {
            (
                c(p.x, margin.min(self.width * 0.5), (self.width - margin).max(self.width * 0.5)),
                c(p.y, margin.min(self.length * 0.5), (self.length - margin).max(self.length * 0.5)),
            )
        } else if p.x.is_finite() && p.y.is_finite() && self.signed_wall_distance_xy(p.x, p.y) >= margin - 1e-9 {
            (p.x, p.y)
        } else {
            // Project onto the eroded maximal bars and pick the nearest valid interior point.
            let mut best = (c(p.x, 0.0, self.width), c(p.y, 0.0, self.length));
            let mut best_d2 = f64::INFINITY;
            for [x0, y0, x1, y1] in self.maximal_rects() {
                let mx = margin.min(0.5 * (x1 - x0));
                let my = margin.min(0.5 * (y1 - y0));
                let cx = c(p.x, x0 + mx, x1 - mx);
                let cy = c(p.y, y0 + my, y1 - my);
                let d2 = if p.x.is_finite() && p.y.is_finite() { (cx - p.x).powi(2) + (cy - p.y).powi(2) } else { 0.0 };
                if d2 < best_d2 {
                    best_d2 = d2;
                    best = (cx, cy);
                }
            }
            best
        };
        let h = self.ceiling_height_at(x, y);
        let mz = margin.min(h * 0.5);
        let z = c(p.z, mz, (h - mz).max(mz));
        Point3 { x, y, z }
    }

    /// Clamp an axis-aligned rectangle `(x, y, w, d)` completely inside the floor plan (shrinking
    /// only if it does not fit inside any maximal wing), keeping the smallest move from `(x, y)`.
    /// It can lie across a bay's opening where it is no wider than the bay's front pane
    /// ([`Self::bay_bars`]).
    pub fn clamp_rect(&self, x: f64, y: f64, w: f64, d: f64) -> (f64, f64, f64, f64) {
        let w_in = if w.is_finite() { w.max(0.02) } else { 0.5 };
        let d_in = if d.is_finite() { d.max(0.02) } else { 0.5 };
        let x_in = if x.is_finite() { x } else { 0.0 };
        let y_in = if y.is_finite() { y } else { 0.0 };
        if let Footprint::Polygon(poly) = &self.footprint {
            return poly.clamp_rect(x_in, y_in, w_in, d_in);
        }
        if self.is_rectangular() {
            let cw = w_in.min(self.width);
            let cd = d_in.min(self.length);
            return (x_in.clamp(0.0, self.width - cw), y_in.clamp(0.0, self.length - cd), cw, cd);
        }
        let mut best: Option<(f64, f64, f64, f64, f64, f64)> = None; // (shrink_loss, dist2, cx, cy, cw, cd)
        for [rx0, ry0, rx1, ry1] in self.maximal_rects().into_iter().chain(self.bay_bars()) {
            let rw = (rx1 - rx0).max(0.1);
            let rd = (ry1 - ry0).max(0.1);
            let cw = w_in.min(rw);
            let cd = d_in.min(rd);
            // (`rx1 - cw` can round to just below `rx0` when the object fills the bar.)
            let cx = x_in.clamp(rx0, (rx1 - cw).max(rx0));
            let cy = y_in.clamp(ry0, (ry1 - cd).max(ry0));

            let shrink = (w_in - cw) + (d_in - cd);
            let d2 = (cx - x_in).powi(2) + (cy - y_in).powi(2);
            let better =
                best.is_none_or(|(bs, bd2, ..)| shrink < bs - 1e-6 || ((shrink - bs).abs() <= 1e-6 && d2 < bd2));
            if better {
                best = Some((shrink, d2, cx, cy, cw, cd));
            }
        }
        match best {
            Some((_, _, cx, cy, cw, cd)) => (cx, cy, cw, cd),
            None => (0.0, 0.0, w_in.min(self.width), d_in.min(self.length)),
        }
    }

    /// The rectangles `[x0, y0, x1, y1]` an axis-aligned rectangle can lie in to be inside the
    /// floor plan, as [`Self::clamp_rect`] takes it: every maximal wing, and the bar across each
    /// bay's opening. They overlap.
    pub fn rect_bars(&self) -> Vec<[f64; 4]> {
        self.maximal_rects().into_iter().chain(self.bay_bars()).collect()
    }

    /// [`Self::clamp_rect`] for a rectangle that is to stay over the point `(px, py)` it lies
    /// over: among the wings the point is in, the one that needs the smallest move. In a room
    /// with a cutout or a bay the nearest wing can be one that leaves the point uncovered. A
    /// point in no wing gives the plain [`Self::clamp_rect`].
    pub fn clamp_rect_over(&self, x: f64, y: f64, w: f64, d: f64, px: f64, py: f64) -> (f64, f64, f64, f64) {
        let plain = self.clamp_rect(x, y, w, d);
        let over = |(cx, cy, cw, cd): (f64, f64, f64, f64)| {
            px >= cx - 1e-9 && px <= cx + cw + 1e-9 && py >= cy - 1e-9 && py <= cy + cd + 1e-9
        };
        if self.is_rectangular() || over(plain) || ![x, y, w, d].iter().all(|v| v.is_finite()) {
            return plain;
        }
        let (w_in, d_in) = (w.max(0.02), d.max(0.02));
        let mut best: Option<(f64, f64, [f64; 4])> = None; // (shrink_loss, dist2, [x, y, w, d])
        for [rx0, ry0, rx1, ry1] in self.maximal_rects().into_iter().chain(self.bay_bars()) {
            if px < rx0 - 1e-9 || px > rx1 + 1e-9 || py < ry0 - 1e-9 || py > ry1 + 1e-9 {
                continue;
            }
            let cw = w_in.min((rx1 - rx0).max(0.1));
            let cd = d_in.min((ry1 - ry0).max(0.1));
            let cx = x.clamp(rx0, (rx1 - cw).max(rx0));
            let cy = y.clamp(ry0, (ry1 - cd).max(ry0));
            let shrink = (w_in - cw) + (d_in - cd);
            let d2 = (cx - x).powi(2) + (cy - y).powi(2);
            // Only a place the rectangle then stays at, and over the point.
            let stays = {
                let (sx, sy, sw, sd) = self.clamp_rect(cx, cy, cw, cd);
                (sx - cx).abs() < 1e-9 && (sy - cy).abs() < 1e-9 && (sw - cw).abs() < 1e-9 && (sd - cd).abs() < 1e-9
            };
            if !stays || !over((cx, cy, cw, cd)) {
                continue;
            }
            if best.is_none_or(|(bs, bd2, _)| shrink < bs - 1e-6 || ((shrink - bs).abs() <= 1e-6 && d2 < bd2)) {
                best = Some((shrink, d2, [cx, cy, cw, cd]));
            }
        }
        best.map_or(plain, |(_, _, [cx, cy, cw, cd])| (cx, cy, cw, cd))
    }

    pub fn is_valid(&self) -> bool {
        let xy_ok = [self.width, self.length].iter().all(|v| v.is_finite() && *v >= 1.5 && *v <= 40.0);
        if !xy_ok || !self.height.is_finite() {
            return false;
        }
        let [mx0, my0, mx1, my1] = self.main_box_raw();
        let mw = mx1 - mx0;
        let ml = my1 - my0;
        if mw < MIN_MAIN_M - 1e-6 || ml < MIN_MAIN_M - 1e-6 {
            return false;
        }
        let ceil_ok = match self.ceiling {
            Ceiling::Flat => (1.5..=40.0).contains(&self.height),
            Ceiling::Slanted { high_height, .. } => {
                high_height.is_finite()
                    && self.height.min(high_height) >= 0.5
                    && self.height.max(high_height) >= 1.5
                    && self.height.max(high_height) <= 40.0
            }
            Ceiling::Gable { peak_height, .. } => {
                peak_height.is_finite()
                    && self.height.min(peak_height) >= 0.5
                    && self.height.max(peak_height) >= 1.5
                    && self.height.max(peak_height) <= 40.0
            }
            Ceiling::DoubleGable { flat_height, slope_run } => {
                flat_height.is_finite()
                    && slope_run.is_finite()
                    && slope_run > 0.0
                    && slope_run <= 0.5 * mw.min(ml) + 1e-6
                    && self.height.min(flat_height) >= 0.5
                    && self.height.max(flat_height) >= 1.5
                    && self.height.max(flat_height) <= 40.0
            }
        };
        if !ceil_ok {
            return false;
        }
        if let Footprint::Polygon(poly) = &self.footprint {
            return poly.is_simple();
        }
        let bay_ok = self.bays().into_iter().all(|b| {
            let [along, _] = bay_xy(b.wall, mw, ml);
            [b.offset, b.opening, b.front, b.depth, b.head_gap, b.glass.sill].iter().all(|v| v.is_finite())
                && b.depth >= MIN_BAY_DEPTH_M - 1e-6
                && b.opening >= MIN_BAY_OPENING_M - 1e-6
                && b.opening <= along + 1e-6
                && b.front >= MIN_BAY_FRONT_M - 1e-6
                && b.front <= b.opening + 1e-6
        });
        if !bay_ok {
            return false;
        }
        let l_ok = match self.footprint {
            Footprint::LShape { cut_width, cut_length, .. } => {
                cut_width.is_finite()
                    && cut_length.is_finite()
                    && cut_width >= MIN_CUTOUT_M - 1e-6
                    && cut_length >= MIN_CUTOUT_M - 1e-6
                    && mw - cut_width >= MIN_WING_M - 1e-6
                    && ml - cut_length >= MIN_WING_M - 1e-6
            }
            _ => true,
        };
        if !l_ok {
            return false;
        }
        let notches = self.all_notches();
        for wall in SlopeWall::ALL {
            if let Some(n) = notches[wall.index()] {
                let (along, perp) = match wall {
                    SlopeWall::Front | SlopeWall::Back => (mw, ml),
                    SlopeWall::Left | SlopeWall::Right => (ml, mw),
                };
                if !(n.width.is_finite()
                    && n.depth.is_finite()
                    && n.offset.is_finite()
                    && n.width >= MIN_CUTOUT_M - 1e-6
                    && n.depth >= MIN_CUTOUT_M - 1e-6
                    && perp - n.depth >= MIN_WING_M - 1e-6
                    && 0.5 * (along - n.width) - n.offset.abs() >= MIN_WING_M - 1e-6)
                {
                    return false;
                }
            }
        }
        true
    }
}
