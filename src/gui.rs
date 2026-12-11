//! The window.
use crate::actions::{self, Outcome, Status, Step};
use crate::audit;
use crate::cli::Args;
use crate::config::*;
use crate::dups::{self, ScanResult};
use crate::scan::{self, Drive, Progress};
use crate::servers::{self, Reply};
use crate::{count, human, parse_size};
use eframe::egui::{self, Color32, CornerRadius, Margin, RichText, Stroke, Vec2};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const GREEN: Color32 = Color32::from_rgb(49, 143, 76);
const DEEP: Color32 = Color32::from_rgb(33, 108, 55);
const PAPER: Color32 = Color32::from_rgb(248, 248, 244);
const INK: Color32 = Color32::from_rgb(40, 42, 40);
const SOFT: Color32 = Color32::from_rgb(110, 114, 108);
const LINE: Color32 = Color32::from_rgb(222, 224, 216);
const KEEP: Color32 = Color32::from_rgb(36, 128, 64);
const GO: Color32 = Color32::from_rgb(196, 70, 52);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Page {
    Home,
    Movies,
    Tv,
    Files,
    Names,
    Clean,
    Exclusions,
    Servers,
    Settings,
}
const PAGES: [(Page, &str); 9] = [
    (Page::Home, "Scan"),
    (Page::Movies, "Movies"),
    (Page::Tv, "TV shows"),
    (Page::Files, "All files"),
    (Page::Names, "Names"),
    (Page::Clean, "Clean up"),
    (Page::Exclusions, "Exclusions"),
    (Page::Servers, "Servers"),
    (Page::Settings, "Settings"),
];

enum Job {
    Scan(JoinHandle<Result<ScanResult, String>>),
    Clean(JoinHandle<(Outcome, Vec<Reply>)>),
}

struct Shot {
    path: PathBuf,
    frames: u32,
    asked: bool,
}

pub struct App {
    cfg: Config,
    saved: Config,
    cfg_path: PathBuf,
    page: Page,
    drives: Option<Vec<Drive>>,
    drive_job: Option<JoinHandle<Vec<Drive>>>,
    progress: Arc<Progress>,
    job: Option<Job>,
    result: Option<ScanResult>,
    started: String,
    stamp: String,
    plan: Option<Result<Vec<Step>, String>>,
    confirm: bool,
    outcome: Option<(Outcome, Vec<Reply>)>,
    log: Option<Result<PathBuf, String>>,
    error: Option<String>,
    message: Option<(String, Instant)>,
    tests: HashMap<&'static str, Option<JoinHandle<Reply>>>,
    tested: HashMap<&'static str, Reply>,
    filter: String,
    rule_tab: usize,
    sheep: Option<egui::TextureHandle>,
    shot: Option<Shot>,
    last_save: Instant,
}

pub fn run(args: Args) -> i32 {
    let mut vp = egui::ViewportBuilder::default().with_title("CloneCraft").with_inner_size([1100.0, 1000.0]).with_min_inner_size([820.0, 620.0]);
    if let Some(icon) = load_png(include_bytes!("../assets/icon-256.png")) {
        vp = vp.with_icon(egui::IconData { width: icon.0, height: icon.1, rgba: icon.2 });
    }
    let shot = args.screenshot.is_some();
    if shot {
        vp = vp.with_active(false);
        if cfg!(windows) {
            vp = vp.with_window_level(egui::WindowLevel::AlwaysOnBottom);
        }
    }
    #[allow(unused_mut)]
    let mut opts = eframe::NativeOptions { viewport: vp, ..Default::default() };
    #[cfg(target_os = "macos")]
    if shot {
        opts.event_loop_builder = Some(Box::new(|b| {
            use eframe::egui_winit::winit::platform::macos::EventLoopBuilderExtMacOS;
            b.with_activate_ignoring_other_apps(false);
        }));
    }
    match eframe::run_native("CloneCraft", opts, Box::new(move |cc| Ok(Box::new(App::new(cc, args))))) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("clonecraft: the window could not open: {e}");
            1
        }
    }
}

fn load_png(b: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let i = image::load_from_memory_with_format(b, image::ImageFormat::Png).ok()?.into_rgba8();
    Some((i.width(), i.height(), i.into_raw()))
}

impl App {
    fn new(cc: &eframe::CreationContext, args: Args) -> App {
        style(&cc.egui_ctx);
        let cfg_path = args.config_path();
        let (mut cfg, error) = match Config::load(&cfg_path) {
            Ok(c) => (c, None),
            Err(e) => (Config::default(), Some(format!("Your settings file could not be read, so it won't be changed. Defaults are in use.\n{e}"))),
        };
        let saved = if error.is_some() { cfg.clone() } else { Config::load(&cfg_path).unwrap_or_default() };
        if let Err(e) = args.apply_to(&mut cfg) {
            eprintln!("clonecraft: {e}");
        }
        // Choices given on the command line are for this run; they're only kept if you change something.
        let saved = if error.is_none() { cfg.clone() } else { saved };
        let page = match args.page.as_deref().unwrap_or("") {
            "movies" => Page::Movies,
            "tv" => Page::Tv,
            "files" => Page::Files,
            "names" => Page::Names,
            "clean" => Page::Clean,
            "exclusions" => Page::Exclusions,
            "servers" => Page::Servers,
            "settings" => Page::Settings,
            _ => Page::Home,
        };
        let sheep = load_png(include_bytes!("../assets/sheep.png")).map(|(w, h, px)| cc.egui_ctx.load_texture("sheep", egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &px), egui::TextureOptions::LINEAR));
        let mut app = App {
            // Keys from the environment stay out of the settings file.
            saved: if error.is_some() { Config { roots: vec!["(unreadable settings: not saved)".into()], ..saved } } else { saved },
            cfg,
            cfg_path,
            page,
            drives: None,
            drive_job: Some(std::thread::spawn(scan::drives)),
            progress: Arc::new(Progress::default()),
            job: None,
            result: None,
            started: String::new(),
            stamp: String::new(),
            plan: None,
            confirm: false,
            outcome: None,
            log: None,
            error,
            message: None,
            tests: HashMap::new(),
            tested: HashMap::new(),
            filter: String::new(),
            rule_tab: 0,
            sheep,
            shot: args.screenshot.clone().map(|path| Shot { path, frames: 0, asked: false }),
            last_save: Instant::now(),
        };
        if app.shot.is_some() && !args.modules().is_empty() {
            app.start_scan();
        }
        app
    }

    fn busy(&self) -> bool {
        self.job.is_some()
    }

    fn start_scan(&mut self) {
        self.progress = Arc::new(Progress::default());
        let (cfg, pr) = (self.cfg.clone(), self.progress.clone());
        self.started = audit::now();
        self.stamp = audit::stamp();
        self.plan = None;
        self.outcome = None;
        self.error = None;
        self.job = Some(Job::Scan(std::thread::spawn(move || dups::run(&cfg, &pr))));
    }

    fn start_clean(&mut self) {
        let (Some(r), Some(Ok(steps))) = (self.result.clone(), self.plan.clone()) else { return };
        self.progress = Arc::new(Progress::default());
        let pr = self.progress.clone();
        let servers = self.cfg.clone().with_env().servers;
        self.job = Some(Job::Clean(std::thread::spawn(move || {
            let o = actions::execute(&steps, &r, &pr);
            pr.set("Telling your media servers", 0);
            let replies = servers::refresh(&servers, o.movies_changed, o.tv_changed);
            (o, replies)
        })));
    }

    fn write_log(&mut self) {
        // Taking a picture for a check leaves no trace.
        if self.shot.is_some() {
            return;
        }
        let Some(r) = &self.result else { return };
        let run = audit::Run { started: self.started.clone(), result: Some(r), outcome: self.outcome.as_ref().map(|o| &o.0), servers: self.outcome.as_ref().map_or(&[][..], |o| &o.1) };
        self.log = Some(run.write(&self.cfg.log_dir, &self.stamp));
    }

    fn poll(&mut self) {
        if self.drive_job.as_ref().is_some_and(|h| h.is_finished()) {
            self.drives = self.drive_job.take().and_then(|h| h.join().ok());
        }
        if self.job.as_ref().is_some_and(|j| match j {
            Job::Scan(h) => h.is_finished(),
            Job::Clean(h) => h.is_finished(),
        }) {
            match self.job.take().unwrap() {
                Job::Scan(h) => match h.join() {
                    Ok(Ok(r)) => {
                        let first = Module::ALL.into_iter().find(|m| r.of(*m).next().is_some());
                        self.result = Some(r);
                        self.write_log();
                        if self.page == Page::Home {
                            self.page = match first {
                                Some(Module::Movies) => Page::Movies,
                                Some(Module::Tv) => Page::Tv,
                                Some(Module::Files) => Page::Files,
                                None => Page::Home,
                            };
                        }
                    }
                    Ok(Err(e)) => self.error = Some(e),
                    Err(_) => self.error = Some("The scan stopped unexpectedly.".into()),
                },
                Job::Clean(h) => match h.join() {
                    Ok(o) => {
                        self.outcome = Some(o);
                        self.write_log();
                        self.plan = None;
                    }
                    Err(_) => self.error = Some("The clean-up stopped unexpectedly. See the log for what was done.".into()),
                },
            }
        }
        for (n, h) in self.tests.iter_mut() {
            if h.as_ref().is_some_and(|h| h.is_finished()) {
                if let Some(Ok(r)) = h.take().map(|h| h.join()) {
                    self.tested.insert(n, r);
                }
            }
        }
        if self.shot.is_none() && self.cfg != self.saved && self.last_save.elapsed() > Duration::from_secs(1) && !self.saved.roots.iter().any(|r| r.starts_with("(unreadable")) {
            self.last_save = Instant::now();
            match self.cfg.save(&self.cfg_path) {
                Ok(()) => self.saved = self.cfg.clone(),
                Err(e) => self.flash(format!("Settings could not be saved: {e}")),
            }
        }
    }

    fn flash(&mut self, s: String) {
        self.message = Some((s, Instant::now()));
    }
}

fn style(ctx: &egui::Context) {
    let mut s = (*ctx.style()).clone();
    let v = &mut s.visuals;
    *v = egui::Visuals::light();
    v.panel_fill = GREEN;
    v.window_fill = PAPER;
    v.extreme_bg_color = Color32::WHITE;
    v.override_text_color = None;
    v.selection.bg_fill = Color32::from_rgb(170, 214, 180);
    v.selection.stroke = Stroke::new(1.0_f32, DEEP);
    v.hyperlink_color = DEEP;
    for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.noninteractive, &mut v.widgets.open] {
        w.corner_radius = CornerRadius::same(7);
    }
    v.widgets.inactive.weak_bg_fill = Color32::from_rgb(236, 238, 230);
    v.widgets.inactive.bg_fill = Color32::from_rgb(230, 233, 224);
    v.widgets.hovered.weak_bg_fill = Color32::from_rgb(222, 236, 224);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, INK);
    v.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, INK);
    v.window_corner_radius = CornerRadius::same(14);
    s.spacing.item_spacing = Vec2::new(8.0, 7.0);
    s.spacing.button_padding = Vec2::new(12.0, 5.0);
    s.spacing.interact_size.y = 26.0;
    use egui::{FontFamily::Proportional, FontId, TextStyle::*};
    s.text_styles = [(Heading, FontId::new(24.0, Proportional)), (Body, FontId::new(14.5, Proportional)), (Button, FontId::new(14.5, Proportional)), (Small, FontId::new(12.0, Proportional)), (Monospace, FontId::new(13.0, egui::FontFamily::Monospace))].into();
    ctx.set_style(s);
}

fn card<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    egui::Frame::new()
        .fill(PAPER)
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::same(16))
        .shadow(egui::epaint::Shadow { offset: [0, 2], blur: 10, spread: 0, color: Color32::from_black_alpha(40) })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

fn big_button(ui: &mut egui::Ui, text: &str, fill: Color32, enabled: bool) -> egui::Response {
    ui.add_enabled(enabled, egui::Button::new(RichText::new(text).size(17.0).strong().color(Color32::WHITE)).fill(fill).min_size(Vec2::new(200.0, 44.0)).corner_radius(CornerRadius::same(22)))
}

fn title(ui: &mut egui::Ui, t: &str, sub: &str) {
    ui.label(RichText::new(t).size(26.0).color(Color32::WHITE).strong());
    if !sub.is_empty() {
        ui.label(RichText::new(sub).color(Color32::from_rgb(222, 240, 226)));
    }
    ui.add_space(8.0);
}

fn reveal(p: &Path) {
    let r = if cfg!(windows) {
        std::process::Command::new("explorer").arg(format!("/select,{}", p.display())).spawn()
    } else if cfg!(target_os = "macos") {
        std::process::Command::new("open").arg("-R").arg(p).spawn()
    } else {
        std::process::Command::new("xdg-open").arg(if p.is_dir() { p } else { p.parent().unwrap_or(p) }).spawn()
    };
    let _ = r;
}

fn open(p: &Path) {
    let _ = if cfg!(windows) {
        std::process::Command::new("explorer").arg(p).spawn()
    } else if cfg!(target_os = "macos") {
        std::process::Command::new("open").arg(p).spawn()
    } else {
        std::process::Command::new("xdg-open").arg(p).spawn()
    };
}

/// One entry per line.
fn lines(ui: &mut egui::Ui, label: &str, hint: &str, v: &mut Vec<String>) {
    ui.label(RichText::new(label).strong().color(INK));
    let mut t = v.join("\n");
    if ui.add(egui::TextEdit::multiline(&mut t).hint_text(hint).desired_rows(3).desired_width(f32::INFINITY)).changed() {
        *v = t.split('\n').map(|s| s.trim_end_matches('\r').to_string()).collect();
    }
}

fn folder(ui: &mut egui::Ui, label: &str, v: &mut String) {
    ui.horizontal(|ui| {
        ui.add_sized([150.0, 24.0], egui::Label::new(RichText::new(label).color(INK)));
        ui.add(egui::TextEdit::singleline(v).desired_width(ui.available_width() - 90.0).hint_text("choose a folder"));
        if ui.button("Browse...").clicked() {
            if let Some(p) = rfd::FileDialog::new().pick_folder() {
                *v = p.to_string_lossy().into_owned();
            }
        }
    });
}

fn size_box(ui: &mut egui::Ui, label: &str, v: &mut Option<u64>) {
    ui.label(RichText::new(label).color(INK));
    let id = ui.id().with(label);
    let mut t = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_else(|| v.map(human).unwrap_or_default());
    let r = ui.add(egui::TextEdit::singleline(&mut t).desired_width(90.0).hint_text("none"));
    if r.changed() {
        if t.trim().is_empty() {
            *v = None;
        } else if let Some(n) = parse_size(&t) {
            *v = Some(n);
        }
    }
    if r.has_focus() {
        ui.data_mut(|d| d.insert_temp(id, t));
    } else {
        ui.data_mut(|d| d.remove::<String>(id));
    }
}

fn combo<T: Copy + PartialEq>(ui: &mut egui::Ui, id: &str, v: &mut T, all: &[T], label: fn(T) -> &'static str) {
    egui::ComboBox::from_id_salt(id).width(240.0).selected_text(label(*v)).show_ui(ui, |ui| {
        for &x in all {
            ui.selectable_value(v, x, label(x));
        }
    });
}

enum Row {
    Head(String),
    Season(String),
    Group(usize),
    File(usize, usize),
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll();
        if self.busy() || self.drive_job.is_some() || self.tests.values().any(|t| t.is_some()) {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        self.screenshot(ctx);

        egui::TopBottomPanel::top("bar").frame(egui::Frame::new().fill(DEEP).inner_margin(Margin::symmetric(14, 9))).show(ctx, |ui| {
            ui.horizontal(|ui| {
                if let Some(t) = &self.sheep {
                    let (r, _) = ui.allocate_exact_size(Vec2::new(22.0, 30.0), egui::Sense::hover());
                    ui.painter().image(t.id(), r, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
                }
                ui.label(RichText::new("CloneCraft").size(19.0).strong().color(Color32::WHITE));
                ui.add_space(12.0);
                for (p, name) in PAGES {
                    let n = self.badge(p);
                    let text = if n > 0 { format!("{name}  {n}") } else { name.to_string() };
                    let sel = self.page == p;
                    let b = egui::Button::new(RichText::new(text).color(if sel { DEEP } else { Color32::WHITE })).fill(if sel { Color32::WHITE } else { Color32::TRANSPARENT }).corner_radius(CornerRadius::same(14)).stroke(Stroke::NONE);
                    if ui.add(b).clicked() {
                        self.page = p;
                    }
                }
            });
        });

        if self.busy() {
            egui::TopBottomPanel::bottom("progress").frame(egui::Frame::new().fill(PAPER).inner_margin(Margin::symmetric(16, 10))).show(ctx, |ui| self.progress_bar(ui));
        } else if let Some(r) = &self.result {
            let (n, bytes) = (r.doomed().len(), r.reclaimable());
            egui::TopBottomPanel::bottom("summary").frame(egui::Frame::new().fill(PAPER).inner_margin(Margin::symmetric(16, 8))).show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("{} with duplicates", count(r.groups.len(), "item"))).color(INK).strong());
                    ui.label(RichText::new(format!("·  {} marked as extra  ·  {} can be freed  ·  {} names to tidy", count(n, "copy"), human(bytes), r.names.len())).color(SOFT));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if self.page != Page::Clean && ui.add(egui::Button::new(RichText::new("Review clean-up").color(Color32::WHITE).strong()).fill(GREEN)).clicked() {
                            self.page = Page::Clean;
                        }
                    });
                });
            });
        }

        egui::CentralPanel::default().frame(egui::Frame::new().fill(GREEN).inner_margin(Margin::symmetric(26, 18))).show(ctx, |ui| {
            if let Some(e) = self.error.clone() {
                egui::Frame::new().fill(Color32::from_rgb(253, 236, 232)).corner_radius(CornerRadius::same(8)).inner_margin(Margin::same(10)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(e).color(GO));
                        if ui.small_button("Dismiss").clicked() {
                            self.error = None;
                        }
                    });
                });
                ui.add_space(8.0);
            }
            match self.page {
                Page::Home => self.home(ui),
                Page::Movies => self.results(ui, Module::Movies),
                Page::Tv => self.results(ui, Module::Tv),
                Page::Files => self.results(ui, Module::Files),
                Page::Names => self.names(ui),
                Page::Clean => self.clean(ui),
                Page::Exclusions => self.exclusions(ui),
                Page::Servers => self.servers(ui),
                Page::Settings => self.settings(ui),
            }
        });

        if self.confirm {
            self.confirm_dialog(ctx);
        }
        if let Some((m, t)) = &self.message {
            if t.elapsed() > Duration::from_secs(5) {
                self.message = None;
            } else {
                egui::Area::new("toast".into()).anchor(egui::Align2::CENTER_BOTTOM, [0.0, -70.0]).show(ctx, |ui| {
                    egui::Frame::new().fill(INK).corner_radius(CornerRadius::same(10)).inner_margin(Margin::symmetric(14, 8)).show(ui, |ui| ui.label(RichText::new(m).color(Color32::WHITE)));
                });
                ctx.request_repaint_after(Duration::from_millis(250));
            }
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if self.shot.is_none() && self.cfg != self.saved && !self.saved.roots.iter().any(|r| r.starts_with("(unreadable")) {
            let _ = self.cfg.save(&self.cfg_path);
        }
    }
}

impl App {
    fn badge(&self, p: Page) -> usize {
        let Some(r) = &self.result else { return 0 };
        match p {
            Page::Movies => r.of(Module::Movies).count(),
            Page::Tv => r.of(Module::Tv).count(),
            Page::Files => r.of(Module::Files).count(),
            Page::Names => r.names.len(),
            _ => 0,
        }
    }

    fn screenshot(&mut self, ctx: &egui::Context) {
        let Some(s) = &mut self.shot else { return };
        ctx.request_repaint();
        if self.job.is_none() {
            s.frames += 1;
        }
        if s.frames >= 120 && !s.asked {
            s.asked = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default()));
        }
        let img = ctx.input(|i| {
            i.raw.events.iter().find_map(|e| match e {
                egui::Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            })
        });
        if let Some(img) = img {
            let [w, h] = img.size;
            let raw: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_array()).collect();
            if let Some(d) = s.path.parent().filter(|d| !d.as_os_str().is_empty()) {
                let _ = std::fs::create_dir_all(d);
            }
            if let Err(e) = image::save_buffer(&s.path, &raw, w as u32, h as u32, image::ColorType::Rgba8) {
                eprintln!("clonecraft: could not save the picture: {e}");
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn progress_bar(&mut self, ui: &mut egui::Ui) {
        let pr = &self.progress;
        let (d, t) = (pr.done.load(Relaxed), pr.total.load(Relaxed));
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(RichText::new(pr.phase.lock().unwrap().clone()).strong().color(INK));
            ui.label(RichText::new(format!("{} found", count(pr.files.load(Relaxed) as usize, "file"))).color(SOFT));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add_enabled(!pr.cancelled(), egui::Button::new("Stop")).clicked() {
                    pr.cancel.store(true, Relaxed);
                }
                let f = if t > 0 { d as f32 / t as f32 } else { 0.0 };
                let mut bar = egui::ProgressBar::new(f).desired_width(ui.available_width() * 0.5).fill(GREEN);
                if t > 0 {
                    bar = bar.show_percentage();
                } else {
                    bar = bar.animate(true);
                }
                ui.add(bar);
            });
        });
        let det = pr.detail.lock().unwrap().clone();
        ui.label(RichText::new(det).small().color(SOFT));
    }

    fn home(&mut self, ui: &mut egui::Ui) {
        let full = ui.available_rect_before_wrap();
        // The two sheep, as on the cover.
        let art_h = (full.height() - 330.0).clamp(220.0, 560.0);
        ui.vertical_centered(|ui| {
            ui.add_space(4.0);
            ui.label(RichText::new("CloneCraft").size(34.0).strong().color(Color32::WHITE));
            ui.label(RichText::new("Find the twins on every drive: movies, TV episodes and any other file.").size(15.0).color(Color32::from_rgb(226, 242, 230)));
        });
        let (art, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), art_h), egui::Sense::hover());
        if let Some(t) = &self.sheep {
            let [w, h] = t.size();
            let sh = art.height() * 0.96;
            let sw = sh * w as f32 / h as f32;
            let gap = sw * 0.06;
            let c = art.center();
            let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
            let left = egui::Rect::from_min_size(egui::pos2(c.x - gap / 2.0 - sw, c.y - sh / 2.0), Vec2::new(sw, sh));
            let right = egui::Rect::from_min_size(egui::pos2(c.x + gap / 2.0, c.y - sh / 2.0), Vec2::new(sw, sh));
            ui.painter().image(t.id(), left, uv, Color32::WHITE);
            ui.painter().image(t.id(), right, egui::Rect::from_min_max(egui::pos2(1.0, 0.0), egui::pos2(0.0, 1.0)), Color32::WHITE);
        }
        ui.add_space(6.0);
        let busy = self.busy();
        card(ui, |ui| {
            ui.columns(3, |c| {
                for (i, (m, what)) in [(Module::Movies, "Same film twice, best copy kept. Spots names like The.Matrix.1999."), (Module::Tv, "Repeated episodes, sorted by series, season and episode."), (Module::Files, "Any identical file: documents, photos, installers, backups.")].into_iter().enumerate() {
                    let ui = &mut c[i];
                    let mut on = self.cfg.modules.contains(&m);
                    let fill = if on { Color32::from_rgb(226, 241, 229) } else { Color32::from_rgb(240, 240, 236) };
                    let r = egui::Frame::new()
                        .fill(fill)
                        .stroke(Stroke::new(if on { 2.0_f32 } else { 1.0 }, if on { GREEN } else { LINE }))
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(Margin::same(10))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.checkbox(&mut on, "");
                                ui.label(RichText::new(format!("{}  {}", i + 1, m.name())).size(16.0).strong().color(INK));
                            });
                            ui.label(RichText::new(what).color(SOFT).size(13.0));
                        })
                        .response
                        .interact(egui::Sense::click());
                    if r.clicked() {
                        on = !on;
                    }
                    if on != self.cfg.modules.contains(&m) {
                        if on {
                            self.cfg.modules.push(m);
                            self.cfg.modules.sort();
                        } else {
                            self.cfg.modules.retain(|x| *x != m);
                        }
                    }
                }
            });
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Look in:").strong().color(INK));
                let all = self.cfg.roots.is_empty();
                if ui.selectable_label(all, "All drives").clicked() {
                    self.cfg.roots.clear();
                }
                match &self.drives {
                    None => {
                        ui.spinner();
                    }
                    Some(ds) => {
                        for d in ds.clone() {
                            let p = d.path.to_string_lossy().into_owned();
                            let on = self.cfg.roots.iter().any(|r| scan::flat(Path::new(r)) == scan::flat(&d.path));
                            let tip = if d.total > 0 { format!("{} - {} free of {}", d.label, human(d.free), human(d.total)) } else { d.label.clone() };
                            if ui.selectable_label(on, &p).on_hover_text(tip).clicked() {
                                if on {
                                    self.cfg.roots.retain(|r| scan::flat(Path::new(r)) != scan::flat(&d.path));
                                } else {
                                    self.cfg.roots.push(p);
                                }
                            }
                        }
                    }
                }
                let extra: Vec<String> = self.cfg.roots.iter().filter(|r| !self.drives.iter().flatten().any(|d| scan::flat(&d.path) == scan::flat(Path::new(r)))).cloned().collect();
                for r in extra {
                    if ui.selectable_label(true, format!("{r}  x")).on_hover_text("Click to remove").clicked() {
                        self.cfg.roots.retain(|x| *x != r);
                    }
                }
                if ui.button("+ Folder...").clicked() {
                    if let Some(p) = rfd::FileDialog::new().pick_folder() {
                        self.cfg.roots.push(p.to_string_lossy().into_owned());
                    }
                }
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let can = !busy && !self.cfg.modules.is_empty();
                if big_button(ui, if busy { "Scanning..." } else { "Scan for duplicates" }, GREEN, can).clicked() {
                    self.start_scan();
                }
                ui.add_space(8.0);
                ui.vertical(|ui| {
                    ui.label(RichText::new("Scanning only looks. Nothing is moved or deleted until you review it and say so.").color(SOFT));
                    let n = self.cfg.exclude.global.paths.iter().filter(|s| !s.trim().is_empty()).count();
                    ui.label(RichText::new(format!("{}{}", if self.cfg.exclude.system_folders { "System folders are skipped" } else { "System folders are included" }, if n > 0 { format!(", plus {}", count(n, "excluded path")) } else { String::new() })).color(SOFT).small());
                });
            });
        });
    }

    fn results(&mut self, ui: &mut egui::Ui, m: Module) {
        let Some(r) = &mut self.result else {
            title(ui, m.name(), "");
            card(ui, |ui| ui.label(RichText::new("Nothing scanned yet. Pick what to look for on the Scan page.").color(INK)));
            return;
        };
        let groups: Vec<usize> = (0..r.groups.len()).filter(|&i| r.groups[i].module == m).collect();
        let bytes: u64 = groups.iter().map(|&i| r.groups[i].reclaim()).sum();
        let sub = match m {
            Module::Movies => "Grouped by film. The best copy is ticked to keep; untick or tick to change your mind.",
            Module::Tv => "Ordered by series, then season and episode.",
            Module::Files => "Identical bytes, checked with a full hash. Biggest savings first.",
        };
        ui.horizontal(|ui| {
            ui.vertical(|ui| title(ui, &format!("{} - {}", m.name(), count(groups.len(), "duplicate group")), sub));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(RichText::new(format!("{} can be freed", human(bytes))).size(18.0).strong().color(Color32::WHITE));
            });
        });
        if !r.modules.contains(&m) {
            card(ui, |ui| ui.label(RichText::new(format!("{} wasn't part of the last scan.", m.name())).color(INK)));
            return;
        }
        if groups.is_empty() {
            card(ui, |ui| ui.label(RichText::new("No duplicates found here.").color(INK)));
            return;
        }
        let f = self.filter.to_lowercase();
        let mut rows = vec![];
        let (mut series, mut season) = (String::new(), u32::MAX);
        for &gi in &groups {
            let g = &r.groups[gi];
            if !f.is_empty() && !g.title.to_lowercase().contains(&f) && !g.files.iter().any(|x| x.path.to_string_lossy().to_lowercase().contains(&f)) {
                continue;
            }
            if m == Module::Tv {
                if g.title != series {
                    series = g.title.clone();
                    season = u32::MAX;
                    let n = groups.iter().filter(|&&i| r.groups[i].title == g.title).count();
                    rows.push(Row::Head(format!("{}   ·   {}", g.title, count(n, "episode"))));
                }
                if g.season != season {
                    season = g.season;
                    rows.push(Row::Season(if season == 0 { "Specials".into() } else if season > 1900 { format!("{season}") } else { format!("Season {season}") }));
                }
            }
            rows.push(Row::Group(gi));
            rows.extend((0..g.files.len()).map(|fi| Row::File(gi, fi)));
        }
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Find:").color(INK));
                ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text("title or folder").desired_width(260.0));
                ui.label(RichText::new("Tick = keep.  At least one copy in every group always stays.").color(SOFT));
            });
            ui.add_space(4.0);
            let mut refused = false;
            egui::ScrollArea::vertical().auto_shrink(false).show_rows(ui, 30.0, rows.len(), |ui, range| {
                for row in &rows[range] {
                    ui.allocate_ui(Vec2::new(ui.available_width(), 23.0), |ui| match row {
                        Row::Head(t) => {
                            ui.label(RichText::new(t).size(17.0).strong().color(DEEP));
                        }
                        Row::Season(t) => {
                            ui.label(RichText::new(t).strong().color(SOFT));
                        }
                        Row::Group(gi) => {
                            let g = &r.groups[*gi];
                            ui.horizontal(|ui| {
                                if m == Module::Tv {
                                    ui.add_space(14.0);
                                    ui.label(RichText::new(&g.sub).strong().color(INK));
                                } else {
                                    ui.label(RichText::new(&g.title).strong().color(INK));
                                    ui.label(RichText::new(&g.sub).color(SOFT));
                                }
                                ui.label(RichText::new(format!("- frees {}", human(g.reclaim()))).color(SOFT));
                            });
                        }
                        Row::File(gi, fi) => {
                            let g = &mut r.groups[*gi];
                            let e = g.files[*fi].clone();
                            ui.horizontal(|ui| {
                                ui.add_space(if m == Module::Tv { 28.0 } else { 14.0 });
                                let mut k = e.keep;
                                if ui.checkbox(&mut k, "").changed() && !g.set_keep(*fi, k) {
                                    refused = true;
                                }
                                let (txt, col) = if e.keep { ("KEEP", KEEP) } else { ("extra", GO) };
                                ui.add_sized([42.0, 20.0], egui::Label::new(RichText::new(txt).small().strong().color(col)));
                                ui.add_sized([72.0, 20.0], egui::Label::new(RichText::new(human(e.size)).color(INK)));
                                if m != Module::Files {
                                    ui.add_sized([150.0, 20.0], egui::Label::new(RichText::new(if e.label.is_empty() { "-" } else { &e.label }).small().color(SOFT)).truncate());
                                }
                                if ui.small_button("Show").on_hover_text("Show in folder").clicked() {
                                    reveal(&e.path);
                                }
                                ui.add(egui::Label::new(RichText::new(e.path.to_string_lossy()).color(INK).size(13.0)).truncate()).on_hover_text(e.path.to_string_lossy());
                            });
                        }
                    });
                }
            });
            if refused {
                self.message = Some(("Every group keeps at least one copy. Tick another copy first.".into(), Instant::now()));
            }
        });
    }

    fn names(&mut self, ui: &mut egui::Ui) {
        title(ui, "Special characters instead of spaces", "Movie names that use dots, underscores, hyphens, tildes or pluses where spaces belong.");
        let Some(r) = &mut self.result else {
            card(ui, |ui| ui.label(RichText::new("Run a scan with Movies ticked to check names.").color(INK)));
            return;
        };
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.checkbox(&mut self.cfg.rename_special, RichText::new("Rename the ticked files during clean-up").color(INK));
                ui.checkbox(&mut self.cfg.check_folder_names, RichText::new("Also check folder names (next scan)").color(INK));
            });
            ui.label(RichText::new("Folders are reported only, never renamed. Subtitles and artwork with the same name are renamed with the film.").color(SOFT).small());
            ui.separator();
            if r.names.is_empty() {
                ui.label(RichText::new("No names found that need tidying.").color(INK));
                return;
            }
            egui::ScrollArea::vertical().auto_shrink(false).show_rows(ui, 46.0, r.names.len(), |ui, range| {
                for n in &mut r.names[range] {
                    ui.allocate_ui(Vec2::new(ui.available_width(), 40.0), |ui| {
                        ui.horizontal(|ui| {
                            ui.add_enabled(!n.folder, egui::Checkbox::without_text(&mut n.apply));
                            ui.vertical(|ui| {
                                ui.horizontal(|ui| {
                                    let name = n.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                                    ui.label(RichText::new(name).color(INK).strong());
                                    ui.label(RichText::new(format!("uses  {}", n.chars)).color(GO).small());
                                    if n.folder {
                                        ui.label(RichText::new("folder").small().color(SOFT));
                                    }
                                });
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new("->").color(SOFT));
                                    ui.label(RichText::new(&n.suggestion).color(KEEP));
                                    ui.add(egui::Label::new(RichText::new(n.path.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()).small().color(SOFT)).truncate());
                                });
                            });
                        });
                    });
                }
            });
        });
    }

    fn clean(&mut self, ui: &mut egui::Ui) {
        title(ui, "Clean up", "Choose what happens to the extra copies, preview it, then confirm.");
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            card(ui, |ui| {
                let before = (self.cfg.mode, self.cfg.delete_to, self.cfg.organize, self.cfg.rename_special, self.cfg.quarantine_dir.clone(), self.cfg.review_dir.clone(), self.cfg.movies_dir.clone(), self.cfg.tv_dir.clone());
                ui.horizontal(|ui| {
                    ui.label(RichText::new("What to do:").strong().color(INK));
                    ui.radio_value(&mut self.cfg.mode, Mode::Delete, "Delete the extra copies");
                    ui.radio_value(&mut self.cfg.mode, Mode::Consolidate, "Consolidate: move them aside and tidy up");
                });
                if self.cfg.mode == Mode::Delete {
                    ui.horizontal(|ui| {
                        ui.add_space(96.0);
                        for d in DeleteTo::ALL {
                            ui.radio_value(&mut self.cfg.delete_to, *d, d.label());
                        }
                    });
                    if self.cfg.delete_to == DeleteTo::Quarantine {
                        folder(ui, "Quarantine folder", &mut self.cfg.quarantine_dir);
                    }
                    if self.cfg.delete_to == DeleteTo::Permanent {
                        ui.label(RichText::new("Permanent deletion can't be undone.").color(GO));
                    }
                } else {
                    folder(ui, "Duplicates go to", &mut self.cfg.review_dir);
                    ui.checkbox(&mut self.cfg.organize, RichText::new("Also file the kept movies and episodes neatly (Movies / Title (Year), TV / Series / Season 01)").color(INK));
                    if self.cfg.organize {
                        folder(ui, "Movies folder", &mut self.cfg.movies_dir);
                        folder(ui, "TV shows folder", &mut self.cfg.tv_dir);
                    }
                }
                ui.checkbox(&mut self.cfg.rename_special, RichText::new("Rename movies that use special characters instead of spaces").color(INK));
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Keep, for videos:").color(INK));
                    combo(ui, "km", &mut self.cfg.keep_media, KeepMedia::ALL, KeepMedia::label);
                    ui.label(RichText::new("other files:").color(INK));
                    combo(ui, "kf", &mut self.cfg.keep_files, KeepFiles::ALL, KeepFiles::label);
                    if ui.add_enabled(self.result.is_some(), egui::Button::new("Apply to results")).on_hover_text("Choose the kept copies again with these rules; your own ticks are replaced").clicked() {
                        if let Some(r) = &mut self.result {
                            dups::reapply(&self.cfg, r);
                            self.plan = None;
                        }
                    }
                });
                let after = (self.cfg.mode, self.cfg.delete_to, self.cfg.organize, self.cfg.rename_special, self.cfg.quarantine_dir.clone(), self.cfg.review_dir.clone(), self.cfg.movies_dir.clone(), self.cfg.tv_dir.clone());
                if before != after {
                    self.plan = None;
                }
            });
            ui.add_space(10.0);
            if let Some((o, replies)) = &self.outcome {
                let log = self.log.clone();
                card(ui, |ui| {
                    ui.label(RichText::new("Finished").size(20.0).strong().color(INK));
                    ui.label(RichText::new(format!("{} done, {} skipped, {} failed.", o.count(Status::Done), o.count(Status::Skipped), o.count(Status::Failed))).color(INK));
                    ui.label(RichText::new(format!("{} freed{}.", human(o.freed), if o.in_trash > 0 { format!(", and {} more once the Recycle Bin / Trash is emptied", human(o.in_trash)) } else { String::new() })).color(INK));
                    for x in replies {
                        ui.label(RichText::new(format!("{}: {}{}", x.server, if x.ok { "" } else { "not refreshed, " }, x.message)).color(if x.ok { KEEP } else { GO }));
                    }
                    for rec in o.records.iter().filter(|r| r.status != Status::Done).take(200) {
                        ui.label(RichText::new(format!("{:?}: {}  ({})", rec.status, rec.from, rec.detail)).small().color(SOFT));
                    }
                    if let Some(Ok(p)) = &log {
                        if ui.button("Open the log").clicked() {
                            open(p);
                        }
                    }
                });
                ui.add_space(10.0);
            }
            let Some(r) = &self.result else {
                card(ui, |ui| ui.label(RichText::new("Run a scan first.").color(INK)));
                return;
            };
            if self.plan.is_none() {
                self.plan = Some(actions::plan(&self.cfg, r));
            }
            let plan = self.plan.clone().unwrap();
            card(ui, |ui| match &plan {
                Err(e) => {
                    ui.label(RichText::new(e).color(GO));
                }
                Ok(steps) => {
                    let gone: u64 = steps.iter().filter(|s| s.kind.removes()).map(|s| s.size).sum();
                    let removes = steps.iter().filter(|s| s.kind.removes()).count();
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(format!("Preview: {}", count(steps.len(), "change"))).size(20.0).strong().color(INK));
                        ui.label(RichText::new(format!("{} extra copies, {}", removes, human(gone))).color(SOFT));
                    });
                    ui.label(RichText::new("Before each file goes, CloneCraft checks again that a kept copy is still on disk and nothing changed since the scan.").small().color(SOFT));
                    ui.add_space(4.0);
                    egui::ScrollArea::vertical().id_salt("plan").max_height(300.0).auto_shrink([false, true]).show_rows(ui, 22.0, steps.len(), |ui, range| {
                        for s in &steps[range] {
                            ui.horizontal(|ui| {
                                ui.add_sized([110.0, 18.0], egui::Label::new(RichText::new(s.kind.label()).small().strong().color(if s.kind.removes() { GO } else { KEEP })));
                                let t = match &s.to {
                                    Some(t) => format!("{}  ->  {}", s.from.display(), t.display()),
                                    None => s.from.display().to_string(),
                                };
                                ui.add(egui::Label::new(RichText::new(t).size(12.5).color(INK)).truncate());
                            });
                        }
                    });
                    ui.add_space(8.0);
                    let label = format!("Clean up {}", count(steps.len(), "item"));
                    if big_button(ui, &label, GO, !steps.is_empty() && !self.busy()).clicked() {
                        self.confirm = true;
                    }
                }
            });
        });
    }

    fn confirm_dialog(&mut self, ctx: &egui::Context) {
        let Some(Ok(steps)) = &self.plan else {
            self.confirm = false;
            return;
        };
        let n = steps.len();
        let what = match (self.cfg.mode, self.cfg.delete_to) {
            (Mode::Delete, DeleteTo::Trash) => "moved to the Recycle Bin / Trash".to_string(),
            (Mode::Delete, DeleteTo::Permanent) => "deleted permanently. This can't be undone".to_string(),
            (Mode::Delete, DeleteTo::Quarantine) => format!("moved to {}", self.cfg.quarantine_dir),
            (Mode::Consolidate, _) => format!("moved to {}", self.cfg.review_dir),
        };
        let removes = steps.iter().filter(|s| s.kind.removes()).count();
        let mut go = false;
        let r = egui::Modal::new("confirm".into()).show(ctx, |ui| {
            ui.set_width(440.0);
            ui.label(RichText::new("Go ahead?").size(22.0).strong().color(INK));
            ui.add_space(4.0);
            ui.label(RichText::new(format!("{} will be {what}.", count(removes, "extra copy"))).color(INK));
            if n > removes {
                ui.label(RichText::new(format!("{} will be renamed or filed.", count(n - removes, "kept file"))).color(INK));
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.add(egui::Button::new(RichText::new("Yes, clean up").color(Color32::WHITE).strong()).fill(GO)).clicked() {
                    go = true;
                }
                if ui.button("Cancel").clicked() {
                    self.confirm = false;
                }
            });
        });
        if r.should_close() {
            self.confirm = false;
        }
        if go {
            self.confirm = false;
            self.start_clean();
        }
    }

    fn exclusions(&mut self, ui: &mut egui::Ui) {
        title(ui, "Exclusions", "Leave things out of every scan, or out of one module only. One entry per line.");
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            card(ui, |ui| {
                ui.checkbox(&mut self.cfg.exclude.system_folders, RichText::new("Skip system and program folders (Windows, Program Files, AppData, Recycle Bin / Trash, /proc, /sys, /usr, Library ...)").color(INK));
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    for (i, n) in ["Everywhere", "Movies", "TV shows", "All files"].iter().enumerate() {
                        ui.selectable_value(&mut self.rule_tab, i, *n);
                    }
                    if ui.button("Restore defaults").clicked() {
                        self.cfg.exclude = Exclude::default();
                    }
                });
                ui.separator();
                let e = &mut self.cfg.exclude;
                let r = match self.rule_tab {
                    1 => &mut e.movies,
                    2 => &mut e.tv,
                    3 => &mut e.files,
                    _ => &mut e.global,
                };
                ui.horizontal(|ui| {
                    lines_with_browse(ui, &mut r.paths);
                });
                ui.columns(2, |c| {
                    lines(&mut c[0], "Names (files or folders)", "sample\ntrailers", &mut r.names);
                    lines(&mut c[1], "File types", "nfo\nsrt", &mut r.extensions);
                    lines(&mut c[0], "Patterns", "*-trailer.*\n**/Backups/**", &mut r.globs);
                    lines(&mut c[1], "Regular expressions", "(?i)\\bcam\\b", &mut r.regexes);
                });
                ui.horizontal(|ui| {
                    size_box(ui, "Skip files smaller than", &mut r.min_size);
                    size_box(ui, "or larger than", &mut r.max_size);
                });
                if let Err(err) = scan::Matcher::new(&self.cfg.exclude, &[]) {
                    ui.label(RichText::new(err).color(GO));
                }
            });
        });
    }

    fn servers(&mut self, ui: &mut egui::Ui) {
        title(ui, "Media servers", "After a clean-up, ask them to rescan. Off unless you turn them on; a server that can't be reached never stops the clean-up.");
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            for name in servers::NAMES {
                card(ui, |ui| {
                    let what = match name {
                        "Plex" => "Refreshes your movie and TV libraries. Key: your X-Plex-Token.",
                        "Radarr" => "Rescans movies on disk. Key: Settings > General > API Key.",
                        "Sonarr" => "Rescans series on disk. Key: Settings > General > API Key.",
                        _ => "Scans all libraries. Key: Dashboard > API Keys.",
                    };
                    let s = servers::get_mut(&mut self.cfg.servers, name);
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut s.enabled, RichText::new(name).size(18.0).strong().color(INK));
                        ui.label(RichText::new(what).color(SOFT));
                    });
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Address").color(INK));
                        ui.add(egui::TextEdit::singleline(&mut s.url).desired_width(260.0));
                        ui.label(RichText::new("Key").color(INK));
                        ui.add(egui::TextEdit::singleline(&mut s.key).password(true).desired_width(240.0));
                        let running = self.tests.get(name).is_some_and(|t| t.is_some());
                        if ui.add_enabled(!running, egui::Button::new("Test")).clicked() {
                            let s = s.clone();
                            self.tests.insert(name, Some(std::thread::spawn(move || servers::test(name, &s))));
                        }
                        if running {
                            ui.spinner();
                        } else if let Some(r) = self.tested.get(name) {
                            ui.label(RichText::new(&r.message).color(if r.ok { KEEP } else { GO }));
                        }
                    });
                });
                ui.add_space(8.0);
            }
            ui.label(RichText::new("Keys are kept in your settings file on this computer. You can also set them in a .env file or as CLONECRAFT_PLEX_KEY and so on.").color(Color32::from_rgb(222, 240, 226)).small());
        });
    }

    fn settings(&mut self, ui: &mut egui::Ui) {
        title(ui, "Settings", "");
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            card(ui, |ui| {
                ui.label(RichText::new("Matching").size(17.0).strong().color(INK));
                egui::Grid::new("match").num_columns(2).spacing([16.0, 8.0]).show(ui, |ui| {
                    ui.label(RichText::new("Videos count as the same when").color(INK));
                    combo(ui, "verify", &mut self.cfg.verify_movies, Verify::ALL, Verify::label);
                    ui.end_row();
                    ui.label(RichText::new("Running times may differ by").color(INK));
                    ui.add(egui::Slider::new(&mut self.cfg.duration_tolerance_secs, 0.0..=600.0).suffix(" s"));
                    ui.end_row();
                    ui.label(RichText::new("Byte-for-byte check").color(INK));
                    combo(ui, "hash", &mut self.cfg.hash, HashKind::ALL, HashKind::label);
                    ui.end_row();
                    ui.label(RichText::new("Keep, for videos").color(INK));
                    combo(ui, "km2", &mut self.cfg.keep_media, KeepMedia::ALL, KeepMedia::label);
                    ui.end_row();
                    ui.label(RichText::new("Keep, for other files").color(INK));
                    combo(ui, "kf2", &mut self.cfg.keep_files, KeepFiles::ALL, KeepFiles::label);
                    ui.end_row();
                });
                lines(ui, "Preferred folders, best first (used to break ties)", "D:\\Media\nE:\\Archive", &mut self.cfg.preferred_paths);
            });
            ui.add_space(10.0);
            card(ui, |ui| {
                ui.label(RichText::new("Logs and exports").size(17.0).strong().color(INK));
                folder(ui, "Log folder", &mut self.cfg.log_dir);
                ui.horizontal(|ui| {
                    if ui.button("Open log folder").clicked() {
                        let _ = std::fs::create_dir_all(&self.cfg.log_dir);
                        open(Path::new(&self.cfg.log_dir));
                    }
                    let has = self.result.is_some();
                    for (label, ext) in [("Export JSON...", "json"), ("Export CSV...", "csv")] {
                        if ui.add_enabled(has, egui::Button::new(label)).clicked() {
                            if let Some(p) = rfd::FileDialog::new().set_file_name(format!("clonecraft-report.{ext}")).save_file() {
                                let run = audit::Run { started: self.started.clone(), result: self.result.as_ref(), outcome: self.outcome.as_ref().map(|o| &o.0), servers: self.outcome.as_ref().map_or(&[][..], |o| &o.1) };
                                let body = if ext == "json" { Ok(serde_json::to_string_pretty(&run.json()).unwrap_or_default()) } else { run.csv() };
                                let r = body.and_then(|b| std::fs::write(&p, b).map_err(|e| e.to_string()));
                                self.message = Some((match r { Ok(()) => format!("Saved {}", p.display()), Err(e) => format!("Could not save: {e}") }, Instant::now()));
                            }
                        }
                    }
                });
                if let Some(l) = &self.log {
                    ui.label(RichText::new(match l { Ok(p) => format!("Last log: {}", p.display()), Err(e) => format!("The log could not be written: {e}") }).small().color(SOFT));
                }
                ui.label(RichText::new(format!("Settings file: {}", self.cfg_path.display())).small().color(SOFT));
                ui.label(RichText::new(format!("CloneCraft {}  -  free software under the GNU GPL v3", env!("CARGO_PKG_VERSION"))).small().color(SOFT));
            });
        });
    }
}

fn lines_with_browse(ui: &mut egui::Ui, v: &mut Vec<String>) {
    ui.vertical(|ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Files and folders").strong().color(INK));
            if ui.small_button("Add folder...").clicked() {
                if let Some(p) = rfd::FileDialog::new().pick_folder() {
                    v.retain(|s| !s.trim().is_empty());
                    v.push(p.to_string_lossy().into_owned());
                }
            }
            if ui.small_button("Add file...").clicked() {
                if let Some(p) = rfd::FileDialog::new().pick_file() {
                    v.retain(|s| !s.trim().is_empty());
                    v.push(p.to_string_lossy().into_owned());
                }
            }
        });
        let mut t = v.join("\n");
        if ui.add(egui::TextEdit::multiline(&mut t).hint_text("D:\\Backups\n/mnt/staging").desired_rows(3).desired_width(f32::INFINITY)).changed() {
            *v = t.split('\n').map(|s| s.trim_end_matches('\r').to_string()).collect();
        }
    });
}
