//! Tests of the launcher window: frames are run without a real window, with
//! made-up key presses, and the profiles folder is always a temp folder.

use std::time::{Duration, Instant};

use super::*;

/// A launcher on its own temp profiles folder, plus the egui context.
struct Harness {
    launcher: Launcher,
    ctx: egui::Context,
    dir: PathBuf,
    /// Keeps the channel for icon requests open.
    _icons: Receiver<String>,
}

impl Drop for Harness {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Harness {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("isolate-gui-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // Never the real profiles: the folder is handed in, not looked up.
        let root = dir.join("profiles");
        std::fs::create_dir_all(&root).unwrap();
        let ctx = egui::Context::default();
        let theme = Theme::new(true);
        setup_style(&ctx, &theme, true);
        let (tx, rx) = channel();
        let (icon_tx, icons) = channel();
        let launcher = Launcher::with_parts(theme, tx, rx, icon_tx, root);
        let mut h = Harness { launcher, ctx, dir, _icons: icons };
        h.frame(vec![]);
        h
    }

    /// Runs one frame and returns all text painted in it.
    fn frame(&mut self, events: Vec<egui::Event>) -> Vec<(Pos2, String)> {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 660.0))),
            events,
            focused: true,
            ..Default::default()
        };
        let launcher = &mut self.launcher;
        let out = self.ctx.run_ui(input, |ui| launcher.frame(ui));
        let mut texts = Vec::new();
        for clipped in &out.shapes {
            if let egui::Shape::Text(t) = &clipped.shape
                && clipped.clip_rect.intersects(t.visual_bounding_rect())
            {
                texts.push((t.pos, t.galley.text().to_string()));
            }
        }
        texts
    }

    fn shows(&mut self, part: &str) -> bool {
        self.frame(vec![]).iter().any(|(_, t)| t.contains(part))
    }

    fn found(&mut self, apps: Vec<App>) {
        self.launcher.tx.send(Msg::Apps(Ok(apps))).unwrap();
        self.frame(vec![]);
        self.frame(vec![]);
    }

    fn selected_name(&self) -> &str {
        &self.launcher.apps[self.launcher.selected.unwrap()].name
    }

    /// An app that adds one line to `<name>.log` each time it is started.
    fn logging_app(&self, name: &str) -> App {
        let log = self.dir.join(format!("{name}.log"));
        let mut a = app(name);
        a.target = Some(Target {
            exe: win::windows_program("System32\\cmd.exe"),
            args: format!("/d /c echo x>>\"{}\"", log.display()),
            cwd: None,
        });
        a
    }

    fn starts(&self, name: &str) -> usize {
        std::thread::sleep(Duration::from_millis(1500));
        std::fs::read_to_string(self.dir.join(format!("{name}.log"))).map_or(0, |s| s.lines().count())
    }
}

fn app(name: &str) -> App {
    App {
        name: name.into(),
        detail: format!("C:\\Program Files\\{name}\\app.exe"),
        target: Some(Target { exe: PathBuf::from("C:\\nowhere\\app.exe"), args: String::new(), cwd: None }),
        app_id: None,
        icon_source: name.into(),
    }
}

fn key(key: Key, repeat: bool) -> egui::Event {
    egui::Event::Key { key, physical_key: None, pressed: true, repeat, modifiers: Modifiers::NONE }
}

fn release(key: Key) -> egui::Event {
    egui::Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE }
}

#[test]
fn holding_enter_or_pressing_it_twice_starts_once() {
    let mut h = Harness::new("enter");
    let a = h.logging_app("one");
    h.found(vec![a]);
    h.frame(vec![key(Key::Enter, false)]);
    for _ in 0..10 {
        h.frame(vec![key(Key::Enter, true)]);
    }
    h.frame(vec![release(Key::Enter)]);
    h.frame(vec![key(Key::Enter, false)]);
    assert_eq!(h.starts("one"), 1);
}

#[test]
fn enter_on_a_focused_button_does_not_launch() {
    let mut h = Harness::new("focus");
    let a = h.logging_app("one");
    h.found(vec![a]);
    h.ctx.memory_mut(|m| m.request_focus(Id::new("some-button")));
    h.frame(vec![key(Key::Enter, false)]);
    assert_eq!(h.starts("one"), 0);
}

#[test]
fn typing_selects_the_best_match() {
    let mut h = Harness::new("search");
    // "7-Zip" matches "c" only through its path; "Calculator" starts with it.
    h.found(vec![app("7-Zip"), app("Calculator")]);
    assert_eq!(h.selected_name(), "7-Zip");
    h.frame(vec![egui::Event::Text("c".into())]);
    h.frame(vec![]);
    assert_eq!(h.selected_name(), "Calculator");
}

#[test]
fn the_list_fills_its_height_and_follows_the_arrow_keys() {
    let mut h = Harness::new("list");
    h.found((0..300).map(|i| app(&format!("App {i:03}"))).collect());
    let rows = |texts: &[(Pos2, String)]| -> Vec<(f32, String)> {
        texts.iter().filter(|(p, t)| p.x < 600.0 && t.starts_with("App ")).map(|(p, t)| (p.y, t.clone())).collect()
    };
    let shown = rows(&h.frame(vec![]));
    assert!(shown.last().unwrap().0 > 660.0 - 90.0, "list ends at {:?}", shown.last());
    for _ in 0..40 {
        h.frame(vec![key(Key::ArrowDown, true)]);
    }
    for _ in 0..30 {
        h.frame(vec![]);
    }
    let shown = rows(&h.frame(vec![]));
    assert!(shown.iter().any(|(_, t)| t == "App 040"), "{shown:?}");
}

#[test]
fn the_list_has_no_blank_end_and_jumps_back_to_an_off_screen_selection() {
    let mut h = Harness::new("jump");
    h.found((0..300).map(|i| app(&format!("App {i:03}"))).collect());
    let rows = |texts: Vec<(Pos2, String)>| -> Vec<(f32, String)> {
        texts.into_iter().filter(|(p, t)| p.x < 600.0 && t.starts_with("App ")).map(|(p, t)| (p.y, t)).collect()
    };
    // Scroll to the very end with the mouse wheel.
    h.frame(vec![
        egui::Event::PointerMoved(Pos2::new(300.0, 400.0)),
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: Vec2::new(0.0, -100_000.0),
            modifiers: Modifiers::NONE,
            phase: egui::TouchPhase::Move,
        },
    ]);
    for _ in 0..60 {
        h.frame(vec![]);
    }
    let shown = rows(h.frame(vec![]));
    let (y, name) = shown.last().unwrap();
    assert!(name == "App 299" && *y > 660.0 - 90.0, "list ends with {name} at {y}");
    // The selection (App 000) is far above; arrow down must show it again.
    h.frame(vec![key(Key::ArrowDown, false)]);
    for _ in 0..60 {
        h.frame(vec![]);
    }
    let shown = rows(h.frame(vec![]));
    assert!(shown.iter().any(|(_, t)| t == "App 001"), "{shown:?}");
}

#[test]
fn every_icon_request_ends_with_a_repaint() {
    let ctx = egui::Context::default();
    let repaints = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = repaints.clone();
    ctx.set_request_repaint_callback(move |_| {
        count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    });
    let (tx, rx) = channel();
    let requests = spawn_icon_worker(tx, ctx.clone());
    let icon = win::windows_program("explorer.exe").display().to_string();
    requests.send(icon.clone()).unwrap();
    rx.recv_timeout(Duration::from_secs(20)).unwrap();
    std::thread::sleep(Duration::from_millis(200));
    let _ = ctx.run_ui(Default::default(), |_| {});
    let _ = ctx.run_ui(Default::default(), |_| {});
    let before = repaints.load(std::sync::atomic::Ordering::SeqCst);
    requests.send(icon).unwrap();
    rx.recv_timeout(Duration::from_secs(20)).unwrap();
    let started = Instant::now();
    while repaints.load(std::sync::atomic::Ordering::SeqCst) == before {
        assert!(started.elapsed() < Duration::from_secs(5), "the window was never told to repaint");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn search_errors_are_visible_with_an_empty_list() {
    let mut h = Harness::new("error");
    h.launcher.tx.send(Msg::Apps(Err("cannot run PowerShell: boom".into()))).unwrap();
    h.frame(vec![]);
    assert!(h.shows("cannot run PowerShell"));
}

#[test]
fn a_program_added_while_searching_is_kept() {
    let mut h = Harness::new("custom");
    let exe = h.dir.join("Mine.exe");
    std::fs::write(&exe, "").unwrap();
    h.launcher.add_custom(exe);
    h.found(vec![app("Other")]);
    assert_eq!(h.selected_name(), "Mine");
    assert_eq!(h.launcher.apps.len(), 2);
}

#[test]
fn adding_the_same_program_again_does_not_duplicate_it() {
    let mut h = Harness::new("again");
    let exe = h.dir.join("Mine.exe");
    std::fs::write(&exe, "").unwrap();
    h.found(vec![app("Other")]);
    for _ in 0..3 {
        h.launcher.add_custom(exe.clone());
    }
    assert_eq!(h.launcher.apps.len(), 2);
    assert_eq!(h.selected_name(), "Mine");
}

#[test]
fn a_cancelled_file_dialog_frees_the_browse_button() {
    let mut h = Harness::new("browse");
    h.launcher.browsing = true;
    h.launcher.tx.send(Msg::Picked(None)).unwrap();
    h.frame(vec![]);
    assert!(!h.launcher.browsing);
}

#[test]
fn a_profile_removed_outside_is_announced() {
    let mut h = Harness::new("gone");
    h.found(vec![app("A")]);
    h.launcher.new_profile = "work".into();
    h.launcher.create_profile();
    std::fs::remove_dir(h.launcher.root.join("work")).unwrap();
    h.launcher.refresh_profiles();
    assert_eq!(h.launcher.profile, None);
    assert!(h.shows("'work' no longer exists"));
}

#[test]
fn creating_an_existing_profile_in_other_case_selects_it() {
    let mut h = Harness::new("case");
    std::fs::create_dir(h.launcher.root.join("work")).unwrap();
    h.launcher.new_profile = "Work".into();
    h.launcher.create_profile();
    assert_eq!(h.launcher.profile.as_deref(), Some("work"));
}

#[test]
fn the_click_that_brings_the_window_back_does_not_start_in_another_profile() {
    let mut h = Harness::new("lost");
    let a = h.logging_app("one");
    h.found(vec![a]);
    h.launcher.new_profile = "work".into();
    h.launcher.create_profile();
    std::fs::remove_dir(h.launcher.root.join("work")).unwrap();
    // The window was in the background; it comes back together with Enter.
    h.launcher.was_focused = false;
    h.frame(vec![key(Key::Enter, false)]);
    assert_eq!(h.starts("one"), 0);
    assert!(h.shows("'work' no longer exists"));
}

/// Clicks on the painted text `label`; `times` in quick succession.
fn click(h: &mut Harness, label: &str, times: usize) {
    let texts = h.frame(vec![]);
    let at = texts.iter().find(|(_, t)| t == label).unwrap_or_else(|| panic!("no '{label}' in {texts:?}")).0 + Vec2::new(4.0, 6.0);
    for _ in 0..times {
        for pressed in [true, false] {
            h.frame(vec![
                egui::Event::PointerMoved(at),
                egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE },
            ]);
        }
    }
    h.frame(vec![]);
}

fn with_profiles(name: &str) -> Harness {
    let mut h = Harness::new(name);
    h.found(vec![app("A")]);
    for p in ["home", "work"] {
        h.launcher.new_profile = p.into();
        h.launcher.create_profile();
    }
    h.frame(vec![]);
    h
}

#[test]
fn a_double_click_does_not_delete_a_profile() {
    let mut h = with_profiles("double");
    click(&mut h, "Delete profile", 2);
    assert!(h.launcher.root.join("work").is_dir(), "deleted without a real confirmation");
    assert!(h.shows("delete profile 'work'"));
}

#[test]
fn choosing_another_profile_withdraws_the_delete_confirmation() {
    let mut h = with_profiles("disarm");
    click(&mut h, "Delete profile", 1);
    for p in ["home", "work"] {
        h.launcher.profile = Some(p.into());
        h.frame(vec![]);
    }
    assert!(h.shows("Delete profile"), "still armed after switching away and back");
    assert!(!h.shows("Click again"));
}

#[test]
fn a_long_profile_name_stays_inside_the_card() {
    let mut h = with_profiles("long");
    h.launcher.new_profile = "W".repeat(64);
    h.launcher.create_profile();
    let right = 1000.0 - 20.0;
    let input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 660.0))),
        ..Default::default()
    };
    let launcher = &mut h.launcher;
    let out = h.ctx.run_ui(input, |ui| launcher.frame(ui));
    for clipped in &out.shapes {
        if let egui::Shape::Text(t) = &clipped.shape
            && t.galley.text().starts_with("WWW")
        {
            let end = t.visual_bounding_rect().right();
            assert!(end <= right, "{} ends at {end}", t.galley.text());
        }
    }
}

#[test]
fn a_profile_is_deleted_in_the_background() {
    let mut h = with_profiles("background");
    let cache = h.launcher.root.join("work").join("cache");
    std::fs::create_dir_all(&cache).unwrap();
    for i in 0..500 {
        std::fs::write(cache.join(i.to_string()), "x").unwrap();
    }
    click(&mut h, "Delete profile", 1);
    std::thread::sleep(Duration::from_millis(400)); // a second, separate click
    for _ in 0..30 {
        h.frame(vec![]);
    }
    click(&mut h, "Click again to delete", 1);
    let started = Instant::now();
    while h.launcher.deleting.is_some() {
        assert!(started.elapsed() < Duration::from_secs(30), "never finished");
        std::thread::sleep(Duration::from_millis(20));
        h.frame(vec![]);
    }
    assert!(!h.launcher.root.join("work").exists());
    assert_eq!(h.launcher.profile, None);
    assert!(h.shows("Deleted profile 'work'"));
}

#[test]
fn a_profile_being_deleted_cannot_be_started_or_created() {
    let mut h = Harness::new("busy");
    h.found(vec![app("A")]);
    // Not a valid profile name, so even a broken guard touches no folder.
    h.launcher.profile = Some("no.such".into());
    h.launcher.deleting = Some(("no.such".into(), None));
    h.launcher.launch_selected();
    assert!(h.shows("still being deleted"));
    h.launcher.status = None;
    h.launcher.new_profile = "NO.SUCH".into();
    h.launcher.create_profile();
    assert!(h.shows("still being deleted"));
}

#[test]
fn animation_effects_off_also_stops_the_list_from_gliding() {
    let ctx = egui::Context::default();
    setup_style(&ctx, &Theme::new(true), false);
    let style = ctx.style_of(egui::Theme::Dark);
    assert_eq!(style.animation_time, 0.0);
    assert_eq!(style.scroll_animation, egui::style::ScrollAnimation::none());
}
