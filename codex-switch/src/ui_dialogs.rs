//! Short modal fades, with closing content retained until the final frame.
use super::*;

const FADE_MS: u64 = 160;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Settings = 0,
    Confirm = 1,
    Login = 2,
    Update = 3,
}

#[derive(Clone, Copy)]
struct Fade {
    start: Instant,
    from: f32,
    to: f32,
}

pub(super) struct Motion {
    pub enabled: bool,
    fades: [Option<Fade>; 4],
    #[cfg(test)]
    preview_time: Option<Instant>,
}

impl Default for Motion {
    fn default() -> Self {
        Self {
            enabled: true,
            fades: [None; 4],
            #[cfg(test)]
            preview_time: None,
        }
    }
}

impl Motion {
    #[cfg(test)]
    pub fn disabled() -> Self {
        Self {
            enabled: false,
            ..Self::default()
        }
    }
    pub fn opacity(&self, kind: Kind) -> f32 {
        #[cfg(test)]
        let now = self.preview_time.unwrap_or_else(Instant::now);
        #[cfg(not(test))]
        let now = Instant::now();
        self.opacity_at(kind, now)
    }
    fn opacity_at(&self, kind: Kind, now: Instant) -> f32 {
        self.fades[kind as usize].map_or(1.0, |fade| {
            let p = (now.saturating_duration_since(fade.start).as_secs_f32()
                / (FADE_MS as f32 / 1000.0))
                .min(1.0);
            fade.from + (fade.to - fade.from) * p * p * (3.0 - 2.0 * p)
        })
    }
    pub fn animating(&self) -> bool {
        self.fades.iter().any(Option::is_some)
    }
    pub fn closing(&self, kind: Kind) -> bool {
        self.fades[kind as usize].is_some_and(|fade| fade.to == 0.0)
    }
    pub fn cancel(&mut self, kind: Kind) {
        self.fades[kind as usize] = None;
    }
    fn begin(&mut self, kind: Kind, opening: bool) -> bool {
        if !self.enabled {
            return false;
        }
        if !opening && self.closing(kind) {
            return true;
        }
        let now = Instant::now();
        let from = if self.fades[kind as usize].is_some() {
            self.opacity_at(kind, now)
        } else if opening {
            0.0
        } else {
            1.0
        };
        self.fades[kind as usize] = Some(Fade {
            start: now,
            from,
            to: if opening { 1.0 } else { 0.0 },
        });
        true
    }
}

pub(super) fn open(app: &mut App, kind: Kind) {
    if app.dialog_motion.begin(kind, true) {
        arm(app);
    }
}
pub(super) fn stop(app: &mut App, kind: Kind) {
    app.dialog_motion.cancel(kind);
    if !app.hwnd.is_null()
        && !app.dialog_motion.animating()
        && app.anim.is_none()
        && app.context_motion.is_none()
    {
        unsafe {
            SetTimer(app.hwnd, TIMER_ID, TIMER_INTERVAL, None);
        }
    }
}
pub(super) fn close(app: &mut App, kind: Kind) -> bool {
    if app.visible && !app.tray_hidden && app.dialog_motion.begin(kind, false) {
        arm(app);
        true
    } else {
        false
    }
}
fn arm(app: &App) {
    if !app.hwnd.is_null() {
        unsafe {
            SetTimer(app.hwnd, TIMER_ID, 16, None);
            invalidate_rect(app.hwnd, std::ptr::null(), 0);
        }
    }
}
pub(super) fn tick(app: &mut App) {
    tick_at(app, Instant::now());
}
fn tick_at(app: &mut App, now: Instant) {
    if !app.dialog_motion.animating() {
        return;
    }
    for kind in [Kind::Settings, Kind::Confirm, Kind::Login, Kind::Update] {
        if let Some(fade) = app.dialog_motion.fades[kind as usize] {
            if now.saturating_duration_since(fade.start) >= Duration::from_millis(FADE_MS) {
                app.dialog_motion.cancel(kind);
                if fade.to == 0.0 {
                    match kind {
                        Kind::Settings => settings_ui::close_immediately(app),
                        Kind::Confirm => {
                            app.confirm = None;
                            app.confirm_error = None;
                            app.confirm_progress = None;
                        }
                        Kind::Login => app.login_pending = false,
                        Kind::Update => updates_ui::dismiss_immediately(app),
                    }
                } else if kind == Kind::Settings && !app.updates.blocked() {
                    settings_ui::set_edits_visible(app, true);
                }
            }
        }
    }
    if !app.hwnd.is_null() {
        unsafe {
            invalidate_rect(app.hwnd, std::ptr::null(), 0);
            if !app.dialog_motion.animating()
                && app.anim.is_none()
                && app.context_motion.is_none()
                && app.add_menu_motion.is_none()
            {
                SetTimer(app.hwnd, TIMER_ID, TIMER_INTERVAL, None);
            }
        }
    }
}
#[cfg(test)]
pub(super) fn finish_for_test(app: &mut App) {
    app.dialog_motion.preview_time = None;
    tick_at(app, Instant::now() + Duration::from_millis(FADE_MS));
}
#[cfg(test)]
pub(super) fn phase_for_test(app: &mut App, kind: Kind, elapsed_ms: u64) {
    let now = Instant::now();
    app.dialog_motion.preview_time = Some(now);
    if let Some(fade) = &mut app.dialog_motion.fades[kind as usize] {
        fade.start = now - Duration::from_millis(elapsed_ms);
    }
}
