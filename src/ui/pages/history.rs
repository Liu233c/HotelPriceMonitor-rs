use crate::core::i18n;
use crate::ui::anim::stagger_entrance;
use crate::ui::gfx::{FontKind, Gfx, Rect, TextAlign, VAlign};
use crate::ui::state::{format_compact_num, Action, AppState, HitRegistry};
use crate::ui::theme::{with_alpha, ThemePalette};
use crate::ui::widgets::{draw_badge, draw_button, BtnStyle};
use chrono::Local;
use std::time::Instant;

pub fn draw(gfx: &mut Gfx, st: &mut AppState, hits: &mut HitRegistry, pal: &ThemePalette, area: Rect, now: Instant) {
    let pad = 36.0;
    let content = Rect::new(
        area.x + pad,
        area.y + pad,
        (area.w - pad * 2.0).max(240.0),
        (area.h - pad * 2.0).max(200.0),
    );

    gfx.draw_text(
        i18n::get("HistoryTitle.Text"),
        Rect::new(content.x, content.y, content.w - 140.0, 38.0),
        FontKind::Title,
        None,
        pal.text_primary,
        TextAlign::Left,
        VAlign::Center,
        false,
        true,
    );

    let clr_lbl = i18n::get("History.ClearButton");
    let cw = (gfx.measure_text(clr_lbl, FontKind::Body, None, 150.0, false).0 + 28.0).max(88.0);
    draw_button(
        gfx,
        hits,
        pal,
        Rect::new(content.right() - cw, content.y + 3.0, cw, 32.0),
        clr_lbl,
        None,
        BtnStyle::Standard,
        !st.price_drops.is_empty(),
        st.hover_action.as_ref(),
        st.pressed_action.as_ref(),
        Action::HistoryClear,
        4.0,
    );

    let card = Rect::new(content.x, content.y + 54.0, content.w, (content.h - 54.0).max(120.0));
    let (dy, alpha) = stagger_entrance(now, st.page_stagger_start, 0);
    let card_guard = gfx.push_transform_opacity(card, 0.0, dy, 1.0, 1.0, card.x, card.y, alpha);
    gfx.draw_card(card, 8.0, pal, true, 1.0);

    if st.price_drops.is_empty() {
        let cy = card.y + card.h * 0.5;
        gfx.draw_glyph('\u{E81C}', Rect::new(card.x, cy - 52.0, card.w, 50.0), 46.0, pal.text_secondary);
        gfx.draw_text(
            i18n::get("History.EmptyDrops"),
            Rect::new(card.x + 24.0, cy + 6.0, card.w - 48.0, 28.0),
            FontKind::Body,
            None,
            pal.text_secondary,
            TextAlign::Center,
            VAlign::Center,
            true,
            false,
        );
        gfx.pop_transform_opacity(card_guard);
        return;
    }

    // Table header (rounded top corners matching outer 8px card so subtle_hover doesn't poke past card corners)
    let hdr = Rect::new(card.x + 1.0, card.y + 1.0, card.w - 2.0, 44.0);
    gfx.fill_round_corners(hdr, 7.0, 7.0, 0.0, 0.0, pal.subtle_hover);
    gfx.draw_line((hdr.x, hdr.bottom()), (hdr.right(), hdr.bottom()), 1.0, pal.card_border, false);

    let c_status = 100.0f32;
    let c_drop = 120.0f32;
    let c_new = 96.0f32;
    let c_old = 96.0f32;
    let gap = 16.0f32;
    let inner_l = hdr.x + 20.0;
    let inner_r = hdr.right() - 20.0;
    let x_status = inner_r - c_status;
    let x_drop = x_status - gap - c_drop;
    let x_new = x_drop - gap - c_new;
    let x_old = x_new - gap - c_old;
    let w_item = (x_old - gap - inner_l).max(80.0);

    gfx.draw_text(i18n::get("HistoryItem.Header"), Rect::new(inner_l, hdr.y, w_item, hdr.h), FontKind::CaptionStrong, None, pal.text_secondary, TextAlign::Left, VAlign::Center, false, true);
    gfx.draw_text(i18n::get("HistoryOldPrice.Header"), Rect::new(x_old, hdr.y, c_old, hdr.h), FontKind::CaptionStrong, None, pal.text_secondary, TextAlign::Right, VAlign::Center, false, false);
    gfx.draw_text(i18n::get("HistoryNewPrice.Header"), Rect::new(x_new, hdr.y, c_new, hdr.h), FontKind::CaptionStrong, None, pal.text_secondary, TextAlign::Right, VAlign::Center, false, false);
    gfx.draw_text(i18n::get("HistoryDrop.Header"), Rect::new(x_drop, hdr.y, c_drop, hdr.h), FontKind::CaptionStrong, None, pal.text_secondary, TextAlign::Right, VAlign::Center, false, false);
    gfx.draw_text(i18n::get("HistoryStatus.Header"), Rect::new(x_status, hdr.y, c_status, hdr.h), FontKind::CaptionStrong, None, pal.text_secondary, TextAlign::Left, VAlign::Center, false, false);

    let list_rect = Rect::new(card.x + 1.0, hdr.bottom(), card.w - 2.0, (card.bottom() - hdr.bottom() - 1.0).max(20.0));
    let row_h = 64.0f32;
    let total_h = st.price_drops.len() as f32 * row_h;
    st.history_scroll_max = (total_h - list_rect.h).max(0.0);
    st.history_scroll = st.history_scroll.clamp(0.0, st.history_scroll_max);

    gfx.push_clip(list_rect);
    let mut y = list_rect.y - st.history_scroll;
    for rec in st.price_drops.iter().rev() {
        if y + row_h < list_rect.y {
            y += row_h;
            continue;
        }
        if y > list_rect.bottom() {
            break;
        }
        let hotel_disp = if rec.hotel_name.is_empty() {
            i18n::fmt("Push.AlertHotelFallback", &[&rec.hotel_id])
        } else {
            rec.hotel_name.clone()
        };
        let dt_str = rec.timestamp.with_timezone(&Local).format("%m-%d %H:%M").to_string();
        let sub = if !rec.check_in.is_empty() && !rec.check_out.is_empty() {
            format!("{} · {}–{} · {}", rec.room_name, rec.check_in, rec.check_out, dt_str)
        } else {
            format!("{} · {}", rec.room_name, dt_str)
        };
        gfx.draw_text(&hotel_disp, Rect::new(inner_l, y + 12.0, w_item, 20.0), FontKind::BodyStrong, None, pal.text_primary, TextAlign::Left, VAlign::Center, false, true);
        gfx.draw_text(&sub, Rect::new(inner_l, y + 34.0, w_item, 18.0), FontKind::Caption, None, pal.text_secondary, TextAlign::Left, VAlign::Center, false, true);

        gfx.draw_text(&format!("¥{}", format_compact_num(rec.old_price)), Rect::new(x_old, y, c_old, row_h), FontKind::Body, None, pal.text_primary, TextAlign::Right, VAlign::Center, false, false);
        gfx.draw_text(&format!("¥{}", format_compact_num(rec.new_price)), Rect::new(x_new, y, c_new, row_h), FontKind::Body, None, pal.text_primary, TextAlign::Right, VAlign::Center, false, false);

        let drop_amt = (rec.old_price - rec.new_price).max(0.0);
        let pct = if rec.old_price > 0.0 { drop_amt / rec.old_price * 100.0 } else { 0.0 };
        gfx.draw_text(&format!("-¥{}", format_compact_num(drop_amt)), Rect::new(x_drop, y + 12.0, c_drop, 20.0), FontKind::BodyStrong, None, pal.success_fg, TextAlign::Right, VAlign::Center, false, false);
        gfx.draw_text(&format!("-{pct:.1}%"), Rect::new(x_drop, y + 34.0, c_drop, 18.0), FontKind::Caption, None, pal.text_secondary, TextAlign::Right, VAlign::Center, false, false);

        let st_lbl = i18n::get(if rec.pushed { "History.StatusPushed" } else { "History.StatusNotPushed" });
        let (bg, fg) = if rec.pushed {
            (pal.success_bg, pal.success_fg)
        } else {
            (pal.card_bg_secondary, pal.text_secondary)
        };
        let bw = (gfx.measure_text(st_lbl, FontKind::Caption, None, c_status, false).0 + 18.0).min(c_status);
        draw_badge(gfx, Rect::new(x_status, y + 20.0, bw, 24.0), st_lbl, bg, fg, 12.0);
        gfx.draw_line((list_rect.x, y + row_h), (list_rect.right(), y + row_h), 1.0, with_alpha(pal.card_border, 0.7), false);
        y += row_h;
    }
    gfx.pop_clip();
    gfx.pop_transform_opacity(card_guard);
}
