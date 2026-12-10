use crate::core::{i18n, settings, stores::WatchedRoomRecord};
use crate::ctrip::{rooms::RoomOfferItem, session};
use crate::ui::anim::{eval_curve, stagger_entrance, Curve, Tween};
use crate::ui::gfx::{FontKind, Gfx, Rect, TextAlign, VAlign};
use crate::ui::state::{
    format_compact_num, Action, AppState, CachedOfferChip, CachedOfferRow, CachedRoomOffers,
    HitRegistry, MonitorSubView, RoomCardPosAnim, RoomImgAnim, ToggleId,
};
use crate::ui::text_input::{InputId, NativeEditHost};
use crate::ui::theme::{lerp_color, rgba, with_alpha, ThemePalette};
use crate::ui::widgets::{
    draw_badge, draw_button, draw_button_corners, draw_settings_card_frame, draw_text_box,
    draw_toggle_switch_left, BtnStyle,
};
use std::time::Instant;

pub fn draw(
    gfx: &mut Gfx,
    st: &mut AppState,
    hits: &mut HitRegistry,
    edit_host: &mut NativeEditHost,
    pal: &ThemePalette,
    area: Rect,
    now: Instant,
) {
    let pad = 36.0;
    let x = area.x + pad;
    let w = (area.w - pad * 2.0).max(280.0);

    // Header row: Title + 16px + Segmented SubView switcher + Top-Right Borderless Profile
    let title_y = area.y + pad;
    let title_str = i18n::get("PriceMonitorTitle.Text");
    let seg_w = 196.0;
    let seg_h = 32.0;
    let prof_w = 220.0f32.min((w * 0.34).max(160.0));
    let max_title_w = (w - seg_w - prof_w - 32.0).max(100.0);
    let measured_title_w = gfx
        .measure_text(title_str, FontKind::Title, None, max_title_w, false)
        .0
        .ceil()
        .min(max_title_w);

    gfx.draw_text(
        title_str,
        Rect::new(x, title_y, max_title_w, 40.0),
        FontKind::Title,
        None,
        pal.text_primary,
        TextAlign::Left,
        VAlign::Center,
        false,
        true,
    );

    // Segmented Subview Bar placed 16px right of TitleText
    let seg_x = (x + measured_title_w + 16.0).min(x + w - prof_w - seg_w - 12.0);
    let seg_rect = Rect::new(seg_x, title_y + 5.0, seg_w, seg_h);
    draw_segmented_bar(gfx, st, hits, pal, seg_rect, now);

    // Borderless Profile summary on top-right
    let prof_rect = Rect::new(x + w - prof_w, title_y, prof_w, 40.0);
    draw_profile_header_btn(gfx, st, hits, pal, prof_rect);

    let body = Rect::new(
        area.x,
        title_y + 52.0,
        area.w,
        (area.bottom() - (title_y + 52.0)).max(120.0),
    );
    let sub_dx = st.subview_enter_x.value(now);
    let sub_op = st.subview_enter_alpha.value(now);
    gfx.push_clip(body);
    match st.monitor_subview {
        MonitorSubView::Query => {
            let guard = gfx.push_transform_opacity(body, sub_dx, 0.0, 1.0, 1.0, body.x, body.y, sub_op);
            draw_query_subview(gfx, st, hits, edit_host, pal, body, pad, now);
            gfx.pop_transform_opacity(guard);
        }
        MonitorSubView::Monitoring => {
            draw_monitoring_subview(gfx, st, hits, edit_host, pal, body, pad, sub_dx, sub_op, now);
        }
    }
    gfx.pop_clip();
}

fn draw_segmented_bar(
    gfx: &mut Gfx,
    st: &mut AppState,
    hits: &mut HitRegistry,
    pal: &ThemePalette,
    r: Rect,
    now: Instant,
) {
    gfx.fill_round(r.inset(1.0), 3.0, pal.control_alt_bg);
    gfx.stroke_round(r, 4.0, 1.0, pal.seg_border);

    let half_w = r.w * 0.5;
    let q_rect = Rect::new(r.x, r.y, half_w, r.h);
    let m_rect = Rect::new(r.x + half_w, r.y, half_w, r.h);
    st.monitor_tab_anchor = m_rect;
    let q_act = Action::SubView(MonitorSubView::Query);
    let m_act = Action::SubView(MonitorSubView::Monitoring);
    let q_hov = st.monitor_subview != MonitorSubView::Query && st.hover_action.as_ref() == Some(&q_act);
    let m_hov = st.monitor_subview != MonitorSubView::Monitoring && st.hover_action.as_ref() == Some(&m_act);

    if st.subview_was_hov_q != q_hov {
        let cur = st.subview_hover_q.value(now);
        st.subview_was_hov_q = q_hov;
        st.subview_hover_q = Tween::new(cur, if q_hov { 1.0 } else { 0.0 }, 0, 120, Curve::EaseInOut);
    }
    if st.subview_was_hov_m != m_hov {
        let cur = st.subview_hover_m.value(now);
        st.subview_was_hov_m = m_hov;
        st.subview_hover_m = Tween::new(cur, if m_hov { 1.0 } else { 0.0 }, 0, 120, Curve::EaseInOut);
    }
    let hq = if st.monitor_subview == MonitorSubView::Query { 0.0 } else { st.subview_hover_q.value(now) };
    let hm = if st.monitor_subview == MonitorSubView::Monitoring { 0.0 } else { st.subview_hover_m.value(now) };

    if hq > 0.01 {
        gfx.fill_round(q_rect.inset(3.0), 3.0, with_alpha(pal.subtle_hover, hq));
    }
    if hm > 0.01 {
        gfx.fill_round(m_rect.inset(3.0), 3.0, with_alpha(pal.subtle_hover, hm));
    }

    let pos = st.subview_indicator.value(now).clamp(0.0, 1.0);
    let sel_r = Rect::new(r.x + pos * half_w, r.y, half_w, r.h);
    let sel_bg = if pal.is_dark {
        rgba(0xFF, 0xFF, 0xFF, 0x0C)
    } else {
        rgba(0xFF, 0xFF, 0xFF, 0xE6)
    };
    let sel_border = if pal.is_dark {
        rgba(0xFF, 0xFF, 0xFF, 0x16)
    } else {
        pal.control_border
    };
    gfx.fill_round(sel_r.inset(1.0), 3.0, sel_bg);
    gfx.stroke_round(sel_r, 4.0, 1.0, sel_border);

    // Sliding WinUI 3 bottom accent pill under active segment (16x3, matches Figure 3)
    let pill_w = 16.0f32;
    let pill_r = Rect::new(sel_r.cx() - pill_w * 0.5, r.bottom() - 4.5, pill_w, 3.0);
    gfx.fill_round(pill_r, 1.5, pal.accent);

    for (tab_r, icon, lbl_key, is_active, hov_t, act) in [
        (q_rect, '\u{E721}', "Price.FindRooms", st.monitor_subview == MonitorSubView::Query, hq, q_act),
        (m_rect, '\u{E9D2}', "Price.Monitoring", st.monitor_subview == MonitorSubView::Monitoring, hm, m_act),
    ] {
        let fg = lerp_color(pal.text_secondary, pal.text_primary, if is_active { 1.0 } else { hov_t });
        let lbl = i18n::get(lbl_key);
        let tw = gfx.measure_text(lbl, FontKind::Body, None, tab_r.w - 28.0, false).0;
        let total = 14.0 + 8.0 + tw;
        let sx = tab_r.x + ((tab_r.w - total) * 0.5).max(8.0);
        gfx.draw_glyph(icon, Rect::new(sx, tab_r.y, 14.0, tab_r.h), 13.5, fg);
        gfx.draw_text(
            lbl,
            Rect::new(sx + 22.0, tab_r.y, (tab_r.right() - sx - 24.0).max(10.0), tab_r.h),
            FontKind::Body,
            None,
            fg,
            TextAlign::Left,
            VAlign::Center,
            false,
            true,
        );
        hits.push(tab_r, act);
    }
}

fn draw_profile_header_btn(
    gfx: &mut Gfx,
    st: &mut AppState,
    hits: &mut HitRegistry,
    pal: &ThemePalette,
    r: Rect,
) {
    let act = Action::ProfileLoginBtn;
    let av = Rect::new(r.right() - 40.0, r.y + (r.h - 40.0) * 0.5, 40.0, 40.0);
    let text_right = av.x - 10.0;
    let max_tw = (text_right - r.x).max(40.0);

    if st.profile_loading {
        let txt = i18n::get("Account.ProfileLoading");
        let tw = gfx.measure_text(txt, FontKind::Caption, None, max_tw, false).0;
        let hit_r = Rect::new((text_right - tw).max(r.x), r.y, (av.right() - (text_right - tw).max(r.x)).max(40.0), r.h);
        gfx.fill_circle(av.cx(), av.cy(), 20.0, pal.card_bg_secondary);
        gfx.draw_glyph('\u{E77B}', av, 16.0, pal.text_secondary);
        gfx.draw_text(
            txt,
            Rect::new(r.x, r.y, max_tw, r.h),
            FontKind::Caption,
            None,
            pal.text_secondary,
            TextAlign::Right,
            VAlign::Center,
            false,
            true,
        );
        st.top_profile_anchor = hit_r;
        hits.push(hit_r, act);
    } else if let Some(ref prof) = st.profile {
        let name = if prof.nickname.trim().is_empty() {
            i18n::get("Account.NameNotSet")
        } else {
            prof.nickname.as_str()
        };
        let vip = if prof.level.trim().is_empty() {
            i18n::get("Account.MembershipUnknown")
        } else {
            prof.level.as_str()
        };
        let nw = gfx.measure_text(name, FontKind::BodyStrong, None, max_tw, false).0;
        let vw = gfx.measure_text(vip, FontKind::Caption, None, max_tw, false).0;
        let tw = nw.max(vw).min(max_tw);
        let hit_r = Rect::new((text_right - tw - 4.0).max(r.x), r.y, (av.right() - (text_right - tw - 4.0).max(r.x)).max(44.0), r.h);

        let mut drew_av = false;
        if !prof.avatar_url.is_empty() {
            if let Some(bmp) = st.images.get(&prof.avatar_url).cloned() {
                gfx.draw_bitmap_cover_rounded(&bmp, av, 20.0, 1.0);
                drew_av = true;
            }
        }
        if !drew_av {
            gfx.fill_circle(av.cx(), av.cy(), 20.0, pal.accent);
            gfx.draw_glyph('\u{E77B}', av, 16.0, pal.accent_fg);
        }

        let pair_top = r.y + (r.h - 36.0) * 0.5;
        gfx.draw_text(
            name,
            Rect::new(r.x, pair_top, max_tw, 19.0),
            FontKind::BodyStrong,
            None,
            pal.text_primary,
            TextAlign::Right,
            VAlign::Center,
            false,
            true,
        );
        gfx.draw_text(
            vip,
            Rect::new(r.x, pair_top + 20.0, max_tw, 16.0),
            FontKind::Caption,
            None,
            pal.text_secondary,
            TextAlign::Right,
            VAlign::Center,
            false,
            true,
        );
        st.top_profile_anchor = hit_r;
        hits.push(hit_r, act);
    } else {
        gfx.fill_circle(av.cx(), av.cy(), 20.0, pal.card_bg_secondary);
        gfx.draw_glyph('\u{E77B}', av, 16.0, pal.text_secondary);
        let not_in = i18n::get("Account.NotSignedIn");
        let nw = gfx.measure_text(not_in, FontKind::BodyStrong, None, 90.0, false).0.min(90.0);
        gfx.draw_text(
            not_in,
            Rect::new(text_right - nw - 2.0, r.y, nw + 2.0, r.h),
            FontKind::BodyStrong,
            None,
            pal.text_primary,
            TextAlign::Right,
            VAlign::Center,
            false,
            true,
        );
        let login_lbl = i18n::get("Account.GoToLogin");
        let lw = (gfx.measure_text(login_lbl, FontKind::Body, None, 96.0, false).0 + 22.0).clamp(64.0, 96.0);
        let btn_r = Rect::new((text_right - nw - 12.0 - lw).max(r.x), r.y + (r.h - 32.0) * 0.5, lw, 32.0);
        draw_button(
            gfx,
            hits,
            pal,
            btn_r,
            login_lbl,
            None,
            BtnStyle::Standard,
            true,
            st.hover_action.as_ref(),
            st.pressed_action.as_ref(),
            act,
            4.0,
        );
        st.top_profile_anchor = r;
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_query_subview(
    gfx: &mut Gfx,
    st: &mut AppState,
    hits: &mut HitRegistry,
    edit_host: &mut NativeEditHost,
    pal: &ThemePalette,
    area: Rect,
    pad: f32,
    now: Instant,
) {
    let x = area.x + pad;
    let w = (area.w - pad * 2.0).max(280.0);

    let two_rows = area.w < 1000.0;
    let qcard_h = if two_rows { 168.0f32 } else { 92.0f32 };
    let header_h = qcard_h + 12.0 + 24.0;
    let header_inset = header_h + 16.0;

    let gap = (header_inset - qcard_h).max(16.0);
    let fade_end = (gap - 2.0).clamp(14.0, 56.0);
    let fade_start = 2.0f32;
    let fade_span = (fade_end - fade_start).max(12.0);
    let status_span = fade_span.min(22.0);

    if st.query_scroll > 4.0 && matches!(edit_host.active, Some(InputId::HotelSearch | InputId::HotelId)) {
        edit_host.clear_focus_to_parent();
        st.close_popups();
    }

    let status_text = format_status_text(st);
    let status_color = if st.status_key == "Price.RequestFailed" {
        pal.danger_fg
    } else {
        pal.text_secondary
    };

    let ring_a = st.ring_opacity.value(now);
    let ring_s = st.ring_scale.value(now);
    let list_rect = area;

    if st.group_items.is_empty() && !st.fetching_rooms && !st.exiting_cards && ring_a <= 0.02 {
        st.query_scroll_max = 0.0;
        st.query_scroll = 0.0;
        let overlay_top = area.y + qcard_h;
        let avail = (area.bottom() - overlay_top).max(60.0);
        let cy = overlay_top + avail * 0.45;
        let (e_dy, e_al) = st.startup_stagger_v(now, 1);
        let empty_r = Rect::new(x, cy - 56.0, w, 130.0);
        let eg = gfx.push_transform_opacity(empty_r, 0.0, e_dy * 0.6, 1.0, 1.0, empty_r.cx(), empty_r.cy(), e_al);
        gfx.draw_glyph(
            '\u{E721}',
            Rect::new(x, cy - 52.0, w, 44.0),
            44.0,
            pal.text_secondary,
        );
        let hint_w = w.min(480.0);
        gfx.draw_text(
            &status_text,
            Rect::new(x + (w - hint_w) * 0.5, cy + 6.0, hint_w, 64.0),
            FontKind::Body,
            None,
            pal.text_secondary,
            TextAlign::Center,
            VAlign::Top,
            true,
            false,
        );
        gfx.pop_transform_opacity(eg);
    } else if !st.group_items.is_empty() && (!st.fetching_rooms || st.exiting_cards) {
        let cols = if w >= 920.0 { 2 } else { 1 };
        let cgap = 16.0f32;
        let card_w = (w - cgap * (cols - 1) as f32) / cols as f32;

        let mut col_y = vec![0.0f32; cols];
        let mut placements: Vec<(usize, Rect, f32, f32)> = Vec::with_capacity(st.group_items.len());
        for (idx, g) in st.group_items.iter().enumerate() {
            // Match C# TwoColumnPanel: strict idx % 2 column assignment so expanding offers never jumps cards across columns
            let c_idx = if cols == 2 { idx % 2 } else { 0 };
            let exp_t = st
                .room_expand_anims
                .get(&idx)
                .map(|tw| tw.value(now).clamp(0.0, 1.0))
                .unwrap_or(if g.expanded { 1.0 } else { 0.0 });
            let cache_key = (idx, ((card_w - 24.0) * 2.0).round() as u32);
            let full_offers_h = if exp_t <= 0.001 || g.offers.is_empty() {
                0.0
            } else if let Some(cached) = st.offer_layout_cache.get(&cache_key) {
                cached.total_h
            } else {
                let row_w = card_w - 24.0;
                let cached = std::rc::Rc::new(build_cached_room_offers(gfx, &g.offers, row_w));
                let h = cached.total_h;
                st.offer_layout_cache.insert(cache_key, cached);
                h
            };
            let cur_offers_h = full_offers_h * exp_t;
            let ch = 178.0 + 48.0 + cur_offers_h;
            let cx = x + c_idx as f32 * (card_w + cgap);
            let cy = col_y[c_idx];
            placements.push((idx, Rect::new(cx, cy, card_w, ch), cur_offers_h, exp_t));
            col_y[c_idx] += ch + cgap;
        }
        let cards_total_h = col_y.into_iter().fold(0.0f32, f32::max);
        let total_h = header_inset + cards_total_h + 24.0;
        st.query_scroll_max = (total_h - area.h).max(0.0);
        st.query_scroll = st.query_scroll.clamp(0.0, st.query_scroll_max);

        let cols_changed = st.last_room_cols != 0 && st.last_room_cols != cols;
        st.last_room_cols = cols;

        gfx.push_clip(list_rect);
        for (idx, rel_r, cur_offers_h, exp_t) in placements {
            let preliminary_r = Rect::new(
                rel_r.x,
                area.y + header_inset + rel_r.y - st.query_scroll,
                rel_r.w,
                rel_r.h,
            );
            let card_hovered = !st.has_blocking_overlay()
                && !st.exiting_cards
                && st.mouse_pos.is_some_and(|(mx, my)| {
                    list_rect.contains(mx, my) && preliminary_r.contains(mx, my)
                });
            let (ax, ay, aw, hover_dy) = {
                let anim = st.room_pos_anims.entry(idx).or_insert(RoomCardPosAnim {
                    x: Tween::settled(rel_r.x),
                    y: Tween::settled(rel_r.y),
                    w: Tween::settled(rel_r.w),
                    hover_dy: Tween::settled(0.0),
                    was_hovered: false,
                });
                if cols_changed {
                    let cx = anim.x.value(now);
                    let cy = anim.y.value(now);
                    let cw = anim.w.value(now);
                    anim.x = Tween::new(cx, rel_r.x, 0, 280, Curve::FluentEaseOut);
                    anim.y = Tween::new(cy, rel_r.y, 0, 280, Curve::FluentEaseOut);
                    anim.w = Tween::new(cw, rel_r.w, 0, 280, Curve::FluentEaseOut);
                } else {
                    if !anim.x.is_active(now) {
                        anim.x = Tween::settled(rel_r.x);
                    } else {
                        anim.x.to = rel_r.x;
                    }
                    if !anim.y.is_active(now) {
                        anim.y = Tween::settled(rel_r.y);
                    } else {
                        anim.y.to = rel_r.y;
                    }
                    if !anim.w.is_active(now) {
                        anim.w = Tween::settled(rel_r.w);
                    } else {
                        anim.w.to = rel_r.w;
                    }
                }
                if anim.was_hovered != card_hovered {
                    let cur_dy = anim.hover_dy.value(now);
                    anim.was_hovered = card_hovered;
                    anim.hover_dy = Tween::new(
                        cur_dy,
                        if card_hovered { -2.0 } else { 0.0 },
                        0,
                        160,
                        Curve::FluentEaseOut,
                    );
                }
                (
                    anim.x.value(now),
                    anim.y.value(now),
                    anim.w.value(now),
                    anim.hover_dy.value(now),
                )
            };
            let mut r = Rect::new(
                ax,
                area.y + header_inset + ay - st.query_scroll + hover_dy,
                aw,
                rel_r.h,
            );
            let mut card_alpha = 1.0f32;
            if st.exiting_cards {
                let elapsed = now.saturating_duration_since(st.exit_start).as_secs_f32();
                let delay = (idx.min(8) as f32) * 0.024;
                let p = ((elapsed - delay) / 0.22).clamp(0.0, 1.0);
                let ep = eval_curve(p, Curve::FastExit);
                card_alpha = 1.0 - ep;
                r.y += ep * 16.0;
            } else if st.card_enter_active {
                let elapsed = now.saturating_duration_since(st.card_enter_start).as_secs_f32();
                let delay = (idx.min(10) as f32) * 0.032;
                let p = ((elapsed - delay) / 0.26).clamp(0.0, 1.0);
                let ep = eval_curve(p, Curve::FluentEaseOut);
                card_alpha = ep;
                r.y += (1.0 - ep) * 18.0;
            }

            if r.bottom() < list_rect.y - 20.0 || r.y > list_rect.bottom() + 20.0 || card_alpha <= 0.01 {
                continue;
            }
            draw_room_card(gfx, st, hits, pal, idx, r, card_alpha, list_rect, cur_offers_h, exp_t, now);
        }
        gfx.pop_clip();
    } else {
        st.query_scroll_max = 0.0;
        st.query_scroll = 0.0;
    }

    // Centered loading ProgressRing (smooth EaseInOut scale + fade)
    if ring_a > 0.01 {
        let overlay_top = area.y + qcard_h;
        let avail = (area.bottom() - overlay_top).max(60.0);
        let cx = list_rect.cx();
        let cy = overlay_top + avail * 0.42;
        gfx.draw_progress_ring(
            cx,
            cy,
            22.0 * ring_s,
            3.5,
            crate::ui::gfx::progress_ring_elapsed(now),
            with_alpha(pal.accent, ring_a),
        );
        gfx.draw_text(
            i18n::get("Price.Loading"),
            Rect::new(x, cy + 32.0, w, 24.0),
            FontKind::Body,
            None,
            with_alpha(pal.text_secondary, ring_a),
            TextAlign::Center,
            VAlign::Center,
            false,
            true,
        );
    }

    // Scroll-linked QueryCard fade, lift & subtle scale on top of scrolled viewport
    let fade_p = ((st.query_scroll - fade_start) / fade_span).clamp(0.0, 1.0);
    let (q_ent_dy, q_ent_al) = st.startup_stagger_v(now, 0);
    let q_alpha = ((1.0 - fade_p) * q_ent_al).clamp(0.0, 1.0);
    let q_lift = -16.0 * fade_p + q_ent_dy * 0.45;
    let q_scale = 1.0 - 0.025 * fade_p;
    let status_alpha = (1.0 - st.query_scroll / status_span).clamp(0.0, 1.0);
    let q_interactive = st.query_scroll < fade_end * 0.55;

    let qcard = Rect::new(x, area.y, w, qcard_h);
    st.query_card_anchor = qcard;
    let signed_in = crate::ctrip::session::is_signed_in();
    gfx.push_clip(area);
    if q_alpha > 0.01 {
        let mut dummy_hits = HitRegistry::default();
        let q_hits: &mut HitRegistry = if q_interactive && signed_in {
            hits
        } else {
            &mut dummy_hits
        };
        let q_guard = gfx.push_transform_opacity(
            qcard,
            0.0,
            q_lift,
            q_scale,
            q_scale,
            qcard.cx(),
            qcard.y,
            q_alpha,
        );
        gfx.draw_card(qcard, 8.0, pal, true, 1.0);
        let inner_x = qcard.x + 16.0;
        let inner_w = qcard.w - 32.0;
        let row1_y = qcard.y + 16.0;

        if !two_rows {
            // Matching C# FormGrid 1-row proportions: HotelPanel(2.8*) + 24px + CheckIn(1.1*) + 8px + CheckOut(1.1*) + 24px + ActionGroup
            let act_w = 176.0f32;
            let col_gap = 24.0f32;
            let inner_gap = 8.0f32;
            let star_pool = (inner_w - act_w - col_gap * 2.0 - inner_gap).max(320.0);
            let unit = star_pool / 5.0;
            let hotel_panel_w = unit * 2.8;
            let search_w = ((hotel_panel_w - inner_gap) * (1.4 / 2.4)).max(130.0);
            let id_w = (hotel_panel_w - inner_gap - search_w).max(90.0);
            let date_w = (unit * 1.1).max(114.0);

            let lbl_y = row1_y;
            let ctrl_y = row1_y + 28.0;
            let ctrl_h = 32.0;

            gfx.draw_text(
                i18n::get("Price.HotelId"),
                Rect::new(inner_x, lbl_y, hotel_panel_w, 20.0),
                FontKind::BodyStrong,
                None,
                pal.text_primary,
                TextAlign::Left,
                VAlign::Center,
                false,
                true,
            );
            let sb_rect = Rect::new(inner_x, ctrl_y, search_w, ctrl_h);
            let search_txt = st.hotel_search_text.clone();
            draw_text_box(
                gfx,
                q_hits,
                pal,
                edit_host,
                InputId::HotelSearch,
                sb_rect,
                &search_txt,
                i18n::get("Price.HotelSearchPlaceholder"),
                Some('\u{E721}'),
                Some(Action::ClearInput(InputId::HotelSearch)),
                None,
                st.hover_action.as_ref(),
            );
            st.search_popup.anchor = sb_rect;

            let id_rect = Rect::new(sb_rect.right() + inner_gap, ctrl_y, id_w, ctrl_h);
            let id_txt = st.hotel_id_text.clone();
            draw_text_box(
                gfx,
                q_hits,
                pal,
                edit_host,
                InputId::HotelId,
                id_rect,
                &id_txt,
                i18n::get("Price.HotelIdPlaceholder"),
                None,
                Some(Action::ClearInput(InputId::HotelId)),
                None,
                st.hover_action.as_ref(),
            );

            let ci_rect = Rect::new(id_rect.right() + col_gap, ctrl_y, date_w, ctrl_h);
            st.checkin_anchor = ci_rect;
            gfx.draw_text(
                i18n::get("Price.CheckIn"),
                Rect::new(ci_rect.x, lbl_y, date_w, 20.0),
                FontKind::BodyStrong,
                None,
                pal.text_primary,
                TextAlign::Left,
                VAlign::Center,
                false,
                true,
            );
            draw_date_btn(gfx, st, q_hits, pal, ci_rect, &st.check_in.format("%Y/%-m/%-d").to_string(), true);

            let co_rect = Rect::new(ci_rect.right() + inner_gap, ctrl_y, date_w, ctrl_h);
            gfx.draw_text(
                i18n::get("Price.CheckOut"),
                Rect::new(co_rect.x, lbl_y, date_w, 20.0),
                FontKind::BodyStrong,
                None,
                pal.text_primary,
                TextAlign::Left,
                VAlign::Center,
                false,
                true,
            );
            draw_date_btn(gfx, st, q_hits, pal, co_rect, &st.check_out.format("%Y/%-m/%-d").to_string(), false);

            let act_rect = Rect::new(co_rect.right() + col_gap, ctrl_y, act_w, ctrl_h);
            st.fetch_btn_anchor = Rect::new(act_rect.x, act_rect.y, (act_rect.w * 0.5).round(), act_rect.h);
            draw_query_action_group(gfx, st, q_hits, pal, act_rect);
        } else {
            // Matching C# 2-row responsive FormGrid (Figure 2 exact layout)
            let gap = 8.0f32;
            let search_w = ((inner_w - gap) * (1.4 / 2.4)).max(120.0);
            let id_w = (inner_w - gap - search_w).max(90.0);
            let r1_ctrl = row1_y + 28.0;
            gfx.draw_text(
                i18n::get("Price.HotelId"),
                Rect::new(inner_x, row1_y, inner_w, 20.0),
                FontKind::BodyStrong,
                None,
                pal.text_primary,
                TextAlign::Left,
                VAlign::Center,
                false,
                true,
            );
            let sb_rect = Rect::new(inner_x, r1_ctrl, search_w, 32.0);
            let search_txt = st.hotel_search_text.clone();
            draw_text_box(
                gfx,
                q_hits,
                pal,
                edit_host,
                InputId::HotelSearch,
                sb_rect,
                &search_txt,
                i18n::get("Price.HotelSearchPlaceholder"),
                Some('\u{E721}'),
                Some(Action::ClearInput(InputId::HotelSearch)),
                None,
                st.hover_action.as_ref(),
            );
            st.search_popup.anchor = sb_rect;

            let id_rect = Rect::new(sb_rect.right() + gap, r1_ctrl, id_w, 32.0);
            let id_txt = st.hotel_id_text.clone();
            draw_text_box(
                gfx,
                q_hits,
                pal,
                edit_host,
                InputId::HotelId,
                id_rect,
                &id_txt,
                i18n::get("Price.HotelIdPlaceholder"),
                None,
                Some(Action::ClearInput(InputId::HotelId)),
                None,
                st.hover_action.as_ref(),
            );

            let r2_lbl_y = r1_ctrl + 32.0 + 16.0;
            let r2_ctrl_y = r2_lbl_y + 28.0;
            let act_w = 180.0f32;
            let date_w = ((inner_w - act_w - 24.0) * 0.5).clamp(130.0, 200.0);

            let ci_rect = Rect::new(inner_x, r2_ctrl_y, date_w, 32.0);
            st.checkin_anchor = ci_rect;
            gfx.draw_text(
                i18n::get("Price.CheckIn"),
                Rect::new(ci_rect.x, r2_lbl_y, date_w, 20.0),
                FontKind::BodyStrong,
                None,
                pal.text_primary,
                TextAlign::Left,
                VAlign::Center,
                false,
                true,
            );
            draw_date_btn(gfx, st, q_hits, pal, ci_rect, &st.check_in.format("%Y/%-m/%-d").to_string(), true);

            let co_rect = Rect::new(ci_rect.right() + gap, r2_ctrl_y, date_w, 32.0);
            gfx.draw_text(
                i18n::get("Price.CheckOut"),
                Rect::new(co_rect.x, r2_lbl_y, date_w, 20.0),
                FontKind::BodyStrong,
                None,
                pal.text_primary,
                TextAlign::Left,
                VAlign::Center,
                false,
                true,
            );
            draw_date_btn(gfx, st, q_hits, pal, co_rect, &st.check_out.format("%Y/%-m/%-d").to_string(), false);

            let act_rect = Rect::new(
                inner_x + inner_w - act_w,
                r2_ctrl_y,
                act_w,
                32.0,
            );
            st.fetch_btn_anchor = Rect::new(act_rect.x, act_rect.y, (act_rect.w * 0.5).round(), act_rect.h);
            draw_query_action_group(gfx, st, q_hits, pal, act_rect);
        }
        gfx.pop_transform_opacity(q_guard);
        if q_interactive && !signed_in {
            hits.push(qcard, Action::QueryCardNeedLogin);
        }
    }

    if status_alpha > 0.01 && !(st.group_items.is_empty() && st.status_key == "Price.EmptyState") {
        let status_y = qcard.bottom() + 12.0;
        gfx.draw_text(
            &status_text,
            Rect::new(x, status_y, w, 24.0),
            FontKind::Body,
            None,
            with_alpha(status_color, status_alpha),
            TextAlign::Left,
            VAlign::Center,
            false,
            true,
        );
    }
    gfx.pop_clip();
}

fn instant_spin_deg(now: Instant) -> f32 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    let base = *START.get_or_init(Instant::now);
    (now.saturating_duration_since(base).as_secs_f32() * 320.0) % 360.0
}

fn draw_date_btn(
    gfx: &mut Gfx,
    st: &mut AppState,
    hits: &mut HitRegistry,
    pal: &ThemePalette,
    r: Rect,
    date_str: &str,
    is_check_in: bool,
) {
    let act = Action::OpenCalendar(is_check_in);
    let ht = hits.hover_factor(st.hover_action.as_ref(), &act);
    let is_prs = st.pressed_action.as_ref() == Some(&act);
    let bg = if is_prs {
        pal.control_pressed
    } else {
        crate::ui::theme::lerp_color(pal.control_bg, pal.control_hover, ht)
    };
    gfx.fill_round(r.inset(1.0), 3.0, bg);
    gfx.stroke_control_elevation(r, 4.0, pal);
    gfx.draw_text(
        date_str,
        Rect::new(r.x + 10.0, r.y, r.w - 32.0, r.h),
        FontKind::Body,
        None,
        pal.text_primary,
        TextAlign::Left,
        VAlign::Center,
        false,
        true,
    );
    gfx.draw_glyph(
        '\u{E787}',
        Rect::new(r.right() - 26.0, r.y, 18.0, r.h),
        13.0,
        pal.text_secondary,
    );
    hits.push(r, act);
    if st.calendar_popup.open && st.calendar_popup.is_check_in == is_check_in {
        st.calendar_popup.anchor = r;
    }
}

fn draw_query_action_group(
    gfx: &mut Gfx,
    st: &AppState,
    hits: &mut HitRegistry,
    pal: &ThemePalette,
    r: Rect,
) {
    let half = (r.w * 0.5).round();
    let fetch_r = Rect::new(r.x, r.y, half, r.h);
    let mon_r = Rect::new(fetch_r.right(), r.y, r.w - half, r.h);

    let fetch_lbl = i18n::get("Price.Fetch");
    draw_button_corners(
        gfx,
        hits,
        pal,
        fetch_r,
        fetch_lbl,
        None,
        BtnStyle::Standard,
        !st.fetching_rooms,
        st.hover_action.as_ref(),
        st.pressed_action.as_ref(),
        Action::FetchRooms,
        (4.0, 0.0, 0.0, 4.0),
    );

    let mon_lbl = if st.monitoring {
        i18n::get("Price.MonitorOff")
    } else {
        i18n::get("Price.MonitorOn")
    };
    draw_button_corners(
        gfx,
        hits,
        pal,
        mon_r,
        mon_lbl,
        None,
        if st.monitoring {
            BtnStyle::Accent
        } else {
            BtnStyle::Standard
        },
        true,
        st.hover_action.as_ref(),
        st.pressed_action.as_ref(),
        Action::ToggleMonitoring,
        (0.0, 4.0, 4.0, 0.0),
    );

    if !st.monitoring && r.w > 12.0 {
        gfx.draw_line((fetch_r.right(), r.y + 1.0), (fetch_r.right(), r.bottom() - 1.0), 1.0, pal.control_border, false);
    }
}

fn format_status_text(st: &AppState) -> String {
    if st.status_key == "Price.ResultsCount" {
        let cnt = st.status_count.unwrap_or(st.group_items.len()).to_string();
        i18n::fmt("Price.ResultsCount", &[&cnt])
    } else if st.status_key == "Price.RequestFailed" {
        format!("{}{}", i18n::get("Price.RequestFailed"), st.status_detail)
    } else {
        i18n::get(&st.status_key).to_string()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum OfferTagTone {
    Positive,
    Neutral,
    Muted,
    SoldOut,
}

fn parse_offer_presentation(details: &str) -> (Vec<(String, OfferTagTone)>, Vec<String>) {
    let mut tags: Vec<(String, OfferTagTone)> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    if details.trim().is_empty() {
        return (tags, notes);
    }

    for raw_part in details.split('·').map(|s| s.trim()).filter(|s| !s.is_empty()) {
        let mut head = raw_part;
        let mut tail = "";
        if let Some(colon) = raw_part.find('：').or_else(|| raw_part.find(':')) {
            if colon > 0 && colon + 1 < raw_part.len() {
                let ch_len = if raw_part[colon..].starts_with('：') {
                    '：'.len_utf8()
                } else {
                    1
                };
                head = raw_part[..colon].trim();
                tail = raw_part[colon + ch_len..].trim();
            }
        }

        let is_neg_breakfast = head.contains("无早") || head.contains("不含早");
        let is_positive = !is_neg_breakfast
            && (head.contains("免费取消")
                || head.contains("早餐")
                || head.contains("含早")
                || head.contains("赠")
                || head.contains("特惠"));
        let is_muted = is_neg_breakfast
            || head.contains("不可取消")
            || head.contains("担保")
            || head.contains("押金");
        let is_pay_or_key = head.contains("在线付")
            || head.contains("到店付")
            || head.contains("预付")
            || head.contains("取消");

        if (is_positive || is_muted || is_pay_or_key) && head.chars().count() <= 16 {
            let tone = if is_positive {
                OfferTagTone::Positive
            } else if is_muted {
                OfferTagTone::Muted
            } else {
                OfferTagTone::Neutral
            };
            if !tags.iter().any(|(l, _)| l == head) {
                tags.push((head.to_string(), tone));
            }
            if !tail.is_empty() && tail != head {
                notes.push(tail.to_string());
            }
        } else {
            notes.push(raw_part.to_string());
        }
    }

    if tags.is_empty() && !notes.is_empty() {
        let mut idx = notes.len();
        while idx > 0 {
            idx -= 1;
            if notes[idx].chars().count() <= 12 && tags.len() < 2 {
                let s = notes.remove(idx);
                tags.insert(0, (s, OfferTagTone::Neutral));
            }
        }
    }

    (tags, notes)
}

fn build_cached_room_offers(gfx: &mut Gfx, offers: &[RoomOfferItem], row_w: f32) -> CachedRoomOffers {
    let mut rows = Vec::with_capacity(offers.len());
    let mut total = 8.0f32;
    let inner_w = (row_w - 8.0).max(120.0);
    let price_w = 72.0f32;

    for offer in offers {
        let btn_lbl = if offer.is_watched {
            i18n::get("Price.AddedToMonitor")
        } else {
            i18n::get("Price.AddToMonitor")
        };
        let btn_w = (gfx
            .measure_text(btn_lbl, FontKind::Body, None, 120.0, false)
            .0
            + 24.0)
            .max(68.0);
        let left_w = (inner_w - btn_w - price_w - 24.0).max(80.0);

        let (tags, notes) = parse_offer_presentation(&offer.details);
        let total_chips = usize::from(offer.room.is_sold_out) + tags.len();
        let mut chip_items: Vec<(String, u8)> = Vec::with_capacity(total_chips);
        if offer.room.is_sold_out {
            chip_items.push((i18n::get("Price.SoldOutTag").to_string(), 3));
        }
        for (lbl, tone) in tags {
            let t_code = match tone {
                OfferTagTone::Positive => 0,
                OfferTagTone::Neutral => 1,
                OfferTagTone::Muted => 2,
                OfferTagTone::SoldOut => 3,
            };
            chip_items.push((lbl, t_code));
        }

        let mut placed_chips: Vec<CachedOfferChip> = Vec::with_capacity(chip_items.len());
        let mut chip_h = 0.0f32;
        if !chip_items.is_empty() {
            let mut lx = 0.0f32;
            let mut row_top = 0.0f32;
            let mut num_rows = 1usize;
            for (lbl, t_code) in chip_items {
                let cw = gfx
                    .measure_text(&lbl, FontKind::Caption, None, left_w, false)
                    .0
                    + 14.0;
                if lx > 0.0 && lx + cw > left_w {
                    num_rows += 1;
                    row_top += 26.0;
                    lx = 0.0;
                }
                placed_chips.push(CachedOfferChip {
                    label: lbl,
                    tone: t_code,
                    rel_x: lx,
                    rel_y: row_top,
                    w: cw.min(left_w),
                });
                lx += cw + 6.0;
            }
            chip_h = num_rows as f32 * 20.0 + (num_rows.saturating_sub(1)) as f32 * 6.0;
        }

        let note_str = if !notes.is_empty() {
            notes.join(" · ")
        } else if total_chips == 0 {
            i18n::get("Price.PolicyDetails").to_string()
        } else {
            String::new()
        };
        let note_h = if !note_str.is_empty() {
            gfx.measure_text(&note_str, FontKind::Caption, None, left_w, true)
                .1
                .max(16.0)
        } else {
            0.0
        };
        let gap = if chip_h > 0.0 && note_h > 0.0 { 6.0 } else { 0.0 };
        let content_h = chip_h + gap + note_h;
        let row_h = (content_h + 20.0).max(52.0);
        let content_top = (row_h - content_h) * 0.5;
        for ch in &mut placed_chips {
            ch.rel_y += content_top;
        }
        let note_rel_y = content_top + if chip_h > 0.0 { chip_h + gap } else { 0.0 };

        total += row_h;
        rows.push(CachedOfferRow {
            height: row_h,
            btn_w,
            left_w,
            chips: placed_chips,
            note_str,
            note_rel_y,
            note_h,
        });
    }

    CachedRoomOffers {
        total_h: total,
        rows,
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_room_card(
    gfx: &mut Gfx,
    st: &mut AppState,
    hits: &mut HitRegistry,
    pal: &ThemePalette,
    idx: usize,
    r: Rect,
    alpha: f32,
    clip_bounds: Rect,
    cur_offers_h: f32,
    exp_t: f32,
    now: Instant,
) {
    let upper_h = 178.0f32;
    let expander_h = 48.0f32;
    let expanded_panel = cur_offers_h > 0.5;
    gfx.draw_card_shadow(r, 8.0, alpha);
    if expanded_panel {
        let top_r = Rect::new(r.x, r.y, r.w, upper_h + expander_h).inset(0.5);
        gfx.fill_round_corners(top_r, 7.5, 7.5, 0.0, 0.0, with_alpha(pal.card_bg, alpha));
        let exp_content_r = Rect::new(
            r.x + 0.5,
            r.y + upper_h + expander_h,
            (r.w - 1.0).max(0.0),
            (r.bottom() - (r.y + upper_h + expander_h) - 0.5).max(0.0),
        );
        gfx.fill_round_corners(
            exp_content_r,
            0.0,
            0.0,
            7.5,
            7.5,
            with_alpha(pal.card_bg_secondary, alpha),
        );
    } else {
        gfx.fill_round(r.inset(0.5), 7.5, with_alpha(pal.card_bg, alpha));
    }

    let g_has_range = st.group_items[idx].has_price_range;
    let g_sold_out = st.group_items[idx].is_sold_out;
    let g_avail_watched = st.group_items[idx].is_availability_watched;
    let g_img_idx = st.group_items[idx].current_image_idx;
    let g_img_len = st.group_items[idx].image_urls.len();
    let g_offers_len = st.group_items[idx].offers.len();

    let img_w = (r.w * (1.0 / 2.08)).clamp(140.0, 340.0);
    let img_rect = Rect::new(r.x, r.y, img_w, upper_h);
    let allow_hits = alpha > 0.65;

    // Photo surface + FlipView horizontal slide transition
    gfx.fill_top_left_rounded(img_rect, 8.0, with_alpha(pal.card_bg_secondary, alpha));
    let img_hovered = allow_hits
        && !st.has_blocking_overlay()
        && matches!(
            st.hover_action,
            Some(Action::HoverRoomImg(i)) | Some(Action::SwitchRoomImg(i, _)) if i == idx
        );
    let (slide_t, slide_prev, slide_dir, btn_a) = {
        let entry = st.room_img_anims.entry(idx).or_insert_with(RoomImgAnim::default);
        if entry.was_hovered != img_hovered {
            let cur_a = entry.btn_alpha.value(now);
            entry.was_hovered = img_hovered;
            entry.btn_alpha = Tween::new(
                cur_a,
                if img_hovered { 1.0 } else { 0.0 },
                0,
                180,
                Curve::EaseInOut,
            );
        }
        let st_v = entry.slide.value(now);
        (st_v, entry.prev_idx, entry.dir, entry.btn_alpha.value(now))
    };

    let mut drew = false;
    let cur_bmp_opt = st.group_items[idx]
        .image_urls
        .get(g_img_idx)
        .and_then(|u| st.images.get(u).cloned());
    if g_img_len > 1 && slide_t < 0.999 {
        let ep = crate::ui::anim::cubic_bezier_y(0.16, 1.0, 0.3, 1.0, slide_t);
        let span = img_rect.w + 8.0;
        let prev_bmp_opt = st.group_items[idx]
            .image_urls
            .get(slide_prev)
            .and_then(|u| st.images.get(u).cloned());
        if let Some(ref prev_bmp) = prev_bmp_opt {
            let dx_prev = -slide_dir * ep * span;
            let prev_alpha = alpha * (1.0 - 0.14 * ep);
            gfx.draw_bitmap_cover_top_left_rounded_offset(prev_bmp, img_rect, dx_prev, 8.0, prev_alpha);
            drew = true;
        }
        if let Some(ref cur_bmp) = cur_bmp_opt {
            let dx_cur = slide_dir * (1.0 - ep) * span;
            gfx.draw_bitmap_cover_top_left_rounded_offset(cur_bmp, img_rect, dx_cur, 8.0, alpha);
            drew = true;
        }
    } else if let Some(ref bmp) = cur_bmp_opt {
        gfx.draw_bitmap_cover_top_left_rounded(bmp, img_rect, 8.0, alpha);
        drew = true;
    }
    if !drew {
        gfx.draw_glyph(
            '\u{EB9F}',
            img_rect,
            28.0,
            with_alpha(pal.text_tertiary, alpha),
        );
    }

    // Sharp 1px right edge divider between photo and card info (matches C# Rectangle)
    gfx.draw_line(
        (img_rect.right(), img_rect.y + 1.0),
        (img_rect.right(), img_rect.bottom()),
        1.0,
        with_alpha(pal.card_border, alpha),
        false,
    );

    if allow_hits {
        hits.push(img_rect.intersect(&clip_bounds), Action::HoverRoomImg(idx));
    }

    // Hover-only WinUI FlipView navigation arrows (opaque chrome + solid triangle) + counter pill
    if g_img_len > 1 {
        let dark_pill = rgba(0, 0, 0, 153); // #99000000
        let white_fg = rgba(255, 255, 255, 245);

        if btn_a > 0.01 {
            let eff_a = (alpha * btn_a).clamp(0.0, 1.0);
            let prev_act = Action::SwitchRoomImg(idx, -1);
            let next_act = Action::SwitchRoomImg(idx, 1);
            let prev_r = Rect::new(img_rect.x + 3.0, img_rect.cy() - 19.0, 20.0, 38.0);
            let next_r = Rect::new(img_rect.right() - 23.0, img_rect.cy() - 19.0, 20.0, 38.0);

            for (br, act, is_left) in [
                (prev_r, &prev_act, true),
                (next_r, &next_act, false),
            ] {
                let ht = if allow_hits {
                    hits.hover_factor(st.hover_action.as_ref(), act)
                } else {
                    0.0
                };
                let prs = st.pressed_action.as_ref() == Some(act);
                let bg = if pal.is_dark {
                    if prs {
                        rgba(38, 38, 40, 255)
                    } else {
                        crate::ui::theme::lerp_color(rgba(46, 46, 48, 255), rgba(60, 60, 64, 255), ht)
                    }
                } else if prs {
                    rgba(232, 232, 232, 255)
                } else {
                    crate::ui::theme::lerp_color(rgba(243, 243, 243, 255), rgba(255, 255, 255, 255), ht)
                };
                let edge = if pal.is_dark {
                    rgba(255, 255, 255, 24)
                } else {
                    rgba(0, 0, 0, 20)
                };
                let tri_fg = if pal.is_dark {
                    crate::ui::theme::lerp_color(
                        rgba(200, 200, 204, 235),
                        rgba(255, 255, 255, 248),
                        if prs { 1.0 } else { ht },
                    )
                } else {
                    crate::ui::theme::lerp_color(
                        rgba(64, 64, 64, 220),
                        rgba(20, 20, 20, 245),
                        if prs { 1.0 } else { ht },
                    )
                };
                gfx.fill_round(br, 4.0, with_alpha(bg, eff_a));
                gfx.stroke_round(br, 4.0, 1.0, with_alpha(edge, eff_a));
                let cx = br.cx();
                let cy = br.cy();
                if is_left {
                    gfx.fill_solid_triangle(
                        (cx + 3.0, cy - 5.0),
                        (cx + 3.0, cy + 5.0),
                        (cx - 3.0, cy),
                        with_alpha(tri_fg, eff_a),
                    );
                } else {
                    gfx.fill_solid_triangle(
                        (cx - 3.0, cy - 5.0),
                        (cx + 3.0, cy),
                        (cx - 3.0, cy + 5.0),
                        with_alpha(tri_fg, eff_a),
                    );
                }
            }
            if allow_hits && img_hovered {
                hits.push(prev_r.intersect(&clip_bounds), prev_act);
                hits.push(next_r.intersect(&clip_bounds), next_act);
            }
        }

        let count_lbl = format!("{}/{}", g_img_idx + 1, g_img_len);
        let (tw, _) = gfx.measure_text(&count_lbl, FontKind::Caption, Some(11.0), 60.0, false);
        let cw = (11.0 + 5.0 + tw + 16.0).max(46.0);
        let badge_r = Rect::new(img_rect.right() - cw - 8.0, img_rect.bottom() - 28.0, cw, 20.0);
        gfx.fill_round(badge_r, 10.0, with_alpha(dark_pill, alpha));
        gfx.draw_glyph(
            '\u{E8B9}',
            Rect::new(badge_r.x + 7.0, badge_r.y, 12.0, badge_r.h),
            10.5,
            with_alpha(white_fg, alpha),
        );
        gfx.draw_text(
            &count_lbl,
            Rect::new(badge_r.x + 21.0, badge_r.y, (badge_r.w - 27.0).max(12.0), badge_r.h),
            FontKind::Caption,
            Some(11.0),
            with_alpha(white_fg, alpha),
            TextAlign::Center,
            VAlign::Center,
            false,
            false,
        );
    }

    // Info column (matches PriceMonitorPage.xaml Padding="14,12,14,12")
    let info_x = img_rect.right() + 14.0;
    let info_w = (r.right() - info_x - 14.0).max(80.0);
    let foot_y = r.y + upper_h - 12.0 - 28.0;

    // Zone 1: Title (16px BodyStrong) + Specs (12.5px Body) + Feature Tags (21px chips)
    let (name_str, summary_str, feature_tags, price_str) = {
        let g = &st.group_items[idx];
        (&g.name, &g.summary, &g.feature_tags, &g.price)
    };
    let name_h = gfx
        .measure_text(name_str, FontKind::BodyStrong, Some(16.0), info_w, true)
        .1
        .clamp(20.0, 42.0);
    gfx.draw_text(
        name_str,
        Rect::new(info_x, r.y + 12.0, info_w, 42.0),
        FontKind::BodyStrong,
        Some(16.0),
        with_alpha(pal.text_primary, alpha),
        TextAlign::Left,
        VAlign::Top,
        true,
        true,
    );
    let mut next_y = r.y + 12.0 + name_h;
    if !summary_str.is_empty() {
        let summary_h = gfx
            .measure_text(summary_str, FontKind::Body, Some(12.5), info_w, true)
            .1
            .clamp(17.0, 36.0);
        gfx.draw_text(
            summary_str,
            Rect::new(info_x, next_y + 5.0, info_w, summary_h),
            FontKind::Body,
            Some(12.5),
            with_alpha(pal.text_secondary, alpha),
            TextAlign::Left,
            VAlign::Top,
            true,
            true,
        );
        next_y += 5.0 + summary_h;
    }
    if !feature_tags.is_empty() {
        let mut cur_x = info_x;
        let mut cur_y = next_y + 7.0;
        let tag_h = 21.0f32;
        let max_tag_y = foot_y - 6.0;
        for tag in feature_tags {
            let (tw, _) = gfx.measure_text(tag, FontKind::Caption, Some(11.5), info_w, false);
            let chip_w = (tw + 14.0).min(info_w);
            if cur_x > info_x && cur_x + chip_w > info_x + info_w {
                cur_x = info_x;
                cur_y += tag_h + 5.0;
            }
            if cur_y + tag_h > max_tag_y {
                break;
            }
            let chip_r = Rect::new(cur_x, cur_y, chip_w, tag_h);
            gfx.fill_round(chip_r, 4.0, with_alpha(pal.card_bg_secondary, alpha));
            gfx.stroke_round(chip_r, 4.0, 1.0, with_alpha(pal.card_border, alpha));
            gfx.draw_text(
                tag,
                chip_r.inset(2.0),
                FontKind::Caption,
                Some(11.5),
                with_alpha(pal.text_secondary, alpha),
                TextAlign::Center,
                VAlign::Center,
                false,
                true,
            );
            cur_x += chip_w + 6.0;
        }
    }

    // Zone 2 & 3: Price (20px PriceBig) / SoldOut + Action
    fn fmt_price(raw: &str) -> String {
        let t = raw.trim();
        if t.starts_with('¥') || t.starts_with('￥') {
            t.to_string()
        } else {
            format!("¥{t}")
        }
    }

    if g_sold_out {
        let tag = i18n::get("Price.SoldOutTag");
        let tw = (gfx.measure_text(tag, FontKind::CaptionStrong, None, 100.0, false).0 + 18.0).max(56.0);
        draw_badge(
            gfx,
            Rect::new(info_x, foot_y + 2.0, tw, 24.0),
            tag,
            with_alpha(pal.caution_bg, alpha),
            with_alpha(pal.caution_fg, alpha),
            10.0,
        );

        let av_lbl = if g_avail_watched {
            i18n::get("Price.AvailabilityAlertAdded")
        } else {
            i18n::get("Price.AvailabilityAlertButton")
        };
        let aw = (gfx.measure_text(av_lbl, FontKind::Body, None, 180.0, false).0 + 48.0).max(114.0);
        let ar = Rect::new(r.right() - 14.0 - aw, foot_y - 2.0, aw, 32.0);
        if allow_hits {
            draw_button(
                gfx,
                hits,
                pal,
                ar,
                av_lbl,
                Some(if g_avail_watched { '\u{E73E}' } else { '\u{E710}' }),
                if g_avail_watched {
                    BtnStyle::Subtle
                } else {
                    BtnStyle::Standard
                },
                !g_avail_watched,
                st.hover_action.as_ref(),
                st.pressed_action.as_ref(),
                Action::AddAvailabilityAlert(idx),
                4.0,
            );
        }
    } else {
        let p_str = if price_str.is_empty() {
            i18n::get("Price.PriceUnavailable").to_string()
        } else {
            fmt_price(price_str)
        };
        let (pw, _) = gfx.measure_text(&p_str, FontKind::PriceBig, None, info_w, false);
        gfx.draw_text(
            &p_str,
            Rect::new(info_x, foot_y, pw + 4.0, 28.0),
            FontKind::PriceBig,
            None,
            with_alpha(pal.accent_text, alpha),
            TextAlign::Left,
            VAlign::Center,
            false,
            false,
        );
        if g_has_range && !price_str.is_empty() {
            gfx.draw_text(
                i18n::get("Price.FromSuffix"),
                Rect::new(info_x + pw + 4.0, foot_y + 7.0, 40.0, 20.0),
                FontKind::Caption,
                None,
                with_alpha(pal.text_secondary, alpha),
                TextAlign::Left,
                VAlign::Center,
                false,
                false,
            );
        }
    }

    // Bottom Expander header bar (48px matching WinUI 3 Expander default MinHeight)
    let div_y = r.y + upper_h;
    gfx.draw_line(
        (r.x + 1.0, div_y),
        (r.right() - 1.0, div_y),
        1.0,
        with_alpha(pal.card_border, alpha),
        false,
    );
    let exp_bar = Rect::new(r.x + 1.0, div_y, r.w - 2.0, expander_h);
    let exp_act = Action::ToggleExpandRoom(idx);
    let exp_ht = if allow_hits {
        hits.hover_factor(st.hover_action.as_ref(), &exp_act)
    } else {
        0.0
    };
    if exp_ht > 0.005 {
        let bot_r = if expanded_panel { 0.0 } else { 7.5 };
        let hover_r = Rect::new(
            r.x + 0.5,
            div_y + 0.5,
            r.w - 1.0,
            if expanded_panel { expander_h - 0.5 } else { expander_h - 1.0 },
        );
        gfx.fill_round_corners(
            hover_r,
            0.0,
            0.0,
            bot_r,
            bot_r,
            with_alpha(pal.subtle_hover, alpha * exp_ht),
        );
    }
    let opt_lbl = i18n::fmt("Price.OfferOptions", &[&g_offers_len.to_string()]);
    gfx.draw_text(
        &opt_lbl,
        Rect::new(exp_bar.x + 16.0, exp_bar.y, exp_bar.w - 52.0, exp_bar.h),
        FontKind::Body,
        None,
        with_alpha(pal.text_primary, alpha),
        TextAlign::Left,
        VAlign::Center,
        false,
        true,
    );
    gfx.draw_glyph_rotated(
        '\u{E70D}',
        Rect::new(exp_bar.right() - 32.0, exp_bar.y, 18.0, exp_bar.h),
        10.0,
        180.0 * exp_t,
        with_alpha(pal.text_secondary, alpha),
    );
    if allow_hits {
        hits.push(exp_bar.intersect(&clip_bounds), exp_act);
    }

    // Animated WinUI Expander content: smoothly reveals & slides down cached C#-parity offer rows
    if expanded_panel && g_offers_len > 0 {
        gfx.draw_line(
            (r.x + 1.0, exp_bar.bottom()),
            (r.right() - 1.0, exp_bar.bottom()),
            1.0,
            with_alpha(pal.card_border, alpha),
            false,
        );
        let content_clip = Rect::new(r.x + 1.0, exp_bar.bottom(), r.w - 2.0, cur_offers_h);
        let vis_clip = content_clip.intersect(&clip_bounds);
        let offer_alpha = (alpha * exp_t).clamp(0.0, 1.0);
        let slide_dy = -(1.0 - exp_t) * 12.0;

        let row_w = r.w - 24.0;
        let cache_key = (idx, (row_w * 2.0).round() as u32);
        let cached = if let Some(c) = st.offer_layout_cache.get(&cache_key) {
            c.clone()
        } else {
            let c = std::rc::Rc::new(build_cached_room_offers(gfx, &st.group_items[idx].offers, row_w));
            st.offer_layout_cache.insert(cache_key, c.clone());
            c
        };

        gfx.push_clip(content_clip);
        let mut oy = exp_bar.bottom() + 2.0 + slide_dy;
        let price_w = 72.0f32;

        for (oi, crow) in cached.rows.iter().enumerate() {
            let rh = crow.height;
            if oy > vis_clip.bottom() + 4.0 {
                break;
            }
            if oy + rh < vis_clip.y - 4.0 {
                oy += rh;
                continue;
            }
            let (is_watched, is_sold_out, offer_price_str) = {
                let o = &st.group_items[idx].offers[oi];
                (o.is_watched, o.room.is_sold_out, o.room.price.as_str())
            };
            let row = Rect::new(r.x + 12.0, oy, row_w, rh);
            let inner_x = row.x + 4.0;

            let btn_lbl = if is_watched {
                i18n::get("Price.AddedToMonitor")
            } else {
                i18n::get("Price.AddToMonitor")
            };
            let bw = crow.btn_w;
            let left_w = crow.left_w;

            for chip in &crow.chips {
                let cr = Rect::new(inner_x + chip.rel_x, row.y + chip.rel_y, chip.w, 20.0);
                let (bg, fg, border, bold) = match chip.tone {
                    0 => (pal.success_bg, pal.success_fg, None, true),
                    1 => (pal.control_bg, pal.text_primary, Some(pal.card_border), false),
                    2 => (pal.control_bg, pal.text_secondary, Some(pal.card_border), false),
                    _ => (pal.caution_bg, pal.caution_fg, Some(pal.card_border), true),
                };
                gfx.fill_round(cr, 4.0, with_alpha(bg, offer_alpha));
                if let Some(bc) = border {
                    gfx.stroke_round(cr, 4.0, 1.0, with_alpha(bc, offer_alpha));
                }
                gfx.draw_text(
                    &chip.label,
                    cr,
                    if bold {
                        FontKind::CaptionStrong
                    } else {
                        FontKind::Caption
                    },
                    None,
                    with_alpha(fg, offer_alpha),
                    TextAlign::Center,
                    VAlign::Center,
                    false,
                    true,
                );
            }

            if !crow.note_str.is_empty() {
                gfx.draw_text(
                    &crow.note_str,
                    Rect::new(inner_x, row.y + crow.note_rel_y, left_w, crow.note_h + 2.0),
                    FontKind::Caption,
                    None,
                    with_alpha(pal.text_secondary, offer_alpha),
                    TextAlign::Left,
                    VAlign::Top,
                    true,
                    false,
                );
            }

            let right_inner = row.right() - 4.0;
            if !is_sold_out {
                let p_disp = if offer_price_str.is_empty() {
                    i18n::get("Price.PriceUnavailable").to_string()
                } else {
                    fmt_price(offer_price_str)
                };
                gfx.draw_text(
                    &p_disp,
                    Rect::new(right_inner - bw - 12.0 - price_w, row.y, price_w, row.h),
                    FontKind::PriceOffer,
                    None,
                    with_alpha(pal.accent_text, offer_alpha),
                    TextAlign::Right,
                    VAlign::Center,
                    false,
                    true,
                );
            }

            let btn_rect = Rect::new(right_inner - bw, row.y + (row.h - 32.0) * 0.5, bw, 32.0);
            let can_add = !is_watched && !is_sold_out;
            if allow_hits && exp_t > 0.8 {
                draw_button(
                    gfx,
                    hits,
                    pal,
                    btn_rect,
                    btn_lbl,
                    None,
                    if can_add {
                        BtnStyle::Standard
                    } else {
                        BtnStyle::Subtle
                    },
                    can_add,
                    st.hover_action.as_ref(),
                    st.pressed_action.as_ref(),
                    Action::AddRoomMonitor(idx, oi),
                    4.0,
                );
            } else {
                let mut dummy = HitRegistry::default();
                draw_button(
                    gfx,
                    &mut dummy,
                    pal,
                    btn_rect,
                    btn_lbl,
                    None,
                    if can_add {
                        BtnStyle::Standard
                    } else {
                        BtnStyle::Subtle
                    },
                    can_add,
                    None,
                    None,
                    Action::Noop,
                    4.0,
                );
            }

            if oi + 1 < g_offers_len {
                gfx.draw_line(
                    (row.x + 4.0, row.bottom()),
                    (row.right() - 4.0, row.bottom()),
                    1.0,
                    with_alpha(pal.divider, offer_alpha),
                    false,
                );
            }
            oy += rh;
        }
        gfx.pop_clip();
    }

    gfx.stroke_round(r, 8.0, 1.0, with_alpha(pal.card_border, alpha));
}

#[allow(clippy::too_many_arguments)]
fn draw_monitoring_subview(
    gfx: &mut Gfx,
    st: &mut AppState,
    hits: &mut HitRegistry,
    edit_host: &mut NativeEditHost,
    pal: &ThemePalette,
    area: Rect,
    pad: f32,
    sub_dx: f32,
    sub_op: f32,
    now: Instant,
) {
    let x = area.x + pad;
    let w = (area.w - pad * 2.0).max(280.0);
    let narrow = w < 860.0;
    let gap = 16.0f32;
    let right_w = if narrow { 280.0 } else { 320.0 };
    let left_w = (w - right_w - gap).max(200.0);
    let bottom_pad = 24.0f32;
    let avail_h = (area.h - bottom_pad).max(320.0);

    // Left Column: WatchListCard (top, fixed 3-row capacity = 218px) + ChartCard (bottom)
    let watch_h = 218.0f32.min((avail_h - 240.0).max(160.0));
    let watch_card = Rect::new(x, area.y, left_w, watch_h);
    let chart_top = watch_card.bottom() + gap;
    let chart_h = (area.y + avail_h - chart_top).max(240.0);
    let chart_card = Rect::new(x, chart_top, left_w, chart_h);
    let left_clip = Rect::new(x - 16.0, area.y - 12.0, left_w + 32.0, (chart_card.bottom() - area.y) + 32.0);
    gfx.push_clip(left_clip);
    let left_guard = gfx.push_transform_opacity(
        Rect::new(x, area.y, left_w, chart_card.bottom() - area.y),
        sub_dx,
        0.0,
        1.0,
        1.0,
        x,
        area.y,
        sub_op,
    );
    draw_watch_list_card(gfx, st, hits, pal, watch_card, now);
    gfx.draw_card(chart_card, 8.0, pal, true, 1.0);
    st.chart.draw(gfx, hits, pal, chart_card.inset(1.0));
    gfx.pop_transform_opacity(left_guard);
    gfx.pop_clip();

    // Right Column: Settings cards + Start/Stop monitor toggle button (always right column even in small windows, matching Figure 2)
    let rx = x + left_w + gap;
    let ry = area.y;
    let rh = avail_h;
    draw_monitor_right_panel(gfx, st, hits, edit_host, pal, Rect::new(rx, ry, right_w, rh), now);
}

fn draw_watch_list_card(
    gfx: &mut Gfx,
    st: &mut AppState,
    hits: &mut HitRegistry,
    pal: &ThemePalette,
    card: Rect,
    now: Instant,
) {
    gfx.draw_card(card, 8.0, pal, true, 1.0);
    let hdr = Rect::new(card.x + 16.0, card.y + 8.0, card.w - 32.0, 32.0);

    gfx.draw_text(
        i18n::get("Price.WatchedRooms"),
        Rect::new(hdr.x, hdr.y, 160.0, hdr.h),
        FontKind::BodyStrong,
        None,
        pal.text_primary,
        TextAlign::Left,
        VAlign::Center,
        false,
        true,
    );

    // Right buttons: RefreshNow/Countdown + ClearData + Remove
    let rem_lbl = i18n::get("Price.RemoveWatchedRoom");
    let clr_lbl = i18n::get("Price.ClearWatchedRoomData");
    let rem_w = (gfx.measure_text(rem_lbl, FontKind::Body, None, 100.0, false).0 + 22.0).max(58.0);
    let clr_w = (gfx.measure_text(clr_lbl, FontKind::Body, None, 120.0, false).0 + 22.0).max(76.0);

    let has_sel = st.selected_watched_idx.is_some();
    draw_button(
        gfx,
        hits,
        pal,
        Rect::new(hdr.right() - rem_w, hdr.y, rem_w, 32.0),
        rem_lbl,
        None,
        BtnStyle::Standard,
        has_sel,
        st.hover_action.as_ref(),
        st.pressed_action.as_ref(),
        Action::RemoveWatched,
        4.0,
    );
    draw_button(
        gfx,
        hits,
        pal,
        Rect::new(hdr.right() - rem_w - 6.0 - clr_w, hdr.y, clr_w, 32.0),
        clr_lbl,
        None,
        BtnStyle::Standard,
        !st.watched_rooms.is_empty(),
        st.hover_action.as_ref(),
        st.pressed_action.as_ref(),
        Action::ClearWatchedData,
        4.0,
    );

    // 轻量幽灵按钮：监控中平时显示“下次刷新 MM:SS”，悬停/刷新中/未开启监控时上下错位淡入切换为“↻ 立即刷新”
    if st.monitoring || !st.watched_rooms.is_empty() {
        let signed_in = session::is_signed_in();
        let ref_act = Action::RefreshNow;
        let enabled = signed_in && !st.watched_rooms.is_empty() && !st.refreshing_monitor;
        let ref_hov = st.hover_action.as_ref() == Some(&ref_act);
        let ref_ht = hits.hover_factor(st.hover_action.as_ref(), &ref_act);
        let ref_prs = st.pressed_action.as_ref() == Some(&ref_act);

        let show_action = ref_hov || st.refreshing_monitor || !st.monitoring || !signed_in;
        if st.refresh_btn_showing_action != show_action {
            let cur_mix = st.refresh_btn_mix.value(now);
            st.refresh_btn_showing_action = show_action;
            st.refresh_btn_mix = Tween::new(
                cur_mix,
                if show_action { 1.0 } else { 0.0 },
                0,
                180,
                Curve::FluentEaseOut,
            );
        }
        let mix = st.refresh_btn_mix.value(now).clamp(0.0, 1.0);

        let secs = st.next_refresh_at.saturating_duration_since(now).as_secs();
        let time_str = if secs >= 3600 {
            format!("{:02}:{:02}:{:02}", secs / 3600, (secs % 3600) / 60, secs % 60)
        } else {
            format!("{:02}:{:02}", secs / 60, secs % 60)
        };
        let countdown_lbl = if st.monitoring {
            i18n::fmt("Price.NextRefresh", &[&time_str])
        } else {
            String::new()
        };
        let refresh_lbl = i18n::get("Price.RefreshNow");
        let sample_cd = i18n::fmt("Price.NextRefresh", &["00:00"]);
        let cd_w = gfx.measure_text(&sample_cd, FontKind::Caption, None, 180.0, false).0;
        let ac_w = gfx.measure_text(refresh_lbl, FontKind::Caption, None, 180.0, false).0 + 16.0;
        let ref_w = (cd_w.max(ac_w) + 18.0).max(88.0);
        let ref_r = Rect::new(
            hdr.right() - rem_w - 6.0 - clr_w - 6.0 - ref_w,
            hdr.y,
            ref_w,
            32.0,
        );
        st.refresh_btn_anchor = ref_r;

        if ref_prs && enabled {
            gfx.fill_round(ref_r, 4.0, pal.subtle_pressed);
        } else if ref_ht > 0.005 && enabled {
            gfx.fill_round(ref_r, 4.0, with_alpha(pal.subtle_hover, ref_ht));
        }

        let cd_alpha = (1.0 - mix).clamp(0.0, 1.0);
        let ac_alpha = mix.clamp(0.0, 1.0);
        gfx.push_clip(ref_r);
        if cd_alpha > 0.01 && !countdown_lbl.is_empty() {
            let dy = -6.0 * mix;
            let cd_r = Rect::new(ref_r.x + 4.0, ref_r.y + dy, ref_r.w - 8.0, ref_r.h);
            gfx.draw_text(
                &countdown_lbl,
                cd_r,
                FontKind::Caption,
                None,
                with_alpha(pal.text_secondary, cd_alpha),
                TextAlign::Center,
                VAlign::Center,
                false,
                true,
            );
        }
        if ac_alpha > 0.01 {
            let dy = 6.0 * (1.0 - mix);
            let fg = with_alpha(
                if signed_in { pal.accent_text } else { pal.text_disabled },
                ac_alpha,
            );
            let (tw, _) = gfx.measure_text(refresh_lbl, FontKind::Caption, None, ref_r.w - 20.0, false);
            let total = 11.0 + 5.0 + tw;
            let sx = ref_r.x + ((ref_r.w - total) * 0.5).max(6.0);
            let ico_r = Rect::new(sx, ref_r.y + dy + (ref_r.h - 14.0) * 0.5, 12.0, 14.0);
            let angle = if st.refreshing_monitor {
                instant_spin_deg(now)
            } else {
                0.0
            };
            gfx.draw_glyph_rotated('\u{E72C}', ico_r, 11.0, angle, fg);
            gfx.draw_text(
                refresh_lbl,
                Rect::new(sx + 16.0, ref_r.y + dy, (ref_r.right() - sx - 20.0).max(10.0), ref_r.h),
                FontKind::Caption,
                None,
                fg,
                TextAlign::Left,
                VAlign::Center,
                false,
                true,
            );
        }
        gfx.pop_clip();
        if enabled || (!signed_in && !st.watched_rooms.is_empty()) {
            hits.push(ref_r, ref_act);
        }
    }

    gfx.draw_line(
        (card.x + 1.0, card.y + 48.0),
        (card.right() - 1.0, card.y + 48.0),
        1.0,
        pal.divider,
        false,
    );

    let list = Rect::new(card.x + 4.0, card.y + 50.0, card.w - 8.0, (card.h - 54.0).max(20.0));
    if st.watched_rooms.is_empty() {
        gfx.draw_text(
            i18n::get("Price.WatchListEmpty"),
            list,
            FontKind::Body,
            None,
            pal.text_secondary,
            TextAlign::Center,
            VAlign::Center,
            true,
            false,
        );
        st.watch_scroll_max = 0.0;
        st.watch_scroll = 0.0;
        return;
    }

    let row_h = 54.0f32;
    let total_h = st.watched_rooms.len() as f32 * row_h;
    st.watch_scroll_max = (total_h - list.h).max(0.0);
    st.watch_scroll = st.watch_scroll.clamp(0.0, st.watch_scroll_max);

    fn strip_year_md(raw: &str) -> String {
        let t = raw.trim();
        let parts: Vec<&str> = t.split('-').collect();
        if parts.len() == 3 && parts[0].len() == 4 {
            format!("{}-{}", parts[1], parts[2])
        } else {
            t.to_string()
        }
    }

    gfx.push_clip(list);
    let mut y = list.y - st.watch_scroll;
    for (idx, r) in st.watched_rooms.iter().enumerate() {
        if y + row_h < list.y || y > list.bottom() {
            y += row_h;
            continue;
        }
        let rr = Rect::new(list.x + 4.0, y + 2.0, list.w - 8.0, row_h - 4.0);
        let selected = st.selected_watched_idx == Some(idx);
        let act = Action::SelectWatched(idx);
        let ht = hits.hover_factor(st.hover_action.as_ref(), &act);
        if selected {
            gfx.fill_round(rr, 6.0, pal.subtle_pressed);
            gfx.fill_round(Rect::new(rr.x + 2.0, rr.cy() - 9.0, 3.0, 18.0), 1.5, pal.accent);
        } else if ht > 0.005 {
            gfx.fill_round(rr, 6.0, with_alpha(pal.subtle_hover, ht));
        }

        let badge = watched_badge_info(r, pal);
        let has_badge = r.is_availability_alert || r.expected_price > 0.0;
        let bw = if has_badge {
            (gfx.measure_text(&badge.0, FontKind::Caption, None, 130.0, false).0 + 16.0).max(56.0)
        } else {
            0.0
        };
        let right_w = bw.max(76.0);
        let text_w = (rr.w - right_w - 28.0).max(90.0);

        let title = if r.name.trim().is_empty() {
            r.hotel_name.clone()
        } else {
            r.name.clone()
        };
        let ci_md = strip_year_md(&r.check_in);
        let co_md = strip_year_md(&r.check_out);
        let stay = i18n::fmt("Price.StayRange", &[&ci_md, &co_md]);
        let sub = format!(
            "{} · {}",
            if r.hotel_name.trim().is_empty() {
                &r.hotel_id
            } else {
                r.hotel_name.trim()
            },
            stay
        );

        gfx.draw_text(
            &title,
            Rect::new(rr.x + 12.0, rr.y + 5.0, text_w, 20.0),
            FontKind::BodyStrong,
            None,
            pal.text_primary,
            TextAlign::Left,
            VAlign::Center,
            false,
            true,
        );
        gfx.draw_text(
            &sub,
            Rect::new(rr.x + 12.0, rr.y + 26.0, text_w, 18.0),
            FontKind::Caption,
            None,
            pal.text_secondary,
            TextAlign::Left,
            VAlign::Center,
            false,
            true,
        );

        let cur_p = latest_price_label(r);
        let price_rect = Rect::new(
            rr.right() - 10.0 - right_w,
            if has_badge { rr.y + 5.0 } else { rr.y },
            right_w,
            if has_badge { 20.0 } else { rr.h },
        );
        gfx.draw_text(
            &cur_p,
            price_rect,
            FontKind::BodyStrong,
            None,
            pal.text_primary,
            TextAlign::Right,
            VAlign::Center,
            false,
            true,
        );

        if has_badge {
            let pill = Rect::new(rr.right() - 10.0 - bw, rr.y + 26.0, bw, 20.0);
            gfx.fill_round(pill, 10.0, badge.1);
            gfx.draw_text(
                &badge.0,
                pill.inset(2.0),
                FontKind::Caption,
                None,
                badge.2,
                TextAlign::Center,
                VAlign::Center,
                false,
                false,
            );
        }

        hits.push(rr.intersect(&list), act);
        y += row_h;
    }
    gfx.pop_clip();
}

fn latest_price_label(r: &WatchedRoomRecord) -> String {
    if r.is_availability_alert {
        if r.samples.last().is_some_and(|s| s.is_available) {
            return i18n::get("Price.AvailabilityAlertAvailableSimple").to_string();
        }
        return i18n::get("Price.AvailabilityStatusSoldOut").to_string();
    }
    match r.samples.iter().rev().find(|s| s.price > 0.0) {
        Some(s) => format!("¥{}", format_compact_num(s.price)),
        None => i18n::get("Common.NotSet").to_string(),
    }
}

fn watched_badge_info(
    r: &WatchedRoomRecord,
    pal: &ThemePalette,
) -> (String, windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F, windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F) {
    if r.is_availability_alert {
        if r.samples.last().is_some_and(|s| s.is_available) {
            return (
                i18n::get("Price.AvailabilityAlertAvailableSimple").to_string(),
                pal.success_bg,
                pal.success_fg,
            );
        }
        return (
            i18n::get("Price.AvailabilityAlertBadge").to_string(),
            pal.caution_bg,
            pal.caution_fg,
        );
    }
    let latest = r.samples.iter().rev().find(|s| s.price > 0.0).map(|s| s.price).unwrap_or(0.0);
    if r.expected_price > 0.0 && latest > 0.0 && latest <= r.expected_price {
        return (
            i18n::get("Price.BadgeReached").to_string(),
            pal.success_bg,
            pal.success_fg,
        );
    }
    if r.expected_price > 0.0 {
        return (
            i18n::fmt("Price.BadgeTarget", &[&format_compact_num(r.expected_price)]),
            pal.control_bg,
            pal.text_secondary,
        );
    }
    (
        i18n::get("Common.NotSet").to_string(),
        pal.card_bg_secondary,
        pal.text_tertiary,
    )
}

fn draw_monitor_right_panel(
    gfx: &mut Gfx,
    st: &mut AppState,
    hits: &mut HitRegistry,
    edit_host: &mut NativeEditHost,
    pal: &ThemePalette,
    area: Rect,
    now: Instant,
) {
    let cfg = settings::get();
    let card_gap = 4.0f32;
    let w = area.w;
    let left_offset = 56.0f32;
    let desc_w = (w - left_offset - 16.0).max(120.0);
    let jit_desc = i18n::get("JitterCard.Description");
    let jit_desc_h = gfx.measure_text(jit_desc, FontKind::Caption, None, desc_w, true).1.max(18.0);
    let c4_h = 16.0 + 20.0 + jit_desc_h + 8.0 + 32.0 + 14.0;
    let total_h = 108.0 + card_gap + 68.0 + card_gap + 108.0 + card_gap + c4_h + card_gap + 108.0 + 12.0;
    st.monitor_settings_scroll_max = (total_h - area.h).max(0.0);
    st.monitor_settings_scroll = st.monitor_settings_scroll.clamp(0.0, st.monitor_settings_scroll_max);

    gfx.push_clip(area);
    let mut y = area.y - st.monitor_settings_scroll;
    let ss = st.page_stagger_start;

    // 1. Expected Price wrapped SettingsCard (matches Figure 1: compact 120px NumberBox aligned with header)
    let c1 = Rect::new(area.x, y, w, 108.0);
    let (dy1, a1) = stagger_entrance(now, ss, 0);
    let g1 = gfx.push_transform_opacity(c1, 0.0, dy1, 1.0, 1.0, c1.x, c1.y, a1);
    gfx.draw_card(c1, 4.0, pal, true, 1.0);
    gfx.draw_glyph('\u{E8C7}', Rect::new(c1.x + 18.0, c1.y + 26.0, 20.0, 20.0), 18.0, pal.text_primary);
    gfx.draw_text(
        i18n::get("Price.ExpectedPriceHeader"),
        Rect::new(c1.x + left_offset, c1.y + 16.0, desc_w, 20.0),
        FontKind::Body,
        None,
        pal.text_primary,
        TextAlign::Left,
        VAlign::Center,
        false,
        true,
    );
    gfx.draw_text(
        i18n::get("Price.ExpectedPriceDescription"),
        Rect::new(c1.x + left_offset, c1.y + 36.0, desc_w, 18.0),
        FontKind::Caption,
        None,
        pal.text_secondary,
        TextAlign::Left,
        VAlign::Center,
        false,
        true,
    );
    let box_r = Rect::new(c1.x + left_offset, c1.y + 62.0, 120.0f32.min(desc_w), 32.0);
    st.expected_price_anchor = box_r;
    let exp_txt = st.expected_price_text.clone();
    let exp_focused = edit_host.active == Some(InputId::ExpectedPrice);
    draw_text_box(
        gfx,
        hits,
        pal,
        edit_host,
        InputId::ExpectedPrice,
        box_r,
        &exp_txt,
        i18n::get("Common.NotSet"),
        None,
        Some(Action::ClearInput(InputId::ExpectedPrice)),
        None,
        st.hover_action.as_ref(),
    );
    if !exp_focused {
        // Compact NumberBox stacked up/down chevron glyph (visible when not focused, Figure 1)
        gfx.draw_glyph(
            '\u{E70E}',
            Rect::new(box_r.right() - 22.0, box_r.cy() - 10.5, 14.0, 9.0),
            7.0,
            pal.text_secondary,
        );
        gfx.draw_glyph(
            '\u{E70D}',
            Rect::new(box_r.right() - 22.0, box_r.cy() + 1.5, 14.0, 9.0),
            7.0,
            pal.text_secondary,
        );
    }
    gfx.pop_transform_opacity(g1);
    y += c1.h + card_gap;

    // 2. Push Settings quick link card
    let c2 = Rect::new(area.x, y, w, 68.0);
    let (dy2, a2) = stagger_entrance(now, ss, 1);
    let g2 = gfx.push_transform_opacity(c2, 0.0, dy2, 1.0, 1.0, c2.x, c2.y, a2);
    draw_settings_card_frame(
        gfx,
        hits,
        pal,
        c2,
        '\u{E724}',
        i18n::get("Price.PushSettingsHeader"),
        i18n::get("Price.PushSettingsDescription"),
        28.0,
        Some(Action::NavToPushSettings),
        st.hover_action.as_ref(),
        true,
    );
    gfx.pop_transform_opacity(g2);
    y += c2.h + card_gap;

    // 3. Check Interval wrapped SettingsCard (80px box + 8px + "分钟" aligned with header)
    let c3 = Rect::new(area.x, y, w, 108.0);
    let (dy3, a3) = stagger_entrance(now, ss, 2);
    let g3 = gfx.push_transform_opacity(c3, 0.0, dy3, 1.0, 1.0, c3.x, c3.y, a3);
    gfx.draw_card(c3, 4.0, pal, true, 1.0);
    gfx.draw_glyph('\u{EB44}', Rect::new(c3.x + 18.0, c3.y + 26.0, 20.0, 20.0), 18.0, pal.text_primary);
    gfx.draw_text(
        i18n::get("IntervalCard.Header"),
        Rect::new(c3.x + left_offset, c3.y + 16.0, desc_w, 20.0),
        FontKind::Body,
        None,
        pal.text_primary,
        TextAlign::Left,
        VAlign::Center,
        false,
        true,
    );
    gfx.draw_text(
        i18n::get("IntervalCard.Description"),
        Rect::new(c3.x + left_offset, c3.y + 36.0, desc_w, 18.0),
        FontKind::Caption,
        None,
        pal.text_secondary,
        TextAlign::Left,
        VAlign::Center,
        false,
        true,
    );
    let unit_lbl = i18n::get("IntervalCard.Unit");
    let iv_r = Rect::new(c3.x + left_offset, c3.y + 62.0, 80.0f32.min((desc_w - 48.0).max(60.0)), 32.0);
    st.interval_risk_anchor = iv_r;
    let iv_txt = st.interval_text.clone();
    draw_text_box(
        gfx,
        hits,
        pal,
        edit_host,
        InputId::Interval,
        iv_r,
        &iv_txt,
        "5",
        None,
        None,
        None,
        st.hover_action.as_ref(),
    );
    gfx.draw_text(
        unit_lbl,
        Rect::new(iv_r.right() + 8.0, c3.y + 62.0, (c3.right() - iv_r.right() - 20.0).max(40.0), 32.0),
        FontKind::Body,
        None,
        pal.text_secondary,
        TextAlign::Left,
        VAlign::Center,
        false,
        false,
    );
    gfx.pop_transform_opacity(g3);
    y += c3.h + card_gap;

    // 4. Random jitter wrapped SettingsCard (full-width description + left-aligned ToggleSwitch, matches Figure 1)
    let c4 = Rect::new(area.x, y, w, c4_h);
    let (dy4, a4) = stagger_entrance(now, ss, 3);
    let g4 = gfx.push_transform_opacity(c4, 0.0, dy4, 1.0, 1.0, c4.x, c4.y, a4);
    gfx.draw_card(c4, 4.0, pal, true, 1.0);
    gfx.draw_glyph('\u{E916}', Rect::new(c4.x + 18.0, c4.y + 26.0, 20.0, 20.0), 18.0, pal.text_primary);
    gfx.draw_text(
        i18n::get("JitterCard.Header"),
        Rect::new(c4.x + left_offset, c4.y + 16.0, desc_w, 20.0),
        FontKind::Body,
        None,
        pal.text_primary,
        TextAlign::Left,
        VAlign::Center,
        false,
        true,
    );
    gfx.draw_text(
        jit_desc,
        Rect::new(c4.x + left_offset, c4.y + 36.0, desc_w, jit_desc_h),
        FontKind::Caption,
        None,
        pal.text_secondary,
        TextAlign::Left,
        VAlign::Top,
        true,
        false,
    );
    let jit_act = Action::ToggleJitter;
    let jit_hov = st.hover_action.as_ref() == Some(&jit_act);
    let (jit_pos, jit_ht) = st.toggle_anim_values(ToggleId::Jitter, cfg.random_jitter, jit_hov, now);
    draw_toggle_switch_left(
        gfx,
        hits,
        pal,
        Rect::new(c4.x + left_offset, c4.y + 36.0 + jit_desc_h + 8.0, desc_w, 32.0),
        jit_pos,
        jit_ht,
        i18n::get(if cfg.random_jitter {
            "JitterToggle.OnContent"
        } else {
            "JitterToggle.OffContent"
        }),
        st.pressed_action.as_ref(),
        jit_act,
    );
    gfx.pop_transform_opacity(g4);
    y += c4.h + card_gap;

    // 5. Monitor Switch wrapped SettingsCard (matches Fig 5 right-bottom card)
    let c5 = Rect::new(area.x, y, w, 108.0);
    let mon_lbl = if st.monitoring {
        i18n::get("Price.MonitorOff")
    } else {
        i18n::get("Price.MonitorOn")
    };
    let (dy5, a5) = stagger_entrance(now, ss, 4);
    let g5 = gfx.push_transform_opacity(c5, 0.0, dy5, 1.0, 1.0, c5.x, c5.y, a5);
    gfx.draw_card(c5, 4.0, pal, true, 1.0);
    gfx.draw_glyph('\u{E768}', Rect::new(c5.x + 18.0, c5.y + 26.0, 20.0, 20.0), 18.0, pal.text_primary);
    gfx.draw_text(
        i18n::get("Price.MonitorSwitchHeader"),
        Rect::new(c5.x + left_offset, c5.y + 16.0, desc_w, 20.0),
        FontKind::Body,
        None,
        pal.text_primary,
        TextAlign::Left,
        VAlign::Center,
        false,
        true,
    );
    gfx.draw_text(
        i18n::get("Price.MonitorSwitchDescription"),
        Rect::new(c5.x + left_offset, c5.y + 36.0, desc_w, 18.0),
        FontKind::Caption,
        None,
        pal.text_secondary,
        TextAlign::Left,
        VAlign::Center,
        false,
        true,
    );
    let mon_btn_w = (gfx.measure_text(mon_lbl, FontKind::Body, None, desc_w, false).0 + 28.0).clamp(88.0, desc_w);
    let mon_r = Rect::new(c5.x + left_offset, c5.y + 62.0, mon_btn_w, 32.0);
    st.monitor_toggle_anchor = mon_r;
    let mon_enabled = session::is_signed_in() || st.monitoring;
    draw_button(
        gfx,
        hits,
        pal,
        mon_r,
        mon_lbl,
        None,
        if st.monitoring {
            BtnStyle::Accent
        } else {
            BtnStyle::Standard
        },
        mon_enabled,
        st.hover_action.as_ref(),
        st.pressed_action.as_ref(),
        Action::ToggleMonitoring,
        4.0,
    );
    if !mon_enabled {
        hits.push(mon_r, Action::ToggleMonitoring);
    }
    gfx.pop_transform_opacity(g5);

    gfx.pop_clip();
}
