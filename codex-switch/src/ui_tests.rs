//! Offscreen Direct2D / DirectWrite checks. Never creates a visible window, worker, or connection.
use super::*;

fn fixture() -> App {
    let (tx, rx) = mpsc::channel();
    let (switch_tx, switch_rx) = mpsc::channel();
    let (login_tx, login_rx) = mpsc::channel();
    let (reset_tx, reset_rx) = mpsc::channel();
    let (usage_tx, _) = mpsc::channel();
    // Keep channels correctly typed without starting the real usage worker.
    drop(tx);
    let rows = [
        "lin@example.com",
        "studio@example.com",
        "dev@example.com",
        "archive@example.com",
    ]
    .into_iter()
    .enumerate()
    .map(|(i, label)| RowView {
        id: format!("synthetic-{i}"),
        label: label.into(),
        plan: Some(
            if i == 1 {
                "pro"
            } else if i == 3 {
                "free"
            } else {
                "plus"
            }
            .into(),
        ),
        active_until: Some("2026-11-13".into()),
        quotas: Vec::new(),
        is_active: i == 0,
        five_hour: [Some(82), Some(96), Some(12), None][i],
        five_hour_reset: Some(now_epoch() + 3600),
        weekly: [Some(64), Some(88), Some(37), None][i],
        weekly_reset: Some(now_epoch() + 86400 * 4),
        reset_credits: Some(2),
        error: if i == 3 {
            Some("synthetic login required".into())
        } else {
            None
        },
        expired: i == 3,
        loading: false,
    })
    .collect();
    App {
        hwnd: std::ptr::null_mut(),
        icon: std::ptr::null_mut(),
        rows,
        homes: HashMap::new(),
        notice: None,
        notice_at: Instant::now(),
        last_notice: None,
        compact_mode: false,
        full_panel: PanelPlacement::default(),
        compact_panel: PanelPlacement::default(),
        docked: false,
        dock_return: None,
        dock_work: None,
        visible: true,
        tray_hidden: false,
        dock_wait_for_pointer: false,
        anim: None,
        confirm: None,
        confirm_running: false,
        confirm_error: None,
        confirm_progress: None,
        dialog_motion: dialogs_ui::Motion::disabled(),
        busy: None,
        connecting: false,
        connection_established: true,
        connection_probe_only: false,
        connection_check: None,
        add_menu: false,
        add_menu_motion: None,
        context_row: None,
        context_at: (0, 0),
        context_motion: None,
        hover_item: None,
        compact_hover: None,
        compact_left: 0,
        masked: false,
        scroll: 0,
        full_height: HEIGHT,
        scroll_drag: None,
        compact_scroll: 0,
        compact_height_limit: COMPACT_MAX_HEIGHT,
        hover_row: None,
        locate_focus: None,
        refresh_active_minutes: 5,
        refresh_all_minutes: 60,
        usage_concurrency: usage_workers::DEFAULT_CONCURRENCY,
        usage_control: None,
        close_action: CloseAction::Tray,
        settings: None,
        updates: updates_ui::State::default(),
        usage_pending: HashSet::new(),
        reset_keys: HashMap::new(),
        usage_refresh_after_current: HashSet::new(),
        refresh_pending: HashSet::new(),
        refresh_failed: false,
        last_all_refresh: Instant::now(),
        last_active_refresh: Instant::now(),
        fonts: Some(create_fonts(std::ptr::null_mut())),
        graphics: None,
        shadow: None,
        render_failure: None,
        scale: 1.0,
        tx: usage_tx,
        rx,
        reset_tx,
        reset_rx,
        switch_tx,
        switch_rx,
        login_pending: false,
        login_cancel: Arc::new(AtomicBool::new(false)),
        login_tx,
        login_rx,
    }
}

#[test]
fn scrolling_keeps_compact_summary_and_footer_out_of_row_hit_targets() {
    let mut app = fixture();
    for i in 0..16 {
        let mut more = fixture().rows.remove(1);
        more.id = format!("extra-{i}");
        app.rows.push(more);
    }
    app.compact_mode = true;
    app.compact_scroll = compact_max_scroll(&app);
    let layout = compact_layout(&app);
    assert_eq!(compact_height(&app), COMPACT_MAX_HEIGHT);
    assert!(compact_row_at(&app, 30, 100).is_none());
    assert!(compact_row_at(&app, 30, COMPACT_MAX_HEIGHT - 20).is_none());
    assert_eq!(
        compact_hit_at(&app, 30, COMPACT_MAX_HEIGHT - 20),
        Some(CompactHit::Add)
    );
    let visible = layout
        .cards
        .iter()
        .find(|c| c.top >= COMPACT_HEADER && c.bottom <= COMPACT_MAX_HEIGHT - COMPACT_FOOTER)
        .unwrap();
    assert!(matches!(
        compact_hit_at(&app, visible.left + 4, visible.top + 4),
        Some(CompactHit::Card(_))
    ));
    assert!(
        layout.cards[0].right == 0,
        "current account belongs in fixed summary"
    );
    let last = layout.cards.iter().max_by_key(|card| card.bottom).unwrap();
    assert_eq!(last.bottom, COMPACT_MAX_HEIGHT - COMPACT_FOOTER);
}

#[test]
fn full_table_actions_and_columns_stay_inside_the_visible_table() {
    let app = fixture();
    let layout = layout(&app);
    assert_eq!(
        columns(&layout.header).last().unwrap().right,
        layout.header.right
    );
    assert_eq!(columns(&layout.header).len(), 4);
    assert_eq!(
        (layout.locate.left + layout.locate.right) / 2,
        (columns(&layout.header)[3].left + columns(&layout.header)[3].right) / 2
    );
    assert_eq!(
        (layout.locate.top + layout.locate.bottom) / 2,
        (layout.header.top + layout.header.bottom) / 2
    );
    for row in &layout.rows {
        let status_cell = columns(row)[3];
        let status = row_status_area(row);
        assert!(point_in(
            &status_cell,
            (status.left + status.right) / 2,
            (status.top + status.bottom) / 2
        ));
        assert_eq!((status.top + status.bottom) / 2, (row.top + row.bottom) / 2);
    }
    for row in &layout.rows {
        assert!(row.bottom < HEIGHT - FOOTER);
    }
    assert!(!point_in(
        &layout.add,
        layout.privacy.left + 1,
        layout.privacy.top + 1
    ));
}

/// Runs the same presentation through a Windows WIC software target, no HWND.
fn render(app: &App, name: &str) {
    render_scaled(app, name, 1.0);
}
fn render_scaled(app: &App, name: &str, scale: f32) {
    let (logical_w, logical_h) = if app.compact_mode {
        (COMPACT_WIDTH, compact_height(app))
    } else {
        (WIDTH, app.full_height)
    };
    let width = (logical_w as f32 * scale).round() as u32;
    let height = (logical_h as f32 * scale).round() as u32;
    let graphics = Graphics::new().unwrap();
    let pixels = graphics
        .render_bitmap(width, height, scale, |canvas| {
            paint(app, canvas, logical_w, logical_h)
        })
        .unwrap();
    assert!(
        pixels.chunks_exact(4).any(|p| p[0] != p[1]),
        "drawing must include colored elements"
    );
    save_preview(name, width, height, pixels);
}

fn finish_context_menu_motion(app: &mut App) {
    if let Some(motion) = &mut app.context_motion {
        motion.start = Instant::now() - Duration::from_millis(CONTEXT_MENU_ANIM_MS + 1);
        tick_context_menu(app);
    }
}

fn save_preview(name: &str, width: u32, height: u32, pixels: Vec<u8>) {
    if let Some(folder) = std::env::var_os("CODEX_SWITCH_UI_RENDER_DIR") {
        let folder = PathBuf::from(folder);
        std::fs::create_dir_all(&folder).unwrap();
        let size = width * height * 4;
        let mut bytes = Vec::new();
        bytes.extend(b"BM");
        bytes.extend((54 + size).to_le_bytes());
        bytes.extend([0u8; 4]);
        bytes.extend(54u32.to_le_bytes());
        bytes.extend(40u32.to_le_bytes());
        bytes.extend((width as i32).to_le_bytes());
        bytes.extend((-(height as i32)).to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(32u16.to_le_bytes());
        bytes.extend(0u32.to_le_bytes());
        bytes.extend(size.to_le_bytes());
        bytes.extend([0u8; 16]);
        bytes.extend(pixels);
        std::fs::write(folder.join(format!("{name}.bmp")), bytes).unwrap();
    }
}

/// Compose the same premultiplied outer-shadow pixels uploaded by the real
/// native surface, so the outer effect is inspectable without creating an HWND.
fn render_with_shadow(app: &App, name: &str, scale: f32) {
    let (lw, lh) = if app.compact_mode {
        (COMPACT_WIDTH, compact_height(app))
    } else {
        (WIDTH, app.full_height)
    };
    let width = (lw as f32 * scale).round() as u32;
    let height = (lh as f32 * scale).round() as u32;
    let graphics = Graphics::new().unwrap();
    let body = graphics
        .render_bitmap(width, height, scale, |canvas| paint(app, canvas, lw, lh))
        .unwrap();
    let geometry = window_shadow::Geometry::new(width as i32, height as i32, scale);
    let mut output = window_shadow::shadow_pixels(geometry);
    for y in 0..geometry.height {
        for x in 0..geometry.width {
            let i = (y as usize * geometry.width as usize + x as usize) * 4;
            let alpha = output[i + 3];
            output[i..i + 3].fill(255 - alpha);
            output[i + 3] = 255;
            let bx = x - geometry.padding;
            let by = y - geometry.padding;
            if bx >= 0
                && bx < width as i32
                && by >= 0
                && by < height as i32
                && window_shadow::rounded_distance(
                    bx as f32 + 0.5,
                    by as f32 + 0.5,
                    width as f32,
                    height as f32,
                    geometry.radius as f32,
                ) <= 0.0
            {
                let source = (by as usize * width as usize + bx as usize) * 4;
                output[i..i + 4].copy_from_slice(&body[source..source + 4]);
            }
        }
    }
    save_preview(name, geometry.width as u32, geometry.height as u32, output);
}

#[test]
fn scale_125_150_200_percent_uses_the_same_logical_layout() {
    let mut app = fixture();
    for scale in [1.25, 1.5, 2.0] {
        render_scaled(&app, &format!("full-{}", (scale * 100.0) as i32), scale);
        app.compact_mode = true;
        render_scaled(&app, &format!("compact-{}", (scale * 100.0) as i32), scale);
        app.compact_mode = false;
    }
}

#[test]
fn dpi_hit_targets_match_rendering_and_small_screens_keep_footer_visible() {
    let mut app = fixture();
    for scale in [1.0, 1.25, 1.5, 2.0] {
        app.scale = scale;
        let layout = layout(&app);
        for area in [layout.add, layout.privacy, layout.settings, layout.locate] {
            let x = (area.left + area.right) / 2;
            let y = (area.top + area.bottom) / 2;
            assert!(point_in(
                &area,
                dip(&app, px(&app, x)),
                dip(&app, px(&app, y))
            ));
        }
        app.compact_mode = true;
        let panel = compact_layout(&app);
        let x = (panel.expand.left + panel.expand.right) / 2;
        let y = (panel.expand.top + panel.expand.bottom) / 2;
        assert_eq!(
            compact_hit_at(&app, dip(&app, px(&app, x)), dip(&app, px(&app, y))),
            Some(CompactHit::Expand)
        );
        app.compact_mode = false;
    }
    for (dpi, w, h) in [(96, 1366, 728), (144, 1920, 1040), (192, 3840, 2080)] {
        let scale = fitted_scale(dpi, w, h, false);
        assert!((WIDTH as f32 * scale).round() as i32 <= w - 16);
        assert!((HEIGHT as f32 * scale).round() as i32 <= h - 16);
    }
}

#[test]
fn offscreen_visual_states() {
    let mut app = fixture();
    render(&app, "full");
    app.hover_item = Some(HoverItem::Connection);
    render(&app, "full-connection-hover");
    app.hover_item = None;
    app.compact_mode = true;
    render(&app, "compact");
    app.confirm = Some((Confirm::Switch, app.rows[1].id.clone()));
    render(&app, "compact-confirm");
    for compact in [false, true] {
        app.compact_mode = compact;
        for (kind, name) in [
            (Confirm::Switch, "switch"),
            (Confirm::Delete, "delete"),
            (Confirm::ResetCredit, "reset"),
        ] {
            app.confirm = Some((kind, app.rows[1].id.clone()));
            let l = layout(&app);
            assert_eq!(
                l.dialog.bottom - l.dialog.top,
                if compact { 220 } else { 160 }
            );
            assert_eq!(l.dialog_ok.right, l.dialog.right - 28);
            assert_eq!(l.dialog_ok.left - l.dialog_cancel.right, 20);
            assert!(l.dialog_warning.bottom < l.dialog_ok.top);
            render(
                &app,
                &format!(
                    "{}-confirm-{name}-layout",
                    if compact { "compact" } else { "full" }
                ),
            );
        }
    }
    app.compact_mode = true;
    app.rows[0].five_hour = Some(100);
    app.rows[0].weekly = Some(100);
    app.rows[0].five_hour_reset = Some(now_epoch() + 4 * 3600 + 58 * 60);
    app.rows[0].weekly_reset = Some(now_epoch() + 4 * 86400 + 14 * 3600);
    app.confirm = None;
    render(&app, "compact-quota-alignment");
    app.add_menu = true;
    render(&app, "compact-add-menu");
    app.add_menu = false;
    app.login_pending = true;
    render(&app, "compact-login");
    app.login_pending = false;
    app.compact_mode = false;
    settings_ui::open(&mut app);
    render(&app, "settings");
    settings_ui::close(&mut app);
    app.masked = true;
    render(&app, "privacy");
    app.masked = false;
    app.confirm = Some((Confirm::Switch, app.rows[1].id.clone()));
    render(&app, "confirm");
    app.confirm = None;
    app.add_menu = true;
    render(&app, "add-menu");
    app.add_menu = false;
    app.rows[1].label = "very-long-account-name-for-layout-check@example.com".into();
    app.rows[1].loading = true;
    app.connecting = true;
    app.busy = Some("等待当前轮结束".into());
    render(&app, "long-loading");
    app.compact_mode = true;
    render(&app, "compact-long-loading");
    app.compact_mode = false;
    app.rows.clear();
    app.connecting = false;
    app.connection_established = false;
    app.busy = None;
    render(&app, "empty");
    app.compact_mode = true;
    render(&app, "compact-empty");
}

#[test]
fn compact_custom_menu_switch_delete_and_add_stay_inside_the_panel() {
    let mut app = fixture();
    app.compact_mode = true;
    let l = compact_layout(&app);
    let card = l.cards[1];
    clicked(&mut app, 30, card.top + 18);
    assert!(app.confirm.is_none() && app.context_row.is_none());
    // The whole row is hoverable, but left-clicking its former ellipsis area does nothing.
    clicked(&mut app, card.right - 8, card.top + 18);
    assert!(app.context_row.is_none());
    right_clicked(&mut app, card.right - 8, card.top + 18);
    assert_eq!(app.context_row, Some(1));
    assert!(app.compact_mode && app.confirm.is_none());
    let menu = layout(&app);
    let bounds = menu.context_menu.unwrap();
    assert!(bounds.right <= COMPACT_WIDTH && bounds.bottom <= compact_height(&app));
    clicked(
        &mut app,
        menu.context_switch.left + 8,
        menu.context_switch.top + 8,
    );
    assert_eq!(app.confirm, Some((Confirm::Switch, app.rows[1].id.clone())));
    assert!(app.compact_mode);
    let dialog = layout(&app);
    assert!(dialog.dialog.right <= COMPACT_WIDTH && dialog.dialog.bottom <= compact_height(&app));
    clicked(
        &mut app,
        dialog.dialog_cancel.left + 4,
        dialog.dialog_cancel.top + 4,
    );
    assert!(app.confirm.is_none());
    right_clicked(&mut app, 30, card.top + 20);
    assert_eq!(app.context_row, Some(1));
    let menu = layout(&app);
    clicked(
        &mut app,
        menu.context_delete.left + 8,
        menu.context_delete.top + 8,
    );
    assert_eq!(app.confirm, Some((Confirm::Delete, app.rows[1].id.clone())));
    app.confirm = None;
    finish_context_menu_motion(&mut app);
    clicked(&mut app, l.add.left + 4, l.add.top + 4);
    assert!(app.compact_mode && app.add_menu);
    let add_menu = layout(&app);
    assert!(add_menu.menu.unwrap().right <= COMPACT_WIDTH);
    assert!(add_menu.menu_private_login.bottom <= compact_height(&app) - COMPACT_FOOTER);
    update_pointer_hover(
        &mut app,
        add_menu.menu_private_login.left + 4,
        add_menu.menu_private_login.top + 4,
    );
    assert!(matches!(app.hover_item, Some(HoverItem::AddPrivateLogin)));
    app.add_menu = false;
    right_clicked(&mut app, 30, 80);
    assert_eq!(app.context_row, Some(0));
    let menu = layout(&app);
    clicked(
        &mut app,
        menu.context_delete.left + 8,
        menu.context_delete.top + 8,
    );
    assert_eq!(
        app.confirm,
        Some((Confirm::DeleteBlocked, app.rows[0].id.clone()))
    );
    assert!(app.compact_mode);
}

#[test]
fn context_menu_fades_and_slides_in_and_out_before_releasing_its_row() {
    let mut app = fixture();
    let row = layout(&app).rows[1];
    right_clicked(
        &mut app,
        (row.left + row.right) / 2,
        (row.top + row.bottom) / 2,
    );
    let opening = app.context_motion.unwrap();
    let (start_alpha, start_offset) = opening.values(opening.start);
    assert_eq!(start_alpha, 0.0);
    assert_eq!(start_offset, 8.0);
    let (mid_alpha, mid_offset) = opening.values(opening.start + Duration::from_millis(80));
    assert!(mid_alpha > 0.0 && mid_alpha < 1.0);
    assert!(mid_offset > 0.0 && mid_offset < 8.0);
    app.context_motion.as_mut().unwrap().start = Instant::now() - Duration::from_millis(80);
    render(&app, "context-menu-transition-half");
    finish_context_menu_motion(&mut app);
    assert!(app.context_menu_visible());
    assert!(app.context_motion.is_none());

    close_context_menu(&mut app);
    let closing = app.context_motion.unwrap();
    let (start_alpha, start_offset) = closing.values(closing.start);
    assert_eq!(start_alpha, 1.0);
    assert_eq!(start_offset, 0.0);
    let (mid_alpha, mid_offset) = closing.values(closing.start + Duration::from_millis(80));
    assert!(mid_alpha > 0.0 && mid_alpha < 1.0);
    assert!(mid_offset > 0.0 && mid_offset < 8.0);
    app.context_motion.as_mut().unwrap().start = Instant::now() - Duration::from_millis(80);
    render(&app, "context-menu-transition-closing");
    assert!(!app.context_menu_visible());
    assert_eq!(
        app.context_row,
        Some(1),
        "keep the selected row during fade-out"
    );
    finish_context_menu_motion(&mut app);
    assert!(app.context_row.is_none());
}

#[test]
fn reset_credit_is_right_click_only_warns_above_twenty_percent_and_disables_without_cards() {
    let mut app = fixture();
    let row = layout(&app).rows[1];
    right_clicked(
        &mut app,
        (row.left + row.right) / 2,
        (row.top + row.bottom) / 2,
    );
    let menu = layout(&app);
    let bounds = menu.context_menu.unwrap();
    assert_eq!(menu.context_switch.top, menu.context_refresh.bottom);
    assert_eq!(menu.context_reset.top, menu.context_switch.bottom);
    assert_eq!(menu.context_delete.top, menu.context_reset.bottom);
    assert!(bounds.bottom <= app.full_height);
    update_pointer_hover(
        &mut app,
        menu.context_reset.left + 8,
        menu.context_reset.top + 8,
    );
    assert_eq!(app.hover_item, Some(HoverItem::ContextReset));
    clicked(
        &mut app,
        menu.context_reset.left + 8,
        menu.context_reset.top + 8,
    );
    assert_eq!(
        app.confirm,
        Some((Confirm::ResetCredit, app.rows[1].id.clone()))
    );
    assert!(has_quota_above_20(&app.rows[1]));
    assert!(layout(&app).dialog_warning.bottom < layout(&app).dialog_cancel.top);
    render(&app, "confirm-reset-credit-warning");
    let dialog = layout(&app);
    clicked(
        &mut app,
        dialog.dialog_cancel.left + 4,
        dialog.dialog_cancel.top + 4,
    );
    assert!(app.confirm.is_none());

    app.rows[1].reset_credits = Some(0);
    right_clicked(
        &mut app,
        (row.left + row.right) / 2,
        (row.top + row.bottom) / 2,
    );
    let menu = layout(&app);
    update_pointer_hover(
        &mut app,
        menu.context_reset.left + 8,
        menu.context_reset.top + 8,
    );
    assert_ne!(app.hover_item, Some(HoverItem::ContextReset));
    assert!(!clickable(
        &app,
        menu.context_reset.left + 8,
        menu.context_reset.top + 8
    ));
    render(&app, "context-reset-credit-disabled");
}

#[test]
fn reset_refresh_runs_after_an_inflight_quota_read_finishes() {
    let mut app = fixture();
    let id = app.rows[1].id.clone();
    let home = PathBuf::from("isolated-reset-profile");
    app.homes.insert(id.clone(), home.clone());
    app.usage_pending.insert(id.clone());
    app.usage_refresh_after_current.insert(id.clone());
    let (result_tx, result_rx) = mpsc::channel();
    app.rx = result_rx;
    result_tx
        .send(Message::Usage {
            id: id.clone(),
            result: Ok(usage::Usage::default()),
        })
        .unwrap();
    let (request_tx, request_rx) = mpsc::channel();
    app.tx = request_tx;

    drain(&mut app);

    let request = request_rx.try_recv().unwrap();
    assert_eq!(request.id, id);
    assert_eq!(request.home, home);
    assert!(app.usage_pending.contains(&request.id));
    assert!(app.rows[1].loading);
}

#[test]
fn reset_credit_confirmation_reuses_idempotency_key_and_only_closes_after_result() {
    for compact in [false, true] {
        let mut app = fixture();
        app.compact_mode = compact;
        app.dialog_motion.enabled = true;
        let id = app.rows[1].id.clone();
        open_confirmation(&mut app, Confirm::ResetCredit, id.clone());
        dialogs_ui::finish_for_test(&mut app);
        let first_key = reset_key_for(&mut app, &id);
        assert_eq!(reset_key_for(&mut app, &id), first_key);
        app.confirm_running = true;
        app.busy = Some("使用重置卡".into());
        app.reset_tx
            .send(ResetNotice {
                id: id.clone(),
                result: Err("synthetic uncertain response".into()),
            })
            .unwrap();
        drain(&mut app);
        assert!(!app.confirm_running && app.confirm.is_some());
        assert!(app.confirm_error.is_some());
        assert_eq!(reset_key_for(&mut app, &id), first_key);

        app.confirm_running = true;
        app.busy = Some("使用重置卡".into());
        app.reset_tx
            .send(ResetNotice {
                id: id.clone(),
                result: Ok(usage::ResetCreditOutcome::Reset),
            })
            .unwrap();
        drain(&mut app);
        assert!(app.confirm.is_some() && app.dialog_motion.closing(dialogs_ui::Kind::Confirm));
        assert!(app.confirm_error.is_none());
        assert!(!app.reset_keys.contains_key(&id));
        render(
            &app,
            if compact {
                "compact-confirm-reset-success-fade"
            } else {
                "confirm-reset-success-fade"
            },
        );
        dialogs_ui::finish_for_test(&mut app);
        assert!(app.confirm.is_none());
    }
}

#[test]
fn account_status_and_quota_copy_follow_the_requested_colors_and_periods() {
    let app = fixture();
    assert_eq!(status_of(&app.rows[0]).0, "当前使用");
    assert_eq!(status_of(&app.rows[0]).1, STATUS_ORANGE);
    assert_eq!(status_of(&app.rows[1]).0, "可用");
    assert_eq!(status_of(&app.rows[1]).1, STATUS_GREEN);
    let mut invalid = fixture().rows.remove(1);
    invalid.error = Some("invalid account".into());
    assert_eq!(status_of(&invalid).0, "账号不可用");
    assert_eq!(status_of(&invalid).1, STATUS_GRAY);
    invalid.error = Some("401 Unauthorized".into());
    invalid.expired = true;
    assert_eq!(status_of(&invalid).0, "需重新登录");
    assert_eq!(status_of(&invalid).1, STATUS_GRAY);
    assert_eq!(
        visual::account_meta(&app.rows[3]),
        "订阅已到期 · 当前是免费账号 · 重置卡2张"
    );
    assert_eq!(visual::cycle_name(Some(300)), "5h");
    assert_eq!(visual::cycle_name(Some(7 * 24 * 60)), "7d");
    assert_eq!(visual::cycle_name(Some(30 * 24 * 60)), "30天额度");
    assert_eq!(
        visual::quota_remaining_label("5h", Some(100)),
        "（5h）剩余100%"
    );
    assert_eq!(
        visual::quota_remaining_label("7d", Some(35)),
        "（7d）剩余35%"
    );
    assert_eq!(
        visual::quota_remaining_label("30天额度", Some(0)),
        "（30天额度）剩余0%"
    );
    let quota_area = box_rect(0, 0, 240, 58);
    assert_eq!(visual::quota_track_rect(&quota_area, false).bottom, 37);
    assert_eq!(visual::quota_track_rect(&quota_area, true).bottom, 30);
    assert_eq!(
        visual::reset_in(Some(now_epoch() + 3 * 3600 + 25 * 60)),
        "3小时25分后重置"
    );
    assert_eq!(
        visual::reset_in(Some(now_epoch() + 3 * 86400 + 22 * 3600)),
        "3天22小时后重置"
    );

    let mut free = fixture();
    free.rows[3].error = None;
    free.rows[3].expired = false;
    free.rows[3].reset_credits = Some(0);
    free.rows[3].active_until = None;
    free.rows[3].quotas = vec![usage::QuotaWindow {
        limit: "Codex".into(),
        duration_minutes: Some(30 * 24 * 60),
        remaining: Some(0),
        resets_at: Some(now_epoch() + 29 * 86400 + 8 * 3600),
        period_label: None,
        detail: None,
    }];
    assert_eq!(visible_quota_windows(&free.rows[3]).len(), 1);
    assert_eq!(
        visual::account_meta(&free.rows[3]),
        "订阅已到期 · 当前是免费账号 · 重置卡0张"
    );
    render(&free, "free-thirty-day-single");
    free.compact_mode = true;
    render(&free, "compact-free-thirty-day-single");
}

#[test]
fn row_hover_progress_and_top_controls_fit_the_440_panel() {
    let mut app = fixture();
    app.compact_mode = true;
    assert_eq!(COMPACT_WIDTH, 440);
    let l = compact_layout(&app);
    assert!(l.refresh_all.right < l.privacy.left);
    let card = l.cards[1];
    update_pointer_hover(&mut app, card.left + 4, card.top + 4);
    assert_eq!(app.compact_hover, Some(CompactHit::Card(1)));
    let [five, seven] = visual::compact_quota_areas(&card);
    assert!(five.right < seven.left);
    assert_eq!(seven.right, card.right - 8);
    assert!(seven.left - five.right >= 24);
    assert!(five.right - five.left >= 130 && seven.right - seven.left >= 130);
    render(&app, "compact-hover");
    right_clicked(&mut app, card.right - 10, card.bottom - 5);
    let menu = layout(&app);
    update_pointer_hover(
        &mut app,
        menu.context_delete.left + 4,
        menu.context_delete.top + 4,
    );
    assert!(app.hover_item == Some(HoverItem::ContextDelete));
    finish_context_menu_motion(&mut app);
    render(&app, "compact-context-menu");
}

fn many_rows(app: &mut App) {
    for i in 0..24 {
        let mut row = fixture().rows.remove(1);
        row.id = format!("many-{i}");
        row.label = format!("account-{i}@example.com");
        app.rows.push(row);
    }
    app.rows[0].is_active = false;
    app.rows.last_mut().unwrap().is_active = true;
}

#[test]
fn vertical_resize_scrollbar_and_locate_keep_header_and_footer_fixed() {
    let mut app = fixture();
    many_rows(&mut app);
    for height in [MIN_HEIGHT, 480, HEIGHT] {
        app.full_height = height;
        app.scroll = 0;
        let header = layout(&app).header;
        let bar = scrollbar(&app).unwrap();
        assert!(bar.thumb.bottom < bar.track.bottom);
        assert!(scrollbar_pressed(
            &mut app,
            bar.thumb.left,
            bar.thumb.top + 4
        ));
        drag_scrollbar(&mut app, bar.track.bottom + 100);
        assert_eq!(app.scroll, max_scroll(&app));
        assert_eq!(layout(&app).header.top, header.top);
        app.scroll_drag = None;
        app.scroll = 0;
        let locate = layout(&app).locate;
        clicked(&mut app, locate.left + 4, locate.top + 4);
        let l = layout(&app);
        let active = *l.rows.last().unwrap();
        assert!(active.top >= l.header.bottom && active.bottom <= height - FOOTER);
        assert!(account_at(&app, 30, l.header.bottom - 1).is_none());
        assert!(account_at(&app, 30, height - FOOTER + 1).is_none());
        right_clicked(&mut app, 35, l.header.bottom - 1);
        assert!(app.context_row.is_none());
        right_clicked(&mut app, WIDTH - 45, active.bottom - 4);
        assert_eq!(app.context_row, Some(app.rows.len() - 1));
        assert!(layout(&app).context_menu.unwrap().bottom <= height - 10);
        app.context_row = None;
        render(&app, &format!("full-scroll-{height}"));
        settings_ui::open(&mut app);
        let form = settings_ui::form_rects(&app)[0];
        assert!(form.top >= 0 && form.bottom <= height);
        render(&app, &format!("settings-{height}"));
        settings_ui::close(&mut app);
    }
    for scale in [1.0, 1.25, 1.5, 2.0] {
        app.scale = scale;
        let (width, min, max) = window_size_limits(&app);
        assert_eq!(
            (width, min, max),
            (px(&app, WIDTH), px(&app, MIN_HEIGHT), px(&app, HEIGHT))
        );
        let mut bounds = box_rect(100, 100, 1700, 150);
        constrain_resize(
            &app,
            &mut bounds,
            windows_sys::Win32::UI::WindowsAndMessaging::WMSZ_BOTTOM,
        );
        assert_eq!(bounds.right - bounds.left, width);
        assert_eq!(bounds.bottom - bounds.top, min);
        let mut bounds = box_rect(100, 100, 1700, 1900);
        let bottom = bounds.bottom;
        constrain_resize(
            &app,
            &mut bounds,
            windows_sys::Win32::UI::WindowsAndMessaging::WMSZ_TOP,
        );
        assert_eq!(bounds.bottom, bottom);
        assert_eq!(bounds.bottom - bounds.top, max);
    }
    assert!(vertical_resize_hit(&app, 0).is_some());
    assert!(vertical_resize_hit(&app, HEIGHT - 1).is_some());
    assert!(vertical_resize_hit(&app, HEIGHT / 2).is_none());
    app.compact_mode = true;
    assert!(vertical_resize_hit(&app, 0).is_none());
}

#[test]
fn nonclient_calculation_preserves_the_new_window_rect() {
    use windows_sys::Win32::UI::WindowsAndMessaging::NCCALCSIZE_PARAMS;
    let mut params: NCCALCSIZE_PARAMS = unsafe { std::mem::zeroed() };
    params.rgrc[0] = box_rect(100, 100, WIDTH, HEIGHT);
    params.rgrc[1] = box_rect(100, 100, WIDTH - 20, HEIGHT - 20);
    let result = unsafe {
        window_proc(
            std::ptr::null_mut(),
            WM_NCCALCSIZE,
            1,
            &mut params as *mut _ as isize,
        )
    };
    assert_eq!(result, 0);
    assert_eq!(params.rgrc[0].right - params.rgrc[0].left, WIDTH);
    assert_eq!(params.rgrc[0].bottom - params.rgrc[0].top, HEIGHT);
}

#[test]
fn double_click_refreshes_current_card_and_refresh_result_is_reported() {
    let mut app = fixture();
    app.compact_mode = true;
    let (tx, requests) = mpsc::channel();
    app.tx = tx;
    let (results, rx) = mpsc::channel();
    app.rx = rx;
    app.homes
        .insert(app.rows[0].id.clone(), PathBuf::from("synthetic-home"));
    double_clicked(&mut app, 40, 88);
    let request = requests.try_recv().unwrap();
    assert_eq!(request.id, app.rows[0].id);
    assert_eq!(app.refresh_pending.len(), 1);
    assert!(!app.notice.as_deref().unwrap().ends_with('…'));
    results
        .send(Message::Usage {
            id: request.id,
            result: Ok(usage::Usage::default()),
        })
        .unwrap();
    drain(&mut app);
    assert_eq!(app.notice.as_deref(), Some("刷新成功"));
    double_clicked(&mut app, 40, 88);
    let request = requests.try_recv().unwrap();
    results
        .send(Message::Usage {
            id: request.id,
            result: Err("synthetic failure".into()),
        })
        .unwrap();
    drain(&mut app);
    assert!(app.notice.as_deref().unwrap().starts_with("刷新失败"));
}

#[test]
fn successful_usage_refresh_replaces_stale_subscription_plan() {
    let mut app = fixture();
    let id = app.rows[0].id.clone();
    app.rows[0].plan = Some("plus".into());
    app.rows[0].active_until = Some("2026-12-31".into());
    let (tx, requests) = mpsc::channel();
    app.tx = tx;
    let (results, rx) = mpsc::channel();
    app.rx = rx;
    app.homes
        .insert(id.clone(), PathBuf::from("synthetic-home"));
    refresh_one(&mut app, 0);
    let request = requests.try_recv().unwrap();
    results
        .send(Message::Usage {
            id: request.id,
            result: Ok(usage::Usage {
                plan: Some("free".into()),
                ..Default::default()
            }),
        })
        .unwrap();
    drain(&mut app);
    let row = app.rows.iter().find(|row| row.id == id).unwrap();
    assert_eq!(row.plan.as_deref(), Some("free"));
    assert_eq!(row.active_until, None);
}

#[test]
fn every_returned_quota_window_fits_both_panels_and_plan_labels_use_categories() {
    let mut app = fixture();
    app.rows[0].quotas = vec![
        usage::QuotaWindow {
            limit: "Codex".into(),
            duration_minutes: Some(60),
            remaining: Some(80),
            resets_at: Some(now_epoch() + 3600),
            period_label: None,
            detail: None,
        },
        usage::QuotaWindow {
            limit: "Codex".into(),
            duration_minutes: Some(240),
            remaining: Some(70),
            resets_at: Some(now_epoch() + 3600),
            period_label: None,
            detail: None,
        },
        usage::QuotaWindow {
            limit: "Codex".into(),
            duration_minutes: Some(1440),
            remaining: Some(60),
            resets_at: Some(now_epoch() + 3600),
            period_label: None,
            detail: None,
        },
        usage::QuotaWindow {
            limit: "Codex".into(),
            duration_minutes: None,
            remaining: Some(68),
            resets_at: Some(now_epoch() + 86400),
            period_label: Some("用量上限".into()),
            detail: Some("已用 8000 / 25000".into()),
        },
        usage::QuotaWindow {
            limit: "Codex".into(),
            duration_minutes: None,
            remaining: None,
            resets_at: None,
            period_label: Some("Credits".into()),
            detail: Some("12.50 credits".into()),
        },
        usage::QuotaWindow {
            limit: "Workspace".into(),
            duration_minutes: Some(4320),
            remaining: Some(50),
            resets_at: Some(now_epoch() + 3600),
            period_label: None,
            detail: None,
        },
        usage::QuotaWindow {
            limit: "Workspace".into(),
            duration_minutes: Some(10080),
            remaining: Some(40),
            resets_at: Some(now_epoch() + 3600),
            period_label: None,
            detail: None,
        },
    ];
    assert_eq!(visible_quota_windows(&app.rows[0]).len(), 2);
    assert_eq!(
        visible_quota_windows(&app.rows[0])
            .iter()
            .map(|window| window.duration_minutes)
            .collect::<Vec<_>>(),
        vec![Some(60), Some(240)]
    );
    assert_eq!(full_row_height(&app.rows[0]), DATA_ROW);
    app.rows[1].quotas = app.rows[0].quotas.clone();
    assert_eq!(compact_card_height(&app.rows[1]), 108);
    assert_eq!(plan_name("plus"), "Plus");
    assert_eq!(plan_name("free"), "Free");
    assert_eq!(plan_name("prolite"), "Pro");
    assert_eq!(plan_name("new_workspace_plan"), "其他");
    render(&app, "dynamic-quotas-full");
    app.compact_mode = true;
    render(&app, "dynamic-quotas-compact");
}

#[test]
fn refresh_settings_validate_cancel_and_persist_without_touching_user_files() {
    assert!(settings_ui::validate("1", "60").is_err());
    assert!(settings_ui::validate("121", "60").is_err());
    assert!(settings_ui::validate("5", "19").is_err());
    assert!(settings_ui::validate("5", "301").is_err());
    assert!(settings_ui::validate("", "60").is_err());
    assert_eq!(settings_ui::validate("2", "300").unwrap(), (2, 300));
    for invalid in ["", "0", "17", "-1", "1.5", "abc", "999999999999"] {
        assert!(settings_ui::validate_concurrency(invalid).is_err());
    }
    for valid in [1, 5, 16] {
        assert_eq!(
            settings_ui::validate_concurrency(&valid.to_string()).unwrap(),
            valid
        );
    }
    let old = parse_ui_settings(r#"{"masked":true,"compact_left":80}"#);
    assert_eq!((old.active_minutes, old.all_minutes), (5, 60));
    assert_eq!(old.close_action, CloseAction::Tray);
    assert_eq!(old.usage_concurrency, 5);
    for value in [0, 17] {
        let invalid = parse_ui_settings(&format!(r#"{{"usage_concurrency":{value}}}"#));
        assert_eq!(invalid.usage_concurrency, 5);
    }
    let unknown =
        parse_ui_settings(r#"{"active_minutes":7,"all_minutes":90,"close_action":"unknown"}"#);
    assert_eq!(unknown.close_action, CloseAction::Tray);
    assert_eq!(unknown.active_minutes, 7);
    let invalid = parse_ui_settings(r#"{"active_minutes":0,"all_minutes":900}"#);
    assert_eq!((invalid.active_minutes, invalid.all_minutes), (5, 60));
    let mut app = fixture();
    settings_ui::open(&mut app);
    app.settings.as_mut().unwrap().active = "9".into();
    app.settings.as_mut().unwrap().concurrency = "16".into();
    let exit = settings_ui::form_rects(&app)[6];
    settings_ui::clicked(&mut app, exit.left + 4, exit.top + 4);
    assert_eq!(
        app.settings.as_ref().unwrap().close_action,
        CloseAction::Exit
    );
    assert_eq!(app.close_action, CloseAction::Tray, "editing is not saving");
    settings_ui::close(&mut app);
    assert_eq!(app.refresh_active_minutes, 5);
    assert_eq!(
        app.usage_concurrency, 5,
        "cancel must not change the pool limit"
    );
    assert_eq!(app.close_action, CloseAction::Tray);
    let path = std::env::temp_dir().join(format!(
        "codex-ui-settings-{}-{}.json",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let previous = std::env::var_os("CODEX_SWITCH_UI_FILE");
    std::env::set_var("CODEX_SWITCH_UI_FILE", &path);
    settings_ui::open(&mut app);
    let form = app.settings.as_mut().unwrap();
    form.active = "7".into();
    form.all = "90".into();
    form.concurrency = "16".into();
    let exit = settings_ui::form_rects(&app)[6];
    settings_ui::clicked(&mut app, exit.left + 4, exit.top + 4);
    render(&app, "settings-exit-selected");
    settings_ui::save(&mut app);
    assert!(app.settings.is_none());
    assert_eq!(
        (app.refresh_active_minutes, app.refresh_all_minutes),
        (7, 90)
    );
    let saved = parse_ui_settings(&std::fs::read_to_string(&path).unwrap());
    assert_eq!((saved.active_minutes, saved.all_minutes), (7, 90));
    assert_eq!(saved.close_action, CloseAction::Exit);
    assert_eq!(saved.usage_concurrency, 16);
    assert_eq!(app.usage_concurrency, 16);
    assert_eq!(app.close_action, CloseAction::Exit);
    settings_ui::open(&mut app);
    assert_eq!(
        app.settings.as_ref().unwrap().close_action,
        CloseAction::Exit
    );
    assert_eq!(app.settings.as_ref().unwrap().concurrency, "16");
    let tray = settings_ui::form_rects(&app)[5];
    settings_ui::clicked(&mut app, tray.left + 4, tray.top + 4);
    assert_eq!(
        app.settings.as_ref().unwrap().close_action,
        CloseAction::Tray
    );
    settings_ui::save(&mut app);
    assert_eq!(
        parse_ui_settings(&std::fs::read_to_string(&path).unwrap()).close_action,
        CloseAction::Tray
    );
    settings_ui::open(&mut app);
    let previous_file = std::fs::read(&path).unwrap();
    app.settings.as_mut().unwrap().concurrency = "17".into();
    settings_ui::save(&mut app);
    assert!(app.settings.as_ref().unwrap().error.is_some());
    assert_eq!(app.usage_concurrency, 16);
    assert_eq!(std::fs::read(&path).unwrap(), previous_file);
    render(&app, "settings-invalid-concurrency");
    settings_ui::close(&mut app);
    std::fs::remove_file(&path).unwrap();
    if let Some(previous) = previous {
        std::env::set_var("CODEX_SWITCH_UI_FILE", previous);
    } else {
        std::env::remove_var("CODEX_SWITCH_UI_FILE");
    }
}

#[test]
fn full_and_compact_context_refresh_routes_only_the_selected_account() {
    for compact in [false, true] {
        let mut app = fixture();
        app.compact_mode = compact;
        let (tx, requests) = mpsc::channel();
        app.tx = tx;
        app.homes
            .insert(app.rows[1].id.clone(), PathBuf::from("synthetic-home"));
        let row = if compact {
            compact_layout(&app).cards[1]
        } else {
            layout(&app).rows[1]
        };
        right_clicked(&mut app, row.left + 8, row.top + 8);
        assert_eq!(app.context_row, Some(1));
        let menu = layout(&app);
        clicked(
            &mut app,
            menu.context_refresh.left + 8,
            menu.context_refresh.top + 8,
        );
        assert_eq!(requests.try_recv().unwrap().id, app.rows[1].id);
        assert!(requests.try_recv().is_err());
        finish_context_menu_motion(&mut app);
        assert!(app.rows[1].loading && app.context_row.is_none());
        right_clicked(&mut app, row.left + 8, row.top + 8);
        finish_context_menu_motion(&mut app);
        render(
            &app,
            if compact {
                "compact-context-refresh"
            } else {
                "full-context-menu"
            },
        );
        dismiss_menus(&mut app);
        assert!(app.context_row.is_none() && !app.add_menu);
    }
}

#[test]
fn compact_height_grows_to_800_and_only_the_list_scrolls() {
    let mut app = fixture();
    app.compact_mode = true;
    app.rows.truncate(1);
    let one = compact_height(&app);
    assert!(one < 400 && scrollbar(&app).is_none());
    app.rows.push(fixture().rows.remove(1));
    let two = compact_height(&app);
    assert!(two > one && two < 800 && scrollbar(&app).is_none());
    render(&app, "compact-two-accounts");
    many_rows(&mut app);
    assert_eq!(compact_height(&app), 800);
    let before = compact_layout(&app);
    let bar = scrollbar(&app).unwrap();
    assert!(bar.track.top >= COMPACT_HEADER && bar.track.bottom <= 800 - COMPACT_FOOTER);
    assert!(scrollbar_pressed(
        &mut app,
        bar.thumb.left,
        bar.thumb.top + 4
    ));
    drag_scrollbar(&mut app, 900);
    assert_eq!(app.compact_scroll, compact_max_scroll(&app));
    let after = compact_layout(&app);
    assert_eq!(before.add.top, after.add.top);
    assert_eq!(before.refresh_all.top, after.refresh_all.top);
    assert_eq!(before.close.top, after.close.top);
    assert!(compact_row_at(&app, 30, 100).is_none());
    assert!(
        account_at(&app, 30, 100).is_some(),
        "current account remains pinned"
    );
    app.scroll_drag = None;
    render(&app, "compact-scroll-800");
    app.compact_scroll = 0;
    app.scale = 1.0;
    update_compact_height_limit(&mut app, &box_rect(0, 0, 1366, 728));
    assert!(compact_height(&app) <= 728 - 16);
    assert!(scrollbar(&app).is_some());
    assert_eq!(
        fitted_scale(96, 1366, 728, true),
        1.0,
        "short panels retain normal width/font size"
    );
    render(&app, "compact-small-work-area");
}

#[test]
fn context_menu_keeps_the_account_highlight_when_pointer_moves_to_menu() {
    for compact in [false, true] {
        let mut app = fixture();
        app.compact_mode = compact;
        let row = if compact {
            compact_layout(&app).cards[1]
        } else {
            layout(&app).rows[1]
        };
        update_pointer_hover(&mut app, row.left + 8, row.top + 8);
        right_clicked(&mut app, row.left + 8, row.top + 8);
        let menu = layout(&app);
        update_pointer_hover(
            &mut app,
            menu.context_delete.right - 8,
            menu.context_delete.bottom - 8,
        );
        if compact {
            assert_eq!(app.compact_hover, Some(CompactHit::Card(1)));
        } else {
            assert_eq!(app.hover_row, Some(1));
        }
        update_pointer_hover(&mut app, 2, 2);
        if compact {
            assert_eq!(app.compact_hover, Some(CompactHit::Card(1)));
        } else {
            assert_eq!(app.hover_row, Some(1));
        }
        finish_context_menu_motion(&mut app);
        render(
            &app,
            if compact {
                "compact-context-highlight"
            } else {
                "full-context-highlight"
            },
        );
        dismiss_menus(&mut app);
        update_pointer_hover(&mut app, 2, 2);
        assert!(app.compact_hover.is_none() && app.hover_row.is_none());
    }
}

#[test]
fn close_button_hides_both_views_to_tray_and_tray_click_restores_the_mode() {
    for compact in [false, true] {
        let mut app = fixture();
        app.compact_mode = compact;
        assert_eq!(app.close_action, CloseAction::Tray);
        app.confirm = Some((Confirm::Switch, app.rows[1].id.clone()));
        let close = if compact {
            compact_layout(&app).close
        } else {
            layout(&app).close
        };
        clicked(&mut app, close.left + 4, close.top + 4);
        assert!(app.tray_hidden && !app.visible && app.anim.is_none());
        tick(&mut app);
        assert!(
            app.tray_hidden && !app.visible,
            "edge hot zone must not wake a tray-hidden window"
        );
        toggle_visibility(&mut app);
        assert!(!app.tray_hidden && app.visible);
        assert_eq!(app.compact_mode, compact);
        assert!(
            !app.dock_wait_for_pointer,
            "undocked compact mode has no edge auto-hide"
        );
        assert!(
            app.confirm.is_some(),
            "hiding the window must not execute a pending confirmation"
        );
        assert!(app.switch_rx.try_recv().is_err());
    }
}

#[test]
fn quota_tracks_and_warning_text_follow_remaining_in_all_three_views() {
    let mut app = fixture();
    let graphics = Graphics::new().unwrap();
    let fonts = app.fonts.as_ref().unwrap();
    for (value, expected) in [
        (0, QUOTA_RED),
        (1, QUOTA_RED),
        (9, QUOTA_RED),
        (10, QUOTA_ORANGE),
        (20, QUOTA_ORANGE),
        (29, QUOTA_ORANGE),
        (30, MUTED),
        (31, MUTED),
        (100, MUTED),
    ] {
        app.rows[0].five_hour = Some(value);
        app.rows[0].weekly = Some(value);
        let row = &app.rows[0];
        assert_eq!(quota_color(row, Some(value)), expected);
        for (compact, thin) in [(false, false), (true, false), (true, true)] {
            let width = 180;
            let height = 48;
            let pixels = graphics
                .render_bitmap(width, height, 1.0, |canvas| {
                    canvas.fill(&box_rect(0, 0, width as i32, height as i32), CARD, 1.0);
                    if thin {
                        visual::thin_quota(canvas, fonts, box_rect(0, 0, 180, 40), row, false);
                    } else {
                        visual::quota(canvas, fonts, box_rect(0, 0, 180, 44), row, false, compact);
                    }
                })
                .unwrap();
            let is_color = |pixel: &[u8], color: u32| {
                let channels = [(color >> 16) as u8, (color >> 8) as u8, color as u8];
                pixel[..3]
                    .iter()
                    .zip(channels)
                    .all(|(a, b)| a.abs_diff(b) <= 3)
            };
            let text_height = if compact { 20 } else { 24 };
            let text = &pixels[..(width * text_height * 4) as usize];
            assert!(
                text.chunks_exact(4).any(|p| is_color(p, expected)),
                "quota text must use its default or warning color at {value}%"
            );
            let left_has_color = text
                .chunks_exact(4)
                .enumerate()
                .any(|(i, p)| i % (width as usize) < 85 && is_color(p, expected));
            let right_has_color = text
                .chunks_exact(4)
                .enumerate()
                .any(|(i, p)| i % (width as usize) >= 95 && is_color(p, expected));
            assert!(
                left_has_color && right_has_color,
                "the whole quota line shares its text color"
            );
            let track_top = if compact { 24 } else { 31 };
            let track_height = 6;
            let bar = &pixels[(width * track_top * 4) as usize
                ..(width * (track_top + track_height) * 4) as usize];
            if value == 0 {
                assert!(
                    !bar.chunks_exact(4)
                        .any(|p| [QUOTA_FILL, QUOTA_ORANGE, QUOTA_RED]
                            .iter()
                            .any(|&color| is_color(p, color))),
                    "zero is an empty track"
                );
            } else if value >= 5 {
                assert!(
                    bar.chunks_exact(4)
                        .any(|p| is_color(p, quota_fill_color(value))),
                    "progress fill must follow the 9/10 and 29/30 boundaries"
                );
            }
        }
    }
}

#[test]
fn missing_loading_and_failed_quotas_never_use_stale_colored_values() {
    let mut row = fixture().rows.remove(0);
    for state in 0..3 {
        row.loading = state == 1;
        row.error = if state == 2 {
            Some("synthetic failure".into())
        } else {
            None
        };
        row.five_hour = if state == 0 { None } else { Some(1) };
        assert_eq!(quota_color(&row, row.five_hour), MUTED);
        let graphics = Graphics::new().unwrap();
        let app = fixture();
        let fonts = app.fonts.as_ref().unwrap();
        for thin in [false, true] {
            let pixels = graphics
                .render_bitmap(180, 48, 1.0, |canvas| {
                    canvas.fill(&box_rect(0, 0, 180, 48), CARD, 1.0);
                    if thin {
                        visual::thin_quota(canvas, fonts, box_rect(0, 0, 180, 40), &row, false);
                    } else {
                        visual::quota(canvas, fonts, box_rect(0, 0, 180, 44), &row, false, false);
                    }
                })
                .unwrap();
            assert!(
                pixels
                    .chunks_exact(4)
                    .all(|p| p[0].abs_diff(p[1]) < 20 && p[1].abs_diff(p[2]) < 20),
                "unknown data has only neutral text and an empty gray track"
            );
        }
    }
}

#[test]
fn offscreen_quota_boundaries_and_explicit_outer_shadow() {
    let mut app = fixture();
    app.rows.clear();
    for (i, value) in [
        Some(100),
        Some(30),
        Some(29),
        Some(10),
        Some(9),
        Some(1),
        Some(0),
        None,
    ]
    .into_iter()
    .enumerate()
    {
        let mut row = fixture().rows.remove(0);
        row.id = format!("boundary-{i}");
        row.label = format!(
            "quota-{}@example.com",
            value.map(|v| v.to_string()).unwrap_or("unknown".into())
        );
        row.five_hour = value;
        row.weekly = value;
        row.is_active = i == 6;
        app.rows.push(row);
    }
    render_with_shadow(&app, "full-quota-colors-shadow", 1.0);
    app.compact_mode = true;
    render_with_shadow(&app, "compact-quota-colors-shadow", 1.0);
    app.compact_scroll = compact_max_scroll(&app);
    render_with_shadow(&app, "compact-zero-unknown-shadow", 1.0);
    for scale in [1.25, 1.5, 2.0] {
        render_with_shadow(
            &app,
            &format!("compact-shadow-{}", (scale * 100.0) as u32),
            scale,
        );
    }
}

#[test]
fn presentation_size_switches_restore_each_panels_docking_and_preserve_the_full_height() {
    let mut app = fixture();
    app.full_height = 480;
    let full = layout(&app);
    clicked(&mut app, full.shrink.left + 4, full.shrink.top + 4);
    assert!(app.compact_mode && !app.docked && app.visible);
    assert_eq!(app.full_height, 480);
    let panel = compact_layout(&app);
    clicked(&mut app, panel.expand.left + 4, panel.expand.top + 4);
    assert!(!app.compact_mode && !app.docked && app.visible);
    assert_eq!(app.full_height, 480);
    for compact in [false, true] {
        // Start each scenario with two previously undocked panels.
        app.full_panel.docked = false;
        app.compact_panel.docked = false;
        app.docked = false;
        set_compact_mode(&mut app, compact);
        toggle_dock(&mut app);
        assert!(app.docked && !app.visible);
        assert_eq!(app.compact_mode, compact);
        let size = window_dimensions(&app);
        assert_eq!(size.0, if compact { COMPACT_WIDTH } else { WIDTH });
        slide_down(&mut app);
        assert!(app.visible && app.docked);
        let control = if compact {
            compact_layout(&app).expand
        } else {
            layout(&app).shrink
        };
        clicked(&mut app, control.left + 4, control.top + 4);
        assert_eq!(app.compact_mode, !compact);
        assert!(!app.docked && app.visible && app.anim.is_none());
        assert_eq!(app.full_height, 480);
        set_compact_mode(&mut app, compact);
        assert!(app.docked && !app.visible && !app.dock_wait_for_pointer);
        assert_eq!(app.full_height, 480);
    }
}

#[test]
fn restored_positions_use_the_target_panels_coordinates_and_fit_changed_work_areas() {
    let work = box_rect(0, 40, 2400, 1400);
    assert_eq!(
        restored_panel_position(Some((600, 300)), &work, WIDTH, 480, false),
        (600, 300)
    );
    assert_eq!(
        restored_panel_position(Some((1500, 80)), &work, COMPACT_WIDTH, 600, false),
        (1500, 80)
    );
    assert_eq!(
        restored_panel_position(Some((1500, 80)), &work, COMPACT_WIDTH, 600, true),
        (1500, 40)
    );
    let left_monitor = box_rect(-1920, -120, 1920, 1080);
    assert_eq!(
        restored_panel_position(Some((-1600, 100)), &left_monitor, WIDTH, 480, false),
        (-1600, 100)
    );
    let smaller_work = box_rect(0, 40, 1280, 720);
    assert_eq!(
        restored_panel_position(Some((3000, -900)), &smaller_work, COMPACT_WIDTH, 600, false),
        (1280 - COMPACT_WIDTH, 40)
    );
    assert_eq!(
        restored_panel_position(
            Some((-3000, 2000)),
            &smaller_work,
            COMPACT_WIDTH,
            600,
            false
        ),
        (0, 160)
    );
    assert_eq!(
        restored_panel_position(None, &work, COMPACT_WIDTH, 600, false),
        ((2400 - COMPACT_WIDTH) / 2, 40)
    );
}

#[test]
fn native_position_capture_uses_the_window_and_keeps_hidden_dock_coordinates_separate() {
    // Only a synthetic, permanently hidden STATIC window. No app entry point,
    // workers, timer, account files or real client are involved.
    unsafe {
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            to_wide("STATIC").as_ptr(),
            to_wide("synthetic panel placement").as_ptr(),
            windows_sys::Win32::UI::WindowsAndMessaging::WS_POPUP,
            600,
            300,
            WIDTH,
            480,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(std::ptr::null()),
            std::ptr::null(),
        );
        assert!(!hwnd.is_null());
        let mut app = fixture();
        app.hwnd = hwnd;
        assert_eq!(current_panel_placement(&app).origin, Some((600, 300)));
        app.full_panel = current_panel_placement(&app);
        SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            1500,
            80,
            COMPACT_WIDTH,
            600,
            SWP_NOACTIVATE | SWP_NOZORDER,
        );
        app.compact_mode = true;
        assert_eq!(current_panel_placement(&app).origin, Some((1500, 80)));
        app.compact_panel = current_panel_placement(&app);
        app.docked = true;
        app.dock_return = Some((1500, 80));
        app.compact_left = 1450;
        app.dock_work = Some(box_rect(0, 40, 2400, 1400));
        SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            1450,
            -560,
            0,
            0,
            SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER,
        );
        let saved = app_settings(&app);
        assert_eq!(saved.full_panel.origin, Some((600, 300)));
        assert_eq!(saved.compact_panel.origin, Some((1500, 80)));
        assert_eq!(saved.compact_panel.dock_anchor, Some((1450, 40)));
        assert_ne!(saved.compact_panel.origin, Some((1450, -560)));
        assert_eq!(
            windows_sys::Win32::UI::WindowsAndMessaging::IsWindowVisible(hwnd),
            0
        );
        DestroyWindow(hwnd);
    }
}

#[test]
fn panel_positions_and_dock_anchors_survive_round_trips_and_settings_serialization() {
    let mut app = fixture();
    app.full_height = 480;
    app.full_panel.origin = Some((600, 300));
    app.compact_panel.origin = Some((1500, 80));
    app.compact_panel.dock_anchor = Some((1500, 40));
    app.compact_panel.docked = true;
    set_compact_mode(&mut app, true);
    assert!(app.compact_mode && app.docked && !app.visible);
    assert_eq!(app.dock_return, Some((1500, 80)));
    // The panel is hidden/animating when switching away. Its offscreen position
    // must never replace its return position or hot zone.
    app.visible = false;
    app.compact_left = 1480;
    app.dock_work = Some(box_rect(0, 40, 2400, 1400));
    set_compact_mode(&mut app, false);
    assert!(!app.docked && app.visible);
    assert_eq!(current_panel_placement(&app).origin, Some((600, 300)));
    assert_eq!(app.compact_panel.origin, Some((1500, 80)));
    assert_eq!(app.compact_panel.dock_anchor, Some((1480, 40)));
    // Both panels can independently stay docked.
    app.docked = true;
    app.dock_return = Some((600, 300));
    app.compact_left = 500;
    app.dock_work = Some(box_rect(0, 40, 2400, 1400));
    set_compact_mode(&mut app, true);
    assert!(app.docked && !app.visible && !app.dock_wait_for_pointer);
    let work = box_rect(0, 40, 2400, 1400);
    let bounds = box_rect(1480, 40, COMPACT_WIDTH, compact_height(&app));
    slide_down(&mut app);
    assert_eq!(
        dock_pointer_action(&mut app, 20, 1000, &bounds, &work),
        DockAction::Hide
    );
    assert_eq!(
        dock_pointer_action(&mut app, 1490, 60, &bounds, &work),
        DockAction::None
    );
    assert_eq!(
        dock_pointer_action(&mut app, 20, 1000, &bounds, &work),
        DockAction::Hide
    );
    let saved = app_settings(&app);
    let reloaded = parse_ui_settings(&serde_json::to_string(&saved).unwrap());
    assert_eq!(reloaded.full_panel, saved.full_panel);
    assert_eq!(reloaded.compact_panel, saved.compact_panel);
    assert!(reloaded.full_panel.docked && reloaded.compact_panel.docked);
    assert_eq!(reloaded.full_panel.origin, Some((600, 300)));
    assert_eq!(reloaded.compact_panel.origin, Some((1500, 80)));
    toggle_dock(&mut app);
    assert!(!app.docked);
    set_compact_mode(&mut app, false);
    assert!(app.docked && !app.visible);
    assert_eq!(app.dock_return, Some((600, 300)));
    set_compact_mode(&mut app, true);
    assert!(!app.docked && app.visible);
    assert_eq!(app.full_height, 480);
    let old = parse_ui_settings(r#"{"compact_left":80,"masked":true}"#);
    assert_eq!(old.full_panel, PanelPlacement::default());
    assert_eq!(old.compact_panel, PanelPlacement::default());
}

#[test]
fn switching_to_either_docked_panel_hides_immediately_without_pointer_entry() {
    let work = box_rect(0, 40, 2400, 1400);
    for compact in [false, true] {
        let mut app = fixture();
        app.compact_mode = !compact;
        let placement = PanelPlacement {
            origin: Some((600, 300)),
            dock_anchor: Some((500, 40)),
            docked: true,
        };
        if compact {
            app.compact_panel = placement;
        } else {
            app.full_panel = placement;
        }
        set_compact_mode(&mut app, compact);
        // A null HWND completes slide_up synchronously. No pointer event is
        // delivered between the size switch and this check.
        assert!(app.docked && !app.visible && !app.dock_wait_for_pointer);
        assert_eq!(app.dock_return, placement.origin);
        assert_eq!(app.compact_mode, compact);
        app.compact_left = 500;
        let bounds = box_rect(
            500,
            40,
            window_dimensions(&app).0,
            window_dimensions(&app).1,
        );
        assert_eq!(
            dock_pointer_action(&mut app, 510, 40, &bounds, &work),
            DockAction::Show
        );
        slide_down(&mut app);
        assert!(app.visible && app.docked);
        assert_eq!(
            dock_pointer_action(&mut app, 20, 1000, &bounds, &work),
            DockAction::Hide
        );
    }
}

#[test]
fn both_dock_buttons_hide_and_restore_the_same_mode_with_the_right_hot_zone() {
    let work = box_rect(100, 40, 2400, 1400);
    for compact in [false, true] {
        let mut app = fixture();
        app.compact_mode = compact;
        app.compact_left = 500;
        let control = if compact {
            compact_layout(&app).pin
        } else {
            layout(&app).pin
        };
        clicked(&mut app, control.left + 4, control.top + 4);
        assert!(app.docked && !app.visible);
        assert_eq!(app.compact_mode, compact);
        let (width, height) = window_dimensions(&app);
        let bounds = box_rect(500, 40, width, height);
        // Full mode's hot zone includes places beyond the small panel's width.
        assert_eq!(
            dock_pointer_action(&mut app, 500 + width - 1, 40, &bounds, &work),
            DockAction::Show
        );
        assert_eq!(
            dock_pointer_action(&mut app, 500 + width + 1, 40, &bounds, &work),
            DockAction::None
        );
        slide_down(&mut app);
        assert!(app.visible && app.docked);
        assert_eq!(app.compact_mode, compact);
        assert_eq!(
            dock_pointer_action(&mut app, 520, 80, &bounds, &work),
            DockAction::None
        );
        assert_eq!(
            dock_pointer_action(&mut app, 20, 80, &bounds, &work),
            DockAction::Hide
        );
        app.confirm = Some((Confirm::Switch, app.rows[1].id.clone()));
        assert_eq!(
            dock_pointer_action(&mut app, 20, 80, &bounds, &work),
            DockAction::None
        );
        app.confirm = None;
        toggle_dock(&mut app);
        assert!(!app.docked && app.visible);
        assert_eq!(app.compact_mode, compact);
        assert_eq!(
            dock_pointer_action(&mut app, 20, 80, &bounds, &work),
            DockAction::None
        );
        render_with_shadow(
            &app,
            if compact {
                "compact-undocked"
            } else {
                "full-undocked"
            },
            1.0,
        );
        app.docked = true;
        render_with_shadow(
            &app,
            if compact {
                "compact-docked-icon"
            } else {
                "full-docked-icon"
            },
            1.0,
        );
    }
}

#[test]
fn docking_survives_tray_restore_without_changing_the_mode() {
    for compact in [false, true] {
        let mut app = fixture();
        app.compact_mode = compact;
        toggle_dock(&mut app);
        hide_to_tray(&mut app);
        assert!(app.tray_hidden && app.docked);
        toggle_visibility(&mut app);
        assert!(!app.tray_hidden && app.docked && app.visible && app.dock_wait_for_pointer);
        assert_eq!(app.compact_mode, compact);
        let work = box_rect(0, 0, 2400, 1400);
        let bounds = box_rect(0, 0, window_dimensions(&app).0, window_dimensions(&app).1);
        assert_eq!(
            dock_pointer_action(&mut app, 2300, 1300, &bounds, &work),
            DockAction::None
        );
        assert_eq!(
            dock_pointer_action(&mut app, 20, 20, &bounds, &work),
            DockAction::None
        );
        assert!(!app.dock_wait_for_pointer);
        assert_eq!(
            dock_pointer_action(&mut app, 2300, 1300, &bounds, &work),
            DockAction::Hide
        );
    }
}

#[test]
fn mode_and_dock_hit_targets_do_not_overlap_and_small_footer_controls_stay_fixed() {
    let mut app = fixture();
    let l = layout(&app);
    assert!(l.shrink.right < l.refresh_all.left);
    assert!(l.refresh_all.right < l.privacy.left);
    assert!(l.privacy.right < l.add.left);
    app.compact_mode = true;
    let l = compact_layout(&app);
    assert!(l.expand.right < l.pin.left && l.pin.right < l.close.left);
    assert!(l.refresh_all.top >= compact_height(&app) - COMPACT_FOOTER);
    assert!(l.privacy.top == l.refresh_all.top && l.add.top == l.privacy.top);
    assert!(l.add.right < l.refresh_all.left && l.refresh_all.right < l.privacy.left);
    for (rect, hit) in [
        (l.expand, CompactHit::Expand),
        (l.pin, CompactHit::Dock),
        (l.close, CompactHit::Close),
        (l.refresh_all, CompactHit::Refresh),
        (l.privacy, CompactHit::Privacy),
    ] {
        assert_eq!(compact_hit_at(&app, rect.left + 4, rect.top + 4), Some(hit));
    }
}

#[test]
fn queued_switch_message_is_exact_in_full_view_and_invisible_in_compact_view() {
    let mut app = fixture();
    app.compact_mode = true;
    let graphics = Graphics::new().unwrap();
    let draw = |app: &App| {
        graphics
            .render_bitmap(
                COMPACT_WIDTH as u32,
                compact_height(app) as u32,
                1.0,
                |canvas| paint(app, canvas, COMPACT_WIDTH, compact_height(app)),
            )
            .unwrap()
    };
    let before = draw(&app);
    app.switch_tx
        .send(Ok(SwitchNotice {
            message: QUEUED_SWITCH_NOTICE.into(),
            finished: false,
        }))
        .unwrap();
    assert!(drain(&mut app));
    assert_eq!(
        app.notice.as_deref(),
        Some("正在切号，等待当前对话结束后自动切换")
    );
    assert!(app.busy.is_some());
    assert_eq!(
        before,
        draw(&app),
        "compact view does not show busy/queued text"
    );
    render(&app, "compact-queued-no-notice");
    app.compact_mode = false;
    render(&app, "full-queued-notice");
}

#[test]
fn refresh_all_manual_auto_and_reloaded_rows_share_one_inflight_query_per_account() {
    let mut app = fixture();
    let (tx, requests) = mpsc::channel();
    let (results, rx) = mpsc::channel();
    app.tx = tx;
    app.rx = rx;
    for row in &app.rows {
        app.homes.insert(
            row.id.clone(),
            PathBuf::from(format!("isolated-{}", row.id)),
        );
    }
    // Startup queries are not a manual batch, but Refresh All joins them.
    for i in 0..app.rows.len() {
        assert!(queue_usage(&mut app, i));
    }
    let queued: Vec<_> = requests.try_iter().collect();
    assert_eq!(queued.len(), app.rows.len());
    refresh_all_rows(&mut app);
    refresh_active_row(&mut app);
    refresh_one(&mut app, 1);
    refresh_all_rows(&mut app);
    assert!(
        requests.try_recv().is_err(),
        "repeated clicks/timers must not spawn duplicate profile queries"
    );
    assert_eq!(app.refresh_pending.len(), app.rows.len());
    // Store reload creates fresh RowViews while in-flight requests remain valid.
    app.rows = fixture().rows;
    for i in 0..app.rows.len() {
        assert!(queue_usage(&mut app, i));
    }
    assert!(
        requests.try_recv().is_err(),
        "reloading rows must not bypass request deduplication"
    );
    assert!(app.rows.iter().all(|r| r.loading));
    for (step, index) in [3, 1, 0, 2].into_iter().enumerate() {
        let result = if index == 1 {
            Err("synthetic single-account error".into())
        } else {
            Ok(usage::Usage {
                five_hour_remaining: Some(70),
                weekly_remaining: Some(80),
                ..Default::default()
            })
        };
        results
            .send(Message::Usage {
                id: app.rows[index].id.clone(),
                result,
            })
            .unwrap();
        assert!(drain(&mut app));
        assert!(!app.rows[index].loading);
        assert_eq!(app.usage_pending.len(), app.rows.len() - step - 1);
        if index == 1 {
            assert!(app.rows[index].error.is_some());
        } else {
            assert_eq!(app.rows[index].five_hour, Some(70));
        }
        if step < 3 {
            assert_eq!(app.notice.as_deref(), Some("正在刷新全部账号"));
        }
    }
    assert!(app.refresh_pending.is_empty() && app.usage_pending.is_empty());
    assert_eq!(app.notice.as_deref(), Some("刷新失败，请检查账号状态"));
    // Once the previous request completes the account is refreshable again.
    refresh_one(&mut app, 1);
    assert_eq!(requests.try_recv().unwrap().id, app.rows[1].id);
}

#[test]
fn concurrent_refresh_reports_success_only_after_the_last_account_and_handles_shutdown() {
    let mut app = fixture();
    let (tx, requests) = mpsc::channel();
    let (results, rx) = mpsc::channel();
    app.tx = tx;
    app.rx = rx;
    for row in &app.rows {
        app.homes.insert(
            row.id.clone(),
            PathBuf::from(format!("isolated-{}", row.id)),
        );
    }
    refresh_all_rows(&mut app);
    let mut queued: Vec<_> = requests.try_iter().collect();
    queued.reverse();
    for (i, request) in queued.into_iter().enumerate() {
        results
            .send(Message::Usage {
                id: request.id,
                result: Ok(usage::Usage::default()),
            })
            .unwrap();
        drain(&mut app);
        assert_eq!(
            app.notice.as_deref(),
            Some(if i + 1 == app.rows.len() {
                "刷新成功"
            } else {
                "正在刷新全部账号"
            })
        );
    }
    assert!(app.usage_pending.is_empty());
    drop(requests);
    refresh_one(&mut app, 0);
    assert!(!app.rows[0].loading);
    assert!(app.usage_pending.is_empty() && app.refresh_pending.is_empty());
    assert_eq!(app.notice.as_deref(), Some("刷新失败，刷新服务不可用"));
}

#[test]
fn update_dialog_fits_both_views_and_never_obscures_settings_actions() {
    for compact in [false, true] {
        let mut app = fixture();
        app.compact_mode = compact;
        app.updates.checker.pending = Some(("0.5.0".into(), false));
        assert!(updates_ui::tick(&mut app));
        assert!(!app.updates.dialog.as_ref().unwrap().ignore);
        let [dialog, check, cancel, ok] = updates_ui::rects(&app);
        let width = if compact { COMPACT_WIDTH } else { WIDTH };
        let height = if compact {
            compact_height(&app)
        } else {
            app.full_height
        };
        assert!(
            dialog.left >= 0 && dialog.right <= width && dialog.top >= 0 && dialog.bottom <= height
        );
        assert!(check.right <= cancel.left && cancel.right < ok.left);
        assert_eq!(check.top, cancel.top);
        assert_eq!(cancel.top, ok.top);
        render(
            &app,
            if compact {
                "compact-update-dialog"
            } else {
                "full-update-dialog"
            },
        );
        updates_ui::clicked(&mut app, check.left + 5, check.top + 10);
        assert!(app.updates.dialog.as_ref().unwrap().ignore);
        // Uncheck before cancel so this pure UI fixture never persists user settings.
        updates_ui::clicked(&mut app, check.left + 5, check.top + 10);
        updates_ui::clicked(&mut app, cancel.left + 4, cancel.top + 4);
        assert!(app.updates.dialog.is_none());
        app.updates.checker.pending = Some(("0.6.0".into(), false));
        app.busy = Some("synthetic switch".into());
        updates_ui::tick(&mut app);
        assert!(app.updates.dialog.is_none());
        app.busy = None;
        app.tray_hidden = true;
        updates_ui::tick(&mut app);
        assert!(app.updates.dialog.is_none());
    }
    let mut app = fixture();
    settings_ui::open(&mut app);
    let rects = settings_ui::form_rects(&app);
    assert!(
        rects[8].right < rects[9].left
            && rects[9].right < rects[3].left
            && rects[3].right < rects[4].left
    );
    assert_eq!(rects[8].top - rects[5].bottom, 30);
    assert_eq!(rects[6].left - rects[5].right, 12);
    for pair in [rects[1], rects[2], rects[7], rects[5]].windows(2) {
        assert_eq!(pair[1].top - pair[0].bottom, 18);
    }
    for (status, name) in [
        (crate::update::Status::Idle, "settings-check-idle"),
        (crate::update::Status::Checking, "settings-check-running"),
        (crate::update::Status::Latest, "settings-check-latest"),
        (crate::update::Status::Failed, "settings-check-failed"),
    ] {
        app.updates.checker.status = status;
        render(&app, name);
    }
    app.updates.checker.pending = Some(("0.5.0".into(), false));
    updates_ui::tick(&mut app);
    assert!(
        app.updates.dialog.is_none(),
        "automatic checks defer during settings editing"
    );
    app.updates.checker.pending = Some(("0.5.0".into(), true));
    updates_ui::tick(&mut app);
    assert!(
        app.updates.dialog.is_some(),
        "manual result opens above settings"
    );
    render(&app, "settings-update-dialog");
    assert!(updates_ui::keyboard(&mut app, 27));
    assert!(app.updates.dialog.is_none());
    assert!(app.settings.is_some());
    app.full_height = MIN_HEIGHT;
    app.updates.checker.pending = Some(("0.5.0".into(), true));
    updates_ui::tick(&mut app);
    render(&app, "settings-update-350");
}

#[test]
fn settings_website_opens_the_official_url_without_saving_or_closing_the_form() {
    let mut app = fixture();
    settings_ui::open(&mut app);
    app.settings.as_mut().unwrap().active = "17".into();
    let area = settings_ui::form_rects(&app)[9];
    let mut opened = false;
    settings_ui::clicked_with_opener(&mut app, area.left + 4, area.top + 4, |url| {
        assert_eq!(url, "https://www.imtr.cn/codex-switch/");
        opened = true;
        Ok(())
    });
    assert!(opened);
    assert_eq!(app.settings.as_ref().unwrap().active, "17");
    assert_eq!(app.refresh_active_minutes, 5);
    settings_ui::clicked_with_opener(&mut app, area.left + 4, area.top + 4, |_| {
        Err(anyhow::anyhow!("synthetic browser failure"))
    });
    assert!(app
        .settings
        .as_ref()
        .unwrap()
        .error
        .as_ref()
        .unwrap()
        .contains("无法打开官方网站"));
    for height in [MIN_HEIGHT, 480, HEIGHT] {
        app.full_height = height;
        let rects = settings_ui::form_rects(&app);
        for index in [8, 9, 3, 4] {
            assert!(rects[index].left > rects[0].left && rects[index].right < rects[0].right);
            assert!(rects[index].top >= rects[0].top && rects[index].bottom < rects[0].bottom);
        }
    }
}

#[test]
fn reopening_settings_resets_feedback_and_detaches_late_check_results() {
    use crate::update::Status;
    let mut app = fixture();
    for status in [Status::Latest, Status::Failed] {
        settings_ui::open(&mut app);
        app.updates.checker.status = status;
        settings_ui::close(&mut app);
        settings_ui::open(&mut app);
        assert_eq!(app.updates.checker.status, Status::Idle);
        settings_ui::close(&mut app);
    }
    // Only synthetic worker responses: closing must neither restart checks nor
    // let the previous settings session change the reopened button's feedback.
    for failed in [false, true] {
        settings_ui::open(&mut app);
        let (release, gate) = mpsc::channel();
        let clock = app.updates.checker.last_auto;
        assert!(app.updates.checker.begin_with(true, move || {
            gate.recv().unwrap();
            if failed {
                anyhow::bail!("synthetic request failure");
            }
            Ok(env!("CARGO_PKG_VERSION").into())
        }));
        settings_ui::close(&mut app);
        settings_ui::open(&mut app);
        assert_eq!(app.updates.checker.status, Status::Idle);
        assert!(!app.updates.checker.job.as_ref().unwrap().manual);
        assert_eq!(app.updates.checker.last_auto, clock);
        release.send(()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while app.updates.checker.job.is_some() && Instant::now() < deadline {
            app.updates.checker.poll(Instant::now());
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(app.updates.checker.job.is_none());
        assert_eq!(app.updates.checker.status, Status::Idle);
        settings_ui::close(&mut app);
    }
    // A new explicit click can join the still-running request and gets its own
    // visible result; repeated clicks must preserve that original worker.
    settings_ui::open(&mut app);
    let (release, gate) = mpsc::channel();
    app.updates.checker.begin_with(true, move || {
        gate.recv().unwrap();
        Ok(env!("CARGO_PKG_VERSION").into())
    });
    let started = app.updates.checker.job.as_ref().unwrap().started;
    settings_ui::close(&mut app);
    settings_ui::open(&mut app);
    updates_ui::manual(&mut app);
    updates_ui::manual(&mut app);
    assert_eq!(app.updates.checker.status, Status::Checking);
    assert!(app.updates.checker.job.as_ref().unwrap().manual);
    assert_eq!(app.updates.checker.job.as_ref().unwrap().started, started);
    release.send(()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    while app.updates.checker.job.is_some() && Instant::now() < deadline {
        app.updates.checker.poll(Instant::now());
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(app.updates.checker.job.is_none());
    assert_eq!(app.updates.checker.status, Status::Latest);
    settings_ui::close(&mut app);
}

#[test]
fn modal_settings_fades_keep_content_until_close_and_block_clicks_during_transition() {
    let mut app = fixture();
    app.dialog_motion.enabled = true;
    settings_ui::open(&mut app);
    assert!(app.settings.is_some() && app.dialog_motion.animating());
    let cancel = settings_ui::form_rects(&app)[3];
    clicked(&mut app, cancel.left + 4, cancel.top + 4);
    assert!(app.settings.is_some());
    dialogs_ui::phase_for_test(&mut app, dialogs_ui::Kind::Settings, 80);
    let alpha = app.dialog_motion.opacity(dialogs_ui::Kind::Settings);
    assert!(alpha > 0.45 && alpha < 0.65);
    render(&app, "settings-fade-in-half");
    let graphics = Graphics::new().unwrap();
    let pixels = |app: &App| {
        graphics
            .render_bitmap(WIDTH as u32, HEIGHT as u32, 1.0, |canvas| {
                paint(app, canvas, WIDTH, HEIGHT)
            })
            .unwrap()
    };
    let half = pixels(&app);
    dialogs_ui::finish_for_test(&mut app);
    assert!(!app.dialog_motion.animating());
    assert_eq!(app.dialog_motion.opacity(dialogs_ui::Kind::Settings), 1.0);
    render(&app, "settings-fade-open");
    let open = pixels(&app);
    // An unobstructed point outside the dialog sees the dimming fade too.
    let sample = ((100 * WIDTH + 10) * 4) as usize;
    assert!(
        half[sample] > open[sample] + 10,
        "actual D2D group opacity must change the rendered pixels"
    );
    app.settings.as_mut().unwrap().active = "17".into();
    settings_ui::close(&mut app);
    assert!(app.settings.is_some() && app.dialog_motion.closing(dialogs_ui::Kind::Settings));
    assert_eq!(app.settings.as_ref().unwrap().active, "17");
    dialogs_ui::phase_for_test(&mut app, dialogs_ui::Kind::Settings, 80);
    let alpha = app.dialog_motion.opacity(dialogs_ui::Kind::Settings);
    assert!(alpha > 0.35 && alpha < 0.55);
    render(&app, "settings-fade-out-half");
    settings_ui::close(&mut app);
    assert!(app.dialog_motion.opacity(dialogs_ui::Kind::Settings) <= alpha);
    dialogs_ui::finish_for_test(&mut app);
    assert!(app.settings.is_none() && !app.dialog_motion.animating());
    assert_eq!(
        app.refresh_active_minutes, 5,
        "cancel does not save edited settings"
    );
    render(&app, "settings-fade-closed");
}

#[test]
fn switch_modal_stays_open_while_queued_blocks_duplicate_actions_and_fades_only_after_success() {
    for compact in [false, true] {
        let mut app = fixture();
        app.compact_mode = compact;
        app.dialog_motion.enabled = true;
        let id = app.rows[1].id.clone();
        open_confirmation(&mut app, Confirm::Switch, id.clone());
        dialogs_ui::phase_for_test(&mut app, dialogs_ui::Kind::Confirm, 80);
        render(
            &app,
            if compact {
                "compact-confirm-fade-half"
            } else {
                "confirm-fade-half"
            },
        );
        assert!(
            !begin_switch_dialog(&mut app),
            "opening animation is not interactive"
        );
        dialogs_ui::finish_for_test(&mut app);
        assert!(begin_switch_dialog(&mut app));
        assert!(!begin_switch_dialog(&mut app));
        let rects = layout(&app);
        clicked(
            &mut app,
            rects.dialog_cancel.left + 4,
            rects.dialog_cancel.top + 4,
        );
        clicked(&mut app, rects.dialog_ok.left + 4, rects.dialog_ok.top + 4);
        assert_eq!(app.confirm, Some((Confirm::Switch, id.clone())));
        assert!(app.confirm_running);
        app.switch_tx
            .send(Ok(SwitchNotice {
                message: QUEUED_SWITCH_NOTICE.into(),
                finished: false,
            }))
            .unwrap();
        drain(&mut app);
        assert!(app.confirm_running && app.confirm.is_some());
        app.notice = Some("刷新成功".into());
        assert_eq!(app.confirm_progress.as_deref(), Some(QUEUED_SWITCH_NOTICE));
        render(
            &app,
            if compact {
                "compact-confirm-switching"
            } else {
                "confirm-switching"
            },
        );
        app.switch_tx
            .send(Err(
                "synthetic backend rejected switch; account unchanged".into()
            ))
            .unwrap();
        drain(&mut app);
        assert!(!app.confirm_running && app.confirm_error.is_some());
        assert!(app.confirm.is_some() && !app.dialog_motion.closing(dialogs_ui::Kind::Confirm));
        render(
            &app,
            if compact {
                "compact-confirm-switch-failed"
            } else {
                "confirm-switch-failed"
            },
        );
        assert!(begin_switch_dialog(&mut app));
        assert!(app.confirm_error.is_none());
        // Deliver the successful UI completion without reading real user files
        // or starting a worker. Actual authentication is covered by fake RPC tests.
        complete_switch_dialog(&mut app, None);
        assert!(app.confirm.is_some() && app.dialog_motion.closing(dialogs_ui::Kind::Confirm));
        assert!(!begin_switch_dialog(&mut app));
        dialogs_ui::phase_for_test(&mut app, dialogs_ui::Kind::Confirm, 80);
        render(
            &app,
            if compact {
                "compact-confirm-success-fade"
            } else {
                "confirm-success-fade"
            },
        );
        dialogs_ui::finish_for_test(&mut app);
        assert!(app.confirm.is_none() && !app.dialog_motion.animating());
        assert!(!app.confirm_running);
    }
}

#[test]
fn update_modal_fades_over_settings_and_restores_the_existing_form() {
    let mut app = fixture();
    app.dialog_motion.enabled = true;
    settings_ui::open(&mut app);
    dialogs_ui::finish_for_test(&mut app);
    app.settings.as_mut().unwrap().active = "9".into();
    app.updates.checker.pending = Some(("0.9.0".into(), true));
    updates_ui::tick(&mut app);
    assert!(app.updates.dialog.is_some() && app.dialog_motion.animating());
    dialogs_ui::phase_for_test(&mut app, dialogs_ui::Kind::Update, 80);
    render(&app, "update-fade-over-settings");
    assert!(updates_ui::keyboard(&mut app, 27));
    assert!(
        app.updates.dialog.is_some(),
        "opening transition consumes input"
    );
    dialogs_ui::finish_for_test(&mut app);
    updates_ui::keyboard(&mut app, 27);
    assert!(app.updates.dialog.is_some() && app.dialog_motion.closing(dialogs_ui::Kind::Update));
    dialogs_ui::finish_for_test(&mut app);
    assert!(app.updates.dialog.is_none() && app.settings.is_some());
    assert_eq!(app.settings.as_ref().unwrap().active, "9");
    assert!(!app.dialog_motion.animating());
}

#[test]
fn connection_badge_retries_on_request_in_both_states_and_coalesces_clicks() {
    for established in [false, true] {
        let mut app = fixture();
        app.connection_established = established;
        app.connection_probe_only = true;
        let area = layout(&app).connection;
        for scale in [1.0, 1.25, 1.5, 2.0] {
            app.scale = scale;
            let x = dip(&app, px(&app, area.left + 40));
            let y = dip(&app, px(&app, area.top + 10));
            assert!(clickable(&app, x, y));
            assert!(hover_item_at(&app, x, y) == Some(HoverItem::Connection));
            clicked(&mut app, x, y);
            assert!(!app.connection_probe_only);
            assert!(app.connection_check.is_some_and(|at| at <= Instant::now()));
            assert!(!app.connecting && app.busy.is_none());
        }
        app.scale = 1.0;
        app.hover_item = Some(HoverItem::Connection);
        render(
            &app,
            if established {
                "connection-button-ready"
            } else {
                "connection-button-retry"
            },
        );
        // Do not run tick or start a real worker. Simulate the dispatched
        // request: new clicks must not schedule another attempt during it.
        app.connecting = true;
        app.busy = Some("synthetic connection".into());
        app.connection_check = None;
        assert!(!clickable(&app, area.left + 40, area.top + 10));
        clicked(&mut app, area.left + 40, area.top + 10);
        assert!(app.connection_check.is_none());
        app.switch_tx
            .send(Err("synthetic manual failure".into()))
            .unwrap();
        drain(&mut app);
        assert!(app
            .notice
            .as_deref()
            .unwrap()
            .contains("synthetic manual failure"));
        assert!(app.connection_probe_only && app.connection_check.is_some());
        render(&app, "connection-button-failed");
        // A later explicit click can retry even after the timer has returned
        // to read-only health checking.
        clicked(&mut app, area.left + 40, area.top + 10);
        assert!(!app.connection_probe_only);
        settings_ui::open(&mut app);
        let pending = app.connection_check;
        clicked(&mut app, area.left + 40, area.top + 10);
        assert_eq!(app.connection_check, pending);
        assert!(app.settings.is_some());
    }
}

#[test]
fn failed_connection_keeps_readonly_health_checks_and_late_readiness_repairs_the_badge() {
    let mut app = fixture();
    app.connecting = true;
    app.connection_established = false;
    app.busy = Some("synthetic setup".into());
    app.switch_tx
        .send(Err("synthetic initialization timeout".into()))
        .unwrap();
    drain(&mut app);
    assert!(!app.connection_established && app.connection_probe_only);
    assert!(app.connection_check.is_some());
    render(&app, "connection-waiting");
    let failure_notice = app.notice.clone();
    // A periodic read-only failure must not restart setup or repeatedly replace
    // the user's message. No real worker or connection is created in this test.
    app.connecting = true;
    app.switch_tx
        .send(Err("synthetic still unready".into()))
        .unwrap();
    drain(&mut app);
    assert_eq!(app.notice, failure_notice);
    assert!(app.connection_probe_only && app.connection_check.is_some());
    app.connecting = true;
    app.switch_tx
        .send(Ok(SwitchNotice {
            message: String::new(),
            finished: true,
        }))
        .unwrap();
    drain(&mut app);
    assert!(app.connection_established && app.connection_probe_only);
    assert!(app.notice.is_none());
    assert_eq!(visual::connection_label(&app).0, "无感连接已就绪");
    render(&app, "connection-ready");
    // A manual operation also schedules a fresh read-only probe; it must not
    // leave a stale failed badge until the application is restarted.
    app.connection_check = None;
    app.switch_tx
        .send(Err("synthetic manual failure".into()))
        .unwrap();
    drain(&mut app);
    assert!(
        app.connection_probe_only && app.connection_check.is_some_and(|at| at <= Instant::now())
    );
}

#[test]
fn settings_stays_available_during_connection_and_radio_clicks_never_add_a_background() {
    for failed in [false, true] {
        let mut app = fixture();
        app.connection_established = false;
        app.connecting = true;
        app.busy = Some("连接无感后台".into());
        let gear = layout(&app).settings;
        clicked(&mut app, gear.left + 5, gear.top + 5);
        assert!(
            app.settings.is_some(),
            "startup connection must not block settings"
        );
        assert!(app.connecting && app.busy.is_some());
        app.settings.as_mut().unwrap().active = "9".into();
        let graphics = Graphics::new().unwrap();
        let draw = |app: &App| {
            graphics
                .render_bitmap(WIDTH as u32, app.full_height as u32, 1.0, |canvas| {
                    paint(app, canvas, WIDTH, app.full_height)
                })
                .unwrap()
        };
        for (index, action) in [(5, CloseAction::Tray), (6, CloseAction::Exit)] {
            app.settings.as_mut().unwrap().close_action = action;
            let before = draw(&app);
            let radio = settings_ui::form_rects(&app)[index];
            settings_ui::clicked(&mut app, radio.left + 5, radio.top + 5);
            assert_eq!(app.settings.as_ref().unwrap().close_action, action);
            assert_eq!(before, draw(&app), "radio focus must not add a background");
        }
        render(
            &app,
            if failed {
                "settings-connecting-exit"
            } else {
                "settings-connecting-tray"
            },
        );
        app.switch_tx
            .send(Ok(SwitchNotice {
                message: "synthetic connection progress".into(),
                finished: false,
            }))
            .unwrap();
        assert!(drain(&mut app));
        assert!(app.settings.is_some() && app.connecting);
        app.switch_tx
            .send(if failed {
                Err("synthetic connection failure".into())
            } else {
                Ok(SwitchNotice {
                    message: "synthetic ready".into(),
                    finished: true,
                })
            })
            .unwrap();
        assert!(drain(&mut app));
        assert!(!app.connecting && app.busy.is_none());
        assert_eq!(app.connection_established, !failed);
        assert_eq!(app.settings.as_ref().unwrap().active, "9");
        settings_ui::close(&mut app);
        app.busy = Some("synthetic account switch".into());
        settings_ui::open(&mut app);
        assert!(
            app.settings.is_none(),
            "account switch retains its existing guard"
        );
    }
}

#[test]
fn free_accounts_follow_paid_accounts_without_changing_row_identity() {
    let mut app = fixture();
    app.rows[1].plan = Some("FREE".into());
    app.rows[3].plan = Some("plus".into());
    assert_eq!(account_display_order(&app), vec![0, 2, 3, 1]);
    for compact in [false, true] {
        app.compact_mode = compact;
        let rects = if compact {
            compact_layout(&app).cards
        } else {
            layout(&app).rows
        };
        assert!(rects[2].top < rects[3].top && rects[3].top < rects[1].top);
        for index in [1, 2, 3] {
            assert_eq!(
                account_at(&app, rects[index].left + 8, rects[index].top + 8),
                Some(index)
            );
        }
        render(
            &app,
            if compact {
                "compact-free-last"
            } else {
                "full-free-last"
            },
        );
    }
    app.rows[1].plan = Some("pro".into());
    assert_eq!(account_display_order(&app), vec![0, 1, 2, 3]);
    app.compact_mode = true;
    let current_bottom = 62 + compact_header_height(&app) - 72;
    assert_eq!(current_bottom - (142 + 21), 11);
    let first = compact_layout(&app).cards[1];
    let (tx, requests) = mpsc::channel();
    app.tx = tx;
    app.homes
        .insert(app.rows[1].id.clone(), PathBuf::from("synthetic-home"));
    double_clicked(&mut app, first.left + 12, first.top + 8);
    assert_eq!(requests.try_recv().unwrap().id, app.rows[1].id);
}

#[test]
fn subscription_categories_match_the_selected_palette_and_keep_availability() {
    let white = rgb(255, 255, 255);
    let groups: &[(&[&str], &str, (u32, u32))] = &[
        (
            &["free", "free_workspace"],
            "free",
            (MUTED, rgb(226, 232, 240)),
        ),
        (&["go"], "go", (white, rgb(0, 179, 145))),
        (&["plus"], "plus", (white, rgb(77, 133, 255))),
        (
            &["pro", "prolite", "promax"],
            "pro",
            (white, rgb(76, 175, 80)),
        ),
        (
            &[
                "team",
                "business",
                "self_serve_business_prolite",
                "self_serve_business_usage_based",
            ],
            "team",
            (white, rgb(213, 99, 0)),
        ),
        (
            &["edu", "education", "edu_plus", "edu_pro"],
            "edu",
            (white, rgb(41, 45, 49)),
        ),
        (
            &[
                "enterprise",
                "ent26",
                "enterprise_cbp_automation",
                "enterprise_cbp_usage_based",
                "sci",
                "sci_plus",
                "unknown",
                "new_workspace_plan",
                "",
            ],
            "其他",
            (white, rgb(113, 118, 128)),
        ),
    ];
    for &(plans, category, colors) in groups {
        for plan in plans {
            let expected_label = match category {
                "free" => "Free",
                "go" => "Go",
                "plus" => "Plus",
                "pro" => "Pro",
                "team" => "Team",
                "edu" => "Edu",
                _ => "其他",
            };
            assert_eq!(plan_name(plan), expected_label);
            assert_eq!(plan_colors(plan), colors);
            assert_eq!(plan_name(&plan.to_uppercase()), expected_label);
        }
    }
    let mut app = fixture();
    assert_eq!(status_of(&app.rows[1]).1, STATUS_GREEN);
    assert_eq!(status_of(&app.rows[0]).1, STATUS_ORANGE);
    app.rows.clear();
    for (index, plan) in [
        "free_workspace",
        "go",
        "plus",
        "promax",
        "self_serve_business_prolite",
        "edu_pro",
        "enterprise",
    ]
    .iter()
    .enumerate()
    {
        let mut row = fixture().rows.remove(0);
        row.id = format!("palette-{index}");
        row.label = format!("account-{index}@example.com");
        row.plan = Some((*plan).into());
        row.is_active = index == 2;
        app.rows.push(row);
    }
    assert_eq!(account_display_order(&app), vec![1, 2, 3, 4, 5, 6, 0]);
    render(&app, "subscription-palette-full");
    app.compact_mode = true;
    render(&app, "subscription-palette-compact");
    app.compact_scroll = compact_max_scroll(&app);
    render(&app, "subscription-palette-compact-bottom");
    assert!(visual::account_meta(&app.rows[0]).contains("当前是免费账号"));
    app.rows[6].plan = None;
    render(&app, "subscription-palette-missing-type");
}

#[test]
fn locating_current_account_highlights_its_identity_then_stops_redrawing() {
    let mut app = fixture();
    many_rows(&mut app);
    locate_current(&mut app);
    let (id, started) = app.locate_focus.clone().unwrap();
    assert_eq!(id, app.rows.last().unwrap().id);
    let rect = layout(&app).rows.last().copied().unwrap();
    assert!(rect.top >= layout(&app).header.bottom && rect.bottom <= app.full_height - FOOTER);
    render(&app, "full-locate-focus");
    app.locate_focus.as_mut().unwrap().1 = Instant::now() - Duration::from_millis(1100);
    render(&app, "full-locate-focus-fading");
    assert!(tick_locate_focus(
        &mut app,
        started + Duration::from_secs(3)
    ));
    assert!(app.locate_focus.is_none());
    assert!(!tick_locate_focus(
        &mut app,
        started + Duration::from_secs(4)
    ));
    render(&app, "full-locate-focus-finished");
}

#[test]
fn locate_focus_outline_survives_row_separator_at_every_dpi() {
    let mut app = fixture();
    app.rows[0].is_active = false;
    app.rows[1].is_active = true;
    app.hover_row = Some(1);
    locate_current(&mut app);
    let row = layout(&app).rows[1];
    let graphics = Graphics::new().unwrap();
    for scale in [1.0, 1.25, 1.5, 2.0] {
        app.locate_focus.as_mut().unwrap().1 = Instant::now();
        let width = (WIDTH as f32 * scale).round() as u32;
        let height = (app.full_height as f32 * scale).round() as u32;
        let pixels = graphics
            .render_bitmap(width, height, scale, |canvas| {
                paint(&app, canvas, WIDTH, app.full_height)
            })
            .unwrap();
        let accent = [(ACCENT >> 16) as u8, (ACCENT >> 8) as u8, ACCENT as u8];
        let has_blue_near = |x: f32, y: f32| {
            let x = (x * scale).round() as i32;
            let y = (y * scale).round() as i32;
            (-2..=2).any(|dy| {
                (-2..=2).any(|dx| {
                    let (px, py) = (x + dx, y + dy);
                    if px < 0 || py < 0 || px >= width as i32 || py >= height as i32 {
                        return false;
                    }
                    let start = (py as usize * width as usize + px as usize) * 4;
                    pixels[start..start + 3]
                        .iter()
                        .zip(accent)
                        .all(|(a, b)| a.abs_diff(b) < 32)
                })
            })
        };
        let mid_x = (row.left + row.right) as f32 / 2.0;
        let mid_y = (row.top + row.bottom) as f32 / 2.0;
        for (edge, x, y) in [
            ("top", mid_x, row.top as f32 + 0.5),
            ("bottom", mid_x, row.bottom as f32 - 0.5),
            ("left", row.left as f32 + 0.5, mid_y),
            ("right", row.right as f32 - 0.5, mid_y),
        ] {
            assert!(
                has_blue_near(x, y),
                "missing {edge} border at {scale} scale"
            );
        }
        save_preview(
            &format!("full-focus-outline-{}", (scale * 100.0) as u32),
            width,
            height,
            pixels,
        );
    }
}
