use super::*;

pub(super) fn paint_scroll_list(
    app: &mut ShellApp,
    ui: &mut Ui,
    rect: Rect,
    known: &[Proj],
    discovered: &[Proj],
    header_h: f32,
    row_h: &dyn Fn(&Proj) -> f32,
) {
    let painter = ui.painter().clone();
    let palette = app.tokens.palette;
    let content_h = (if known.is_empty() { 0.0 } else { header_h })
        + known.iter().map(row_h).sum::<f32>()
        + (if discovered.is_empty() { 0.0 } else { header_h })
        + discovered.iter().map(row_h).sum::<f32>();
    let overflow = content_h > rect.height();
    let gutter = if overflow { 10.0 } else { 0.0 };
    let max_scroll = (content_h - rect.height()).max(0.0);
    app.scroll_bt = app.scroll_bt.clamp(0.0, max_scroll);

    let _resp = ui.interact(rect, Id::unique("bt-list"), Sense::click());
    let pointer_in = ui
        .input(|input| input.pointer.latest_pos())
        .is_some_and(|pos| rect.contains(pos));
    if pointer_in {
        let wheel = ui.input(|input| input.smooth_scroll_delta.y);
        if wheel != 0.0 {
            app.scroll_bt = (app.scroll_bt - wheel).clamp(0.0, max_scroll);
        }
    }

    let clip = painter.with_clip_rect(rect);
    let row_w = (rect.width() - gutter).max(0.0);
    let mut y = rect.min.y - app.scroll_bt;
    let paint_section =
        |app: &mut ShellApp, ui: &mut Ui, y: &mut f32, header: Option<&str>, rows: &[Proj]| {
            if let Some(header) = header {
                if Rect::from_min_size(pos2(rect.min.x, *y), vec2(row_w, header_h)).intersects(rect)
                {
                    section_label(
                        &clip,
                        rect.min.x,
                        *y + header_h / 2.0,
                        header,
                        palette.muted,
                    );
                }
                *y += header_h;
            }
            for p in rows {
                let h = row_h(p);
                let row_rect = Rect::from_min_size(pos2(rect.min.x, *y), vec2(row_w, h));
                if row_rect.intersects(rect) {
                    paint_row(app, ui, row_rect, p);
                }
                *y += h;
            }
        };
    if !known.is_empty() {
        paint_section(app, ui, &mut y, Some("PAIRED"), known);
    }
    if !discovered.is_empty() {
        paint_section(app, ui, &mut y, Some("AVAILABLE"), discovered);
    }

    if overflow {
        let thumb_h = (rect.height() * rect.height() / content_h).clamp(24.0, rect.height());
        let thumb_y = rect.min.y + (app.scroll_bt / content_h) * rect.height();
        crate::shapes::fill_rect(
            &painter,
            Rect::from_min_size(pos2(rect.max.x - 2.0, thumb_y), vec2(2.0, thumb_h)),
            palette.text,
        );
    }
}

pub(super) fn paint_row(app: &mut ShellApp, ui: &mut Ui, rect: Rect, proj: &Proj) {
    let painter = ui.painter().clone();
    let palette = app.tokens.palette;
    let cy = rect.center().y;
    let resp = ui
        .interact(
            rect,
            Id::unique(("bt-row", proj.address.as_str())),
            Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let hovered = resp.hovered();
    let main_color = if proj.connected || hovered {
        palette.primary
    } else {
        palette.text
    };
    let glyph = icons::bluetooth_device_icon(&proj.icon_name, proj.connected);
    icon(
        app,
        &painter,
        glyph,
        pos2(rect.min.x + crate::theme::ICON_DEVICE / 2.0, cy),
        crate::theme::ICON_DEVICE,
        main_color,
    );

    let forget_resp = if proj.known {
        let frect = Rect::from_center_size(
            pos2(rect.max.x - SPACE_SM - ICON_ACTION / 2.0, cy),
            vec2(24.0, 24.0),
        );
        let r = ui
            .interact(
                frect,
                Id::unique(("bt-forget", proj.address.as_str())),
                Sense::click(),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let color = if r.hovered() {
            palette.primary
        } else {
            palette.muted
        };
        icon(
            app,
            &painter,
            icons::FORGET,
            frect.center(),
            ICON_ACTION,
            color,
        );
        Some(r)
    } else {
        None
    };

    let label_x = rect.min.x + crate::theme::ICON_DEVICE + SPACE_SM;
    let label_end = forget_resp
        .as_ref()
        .map_or(rect.max.x - SPACE_SM, |r| r.rect.min.x - SPACE_XS);
    let avail = (label_end - label_x).max(0.0);
    let title_font = text(FONT_BODY);
    let title_h = painter
        .layout_no_wrap("Ag".to_string(), title_font.clone(), palette.text)
        .size()
        .y;
    let label = crate::shapes::elide_right(&painter, &proj.name, &title_font, avail);
    let second_line = proj
        .pending
        .map(|status| status.label().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            if proj.detail.is_empty() {
                None
            } else {
                Some(proj.detail.clone())
            }
        });
    let two_line = second_line.is_some();
    let sub_font = text_medium(FONT_DETAIL);
    let sub_h = painter
        .layout_no_wrap("Ag".to_string(), sub_font.clone(), palette.muted)
        .size()
        .y;
    let lines_h = if two_line { title_h + sub_h } else { title_h };
    let ty = rect.min.y + (rect.height() - lines_h) / 2.0;
    text_left(
        &painter,
        label_x,
        ty + title_h / 2.0,
        &label,
        &title_font,
        main_color,
    );
    if let Some(second) = &second_line {
        text_left(
            &painter,
            label_x,
            ty + title_h + sub_h / 2.0,
            &crate::shapes::elide_right(&painter, second, &sub_font, avail),
            &sub_font,
            palette.muted,
        );
    }

    if forget_resp.as_ref().is_some_and(|r| r.clicked()) {
        app.bt_pending.insert(
            proj.address.clone(),
            (BtPending::Forgetting, Instant::now()),
        );
        app.request_exec(
            ExecTag::BluetoothDevice {
                action: "forget".to_string(),
                address: proj.address.clone(),
            },
            "bluetooth-device",
            &["forget".to_string(), proj.address.clone()],
        );
        return;
    }
    if resp.clicked() {
        let (action, pending) = if proj.connected {
            ("disconnect", BtPending::Disconnecting)
        } else if proj.known {
            ("connect", BtPending::Connecting)
        } else {
            ("pair", BtPending::Connecting)
        };
        app.bt_pending
            .insert(proj.address.clone(), (pending, Instant::now()));
        app.request_exec(
            ExecTag::BluetoothDevice {
                action: action.to_string(),
                address: proj.address.clone(),
            },
            "bluetooth-device",
            &[action.to_string(), proj.address.clone()],
        );
    }
}
