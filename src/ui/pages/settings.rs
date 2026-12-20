use crate::core::{i18n, settings, stores::{self, ProxyStrategy}};
use crate::ui::anim::stagger_entrance;
use crate::ui::gfx::{FontKind, Gfx, Rect, TextAlign, VAlign};
use crate::ui::state::{Action, AppState, ComboKind, HitRegistry, SettingToggleKind, ToggleId};
use crate::ui::theme::ThemePalette;
use crate::ui::widgets::{draw_button, draw_settings_card_frame, draw_toggle_switch, BtnStyle};
use std::time::Instant;

const CARD_H: f32 = 68.0;
const CARD_GAP: f32 = 4.0;
const SECTION_GAP: f32 = 36.0;
const HEADING_H: f32 = 22.0;
const HEADING_GAP: f32 = 8.0;

pub fn draw(gfx: &mut Gfx, st: &mut AppState, hits: &mut HitRegistry, pal: &ThemePalette, area: Rect, now: Instant) {
    let pad = 36.0;
    let x = area.x + pad;
    let w = (area.w - pad * 2.0).max(240.0);

    let cfg = settings::get();
    let proxy_cfg = stores::get_proxy_config();
    let sec = |n: usize| HEADING_H + HEADING_GAP + n as f32 * CARD_H + n.saturating_sub(1) as f32 * CARD_GAP;
    let total_h = (38.0 + 24.0)
        + sec(4) + SECTION_GAP
        + sec(3) + SECTION_GAP
        + sec(2) + SECTION_GAP
        + sec(3) + SECTION_GAP
        + sec(3) + 12.0;

    st.settings_scroll_max = (total_h - (area.h - pad * 2.0)).max(0.0);
    st.settings_scroll = st.settings_scroll.clamp(0.0, st.settings_scroll_max);

    gfx.push_clip(area);
    let mut y = area.y + pad - st.settings_scroll;

    gfx.draw_text(
        i18n::get("SettingsTitle.Text"),
        Rect::new(x, y, w, 38.0),
        FontKind::Title,
        None,
        pal.text_primary,
        TextAlign::Left,
        VAlign::Center,
        false,
        true,
    );
    y += 38.0 + 24.0;

    let mut step = 0usize;
    let stagger_start = st.page_stagger_start;

    // 1. Appearance
    draw_heading(gfx, pal, x, y, w, i18n::get("AppearanceHeading.Text"), now, stagger_start, &mut step);
    y += HEADING_H + HEADING_GAP;

    let theme_lbl = match cfg.theme.as_str() {
        "Light" => i18n::get("ThemeLight.Content"),
        "Dark" => i18n::get("ThemeDark.Content"),
        _ => i18n::get("ThemeSystem.Content"),
    };
    draw_combo_card(gfx, st, hits, pal, x, y, w, '\u{E790}', i18n::get("ThemeSetting.Header"), i18n::get("ThemeSetting.Description"), theme_lbl, ComboKind::Theme, now, &mut step);
    y += CARD_H + CARD_GAP;

    let lang_lbl = if cfg.language == "en-US" {
        i18n::get("LanguageEnglish.Content")
    } else {
        i18n::get("LanguageChinese.Content")
    };
    draw_combo_card(gfx, st, hits, pal, x, y, w, '\u{E774}', i18n::get("LanguageSetting.Header"), i18n::get("LanguageSetting.Description"), lang_lbl, ComboKind::Language, now, &mut step);
    y += CARD_H + CARD_GAP;

    draw_toggle_card(gfx, st, hits, pal, x, y, w, '\u{E9D9}', i18n::get("ChartAnimationCard.Header"), i18n::get("ChartAnimationCard.Description"), cfg.chart_animation, SettingToggleKind::ChartAnimation, now, &mut step);
    y += CARD_H + CARD_GAP;

    draw_toggle_card(gfx, st, hits, pal, x, y, w, '\u{E91C}', i18n::get("BadgeNotificationCard.Header"), i18n::get("BadgeNotificationCard.Description"), cfg.badge_notification_enabled, SettingToggleKind::BadgeNotification, now, &mut step);
    y += CARD_H + SECTION_GAP;

    // 2. History
    draw_heading(gfx, pal, x, y, w, i18n::get("HistoryHeading.Text"), now, stagger_start, &mut step);
    y += HEADING_H + HEADING_GAP;
    draw_toggle_card(gfx, st, hits, pal, x, y, w, '\u{E81C}', i18n::get("HistoryToggleCard.Header"), i18n::get("HistoryToggleCard.Description"), cfg.record_history, SettingToggleKind::RecordHistory, now, &mut step);
    y += CARD_H + CARD_GAP;
    draw_btn_card(gfx, st, hits, pal, x, y, w, '\u{EA99}', i18n::get("ClearHistoryCard.Header"), i18n::get("ClearHistoryCard.Description"), i18n::get("ClearHistoryButton.Content"), Action::SettingClearHistory, now, &mut step);
    y += CARD_H + CARD_GAP;
    draw_btn_card(gfx, st, hits, pal, x, y, w, '\u{EDE1}', i18n::get("ExportHistoryCard.Header"), i18n::get("ExportHistoryCard.Description"), i18n::get("ExportHistoryButton.Content"), Action::SettingExportHistory, now, &mut step);
    y += CARD_H + SECTION_GAP;

    // 3. Security
    draw_heading(gfx, pal, x, y, w, i18n::get("SecurityHeading.Text"), now, stagger_start, &mut step);
    y += HEADING_H + HEADING_GAP;
    draw_toggle_card(gfx, st, hits, pal, x, y, w, '\u{E72E}', i18n::get("CookieEncryptionCard.Header"), i18n::get("CookieEncryptionCard.Description"), cfg.encrypt_cookies, SettingToggleKind::EncryptCookies, now, &mut step);
    y += CARD_H + CARD_GAP;
    draw_toggle_card(gfx, st, hits, pal, x, y, w, '\u{E8A7}', i18n::get("CloseToTrayCard.Header"), i18n::get("CloseToTrayCard.Description"), cfg.close_to_tray, SettingToggleKind::CloseToTray, now, &mut step);
    y += CARD_H + SECTION_GAP;

    // 4. Network
    draw_heading(gfx, pal, x, y, w, i18n::get("NetworkHeading.Text"), now, stagger_start, &mut step);
    y += HEADING_H + HEADING_GAP;
    draw_toggle_card(gfx, st, hits, pal, x, y, w, '\u{E968}', i18n::get("ProxyPoolCard.Header"), i18n::get("ProxyPoolCard.Description"), proxy_cfg.enabled, SettingToggleKind::ProxyEnabled, now, &mut step);
    y += CARD_H + CARD_GAP;
    let strat_lbl = match proxy_cfg.strategy {
        ProxyStrategy::RoundRobin => i18n::get("ProxyStrategy.RoundRobin"),
        ProxyStrategy::Random => i18n::get("ProxyStrategy.Random"),
        ProxyStrategy::Failover => i18n::get("ProxyStrategy.Failover"),
    };
    draw_combo_card(gfx, st, hits, pal, x, y, w, '\u{E8AB}', i18n::get("ProxyStrategyCard.Header"), i18n::get("ProxyStrategyCard.Description"), strat_lbl, ComboKind::ProxyStrategy, now, &mut step);
    y += CARD_H + CARD_GAP;
    let nodes_desc = if proxy_cfg.nodes.is_empty() {
        i18n::get("ProxyNodesCard.EmptyDescription").to_string()
    } else {
        i18n::fmt("ProxyNodesCard.CountDescription", &[&proxy_cfg.nodes.len().to_string()])
    };
    draw_btn_card(gfx, st, hits, pal, x, y, w, '\u{E774}', i18n::get("ProxyNodesCard.Header"), &nodes_desc, i18n::get("ProxyNodesButton.Content"), Action::SettingManageProxies, now, &mut step);
    y += CARD_H + SECTION_GAP;

    // 5. About
    draw_heading(gfx, pal, x, y, w, i18n::get("AboutHeading.Text"), now, stagger_start, &mut step);
    y += HEADING_H + HEADING_GAP;
    draw_btn_card(gfx, st, hits, pal, x, y, w, '\u{E72E}', i18n::get("PrivacyCard.Header"), i18n::get("PrivacyCard.Description"), i18n::get("PrivacyButton.Content"), Action::SettingOpenPrivacy, now, &mut step);
    y += CARD_H + CARD_GAP;
    draw_btn_card(gfx, st, hits, pal, x, y, w, '\u{E774}', i18n::get("RepositoryCard.Header"), i18n::get("RepositoryCard.Description"), i18n::get("RepositoryButton.Content"), Action::SettingOpenRepo, now, &mut step);
    y += CARD_H + CARD_GAP;
    draw_btn_card(gfx, st, hits, pal, x, y, w, '\u{E8B7}', i18n::get("LogsCard.Header"), i18n::get("LogsCard.Description"), i18n::get("LogsButton.Content"), Action::SettingOpenLogs, now, &mut step);

    gfx.pop_clip();
}

#[allow(clippy::too_many_arguments)]
fn draw_heading(
    gfx: &mut Gfx,
    pal: &ThemePalette,
    x: f32,
    y: f32,
    w: f32,
    text: &str,
    now: Instant,
    stagger_start: Instant,
    step: &mut usize,
) {
    let r = Rect::new(x, y, w, HEADING_H);
    let (dy, a) = stagger_entrance(now, stagger_start, *step);
    *step += 1;
    let g = gfx.push_transform_opacity(r, 0.0, dy, 1.0, 1.0, r.x, r.y, a);
    gfx.draw_text(
        text,
        r,
        FontKind::BodyStrong,
        None,
        pal.text_primary,
        TextAlign::Left,
        VAlign::Center,
        false,
        false,
    );
    gfx.pop_transform_opacity(g);
}

#[allow(clippy::too_many_arguments)]
fn draw_toggle_card(
    gfx: &mut Gfx,
    st: &mut AppState,
    hits: &mut HitRegistry,
    pal: &ThemePalette,
    x: f32,
    y: f32,
    w: f32,
    icon: char,
    title: &str,
    desc: &str,
    on: bool,
    kind: SettingToggleKind,
    now: Instant,
    step: &mut usize,
) {
    let r = Rect::new(x, y, w, CARD_H);
    let (dy, a) = stagger_entrance(now, st.page_stagger_start, *step);
    *step += 1;
    let g = gfx.push_transform_opacity(r, 0.0, dy, 1.0, 1.0, r.x, r.y, a);
    draw_settings_card_frame(gfx, hits, pal, r, icon, title, desc, 120.0, None, st.hover_action.as_ref(), false);
    let act = Action::SettingToggle(kind);
    let is_hov = st.hover_action.as_ref() == Some(&act);
    let (pos, ht) = st.toggle_anim_values(ToggleId::Setting(kind), on, is_hov, now);
    let lbl_key = match kind {
        SettingToggleKind::ChartAnimation => {
            if on { "ChartAnimation.OnContent" } else { "ChartAnimation.OffContent" }
        }
        SettingToggleKind::BadgeNotification => {
            if on { "BadgeNotification.OnContent" } else { "BadgeNotification.OffContent" }
        }
        SettingToggleKind::RecordHistory => {
            if on { "HistoryToggle.OnContent" } else { "HistoryToggle.OffContent" }
        }
        SettingToggleKind::EncryptCookies => {
            if on { "CookieEncryption.OnContent" } else { "CookieEncryption.OffContent" }
        }
        SettingToggleKind::CloseToTray => {
            if on { "CloseToTray.OnContent" } else { "CloseToTray.OffContent" }
        }
        SettingToggleKind::ProxyEnabled => {
            if on { "ProxyPool.OnContent" } else { "ProxyPool.OffContent" }
        }
    };
    draw_toggle_switch(
        gfx,
        hits,
        pal,
        Rect::new(r.right() - 124.0, r.y + (CARD_H - 32.0) * 0.5, 108.0, 32.0),
        pos,
        ht,
        i18n::get(lbl_key),
        st.pressed_action.as_ref(),
        act,
    );
    gfx.pop_transform_opacity(g);
}

#[allow(clippy::too_many_arguments)]
fn draw_btn_card(
    gfx: &mut Gfx,
    st: &AppState,
    hits: &mut HitRegistry,
    pal: &ThemePalette,
    x: f32,
    y: f32,
    w: f32,
    icon: char,
    title: &str,
    desc: &str,
    btn_lbl: &str,
    action: Action,
    now: Instant,
    step: &mut usize,
) {
    let r = Rect::new(x, y, w, CARD_H);
    let (dy, a) = stagger_entrance(now, st.page_stagger_start, *step);
    *step += 1;
    let g = gfx.push_transform_opacity(r, 0.0, dy, 1.0, 1.0, r.x, r.y, a);
    draw_settings_card_frame(gfx, hits, pal, r, icon, title, desc, 120.0, None, st.hover_action.as_ref(), false);
    let bw = (gfx.measure_text(btn_lbl, FontKind::Body, None, 130.0, false).0 + 24.0).max(100.0);
    draw_button(
        gfx,
        hits,
        pal,
        Rect::new(r.right() - 16.0 - bw, r.y + (CARD_H - 32.0) * 0.5, bw, 32.0),
        btn_lbl,
        None,
        BtnStyle::Standard,
        true,
        st.hover_action.as_ref(),
        st.pressed_action.as_ref(),
        action,
        4.0,
    );
    gfx.pop_transform_opacity(g);
}

#[allow(clippy::too_many_arguments)]
fn draw_combo_card(
    gfx: &mut Gfx,
    st: &mut AppState,
    hits: &mut HitRegistry,
    pal: &ThemePalette,
    x: f32,
    y: f32,
    w: f32,
    icon: char,
    title: &str,
    desc: &str,
    val: &str,
    kind: ComboKind,
    now: Instant,
    step: &mut usize,
) {
    let r = Rect::new(x, y, w, CARD_H);
    let (dy, a) = stagger_entrance(now, st.page_stagger_start, *step);
    *step += 1;
    let g = gfx.push_transform_opacity(r, 0.0, dy, 1.0, 1.0, r.x, r.y, a);
    draw_settings_card_frame(gfx, hits, pal, r, icon, title, desc, 200.0, None, st.hover_action.as_ref(), false);
    let cr = Rect::new(r.right() - 206.0, r.y + (CARD_H - 32.0) * 0.5, 190.0, 32.0);
    let act = Action::OpenCombo(kind);
    let is_open = st.combo_popup.open == Some(kind);
    let is_prs = st.pressed_action.as_ref() == Some(&act);
    let ht = hits.hover_factor(st.hover_action.as_ref(), &act);
    let bg = if is_prs || is_open {
        pal.control_pressed
    } else {
        crate::ui::theme::lerp_color(pal.control_bg, pal.control_hover, ht)
    };
    gfx.fill_round(cr.inset(0.5), 3.5, bg);
    if is_prs || is_open {
        gfx.stroke_round(cr, 4.0, 1.0, pal.control_border);
    } else {
        gfx.stroke_control_elevation(cr, 4.0, pal);
    }
    gfx.draw_text(
        val,
        Rect::new(cr.x + 11.0, cr.y, cr.w - 32.0, cr.h),
        FontKind::Body,
        Some(14.0),
        if is_prs { pal.text_secondary } else { pal.text_primary },
        TextAlign::Left,
        VAlign::Center,
        false,
        true,
    );
    let chev_dy = if is_prs { 1.0 } else { 0.0 };
    gfx.draw_glyph(
        '\u{E70D}',
        Rect::new(cr.right() - 24.0, cr.y + chev_dy, 14.0, cr.h),
        10.0,
        if is_prs { pal.text_tertiary } else { pal.text_secondary },
    );
    hits.push(cr, act);
    if st.combo_popup.open == Some(kind) {
        st.combo_popup.anchor = cr;
    }
    gfx.pop_transform_opacity(g);
}
