use super::*;

pub(super) fn paint_hero(app: &mut ShellApp, ui: &mut Ui, x: f32, y: f32, inner_w: f32) {
    let painter = ui.painter().clone();
    let palette = app.tokens.palette;
    let cy = y + HERO_H / 2.0;
    let powered = app.bt_powered;
    let count = app.bt_connected_count;
    let icon_name = icons::bluetooth_icon(powered, count > 0);
    icon(
        app,
        &painter,
        icon_name,
        pos2(x + ICON_HEADER / 2.0, cy),
        ICON_HEADER,
        if powered {
            palette.primary
        } else {
            palette.muted
        },
    );
    let title_font = text(FONT_HEADING);
    let sub_font = text_medium(FONT_DETAIL);
    let title_h = painter
        .layout_no_wrap("Ag".to_string(), title_font.clone(), palette.text)
        .size()
        .y;
    let sub_h = painter
        .layout_no_wrap("Ag".to_string(), sub_font.clone(), palette.muted)
        .size()
        .y;
    let label_x = x + ICON_HEADER + SPACE_SM;
    let ty = y + (HERO_H - title_h - sub_h) / 2.0;
    text_left(
        &painter,
        label_x,
        ty + title_h / 2.0,
        "Bluetooth",
        &title_font,
        palette.text,
    );
    let subtitle = if !app.bt_available {
        "no adapter".to_string()
    } else if !powered {
        "turned off".to_string()
    } else if count == 1 {
        "1 connected".to_string()
    } else if count > 1 {
        format!("{count} connected")
    } else {
        "on".to_string()
    };
    text_left(
        &painter,
        label_x,
        ty + title_h + sub_h / 2.0,
        &subtitle,
        &sub_font,
        palette.muted,
    );

    if app.bt_available {
        let action_icon = if powered {
            icons::BLUETOOTH_OFF
        } else {
            icons::BLUETOOTH
        };
        let busy = app.in_flight_exec.contains(&ExecArea::BluetoothPanel);
        let rect = Rect::from_center_size(pos2(x + inner_w - 10.0, cy), vec2(24.0, 24.0));
        let resp = ui
            .interact(rect, Id::unique("bt-power-action"), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let color = if busy {
            palette.muted
        } else if resp.hovered() {
            palette.primary
        } else {
            palette.text
        };
        icon(
            app,
            &painter,
            action_icon,
            rect.center(),
            ICON_ACTION,
            color,
        );
        if resp.clicked() && !busy {
            let arg = if powered { "off" } else { "on" };
            app.request_exec(
                ExecTag::BluetoothPower,
                "bluetooth-power",
                &[arg.to_string()],
            );
        }
    }
}
