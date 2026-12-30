//! Launcher window: search the installed programs, pick a profile,
//! optionally "Run as administrator", launch.

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::{Command, ExitCode};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align, Color32, ColorImage, CornerRadius, FontData, FontDefinitions, FontFamily, FontId,
    Id, Key, Margin, Modifiers, Pos2, Rect, RichText, Sense, Shadow, Stroke, TextureHandle,
    TextureOptions, Ui, UiBuilder, Vec2,
};

use crate::apps::App; // from apps.rs: installed programs
use crate::launch::{self, Request, Started, Target}; // from launch.rs: starts programs
use crate::profile; // from profile.rs: profile folders
use crate::shortcut; // from shortcut.rs: Desktop shortcuts
use crate::win; // from win.rs: icons, file dialog, settings, message box

const ROW_HEIGHT: f32 = 48.0;
const ICON_SIZE: i32 = 64; // pixels requested from Windows (sharp on high-DPI)
/// The same start asked for again this soon is a slip (double-click on
/// Launch, Enter twice), not a wish for a second copy.
const SAME_START_GUARD: Duration = Duration::from_secs(1);

/// Opens the launcher window and runs it until it is closed.
pub fn run() -> ExitCode {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Isolate Launcher")
            .with_inner_size([1000.0, 660.0])
            .with_min_inner_size([780.0, 500.0]),
        ..Default::default()
    };
    match eframe::run_native("Isolate Launcher", options, Box::new(|cc| Ok(Box::new(Launcher::new(cc))))) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            // Usually a graphics driver problem; without this the window just never appears.
            win::show_error("Isolate Launcher", &format!("The window could not open: {e}\n\nThe command line still works: isolate --help"));
            ExitCode::from(1)
        }
    }
}

// ---------------------------------------------------------------- theme

/// Liquid Glass tokens. With Windows' "Transparency effects" off, the glass
/// becomes opaque (reduced transparency).
struct Theme {
    glass: Color32,
    glass_hover: Color32,
    glass_stroke: Color32,
    highlight: Color32,
    text: Color32,
    text_dim: Color32,
    accent: Color32,
    accent_soft: Color32,
    danger: Color32,
    success: Color32,
    radius: u8,
}

impl Theme {
    /// Colours for Windows' "Transparency effects" on (glass) or off (opaque).
    fn new(transparent: bool) -> Self {
        let white = |a: u8| Color32::from_white_alpha(a);
        Theme {
            glass: if transparent { white(16) } else { Color32::from_rgb(30, 34, 52) },
            glass_hover: if transparent { white(26) } else { Color32::from_rgb(42, 47, 68) },
            glass_stroke: if transparent { white(40) } else { Color32::from_rgb(70, 76, 100) },
            highlight: white(60),
            text: Color32::from_rgb(240, 242, 248),
            text_dim: Color32::from_rgb(160, 166, 184),
            accent: Color32::from_rgb(10, 132, 255),
            accent_soft: Color32::from_rgba_unmultiplied(10, 132, 255, 90),
            danger: Color32::from_rgb(255, 99, 88),
            success: Color32::from_rgb(64, 214, 120),
            radius: 22,
        }
    }
}

/// Fonts (Segoe UI), dark glass colours and spacing; `animate` = false
/// turns animations off (Windows "Animation effects").
fn setup_style(ctx: &egui::Context, theme: &Theme, animate: bool) {
    // Segoe UI like the rest of Windows (falls back to egui's font if missing).
    let mut fonts = FontDefinitions::default();
    for (name, file) in [("segoe", "segoeui.ttf"), ("segoe-semibold", "seguisb.ttf")] {
        if let Ok(bytes) = std::fs::read(format!("C:\\Windows\\Fonts\\{file}")) {
            fonts.font_data.insert(name.into(), FontData::from_owned(bytes).into());
        }
    }
    if fonts.font_data.contains_key("segoe") {
        fonts.families.entry(FontFamily::Proportional).or_default().insert(0, "segoe".into());
    }
    let mut semibold = vec![];
    if fonts.font_data.contains_key("segoe-semibold") {
        semibold.push("segoe-semibold".to_string());
    }
    semibold.extend(fonts.families[&FontFamily::Proportional].iter().cloned());
    fonts.families.insert(FontFamily::Name("semibold".into()), semibold);
    ctx.set_fonts(fonts);

    // Always the dark glass look, also when Windows itself is in light mode.
    ctx.set_theme(egui::Theme::Dark);
    ctx.set_visuals_of(egui::Theme::Dark, egui::Visuals::dark());
    ctx.style_mut_of(egui::Theme::Dark, |style| {
        style.animation_time = if animate { 0.12 } else { 0.0 };
        if !animate {
            style.scroll_animation = egui::style::ScrollAnimation::none();
        }
        style.spacing.item_spacing = Vec2::new(8.0, 8.0);
        style.spacing.button_padding = Vec2::new(14.0, 7.0);
        style.spacing.interact_size.y = 32.0;
        let v = &mut style.visuals;
        v.override_text_color = Some(theme.text);
        v.panel_fill = Color32::TRANSPARENT;
        v.extreme_bg_color = Color32::from_black_alpha(70);
        v.selection.bg_fill = theme.accent_soft;
        v.selection.stroke = Stroke::new(1.0, theme.accent);
        v.window_fill = Color32::from_rgb(28, 32, 48);
        v.window_stroke = Stroke::new(1.0, theme.glass_stroke);
        v.window_corner_radius = CornerRadius::same(14);
        v.menu_corner_radius = CornerRadius::same(14);
        for (w, fill) in [
            (&mut v.widgets.inactive, theme.glass),
            (&mut v.widgets.hovered, theme.glass_hover),
            (&mut v.widgets.active, theme.glass_hover),
            (&mut v.widgets.open, theme.glass_hover),
        ] {
            w.bg_fill = fill;
            w.weak_bg_fill = fill;
            w.corner_radius = CornerRadius::same(12);
            w.bg_stroke = Stroke::new(1.0, theme.glass_stroke);
            w.fg_stroke = Stroke::new(1.5, theme.text);
        }
        v.widgets.hovered.bg_stroke = Stroke::new(1.0, theme.highlight);
        v.widgets.active.bg_stroke = Stroke::new(1.0, theme.accent);
        v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, theme.text);
    });
}

/// Segoe UI Semibold at `size` points (headings).
fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
}

// ---------------------------------------------------------------- state

/// Results from background threads to the window.
enum Msg {
    Apps(Result<Vec<App>, String>),
    Icon(String, usize, usize, Vec<u8>),
    /// The file dialog closed (`None`: cancelled).
    Picked(Option<PathBuf>),
    /// Deleting the profile finished (or failed).
    Deleted(String, Result<(), String>),
}

/// Message under the Launch button (green, or red for errors).
struct Status {
    text: String,
    error: bool,
}

/// Everything the window shows and remembers.
struct Launcher {
    theme: Theme,
    rx: Receiver<Msg>,
    tx: Sender<Msg>,
    icon_requests: Sender<String>,
    apps: Vec<App>,
    loading: bool,
    icons: HashMap<String, TextureHandle>,
    search: String,
    /// The search the selection was made for.
    searched: String,
    selected: Option<usize>,
    scroll_to_selected: bool,
    /// The profiles folder (tests use a temp one).
    root: PathBuf,
    profiles: Vec<String>,
    profile: Option<String>,
    new_profile: String,
    /// Profile whose "Delete" was clicked once; a second click deletes it.
    confirm_delete: Option<String>,
    /// Profile being deleted in the background, and the thread doing it.
    deleting: Option<(String, Option<JoinHandle<()>>)>,
    /// The selected profile disappeared in this frame.
    profile_just_lost: bool,
    admin: bool,
    elevated: bool,
    status: Option<Status>,
    /// What was started last, and when (see `SAME_START_GUARD`).
    last_start: Option<(String, Instant)>,
    first_frame: bool,
    /// The file dialog is open (only one at a time).
    browsing: bool,
    /// Whether the window had the keyboard focus last frame.
    was_focused: bool,
}

/// What the Launch and Desktop-shortcut buttons act on.
struct Selection {
    app: App,
    target: Target,
    profile: Option<String>,
    admin: bool,
}

impl Selection {
    /// The launch request for this selection.
    fn request(&self) -> Request<'_> {
        Request { target: &self.target, profile: self.profile.as_deref(), admin: self.admin }
    }
}

impl Launcher {
    /// Sets up the style and starts finding apps and loading icons in the background.
    fn new(cc: &eframe::CreationContext) -> Self {
        let theme = Theme::new(win::transparency_enabled());
        setup_style(&cc.egui_ctx, &theme, win::animations_enabled());

        let (tx, rx) = channel();
        let icon_requests = spawn_icon_worker(tx.clone(), cc.egui_ctx.clone());
        {
            let tx = tx.clone();
            let ctx = cc.egui_ctx.clone();
            thread::spawn(move || {
                let _ = tx.send(Msg::Apps(crate::apps::discover()));
                ctx.request_repaint();
            });
        }

        Launcher::with_parts(theme, tx, rx, icon_requests, profile::root())
    }

    /// The window's starting state, with the app list still loading.
    fn with_parts(theme: Theme, tx: Sender<Msg>, rx: Receiver<Msg>, icon_requests: Sender<String>, root: PathBuf) -> Self {
        Launcher {
            theme,
            rx,
            tx,
            icon_requests,
            apps: Vec::new(),
            loading: true,
            icons: HashMap::new(),
            search: String::new(),
            searched: String::new(),
            selected: None,
            scroll_to_selected: false,
            profiles: profile::list(&root),
            root,
            profile: None,
            new_profile: String::new(),
            confirm_delete: None,
            profile_just_lost: false,
            deleting: None,
            admin: false,
            elevated: win::is_elevated(),
            status: None,
            last_start: None,
            first_frame: true,
            browsing: false,
            was_focused: true,
        }
    }

    /// Takes in results from the background threads (apps, icons, picked file).
    fn handle_messages(&mut self, ctx: &egui::Context) {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Msg::Apps(Ok(apps)) => {
                    self.loading = false;
                    for app in &apps {
                        let _ = self.icon_requests.send(app.icon_source.clone());
                    }
                    // Programs browsed to or dropped while the search ran stay on top.
                    self.apps.extend(apps);
                }
                Msg::Apps(Err(e)) => {
                    self.loading = false;
                    self.set_status(e, true);
                }
                Msg::Icon(source, w, h, rgba) => {
                    let image = ColorImage::from_rgba_premultiplied([w, h], &rgba);
                    let tex = ctx.load_texture(&source, image, TextureOptions::LINEAR);
                    self.icons.insert(source, tex);
                }
                Msg::Deleted(name, result) => self.deleted(&name, result),
                Msg::Picked(path) => {
                    self.browsing = false;
                    if let Some(path) = path {
                        self.add_custom(path);
                    }
                }
            }
        }
    }

    /// A program the user browsed to or dropped onto the window.
    fn add_custom(&mut self, path: PathBuf) {
        match App::from_path(&path) {
            Ok(app) => {
                let listed = self.apps.iter().position(|a| a.icon_source.eq_ignore_ascii_case(&app.icon_source));
                let index = listed.unwrap_or_else(|| {
                    let _ = self.icon_requests.send(app.icon_source.clone());
                    self.apps.insert(0, app);
                    0
                });
                self.search.clear();
                self.selected = Some(index);
                self.scroll_to_selected = true;
                self.status = None;
            }
            Err(e) => self.set_status(e, true),
        }
    }

    /// Shows `text` under the Launch button.
    fn set_status(&mut self, text: impl Into<String>, error: bool) {
        self.status = Some(Status { text: text.into(), error });
    }

    /// Indices of apps matching the search; names starting with it first.
    fn filtered(&self) -> Vec<usize> {
        let q = self.search.trim().to_lowercase();
        let mut hits: Vec<(bool, usize)> = self
            .apps
            .iter()
            .enumerate()
            .filter_map(|(i, a)| {
                let name = a.name.to_lowercase();
                if q.is_empty() || name.contains(&q) || a.detail.to_lowercase().contains(&q) {
                    Some((!name.starts_with(&q), i))
                } else {
                    None
                }
            })
            .collect();
        hits.sort_by_key(|&(not_prefix, _)| not_prefix); // stable: keeps A–Z order
        hits.into_iter().map(|(_, i)| i).collect()
    }

    /// The selected app with the profile and admin choice that apply to it
    /// (apps Windows starts itself get neither), or why there is none.
    fn selection(&self) -> Result<Selection, String> {
        let app = self
            .selected
            .and_then(|i| self.apps.get(i))
            .cloned()
            .ok_or("Choose a program first.")?;
        let profile = self.profile.clone().filter(|_| app.can_isolate());
        let admin = self.admin && app.can_isolate();
        let target = app
            .launch_target(profile.is_some() || admin)
            .ok_or_else(|| format!("{} cannot be started from here.", app.name))?;
        Ok(Selection { app, target, profile, admin })
    }

    /// Starts the selected app and reports the result.
    fn launch_selected(&mut self) {
        // The click or Enter that brought the window back must not start the
        // program with the normal login instead of the profile that is gone.
        if self.profile_just_lost {
            return;
        }
        self.disarm_delete();
        let selection = match self.selection() {
            Ok(selection) => selection,
            Err(e) => return self.set_status(e, true),
        };
        if let Some(p) = selection.profile.as_deref().filter(|p| self.is_being_deleted(p)) {
            return self.set_status(format!("Profile '{p}' is still being deleted."), true);
        }
        let what = format!("{:?} {:?} {}", selection.target, selection.profile, selection.admin);
        if self.last_start.as_ref().is_some_and(|(last, at)| *last == what && at.elapsed() < SAME_START_GUARD) {
            return;
        }
        match launch::launch(&selection.request()) {
            Ok(started) => {
                // Taken now, after a UAC prompt may have been answered: keys
                // pressed while it was open don't ask a second time.
                self.last_start = Some((what, Instant::now()));
                // explorer.exe hands Store/system apps to the normal shell,
                // so those never get this launcher's admin rights.
                let via_shell = selection.target.exe.file_name().is_some_and(|n| n.eq_ignore_ascii_case("explorer.exe"));
                let mut msg = format!("Started {}", selection.app.name);
                if let Some(p) = &selection.profile {
                    msg += &format!(" in profile '{p}'");
                }
                if matches!(started, Started::Elevated) {
                    msg += " as administrator — confirm the Windows prompt";
                } else if selection.admin || (self.elevated && !via_shell) {
                    msg += " as administrator";
                }
                self.set_status(msg, false);
                if selection.profile.is_some() {
                    self.refresh_profiles();
                }
            }
            Err(e) => self.set_status(e, true),
        }
    }

    /// Puts a Desktop shortcut for the current choice (app + profile/admin).
    fn create_shortcut(&mut self) {
        let result = self
            .selection()
            .and_then(|s| shortcut::create_on_desktop(&s.app.name, &s.request()));
        match result {
            Ok(path) => {
                let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                self.set_status(format!("Desktop shortcut '{name}' created."), false);
            }
            Err(e) => self.set_status(e, true),
        }
    }

    /// Reloads the profile list (profiles may change outside the window)
    /// and forgets a selected profile that no longer exists.
    fn refresh_profiles(&mut self) {
        self.profiles = profile::list(&self.root);
        if let Some(gone) = self.profile.take_if(|p| !self.profiles.contains(p)) {
            self.profile_just_lost = true;
            self.set_status(format!("Profile '{gone}' no longer exists — switched to Normal."), true);
        }
    }

    /// Takes back a delete that was not confirmed, with its question.
    fn disarm_delete(&mut self) {
        if self.confirm_delete.take().is_some() {
            self.status = None;
        }
    }

    /// Creates the profile typed in the "New profile" field and selects it.
    fn create_profile(&mut self) {
        let name = self.new_profile.trim().to_string();
        if self.is_being_deleted(&name) {
            return self.set_status(format!("Profile '{name}' is still being deleted."), true);
        }
        let dir = match profile::dir(&self.root, &name) {
            Ok(dir) => dir,
            Err(e) => return self.set_status(e, true),
        };
        let existed = dir.is_dir();
        if let Err(e) = std::fs::create_dir_all(&dir) {
            return self.set_status(format!("cannot create {}: {e}", dir.display()), true);
        }
        self.refresh_profiles();
        // Windows ignores case: "Work" may be the existing folder "work".
        let listed = self.profiles.iter().find(|p| p.eq_ignore_ascii_case(&name));
        let name = listed.cloned().unwrap_or(name);
        self.profile = Some(name.clone());
        self.new_profile.clear();
        if existed {
            self.set_status(format!("Profile '{name}' already exists — selected it."), false);
        } else {
            self.set_status(format!("Profile '{name}' created — the first start shows the app's login."), false);
        }
    }

    /// Deletes the selected profile (after the second click on "Delete").
    /// On its own thread: a profile with an app's cache takes many seconds.
    fn delete_profile(&mut self, name: &str, ctx: &egui::Context) {
        self.confirm_delete = None;
        if self.deleting.is_some() {
            return;
        }
        self.set_status(format!("Deleting profile '{name}'…"), false);
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        let (root, profile_name) = (self.root.clone(), name.to_string());
        let worker = thread::spawn(move || {
            let result = profile::remove(&root, &profile_name);
            let _ = tx.send(Msg::Deleted(profile_name, result));
            ctx.request_repaint();
        });
        self.deleting = Some((name.to_string(), Some(worker)));
    }

    /// Reports how deleting profile `name` went.
    fn deleted(&mut self, name: &str, result: Result<(), String>) {
        self.deleting = None;
        if result.is_ok() && self.profile.as_deref() == Some(name) {
            self.profile = None;
        }
        self.refresh_profiles();
        match result {
            Ok(()) => self.set_status(format!("Deleted profile '{name}'. Your own files were not touched."), false),
            Err(e) => self.set_status(e, true),
        }
    }

    /// True while `name` (in any case, as Windows sees folders) is being deleted.
    fn is_being_deleted(&self, name: &str) -> bool {
        self.deleting.as_ref().is_some_and(|(d, _)| d.eq_ignore_ascii_case(name))
    }

    /// Opens the selected profile's folder in Explorer.
    fn open_profile_folder(&mut self, name: &str) {
        let result = profile::dir(&self.root, name).and_then(|dir| {
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            Command::new(win::windows_program("explorer.exe")).arg(&dir).spawn().map(|_| ()).map_err(|e| e.to_string())
        });
        if let Err(e) = result {
            self.set_status(format!("cannot open the profile folder: {e}"), true);
        }
    }

    /// Opens the Windows file dialog on a background thread (it blocks).
    fn browse(&mut self, ctx: &egui::Context) {
        self.browsing = true;
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        thread::spawn(move || {
            let _ = tx.send(Msg::Picked(win::pick_program()));
            ctx.request_repaint();
        });
    }
}

impl Drop for Launcher {
    /// Closing the window lets a running delete finish, not stop halfway.
    fn drop(&mut self) {
        if let Some(worker) = self.deleting.take().and_then(|(_, worker)| worker) {
            let _ = worker.join();
        }
    }
}

/// Loads icons on a background thread so the window never stalls.
fn spawn_icon_worker(tx: Sender<Msg>, ctx: egui::Context) -> Sender<String> {
    let (req_tx, req_rx) = channel::<String>();
    thread::spawn(move || {
        win::com_init();
        for source in req_rx {
            if let Some((w, h, rgba)) = win::icon_rgba(&source, ICON_SIZE) {
                if tx.send(Msg::Icon(source, w, h, rgba)).is_err() {
                    return; // window closed
                }
                // Every time (egui merges requests into one frame), or the
                // last icons stay grey until the mouse moves.
                ctx.request_repaint();
            }
        }
    });
    req_tx
}

// ---------------------------------------------------------------- drawing

impl eframe::App for Launcher {
    /// Draws one frame: header, app list on the left, details on the right.
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.frame(ui);
    }
}

impl Launcher {
    /// One frame of the window (apart from `eframe`, so tests can drive it).
    fn frame(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.handle_messages(&ctx);
        // Back in the window: profiles may have been added or removed meanwhile.
        self.profile_just_lost = false;
        let focused = ctx.input(|i| i.focused);
        if focused && !self.was_focused {
            self.disarm_delete();
            self.refresh_profiles();
        }
        self.was_focused = focused;
        if self.loading {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }

        // Dropped files (.exe / .lnk) become a launchable entry.
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect());
        if let Some(path) = dropped.into_iter().next() {
            self.add_custom(path);
        }

        // A new search selects its best hit, so Enter starts what is on top
        // (not an earlier selection that merely still matches).
        if self.search != self.searched {
            self.searched = self.search.clone();
            if !self.search.trim().is_empty() {
                self.selected = None;
            }
            self.scroll_to_selected = true;
        }
        let filtered = self.filtered();
        if self.selected.is_none_or(|s| !filtered.contains(&s)) {
            self.selected = filtered.first().copied();
        }
        self.handle_keys(&ctx, &filtered);

        let full = ctx.content_rect();
        paint_backdrop(ui, full);
        let area = full.shrink(20.0);
        let header = Rect::from_min_size(area.min, Vec2::new(area.width(), 52.0));
        let body_top = header.bottom() + 12.0;
        let details_w = 340.0;
        let list_rect = Rect::from_min_max(Pos2::new(area.left(), body_top), Pos2::new(area.right() - details_w - 16.0, area.bottom()));
        let details_rect = Rect::from_min_max(Pos2::new(area.right() - details_w, body_top), area.max);

        ui.scope_builder(UiBuilder::new().max_rect(header), |ui| self.header(ui));
        self.glass_card(ui, list_rect);
        ui.scope_builder(UiBuilder::new().max_rect(list_rect.shrink(14.0)), |ui| self.list(ui, &filtered));
        self.glass_card(ui, details_rect);
        ui.scope_builder(UiBuilder::new().max_rect(details_rect.shrink(18.0)), |ui| self.details(ui));
        self.first_frame = false;
    }
}

impl Launcher {
    /// Keyboard: ↑/↓ select, Enter launches (or creates the typed profile), Esc clears.
    fn handle_keys(&mut self, ctx: &egui::Context, filtered: &[usize]) {
        // An open drop-down list gets the keys itself.
        if egui::Popup::is_any_open(ctx) {
            return;
        }
        // Enter on a button reached with Tab belongs to that button.
        let enter_is_ours = ctx.memory(|m| m.focused().is_none_or(|f| f == Id::new("search") || f == Id::new("new-profile")));
        let (down, up, enter, esc) = ctx.input_mut(|i| {
            // A held-down Enter repeats: only the first press counts.
            let fresh = i.events.iter().any(|e| matches!(e, egui::Event::Key { key: Key::Enter, pressed: true, repeat: false, .. }));
            (
                i.consume_key(Modifiers::NONE, Key::ArrowDown),
                i.consume_key(Modifiers::NONE, Key::ArrowUp),
                enter_is_ours && i.consume_key(Modifiers::NONE, Key::Enter) && fresh,
                i.consume_key(Modifiers::NONE, Key::Escape),
            )
        });
        let pos = self.selected.and_then(|s| filtered.iter().position(|&i| i == s));
        if down || up {
            let next = match (pos, down) {
                (Some(p), true) => (p + 1).min(filtered.len().saturating_sub(1)),
                (Some(p), false) => p.saturating_sub(1),
                (None, _) => 0,
            };
            self.selected = filtered.get(next).copied();
            self.scroll_to_selected = true;
        }
        if esc {
            self.search.clear();
            self.disarm_delete();
        }
        if enter {
            if ctx.memory(|m| m.has_focus(Id::new("new-profile"))) {
                self.create_profile();
            } else {
                self.launch_selected();
            }
        }
    }

    /// Paints a frosted-glass card (shadow, fill, border, top highlight) at `rect`.
    fn glass_card(&self, ui: &Ui, rect: Rect) {
        let t = &self.theme;
        let painter = ui.painter();
        let radius = CornerRadius::same(t.radius);
        let shadow = Shadow { offset: [0, 10], blur: 34, spread: 0, color: Color32::from_black_alpha(80) };
        painter.add(shadow.as_shape(rect, radius));
        painter.rect(rect, radius, t.glass, Stroke::new(1.0, t.glass_stroke), egui::StrokeKind::Inside);
        // Specular top edge, the "liquid" highlight of the glass.
        let r = t.radius as f32;
        painter.line_segment(
            [Pos2::new(rect.left() + r, rect.top() + 1.0), Pos2::new(rect.right() - r, rect.top() + 1.0)],
            Stroke::new(1.0, t.highlight),
        );
    }

    /// Title, subtitle, Browse… button and the administrator badge.
    fn header(&mut self, ui: &mut Ui) {
        ui.horizontal_centered(|ui| {
            ui.vertical(|ui| {
                ui.label(RichText::new("Launcher").font(semibold(24.0)));
                ui.label(
                    RichText::new("Start any app normally, in its own profile (second account), or as administrator.")
                        .size(13.0)
                        .color(self.theme.text_dim),
                );
            });
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                let browse = ui.add_enabled(!self.browsing, egui::Button::new("Browse…"));
                if browse.on_hover_text("Pick any .exe or shortcut (or drop it on this window)").clicked() {
                    self.browse(ui.ctx());
                }
                if self.elevated {
                    ui.label(RichText::new("● Administrator").color(self.theme.danger).size(12.5));
                }
            });
        });
    }

    /// Search field and the scrollable list of matching apps.
    fn list(&mut self, ui: &mut Ui, filtered: &[usize]) {
        let search = ui.add(
            egui::TextEdit::singleline(&mut self.search)
                .id(Id::new("search"))
                .hint_text("Search apps…")
                .font(FontId::proportional(16.0))
                .margin(Margin::symmetric(14, 9))
                .desired_width(f32::INFINITY),
        );
        let other_focused = ui.ctx().memory(|m| m.focused().is_some_and(|f| f != search.id));
        if self.first_frame || (!other_focused && !search.has_focus()) {
            search.request_focus();
        }
        if search.changed() {
            ui.ctx().request_repaint();
        }
        ui.add_space(4.0);

        if self.loading {
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new());
                ui.label(RichText::new("Finding your apps…").color(self.theme.text_dim));
            });
            return;
        }
        if filtered.is_empty() {
            ui.label(RichText::new("No app matches. Use Browse… to pick any program.").color(self.theme.text_dim));
            return;
        }

        let scroll_to = std::mem::take(&mut self.scroll_to_selected);
        let mut clicked = None;
        let mut double_clicked = false;
        // Set before `show_rows`: it works out the visible rows from this spacing.
        ui.spacing_mut().item_spacing.y = 0.0;
        let selected_row = self.selected.and_then(|s| filtered.iter().position(|&i| i == s));
        egui::ScrollArea::vertical().auto_shrink(false).show_rows(ui, ROW_HEIGHT, filtered.len(), |ui, range| {
            // Worked out from the row number: a row far outside the view is
            // not drawn, but the list still has to jump to it.
            if let Some(row) = selected_row.filter(|_| scroll_to) {
                let top = ui.max_rect().top() + (row as f32 - range.start as f32) * ROW_HEIGHT;
                let rect = Rect::from_min_size(Pos2::new(ui.max_rect().left(), top), Vec2::new(ui.available_width(), ROW_HEIGHT));
                ui.scroll_to_rect(rect, Some(Align::Center));
            }
            for &idx in &filtered[range] {
                let app = &self.apps[idx];
                let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), ROW_HEIGHT), Sense::click());
                let selected = self.selected == Some(idx);
                let painter = ui.painter();
                if selected {
                    painter.rect_filled(rect.shrink(2.0), CornerRadius::same(12), self.theme.accent_soft);
                } else if resp.hovered() {
                    painter.rect_filled(rect.shrink(2.0), CornerRadius::same(12), self.theme.glass_hover);
                }
                let icon_rect = Rect::from_center_size(Pos2::new(rect.left() + 26.0, rect.center().y), Vec2::splat(30.0));
                self.paint_icon(ui, &app.icon_source, icon_rect);
                let text_x = rect.left() + 52.0;
                let max_w = rect.right() - text_x - 10.0;
                paint_text(ui, Pos2::new(text_x, rect.top() + 7.0), &app.name, FontId::proportional(15.5), self.theme.text, max_w);
                paint_text(ui, Pos2::new(text_x, rect.top() + 27.0), &app.detail, FontId::proportional(11.5), self.theme.text_dim, max_w);
                if resp.clicked() {
                    clicked = Some(idx);
                }
                if resp.double_clicked() {
                    double_clicked = true;
                }
            }
        });
        if let Some(idx) = clicked {
            self.selected = Some(idx);
            self.disarm_delete();
        }
        if double_clicked {
            self.launch_selected();
        }
    }

    /// The app's icon, or a grey placeholder while it is still loading.
    fn paint_icon(&self, ui: &Ui, source: &str, rect: Rect) {
        match self.icons.get(source) {
            Some(tex) => {
                egui::Image::new(tex).fit_to_exact_size(rect.size()).paint_at(ui, rect);
            }
            None => {
                ui.painter().rect_filled(rect, CornerRadius::same(8), self.theme.glass_hover);
            }
        }
    }

    /// The last message (green, or red for errors).
    fn status_line(&self, ui: &mut Ui) {
        if let Some(status) = &self.status {
            let color = if status.error { self.theme.danger } else { self.theme.success };
            ui.add(egui::Label::new(RichText::new(&status.text).size(12.5).color(color)).wrap());
        }
    }

    /// Right card: selected app, profile, permissions, Launch and shortcut.
    fn details(&mut self, ui: &mut Ui) {
        let t = &self.theme;
        let (text_dim, accent, danger) = (t.text_dim, t.accent, t.danger);
        let Some(app) = self.selected.and_then(|i| self.apps.get(i)).cloned() else {
            ui.label(RichText::new("Choose a program on the left.").color(text_dim));
            // E.g. why the program search failed and the list is empty.
            self.status_line(ui);
            return;
        };

        // App header
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(52.0), Sense::hover());
            self.paint_icon(ui, &app.icon_source, rect);
            ui.vertical(|ui| {
                ui.add(egui::Label::new(RichText::new(&app.name).font(semibold(19.0))).truncate());
                ui.add(egui::Label::new(RichText::new(&app.detail).size(11.5).color(text_dim)).truncate())
                    .on_hover_text(&app.detail);
            });
        });
        ui.add_space(10.0);

        // The confirmation belongs to one profile: choosing another one
        // withdraws it, so switching back never deletes with one click.
        if self.confirm_delete.is_some() && self.confirm_delete != self.profile {
            self.disarm_delete();
        }

        // Profile
        section_title(ui, "PROFILE", text_dim);
        let can_isolate = app.can_isolate();
        ui.add_enabled_ui(can_isolate, |ui| {
            let label = match &self.profile {
                None => "Normal — your usual login".to_string(),
                Some(p) => p.clone(),
            };
            egui::ComboBox::from_id_salt("profile")
                .selected_text(label)
                .width(ui.available_width())
                .truncate()
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.profile, None, "Normal — your usual login");
                    for p in &self.profiles {
                        ui.selectable_value(&mut self.profile, Some(p.clone()), p);
                    }
                });
            ui.horizontal(|ui| {
                let field = egui::TextEdit::singleline(&mut self.new_profile)
                    .id(Id::new("new-profile"))
                    .hint_text("New profile, e.g. work")
                    .desired_width(ui.available_width() - 78.0);
                ui.add(field);
                if ui.add_enabled(!self.new_profile.trim().is_empty(), egui::Button::new("Create")).clicked() {
                    self.create_profile();
                }
            });
            if let Some(p) = self.profile.clone() {
                ui.add_enabled_ui(self.deleting.is_none(), |ui| ui.horizontal(|ui| {
                    if ui.button("Open folder").clicked() {
                        self.open_profile_folder(&p);
                    }
                    let armed = self.confirm_delete.as_deref() == Some(p.as_str());
                    let delete_text = if armed { "Click again to delete" } else { "Delete profile" };
                    let delete = egui::Button::new(RichText::new(delete_text).color(danger));
                    let delete = ui.add(delete).on_hover_text("Removes this profile's logins and cache. Your own files stay.");
                    if delete.clicked() {
                        // A double-click is one decision, not the confirmation.
                        if !armed {
                            self.confirm_delete = Some(p.clone());
                            self.set_status(format!("Click again to delete profile '{p}' with its logins and cache."), true);
                        } else if !delete.double_clicked() && !delete.triple_clicked() {
                            self.delete_profile(&p, ui.ctx());
                        }
                    }
                }));
            }
        });
        if !can_isolate {
            hint(ui, "Windows starts this app itself, so it can't use profiles or admin rights here.", text_dim);
        }
        ui.add_space(8.0);

        // Admin
        section_title(ui, "PERMISSIONS", text_dim);
        ui.add_enabled(can_isolate, egui::Checkbox::new(&mut self.admin, "Run as administrator"));
        if self.elevated {
            // Apps inherit the launcher's rights; the box still decides
            // whether a Desktop shortcut asks for administrator rights.
            hint(ui, "The launcher runs as administrator, so apps started here always get admin rights. The box above only affects Desktop shortcuts.", text_dim);
        }
        ui.add_space(8.0);

        // What will happen
        let explanation = match (&self.profile, can_isolate) {
            (Some(p), true) => format!(
                "Own AppData, cache and login in profile '{p}'. Your Documents, Desktop, Downloads and other folders stay fully accessible."
            ),
            _ => "Starts like from the Start menu, with your usual data and login.".to_string(),
        };
        hint(ui, &explanation, text_dim);

        // Launch button + status, pinned to the bottom of the card
        ui.with_layout(egui::Layout::bottom_up(Align::Min), |ui| {
            self.status_line(ui);
            let button = egui::Button::new(RichText::new("Launch").font(semibold(17.0)).color(Color32::WHITE))
                .fill(accent)
                .stroke(Stroke::new(1.0, Color32::from_white_alpha(70)))
                .corner_radius(CornerRadius::same(14))
                .min_size(Vec2::new(ui.available_width(), 46.0));
            if ui.add(button).on_hover_text("Enter").clicked() {
                self.launch_selected();
            }
            let shortcut_useful = can_isolate && (self.profile.is_some() || self.admin);
            let shortcut_button = egui::Button::new("Desktop shortcut").min_size(Vec2::new(ui.available_width(), 32.0));
            if ui
                .add_enabled(shortcut_useful, shortcut_button)
                .on_hover_text("Puts a shortcut on your Desktop that starts this app with this profile / as administrator.")
                .on_disabled_hover_text("Choose a profile or 'Run as administrator' first.")
                .clicked()
            {
                self.create_shortcut();
            }
        });
    }
}

/// Small grey caps heading above a section of the details card.
fn section_title(ui: &mut Ui, text: &str, color: Color32) {
    ui.label(RichText::new(text).font(semibold(11.0)).color(color));
}

/// Wrapped grey explanation text.
fn hint(ui: &mut Ui, text: &str, color: Color32) {
    ui.add(egui::Label::new(RichText::new(text).size(12.5).color(color)).wrap());
}

/// Single line of text, cut with "…" if too wide.
fn paint_text(ui: &Ui, pos: Pos2, text: &str, font: FontId, color: Color32, max_width: f32) {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_string(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(max_width);
    let galley = ui.fonts_mut(|f| f.layout_job(job));
    ui.painter().galley(pos, galley, color);
}

/// Deep navy backdrop with soft colour glows that the glass sits on.
fn paint_backdrop(ui: &Ui, rect: Rect) {
    let painter = ui.painter();
    let mut mesh = egui::Mesh::default();
    let top = Color32::from_rgb(14, 18, 36);
    let bottom = Color32::from_rgb(24, 20, 44);
    mesh.colored_vertex(rect.left_top(), top);
    mesh.colored_vertex(rect.right_top(), top);
    mesh.colored_vertex(rect.right_bottom(), bottom);
    mesh.colored_vertex(rect.left_bottom(), bottom);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(mesh);

    let glows = [
        (Pos2::new(rect.left() + rect.width() * 0.18, rect.top() + rect.height() * 0.2), 340.0, (10, 132, 255)),
        (Pos2::new(rect.left() + rect.width() * 0.85, rect.top() + rect.height() * 0.25), 300.0, (191, 90, 242)),
        (Pos2::new(rect.left() + rect.width() * 0.55, rect.bottom() - 40.0), 360.0, (48, 200, 210)),
    ];
    const STEPS: usize = 24;
    for (center, radius, (r, g, b)) in glows {
        for i in 0..STEPS {
            let k = 1.0 - i as f32 / STEPS as f32;
            painter.circle_filled(center, radius * k, Color32::from_rgba_unmultiplied(r, g, b, 4));
        }
    }
}

#[cfg(test)]
mod tests;
