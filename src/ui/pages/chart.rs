use crate::core::i18n;
use crate::core::stores::PriceSample;
use crate::ui::anim::{eval_curve, Curve, Tween};
use crate::ui::gfx::{draw_polyline, FontKind, Gfx, Rect, TextAlign, VAlign};
use crate::ui::state::{format_compact_num, HitRegistry};
use crate::ui::theme::{lerp_color, with_alpha, ThemePalette};
use chrono::Local;
use std::collections::HashMap;
use std::time::Instant;
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;

const MAX_POINTS: usize = 100;
const DEFAULT_VISIBLE: usize = 8;
const DOT_RADIUS: f32 = 6.0;
const PLOT_TOP_MARGIN: f32 = 34.0;

#[derive(Clone)]
struct ChartPointSnap {
    idx: usize,
    u: f64,
    v: f64,
    price: f64,
    ts_ms: i64,
    is_avail: bool,
    opacity: f32,
}

#[derive(Clone)]
struct ChartSnap {
    points: Vec<ChartPointSnap>,
    y_min: f64,
    y_max: f64,
    is_avail: bool,
    target_price: f64,
    target_v: f64,
    target_opacity: f32,
    min_x: f64,
    max_x: f64,
}

pub struct ChartState {
    series_key: Option<String>,
    points: Vec<PriceSample>,
    is_avail: bool,
    target_price: f64,

    min_x: Tween,
    max_x: Tween,
    min_y: Tween,
    max_y: Tween,
    target_v: Tween,
    target_op: Tween,

    // Mode crossfade summary layers
    summary_avail_mix: Tween,
    sum_current: Tween,
    sum_min: Tween,
    sum_max: Tween,
    sum_diff: Tween,

    // Morph snapshot on room/mode switch
    prev_snap: Option<ChartSnap>,
    morph_start: Instant,
    morph_active: bool,

    // Pan / zoom / hover
    window_start: usize,
    visible_count: usize,
    pub dragging: bool,
    drag_start_x: f32,
    drag_start_min_x: f64,
    hovered_idx: Option<usize>,
    display_hovered_idx: Option<usize>,
    dot_scales: HashMap<usize, Tween>,
    hover_opacity: Tween,
    hover_scale: Tween,
    guide_x: Tween,
    guide_y1: Tween,
    tip_x: Tween,
    tip_y: Tween,
    last_plot_rect: Option<Rect>,
    last_chart_rect: Option<Rect>,
    hover_x: f32,
    hover_y: f32,
}

impl Default for ChartState {
    fn default() -> Self {
        Self {
            series_key: None,
            points: Vec::new(),
            is_avail: false,
            target_price: 0.0,
            min_x: Tween::settled(0.0),
            max_x: Tween::settled(1.0),
            min_y: Tween::settled(0.0),
            max_y: Tween::settled(100.0),
            target_v: Tween::settled(0.0),
            target_op: Tween::settled(0.0),
            summary_avail_mix: Tween::settled(0.0),
            sum_current: Tween::settled(0.0),
            sum_min: Tween::settled(0.0),
            sum_max: Tween::settled(0.0),
            sum_diff: Tween::settled(0.0),
            prev_snap: None,
            morph_start: Instant::now(),
            morph_active: false,
            window_start: 0,
            visible_count: DEFAULT_VISIBLE,
            dragging: false,
            drag_start_x: 0.0,
            drag_start_min_x: 0.0,
            hovered_idx: None,
            display_hovered_idx: None,
            dot_scales: HashMap::new(),
            hover_opacity: Tween::settled(0.0),
            hover_scale: Tween::settled(0.95),
            guide_x: Tween::settled(0.0),
            guide_y1: Tween::settled(0.0),
            tip_x: Tween::settled(0.0),
            tip_y: Tween::settled(0.0),
            last_plot_rect: None,
            last_chart_rect: None,
            hover_x: -1000.0,
            hover_y: -1000.0,
        }
    }
}

impl ChartState {
    pub fn clear(&mut self) {
        self.series_key = None;
        self.points.clear();
        self.prev_snap = None;
        self.morph_active = false;
        self.hovered_idx = None;
        self.display_hovered_idx = None;
        self.dot_scales.clear();
        self.hover_opacity = Tween::settled(0.0);
    }

    pub fn set_data(
        &mut self,
        key: &str,
        samples: &[PriceSample],
        target_price: f64,
        is_avail: bool,
        animate: bool,
    ) {
        let now = Instant::now();
        let trimmed: Vec<PriceSample> = if is_avail {
            let start = samples.len().saturating_sub(MAX_POINTS);
            samples[start..].to_vec()
        } else {
            let valid: Vec<PriceSample> = samples.iter().filter(|s| s.price > 0.0).cloned().collect();
            let start = valid.len().saturating_sub(MAX_POINTS);
            valid[start..].to_vec()
        };

        let key_changed = self.series_key.as_deref() != Some(key) || self.is_avail != is_avail;
        if key_changed && !self.points.is_empty() && !trimmed.is_empty() && animate {
            self.prev_snap = Some(self.capture_snap(now));
            self.morph_start = now;
            self.morph_active = true;
        } else if key_changed {
            self.prev_snap = None;
            self.morph_active = false;
        }

        let old_cur = self.sum_current.value(now);
        let old_min = self.sum_min.value(now);
        let old_max = self.sum_max.value(now);
        let old_diff = self.sum_diff.value(now);
        let old_mix = self.summary_avail_mix.value(now);

        self.series_key = Some(key.to_string());
        self.points = trimmed;
        self.is_avail = is_avail;
        self.target_price = target_price;
        self.hovered_idx = None;
        self.display_hovered_idx = None;
        self.dot_scales.clear();
        self.hover_opacity = Tween::settled(0.0);

        if self.points.is_empty() {
            return;
        }

        let n = self.points.len();
        self.visible_count = DEFAULT_VISIBLE.min(n).max(1);
        self.window_start = n.saturating_sub(self.visible_count);
        let (tx0, tx1) = self.target_x_bounds();
        let (ty0, ty1) = self.compute_y_bounds(tx0, tx1);

        let tv = if !is_avail && target_price > 0.0 && (ty1 - ty0) > 1e-6 {
            ((target_price - ty0) / (ty1 - ty0)).clamp(-0.2, 1.2)
        } else {
            0.0
        };
        let topac = if !is_avail && target_price > 0.0 { 1.0 } else { 0.0 };

        let dur = if animate { 550 } else { 0 };
        if key_changed || !animate {
            self.min_x = Tween::settled(tx0 as f32);
            self.max_x = Tween::settled(tx1 as f32);
            self.min_y = Tween::settled(ty0 as f32);
            self.max_y = Tween::settled(ty1 as f32);
            self.target_v = Tween::settled(tv as f32);
            self.target_op = Tween::settled(topac);
        } else {
            self.min_x = Tween::new(self.min_x.value(now), tx0 as f32, 0, dur, Curve::ChartDecel);
            self.max_x = Tween::new(self.max_x.value(now), tx1 as f32, 0, dur, Curve::ChartDecel);
            self.min_y = Tween::new(self.min_y.value(now), ty0 as f32, 0, dur, Curve::ChartDecel);
            self.max_y = Tween::new(self.max_y.value(now), ty1 as f32, 0, dur, Curve::ChartDecel);
            self.target_v = Tween::new(self.target_v.value(now), tv as f32, 0, dur, Curve::ChartDecel);
            self.target_op = Tween::new(self.target_op.value(now), topac, 0, 260, Curve::FluentEaseOut);
        }

        let target_mix = if is_avail { 1.0 } else { 0.0 };
        self.summary_avail_mix = Tween::new(
            old_mix,
            target_mix,
            0,
            if animate { 180 } else { 0 },
            Curve::FluentEaseOut,
        );

        if is_avail {
            let checks = self.points.len() as f32;
            let hits = self.points.iter().filter(|p| p.is_available).count() as f32;
            self.sum_current = Tween::settled(if self.points.last().is_some_and(|p| p.is_available) { 1.0 } else { 0.0 });
            self.sum_min = Tween::new(old_min, checks, 0, dur, Curve::ChartDecel);
            self.sum_max = Tween::new(old_max, hits, 0, dur, Curve::ChartDecel);
            self.sum_diff = Tween::settled(0.0);
        } else {
            let cur = self.points.last().map(|p| p.price).unwrap_or(0.0) as f32;
            let min_p = self.points.iter().map(|p| p.price).fold(f64::MAX, f64::min) as f32;
            let max_p = self.points.iter().map(|p| p.price).fold(0.0, f64::max) as f32;
            let diff = if target_price > 0.0 {
                (cur as f64 - target_price).abs() as f32
            } else {
                0.0
            };
            self.sum_current = Tween::new(if key_changed && old_cur == 0.0 { cur } else { old_cur }, cur, 0, dur, Curve::ChartDecel);
            self.sum_min = Tween::new(if key_changed && old_min == 0.0 { min_p } else { old_min }, min_p, 0, dur, Curve::ChartDecel);
            self.sum_max = Tween::new(if key_changed && old_max == 0.0 { max_p } else { old_max }, max_p, 0, dur, Curve::ChartDecel);
            self.sum_diff = Tween::new(old_diff, diff, 0, dur, Curve::ChartDecel);
        }
    }

    fn target_x_bounds(&self) -> (f64, f64) {
        let n = self.points.len();
        if n <= 1 {
            return (-0.5, 0.5);
        }
        let s = self.window_start as f64;
        let e = (self.window_start + self.visible_count).saturating_sub(1) as f64;
        (s - 0.3, e + 0.3)
    }

    fn compute_y_bounds(&self, min_x: f64, max_x: f64) -> (f64, f64) {
        if self.is_avail {
            return (-0.18, 1.18);
        }
        let mut lo = f64::MAX;
        let mut hi = f64::MIN;
        for (i, p) in self.points.iter().enumerate() {
            let x = i as f64;
            if x >= min_x - 0.5 && x <= max_x + 0.5 && p.price > 0.0 {
                lo = lo.min(p.price);
                hi = hi.max(p.price);
            }
        }
        if lo == f64::MAX {
            lo = 0.0;
            hi = 100.0;
        }
        if self.target_price > 0.0 {
            lo = lo.min(self.target_price);
            hi = hi.max(self.target_price);
        }
        let span = (hi - lo).max(10.0);
        let pad = span * 0.16;
        ((lo - pad).max(0.0), hi + pad)
    }

    fn capture_snap(&self, now: Instant) -> ChartSnap {
        let mx0 = self.min_x.value(now) as f64;
        let mx1 = self.max_x.value(now) as f64;
        let my0 = self.min_y.value(now) as f64;
        let my1 = self.max_y.value(now) as f64;
        let xspan = (mx1 - mx0).max(0.1);
        let yspan = (my1 - my0).max(0.1);

        let mut pts = Vec::new();
        for (i, p) in self.points.iter().enumerate() {
            let x = i as f64;
            if x < mx0 - 0.6 || x > mx1 + 0.6 {
                continue;
            }
            let yv = if self.is_avail {
                if p.is_available { 1.0 } else { 0.0 }
            } else {
                p.price
            };
            pts.push(ChartPointSnap {
                idx: i,
                u: ((x - mx0) / xspan).clamp(-0.2, 1.2),
                v: ((yv - my0) / yspan).clamp(-0.2, 1.2),
                price: p.price,
                ts_ms: p.timestamp.timestamp_millis(),
                is_avail: p.is_available,
                opacity: 1.0,
            });
        }
        ChartSnap {
            points: pts,
            y_min: my0,
            y_max: my1,
            is_avail: self.is_avail,
            target_price: self.target_price,
            target_v: self.target_v.value(now) as f64,
            target_opacity: self.target_op.value(now),
            min_x: mx0,
            max_x: mx1,
        }
    }

    pub fn is_animating(&self, now: Instant) -> bool {
        if self.morph_active && now.saturating_duration_since(self.morph_start).as_millis() < 550 {
            return true;
        }
        self.min_x.is_active(now)
            || self.max_x.is_active(now)
            || self.min_y.is_active(now)
            || self.max_y.is_active(now)
            || self.target_v.is_active(now)
            || self.target_op.is_active(now)
            || self.summary_avail_mix.is_active(now)
            || self.sum_current.is_active(now)
            || self.sum_min.is_active(now)
            || self.sum_max.is_active(now)
            || self.sum_diff.is_active(now)
            || self.hover_opacity.is_active(now)
            || self.hover_scale.is_active(now)
            || self.guide_x.is_active(now)
            || self.guide_y1.is_active(now)
            || self.tip_x.is_active(now)
            || self.tip_y.is_active(now)
            || self.dot_scales.values().any(|t| t.is_active(now))
    }

    pub fn handle_wheel(&mut self, delta: i32, px: f32) -> bool {
        let Some(plot) = self.last_plot_rect else { return false };
        if !plot.contains(px, self.hover_y) || self.points.len() <= 2 {
            return false;
        }
        let n = self.points.len();
        let new_vis = if delta > 0 {
            self.visible_count.saturating_sub(2).max(2)
        } else {
            (self.visible_count + 2).min(n)
        };
        if new_vis == self.visible_count {
            return false;
        }
        let center = self.window_start as f32 + self.visible_count as f32 * ((px - plot.x) / plot.w.max(1.0));
        let mut new_start = (center - new_vis as f32 * 0.5).round() as isize;
        new_start = new_start.clamp(0, (n - new_vis) as isize);
        self.visible_count = new_vis;
        self.window_start = new_start as usize;
        self.animate_view(true);
        true
    }

    pub fn begin_drag(&mut self, px: f32, py: f32) -> bool {
        if let Some(plot) = self.last_plot_rect {
            if plot.contains(px, py) && self.points.len() > self.visible_count {
                self.dragging = true;
                self.drag_start_x = px;
                self.drag_start_min_x = self.window_start as f64;
                return true;
            }
        }
        false
    }

    pub fn drag_move(&mut self, px: f32) -> bool {
        if !self.dragging {
            return false;
        }
        let Some(plot) = self.last_plot_rect else { return false };
        let dx_pts = ((self.drag_start_x - px) / plot.w.max(1.0)) * self.visible_count as f32;
        let max_start = self.points.len().saturating_sub(self.visible_count) as isize;
        let next_start = (self.drag_start_min_x as f32 + dx_pts).round() as isize;
        let clamped = next_start.clamp(0, max_start) as usize;
        if clamped != self.window_start {
            self.window_start = clamped;
            self.animate_view(false);
            return true;
        }
        false
    }

    pub fn end_drag(&mut self) {
        self.dragging = false;
    }

    fn hover_point_geom(&self, idx: usize, plot: Rect, chart_rect: Rect, now: Instant) -> Option<(f32, f32, f32, f32)> {
        let sample = self.points.get(idx)?;
        let x0 = self.min_x.value(now) as f64;
        let x1 = self.max_x.value(now) as f64;
        let y0 = self.min_y.value(now) as f64;
        let y1 = self.max_y.value(now) as f64;
        let u = ((idx as f64 - x0) / (x1 - x0).max(0.1)).clamp(0.0, 1.0);
        let yv = if self.is_avail {
            if sample.is_available { 1.0 } else { 0.0 }
        } else {
            sample.price
        };
        let v = ((yv - y0) / (y1 - y0).max(0.1)).clamp(0.0, 1.0);
        let px = plot.x + (u as f32) * plot.w;
        let py = plot.bottom() - (v as f32) * plot.h;
        let guide_y1 = (py + DOT_RADIUS + 3.0).clamp(plot.y, plot.bottom());
        let tw = 162.0f32;
        let th = 54.0f32;
        let card_x = if px + 14.0 + tw <= chart_rect.right() - 6.0 {
            px + 14.0
        } else {
            px - tw - 14.0
        }
        .clamp(chart_rect.x + 6.0, (chart_rect.right() - tw - 6.0).max(chart_rect.x + 6.0));
        let card_y = if py - th - 12.0 >= chart_rect.y + 6.0 {
            py - th - 12.0
        } else {
            py + 14.0
        }
        .clamp(chart_rect.y + 6.0, (chart_rect.bottom() - th - 6.0).max(chart_rect.y + 6.0));
        Some((px, guide_y1, card_x, card_y))
    }

    pub fn update_hover(&mut self, px: f32, py: f32) -> bool {
        self.hover_x = px;
        self.hover_y = py;
        let prev = self.hovered_idx;
        let Some(plot) = self.last_plot_rect else {
            self.hovered_idx = None;
            return prev.is_some();
        };
        let chart_rect = self.last_chart_rect.unwrap_or(plot);
        let inside = px >= plot.x - 12.0
            && px <= plot.right() + 12.0
            && py >= chart_rect.y
            && py <= plot.bottom() + 12.0;
        let now = Instant::now();
        if !inside || self.points.is_empty() {
            if let Some(old) = prev {
                self.hovered_idx = None;
                let cur_s = self.dot_scales.get(&old).map(|t| t.value(now)).unwrap_or(1.38);
                self.dot_scales.insert(old, Tween::new(cur_s, 1.0, 0, 150, Curve::ChartDecel));
                self.hover_opacity = Tween::new(self.hover_opacity.value(now), 0.0, 0, 130, Curve::ChartDecel);
                self.hover_scale = Tween::new(self.hover_scale.value(now), 0.95, 0, 130, Curve::ChartDecel);
                return true;
            }
            return false;
        }
        let x0 = self.min_x.value(now) as f64;
        let x1 = self.max_x.value(now) as f64;
        let span = (x1 - x0).max(0.1);
        let vis_start = (x0 - 0.1).ceil().max(0.0) as usize;
        let vis_end = ((x1 + 0.1).floor().max(0.0) as usize).min(self.points.len().saturating_sub(1));
        if vis_end < vis_start {
            return false;
        }
        let mut best_idx = vis_start;
        let mut best_dist = f32::MAX;
        for i in vis_start..=vis_end {
            let bx = plot.x + ((i as f64 - x0) / span) as f32 * plot.w;
            let d = (bx - px).abs();
            if d < best_dist {
                best_dist = d;
                best_idx = i;
            }
        }
        if prev == Some(best_idx) {
            return false;
        }
        self.hovered_idx = Some(best_idx);
        self.display_hovered_idx = Some(best_idx);
        if let Some(old) = prev {
            let cur_old = self.dot_scales.get(&old).map(|t| t.value(now)).unwrap_or(1.38);
            self.dot_scales.insert(old, Tween::new(cur_old, 1.0, 0, 150, Curve::ChartDecel));
        }
        let cur_new = self.dot_scales.get(&best_idx).map(|t| t.value(now)).unwrap_or(1.0);
        self.dot_scales.insert(best_idx, Tween::new(cur_new, 1.38, 0, 180, Curve::ChartDecel));

        if let Some((gx, gy1, tx, ty)) = self.hover_point_geom(best_idx, plot, chart_rect, now) {
            if prev.is_none() && self.hover_opacity.value(now) <= 0.05 {
                self.hover_opacity = Tween::new(0.0, 1.0, 0, 160, Curve::ChartDecel);
                self.hover_scale = Tween::new(0.94, 1.0, 0, 200, Curve::ChartDecel);
                self.guide_x = Tween::settled(gx);
                self.guide_y1 = Tween::settled(gy1);
                self.tip_x = Tween::settled(tx);
                self.tip_y = Tween::new(ty + 6.0, ty, 0, 200, Curve::ChartDecel);
            } else {
                self.hover_opacity = Tween::new(self.hover_opacity.value(now), 1.0, 0, 140, Curve::ChartDecel);
                self.hover_scale = Tween::new(self.hover_scale.value(now), 1.0, 0, 160, Curve::ChartDecel);
                self.guide_x = Tween::new(self.guide_x.value(now), gx, 0, 160, Curve::ChartDecel);
                self.guide_y1 = Tween::new(self.guide_y1.value(now), gy1, 0, 160, Curve::ChartDecel);
                self.tip_x = Tween::new(self.tip_x.value(now), tx, 0, 180, Curve::ChartDecel);
                self.tip_y = Tween::new(self.tip_y.value(now), ty, 0, 180, Curve::ChartDecel);
            }
        }
        true
    }

    fn animate_view(&mut self, smooth: bool) {
        let now = Instant::now();
        let (tx0, tx1) = self.target_x_bounds();
        let (ty0, ty1) = self.compute_y_bounds(tx0, tx1);
        let dur = if smooth { 300 } else { 0 };
        self.min_x = Tween::new(self.min_x.value(now), tx0 as f32, 0, dur, Curve::ChartDecel);
        self.max_x = Tween::new(self.max_x.value(now), tx1 as f32, 0, dur, Curve::ChartDecel);
        self.min_y = Tween::new(self.min_y.value(now), ty0 as f32, 0, dur, Curve::ChartDecel);
        self.max_y = Tween::new(self.max_y.value(now), ty1 as f32, 0, dur, Curve::ChartDecel);
        let tv = if !self.is_avail && self.target_price > 0.0 && (ty1 - ty0) > 1e-6 {
            ((self.target_price - ty0) / (ty1 - ty0)).clamp(-0.2, 1.2)
        } else {
            0.0
        };
        self.target_v = Tween::new(self.target_v.value(now), tv as f32, 0, dur, Curve::ChartDecel);
    }

    pub fn draw(&mut self, gfx: &mut Gfx, hits: &mut HitRegistry, pal: &ThemePalette, rect: Rect) {
        let now = Instant::now();
        if self.points.is_empty() {
            self.last_plot_rect = None;
            let empty_key = if self.is_avail {
                "Price.ChartAvailabilityEmpty"
            } else {
                "Price.SelectWatchedRoom"
            };
            let txt = if self.series_key.is_some() {
                i18n::get(empty_key)
            } else {
                i18n::get("Price.SelectWatchedRoom")
            };
            gfx.draw_text(
                txt,
                rect.inset(24.0),
                FontKind::Body,
                None,
                pal.text_secondary,
                TextAlign::Center,
                VAlign::Center,
                true,
                false,
            );
            return;
        }

        // 1. Summary Bar (height 42)
        let summary_rect = Rect::new(rect.x, rect.y, rect.w, 42.0);
        self.draw_summary_bar(gfx, pal, summary_rect, now);
        gfx.draw_line(
            (rect.x, summary_rect.bottom()),
            (rect.right(), summary_rect.bottom()),
            1.0,
            pal.card_border,
            false,
        );

        // 2. Plot Area
        let chart_rect = Rect::new(rect.x, summary_rect.bottom(), rect.w, (rect.h - 42.0).max(60.0));
        let left_margin = 48.0f32;
        let right_margin = 20.0f32;
        let bottom_margin = 30.0f32;
        let plot = Rect::new(
            chart_rect.x + left_margin,
            chart_rect.y + PLOT_TOP_MARGIN,
            (chart_rect.w - left_margin - right_margin).max(40.0),
            (chart_rect.h - PLOT_TOP_MARGIN - bottom_margin).max(40.0),
        );
        self.last_plot_rect = Some(plot);
        self.last_chart_rect = Some(chart_rect);
        hits.chart_plot_rect = Some(plot);

        let morph_t = if self.morph_active {
            let p = (now.saturating_duration_since(self.morph_start).as_secs_f32() * 1000.0 / 550.0).clamp(0.0, 1.0);
            if p >= 1.0 {
                self.morph_active = false;
                self.prev_snap = None;
                1.0
            } else {
                eval_curve(p, Curve::ChartDecel)
            }
        } else {
            1.0
        };

        let cur_snap = self.capture_snap(now);
        let y0 = if let Some(ref prev) = self.prev_snap {
            prev.y_min + (cur_snap.y_min - prev.y_min) * morph_t as f64
        } else {
            cur_snap.y_min
        };
        let y1 = if let Some(ref prev) = self.prev_snap {
            prev.y_max + (cur_snap.y_max - prev.y_max) * morph_t as f64
        } else {
            cur_snap.y_max
        };

        // Y-axis grid & labels
        if self.is_avail && morph_t > 0.5 {
            for (val, key) in [(0.0, "Price.ChartAvailabilityAxisSoldOut"), (1.0, "Price.ChartAvailabilityAxisAvailable")] {
                let norm = ((val - y0) / (y1 - y0).max(0.01)).clamp(0.0, 1.0) as f32;
                let yy = plot.bottom() - norm * plot.h;
                gfx.draw_line((plot.x, yy), (plot.right(), yy), 1.0, pal.chart_grid, false);
                gfx.draw_text(
                    i18n::get(key),
                    Rect::new(chart_rect.x + 4.0, yy - 10.0, left_margin - 10.0, 20.0),
                    FontKind::Caption,
                    Some(11.0),
                    pal.text_secondary,
                    TextAlign::Right,
                    VAlign::Center,
                    false,
                    false,
                );
            }
        } else if !self.is_avail {
            let ticks = nice_y_ticks(y0, y1, 4);
            for tv in ticks {
                let norm = ((tv - y0) / (y1 - y0).max(1.0)) as f32;
                if !(-0.02..=1.02).contains(&norm) {
                    continue;
                }
                let yy = plot.bottom() - norm * plot.h;
                gfx.draw_line((plot.x, yy), (plot.right(), yy), 1.0, pal.chart_grid, false);
                let label = format_compact_num(tv);
                gfx.draw_text(
                    &label,
                    Rect::new(chart_rect.x + 2.0, yy - 9.0, left_margin - 8.0, 18.0),
                    FontKind::Caption,
                    Some(11.0),
                    pal.text_secondary,
                    TextAlign::Right,
                    VAlign::Center,
                    false,
                    false,
                );
            }
        }

        // Target horizontal dashed line
        let target_op = if let Some(ref prev) = self.prev_snap {
            prev.target_opacity + (cur_snap.target_opacity - prev.target_opacity) * morph_t
        } else {
            cur_snap.target_opacity
        };
        if target_op > 0.02 && !self.is_avail {
            let tv = if let Some(ref prev) = self.prev_snap {
                prev.target_v + (cur_snap.target_v - prev.target_v) * morph_t as f64
            } else {
                cur_snap.target_v
            };
            let yy = plot.bottom() - (tv as f32) * plot.h;
            if yy >= plot.y - 4.0 && yy <= plot.bottom() + 4.0 {
                let col = with_alpha(pal.accent, 0.8 * target_op);
                gfx.draw_line((plot.x, yy), (plot.right(), yy), 1.3, col, true);
                let tstr = i18n::fmt("Price.ChartTarget", &[&format_compact_num(self.target_price)]);
                gfx.draw_text(
                    &tstr,
                    Rect::new(plot.x + 4.0, yy - 16.0, 150.0, 15.0),
                    FontKind::Caption,
                    Some(11.0),
                    col,
                    TextAlign::Left,
                    VAlign::Center,
                    false,
                    false,
                );
            }
        }

        // Plot clipped vertical grid, hover guide, points & curve
        gfx.push_clip(Rect::new(plot.x - 12.0, chart_rect.y, plot.w + 24.0, chart_rect.h));
        let mut draw_pts: Vec<(usize, f32, f32, f64, bool, f32, i64)> = Vec::new();
        if let Some(ref prev) = self.prev_snap {
            let count = prev.points.len().max(cur_snap.points.len());
            for i in 0..count {
                let a = &prev.points[i.min(prev.points.len() - 1)];
                let b = &cur_snap.points[i.min(cur_snap.points.len() - 1)];
                let u = a.u + (b.u - a.u) * morph_t as f64;
                let v = a.v + (b.v - a.v) * morph_t as f64;
                let price = a.price + (b.price - a.price) * morph_t as f64;
                let op = (if i < prev.points.len() { 1.0 } else { 0.0 }) * (1.0 - morph_t)
                    + (if i < cur_snap.points.len() { 1.0 } else { 0.0 }) * morph_t;
                let px = plot.x + (u as f32) * plot.w;
                let py = plot.bottom() - (v as f32) * plot.h;
                draw_pts.push((b.idx, px, py, price, b.is_avail, op, b.ts_ms));
            }
        } else {
            for p in &cur_snap.points {
                let px = plot.x + (p.u as f32) * plot.w;
                let py = plot.bottom() - (p.v as f32) * plot.h;
                draw_pts.push((p.idx, px, py, p.price, p.is_avail, p.opacity, p.ts_ms));
            }
        }

        for &(_, px, _, _, _, op, _) in &draw_pts {
            if px >= plot.x - 2.0 && px <= plot.right() + 2.0 {
                gfx.draw_line((px, plot.y), (px, plot.bottom()), 1.0, with_alpha(pal.chart_grid, op), false);
            }
        }

        // Draw vertical hover dashed guide BEFORE curve/dots and starting strictly below dot (matches Fig 5)
        let hover_op = self.hover_opacity.value(now).clamp(0.0, 1.0);
        if hover_op > 0.01 && self.display_hovered_idx.is_some() {
            let gx = self.guide_x.value(now);
            let gy1 = self.guide_y1.value(now).clamp(plot.y, plot.bottom());
            if gx >= plot.x - 2.0 && gx <= plot.right() + 2.0 {
                gfx.draw_line((gx, gy1), (gx, plot.bottom()), 1.0, with_alpha(pal.chart_guide, hover_op), true);
            }
        }

        if self.is_avail {
            // Stepped line between points + colored dots
            for pair in draw_pts.windows(2) {
                let (_, x0, y0, _, _, op0, _) = pair[0];
                let (_, x1, y1, _, _, op1, _) = pair[1];
                let line_c = with_alpha(pal.chart_step_line, op0.min(op1));
                gfx.draw_line((x0, y0), (x1, y0), 2.0, line_c, false);
                if (y1 - y0).abs() > 0.5 {
                    gfx.draw_line((x1, y0), (x1, y1), 2.0, line_c, false);
                }
            }
            for &(orig_idx, px, py, _, avail, op, _) in &draw_pts {
                let scale = self.dot_scales.get(&orig_idx).map(|t| t.value(now)).unwrap_or(1.0);
                let rad = DOT_RADIUS * scale;
                let col = with_alpha(if avail { pal.chart_available } else { pal.chart_sold_out }, op);
                gfx.fill_circle(px, py, rad, col);
                let ring = with_alpha(pal.card_bg, op);
                gfx.stroke_circle(px, py, rad + 1.0, 1.5, ring);
            }
        } else {
            let line_pts: Vec<(f32, f32)> = draw_pts.iter().map(|p| (p.1, p.2)).collect();
            let line_c = if let Some(ref prev) = self.prev_snap {
                lerp_color(
                    if prev.is_avail { pal.chart_step_line } else { pal.accent },
                    pal.accent,
                    morph_t,
                )
            } else {
                pal.accent
            };
            draw_polyline(gfx, &line_pts, 2.5, line_c);
            for &(orig_idx, px, py, price, _, op, _) in &draw_pts {
                let scale = self.dot_scales.get(&orig_idx).map(|t| t.value(now)).unwrap_or(1.0);
                let rad = DOT_RADIUS * scale;
                let col = with_alpha(pal.accent, op);
                gfx.fill_circle(px, py, rad, col);
                gfx.stroke_circle(px, py, rad + 1.0, 1.5, with_alpha(pal.card_bg, op));
                if price > 0.0 && draw_pts.len() <= 16 {
                    let lbl = format_compact_num(price);
                    gfx.draw_text(
                        &lbl,
                        Rect::new(px - 36.0, py - rad - 21.0, 72.0, 18.0),
                        FontKind::Body,
                        Some(13.0),
                        with_alpha(pal.text_primary, op),
                        TextAlign::Center,
                        VAlign::Center,
                        false,
                        false,
                    );
                }
            }
        }
        gfx.pop_clip();

        // X-axis time labels
        let same_day = {
            let first = self.points.first().map(|p| p.timestamp.with_timezone(&Local).date_naive());
            let last = self.points.last().map(|p| p.timestamp.with_timezone(&Local).date_naive());
            first == last
        };
        let step = if draw_pts.len() <= 8 {
            1
        } else {
            (draw_pts.len() / 6).max(1)
        };
        for (i, &(_, px, _, _, _, op, ts_ms)) in draw_pts.iter().enumerate() {
            if i % step != 0 && i != draw_pts.len() - 1 {
                continue;
            }
            if px < plot.x - 10.0 || px > plot.right() + 10.0 {
                continue;
            }
            let dt = chrono::DateTime::from_timestamp_millis(ts_ms)
                .map(|d| d.with_timezone(&Local))
                .unwrap_or_else(Local::now);
            let txt = if same_day {
                dt.format("%H:%M:%S").to_string()
            } else {
                dt.format("%m/%d %H:%M").to_string()
            };
            gfx.draw_text(
                &txt,
                Rect::new(px - 38.0, plot.bottom() + 6.0, 76.0, 18.0),
                FontKind::Caption,
                Some(11.0),
                with_alpha(pal.text_secondary, op),
                TextAlign::Center,
                VAlign::Center,
                false,
                false,
            );
        }

        // Animated TooltipCard (matches Fig 5: YYYY-MM-DD HH:MM:SS + dot + ¥Price)
        if hover_op > 0.01 {
            if let Some(hi) = self.display_hovered_idx {
                if let Some(sample) = self.points.get(hi) {
                    let dt = sample.timestamp.with_timezone(&Local);
                    let time_s = dt.format("%Y-%m-%d %H:%M:%S").to_string();
                    let val_s = if self.is_avail {
                        let base = i18n::get(if sample.is_available {
                            "Price.AvailabilityAlertAvailableSimple"
                        } else {
                            "Price.AvailabilityStatusSoldOut"
                        });
                        if sample.is_available && sample.price > 0.0 {
                            format!("{base} · ¥{}", format_compact_num(sample.price))
                        } else {
                            base.to_string()
                        }
                    } else {
                        format!("¥{}", format_compact_num(sample.price))
                    };
                    let dot_c = if self.is_avail {
                        if sample.is_available { pal.chart_available } else { pal.chart_sold_out }
                    } else {
                        pal.accent
                    };
                    let tw = 162.0f32;
                    let th = 54.0f32;
                    let tx = self.tip_x.value(now);
                    let ty = self.tip_y.value(now);
                    let tip = Rect::new(tx, ty, tw, th);
                    let hscale = self.hover_scale.value(now);
                    let t_guard = gfx.push_transform_opacity(tip, 0.0, 0.0, hscale, hscale, tip.cx(), tip.cy(), hover_op);
                    gfx.draw_popup_shadow(tip, 8.0, pal, 1.0);
                    gfx.fill_round(tip, 8.0, pal.tooltip_bg);
                    gfx.stroke_round(tip, 8.0, 1.0, pal.card_border);
                    gfx.draw_text(
                        &time_s,
                        Rect::new(tip.x + 12.0, tip.y + 8.0, tip.w - 24.0, 16.0),
                        FontKind::Caption,
                        None,
                        pal.text_secondary,
                        TextAlign::Left,
                        VAlign::Center,
                        false,
                        false,
                    );
                    gfx.fill_circle(tip.x + 16.0, tip.y + 36.0, 4.5, dot_c);
                    gfx.draw_text(
                        &val_s,
                        Rect::new(tip.x + 26.0, tip.y + 26.0, tip.w - 36.0, 20.0),
                        FontKind::BodyStrong,
                        Some(15.0),
                        pal.text_primary,
                        TextAlign::Left,
                        VAlign::Center,
                        false,
                        false,
                    );
                    gfx.pop_transform_opacity(t_guard);
                }
            }
        }
    }

    fn draw_summary_bar(&self, gfx: &mut Gfx, pal: &ThemePalette, rect: Rect, now: Instant) {
        let mix = self.summary_avail_mix.value(now);
        let price_alpha = 1.0 - mix;
        let avail_alpha = mix;

        if price_alpha > 0.01 {
            let y_off = -6.0 * mix;
            let cur_s = format!(
                "{} ¥{}",
                price_prefix_label("Price.ChartCurrent"),
                format_compact_num(self.sum_current.value(now) as f64)
            );
            let min_s = format!(
                "{} ¥{}",
                price_prefix_label("Price.ChartMin"),
                format_compact_num(self.sum_min.value(now) as f64)
            );
            let max_s = format!(
                "{} ¥{}",
                price_prefix_label("Price.ChartMax"),
                format_compact_num(self.sum_max.value(now) as f64)
            );
            let mut x = rect.x + 14.0;
            let cur_w = gfx.measure_text(&cur_s, FontKind::BodyStrong, None, 220.0, false).0 + 4.0;
            gfx.draw_text(
                &cur_s,
                Rect::new(x, rect.y + y_off, cur_w, rect.h),
                FontKind::BodyStrong,
                None,
                with_alpha(pal.text_primary, price_alpha),
                TextAlign::Left,
                VAlign::Center,
                false,
                false,
            );
            x += cur_w + 14.0;
            let min_w = gfx.measure_text(&min_s, FontKind::Caption, None, 180.0, false).0 + 4.0;
            gfx.draw_text(
                &min_s,
                Rect::new(x, rect.y + y_off, min_w, rect.h),
                FontKind::Caption,
                None,
                with_alpha(pal.text_secondary, price_alpha),
                TextAlign::Left,
                VAlign::Center,
                false,
                false,
            );
            x += min_w + 12.0;
            let max_w = gfx.measure_text(&max_s, FontKind::Caption, None, 180.0, false).0 + 4.0;
            gfx.draw_text(
                &max_s,
                Rect::new(x, rect.y + y_off, max_w, rect.h),
                FontKind::Caption,
                None,
                with_alpha(pal.text_secondary, price_alpha),
                TextAlign::Left,
                VAlign::Center,
                false,
                false,
            );

            if self.target_price > 0.0 && !self.points.is_empty() {
                let latest = self.points.last().map(|p| p.price).unwrap_or(0.0);
                let diff_s = format_compact_num(self.sum_diff.value(now) as f64);
                let (badge_txt, bg, fg) = if latest <= self.target_price {
                    let t = if (self.target_price - latest).abs() < 0.01 {
                        i18n::get("Price.ChartTargetMet").to_string()
                    } else {
                        i18n::fmt("Price.ChartTargetReached", &[&diff_s])
                    };
                    (t, pal.success_bg, pal.success_fg)
                } else {
                    (
                        i18n::fmt("Price.ChartTargetGap", &[&diff_s]),
                        pal.control_bg,
                        pal.text_secondary,
                    )
                };
                let bw = (gfx.measure_text(&badge_txt, FontKind::Caption, None, 200.0, false).0 + 20.0).max(70.0);
                let br = Rect::new(rect.right() - bw - 14.0, rect.y + 10.0 + y_off, bw, 22.0);
                gfx.fill_round(br, 10.0, with_alpha(bg, price_alpha));
                gfx.draw_text(
                    &badge_txt,
                    br.inset(2.0),
                    FontKind::Caption,
                    None,
                    with_alpha(fg, price_alpha),
                    TextAlign::Center,
                    VAlign::Center,
                    false,
                    false,
                );
            }
        }

        if avail_alpha > 0.01 {
            let y_off = 6.0 * (1.0 - mix);
            let is_ready = self.points.last().is_some_and(|p| p.is_available);
            let status_val = i18n::get(if is_ready {
                "Price.AvailabilityAlertAvailableSimple"
            } else {
                "Price.AvailabilityStatusSoldOut"
            });
            let s1 = format!("{} {}", i18n::get("Price.ChartAvailabilityStatus"), status_val);
            let checks = format!("{}", self.sum_min.value(now).round() as usize);
            let hits = format!("{}", self.sum_max.value(now).round() as usize);
            let s2 = format!(
                "{} {}",
                i18n::get("Price.ChartAvailabilityChecks"),
                i18n::fmt("Price.ChartAvailabilityChecksUnit", &[&checks])
            );
            let s3 = format!(
                "{} {}",
                i18n::get("Price.ChartAvailabilityHits"),
                i18n::fmt("Price.ChartAvailabilityChecksUnit", &[&hits])
            );
            let mut x = rect.x + 14.0;
            let w1 = gfx.measure_text(&s1, FontKind::BodyStrong, None, 200.0, false).0 + 4.0;
            gfx.draw_text(
                &s1,
                Rect::new(x, rect.y + y_off, w1, rect.h),
                FontKind::BodyStrong,
                None,
                with_alpha(pal.text_primary, avail_alpha),
                TextAlign::Left,
                VAlign::Center,
                false,
                false,
            );
            x += w1 + 14.0;
            let w2 = gfx.measure_text(&s2, FontKind::Caption, None, 160.0, false).0 + 4.0;
            gfx.draw_text(
                &s2,
                Rect::new(x, rect.y + y_off, w2, rect.h),
                FontKind::Caption,
                None,
                with_alpha(pal.text_secondary, avail_alpha),
                TextAlign::Left,
                VAlign::Center,
                false,
                false,
            );
            x += w2 + 12.0;
            let w3 = gfx.measure_text(&s3, FontKind::Caption, None, 160.0, false).0 + 4.0;
            gfx.draw_text(
                &s3,
                Rect::new(x, rect.y + y_off, w3, rect.h),
                FontKind::Caption,
                None,
                with_alpha(pal.text_secondary, avail_alpha),
                TextAlign::Left,
                VAlign::Center,
                false,
                false,
            );

            let badge_txt = i18n::get(if is_ready {
                "Price.ChartAvailabilityReady"
            } else {
                "Price.ChartAvailabilityWaiting"
            });
            let (bg, fg) = if is_ready {
                (pal.success_bg, pal.success_fg)
            } else {
                (pal.control_bg, pal.text_secondary)
            };
            let bw = (gfx.measure_text(badge_txt, FontKind::Caption, None, 200.0, false).0 + 20.0).max(80.0);
            let br = Rect::new(rect.right() - bw - 14.0, rect.y + 10.0 + y_off, bw, 22.0);
            gfx.fill_round(br, 10.0, with_alpha(bg, avail_alpha));
            gfx.draw_text(
                badge_txt,
                br.inset(2.0),
                FontKind::Caption,
                None,
                with_alpha(fg, avail_alpha),
                TextAlign::Center,
                VAlign::Center,
                false,
                false,
            );
        }
    }
}

fn price_prefix_label(key: &str) -> String {
    let raw = i18n::get(key);
    if let Some((prefix, _)) = raw.split_once('¥') {
        prefix.trim().to_string()
    } else {
        raw.replace("{0}", "").trim().to_string()
    }
}

fn nice_y_ticks(min_v: f64, max_v: f64, target_count: usize) -> Vec<f64> {
    let range = (max_v - min_v).max(1.0);
    let raw_step = range / (target_count as f64);
    let mag = 10f64.powf(raw_step.log10().floor());
    let norm = raw_step / mag;
    let nice_norm = if norm <= 1.5 {
        1.0
    } else if norm <= 3.0 {
        2.0
    } else if norm <= 7.0 {
        5.0
    } else {
        10.0
    };
    let step = (nice_norm * mag).max(1.0);
    let first = (min_v / step).ceil() * step;
    let mut out = Vec::new();
    let mut cur = first;
    while cur <= max_v + step * 0.01 && out.len() < 8 {
        out.push(cur);
        cur += step;
    }
    out
}

pub fn with_alpha_helper(c: D2D1_COLOR_F, a: f32) -> D2D1_COLOR_F {
    with_alpha(c, a)
}
