//! Direct2D presentation. No file access, account operations, windows, or workers.
use super::*;

const LEFT: u32 = DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS;
const CENTER: u32 = DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX;

pub(super) fn label(hdc: Canvas<'_>, font: Font, color: u32, rect: RECT, text: &str) {
    unsafe {
        text_in(hdc, font, color, &rect, text, LEFT);
    }
}

pub(super) fn shown(app: &App, row: &RowView) -> String {
    if app.masked {
        mask_account(&row.label)
    } else {
        row.label.clone()
    }
}

pub(super) fn connection_label(app: &App) -> (&str, u32) {
    if app.connecting {
        ("正在连接 Codex", AMBER)
    } else if app.connection_established {
        ("无感连接已就绪", plan_colors("pro").1)
    } else {
        ("无感连接待就绪", MUTED)
    }
}

pub(super) fn dot(hdc: Canvas<'_>, x: i32, y: i32, color: u32) {
    unsafe {
        round(hdc, &box_rect(x, y, 8, 8), 4, color);
    }
}

/// Curved paths share one artboard, round caps, and consistent optical centers.
pub(super) fn icon(canvas: Canvas<'_>, area: &RECT, kind: &str, color: u32) {
    canvas.icon(area, kind, color);
}

pub(super) fn button(hdc: Canvas<'_>, fonts: &Fonts, rect: &RECT, text: &str, primary: bool) {
    unsafe {
        if primary {
            hdc.gradient_round(rect, 9.0, ACCENT, ACCENT_DEEP);
        } else {
            round(hdc, rect, 9, CARD);
        }
        if !primary {
            round_border(hdc, rect, 9, LINE);
        }
        text_in(
            hdc,
            fonts.body,
            if primary { CARD } else { TEXT },
            rect,
            text,
            CENTER,
        );
    }
}

fn icon_button(canvas: Canvas<'_>, fonts: &Fonts, area: &RECT, kind: &str, title: &str) {
    button(canvas, fonts, area, "", false);
    icon(
        canvas,
        &box_rect(area.left + 14, area.top + 11, 20, 20),
        kind,
        TEXT,
    );
    label(
        canvas,
        fonts.body,
        TEXT,
        box_rect(
            area.left + 44,
            area.top,
            area.right - area.left - 50,
            area.bottom - area.top,
        ),
        title,
    );
}

pub(super) fn cycle_name(minutes: Option<i64>) -> String {
    match minutes {
        Some(minutes) if minutes == 30 * 24 * 60 => "30天额度".into(),
        Some(minutes) if minutes > 0 && minutes % (7 * 24 * 60) == 0 => {
            format!("{}d", minutes / (24 * 60))
        }
        Some(minutes) if minutes > 0 && minutes % (24 * 60) == 0 => {
            format!("{}d", minutes / (24 * 60))
        }
        Some(minutes) if minutes > 0 && minutes % 60 == 0 => {
            format!("{}h", minutes / 60)
        }
        Some(minutes) => format!("{minutes}m"),
        None => "额度".into(),
    }
}

pub(super) fn reset_in(epoch: Option<i64>) -> String {
    let Some(seconds) = epoch.map(|value| value.saturating_sub(now_epoch())) else {
        return "重置时间未知".into();
    };
    if seconds <= 0 {
        return "即将重置".into();
    }
    let seconds = (seconds + 59) / 60 * 60;
    if seconds >= 24 * 60 * 60 {
        format!(
            "{}天{}小时后重置",
            seconds / 86_400,
            seconds % 86_400 / 3_600
        )
    } else {
        format!("{}小时{}分后重置", seconds / 3_600, seconds % 3_600 / 60)
    }
}

pub(super) fn quota_remaining_label(cycle: &str, remaining: Option<u8>) -> String {
    remaining
        .map(|percent| format!("（{cycle}）剩余{percent}%"))
        .unwrap_or_else(|| format!("（{cycle}）剩余—"))
}

pub(super) fn quota_track_rect(area: &RECT, compact: bool) -> RECT {
    box_rect(
        area.left,
        area.top + if compact { 24 } else { 31 },
        area.right - area.left,
        6,
    )
}

fn paint_quota_slot(
    canvas: Canvas<'_>,
    fonts: &Fonts,
    area: RECT,
    row: &RowView,
    cycle: &str,
    remaining: Option<u8>,
    resets_at: Option<i64>,
    compact: bool,
) {
    let color = quota_color(row, remaining);
    if compact {
        let line = box_rect(area.left, area.top, area.right - area.left, 20);
        let percent = remaining
            .map(|value| format!("{value}%"))
            .unwrap_or_else(|| "—".into());
        let remaining_text = if cycle == "30天额度" {
            format!("{cycle}  剩余{percent}")
        } else {
            format!("({cycle}){percent}")
        };
        canvas.text(fonts.caption, color, &line, &remaining_text, LEFT);
        canvas.text(
            fonts.caption,
            color,
            &line,
            &reset_in(resets_at).replace("后重置", "重置"),
            DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
        let track = quota_track_rect(&area, true);
        paint_track(canvas, track, row, remaining);
    } else {
        let line = box_rect(area.left, area.top, area.right - area.left, 24);
        canvas.text(Font::QuotaText, color, &line, &reset_in(resets_at), LEFT);
        let remaining_text = quota_remaining_label(cycle, remaining);
        canvas.text(
            Font::QuotaText,
            color,
            &line,
            &remaining_text,
            DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
        let track = quota_track_rect(&area, false);
        paint_track(canvas, track, row, remaining);
    }
}

fn paint_track(canvas: Canvas<'_>, track: RECT, row: &RowView, remaining: Option<u8>) {
    let width = track.right - track.left;
    let height = track.bottom - track.top;
    canvas.round(&track, height as f32 / 2.0, TRACK, false);
    if !row.loading && row.error.is_none() {
        if let Some(percent) = remaining {
            if percent > 0 {
                let fill = (width * percent.min(100) as i32 / 100).max(1);
                canvas.round(
                    &box_rect(track.left, track.top, fill, height),
                    height as f32 / 2.0,
                    quota_fill_color(percent),
                    false,
                );
            }
        }
    }
}

fn legacy_quota_slots(row: &RowView) -> Vec<(&'static str, Option<u8>, Option<i64>)> {
    let mut slots = Vec::new();
    if row.five_hour.is_some() {
        slots.push(("5h", row.five_hour, row.five_hour_reset));
    }
    if row.weekly.is_some() {
        slots.push(("7d", row.weekly, row.weekly_reset));
    }
    slots
}

fn quota_slots(row: &RowView) -> Vec<(String, Option<u8>, Option<i64>)> {
    let windows = visible_quota_windows(row);
    if windows.is_empty() {
        return legacy_quota_slots(row)
            .into_iter()
            .map(|(cycle, remaining, reset)| (cycle.into(), remaining, reset))
            .collect();
    }
    windows
        .into_iter()
        .map(|window| {
            let cycle = if window.period_label.as_deref() == Some("用量上限") {
                "用量上限".into()
            } else {
                cycle_name(window.duration_minutes)
            };
            (cycle, window.remaining, window.resets_at)
        })
        .collect()
}

fn dynamic_quotas(canvas: Canvas<'_>, fonts: &Fonts, area: RECT, row: &RowView) {
    let slots = quota_slots(row);
    if slots.is_empty() {
        let text = if row.loading {
            "读取中"
        } else if row.error.is_some() {
            "—"
        } else {
            "暂无额度数据"
        };
        label(canvas, fonts.caption, MUTED, area, text);
        return;
    }
    let gap = if slots.len() > 1 { 24 } else { 0 };
    let width = (area.right - area.left - gap) / slots.len() as i32;
    for (index, (cycle, remaining, reset)) in slots.iter().enumerate() {
        let x = area.left + index as i32 * (width + gap);
        paint_quota_slot(
            canvas,
            fonts,
            box_rect(x, area.top + 7, width, area.bottom - area.top - 14),
            row,
            cycle,
            *remaining,
            *reset,
            false,
        );
    }
}

fn compact_dynamic_quotas(canvas: Canvas<'_>, fonts: &Fonts, area: RECT, row: &RowView) {
    let slots = quota_slots(row);
    if slots.is_empty() {
        return;
    }
    let gap = if slots.len() > 1 { 24 } else { 0 };
    let width = (area.right - area.left - gap) / slots.len() as i32;
    for (index, (cycle, remaining, reset)) in slots.iter().enumerate() {
        let x = area.left + index as i32 * (width + gap);
        paint_quota_slot(
            canvas,
            fonts,
            box_rect(x, area.top, width, area.bottom - area.top),
            row,
            cycle,
            *remaining,
            *reset,
            true,
        );
    }
}

#[cfg(test)]
pub(super) fn quota(
    canvas: Canvas<'_>,
    fonts: &Fonts,
    area: RECT,
    row: &RowView,
    weekly: bool,
    compact: bool,
) {
    let value = if weekly { row.weekly } else { row.five_hour };
    let reset = if weekly {
        row.weekly_reset
    } else {
        row.five_hour_reset
    };
    paint_quota_slot(
        canvas,
        fonts,
        area,
        row,
        if weekly { "7d" } else { "5h" },
        value,
        reset,
        compact,
    );
}
fn days_text(row: &RowView) -> String {
    row.active_until
        .as_deref()
        .and_then(remaining_days)
        .map(|d| d.max(0).to_string())
        .unwrap_or_else(|| "—".into())
}
fn reset_cards_text(row: &RowView) -> String {
    row.reset_credits
        .map(|v| v.to_string())
        .unwrap_or_else(|| "未知".into())
}

pub(super) fn account_meta(row: &RowView) -> String {
    let cards = reset_cards_text(row);
    if row
        .plan
        .as_deref()
        .is_some_and(|plan| plan_category(plan) == "free")
    {
        return format!("订阅已到期 · 当前是免费账号 · 重置卡{cards}张");
    }
    format!(
        "订阅{}到期 · 剩余{}天 · 重置卡{}张",
        row.active_until.as_deref().unwrap_or("—"),
        days_text(row),
        cards
    )
}

fn compact_account_meta(row: &RowView) -> String {
    format!(
        "{} · {}",
        plan_name(row.plan.as_deref().unwrap_or("")),
        account_meta(row)
    )
}

fn frame(hdc: Canvas<'_>, width: i32, height: i32) {
    unsafe {
        fill(hdc, 0, 0, width, height, CARD);
        round_border(hdc, &box_rect(0, 0, width, height), 12, WINDOW_BORDER);
    }
}

pub(super) fn paint_full_base(app: &App, canvas: Canvas<'_>, width: i32, height: i32) {
    let Some(fonts) = &app.fonts else { return };
    let l = layout(app);
    frame(canvas, width, height);
    canvas.logo(&box_rect(28, 12, 32, 32));
    label(
        canvas,
        fonts.title,
        TEXT,
        box_rect(72, 10, 160, 36),
        "Codex切号器",
    );
    let (state, fg) = connection_label(app);
    let badge = l.connection;
    canvas.round(
        &badge,
        14.0,
        if app.connection_established {
            ACCENT_SOFT
        } else {
            TRACK
        },
        false,
    );
    if app.hover_item == Some(HoverItem::Connection) && connection_button_enabled(app) {
        canvas.round(&badge, 14.0, plan_colors("pro").1, true);
    }
    dot(canvas, badge.left + 12, 24, fg);
    label(
        canvas,
        fonts.small,
        fg,
        box_rect(badge.left + 30, badge.top, 118, 28),
        state,
    );
    icon(
        canvas,
        &box_rect(badge.right - 24, badge.top + 7, 14, 14),
        "refresh",
        fg,
    );
    for (rect, kind) in [
        (&l.pin, if app.docked { "undock" } else { "dock" }),
        (&l.settings, "settings"),
        (&l.min, "min"),
        (&l.close, "close"),
    ] {
        icon(
            canvas,
            rect,
            kind,
            if kind == "undock" { ACCENT } else { MUTED },
        );
    }
    canvas.fill(&box_rect(1, TITLE_BAR, WIDTH - 2, 1), LINE, 1.0);
    label(
        canvas,
        fonts.body,
        TEXT,
        box_rect(32, TOOLBAR_TOP, 300, TOOLBAR_HEIGHT),
        &format!("已添加 {} 个账号", app.rows.len()),
    );
    button(canvas, fonts, &l.add, "＋ 添加账号", true);
    icon_button(canvas, fonts, &l.shrink, "shrink", "收起");
    if app.refresh_pending.is_empty() {
        icon_button(canvas, fonts, &l.refresh_all, "refresh", "刷新");
    } else {
        button(canvas, fonts, &l.refresh_all, "刷新中…", false);
    }
    icon_button(
        canvas,
        fonts,
        &l.privacy,
        if app.masked { "hidden" } else { "eye" },
        "隐私",
    );
    canvas.round(&l.header, 8.0, rgb(241, 245, 249), false);
    for (index, (cell, title)) in columns(&l.header)
        .iter()
        .zip(["账号", "额度周期", "订阅", ""])
        .enumerate()
    {
        let area = if index == 0 {
            box_rect(
                cell.left + 12,
                cell.top,
                cell.right - cell.left - 24,
                HEADER_ROW,
            )
        } else {
            *cell
        };
        canvas.text(
            fonts.header,
            MUTED,
            &area,
            title,
            if index == 0 { LEFT } else { CENTER },
        );
    }
    canvas.round(&l.locate, 6.0, CARD, false);
    canvas.round(&l.locate, 6.0, LINE, true);
    canvas.text(fonts.small, TEXT, &l.locate, "定位到当前账号", CENTER);
    let bottom = height - FOOTER;
    canvas.clip(&box_rect(
        l.header.left,
        l.header.bottom,
        l.header.right - l.header.left,
        bottom - l.header.bottom,
    ));
    if app.rows.is_empty() {
        canvas.text(
            fonts.caption,
            MUTED,
            &box_rect(32, l.header.bottom + 12, WIDTH - 64, 180),
            "还没有账号，点击右上角「添加账号」开始",
            CENTER,
        );
    }
    let last_row = account_display_order(app).last().copied();
    for (index, rect) in l.rows.iter().enumerate() {
        if rect.bottom <= l.header.bottom || rect.top >= bottom {
            continue;
        }
        let row = &app.rows[index];
        let cells = columns(rect);
        if app.hover_row == Some(index) || app.context_row == Some(index) {
            canvas.round(rect, 8.0, HOVER, false);
        }
        let focus_opacity = app
            .locate_focus
            .as_ref()
            .filter(|(id, _)| id == &row.id)
            .map(|(_, start)| {
                (1.0 - ((start.elapsed().as_secs_f32() - 0.45) / 1.15).max(0.0)).clamp(0.0, 1.0)
            })
            .unwrap_or(0.0);
        if focus_opacity > 0.0 {
            canvas.with_opacity(focus_opacity, |layer| {
                layer.round(rect, 8.0, rgb(219, 234, 254), false);
                layer.round(
                    &box_rect(rect.left + 2, rect.top + 12, 4, rect.bottom - rect.top - 24),
                    2.0,
                    ACCENT,
                    false,
                );
            });
        }
        label(
            canvas,
            fonts.body,
            TEXT,
            box_rect(
                cells[0].left + 12,
                rect.top + 10,
                cells[0].right - cells[0].left - 24,
                26,
            ),
            &shown(app, row),
        );
        label(
            canvas,
            fonts.caption,
            MUTED,
            box_rect(
                cells[0].left + 12,
                rect.top + 40,
                cells[0].right - cells[0].left - 24,
                21,
            ),
            &account_meta(row),
        );
        dynamic_quotas(
            canvas,
            fonts,
            box_rect(
                cells[1].left + 12,
                rect.top + 6,
                cells[1].right - cells[1].left - 24,
                rect.bottom - rect.top - 12,
            ),
            row,
        );
        let plan = row
            .plan
            .as_deref()
            .map(plan_name)
            .unwrap_or_else(|| "其他".into());
        let (fg, bg) = row
            .plan
            .as_deref()
            .map(plan_colors)
            .unwrap_or_else(|| plan_colors(""));
        let badge = centered(
            (cells[2].left + cells[2].right) / 2,
            (rect.top + rect.bottom) / 2,
            64,
            25,
        );
        canvas.round(&badge, 5.0, bg, false);
        canvas.text(fonts.header, fg, &badge, &plan, CENTER);
        let (state, state_color, _) = status_of(row);
        let state_area = row_status_area(rect);
        dot(
            canvas,
            state_area.left + 7,
            state_area.top + 10,
            state_color,
        );
        label(
            canvas,
            fonts.caption,
            state_color,
            box_rect(
                state_area.left + 21,
                state_area.top,
                state_area.right - state_area.left - 21,
                state_area.bottom - state_area.top,
            ),
            state,
        );
        if Some(index) != last_row {
            canvas.fill(
                &box_rect(
                    rect.left + 8,
                    rect.bottom - 1,
                    rect.right - rect.left - 16,
                    1,
                ),
                LINE,
                1.0,
            );
        }
        // Draw the outline last: the separator occupies the same bottom pixel.
        if focus_opacity > 0.0 {
            canvas.with_opacity(focus_opacity, |layer| layer.round(rect, 8.0, ACCENT, true));
        }
    }
    canvas.unclip();
    canvas.fill(&box_rect(1, bottom, WIDTH - 2, 1), LINE, 1.0);
    paint_scrollbar(app, canvas);
    dot(canvas, 33, height - 29, ACCENT);
    label(
        canvas,
        fonts.small,
        MUTED,
        box_rect(50, height - 43, WIDTH - 82, 33),
        app.notice.as_deref().unwrap_or("刷新不会中断当前对话"),
    );
}

fn compact_account_heading(
    canvas: Canvas<'_>,
    fonts: &Fonts,
    app: &App,
    row: &RowView,
    area: RECT,
) {
    label(canvas, fonts.body, TEXT, area, &shown(app, row));
}

pub(super) fn paint_compact_new(app: &App, canvas: Canvas<'_>, width: i32, height: i32) {
    let Some(fonts) = &app.fonts else { return };
    let l = compact_layout(app);
    frame(canvas, width, height);
    canvas.round(&box_rect(width / 2 - 22, 7, 44, 4), 2.0, LINE, false);
    canvas.logo(&box_rect(16, 21, 26, 26));
    label(
        canvas,
        fonts.title,
        TEXT,
        box_rect(48, 19, 176, 32),
        "Codex切号器",
    );
    for (area, kind) in [
        (&l.expand, "expand"),
        (&l.pin, if app.docked { "undock" } else { "dock" }),
        (&l.close, "close"),
    ] {
        icon(
            canvas,
            &box_rect(area.left + 4, area.top + 4, 20, 20),
            kind,
            if app.docked && kind == "undock" {
                ACCENT
            } else {
                MUTED
            },
        );
    }
    let current_height = compact_header_height(app) - 72;
    let current = box_rect(14, 62, width - 28, current_height);
    canvas.gradient_round(&current, 11.0, rgb(223, 235, 255), rgb(237, 244, 255));
    canvas.round(&current, 11.0, rgb(147, 184, 255), true);
    if app
        .context_row
        .is_some_and(|i| app.rows.get(i).is_some_and(|r| r.is_active))
    {
        canvas.round(&current, 11.0, ACCENT, true);
    }
    if let Some(row) = app.rows.iter().find(|r| r.is_active) {
        canvas.round(
            &box_rect(current.left + 1, current.top + 14, 4, current_height - 28),
            2.0,
            ACCENT,
            false,
        );
        compact_account_heading(canvas, fonts, app, row, box_rect(26, 73, width - 52, 26));
        label(
            canvas,
            fonts.caption,
            MUTED,
            box_rect(26, 142, width - 52, 21),
            &compact_account_meta(row),
        );
        compact_dynamic_quotas(canvas, fonts, box_rect(26, 104, width - 52, 32), row);
    } else {
        label(
            canvas,
            fonts.body,
            TEXT,
            box_rect(26, 83, width - 52, 28),
            "还没有当前账号",
        );
        label(
            canvas,
            fonts.small,
            MUTED,
            box_rect(26, 122, width - 52, 54),
            "点击下方添加账号开始使用",
        );
    }
    let bottom = height - COMPACT_FOOTER;
    canvas.clip(&box_rect(
        10,
        compact_header_height(app),
        width - 20,
        bottom - compact_header_height(app),
    ));
    let last = account_display_order(app)
        .into_iter()
        .rev()
        .find(|&i| !app.rows[i].is_active);
    for (index, card) in l.cards.iter().enumerate() {
        if app.rows[index].is_active
            || card.bottom <= compact_header_height(app)
            || card.top >= bottom
        {
            continue;
        }
        let row = &app.rows[index];
        if app.context_row == Some(index)
            || matches!(app.compact_hover, Some(CompactHit::Card(i)) if i == index)
        {
            canvas.round(card, 8.0, HOVER, false);
        }
        compact_account_heading(
            canvas,
            fonts,
            app,
            row,
            box_rect(22, card.top + 8, width - 44, 25),
        );
        compact_dynamic_quotas(
            canvas,
            fonts,
            box_rect(22, card.top + 34, width - 44, card.bottom - card.top - 58),
            row,
        );
        label(
            canvas,
            fonts.caption,
            MUTED,
            box_rect(22, card.top + 70, width - 44, 20),
            &compact_account_meta(row),
        );
        if last != Some(index) {
            canvas.fill(&box_rect(22, card.bottom - 1, width - 44, 1), LINE, 1.0);
        }
    }
    if last.is_none() {
        label(
            canvas,
            fonts.small,
            MUTED,
            box_rect(22, compact_header_height(app) + 18, width - 44, 30),
            "添加更多账号，即可快速切换",
        );
    }
    canvas.unclip();
    paint_scrollbar(app, canvas);
    canvas.fill(&box_rect(1, bottom, width - 2, 1), LINE, 1.0);
    label(canvas, fonts.small, ACCENT, l.add, "＋ 添加账号");
    icon(
        canvas,
        &centered(
            (l.refresh_all.left + l.refresh_all.right) / 2,
            (l.refresh_all.top + l.refresh_all.bottom) / 2,
            16,
            16,
        ),
        "refresh",
        if app.refresh_pending.is_empty() {
            MUTED
        } else {
            STATUS_GRAY
        },
    );
    icon(
        canvas,
        &centered(
            (l.privacy.left + l.privacy.right) / 2,
            (l.privacy.top + l.privacy.bottom) / 2,
            16,
            16,
        ),
        if app.masked { "hidden" } else { "eye" },
        MUTED,
    );
}

/// Quotas fill the row width, with a clear gap and the weekly track on the right.
#[cfg(test)]
pub(super) fn compact_quota_areas(card: &RECT) -> [RECT; 2] {
    let left = card.left + 8;
    let right = card.right - 8;
    let gap = 24;
    let width = (right - left - gap) / 2;
    [
        box_rect(left, card.top + 34, width, 46),
        box_rect(right - width, card.top + 34, width, 46),
    ]
}

fn paint_scrollbar(app: &App, canvas: Canvas<'_>) {
    if let Some(bar) = scrollbar(app) {
        canvas.round(&bar.track, 3.0, TRACK, false);
        canvas.round(
            &bar.thumb,
            3.0,
            if app.scroll_drag.is_some() {
                ACCENT
            } else {
                rgb(148, 163, 184)
            },
            false,
        );
    }
}

#[cfg(test)]
pub(super) fn thin_quota(
    canvas: Canvas<'_>,
    fonts: &Fonts,
    area: RECT,
    row: &RowView,
    weekly: bool,
) {
    let value = if weekly { row.weekly } else { row.five_hour };
    let reset = if weekly {
        row.weekly_reset
    } else {
        row.five_hour_reset
    };
    paint_quota_slot(
        canvas,
        fonts,
        area,
        row,
        if weekly { "7d" } else { "5h" },
        value,
        reset,
        true,
    );
}
