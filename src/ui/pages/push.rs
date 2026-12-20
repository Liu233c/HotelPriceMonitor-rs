use crate::core::{i18n, settings};
use crate::ui::anim::stagger_entrance;
use crate::ui::gfx::{FontKind, Gfx, Rect, TextAlign, VAlign};
use crate::ui::state::{Action, AppState, ComboKind, HitRegistry, ToggleId};
use crate::ui::text_input::{InputId, NativeEditHost};
use crate::ui::theme::ThemePalette;
use crate::ui::widgets::{
    draw_button, draw_settings_card_frame, draw_text_box, draw_toggle_switch, BtnStyle,
};
use std::path::Path;
use std::time::Instant;

const CARD_H: f32 = 68.0;
const CARD_GAP: f32 = 4.0;
const SECTION_GAP: f32 = 36.0;
const HEADING_H: f32 = 22.0;
const HEADING_GAP: f32 = 8.0;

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
    let w = (area.w - pad * 2.0).max(240.0);

    gfx.draw_text(
        i18n::get("PushTitle.Text"),
        Rect::new(x, area.y + pad, w, 38.0),
        FontKind::Title,
        None,
        pal.text_primary,
        TextAlign::Left,
        VAlign::Center,
        false,
        true,
    );

    let scroll_rect = Rect::new(area.x, area.y + pad + 52.0, area.w, (area.h - pad * 2.0 - 104.0).max(100.0));
    let cfg = settings::get();
    let total_h = (HEADING_H + HEADING_GAP + CARD_H * 2.0 + CARD_GAP)
        + SECTION_GAP
        + (HEADING_H + HEADING_GAP + CARD_H * 4.0 + CARD_GAP * 3.0)
        + 40.0;
    st.push_scroll_max = (total_h - scroll_rect.h).max(0.0);
    st.push_scroll = st.push_scroll.clamp(0.0, st.push_scroll_max);

    gfx.push_clip(scroll_rect);
    let mut y = scroll_rect.y + 10.0 - st.push_scroll;
    let mut step = 0usize;
    let ss = st.page_stagger_start;

    // Local notifications section
    let h1 = Rect::new(x, y, w, HEADING_H);
    let (dy_h1, a_h1) = stagger_entrance(now, ss, step);
    step += 1;
    let gh1 = gfx.push_transform_opacity(h1, 0.0, dy_h1, 1.0, 1.0, h1.x, h1.y, a_h1);
    gfx.draw_text(
        i18n::get("PushLocalHeading.Text"),
        h1,
        FontKind::BodyStrong,
        None,
        pal.text_primary,
        TextAlign::Left,
        VAlign::Center,
        false,
        false,
    );
    gfx.pop_transform_opacity(gh1);
    y += HEADING_H + HEADING_GAP;

    let r1 = Rect::new(x, y, w, CARD_H);
    let (dy_r1, a_r1) = stagger_entrance(now, ss, step);
    step += 1;
    let gr1 = gfx.push_transform_opacity(r1, 0.0, dy_r1, 1.0, 1.0, r1.x, r1.y, a_r1);
    draw_settings_card_frame(
        gfx,
        hits,
        pal,
        r1,
        '\u{EA8F}',
        i18n::get("PushSystemNotification.Header"),
        i18n::get("PushSystemNotification.Description"),
        116.0,
        None,
        st.hover_action.as_ref(),
        false,
    );
    let sys_act = Action::PushToggleSystem;
    let sys_hov = st.hover_action.as_ref() == Some(&sys_act);
    let (sys_pos, sys_ht) = st.toggle_anim_values(ToggleId::PushSystem, cfg.system_notification_enabled, sys_hov, now);
    draw_toggle_switch(
        gfx,
        hits,
        pal,
        Rect::new(r1.right() - 120.0, r1.y + (CARD_H - 32.0) * 0.5, 104.0, 32.0),
        sys_pos,
        sys_ht,
        i18n::get(if cfg.system_notification_enabled {
            "ChartAnimation.OnContent"
        } else {
            "ChartAnimation.OffContent"
        }),
        st.pressed_action.as_ref(),
        sys_act,
    );
    gfx.pop_transform_opacity(gr1);
    y += CARD_H + CARD_GAP;

    let r2 = Rect::new(x, y, w, CARD_H);
    let sound_disp = if cfg.alert_sound_path.is_empty() {
        i18n::get("PushNoSound").to_string()
    } else {
        Path::new(&cfg.alert_sound_path)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(&cfg.alert_sound_path)
            .to_string()
    };
    let (dy_r2, a_r2) = stagger_entrance(now, ss, step);
    step += 1;
    let gr2 = gfx.push_transform_opacity(r2, 0.0, dy_r2, 1.0, 1.0, r2.x, r2.y, a_r2);
    draw_settings_card_frame(
        gfx,
        hits,
        pal,
        r2,
        '\u{E8D6}',
        i18n::get("PushSound.Header"),
        i18n::get("PushSound.Description"),
        300.0,
        None,
        st.hover_action.as_ref(),
        false,
    );
    let pick_lbl = i18n::get("PushSelectFile");
    let reset_lbl = i18n::get("PushResetSound");
    let reset_w = (gfx.measure_text(reset_lbl, FontKind::Body, None, 100.0, false).0 + 24.0).max(64.0);
    let pick_w = (gfx.measure_text(pick_lbl, FontKind::Body, None, 120.0, false).0 + 24.0).max(80.0);
    let cy2 = r2.y + (CARD_H - 32.0) * 0.5;
    draw_button(
        gfx,
        hits,
        pal,
        Rect::new(r2.right() - 16.0 - reset_w, cy2, reset_w, 32.0),
        reset_lbl,
        None,
        BtnStyle::Standard,
        !cfg.alert_sound_path.is_empty(),
        st.hover_action.as_ref(),
        st.pressed_action.as_ref(),
        Action::PushResetSound,
        4.0,
    );
    draw_button(
        gfx,
        hits,
        pal,
        Rect::new(r2.right() - 16.0 - reset_w - 8.0 - pick_w, cy2, pick_w, 32.0),
        pick_lbl,
        None,
        BtnStyle::Standard,
        true,
        st.hover_action.as_ref(),
        st.pressed_action.as_ref(),
        Action::PushPickSound,
        4.0,
    );
    gfx.draw_text(
        &sound_disp,
        Rect::new(r2.right() - 16.0 - reset_w - 8.0 - pick_w - 170.0, cy2, 160.0, 32.0),
        FontKind::Body,
        None,
        pal.text_secondary,
        TextAlign::Right,
        VAlign::Center,
        false,
        true,
    );
    gfx.pop_transform_opacity(gr2);
    y += CARD_H + SECTION_GAP;

    // Gotify section
    let h2 = Rect::new(x, y, w, HEADING_H);
    let (dy_h2, a_h2) = stagger_entrance(now, ss, step);
    step += 1;
    let gh2 = gfx.push_transform_opacity(h2, 0.0, dy_h2, 1.0, 1.0, h2.x, h2.y, a_h2);
    gfx.draw_text(
        i18n::get("PushGotifyHeading.Text"),
        h2,
        FontKind::BodyStrong,
        None,
        pal.text_primary,
        TextAlign::Left,
        VAlign::Center,
        false,
        false,
    );
    gfx.pop_transform_opacity(gh2);
    y += HEADING_H + HEADING_GAP;

    let g1 = Rect::new(x, y, w, CARD_H);
    let (dy_g1, a_g1) = stagger_entrance(now, ss, step);
    step += 1;
    let gg1 = gfx.push_transform_opacity(g1, 0.0, dy_g1, 1.0, 1.0, g1.x, g1.y, a_g1);
    draw_settings_card_frame(
        gfx,
        hits,
        pal,
        g1,
        '\u{EA56}',
        i18n::get("PushGotifyNotification.Header"),
        i18n::get("PushGotifyNotification.Description"),
        116.0,
        None,
        st.hover_action.as_ref(),
        false,
    );
    let got_act = Action::PushToggleGotify;
    let got_hov = st.hover_action.as_ref() == Some(&got_act);
    let (got_pos, got_ht) = st.toggle_anim_values(ToggleId::PushGotify, cfg.gotify_notification_enabled, got_hov, now);
    draw_toggle_switch(
        gfx,
        hits,
        pal,
        Rect::new(g1.right() - 120.0, g1.y + (CARD_H - 32.0) * 0.5, 104.0, 32.0),
        got_pos,
        got_ht,
        i18n::get(if cfg.gotify_notification_enabled {
            "ChartAnimation.OnContent"
        } else {
            "ChartAnimation.OffContent"
        }),
        st.pressed_action.as_ref(),
        got_act,
    );
    gfx.pop_transform_opacity(gg1);
    y += CARD_H + CARD_GAP;

    let g2 = Rect::new(x, y, w, CARD_H);
    let (dy_g2, a_g2) = stagger_entrance(now, ss, step);
    step += 1;
    let gg2 = gfx.push_transform_opacity(g2, 0.0, dy_g2, 1.0, 1.0, g2.x, g2.y, a_g2);
    draw_settings_card_frame(
        gfx,
        hits,
        pal,
        g2,
        '\u{E71B}',
        i18n::get("PushServerUrl.Header"),
        i18n::get("PushServerUrl.Description"),
        300.0,
        None,
        st.hover_action.as_ref(),
        false,
    );
    let url_rect = Rect::new(g2.right() - 296.0, g2.y + (CARD_H - 32.0) * 0.5, 280.0, 32.0);
    let gotify_url = st.gotify_url.clone();
    draw_text_box(
        gfx,
        hits,
        pal,
        edit_host,
        InputId::GotifyUrl,
        url_rect,
        &gotify_url,
        "https://gotify.example.com",
        None,
        Some(Action::ClearInput(InputId::GotifyUrl)),
        None,
        st.hover_action.as_ref(),
    );
    gfx.pop_transform_opacity(gg2);
    y += CARD_H + CARD_GAP;

    let g3 = Rect::new(x, y, w, CARD_H);
    let (dy_g3, a_g3) = stagger_entrance(now, ss, step);
    step += 1;
    let gg3 = gfx.push_transform_opacity(g3, 0.0, dy_g3, 1.0, 1.0, g3.x, g3.y, a_g3);
    draw_settings_card_frame(
        gfx,
        hits,
        pal,
        g3,
        '\u{E8D7}',
        i18n::get("PushToken.Header"),
        i18n::get("PushToken.Description"),
        300.0,
        None,
        st.hover_action.as_ref(),
        false,
    );
    let tok_rect = Rect::new(g3.right() - 296.0, g3.y + (CARD_H - 32.0) * 0.5, 280.0, 32.0);
    let gotify_tok = st.gotify_token.clone();
    let masked = st.gotify_token_masked;
    draw_text_box(
        gfx,
        hits,
        pal,
        edit_host,
        InputId::GotifyToken,
        tok_rect,
        &gotify_tok,
        "A...",
        None,
        None,
        Some((Action::PushToggleTokenPeek, masked)),
        st.hover_action.as_ref(),
    );
    gfx.pop_transform_opacity(gg3);
    y += CARD_H + CARD_GAP;

    let g4 = Rect::new(x, y, w, CARD_H);
    let (dy_g4, a_g4) = stagger_entrance(now, ss, step);
    let gg4 = gfx.push_transform_opacity(g4, 0.0, dy_g4, 1.0, 1.0, g4.x, g4.y, a_g4);
    draw_settings_card_frame(
        gfx,
        hits,
        pal,
        g4,
        '\u{E8D0}',
        i18n::get("PushPriority.Header"),
        i18n::get("PushPriority.Description"),
        120.0,
        None,
        st.hover_action.as_ref(),
        false,
    );
    let prio_rect = Rect::new(g4.right() - 126.0, g4.y + (CARD_H - 32.0) * 0.5, 110.0, 32.0);
    let prio_act = Action::OpenCombo(ComboKind::Priority);
    let p_open = st.combo_popup.open == Some(ComboKind::Priority);
    let p_prs = st.pressed_action.as_ref() == Some(&prio_act);
    let p_ht = hits.hover_factor(st.hover_action.as_ref(), &prio_act);
    let p_bg = if p_prs || p_open {
        pal.control_pressed
    } else {
        crate::ui::theme::lerp_color(pal.control_bg, pal.control_hover, p_ht)
    };
    gfx.fill_round(prio_rect.inset(0.5), 3.5, p_bg);
    if p_prs || p_open {
        gfx.stroke_round(prio_rect, 4.0, 1.0, pal.control_border);
    } else {
        gfx.stroke_control_elevation(prio_rect, 4.0, pal);
    }
    gfx.draw_text(
        &cfg.gotify_priority.to_string(),
        Rect::new(prio_rect.x + 11.0, prio_rect.y, prio_rect.w - 32.0, prio_rect.h),
        FontKind::Body,
        Some(14.0),
        if p_prs { pal.text_secondary } else { pal.text_primary },
        TextAlign::Left,
        VAlign::Center,
        false,
        false,
    );
    let p_chev_dy = if p_prs { 1.0 } else { 0.0 };
    gfx.draw_glyph(
        '\u{E70D}',
        Rect::new(prio_rect.right() - 24.0, prio_rect.y + p_chev_dy, 14.0, prio_rect.h),
        10.0,
        if p_prs { pal.text_tertiary } else { pal.text_secondary },
    );
    hits.push(prio_rect, prio_act);
    if st.combo_popup.open == Some(ComboKind::Priority) {
        st.combo_popup.anchor = prio_rect;
    }
    gfx.pop_transform_opacity(gg4);
    y += CARD_H + 12.0;

    if !st.gotify_status_msg.is_empty() {
        gfx.draw_text(
            &st.gotify_status_msg,
            Rect::new(x + 4.0, y, w - 8.0, 24.0),
            FontKind::Body,
            None,
            if st.gotify_status_is_err {
                pal.danger_fg
            } else {
                pal.success_fg
            },
            TextAlign::Left,
            VAlign::Center,
            false,
            true,
        );
    }

    gfx.pop_clip();

    // Bottom action buttons
    let by = area.bottom() - pad - 32.0;
    let g_lbl = i18n::get("PushTest");
    let l_lbl = i18n::get("PushTestWindows");
    let gw = (gfx.measure_text(g_lbl, FontKind::Body, None, 200.0, false).0 + 28.0).max(120.0);
    let lw = (gfx.measure_text(l_lbl, FontKind::Body, None, 200.0, false).0 + 28.0).max(120.0);
    draw_button(
        gfx,
        hits,
        pal,
        Rect::new(x + w - gw, by, gw, 32.0),
        g_lbl,
        None,
        BtnStyle::Standard,
        !st.gotify_testing,
        st.hover_action.as_ref(),
        st.pressed_action.as_ref(),
        Action::PushTestGotify,
        4.0,
    );
    draw_button(
        gfx,
        hits,
        pal,
        Rect::new(x + w - gw - 8.0 - lw, by, lw, 32.0),
        l_lbl,
        None,
        BtnStyle::Standard,
        true,
        st.hover_action.as_ref(),
        st.pressed_action.as_ref(),
        Action::PushTestLocal,
        4.0,
    );
}
