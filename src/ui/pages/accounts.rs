use crate::core::i18n;
use crate::ctrip::session::{self, SavedAccountInfo};
use crate::ui::anim::stagger_entrance;
use crate::ui::gfx::{FontKind, Gfx, Rect, TextAlign, VAlign};
use crate::ui::state::{Action, AppState, HitRegistry};
use crate::ui::theme::{with_alpha, ThemePalette};
use crate::ui::widgets::{draw_badge, draw_button, BtnStyle};
use crate::webview::WebViewHost;
use std::time::Instant;

fn draw_avatar(
    gfx: &mut Gfx,
    st: &AppState,
    pal: &ThemePalette,
    rect: Rect,
    avatar_url: &str,
    alpha: f32,
) {
    let rad = rect.w * 0.5;
    if !avatar_url.is_empty() {
        if let Some(bmp) = st.images.get(avatar_url).cloned() {
            gfx.draw_bitmap_cover_rounded(&bmp, rect, rad, alpha);
            gfx.stroke_round(rect, rad, 1.0, with_alpha(pal.card_border, alpha));
            return;
        }
    }
    gfx.fill_circle(
        rect.cx(),
        rect.cy(),
        rad,
        with_alpha(pal.card_bg_secondary, alpha),
    );
    gfx.stroke_round(rect, rad, 1.0, with_alpha(pal.card_border, alpha));
    gfx.draw_glyph(
        '\u{E77B}',
        rect,
        (rect.w * 0.44).clamp(14.0, 24.0),
        with_alpha(pal.text_secondary, alpha),
    );
}

fn draw_webview_card(
    gfx: &mut Gfx,
    st: &AppState,
    hits: &mut HitRegistry,
    pal: &ThemePalette,
    wv: &WebViewHost,
    card: Rect,
    alpha: f32,
    now: Instant,
) {
    gfx.draw_card(card, 8.0, pal, true, alpha);
    let vp = card.inset(2.0);
    if let Some(ref err) = wv.failed_msg {
        gfx.fill_round(vp, 6.0, with_alpha(pal.card_bg_secondary, alpha));
        gfx.draw_text(
            &format!("{}{err}", i18n::get("Account.WebViewError")),
            vp.inset(24.0),
            FontKind::Body,
            None,
            with_alpha(pal.danger_fg, alpha),
            TextAlign::Center,
            VAlign::Center,
            true,
            false,
        );
    } else if !wv.ready || !wv.nav_completed {
        gfx.fill_round(vp, 6.0, with_alpha(pal.card_bg_secondary, alpha));
        gfx.draw_progress_ring(
            vp.cx(),
            vp.cy() - 18.0,
            20.0,
            3.5,
            crate::ui::gfx::progress_ring_elapsed(now),
            with_alpha(pal.accent, alpha),
        );
        gfx.draw_text(
            i18n::get("Account.LoadingWebView"),
            Rect::new(vp.x + 24.0, vp.cy() + 14.0, (vp.w - 48.0).max(60.0), 24.0),
            FontKind::Body,
            None,
            with_alpha(pal.text_secondary, alpha),
            TextAlign::Center,
            VAlign::Center,
            false,
            true,
        );
    } else if (!wv.visible || st.has_blocking_overlay()) && wv.ready && wv.nav_completed {
        if let Some(ref bmp) = st.webview_snapshot {
            gfx.draw_bitmap_stretch(bmp, vp, alpha);
        }
    }
    hits.webview_rect = Some(vp);
}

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
        (area.w - pad * 2.0).max(240.0),
        (area.h - pad * 2.0).max(200.0),
    );
    let accounts = session::get_saved_accounts();

    // Header Row (Title left + Status Badge / Action Button right)
    let hdr_r = Rect::new(content.x, content.y, content.w, 38.0);
    if accounts.is_empty() {
        let badge_lbl = i18n::get("Account.NotSignedInBadge");
        let bw = (gfx.measure_text(badge_lbl, FontKind::CaptionStrong, None, 120.0, false).0 + 22.0)
            .max(66.0);
        draw_badge(
            gfx,
            Rect::new(hdr_r.right() - bw, hdr_r.y + 7.0, bw, 24.0),
            badge_lbl,
            pal.caution_bg,
            pal.caution_fg,
            12.0,
        );
        gfx.draw_text(
            i18n::get("AccountManagementTitle.Text"),
            Rect::new(hdr_r.x, hdr_r.y, (hdr_r.w - bw - 14.0).max(80.0), hdr_r.h),
            FontKind::Title,
            None,
            pal.text_primary,
            TextAlign::Left,
            VAlign::Center,
            false,
            true,
        );
    } else {
        let is_adding = st.adding_account;
        let lbl = i18n::get(if is_adding {
            "Account.CancelAdd"
        } else {
            "Account.AddAccount"
        });
        let ico = if is_adding { '\u{E711}' } else { '\u{E710}' };
        let sty = if is_adding {
            BtnStyle::Standard
        } else {
            BtnStyle::Accent
        };
        let bw = (gfx.measure_text(lbl, FontKind::Body, None, 180.0, false).0 + 44.0).max(110.0);
        draw_button(
            gfx,
            hits,
            pal,
            Rect::new(hdr_r.right() - bw, hdr_r.y + 3.0, bw, 32.0),
            lbl,
            Some(ico),
            sty,
            true,
            st.hover_action.as_ref(),
            st.pressed_action.as_ref(),
            Action::AccountsAddToggle,
            4.0,
        );
        gfx.draw_text(
            i18n::get("AccountManagementTitle.Text"),
            Rect::new(hdr_r.x, hdr_r.y, (hdr_r.w - bw - 14.0).max(80.0), hdr_r.h),
            FontKind::Title,
            None,
            pal.text_primary,
            TextAlign::Left,
            VAlign::Center,
            false,
            true,
        );
    }

    let body_top = content.y + 52.0;

    // Mode A / Mode B: WebView login modes (Signed Out or Adding New Account)
    if accounts.is_empty() || st.adding_account {
        st.accounts_scroll_max = 0.0;
        st.accounts_overflow_scroll = 0.0;
        st.accounts_scroll_target = 0.0;

        let guide_h = 64.0;
        let guide = Rect::new(content.x, body_top, content.w, guide_h);
        let (dy0, a0) = stagger_entrance(now, st.page_stagger_start, 0);
        let g0 = gfx.push_transform_opacity(guide, 0.0, dy0, 1.0, 1.0, guide.x, guide.y, a0);
        gfx.draw_card(guide, 8.0, pal, true, 1.0);

        if st.adding_account && !accounts.is_empty() {
            gfx.fill_round(guide.inset(0.5), 7.5, with_alpha(pal.accent, 0.08));
            let stripe = Rect::new(guide.x + 1.0, guide.y + 14.0, 3.0, guide.h - 28.0);
            gfx.fill_round(stripe, 1.5, pal.accent);
        }

        let badge_r = Rect::new(guide.x + 18.0, guide.y + 14.0, 36.0, 36.0);
        gfx.fill_circle(
            badge_r.cx(),
            badge_r.cy(),
            18.0,
            with_alpha(pal.accent, 0.14),
        );
        gfx.draw_glyph(
            if st.adding_account { '\u{E946}' } else { '\u{E77B}' },
            badge_r,
            16.0,
            pal.accent_text,
        );

        let tx_x = badge_r.right() + 14.0;
        let tx_w = (guide.right() - tx_x - 18.0).max(80.0);
        let (title_k, sub_k) = if st.adding_account && !accounts.is_empty() {
            ("Account.AddingBannerTitle", "Account.AddingBanner")
        } else {
            ("Account.LoginBannerTitle", "Account.LoginBannerSubtitle")
        };
        gfx.draw_text(
            i18n::get(title_k),
            Rect::new(tx_x, guide.y + 12.0, tx_w, 20.0),
            FontKind::BodyStrong,
            None,
            pal.text_primary,
            TextAlign::Left,
            VAlign::Center,
            false,
            true,
        );
        gfx.draw_text(
            i18n::get(sub_k),
            Rect::new(tx_x, guide.y + 34.0, tx_w, 18.0),
            FontKind::Caption,
            None,
            pal.text_secondary,
            TextAlign::Left,
            VAlign::Center,
            false,
            true,
        );
        gfx.pop_transform_opacity(g0);

        let wv_y = guide.bottom() + 14.0;
        let wv_h = (content.bottom() - wv_y).max(200.0);
        let wv_card = Rect::new(content.x, wv_y, content.w, wv_h);
        let (dy1, a1) = stagger_entrance(now, st.page_stagger_start, 1);
        let g1 = gfx.push_transform_opacity(wv_card, 0.0, dy1, 1.0, 1.0, wv_card.x, wv_card.y, a1);
        draw_webview_card(gfx, st, hits, pal, wv, wv_card, 1.0, now);
        gfx.pop_transform_opacity(g1);
        return;
    }

    // Mode C: Signed In — Hero Card + Multi-Account Grid + Privacy Strip
    let scroll_area = Rect::new(
        content.x,
        body_top,
        content.w,
        (content.bottom() - body_top).max(160.0),
    );
    let active = accounts
        .iter()
        .find(|a| a.is_active)
        .unwrap_or(&accounts[0])
        .clone();
    let others: Vec<SavedAccountInfo> = accounts.into_iter().filter(|a| a.id != active.id).collect();

    let hero_h = 104.0f32;
    let sec_hdr_h = 42.0f32;
    let cols = if content.w >= 660.0 { 2usize } else { 1usize };
    let col_gap = 12.0f32;
    let row_gap = 10.0f32;
    let acc_card_h = 74.0f32;
    let other_section_h = if !others.is_empty() {
        let rows = (others.len() + cols - 1) / cols;
        sec_hdr_h + 10.0 + rows as f32 * acc_card_h + (rows.saturating_sub(1)) as f32 * row_gap
    } else {
        88.0
    };
    let footer_h = 44.0f32;
    let total_h = hero_h + 20.0 + other_section_h + 16.0 + footer_h;

    st.accounts_scroll_max = (total_h - scroll_area.h).max(0.0);
    st.accounts_overflow_scroll = st.accounts_overflow_scroll.clamp(0.0, st.accounts_scroll_max);
    st.accounts_scroll_target = st.accounts_scroll_target.clamp(0.0, st.accounts_scroll_max);

    gfx.push_clip(scroll_area);
    let mut y = scroll_area.y - st.accounts_overflow_scroll;

    // 1. Active Account Hero Card
    let hero = Rect::new(scroll_area.x, y, scroll_area.w, hero_h);
    let (dy0, a0) = stagger_entrance(now, st.page_stagger_start, 0);
    let g0 = gfx.push_transform_opacity(hero, 0.0, dy0, 1.0, 1.0, hero.x, hero.y, a0);
    gfx.draw_card(hero, 8.0, pal, true, 1.0);
    let accent_bar = Rect::new(hero.x + 1.0, hero.y + 18.0, 3.0, hero.h - 36.0);
    gfx.fill_round(accent_bar, 1.5, pal.accent);

    let av_r = Rect::new(hero.x + 22.0, hero.y + (hero.h - 56.0) * 0.5, 56.0, 56.0);
    draw_avatar(gfx, st, pal, av_r, &active.avatar_url, 1.0);

    let signout_lbl = i18n::get("Account.SignOutCurrent");
    let signout_w = (gfx.measure_text(signout_lbl, FontKind::Body, None, 180.0, false).0 + 44.0).max(114.0);
    let signout_r = Rect::new(hero.right() - 20.0 - signout_w, hero.y + (hero.h - 32.0) * 0.5, signout_w, 32.0);
    draw_button(
        gfx,
        hits,
        pal,
        signout_r,
        signout_lbl,
        Some('\u{E7E8}'),
        BtnStyle::Standard,
        true,
        st.hover_action.as_ref(),
        st.pressed_action.as_ref(),
        Action::ProfileFlyoutSignOut,
        4.0,
    );

    let info_x = av_r.right() + 18.0;
    let info_max_w = (signout_r.x - info_x - 16.0).max(80.0);
    let name = if active.nickname.is_empty() {
        i18n::get("Account.NameNotSet").to_string()
    } else {
        active.nickname.clone()
    };
    let badge_lbl = i18n::get("Account.ActiveBadge");
    let badge_w = (gfx.measure_text(badge_lbl, FontKind::CaptionStrong, None, 110.0, false).0 + 18.0).max(64.0);
    let name_max_w = (info_max_w - badge_w - 10.0).max(60.0);
    let measured_name_w = gfx
        .measure_text(&name, FontKind::Subtitle, None, name_max_w, false)
        .0
        .min(name_max_w);
    gfx.draw_text(
        &name,
        Rect::new(info_x, hero.y + 22.0, name_max_w, 28.0),
        FontKind::Subtitle,
        None,
        pal.text_primary,
        TextAlign::Left,
        VAlign::Center,
        false,
        true,
    );
    draw_badge(
        gfx,
        Rect::new(info_x + measured_name_w + 10.0, hero.y + 25.0, badge_w, 22.0),
        badge_lbl,
        pal.success_bg,
        pal.success_fg,
        11.0,
    );

    let lvl = if st.profile_loading && active.level.is_empty() {
        i18n::get("Account.ProfileLoading").to_string()
    } else if active.level.is_empty() {
        i18n::get("Account.MembershipUnknown").to_string()
    } else {
        i18n::fmt("Account.Membership", &[&active.level])
    };
    let cred = i18n::fmt("Account.ActiveCredentials", &[&active.cookie_count.to_string()]);
    let meta_text = format!("{lvl}  ·  {cred}  ·  {}", i18n::get("Account.IsolatedEnv"));
    gfx.draw_glyph('\u{E734}', Rect::new(info_x, hero.y + 56.0, 14.0, 20.0), 12.0, pal.accent_text);
    gfx.draw_text(
        &meta_text,
        Rect::new(info_x + 18.0, hero.y + 56.0, (info_max_w - 18.0).max(60.0), 20.0),
        FontKind::Caption,
        None,
        pal.text_secondary,
        TextAlign::Left,
        VAlign::Center,
        false,
        true,
    );
    gfx.pop_transform_opacity(g0);

    y += hero_h + 20.0;

    // 2. Other Saved Accounts Grid (or Invite Card)
    let (dy1, a1) = stagger_entrance(now, st.page_stagger_start, 1);
    if !others.is_empty() {
        let hdr_sec = Rect::new(scroll_area.x, y, scroll_area.w, sec_hdr_h);
        let g_hdr = gfx.push_transform_opacity(hdr_sec, 0.0, dy1, 1.0, 1.0, hdr_sec.x, hdr_sec.y, a1);
        gfx.draw_text(
            &i18n::fmt("Account.OtherAccountsHeader", &[&others.len().to_string()]),
            Rect::new(hdr_sec.x, hdr_sec.y, hdr_sec.w, 22.0),
            FontKind::BodyStrong,
            None,
            pal.text_primary,
            TextAlign::Left,
            VAlign::Center,
            false,
            true,
        );
        gfx.draw_text(
            i18n::get("Account.OtherAccountsSubtitle"),
            Rect::new(hdr_sec.x, hdr_sec.y + 23.0, hdr_sec.w, 18.0),
            FontKind::Caption,
            None,
            pal.text_secondary,
            TextAlign::Left,
            VAlign::Center,
            false,
            true,
        );
        gfx.pop_transform_opacity(g_hdr);
        y += sec_hdr_h + 10.0;

        let card_w = ((scroll_area.w - col_gap * (cols.saturating_sub(1)) as f32) / cols as f32).max(200.0);
        for (i, acc) in others.iter().enumerate() {
            let r = i / cols;
            let c = i % cols;
            let cx = scroll_area.x + c as f32 * (card_w + col_gap);
            let cy = y + r as f32 * (acc_card_h + row_gap);
            let card = Rect::new(cx, cy, card_w, acc_card_h);
            if card.bottom() < scroll_area.y - 40.0 || card.y > scroll_area.bottom() + 40.0 {
                continue;
            }
            let (cdy, ca) = stagger_entrance(now, st.page_stagger_start, (i + 2).min(6));
            let gc = gfx.push_transform_opacity(card, 0.0, cdy, 1.0, 1.0, card.x, card.y, ca);
            gfx.draw_card(card, 8.0, pal, true, 1.0);

            let cav = Rect::new(card.x + 14.0, card.y + (card.h - 40.0) * 0.5, 40.0, 40.0);
            draw_avatar(gfx, st, pal, cav, &acc.avatar_url, 1.0);

            let rem_r = Rect::new(card.right() - 12.0 - 32.0, card.y + (card.h - 32.0) * 0.5, 32.0, 32.0);
            draw_button(
                gfx,
                hits,
                pal,
                rem_r,
                "",
                Some('\u{E74D}'),
                BtnStyle::Subtle,
                true,
                st.hover_action.as_ref(),
                st.pressed_action.as_ref(),
                Action::AccountRemove(acc.id.clone()),
                4.0,
            );

            let sw_lbl = i18n::get("Account.Switch");
            let sw_w = (gfx.measure_text(sw_lbl, FontKind::Body, None, 110.0, false).0 + 24.0).max(66.0);
            let sw_r = Rect::new(rem_r.x - 6.0 - sw_w, card.y + (card.h - 32.0) * 0.5, sw_w, 32.0);
            draw_button(
                gfx,
                hits,
                pal,
                sw_r,
                sw_lbl,
                None,
                BtnStyle::Accent,
                true,
                st.hover_action.as_ref(),
                st.pressed_action.as_ref(),
                Action::AccountSwitch(acc.id.clone()),
                4.0,
            );

            let cname = if acc.nickname.is_empty() {
                i18n::get("Account.NameNotSet").to_string()
            } else {
                acc.nickname.clone()
            };
            let clvl = if acc.level.is_empty() {
                i18n::get("Account.MembershipUnknown").to_string()
            } else {
                i18n::fmt("Account.Membership", &[&acc.level])
            };
            let tw = (sw_r.x - (cav.right() + 12.0) - 10.0).max(40.0);
            gfx.draw_text(
                &cname,
                Rect::new(cav.right() + 12.0, card.y + 15.0, tw, 22.0),
                FontKind::BodyStrong,
                None,
                pal.text_primary,
                TextAlign::Left,
                VAlign::Center,
                false,
                true,
            );
            gfx.draw_text(
                &clvl,
                Rect::new(cav.right() + 12.0, card.y + 39.0, tw, 18.0),
                FontKind::Caption,
                None,
                pal.text_secondary,
                TextAlign::Left,
                VAlign::Center,
                false,
                true,
            );
            gfx.pop_transform_opacity(gc);
        }
        let rows = (others.len() + cols - 1) / cols;
        y += rows as f32 * acc_card_h + (rows.saturating_sub(1)) as f32 * row_gap;
    } else {
        let invite = Rect::new(scroll_area.x, y, scroll_area.w, 88.0);
        let gi = gfx.push_transform_opacity(invite, 0.0, dy1, 1.0, 1.0, invite.x, invite.y, a1);
        gfx.draw_card(invite, 8.0, pal, true, 1.0);

        let icon_r = Rect::new(invite.x + 20.0, invite.y + 24.0, 40.0, 40.0);
        gfx.fill_circle(icon_r.cx(), icon_r.cy(), 20.0, pal.card_bg_secondary);
        gfx.stroke_round(icon_r, 20.0, 1.0, pal.card_border);
        gfx.draw_glyph('\u{E716}', icon_r, 17.0, pal.text_secondary);

        let add_lbl = i18n::get("Account.AddAccount");
        let add_w = (gfx.measure_text(add_lbl, FontKind::Body, None, 160.0, false).0 + 44.0).max(112.0);
        let add_r = Rect::new(invite.right() - 20.0 - add_w, invite.y + (invite.h - 32.0) * 0.5, add_w, 32.0);
        draw_button(
            gfx,
            hits,
            pal,
            add_r,
            add_lbl,
            Some('\u{E710}'),
            BtnStyle::Standard,
            true,
            st.hover_action.as_ref(),
            st.pressed_action.as_ref(),
            Action::AccountsAddToggle,
            4.0,
        );

        let itx = icon_r.right() + 16.0;
        let itw = (add_r.x - itx - 16.0).max(80.0);
        gfx.draw_text(
            i18n::get("Account.MultiAccountTitle"),
            Rect::new(itx, invite.y + 16.0, itw, 22.0),
            FontKind::BodyStrong,
            None,
            pal.text_primary,
            TextAlign::Left,
            VAlign::Center,
            false,
            true,
        );
        gfx.draw_text(
            i18n::get("Account.MultiAccountSubtitle"),
            Rect::new(itx, invite.y + 40.0, itw, 36.0),
            FontKind::Caption,
            None,
            pal.text_secondary,
            TextAlign::Left,
            VAlign::Top,
            true,
            true,
        );
        gfx.pop_transform_opacity(gi);
        y += 88.0;
    }

    // 3. Local Isolation & Privacy Strip
    y += 16.0;
    let footer = Rect::new(scroll_area.x, y, scroll_area.w, footer_h);
    let (dy2, a2) = stagger_entrance(now, st.page_stagger_start, 2);
    let gf = gfx.push_transform_opacity(footer, 0.0, dy2, 1.0, 1.0, footer.x, footer.y, a2);
    gfx.fill_round(footer, 6.0, pal.card_bg_secondary);
    gfx.stroke_round(footer, 6.0, 1.0, pal.card_border);
    gfx.draw_glyph('\u{E83D}', Rect::new(footer.x + 14.0, footer.y, 18.0, footer.h), 15.0, pal.accent_text);
    gfx.draw_text(
        i18n::get("Account.PrivacyFooter"),
        Rect::new(footer.x + 38.0, footer.y, (footer.w - 52.0).max(60.0), footer.h),
        FontKind::Caption,
        None,
        pal.text_secondary,
        TextAlign::Left,
        VAlign::Center,
        false,
        true,
    );
    gfx.pop_transform_opacity(gf);

    gfx.pop_clip();
}
