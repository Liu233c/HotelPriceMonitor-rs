use crate::core::{i18n, settings, stores::{self, ProxyScheme}};
use crate::ctrip::session;
use crate::ui::anim::{cubic_bezier_y, GrowlKind};
use crate::ui::gfx::{FontKind, Gfx, Rect, TextAlign, VAlign};
use crate::ui::state::{
    Action, AppState, ComboKind, HitRegistry, ModalKind, MonitorSubView, NavPage, ProxyEditorState,
    SearchDropMode, TeachingTipKind, TeachingTipPlacement,
};
use crate::ui::text_input::{InputId, NativeEditHost};
use crate::ui::theme::{rgba, with_alpha, ThemePalette};
use crate::ui::widgets::{draw_button, draw_text_box, BtnStyle};
use chrono::{Datelike, Local, NaiveDate};
use std::time::Instant;

pub fn draw(
    gfx: &mut Gfx,
    st: &mut AppState,
    hits: &mut HitRegistry,
    edit_host: &mut NativeEditHost,
    pal: &ThemePalette,
    client: Rect,
    now: Instant,
) {
    if st.search_popup.anim.is_visible(now) {
        draw_search_popup(gfx, st, hits, pal, client, now);
    } else {
        st.search_popup.last_card_rect = Rect::default();
    }
    if st.calendar_popup.anim.is_visible(now) {
        draw_calendar_popup(gfx, st, hits, pal, client, now);
    }
    if st.combo_popup.anim.is_visible(now) {
        if let Some(kind) = st.combo_popup.open.or(st.combo_popup.last_kind) {
            draw_combo_popup(gfx, st, hits, pal, client, kind, now);
        }
    }
    if st.profile_flyout.anim.is_visible(now) {
        draw_profile_flyout(gfx, st, hits, pal, client, now);
    }
    if st.modal.is_some() || (st.closing_modal.is_some() && st.modal_anim.is_visible(now)) {
        draw_modal(gfx, st, hits, edit_host, pal, client, now);
    } else if st.modal.is_none() {
        st.closing_modal = None;
    }
    if st.expected_spin_anim.is_visible(now)
        && st.active_page == NavPage::Monitor
        && st.monitor_subview == MonitorSubView::Monitoring
    {
        draw_expected_spin_popup(gfx, st, hits, pal, client, now);
    }
    if st.teaching_tip.anim.is_visible(now) {
        draw_teaching_tip(gfx, st, hits, pal, client, now);
    } else if st.teaching_tip.active.is_none() {
        st.teaching_tip.closing_kind = None;
        st.teaching_tip.last_card_rect = Rect::default();
    }
    draw_growl_stack(gfx, st, hits, pal, client, now);
}

fn push_backdrop_around(hits: &mut HitRegistry, client: Rect, keep: Rect) {
    // Top strip
    if keep.y > client.y {
        hits.push_blocking(Rect::new(client.x, client.y, client.w, keep.y - client.y), Action::BackdropDismiss);
    }
    // Bottom strip
    if keep.bottom() < client.bottom() {
        hits.push_blocking(Rect::new(client.x, keep.bottom(), client.w, client.bottom() - keep.bottom()), Action::BackdropDismiss);
    }
    // Left strip
    if keep.x > client.x {
        hits.push_blocking(Rect::new(client.x, keep.y, keep.x - client.x, keep.h), Action::BackdropDismiss);
    }
    // Right strip
    if keep.right() < client.right() {
        hits.push_blocking(Rect::new(keep.right(), keep.y, client.right() - keep.right(), keep.h), Action::BackdropDismiss);
    }
}

fn draw_search_popup(
    gfx: &mut Gfx,
    st: &mut AppState,
    hits: &mut HitRegistry,
    pal: &ThemePalette,
    client: Rect,
    now: Instant,
) {
    let a = st.search_popup.anchor;
    if a.w <= 0.0 {
        st.search_popup.last_card_rect = Rect::default();
        return;
    }
    let active_mode = if st.search_popup.mode != SearchDropMode::Hidden {
        st.search_popup.mode
    } else {
        st.search_popup.last_mode
    };
    if active_mode == SearchDropMode::Hidden {
        st.search_popup.last_card_rect = Rect::default();
        return;
    }
    let recents = if active_mode == SearchDropMode::Recent {
        stores::get_recent_searches()
    } else {
        Vec::new()
    };
    let popup_w = a.w.max(280.0).min(client.w - 24.0);
    let anim_h = st.search_popup.height_tween.value(now);
    let target_h = match active_mode {
        SearchDropMode::Hidden => return,
        SearchDropMode::Prompt | SearchDropMode::Empty | SearchDropMode::Searching => 52.0,
        SearchDropMode::Recent => 32.0 + (recents.len().clamp(1, 3) as f32) * 42.0 + 8.0,
        SearchDropMode::Results => (st.search_popup.results.len().clamp(1, 6) as f32) * 42.0 + 8.0,
    };
    let popup_h = anim_h.max(52.0);

    let px = a.x.clamp(client.x + 8.0, (client.right() - popup_w - 8.0).max(client.x + 8.0));
    let flipped = a.bottom() + 4.0 + target_h > client.bottom() - 8.0;
    let py = if !flipped {
        a.bottom() + 4.0
    } else {
        (a.y - popup_h - 4.0).max(client.y + 50.0)
    };
    let card = Rect::new(px, py, popup_w, popup_h.min(client.bottom() - py - 8.0));
    st.search_popup.last_card_rect = card;

    let op = st.search_popup.anim.opacity.value(now);
    let p = st.search_popup.anim.progress.value(now);
    let dy = (if flipped { 10.0 } else { -10.0 }) * (1.0 - p);
    let allow_hits = st.search_popup.anim.open;

    if allow_hits {
        hits.push_blocking(card, Action::Noop);
    }

    let guard = gfx.push_transform_opacity(card, 0.0, dy, 1.0, 1.0, card.x, card.y, op);
    gfx.fill_solid_popup(card, 8.0, pal, 1.0);
    gfx.push_clip(card.inset(1.0));

    match active_mode {
        SearchDropMode::Prompt => {
            gfx.draw_glyph('\u{E721}', Rect::new(card.x + 14.0, card.y, 18.0, card.h), 15.0, pal.text_secondary);
            gfx.draw_text(
                i18n::get("Price.SearchPrompt"),
                Rect::new(card.x + 42.0, card.y, card.w - 56.0, card.h),
                FontKind::Body,
                None,
                pal.text_secondary,
                TextAlign::Left,
                VAlign::Center,
                false,
                true,
            );
        }
        SearchDropMode::Empty => {
            gfx.draw_glyph('\u{E783}', Rect::new(card.x + 14.0, card.y, 18.0, card.h), 15.0, pal.text_secondary);
            gfx.draw_text(
                i18n::get("Price.SearchNoResults"),
                Rect::new(card.x + 42.0, card.y, card.w - 56.0, card.h),
                FontKind::Body,
                None,
                pal.text_secondary,
                TextAlign::Left,
                VAlign::Center,
                false,
                true,
            );
        }
        SearchDropMode::Searching => {
            gfx.draw_progress_ring(
                card.x + 23.0,
                card.cy(),
                7.0,
                1.8,
                crate::ui::gfx::progress_ring_elapsed(now),
                pal.accent,
            );
            gfx.draw_text(
                i18n::get("Price.SearchingHotels"),
                Rect::new(card.x + 42.0, card.y, card.w - 56.0, card.h),
                FontKind::Body,
                None,
                pal.text_secondary,
                TextAlign::Left,
                VAlign::Center,
                false,
                true,
            );
        }
        SearchDropMode::Recent => {
            let hdr = Rect::new(card.x + 14.0, card.y + 4.0, card.w - 24.0, 28.0);
            gfx.draw_glyph('\u{E81C}', Rect::new(hdr.x, hdr.y + 1.0, 14.0, hdr.h), 12.0, pal.text_secondary);
            gfx.draw_text(
                i18n::get("Price.RecentSearches"),
                Rect::new(hdr.x + 20.0, hdr.y, (hdr.w - 84.0).max(40.0), hdr.h),
                FontKind::Caption,
                None,
                pal.text_secondary,
                TextAlign::Left,
                VAlign::Center,
                false,
                true,
            );
            let clr_lbl = i18n::get("Price.ClearRecentSearches");
            let cw = (gfx.measure_text(clr_lbl, FontKind::Caption, None, 80.0, false).0 + 12.0).max(38.0);
            let clr_r = Rect::new(hdr.right() - cw, hdr.y + 2.0, cw, 24.0);
            let clr_act = Action::SearchRecentClear;
            let clr_ht = hits.hover_factor(st.hover_action.as_ref(), &clr_act);
            if clr_ht > 0.005 {
                gfx.fill_round(clr_r, 4.0, with_alpha(pal.subtle_hover, clr_ht));
            }
            gfx.draw_text(
                clr_lbl,
                clr_r,
                FontKind::Caption,
                None,
                pal.text_secondary,
                TextAlign::Center,
                VAlign::Center,
                false,
                false,
            );
            if allow_hits && !recents.is_empty() {
                hits.push(clr_r, clr_act);
            }

            let mut ry = card.y + 36.0;
            if recents.is_empty() {
                gfx.draw_text(
                    i18n::get("Price.SearchPrompt"),
                    Rect::new(card.x + 14.0, ry, card.w - 28.0, 36.0),
                    FontKind::Body,
                    None,
                    pal.text_secondary,
                    TextAlign::Left,
                    VAlign::Center,
                    false,
                    true,
                );
            } else {
                for item in recents.iter().take(3) {
                    let row = Rect::new(card.x + 4.0, ry, card.w - 8.0, 42.0);
                    let sel_act = Action::SearchRecentSelect(item.hotel_id);
                    let sel_ht = hits.hover_factor(st.hover_action.as_ref(), &sel_act);
                    if sel_ht > 0.005 {
                        gfx.fill_round(row, 4.0, with_alpha(pal.subtle_hover, sel_ht));
                    }
                    let del_r = Rect::new(row.right() - 30.0, row.y + (row.h - 24.0) * 0.5, 24.0, 24.0);
                    let del_act = Action::SearchRecentDelete(item.hotel_id);
                    let del_ht = hits.hover_factor(st.hover_action.as_ref(), &del_act);
                    if del_ht > 0.005 {
                        gfx.fill_round(del_r, 4.0, with_alpha(pal.subtle_pressed, del_ht));
                    }
                    gfx.draw_glyph('\u{E81C}', Rect::new(row.x + 10.0, row.y + 1.0, 14.0, row.h), 12.0, pal.text_secondary);

                    let city_w = if item.city_name.is_empty() {
                        0.0
                    } else {
                        let cw = gfx.measure_text(&item.city_name, FontKind::Caption, None, 96.0, false).0 + 4.0;
                        gfx.draw_text(
                            &item.city_name,
                            Rect::new(del_r.x - 8.0 - cw, row.y, cw, row.h),
                            FontKind::Caption,
                            None,
                            pal.text_secondary,
                            TextAlign::Right,
                            VAlign::Center,
                            false,
                            true,
                        );
                        cw + 12.0
                    };
                    let name_x = row.x + 32.0;
                    let name_w = (del_r.x - 8.0 - city_w - name_x).max(40.0);
                    gfx.draw_text(
                        &item.name,
                        Rect::new(name_x, row.y, name_w, row.h),
                        FontKind::Body,
                        None,
                        pal.text_primary,
                        TextAlign::Left,
                        VAlign::Center,
                        false,
                        true,
                    );
                    gfx.draw_glyph('\u{E711}', del_r, 10.0, pal.text_secondary);
                    if allow_hits {
                        hits.push(Rect::new(row.x, row.y, del_r.x - row.x, row.h), sel_act);
                        hits.push(del_r, del_act);
                    }
                    ry += 42.0;
                }
            }
        }
        SearchDropMode::Results => {
            gfx.push_clip(card.inset(4.0));
            let mut ry = card.y + 4.0;
            for (idx, h) in st.search_popup.results.iter().take(6).enumerate() {
                let row = Rect::new(card.x + 4.0, ry, card.w - 8.0, 42.0);
                let act = Action::SearchResultSelect(h.hotel_id);
                let sel_ht = if st.search_popup.selected_idx == Some(idx) {
                    1.0
                } else {
                    hits.hover_factor(st.hover_action.as_ref(), &act)
                };
                if sel_ht > 0.005 {
                    gfx.fill_round(row, 4.0, with_alpha(pal.subtle_hover, sel_ht));
                }
                let city_w = if h.city_name.is_empty() {
                    0.0
                } else {
                    let cw = gfx.measure_text(&h.city_name, FontKind::Caption, None, 96.0, false).0 + 4.0;
                    gfx.draw_text(
                        &h.city_name,
                        Rect::new(row.right() - 10.0 - cw, row.y, cw, row.h),
                        FontKind::Caption,
                        None,
                        pal.text_secondary,
                        TextAlign::Right,
                        VAlign::Center,
                        false,
                        true,
                    );
                    cw + 12.0
                };
                gfx.draw_text(
                    &h.name,
                    Rect::new(row.x + 10.0, row.y, (row.w - 20.0 - city_w).max(40.0), row.h),
                    FontKind::Body,
                    None,
                    pal.text_primary,
                    TextAlign::Left,
                    VAlign::Center,
                    false,
                    true,
                );
                if allow_hits {
                    hits.push(row, act);
                }
                ry += 42.0;
            }
            gfx.pop_clip();
        }
        SearchDropMode::Hidden => {}
    }
    gfx.pop_clip();
    gfx.pop_transform_opacity(guard);
}

fn draw_calendar_popup(
    gfx: &mut Gfx,
    st: &AppState,
    hits: &mut HitRegistry,
    pal: &ThemePalette,
    client: Rect,
    now: Instant,
) {
    let cal_w = 296.0f32;
    let cal_h = 316.0f32;
    let a = st.calendar_popup.anchor;
    let px = a.x.clamp(client.x + 8.0, (client.right() - cal_w - 8.0).max(client.x + 8.0));
    let flipped = a.bottom() + 6.0 + cal_h > client.bottom() - 8.0;
    let py = if !flipped {
        a.bottom() + 6.0
    } else {
        (a.y - cal_h - 6.0).max(client.y + 52.0)
    };
    let card = Rect::new(px, py, cal_w, cal_h);

    let op = st.calendar_popup.anim.opacity.value(now);
    let p = st.calendar_popup.anim.progress.value(now);
    let dy = (if flipped { 12.0 } else { -12.0 }) * (1.0 - p);
    let sy = 0.94 + 0.06 * p;
    let pivot_y = if flipped { card.bottom() } else { card.y };

    if st.calendar_popup.anim.open {
        hits.push_blocking(client, Action::BackdropDismiss);
        hits.push_blocking(card, Action::Noop);
    }
    let guard = gfx.push_transform_opacity(card, 0.0, dy, 1.0, sy, card.cx(), pivot_y, op);
    gfx.fill_solid_popup(card, 8.0, pal, 1.0);

    let yr = st.calendar_popup.view_year;
    let mo = st.calendar_popup.view_month;
    let mt = st.calendar_popup.month_slide.value(now).clamp(0.0, 1.0);
    let mdir = st.calendar_popup.month_dir;
    let fmt_ym = |y: i32, m: u32| {
        if i18n::is_english() {
            format!("{y}-{m:02}")
        } else {
            format!("{y}年{m}月")
        }
    };
    let hdr_r = Rect::new(card.x + 12.0, card.y + 10.0, card.w - 24.0, 32.0);
    let hdr_txt_r = Rect::new(hdr_r.x + 6.0, hdr_r.y, hdr_r.w - 72.0, hdr_r.h);
    gfx.push_clip(hdr_txt_r);
    if mt < 0.999 {
        let prev_lbl = fmt_ym(st.calendar_popup.prev_year, st.calendar_popup.prev_month);
        gfx.draw_text(
            &prev_lbl,
            Rect::new(hdr_txt_r.x, hdr_txt_r.y - mdir * 12.0 * mt, hdr_txt_r.w, hdr_txt_r.h),
            FontKind::BodyStrong,
            None,
            with_alpha(pal.text_primary, 1.0 - mt),
            TextAlign::Left,
            VAlign::Center,
            false,
            false,
        );
    }
    let hdr_lbl = fmt_ym(yr, mo);
    gfx.draw_text(
        &hdr_lbl,
        Rect::new(hdr_txt_r.x, hdr_txt_r.y + mdir * 12.0 * (1.0 - mt), hdr_txt_r.w, hdr_txt_r.h),
        FontKind::BodyStrong,
        None,
        with_alpha(pal.text_primary, mt),
        TextAlign::Left,
        VAlign::Center,
        false,
        false,
    );
    gfx.pop_clip();
    draw_button(
        gfx,
        hits,
        pal,
        Rect::new(hdr_r.right() - 62.0, hdr_r.y + 2.0, 28.0, 28.0),
        "",
        Some('\u{E70E}'),
        BtnStyle::Subtle,
        true,
        st.hover_action.as_ref(),
        st.pressed_action.as_ref(),
        Action::CalPrevMonth,
        4.0,
    );
    draw_button(
        gfx,
        hits,
        pal,
        Rect::new(hdr_r.right() - 30.0, hdr_r.y + 2.0, 28.0, 28.0),
        "",
        Some('\u{E70D}'),
        BtnStyle::Subtle,
        true,
        st.hover_action.as_ref(),
        st.pressed_action.as_ref(),
        Action::CalNextMonth,
        4.0,
    );

    gfx.draw_line(
        (card.x + 1.0, card.y + 46.0),
        (card.right() - 1.0, card.y + 46.0),
        1.0,
        pal.divider,
        false,
    );

    let cell_w = (card.w - 24.0) / 7.0;
    let gx = card.x + 12.0;
    let wk_y = card.y + 52.0;
    let weekdays = if i18n::is_english() {
        ["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"]
    } else {
        ["日", "一", "二", "三", "四", "五", "六"]
    };
    for (i, wd) in weekdays.iter().enumerate() {
        gfx.draw_text(
            wd,
            Rect::new(gx + i as f32 * cell_w, wk_y, cell_w, 24.0),
            FontKind::CaptionStrong,
            None,
            pal.text_secondary,
            TextAlign::Center,
            VAlign::Center,
            false,
            false,
        );
    }

    let today = Local::now().date_naive();
    let min_date = if st.calendar_popup.is_check_in {
        today
    } else {
        st.check_in.succ_opt().unwrap_or(today)
    };
    let selected_date = if st.calendar_popup.is_check_in {
        st.check_in
    } else {
        st.check_out
    };

    let cell_h = 36.0f32;
    let start_y = wk_y + 28.0;
    let grid_clip = Rect::new(card.x + 8.0, start_y - 2.0, card.w - 16.0, 6.0 * cell_h + 4.0);

    let draw_cal_grid = |gfx: &mut Gfx,
                         hits: &mut HitRegistry,
                         gyr: i32,
                         gmo: u32,
                         cal_alpha: f32,
                         allow_hits: bool| {
        let first = NaiveDate::from_ymd_opt(gyr, gmo, 1).unwrap_or(today);
        let offset = first.weekday().num_days_from_sunday() as i64;
        let grid_start = first - chrono::Duration::days(offset);
        for row in 0..6 {
            for col in 0..7 {
                let d = grid_start + chrono::Duration::days((row * 7 + col) as i64);
                let cr = Rect::new(gx + col as f32 * cell_w, start_y + row as f32 * cell_h, cell_w, cell_h);
                let in_month = d.month() == gmo && d.year() == gyr;
                let disabled = d < min_date;
                let is_sel = d == selected_date;
                let is_today = d == today;
                let act = Action::CalSelectDate(d.year(), d.month(), d.day());
                let cal_ht = if !disabled && allow_hits {
                    hits.hover_factor(st.hover_action.as_ref(), &act)
                } else {
                    0.0
                };

                let rad = (cell_w.min(cell_h) * 0.5) - 3.0;
                if is_sel {
                    gfx.fill_circle(cr.cx(), cr.cy(), rad, with_alpha(pal.accent, cal_alpha));
                } else if cal_ht > 0.005 {
                    gfx.fill_circle(cr.cx(), cr.cy(), rad, with_alpha(pal.subtle_hover, cal_alpha * cal_ht));
                }
                if is_today && !is_sel {
                    gfx.stroke_circle(cr.cx(), cr.cy(), rad, 1.0, with_alpha(pal.accent, cal_alpha));
                }

                let fg = if is_sel {
                    pal.accent_fg
                } else if disabled {
                    pal.text_disabled
                } else if !in_month {
                    pal.text_tertiary
                } else {
                    pal.text_primary
                };
                gfx.draw_text(
                    &d.day().to_string(),
                    cr,
                    if is_sel || is_today { FontKind::CaptionStrong } else { FontKind::Caption },
                    None,
                    with_alpha(fg, cal_alpha),
                    TextAlign::Center,
                    VAlign::Center,
                    false,
                    false,
                );
                if !disabled && allow_hits {
                    hits.push(cr, act);
                }
            }
        }
    };

    gfx.push_clip(grid_clip);
    if mt < 0.999 {
        let pg = gfx.push_transform_opacity(
            grid_clip,
            0.0,
            -mdir * 32.0 * mt,
            1.0,
            1.0,
            grid_clip.cx(),
            grid_clip.cy(),
            (1.0 - mt).clamp(0.0, 1.0),
        );
        draw_cal_grid(gfx, hits, st.calendar_popup.prev_year, st.calendar_popup.prev_month, 1.0, false);
        gfx.pop_transform_opacity(pg);
    }
    let cg = gfx.push_transform_opacity(
        grid_clip,
        0.0,
        mdir * 32.0 * (1.0 - mt),
        1.0,
        1.0,
        grid_clip.cx(),
        grid_clip.cy(),
        mt,
    );
    draw_cal_grid(gfx, hits, yr, mo, 1.0, st.calendar_popup.anim.open && mt > 0.35);
    gfx.pop_transform_opacity(cg);
    gfx.pop_clip();
    gfx.pop_transform_opacity(guard);
}

fn draw_combo_popup(
    gfx: &mut Gfx,
    st: &mut AppState,
    hits: &mut HitRegistry,
    pal: &ThemePalette,
    client: Rect,
    kind: ComboKind,
    now: Instant,
) {
    let cfg = settings::get();
    let proxy_cfg = stores::get_proxy_config();
    let (items, active_idx): (Vec<String>, usize) = match kind {
        ComboKind::Priority => ((0..=10).map(|i| i.to_string()).collect(), cfg.gotify_priority.clamp(0, 10) as usize),
        ComboKind::Theme => (
            vec![
                i18n::get("ThemeSystem.Content").to_string(),
                i18n::get("ThemeLight.Content").to_string(),
                i18n::get("ThemeDark.Content").to_string(),
            ],
            match cfg.theme.as_str() {
                "Light" => 1,
                "Dark" => 2,
                _ => 0,
            },
        ),
        ComboKind::Language => (
            vec![
                i18n::get("LanguageChinese.Content").to_string(),
                i18n::get("LanguageEnglish.Content").to_string(),
            ],
            if cfg.language == "en-US" { 1 } else { 0 },
        ),
        ComboKind::ProxyStrategy => (
            vec![
                i18n::get("ProxyStrategy.RoundRobin").to_string(),
                i18n::get("ProxyStrategy.Random").to_string(),
                i18n::get("ProxyStrategy.Failover").to_string(),
            ],
            proxy_cfg.strategy as usize,
        ),
    };

    let a = st.combo_popup.anchor;
    let pad_y = 4.0f32;
    let pad_x = 4.0f32;
    let row_h = 32.0f32;
    let row_gap = 2.0f32;
    let n = items.len().max(1);
    let raw_h = pad_y * 2.0 + n as f32 * row_h + (n.saturating_sub(1)) as f32 * row_gap;
    let pw = (a.w + pad_x * 2.0).max(128.0).min(client.w - 16.0);
    let max_h = (client.h - 80.0).max(120.0);
    let ph = raw_h.min(max_h);
    let px = (a.x - pad_x).clamp(client.x + 8.0, (client.right() - pw - 8.0).max(client.x + 8.0));

    // Lock the layout anchor index on open so selecting a new item never shifts the popup while closing
    let anchor_idx = *st.combo_popup.locked_active_idx.get_or_insert(active_idx);
    let avail_h = (ph - pad_y * 2.0 - (n.saturating_sub(1)) as f32 * row_gap).max(20.0);
    let eff_row_h = (avail_h / n as f32).min(row_h);
    let sel_offset_y = pad_y + anchor_idx as f32 * (eff_row_h + row_gap);
    let py = (a.y - sel_offset_y).clamp(
        client.y + 50.0,
        (client.bottom() - ph - 8.0).max(client.y + 50.0),
    );
    let card = Rect::new(px, py, pw, ph);

    let op = st.combo_popup.anim.opacity.value(now);
    let p = st.combo_popup.anim.progress.value(now).clamp(0.0, 1.0);

    // Authentic WinUI 3 SplitOpenThemeAnimation: expands upward & downward from the anchored item
    let start_top = a.y.clamp(card.y, card.bottom());
    let start_bot = a.bottom().clamp(start_top, card.bottom());
    let cur_top = start_top + (card.y - start_top) * p;
    let cur_bot = start_bot + (card.bottom() - start_bot) * p;
    let cur_card = Rect::new(card.x, cur_top, card.w, (cur_bot - cur_top).max(a.h.min(card.h)));
    let pivot_y = card.y + sel_offset_y + eff_row_h * 0.5;

    if st.combo_popup.anim.open {
        hits.push_blocking(client, Action::BackdropDismiss);
        hits.push_blocking(card, Action::Noop);
    }
    let guard = gfx.push_transform_opacity(cur_card, 0.0, 0.0, 1.0, 1.0, cur_card.cx(), pivot_y, op);
    gfx.fill_solid_popup(cur_card, 8.0, pal, 1.0);

    gfx.push_clip(cur_card.inset(2.0));
    let mut y = card.y + pad_y;
    for (idx, lbl) in items.iter().enumerate() {
        let item_cy = y + eff_row_h * 0.5;
        let split_dy = (item_cy - pivot_y) * 0.14 * (1.0 - p);
        let row = Rect::new(card.x + pad_x, y - split_dy, card.w - pad_x * 2.0, eff_row_h);
        let act = Action::SelectCombo(kind, idx as u8);
        let is_sel = idx == active_idx;
        let is_prs = st.pressed_action.as_ref() == Some(&act);
        let ht = hits.hover_factor(st.hover_action.as_ref(), &act);

        if is_prs {
            gfx.fill_round(row, 4.0, pal.subtle_pressed);
        } else if is_sel {
            let bg = crate::ui::theme::lerp_color(pal.subtle_hover, pal.subtle_pressed, ht * 0.65);
            gfx.fill_round(row, 4.0, bg);
        } else if ht > 0.005 {
            gfx.fill_round(row, 4.0, with_alpha(pal.subtle_hover, ht));
        }

        if is_sel {
            let pill_h = if is_prs { 10.0 } else { 16.0 };
            gfx.fill_round(
                Rect::new(row.x + 0.5, row.cy() - pill_h * 0.5, 3.0, pill_h),
                1.5,
                pal.accent,
            );
        }
        gfx.draw_text(
            lbl,
            Rect::new(row.x + 11.0, row.y, row.w - 20.0, row.h),
            FontKind::Body,
            Some(14.0),
            if is_prs { pal.text_secondary } else { pal.text_primary },
            TextAlign::Left,
            VAlign::Center,
            false,
            true,
        );
        if st.combo_popup.anim.open {
            hits.push(row, act);
        }
        y += eff_row_h + row_gap;
    }
    gfx.pop_clip();
    gfx.pop_transform_opacity(guard);
}

fn draw_profile_flyout(
    gfx: &mut Gfx,
    st: &AppState,
    hits: &mut HitRegistry,
    pal: &ThemePalette,
    client: Rect,
    now: Instant,
) {
    let accounts = session::get_saved_accounts();
    let show_n = accounts.len().min(6);
    let mut labels: Vec<String> = Vec::with_capacity(show_n + 3);
    for acc in accounts.iter().take(6) {
        let name = if acc.nickname.is_empty() {
            i18n::get("Account.NameNotSet")
        } else {
            acc.nickname.as_str()
        };
        let lbl = if !acc.level.trim().is_empty() {
            format!("{name} · {}", acc.level.trim())
        } else {
            name.to_string()
        };
        labels.push(lbl);
    }
    let add_lbl = i18n::get("Account.AddAccount");
    let mg_lbl = i18n::get("Account.ManageAccounts");
    let so_lbl = i18n::get("Account.SignOutCurrent");
    let signed_in = session::is_signed_in();

    let mut max_tw = gfx
        .measure_text(add_lbl, FontKind::Body, None, 220.0, false)
        .0
        .max(gfx.measure_text(mg_lbl, FontKind::Body, None, 220.0, false).0);
    if signed_in {
        max_tw = max_tw.max(gfx.measure_text(so_lbl, FontKind::Body, None, 220.0, false).0);
    }
    for l in &labels {
        max_tw = max_tw.max(gfx.measure_text(l, FontKind::Body, None, 220.0, false).0);
    }
    let fw = (max_tw + 68.0).clamp(200.0, 280.0);

    let row_h = 34.0f32;
    let row_step = 36.0f32;
    let list_h = if show_n == 0 {
        0.0
    } else {
        show_n as f32 * row_step + 8.0
    };
    let signout_h = if signed_in { 8.0 + row_step } else { 0.0 };
    let fh = 10.0 + list_h + row_step * 2.0 + signout_h;

    let a = st.profile_flyout.anchor;
    let op = st.profile_flyout.anim.opacity.value(now);
    let p = st.profile_flyout.anim.progress.value(now);
    let (px, py, dy, pivot_x, pivot_y) = if st.profile_flyout.from_bottom {
        let px = a.x.clamp(client.x + 8.0, (client.right() - fw - 8.0).max(client.x + 8.0));
        let py = (a.y - fh - 6.0).max(client.y + 52.0);
        (px, py, 10.0 * (1.0 - p), px, py + fh)
    } else {
        let px = (a.right() - fw).clamp(client.x + 8.0, (client.right() - fw - 8.0).max(client.x + 8.0));
        let py = (a.bottom() + 6.0).min(client.bottom() - fh - 8.0).max(client.y + 52.0);
        (px, py, -10.0 * (1.0 - p), px + fw, py)
    };
    let card = Rect::new(px, py, fw, fh);
    let sx = 0.96 + 0.04 * p;
    let sy = 0.94 + 0.06 * p;

    if st.profile_flyout.anim.open {
        hits.push_blocking(client, Action::BackdropDismiss);
        hits.push_blocking(card, Action::Noop);
    }
    let guard = gfx.push_transform_opacity(card, 0.0, dy, sx, sy, pivot_x, pivot_y, op);
    gfx.fill_mica_surface(card, 8.0, pal, op);

    let mut y = card.y + 5.0;
    for (acc, lbl) in accounts.iter().take(6).zip(labels.iter()) {
        let row = Rect::new(card.x + 4.0, y, card.w - 8.0, row_h);
        let act = Action::ProfileFlyoutSwitch(acc.id.clone());
        draw_menu_row(
            gfx,
            hits,
            pal,
            row,
            if acc.is_active { '\u{E73E}' } else { '\u{E77B}' },
            lbl,
            pal.text_primary,
            st.hover_action.as_ref(),
            act,
        );
        y += row_step;
    }

    if show_n > 0 {
        gfx.draw_line((card.x + 1.0, y + 3.0), (card.right() - 1.0, y + 3.0), 1.0, pal.divider, false);
        y += 8.0;
    }

    let add_r = Rect::new(card.x + 4.0, y, card.w - 8.0, row_h);
    draw_menu_row(gfx, hits, pal, add_r, '\u{E710}', add_lbl, pal.text_primary, st.hover_action.as_ref(), Action::ProfileFlyoutAdd);
    y += row_step;

    let mg_r = Rect::new(card.x + 4.0, y, card.w - 8.0, row_h);
    draw_menu_row(gfx, hits, pal, mg_r, '\u{E77B}', mg_lbl, pal.text_primary, st.hover_action.as_ref(), Action::ProfileFlyoutManage);
    y += row_step;

    if signed_in {
        gfx.draw_line((card.x + 1.0, y + 3.0), (card.right() - 1.0, y + 3.0), 1.0, pal.divider, false);
        y += 8.0;
        let so_r = Rect::new(card.x + 4.0, y, card.w - 8.0, row_h);
        draw_menu_row(gfx, hits, pal, so_r, '\u{E7E8}', so_lbl, pal.text_primary, st.hover_action.as_ref(), Action::ProfileFlyoutSignOut);
    }
    gfx.pop_transform_opacity(guard);
}

#[allow(clippy::too_many_arguments)]
fn draw_menu_row(
    gfx: &mut Gfx,
    hits: &mut HitRegistry,
    pal: &ThemePalette,
    r: Rect,
    icon: char,
    label: &str,
    fg: windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F,
    hovered: Option<&Action>,
    act: Action,
) {
    let ht = hits.hover_factor(hovered, &act);
    if ht > 0.005 {
        gfx.fill_round(r, 4.0, with_alpha(pal.subtle_hover, ht));
    }
    gfx.draw_glyph(icon, Rect::new(r.x + 8.0, r.y, 20.0, r.h), 15.0, fg);
    gfx.draw_text(
        label,
        Rect::new(r.x + 38.0, r.y, r.w - 46.0, r.h),
        FontKind::Body,
        None,
        fg,
        TextAlign::Left,
        VAlign::Center,
        false,
        true,
    );
    hits.push(r, act);
}

fn draw_modal(
    gfx: &mut Gfx,
    st: &mut AppState,
    hits: &mut HitRegistry,
    edit_host: &mut NativeEditHost,
    pal: &ThemePalette,
    client: Rect,
    now: Instant,
) {
    let active = st.modal.is_some();
    let op = st.modal_anim.opacity.value(now);
    let p = st.modal_anim.progress.value(now);
    let scale = if active { 1.05 - 0.05 * p } else { 0.97 + 0.03 * p };

    if active {
        hits.push_blocking(client, Action::Noop);
    }
    gfx.fill_rect(client, with_alpha(pal.dialog_scrim, op));

    let Some(modal) = st.modal.clone().or_else(|| st.closing_modal.clone()) else {
        return;
    };
    if let ModalKind::ProxyEditor(pe) = modal {
        let dw = 720.0f32.min(client.w - 36.0);
        let dh = 500.0f32.min(client.h - 36.0);
        let dlg = Rect::new(
            client.x + (client.w - dw) * 0.5,
            client.y + (client.h - dh) * 0.5,
            dw,
            dh,
        );
        let guard = gfx.push_transform_opacity(dlg, 0.0, 0.0, scale, scale, dlg.cx(), dlg.cy(), op);
        draw_proxy_editor_modal(gfx, st, hits, edit_host, pal, client, &pe);
        gfx.pop_transform_opacity(guard);
        return;
    }

    let (title, body, primary, secondary, close, check_lbl, check_on, link_lbl): (
        String,
        String,
        Option<(&'static str, BtnStyle)>,
        Option<&'static str>,
        &'static str,
        Option<&'static str>,
        bool,
        Option<&'static str>,
    ) = match &modal {
        ModalKind::PrivacyConsent => (
            i18n::get("Privacy.Title").to_string(),
            i18n::get("Privacy.Body").to_string(),
            Some((i18n::get("Privacy.Accept"), BtnStyle::Accent)),
            None,
            i18n::get("Privacy.Decline"),
            None,
            false,
            Some(i18n::get("Privacy.Link")),
        ),
        ModalKind::CloseBehavior { remember } => (
            i18n::get("CloseDialog.Title").to_string(),
            i18n::get("CloseDialog.Message").to_string(),
            Some((i18n::get("CloseDialog.Minimize"), BtnStyle::Accent)),
            Some(i18n::get("CloseDialog.Exit")),
            i18n::get("Common.Cancel"),
            Some(i18n::get("CloseDialog.Remember")),
            *remember,
            None,
        ),
        ModalKind::SignOutConfirm => (
            i18n::get("Account.SignOutTitle").to_string(),
            i18n::get("Account.SignOutConfirm").to_string(),
            Some((i18n::get("Account.SignOut"), BtnStyle::Danger)),
            None,
            i18n::get("Common.Cancel"),
            None,
            false,
            None,
        ),
        ModalKind::RemoveAccountConfirm { label, .. } => (
            i18n::get("Account.RemoveTitle").to_string(),
            i18n::fmt("Account.RemoveConfirm", &[label]),
            Some((i18n::get("Account.Remove"), BtnStyle::Danger)),
            None,
            i18n::get("Common.Cancel"),
            None,
            false,
            None,
        ),
        ModalKind::ClearWatchedConfirm => (
            i18n::get("Price.ClearWatchedRoomData").to_string(),
            i18n::get("ClearHistoryConfirm").to_string(),
            Some((i18n::get("Price.ClearWatchedRoomData"), BtnStyle::Danger)),
            None,
            i18n::get("Common.Cancel"),
            None,
            false,
            None,
        ),
        ModalKind::ClearHistoryConfirm => (
            i18n::get("ClearHistoryCard.Header").to_string(),
            i18n::get("ClearHistoryConfirm").to_string(),
            Some((i18n::get("ClearHistoryButton.Content"), BtnStyle::Danger)),
            None,
            i18n::get("Common.Cancel"),
            None,
            false,
            None,
        ),
        ModalKind::ClearPriceDropsConfirm => (
            i18n::get("History.ClearTitle").to_string(),
            i18n::get("History.ClearConfirm").to_string(),
            Some((i18n::get("History.ClearButton"), BtnStyle::Danger)),
            None,
            i18n::get("Common.Cancel"),
            None,
            false,
            None,
        ),
        ModalKind::SessionExpired => (
            i18n::get("Push.SessionExpiredTitle").to_string(),
            i18n::get("Push.SessionExpiredMessage").to_string(),
            Some((i18n::get("Push.SessionExpiredAction"), BtnStyle::Accent)),
            None,
            i18n::get("Push.SessionExpiredLater"),
            None,
            false,
            None,
        ),
        ModalKind::FetchFailureWarning { count, detail, paused_monitor } => {
            let mut msg = i18n::fmt("FetchWarning.Message", &[&count.to_string()]);
            if *paused_monitor {
                msg.push_str("\n\n");
                msg.push_str(i18n::get("FetchWarning.AutoPausedLine"));
            }
            if !detail.trim().is_empty() {
                msg.push_str("\n\n");
                msg.push_str(&i18n::fmt("FetchWarning.Detail", &[detail]));
            }
            (
                i18n::get("FetchWarning.Title").to_string(),
                msg,
                Some((i18n::get("FetchWarning.OpenAccounts"), BtnStyle::Accent)),
                None,
                i18n::get("Common.GotIt"),
                None,
                false,
                None,
            )
        }
        ModalKind::ExpiredRoomsCleaned { summary } => (
            i18n::get("Price.ExpiredRoomsCleanedTitle").to_string(),
            summary.clone(),
            None,
            None,
            i18n::get("Common.GotIt"),
            None,
            false,
            None,
        ),
        ModalKind::ConvertToPrice { hotel, room, stay, price, offer_details, .. } => {
            let mut msg = i18n::fmt("Price.ConvertToPriceMessage", &[hotel, room, stay, price]);
            if !offer_details.is_empty() {
                msg.push('\n');
                msg.push_str(&i18n::fmt("Price.ConvertToPriceOfferLabel", &[offer_details]));
            }
            (
                i18n::get("Price.ConvertToPriceTitle").to_string(),
                msg,
                Some((i18n::get("Price.ConvertToPricePrimary"), BtnStyle::Accent)),
                Some(i18n::get("Price.ConvertDialogRemove")),
                i18n::get("Price.ConvertDialogKeep"),
                None,
                false,
                None,
            )
        }
        ModalKind::ConvertToAvailability { hotel, room, stay, .. } => (
            i18n::get("Price.ConvertToAvailabilityTitle").to_string(),
            i18n::fmt("Price.ConvertToAvailabilityMessage", &[hotel, room, stay]),
            Some((i18n::get("Price.ConvertToAvailabilityPrimary"), BtnStyle::Accent)),
            Some(i18n::get("Price.ConvertDialogRemove")),
            i18n::get("Price.ConvertDialogKeep"),
            None,
            false,
            None,
        ),
        ModalKind::ProxyEditor(_) => unreachable!(),
    };

    let dw = 460.0f32.min(client.w - 48.0);
    let body_w = dw - 48.0;
    let (_, bh) = gfx.measure_text(&body, FontKind::Body, None, body_w, true);
    let extra_h = (if link_lbl.is_some() { 28.0 } else { 0.0 })
        + (if check_lbl.is_some() { 34.0 } else { 0.0 });
    let dh = (24.0 + 30.0 + 12.0 + bh + extra_h + 24.0 + 76.0).clamp(194.0, client.h - 48.0);
    let dlg = Rect::new(
        client.x + (client.w - dw) * 0.5,
        client.y + (client.h - dh) * 0.5,
        dw,
        dh,
    );

    let guard = gfx.push_transform_opacity(dlg, 0.0, 0.0, scale, scale, dlg.cx(), dlg.cy(), op);
    gfx.draw_card(dlg, 8.0, pal, true, 1.0);
    gfx.fill_round(dlg.inset(1.0), 7.0, pal.dialog_bg);

    gfx.draw_text(
        &title,
        Rect::new(dlg.x + 24.0, dlg.y + 20.0, body_w, 28.0),
        FontKind::Subtitle,
        None,
        pal.text_primary,
        TextAlign::Left,
        VAlign::Center,
        false,
        true,
    );

    let mut cy = dlg.y + 56.0;
    gfx.draw_text(
        &body,
        Rect::new(dlg.x + 24.0, cy, body_w, bh + 6.0),
        FontKind::Body,
        None,
        pal.text_primary,
        TextAlign::Left,
        VAlign::Top,
        true,
        false,
    );
    cy += bh + 12.0;

    if let Some(lk) = link_lbl {
        let lr = Rect::new(dlg.x + 24.0, cy, 180.0, 24.0);
        gfx.draw_text(
            lk,
            lr,
            FontKind::Body,
            None,
            pal.accent_text,
            TextAlign::Left,
            VAlign::Center,
            false,
            false,
        );
        hits.push(lr, Action::SettingOpenPrivacy);
        cy += 28.0;
    }

    if let Some(ck) = check_lbl {
        let cr = Rect::new(dlg.x + 24.0, cy, body_w, 28.0);
        let box_r = Rect::new(cr.x, cr.y + 5.0, 18.0, 18.0);
        if check_on {
            gfx.fill_round(box_r, 4.0, pal.accent);
            gfx.draw_glyph('\u{E73E}', box_r, 11.0, pal.accent_fg);
        } else {
            gfx.stroke_round(box_r, 4.0, 1.0, pal.text_tertiary);
        }
        gfx.draw_text(
            ck,
            Rect::new(box_r.right() + 10.0, cr.y, body_w - 28.0, 28.0),
            FontKind::Body,
            None,
            pal.text_primary,
            TextAlign::Left,
            VAlign::Center,
            false,
            true,
        );
        hits.push(cr, Action::DialogToggleCheck);
    }

    // Footer bar (matches Fig 2 WinUI ContentDialog darker footer with evenly distributed full-width buttons)
    let foot = Rect::new(dlg.x + 1.0, dlg.bottom() - 77.0, dlg.w - 2.0, 76.0);
    let foot_bg = if pal.is_dark {
        rgba(0x20, 0x20, 0x20, 0xFF)
    } else {
        rgba(0xF3, 0xF3, 0xF3, 0xFF)
    };
    gfx.fill_round_corners(
        Rect::new(foot.x, foot.y + 1.0, foot.w, foot.h - 1.0),
        0.0,
        0.0,
        7.0,
        7.0,
        foot_bg,
    );
    gfx.draw_line((foot.x, foot.y), (foot.right(), foot.y), 1.0, pal.divider, false);

    let mut btns: Vec<(&str, BtnStyle, Action)> = Vec::new();
    if let Some((lbl, sty)) = primary {
        btns.push((lbl, sty, Action::DialogPrimary));
    }
    if let Some(lbl) = secondary {
        btns.push((lbl, BtnStyle::Standard, Action::DialogSecondary));
    }
    btns.push((close, BtnStyle::Standard, Action::DialogClose));

    let gap = 8.0f32;
    let bw = ((foot.w - 48.0 - gap * (btns.len().saturating_sub(1)) as f32) / btns.len().max(1) as f32).max(64.0);
    let mut bx = foot.x + 24.0;
    for (lbl, sty, act) in btns {
        draw_button(
            gfx,
            hits,
            pal,
            Rect::new(bx, foot.y + 22.0, bw, 32.0),
            lbl,
            None,
            sty,
            true,
            st.hover_action.as_ref(),
            st.pressed_action.as_ref(),
            act,
            4.0,
        );
        bx += bw + gap;
    }
    gfx.pop_transform_opacity(guard);
}

fn draw_proxy_editor_modal(
    gfx: &mut Gfx,
    st: &mut AppState,
    hits: &mut HitRegistry,
    edit_host: &mut NativeEditHost,
    pal: &ThemePalette,
    client: Rect,
    pe: &ProxyEditorState,
) {
    let dw = 720.0f32.min(client.w - 36.0);
    let dh = 500.0f32.min(client.h - 36.0);
    let dlg = Rect::new(
        client.x + (client.w - dw) * 0.5,
        client.y + (client.h - dh) * 0.5,
        dw,
        dh,
    );

    gfx.draw_card(dlg, 8.0, pal, true, 1.0);
    gfx.fill_round(dlg.inset(1.0), 7.0, pal.dialog_bg);

    gfx.draw_text(
        i18n::get("ProxyDialog.Title"),
        Rect::new(dlg.x + 24.0, dlg.y + 16.0, dlg.w - 48.0, 28.0),
        FontKind::Subtitle,
        None,
        pal.text_primary,
        TextAlign::Left,
        VAlign::Center,
        false,
        true,
    );

    let body_top = dlg.y + 52.0;
    let body_h = dlg.h - 52.0 - 64.0;
    let left_w = 228.0f32;
    let left_r = Rect::new(dlg.x + 20.0, body_top, left_w, body_h);
    gfx.fill_round(left_r, 6.0, pal.card_bg_secondary);
    gfx.stroke_round(left_r, 6.0, 1.0, pal.card_border);

    // Top Add/Delete bar in left list
    let add_lbl = i18n::get("ProxyDialog.Add");
    let del_lbl = i18n::get("ProxyDialog.Delete");
    let hw = (left_r.w - 22.0) * 0.5;
    draw_button(
        gfx,
        hits,
        pal,
        Rect::new(left_r.x + 8.0, left_r.y + 8.0, hw, 28.0),
        add_lbl,
        Some('\u{E710}'),
        BtnStyle::Standard,
        true,
        st.hover_action.as_ref(),
        st.pressed_action.as_ref(),
        Action::ProxyAddNew,
        4.0,
    );
    draw_button(
        gfx,
        hits,
        pal,
        Rect::new(left_r.x + 14.0 + hw, left_r.y + 8.0, hw, 28.0),
        del_lbl,
        Some('\u{E74D}'),
        BtnStyle::Danger,
        pe.selected.is_some(),
        st.hover_action.as_ref(),
        st.pressed_action.as_ref(),
        Action::ProxyDeleteSelected,
        4.0,
    );

    let list_r = Rect::new(left_r.x + 6.0, left_r.y + 42.0, left_r.w - 12.0, (left_r.h - 86.0).max(40.0));
    gfx.push_clip(list_r);
    if pe.nodes.is_empty() {
        gfx.draw_text(
            i18n::get("ProxyDialog.EmptyHint"),
            list_r.inset(10.0),
            FontKind::Caption,
            None,
            pal.text_secondary,
            TextAlign::Center,
            VAlign::Center,
            true,
            false,
        );
    } else {
        let mut ny = list_r.y;
        for (i, n) in pe.nodes.iter().enumerate() {
            let rr = Rect::new(list_r.x, ny, list_r.w, 42.0);
            let sel = pe.selected == Some(i);
            let act = Action::ProxyListSelect(i);
            let ht = hits.hover_factor(st.hover_action.as_ref(), &act);
            if sel {
                gfx.fill_round(rr, 4.0, pal.subtle_pressed);
                gfx.fill_round(Rect::new(rr.x + 2.0, rr.y + 8.0, 3.0, rr.h - 16.0), 1.5, pal.accent);
            } else if ht > 0.005 {
                gfx.fill_round(rr, 4.0, with_alpha(pal.subtle_hover, ht));
            }
            let title = if n.name.trim().is_empty() {
                format!("{}:{}", n.host, n.port)
            } else {
                n.name.clone()
            };
            let sch = if n.scheme == ProxyScheme::Https { "HTTPS" } else { "HTTP" };
            let sub = format!("{sch}://{}:{}", n.host, n.port);
            gfx.draw_text(
                &title,
                Rect::new(rr.x + 10.0, rr.y + 3.0, rr.w - 16.0, 18.0),
                FontKind::CaptionStrong,
                None,
                pal.text_primary,
                TextAlign::Left,
                VAlign::Center,
                false,
                true,
            );
            gfx.draw_text(
                &sub,
                Rect::new(rr.x + 10.0, rr.y + 21.0, rr.w - 16.0, 16.0),
                FontKind::Caption,
                Some(11.0),
                pal.text_secondary,
                TextAlign::Left,
                VAlign::Center,
                false,
                true,
            );
            hits.push(rr.intersect(&list_r), act);
            ny += 44.0;
        }
    }
    gfx.pop_clip();

    draw_button(
        gfx,
        hits,
        pal,
        Rect::new(left_r.x + 8.0, left_r.bottom() - 36.0, left_r.w - 16.0, 28.0),
        i18n::get("ProxyDialog.Test"),
        Some('\u{E774}'),
        BtnStyle::Standard,
        !pe.draft_host.trim().is_empty() && !pe.draft_port.trim().is_empty(),
        st.hover_action.as_ref(),
        st.pressed_action.as_ref(),
        Action::ProxyTestSelected,
        4.0,
    );

    // Right Form
    let fx = left_r.right() + 18.0;
    let fw = (dlg.right() - 22.0 - fx).max(180.0);
    let mut fy = body_top;

    // Name + Scheme row
    let sch_w = 136.0f32;
    let name_w = (fw - sch_w - 10.0).max(80.0);
    gfx.draw_text(i18n::get("ProxyForm.Name"), Rect::new(fx, fy, name_w, 18.0), FontKind::Caption, None, pal.text_secondary, TextAlign::Left, VAlign::Center, false, true);
    gfx.draw_text(i18n::get("ProxyForm.Scheme"), Rect::new(fx + name_w + 10.0, fy, sch_w, 18.0), FontKind::Caption, None, pal.text_secondary, TextAlign::Left, VAlign::Center, false, true);
    fy += 20.0;
    draw_text_box(
        gfx,
        hits,
        pal,
        edit_host,
        InputId::ProxyName,
        Rect::new(fx, fy, name_w, 32.0),
        &pe.draft_name,
        i18n::get("ProxyForm.NamePlaceholder"),
        None,
        None,
        None,
        st.hover_action.as_ref(),
    );
    draw_button(
        gfx,
        hits,
        pal,
        Rect::new(fx + name_w + 10.0, fy, 64.0, 32.0),
        "HTTP",
        None,
        if pe.draft_scheme == ProxyScheme::Http { BtnStyle::Accent } else { BtnStyle::Standard },
        true,
        st.hover_action.as_ref(),
        st.pressed_action.as_ref(),
        Action::ProxyScheme(0),
        4.0,
    );
    draw_button(
        gfx,
        hits,
        pal,
        Rect::new(fx + name_w + 78.0, fy, 68.0, 32.0),
        "HTTPS",
        None,
        if pe.draft_scheme == ProxyScheme::Https { BtnStyle::Accent } else { BtnStyle::Standard },
        true,
        st.hover_action.as_ref(),
        st.pressed_action.as_ref(),
        Action::ProxyScheme(1),
        4.0,
    );
    fy += 42.0;

    // Host + Port row
    let port_w = 110.0f32;
    let host_w = (fw - port_w - 10.0).max(80.0);
    gfx.draw_text(i18n::get("ProxyForm.Host"), Rect::new(fx, fy, host_w, 18.0), FontKind::Caption, None, pal.text_secondary, TextAlign::Left, VAlign::Center, false, true);
    gfx.draw_text(i18n::get("ProxyForm.Port"), Rect::new(fx + host_w + 10.0, fy, port_w, 18.0), FontKind::Caption, None, pal.text_secondary, TextAlign::Left, VAlign::Center, false, true);
    fy += 20.0;
    let host_rect = Rect::new(fx, fy, host_w, 32.0);
    st.proxy_host_anchor = host_rect;
    draw_text_box(
        gfx,
        hits,
        pal,
        edit_host,
        InputId::ProxyHost,
        host_rect,
        &pe.draft_host,
        i18n::get("ProxyForm.HostPlaceholder"),
        None,
        None,
        None,
        st.hover_action.as_ref(),
    );
    draw_text_box(
        gfx,
        hits,
        pal,
        edit_host,
        InputId::ProxyPort,
        Rect::new(fx + host_w + 10.0, fy, port_w, 32.0),
        &pe.draft_port,
        i18n::get("ProxyForm.PortPlaceholder"),
        None,
        None,
        None,
        st.hover_action.as_ref(),
    );
    fy += 42.0;

    // Username
    gfx.draw_text(i18n::get("ProxyForm.Username"), Rect::new(fx, fy, fw, 18.0), FontKind::Caption, None, pal.text_secondary, TextAlign::Left, VAlign::Center, false, true);
    fy += 20.0;
    draw_text_box(
        gfx,
        hits,
        pal,
        edit_host,
        InputId::ProxyUser,
        Rect::new(fx, fy, fw, 32.0),
        &pe.draft_user,
        i18n::get("ProxyForm.UsernamePlaceholder"),
        None,
        None,
        None,
        st.hover_action.as_ref(),
    );
    fy += 42.0;

    // Password
    gfx.draw_text(i18n::get("ProxyForm.PasswordOptional"), Rect::new(fx, fy, fw, 18.0), FontKind::Caption, None, pal.text_secondary, TextAlign::Left, VAlign::Center, false, true);
    fy += 20.0;
    draw_text_box(
        gfx,
        hits,
        pal,
        edit_host,
        InputId::ProxyPass,
        Rect::new(fx, fy, fw, 32.0),
        &pe.draft_pass,
        i18n::get("ProxyForm.PasswordSavedHint"),
        None,
        None,
        Some((Action::ProxyTogglePassPeek, pe.pass_masked)),
        st.hover_action.as_ref(),
    );
    fy += 40.0;

    if !pe.status_msg.is_empty() {
        gfx.draw_text(
            &pe.status_msg,
            Rect::new(fx, fy, fw, 42.0),
            FontKind::Caption,
            None,
            if pe.status_is_err { pal.danger_fg } else { pal.success_fg },
            TextAlign::Left,
            VAlign::Top,
            true,
            false,
        );
    }

    // Footer
    let foot = Rect::new(dlg.x + 1.0, dlg.bottom() - 60.0, dlg.w - 2.0, 59.0);
    gfx.fill_round(Rect::new(foot.x, foot.y + 1.0, foot.w, foot.h - 1.0), 6.0, pal.card_bg_secondary);
    gfx.draw_line((foot.x, foot.y), (foot.right(), foot.y), 1.0, pal.divider, false);

    draw_button(
        gfx,
        hits,
        pal,
        Rect::new(foot.right() - 124.0, foot.y + 13.0, 104.0, 32.0),
        i18n::get("ProxyDialog.Save"),
        None,
        BtnStyle::Accent,
        true,
        st.hover_action.as_ref(),
        st.pressed_action.as_ref(),
        Action::DialogPrimary,
        4.0,
    );
    draw_button(
        gfx,
        hits,
        pal,
        Rect::new(foot.right() - 236.0, foot.y + 13.0, 104.0, 32.0),
        i18n::get("Common.Cancel"),
        None,
        BtnStyle::Standard,
        true,
        st.hover_action.as_ref(),
        st.pressed_action.as_ref(),
        Action::DialogClose,
        4.0,
    );
}

fn draw_growl_stack(
    gfx: &mut Gfx,
    st: &mut AppState,
    hits: &mut HitRegistry,
    pal: &ThemePalette,
    client: Rect,
    now: Instant,
) {
    if st.growl.items.is_empty() {
        return;
    }
    let max_gw = 336.0f32.min((client.w - 48.0).max(220.0));
    let min_gw = 264.0f32.min(max_gw);
    let mut active_y = client.y + 48.0 + 20.0;
    let accent_for = |kind: GrowlKind| -> windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F {
        match kind {
            GrowlKind::Info => pal.accent,
            GrowlKind::Success => pal.success_fg,
            GrowlKind::Warning => pal.caution_fg,
            GrowlKind::Error => pal.danger_fg,
        }
    };
    let draw_growl_mark = |gfx: &mut Gfx,
                           kind: GrowlKind,
                           cx: f32,
                           cy: f32,
                           mark_c: windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F| {
        match kind {
            GrowlKind::Success => {
                gfx.draw_line_round((cx - 3.6, cy + 0.3), (cx - 1.1, cy + 2.8), 1.85, mark_c);
                gfx.draw_line_round((cx - 1.1, cy + 2.8), (cx + 3.8, cy - 2.6), 1.85, mark_c);
            }
            GrowlKind::Warning => {
                gfx.draw_line_round((cx, cy - 4.2), (cx, cy + 1.0), 1.85, mark_c);
                gfx.fill_circle(cx, cy + 3.9, 1.05, mark_c);
            }
            GrowlKind::Error => {
                gfx.draw_line_round((cx - 3.0, cy - 3.0), (cx + 3.0, cy + 3.0), 1.85, mark_c);
                gfx.draw_line_round((cx + 3.0, cy - 3.0), (cx - 3.0, cy + 3.0), 1.85, mark_c);
            }
            GrowlKind::Info => {
                gfx.draw_line_round((cx, cy - 0.8), (cx, cy + 4.0), 1.85, mark_c);
                gfx.fill_circle(cx, cy - 3.8, 1.05, mark_c);
            }
        }
    };

    for t in &mut st.growl.items {
        let chrome_w = 16.0 + 20.0 + 12.0 + 8.0 + 28.0 + 10.0; // 94.0
        let raw_tw = if t.title.is_empty() {
            0.0
        } else {
            gfx.measure_text(&t.title, FontKind::BodyStrong, None, 600.0, false).0
        };
        let raw_mw = if t.message.is_empty() {
            0.0
        } else {
            gfx.measure_text(&t.message, FontKind::Caption, None, 600.0, false).0
        };
        let gw = (chrome_w + raw_tw.max(raw_mw) + 6.0).clamp(min_gw, max_gw);

        let close_secs = (t.close_duration_ms.max(1) as f32) / 1000.0;
        let (dx, alpha) = if t.closing {
            let p = (now.saturating_duration_since(t.close_start).as_secs_f32() / close_secs).clamp(0.0, 1.0);
            let fade = cubic_bezier_y(0.4, 0.0, 0.2, 1.0, p);
            (0.0f32, (1.0 - fade).clamp(0.0, 1.0))
        } else {
            let p = (now.saturating_duration_since(t.created).as_secs_f32() / 0.30).clamp(0.0, 1.0);
            let slide = cubic_bezier_y(0.16, 1.0, 0.3, 1.0, p);
            let fade = cubic_bezier_y(0.4, 0.0, 0.2, 1.0, p);
            ((gw + 24.0) * (1.0 - slide), fade.clamp(0.0, 1.0))
        };
        if alpha <= 0.01 {
            continue;
        }

        let draw_y = active_y;
        let gx = client.right() - gw - 24.0 + dx;
        let text_x_rel = 16.0 + 20.0 + 12.0; // 48.0
        let text_w = (gw - chrome_w).max(80.0);

        let (_, th) = if t.title.is_empty() {
            (0.0, 0.0)
        } else {
            gfx.measure_text(&t.title, FontKind::BodyStrong, None, text_w, true)
        };
        let (_, mh) = if t.message.is_empty() {
            (0.0, 0.0)
        } else {
            gfx.measure_text(&t.message, FontKind::Caption, None, text_w, true)
        };
        let gap = if !t.title.is_empty() && !t.message.is_empty() {
            3.0
        } else {
            0.0
        };
        let content_h = (th + gap + mh).max(22.0);
        let gh = 28.0 + content_h;
        let card = Rect::new(gx, draw_y, gw, gh);
        if !t.closing {
            t.last_rect = Some((card.x, card.y, card.w, card.h));
        }

        let sw_raw = t
            .switch_at
            .map(|s| (now.saturating_duration_since(s).as_secs_f32() / 0.26).clamp(0.0, 1.0))
            .unwrap_or(1.0);
        let sw_t = cubic_bezier_y(0.16, 1.0, 0.3, 1.0, sw_raw);
        let new_accent = accent_for(t.kind);
        let accent = if let (true, Some(pk)) = (sw_t < 0.999, t.prev_kind) {
            crate::ui::theme::lerp_color(accent_for(pk), new_accent, sw_t)
        } else {
            new_accent
        };

        // Opaque WinUI 3 InfoBar card surface (no translucency bleed-through)
        gfx.draw_popup_shadow(card, 8.0, pal, alpha);
        let card_bg = if pal.is_dark {
            rgba(44, 44, 44, 255)
        } else {
            rgba(255, 255, 255, 255)
        };
        gfx.fill_round(card.inset(0.5), 7.5, with_alpha(card_bg, alpha));
        let border_c = if pal.is_dark {
            rgba(255, 255, 255, 20)
        } else {
            rgba(0, 0, 0, 18)
        };
        gfx.stroke_round(card.inset(0.5), 7.5, 1.0, with_alpha(border_c, alpha));

        // WinUI 3 20x20 InfoBar circular severity icon + clipped inner vertical scroll on switch
        let badge_cx = card.x + 16.0 + 10.0;
        let badge_cy = card.y + 14.0 + 10.0;
        gfx.fill_circle(badge_cx, badge_cy, 10.0, with_alpha(accent, alpha));
        let text_x = card.x + text_x_rel;
        let scroll_clip = Rect::new(card.x + 12.0, card.y + 6.0, card.w - 52.0, card.h - 12.0);
        gfx.push_clip(scroll_clip);

        if sw_t < 0.999 {
            if let Some(pk) = t.prev_kind {
                let prev_a = alpha * (1.0 - sw_t);
                let prev_dy = -14.0 * sw_t;
                draw_growl_mark(gfx, pk, badge_cx, badge_cy + prev_dy, with_alpha(pal.accent_fg, prev_a));
                let (_, pth) = if t.prev_title.is_empty() {
                    (0.0, 0.0)
                } else {
                    gfx.measure_text(&t.prev_title, FontKind::BodyStrong, None, text_w, true)
                };
                let (_, pmh) = if t.prev_message.is_empty() {
                    (0.0, 0.0)
                } else {
                    gfx.measure_text(&t.prev_message, FontKind::Caption, None, text_w, true)
                };
                let pgap = if !t.prev_title.is_empty() && !t.prev_message.is_empty() { 3.0 } else { 0.0 };
                let p_top = card.y + 14.0 + ((content_h - (pth + pgap + pmh)) * 0.5).max(0.0) + prev_dy;
                if !t.prev_title.is_empty() {
                    gfx.draw_text(
                        &t.prev_title,
                        Rect::new(text_x, p_top, text_w, pth.max(18.0)),
                        FontKind::BodyStrong,
                        None,
                        with_alpha(pal.text_primary, prev_a),
                        TextAlign::Left,
                        VAlign::Top,
                        true,
                        false,
                    );
                }
                if !t.prev_message.is_empty() {
                    gfx.draw_text(
                        &t.prev_message,
                        Rect::new(text_x, p_top + pth + pgap, text_w, pmh.max(16.0)),
                        FontKind::Caption,
                        None,
                        with_alpha(pal.text_secondary, prev_a),
                        TextAlign::Left,
                        VAlign::Top,
                        true,
                        false,
                    );
                }
            }
        }

        let cur_a = alpha * sw_t;
        let cur_dy = if sw_t < 0.999 { 14.0 * (1.0 - sw_t) } else { 0.0 };
        draw_growl_mark(gfx, t.kind, badge_cx, badge_cy + cur_dy, with_alpha(pal.accent_fg, cur_a));
        let pair_h = th + gap + mh;
        let text_top = card.y + 14.0 + ((content_h - pair_h) * 0.5).max(0.0) + cur_dy;
        if !t.title.is_empty() {
            gfx.draw_text(
                &t.title,
                Rect::new(text_x, text_top, text_w, th.max(18.0)),
                FontKind::BodyStrong,
                None,
                with_alpha(pal.text_primary, cur_a),
                TextAlign::Left,
                VAlign::Top,
                true,
                false,
            );
        }
        if !t.message.is_empty() {
            gfx.draw_text(
                &t.message,
                Rect::new(text_x, text_top + th + gap, text_w, mh.max(16.0)),
                FontKind::Caption,
                None,
                with_alpha(pal.text_secondary, cur_a),
                TextAlign::Left,
                VAlign::Top,
                true,
                false,
            );
        }
        gfx.pop_clip();

        let close_r = Rect::new(card.right() - 10.0 - 28.0, card.y + 10.0, 28.0, 28.0);
        let act = Action::GrowlDismiss(t.id);
        let ht = hits.hover_factor(st.hover_action.as_ref(), &act);
        if ht > 0.005 {
            gfx.fill_round(close_r, 4.0, with_alpha(pal.subtle_hover, alpha * ht));
        }
        gfx.draw_glyph('\u{E711}', close_r, 10.5, with_alpha(pal.text_secondary, alpha));
        if !t.closing {
            hits.push(close_r, act);
            active_y += gh + 8.0;
        }
    }
}

fn draw_teaching_tip(
    gfx: &mut Gfx,
    st: &mut AppState,
    hits: &mut HitRegistry,
    pal: &ThemePalette,
    client: Rect,
    now: Instant,
) {
    let Some(kind) = st.teaching_tip.active.or(st.teaching_tip.closing_kind) else {
        return;
    };
    let live_anchor = match kind {
        TeachingTipKind::Onboarding(0) => st.nav_accounts_anchor,
        TeachingTipKind::Onboarding(1) => st.search_popup.anchor,
        TeachingTipKind::Onboarding(2) => st.checkin_anchor,
        TeachingTipKind::Onboarding(3) => st.fetch_btn_anchor,
        TeachingTipKind::Onboarding(4) => st.monitor_tab_anchor,
        TeachingTipKind::Onboarding(5) => st.expected_price_anchor,
        TeachingTipKind::Onboarding(6) => st.monitor_toggle_anchor,
        TeachingTipKind::IntervalRisk => st.interval_risk_anchor,
        TeachingTipKind::LoginPrompt => st.teaching_tip.anchor,
        TeachingTipKind::ProxyIncomplete => st.proxy_host_anchor,
        TeachingTipKind::QueryRateLimit => {
            if st.fetch_btn_anchor.w > 0.0 {
                st.fetch_btn_anchor
            } else {
                st.query_card_anchor
            }
        }
        TeachingTipKind::Onboarding(_) => st.teaching_tip.anchor,
    };
    let a = if live_anchor.w > 0.0 && live_anchor.h > 0.0 {
        st.teaching_tip.anchor = live_anchor;
        live_anchor
    } else {
        st.teaching_tip.anchor
    };
    if a.w <= 0.0 || a.h <= 0.0 {
        return;
    }
    let alpha = st.teaching_tip.anim.opacity.value(now).clamp(0.0, 1.0);
    let p = st.teaching_tip.anim.progress.value(now).clamp(0.0, 1.0);
    if alpha <= 0.01 {
        return;
    }

    let (glyph, title, subtitle, btns): (
        char,
        &str,
        std::borrow::Cow<'static, str>,
        Vec<(&str, BtnStyle, Action)>,
    ) = match kind {
        TeachingTipKind::Onboarding(0) => (
            '\u{E77B}',
            i18n::get("Onboarding.Account.Title"),
            std::borrow::Cow::Borrowed(i18n::get("Onboarding.Account.Body")),
            vec![
                (i18n::get("Onboarding.Next"), BtnStyle::Accent, Action::TeachingTipAction),
                (i18n::get("Onboarding.Skip"), BtnStyle::Standard, Action::TeachingTipClose),
            ],
        ),
        TeachingTipKind::Onboarding(1) => (
            '\u{E721}',
            i18n::get("Onboarding.Search.Title"),
            std::borrow::Cow::Borrowed(i18n::get("Onboarding.Search.Body")),
            vec![
                (i18n::get("Onboarding.Next"), BtnStyle::Accent, Action::TeachingTipAction),
                (i18n::get("Onboarding.Skip"), BtnStyle::Standard, Action::TeachingTipClose),
            ],
        ),
        TeachingTipKind::Onboarding(2) => (
            '\u{E787}',
            i18n::get("Onboarding.CheckIn.Title"),
            std::borrow::Cow::Borrowed(i18n::get("Onboarding.CheckIn.Body")),
            vec![
                (i18n::get("Onboarding.Next"), BtnStyle::Accent, Action::TeachingTipAction),
                (i18n::get("Onboarding.Skip"), BtnStyle::Standard, Action::TeachingTipClose),
            ],
        ),
        TeachingTipKind::Onboarding(3) => (
            '\u{E895}',
            i18n::get("Onboarding.Fetch.Title"),
            std::borrow::Cow::Borrowed(i18n::get("Onboarding.Fetch.Body")),
            vec![
                (i18n::get("Onboarding.Next"), BtnStyle::Accent, Action::TeachingTipAction),
                (i18n::get("Onboarding.Skip"), BtnStyle::Standard, Action::TeachingTipClose),
            ],
        ),
        TeachingTipKind::Onboarding(4) => (
            '\u{E9D2}',
            i18n::get("Onboarding.MonitorTab.Title"),
            std::borrow::Cow::Borrowed(i18n::get("Onboarding.MonitorTab.Body")),
            vec![
                (i18n::get("Onboarding.Next"), BtnStyle::Accent, Action::TeachingTipAction),
                (i18n::get("Onboarding.Skip"), BtnStyle::Standard, Action::TeachingTipClose),
            ],
        ),
        TeachingTipKind::Onboarding(5) => (
            '\u{E8C7}',
            i18n::get("Onboarding.ExpectedPrice.Title"),
            std::borrow::Cow::Borrowed(i18n::get("Onboarding.ExpectedPrice.Body")),
            vec![
                (i18n::get("Onboarding.Next"), BtnStyle::Accent, Action::TeachingTipAction),
                (i18n::get("Onboarding.Skip"), BtnStyle::Standard, Action::TeachingTipClose),
            ],
        ),
        TeachingTipKind::Onboarding(_) => (
            '\u{E768}',
            i18n::get("Onboarding.MonitorToggle.Title"),
            std::borrow::Cow::Borrowed(i18n::get("Onboarding.MonitorToggle.Body")),
            vec![(i18n::get("Onboarding.Finish"), BtnStyle::Standard, Action::TeachingTipClose)],
        ),
        TeachingTipKind::IntervalRisk => (
            '\u{E7BA}',
            i18n::get("IntervalRiskTip.Title"),
            std::borrow::Cow::Borrowed(i18n::get("IntervalRiskTip.Subtitle")),
            vec![(i18n::get("IntervalRiskTip.Close"), BtnStyle::Standard, Action::TeachingTipClose)],
        ),
        TeachingTipKind::LoginPrompt => (
            '\u{E77B}',
            i18n::get("LoginPromptTip.Title"),
            std::borrow::Cow::Borrowed(i18n::get("LoginPromptTip.Subtitle")),
            vec![
                (i18n::get("LoginPromptTip.Action"), BtnStyle::Accent, Action::TeachingTipAction),
                (i18n::get("LoginPromptTip.Close"), BtnStyle::Standard, Action::TeachingTipClose),
            ],
        ),
        TeachingTipKind::ProxyIncomplete => (
            '\u{E7BA}',
            i18n::get("ProxyDialog.MissingTitle"),
            std::borrow::Cow::Borrowed(i18n::get("ProxyDialog.MissingBody")),
            Vec::new(),
        ),
        TeachingTipKind::QueryRateLimit => {
            let remain = st
                .last_room_query_at
                .map(|t| 30u64.saturating_sub(t.elapsed().as_secs()).max(1))
                .unwrap_or(30);
            (
                '\u{E823}',
                i18n::get("QueryRateLimitTip.Title"),
                std::borrow::Cow::Owned(i18n::fmt(
                    "QueryRateLimitTip.Subtitle",
                    &[&remain.to_string()],
                )),
                vec![(i18n::get("Common.GotIt"), BtnStyle::Standard, Action::TeachingTipClose)],
            )
        }
    };

    let tip_w = match kind {
        TeachingTipKind::IntervalRisk
        | TeachingTipKind::ProxyIncomplete
        | TeachingTipKind::QueryRateLimit => 300.0f32,
        _ => 328.0f32,
    };
    // Left icon (32+14) + Right close btn space; body wraps to text_w
    let content_x_off = 52.0f32;
    let close_pad_right = 44.0f32;
    let title_w = (tip_w - content_x_off - close_pad_right).max(80.0);
    let sub_w = (tip_w - content_x_off - 16.0).max(80.0);
    let (_, sub_h) = gfx.measure_text(&subtitle, FontKind::Body, None, sub_w, true);
    let btn_row_h = if btns.is_empty() { 0.0 } else { 46.0 };
    let tip_h = (16.0 + 22.0 + 4.0 + sub_h.max(20.0) + btn_row_h + 16.0).clamp(84.0, 240.0);

    // Determine card placement and beak geometry
    let (card, beak_side, beak_pos, pivot_x, pivot_y) = match st.teaching_tip.placement {
        TeachingTipPlacement::Right if a.right() + 12.0 + tip_w <= client.right() - 12.0 => {
            let x = a.right() + 10.0;
            let y = (a.cy() - tip_h * 0.5).clamp(client.y + 52.0, (client.bottom() - tip_h - 12.0).max(client.y + 52.0));
            let c = Rect::new(x, y, tip_w, tip_h);
            let bp = a.cy().clamp(c.y + 18.0, c.bottom() - 18.0);
            (c, 3u8, bp, c.x - 8.0, bp)
        }
        TeachingTipPlacement::Top => {
            let x = (a.cx() - tip_w * 0.5).clamp(client.x + 12.0, (client.right() - tip_w - 12.0).max(client.x + 12.0));
            let above_y = a.y - 10.0 - tip_h;
            if above_y >= client.y + 52.0 {
                let c = Rect::new(x, above_y, tip_w, tip_h);
                let bp = a.cx().clamp(c.x + 18.0, c.right() - 18.0);
                (c, 2u8, bp, bp, c.bottom() + 8.0)
            } else {
                let c = Rect::new(x, a.bottom() + 10.0, tip_w, tip_h);
                let bp = a.cx().clamp(c.x + 18.0, c.right() - 18.0);
                (c, 1u8, bp, bp, c.y - 8.0)
            }
        }
        _ => {
            let x = (a.cx() - tip_w * 0.5).clamp(client.x + 12.0, (client.right() - tip_w - 12.0).max(client.x + 12.0));
            let below_y = a.bottom() + 10.0;
            let open_above = below_y + tip_h + 12.0 > client.bottom() && (a.y - 10.0 - tip_h) >= client.y + 52.0;
            if open_above {
                let c = Rect::new(x, a.y - 10.0 - tip_h, tip_w, tip_h);
                let bp = a.cx().clamp(c.x + 18.0, c.right() - 18.0);
                (c, 2u8, bp, bp, c.bottom() + 8.0)
            } else {
                let c = Rect::new(x, below_y.min((client.bottom() - tip_h - 12.0).max(client.y + 52.0)), tip_w, tip_h);
                let bp = a.cx().clamp(c.x + 18.0, c.right() - 18.0);
                (c, 1u8, bp, bp, c.y - 8.0)
            }
        }
    };

    let active = st.teaching_tip.active.is_some();
    if active {
        st.teaching_tip.last_card_rect = card;
        hits.push_blocking(card, Action::Noop);
    }

    let scale = if active { 0.86 + 0.14 * p } else { 0.92 + 0.08 * p };
    let guard = gfx.push_transform_opacity(
        Rect::new(card.x - 10.0, card.y - 10.0, card.w + 20.0, card.h + 20.0),
        0.0,
        0.0,
        scale,
        scale,
        pivot_x,
        pivot_y,
        alpha,
    );

    gfx.draw_teaching_tip_shell(card, 8.0, beak_side, beak_pos, pal, alpha);

    // Leading outline icon matching Fig 3
    gfx.draw_glyph(
        glyph,
        Rect::new(card.x + 16.0, card.y + 18.0, 24.0, 24.0),
        22.0,
        pal.text_primary,
    );

    // Top-right close button (x)
    if active {
        let close_r = Rect::new(card.right() - 36.0, card.y + 10.0, 28.0, 28.0);
        let c_act = Action::TeachingTipClose;
        let c_ht = hits.hover_factor(st.hover_action.as_ref(), &c_act);
        let c_prs = st.pressed_action.as_ref() == Some(&c_act);
        if c_prs {
            gfx.fill_round(close_r, 4.0, pal.subtle_pressed);
        } else if c_ht > 0.005 {
            gfx.fill_round(close_r, 4.0, with_alpha(pal.subtle_hover, c_ht));
        }
        gfx.draw_glyph('\u{E711}', close_r, 11.0, pal.text_secondary);
        hits.push(close_r, c_act);
    }

    gfx.draw_text(
        title,
        Rect::new(card.x + content_x_off, card.y + 15.0, title_w, 22.0),
        FontKind::BodyStrong,
        None,
        pal.text_primary,
        TextAlign::Left,
        VAlign::Center,
        false,
        true,
    );
    gfx.draw_text(
        &subtitle,
        Rect::new(card.x + content_x_off, card.y + 40.0, sub_w, sub_h + 4.0),
        FontKind::Body,
        None,
        pal.text_secondary,
        TextAlign::Left,
        VAlign::Top,
        true,
        false,
    );

    if active && !btns.is_empty() {
        let gap = 8.0f32;
        let by = card.bottom() - 48.0;
        let bw = ((card.w - 32.0 - gap * (btns.len().saturating_sub(1)) as f32) / btns.len() as f32).max(60.0);
        let mut bx = card.x + 16.0;
        for (lbl, sty, act) in btns {
            draw_button(
                gfx,
                hits,
                pal,
                Rect::new(bx, by, bw, 32.0),
                lbl,
                None,
                sty,
                true,
                st.hover_action.as_ref(),
                st.pressed_action.as_ref(),
                act,
                4.0,
            );
            bx += bw + gap;
        }
    }

    gfx.pop_transform_opacity(guard);
}


fn draw_expected_spin_popup(
    gfx: &mut Gfx,
    st: &AppState,
    hits: &mut HitRegistry,
    pal: &ThemePalette,
    client: Rect,
    now: Instant,
) {
    let a = st.expected_price_anchor;
    if a.w <= 0.0 || a.h <= 0.0 {
        return;
    }
    let alpha = st.expected_spin_anim.opacity.value(now).clamp(0.0, 1.0);
    let p = st.expected_spin_anim.progress.value(now).clamp(0.0, 1.0);
    if alpha <= 0.01 {
        return;
    }

    let pw = 46.0f32;
    let ph = 96.0f32;
    let px = (a.right() - 2.0).clamp(client.x + 8.0, (client.right() - pw - 8.0).max(client.x + 8.0));
    let py = (a.cy() - ph * 0.5).clamp(client.y + 52.0, (client.bottom() - ph - 8.0).max(client.y + 52.0));
    let card = Rect::new(px, py, pw, ph);

    let can_exp = st
        .selected_watched_idx
        .and_then(|i| st.watched_rooms.get(i))
        .is_some_and(|r| !r.is_availability_alert);

    if st.expected_spin_open {
        hits.push_blocking(card, Action::Noop);
    }

    let sy = 0.88 + 0.12 * p;
    let guard = gfx.push_transform_opacity(card, 0.0, 0.0, 1.0, sy, card.cx(), card.cy(), alpha);
    gfx.fill_solid_popup(card, 8.0, pal, alpha);

    let up_r = Rect::new(card.x + 4.0, card.y + 4.0, card.w - 8.0, 42.0);
    let dn_r = Rect::new(card.x + 4.0, card.y + 50.0, card.w - 8.0, 42.0);
    for (r, glyph, delta) in [(up_r, '\u{E70E}', 10), (dn_r, '\u{E70D}', -10)] {
        let act = Action::StepExpectedPrice(delta);
        draw_button(
            gfx,
            hits,
            pal,
            r,
            "",
            Some(glyph),
            BtnStyle::Subtle,
            can_exp && st.expected_spin_open,
            st.hover_action.as_ref(),
            st.pressed_action.as_ref(),
            act,
            4.0,
        );
    }

    gfx.pop_transform_opacity(guard);
}
