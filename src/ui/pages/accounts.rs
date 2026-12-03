use crate::core::i18n;
use crate::ctrip::session;
use crate::ui::anim::{stagger_entrance, Curve, Tween};
use crate::ui::gfx::{FontKind, Gfx, Rect, TextAlign, VAlign};
use crate::ui::state::{Action, AppState, HitRegistry};
use crate::ui::theme::{with_alpha, ThemePalette};
use crate::ui::widgets::{draw_badge, draw_button, BtnStyle};
use crate::webview::WebViewHost;
use std::time::Instant;

pub fn draw(
    gfx: &mut Gfx,
    st: &mut AppState,
    hits: &mut HitRegistry,
    pal: &ThemePalette,
    wv: &WebViewHost,
    area: Rect,
    now: Instant,
) {
    let pad = 36.0;
    let content = Rect::new(
        area.x + pad,
        area.y + pad,
        (area.w - pad * 2.0).max(200.0),
        (area.h - pad * 2.0).max(200.0),
    );

    gfx.draw_text(
        i18n::get("AccountManagementTitle.Text"),
        Rect::new(content.x, content.y, content.w, 38.0),
        FontKind::Title,
        None,
        pal.text_primary,
        TextAlign::Left,
        VAlign::Center,
        false,
        true,
    );

    let accounts = session::get_saved_accounts();
    let overflow_count = if accounts.len() > 2 {
        (accounts.len() - 2).min(3)
    } else {
        0
    };
    if overflow_count == 0 && (st.accounts_expanded || st.accounts_expand_anim.value(now) > 0.01) {
        st.accounts_expanded = false;
        st.accounts_expand_anim = Tween::settled(0.0);
    }
    let exp_t = st.accounts_expand_anim.value(now).clamp(0.0, 1.0);
    let base_count = if accounts.is_empty() { 1 } else { accounts.len().min(2) };
    let overflow_btn_h = if overflow_count > 0 { 34.0 } else { 0.0 };
    let base_list_h = base_count as f32 * 64.0 + (base_count.saturating_sub(1)) as f32 * 6.0;
    let cur_overflow_h = (overflow_count as f32 * 70.0) * exp_t;
    let list_h = base_list_h + cur_overflow_h;
    let top_card_h = 28.0 + 44.0 + 12.0 + list_h + overflow_btn_h;

    let top_card = Rect::new(content.x, content.y + 58.0, content.w, top_card_h);
    let (dy0, a0) = stagger_entrance(now, st.page_stagger_start, 0);
    let g0 = gfx.push_transform_opacity(top_card, 0.0, dy0, 1.0, 1.0, top_card.x, top_card.y, a0);
    gfx.draw_card(top_card, 8.0, pal, true, 1.0);

    // Top card header
    let hdr_y = top_card.y + 14.0;
    gfx.draw_glyph('\u{E77B}', Rect::new(top_card.x + 18.0, hdr_y, 24.0, 40.0), 20.0, pal.text_primary);
    let status_sub = if accounts.is_empty() {
        i18n::get("Account.NotSignedIn").to_string()
    } else if st.profile_loading {
        i18n::get("Account.ProfileLoading").to_string()
    } else {
        i18n::fmt("Account.ListCount", &[&accounts.len().to_string()])
    };
    gfx.draw_text(
        i18n::get("Account.ListHeader"),
        Rect::new(top_card.x + 54.0, hdr_y, top_card.w - 200.0, 20.0),
        FontKind::BodyStrong,
        None,
        pal.text_primary,
        TextAlign::Left,
        VAlign::Center,
        false,
        true,
    );
    gfx.draw_text(
        &status_sub,
        Rect::new(top_card.x + 54.0, hdr_y + 21.0, top_card.w - 200.0, 18.0),
        FontKind::Caption,
        None,
        pal.text_secondary,
        TextAlign::Left,
        VAlign::Center,
        false,
        true,
    );

    if st.adding_account || !accounts.is_empty() {
        let lbl = i18n::get(if st.adding_account {
            "Account.CancelAdd"
        } else {
            "Account.AddAccount"
        });
        let ico = if st.adding_account { '\u{E711}' } else { '\u{E710}' };
        let bw = (gfx.measure_text(lbl, FontKind::Body, None, 160.0, false).0 + 40.0).max(106.0);
        draw_button(
            gfx,
            hits,
            pal,
            Rect::new(top_card.right() - 18.0 - bw, hdr_y + 4.0, bw, 32.0),
            lbl,
            Some(ico),
            BtnStyle::Standard,
            true,
            st.hover_action.as_ref(),
            st.pressed_action.as_ref(),
            Action::AccountsAddToggle,
            4.0,
        );
    }

    let base_ry = hdr_y + 52.0;
    if accounts.is_empty() {
        st.account_row_last_y.clear();
        st.account_row_anims.clear();
        let row = Rect::new(top_card.x + 18.0, base_ry, top_card.w - 36.0, 64.0);
        gfx.fill_round(row, 6.0, pal.card_bg_secondary);
        gfx.stroke_round(row, 6.0, 1.0, pal.card_border);
        gfx.draw_text(
            i18n::get("Account.NotSignedIn"),
            row.inset(14.0),
            FontKind::Body,
            None,
            pal.text_secondary,
            TextAlign::Left,
            VAlign::Center,
            false,
            true,
        );
    } else {
        // Active account first
        let mut ordered = accounts.clone();
        if let Some(pos) = ordered.iter().position(|a| a.is_active) {
            if pos > 0 {
                let active = ordered.remove(pos);
                ordered.insert(0, active);
            }
        }
        let max_show = ordered.len().min(5);
        let visible: Vec<(usize, crate::ctrip::session::SavedAccountInfo)> = ordered
            .into_iter()
            .take(max_show)
            .enumerate()
            .filter(|(idx, _)| *idx < 2 || exp_t > 0.01)
            .collect();

        // Update FLIP animations for visible rows
        let was_seeded = !st.account_row_last_y.is_empty();
        for (idx, acc) in &visible {
            let new_y = *idx as f32 * 70.0;
            if let Some(&old_y) = st.account_row_last_y.get(&acc.id) {
                if (old_y - new_y).abs() >= 1.0 {
                    let cur_visual_y = old_y
                        + st.account_row_anims
                            .get(&acc.id)
                            .map(|(dy, _)| dy.value(now))
                            .unwrap_or(0.0);
                    let start_dy = cur_visual_y - new_y;
                    st.account_row_anims.insert(
                        acc.id.clone(),
                        (
                            Tween::new(start_dy, 0.0, 0, 280, Curve::FluentEaseOut),
                            Tween::settled(1.0),
                        ),
                    );
                }
            } else if was_seeded && acc.is_active {
                st.account_row_anims.insert(
                    acc.id.clone(),
                    (
                        Tween::new(48.0, 0.0, 0, 280, Curve::FluentEaseOut),
                        Tween::new(0.0, 1.0, 0, 240, Curve::FluentEaseOut),
                    ),
                );
            }
        }
        st.account_row_last_y.clear();
        for (idx, acc) in &visible {
            st.account_row_last_y.insert(acc.id.clone(), *idx as f32 * 70.0);
        }
        st.account_row_anims.retain(|id, (dy, al)| {
            st.account_row_last_y.contains_key(id) && (dy.is_active(now) || al.is_active(now))
        });

        let draw_row = |gfx: &mut Gfx,
                        hits: &mut HitRegistry,
                        st: &AppState,
                        idx: usize,
                        acc: &crate::ctrip::session::SavedAccountInfo| {
            let is_overflow = idx >= 2;
            let base_alpha = if is_overflow { exp_t } else { 1.0 };
            let slide_y = if is_overflow { -(1.0 - exp_t) * 8.0 } else { 0.0 };
            let (flip_dy, flip_alpha) = st
                .account_row_anims
                .get(&acc.id)
                .map(|(dy, al)| (dy.value(now), al.value(now)))
                .unwrap_or((0.0, 1.0));
            let row_alpha = (base_alpha * flip_alpha).clamp(0.0, 1.0);
            let ry = base_ry + idx as f32 * 70.0;
            let row = Rect::new(top_card.x + 18.0, ry + slide_y + flip_dy, top_card.w - 36.0, 64.0);
            let bg = if acc.is_active {
                pal.subtle_hover
            } else {
                pal.card_bg_secondary
            };
            gfx.fill_round(row, 6.0, with_alpha(bg, row_alpha));
            gfx.stroke_round(row, 6.0, 1.0, with_alpha(pal.card_border, row_alpha));

            // Avatar circle (zero-layer GPU bitmap brush)
            let av_r = Rect::new(row.x + 14.0, row.y + 14.0, 36.0, 36.0);
            if !acc.avatar_url.is_empty() {
                if let Some(bmp) = st.images.get(&acc.avatar_url).cloned() {
                    gfx.draw_bitmap_cover_rounded(&bmp, av_r, 18.0, row_alpha);
                } else {
                    gfx.fill_circle(av_r.x + 18.0, av_r.y + 18.0, 18.0, with_alpha(pal.control_border, row_alpha));
                    gfx.draw_glyph('\u{E77B}', av_r, 16.0, with_alpha(pal.text_secondary, row_alpha));
                }
            } else {
                gfx.fill_circle(av_r.x + 18.0, av_r.y + 18.0, 18.0, with_alpha(pal.control_border, row_alpha));
                gfx.draw_glyph('\u{E77B}', av_r, 16.0, with_alpha(pal.text_secondary, row_alpha));
            }

            let name = if acc.nickname.is_empty() {
                i18n::get("Account.NameNotSet").to_string()
            } else {
                acc.nickname.clone()
            };
            let lvl = if acc.level.is_empty() {
                i18n::get("Account.MembershipUnknown").to_string()
            } else {
                i18n::fmt("Account.Membership", &[&acc.level])
            };

            let mut rx = row.right() - 12.0;
            let rem_w = 32.0f32;
            rx -= rem_w;
            if !is_overflow || exp_t > 0.7 {
                draw_button(
                    gfx,
                    hits,
                    pal,
                    Rect::new(rx, row.y + 16.0, rem_w, 32.0),
                    "",
                    Some('\u{E74D}'),
                    BtnStyle::Subtle,
                    true,
                    st.hover_action.as_ref(),
                    st.pressed_action.as_ref(),
                    Action::AccountRemove(acc.id.clone()),
                    4.0,
                );
            }
            rx -= 8.0;
            if acc.is_active {
                let badge_lbl = i18n::get("Account.ActiveBadge");
                let bw = (gfx.measure_text(badge_lbl, FontKind::CaptionStrong, None, 120.0, false).0 + 20.0).max(70.0);
                rx -= bw;
                draw_badge(
                    gfx,
                    Rect::new(rx, row.y + 20.0, bw, 24.0),
                    badge_lbl,
                    with_alpha(pal.success_bg, row_alpha),
                    with_alpha(pal.success_fg, row_alpha),
                    12.0,
                );
            } else {
                let sw_lbl = i18n::get("Account.Switch");
                let sw_w = (gfx.measure_text(sw_lbl, FontKind::Body, None, 120.0, false).0 + 24.0).max(68.0);
                rx -= sw_w;
                if !is_overflow || exp_t > 0.7 {
                    draw_button(
                        gfx,
                        hits,
                        pal,
                        Rect::new(rx, row.y + 16.0, sw_w, 32.0),
                        sw_lbl,
                        None,
                        BtnStyle::Accent,
                        true,
                        st.hover_action.as_ref(),
                        st.pressed_action.as_ref(),
                        Action::AccountSwitch(acc.id.clone()),
                        4.0,
                    );
                }
            }

            let text_w = (rx - (row.x + 62.0) - 10.0).max(60.0);
            gfx.draw_text(
                &name,
                Rect::new(row.x + 62.0, row.y + 12.0, text_w, 20.0),
                FontKind::BodyStrong,
                None,
                with_alpha(pal.text_primary, row_alpha),
                TextAlign::Left,
                VAlign::Center,
                false,
                true,
            );
            gfx.draw_text(
                &lvl,
                Rect::new(row.x + 62.0, row.y + 34.0, text_w, 18.0),
                FontKind::Caption,
                None,
                with_alpha(pal.text_secondary, row_alpha),
                TextAlign::Left,
                VAlign::Center,
                false,
                true,
            );
        };

        // Render inactive rows first (non-overflow then clipped overflow), and active rows last on top
        for (idx, acc) in visible.iter().filter(|(i, a)| !a.is_active && *i < 2) {
            draw_row(gfx, hits, st, *idx, acc);
        }
        let has_overflow_rows = visible.iter().any(|(i, _)| *i >= 2);
        if has_overflow_rows && exp_t > 0.01 {
            let clip_r = Rect::new(
                top_card.x + 16.0,
                base_ry + 2.0 * 70.0 - 4.0,
                top_card.w - 32.0,
                cur_overflow_h + 2.0,
            );
            gfx.push_clip(clip_r);
            for (idx, acc) in visible.iter().filter(|(i, a)| !a.is_active && *i >= 2) {
                draw_row(gfx, hits, st, *idx, acc);
            }
            for (idx, acc) in visible.iter().filter(|(i, a)| a.is_active && *i >= 2) {
                draw_row(gfx, hits, st, *idx, acc);
            }
            gfx.pop_clip();
        }
        for (idx, acc) in visible.iter().filter(|(i, a)| a.is_active && *i < 2) {
            draw_row(gfx, hits, st, *idx, acc);
        }
        if accounts.len() > 2 {
            let lbl = if st.accounts_expanded {
                i18n::get("Account.CollapseMore").to_string()
            } else {
                i18n::fmt("Account.ExpandMore", &[&(accounts.len() - 2).to_string()])
            };
            let toggle_r = Rect::new(top_card.x + 18.0, base_list_h + hdr_y + 52.0 + cur_overflow_h, top_card.w - 36.0, 28.0);
            let act = Action::AccountsOverflowToggle;
            let ht = hits.hover_factor(st.hover_action.as_ref(), &act);
            let prs = st.pressed_action.as_ref() == Some(&act);
            if prs {
                gfx.fill_round(toggle_r, 4.0, pal.subtle_pressed);
            } else if ht > 0.005 {
                gfx.fill_round(toggle_r, 4.0, with_alpha(pal.subtle_hover, ht));
            }
            let tw = gfx.measure_text(&lbl, FontKind::Caption, None, 220.0, false).0;
            let total_w = tw + 6.0 + 12.0;
            let sx = toggle_r.cx() - total_w * 0.5;
            gfx.draw_text(
                &lbl,
                Rect::new(sx, toggle_r.y, tw + 2.0, toggle_r.h),
                FontKind::Caption,
                None,
                pal.text_secondary,
                TextAlign::Left,
                VAlign::Center,
                false,
                true,
            );
            gfx.draw_glyph_rotated(
                '\u{E70D}',
                Rect::new(sx + tw + 6.0, toggle_r.y, 12.0, toggle_r.h),
                10.0,
                180.0 * exp_t,
                pal.text_secondary,
            );
            hits.push(toggle_r, act);
        }
    }
    gfx.pop_transform_opacity(g0);

    // Lower WebView / LoggedInHint card
    let lower_y = top_card.bottom() + 16.0;
    let lower_h = (content.bottom() - lower_y).max(160.0);
    let lower_card = Rect::new(content.x, lower_y, content.w, lower_h);
    let (dy1, a1) = stagger_entrance(now, st.page_stagger_start, 1);
    let g1 = gfx.push_transform_opacity(lower_card, 0.0, dy1, 1.0, 1.0, lower_card.x, lower_card.y, a1);
    gfx.draw_card(lower_card, 8.0, pal, true, 1.0);

    let signed_in = session::is_signed_in();
    let show_webview = !signed_in || st.adding_account;

    if show_webview {
        let mut vp_y = lower_card.y + 1.0;
        if st.adding_account {
            let banner = Rect::new(lower_card.x + 1.0, lower_card.y + 1.0, lower_card.w - 2.0, 38.0);
            gfx.fill_rect(banner, with_alpha(pal.accent, 0.12));
            gfx.draw_line((banner.x, banner.bottom()), (banner.right(), banner.bottom()), 1.0, pal.card_border, false);
            gfx.draw_glyph('\u{E946}', Rect::new(banner.x + 14.0, banner.y, 18.0, banner.h), 15.0, pal.accent_text);
            gfx.draw_text(
                i18n::get("Account.AddingBanner"),
                Rect::new(banner.x + 38.0, banner.y, banner.w - 50.0, banner.h),
                FontKind::Caption,
                None,
                pal.text_primary,
                TextAlign::Left,
                VAlign::Center,
                false,
                true,
            );
            vp_y = banner.bottom();
        }

        let vp = Rect::new(
            lower_card.x + 2.0,
            vp_y + 1.0,
            lower_card.w - 4.0,
            (lower_card.bottom() - vp_y - 3.0).max(40.0),
        );
        if let Some(ref err) = wv.failed_msg {
            gfx.draw_text(
                &format!("{}{err}", i18n::get("Account.WebViewError")),
                vp.inset(24.0),
                FontKind::Body,
                None,
                pal.danger_fg,
                TextAlign::Center,
                VAlign::Center,
                true,
                false,
            );
        } else if !wv.ready || !wv.nav_completed {
            gfx.draw_progress_ring(
                vp.x + vp.w * 0.5,
                vp.y + vp.h * 0.5 - 18.0,
                20.0,
                3.5,
                crate::ui::gfx::progress_ring_elapsed(now),
                pal.accent,
            );
            gfx.draw_text(
                i18n::get("Account.LoadingWebView"),
                Rect::new(vp.x + 24.0, vp.y + vp.h * 0.5 + 14.0, vp.w - 48.0, 24.0),
                FontKind::Body,
                None,
                pal.text_secondary,
                TextAlign::Center,
                VAlign::Center,
                false,
                true,
            );
        } else {
            if (!wv.visible || st.has_blocking_overlay()) && wv.ready && wv.nav_completed {
                if let Some(ref bmp) = st.webview_snapshot {
                    gfx.draw_bitmap_stretch(bmp, vp, 1.0);
                }
            }
        }
        hits.webview_rect = Some(vp);
    } else {
        let cy = lower_card.y + lower_card.h * 0.5;
        gfx.draw_glyph('\u{E73E}', Rect::new(lower_card.x, cy - 64.0, lower_card.w, 44.0), 38.0, pal.accent_text);
        gfx.draw_text(
            i18n::get("Account.LoggedInHint"),
            Rect::new(lower_card.x + 48.0, cy - 12.0, lower_card.w - 96.0, 44.0),
            FontKind::Body,
            None,
            pal.text_secondary,
            TextAlign::Center,
            VAlign::Center,
            true,
            false,
        );
        let btn_lbl = i18n::get("Account.AddAccount");
        let bw = (gfx.measure_text(btn_lbl, FontKind::Body, None, 160.0, false).0 + 44.0).max(116.0);
        draw_button(
            gfx,
            hits,
            pal,
            Rect::new(lower_card.x + (lower_card.w - bw) * 0.5, cy + 40.0, bw, 32.0),
            btn_lbl,
            Some('\u{E710}'),
            BtnStyle::Standard,
            true,
            st.hover_action.as_ref(),
            st.pressed_action.as_ref(),
            Action::AccountsAddToggle,
            4.0,
        );
    }
    gfx.pop_transform_opacity(g1);
}
