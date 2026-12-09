#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod actions;
mod config;
mod search;

use config::{AppConfig, SearchRoot, SearchType};
use eframe::egui;
use egui::{Color32, Key, RichText};
use egui_phosphor::{Variant as PhosphorVariant, regular as phosphor};
use search::SearchResult;
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    time::{Duration, Instant},
};

const CANVAS: Color32 = Color32::from_rgb(255, 255, 255);
const SURFACE: Color32 = Color32::WHITE;
const BORDER: Color32 = Color32::from_rgb(220, 220, 220);
const CHECKBOX_BORDER: Color32 = Color32::from_rgb(156, 156, 156);
const FOREGROUND: Color32 = Color32::from_rgb(31, 35, 40);
const MUTED: Color32 = Color32::from_rgb(104, 104, 104);
const BLUE: Color32 = Color32::from_rgb(94, 105, 112);
const BLUE_TINT: Color32 = Color32::from_rgb(239, 239, 239);
const GREEN: Color32 = Color32::from_rgb(31, 136, 61);
const RED: Color32 = Color32::from_rgb(207, 34, 46);

struct SearchMessage {
    generation: u64,
    result: Result<Vec<SearchResult>, String>,
}

#[derive(Clone, Copy)]
enum FileActionKind {
    Open,
    CopyPath,
    CopyFilename,
    CopyFile,
    Reveal,
    Touch,
    OpenWithEditor,
    NormalizeName,
    Rename,
    Delete,
    Archive,
}

struct FileAction {
    kind: FileActionKind,
    path: PathBuf,
}

struct SearchApp {
    config: AppConfig,
    settings_draft: Option<AppConfig>,
    query: String,
    last_submitted_query: String,
    query_deadline: Option<Instant>,
    results: Vec<SearchResult>,
    selected: Option<PathBuf>,
    status: String,
    search_started_at: Option<Instant>,
    feedback: Option<(String, Instant)>,
    error: Option<String>,
    searching: bool,
    search_tx: Sender<SearchMessage>,
    search_rx: Receiver<SearchMessage>,
    search_generation: Arc<AtomicU64>,
    pending_action: Option<FileAction>,
    settings_open: bool,
    rename_target: Option<PathBuf>,
    rename_value: String,
    confirm_delete: Option<PathBuf>,
    search_focus_requested: bool,
    scroll_to_path: Option<PathBuf>,
}

fn paint_search_icon(ui: &mut egui::Ui, color: Color32) {
    ui.add_sized(
        [18.0, 18.0],
        egui::Label::new(
            RichText::new(phosphor::MAGNIFYING_GLASS)
                .size(16.0)
                .color(color),
        ),
    );
}

fn paint_item_icon(ui: &mut egui::Ui, is_folder: bool) {
    let (icon, color) = if is_folder {
        (phosphor::FOLDER, Color32::from_rgb(190, 148, 61))
    } else {
        (phosphor::FILE, Color32::from_rgb(112, 119, 126))
    };
    ui.add_sized(
        [20.0, 20.0],
        egui::Label::new(RichText::new(icon).size(18.0).color(color)),
    );
}

fn highlighted_name(name: &str, query: &str) -> egui::text::LayoutJob {
    let mut normalized = String::new();
    let mut source_ranges = Vec::new();
    for (start, character) in name.char_indices() {
        let end = start + character.len_utf8();
        for lowered in character.to_lowercase() {
            normalized.push(lowered);
            source_ranges.extend(std::iter::repeat_n(start..end, lowered.len_utf8()));
        }
    }

    let mut matches = Vec::new();
    for term in query.split_whitespace().map(str::to_lowercase) {
        if term.is_empty() {
            continue;
        }
        let mut offset = 0;
        while offset < normalized.len() {
            let Some(relative_start) = normalized[offset..].find(&term) else {
                break;
            };
            let start = offset + relative_start;
            let end = start + term.len();
            if let (Some(first), Some(last)) = (
                source_ranges.get(start),
                end.checked_sub(1).and_then(|i| source_ranges.get(i)),
            ) {
                matches.push(first.start..last.end);
            }
            offset = end;
        }
    }
    matches.sort_by_key(|range| range.start);
    let mut merged: Vec<std::ops::Range<usize>> = Vec::new();
    for range in matches {
        if let Some(previous) = merged.last_mut()
            && range.start <= previous.end
        {
            previous.end = previous.end.max(range.end);
        } else {
            merged.push(range);
        }
    }

    let normal = egui::text::TextFormat {
        font_id: egui::FontId::proportional(14.0),
        color: FOREGROUND,
        ..Default::default()
    };
    let matched = egui::text::TextFormat {
        background: Color32::from_rgb(255, 237, 188),
        ..normal.clone()
    };
    let mut job = egui::text::LayoutJob::default();
    let mut cursor = 0;
    for range in merged {
        if cursor < range.start {
            job.append(&name[cursor..range.start], 0.0, normal.clone());
        }
        job.append(&name[range.clone()], 0.0, matched.clone());
        cursor = range.end;
    }
    if cursor < name.len() {
        job.append(&name[cursor..], 0.0, normal);
    }
    job
}

impl SearchApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let mut fonts = egui::FontDefinitions::default();
        #[cfg(target_os = "windows")]
        if let Some(windows_dir) = std::env::var_os("WINDIR") {
            let windows_fonts = PathBuf::from(windows_dir).join("Fonts");
            for (font_name, file_name) in [
                ("Segoe UI Variable", "SegUIVar.ttf"),
                ("Segoe UI", "segoeui.ttf"),
            ] {
                if let Ok(font_data) = std::fs::read(windows_fonts.join(file_name)) {
                    fonts.font_data.insert(
                        font_name.to_owned(),
                        egui::FontData::from_owned(font_data).into(),
                    );
                    if let Some(proportional_fonts) =
                        fonts.families.get_mut(&egui::FontFamily::Proportional)
                    {
                        proportional_fonts.insert(0, font_name.to_owned());
                    }
                    break;
                }
            }
        }
        egui_phosphor::add_to_fonts(&mut fonts, PhosphorVariant::Regular);
        cc.egui_ctx.set_fonts(fonts);

        let mut visuals = egui::Visuals::light();
        visuals.panel_fill = CANVAS;
        visuals.window_fill = SURFACE;
        visuals.window_stroke = egui::Stroke::new(1.0, BORDER);
        visuals.extreme_bg_color = SURFACE;
        visuals.text_edit_bg_color = Some(SURFACE);
        visuals.faint_bg_color = CANVAS;
        visuals.code_bg_color = CANVAS;
        visuals.hyperlink_color = BLUE;
        visuals.weak_text_color = Some(MUTED);
        visuals.error_fg_color = RED;
        visuals.selection.bg_fill = BLUE_TINT;
        visuals.selection.stroke = egui::Stroke::new(1.0, BLUE);

        visuals.widgets.noninteractive.bg_fill = SURFACE;
        visuals.widgets.noninteractive.weak_bg_fill = CANVAS;
        visuals.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0, BORDER);
        visuals.widgets.noninteractive.fg_stroke.color = FOREGROUND;
        visuals.widgets.inactive.bg_fill = SURFACE;
        visuals.widgets.inactive.weak_bg_fill = CANVAS;
        visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1.0, BORDER);
        visuals.widgets.inactive.fg_stroke.color = FOREGROUND;
        visuals.widgets.hovered.bg_fill = Color32::from_rgb(246, 246, 246);
        visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(246, 246, 246);
        visuals.widgets.hovered.bg_stroke =
            egui::Stroke::new(1.0, Color32::from_rgb(205, 205, 205));
        visuals.widgets.hovered.fg_stroke.color = FOREGROUND;
        visuals.widgets.active.bg_fill = BLUE_TINT;
        visuals.widgets.active.weak_bg_fill = BLUE_TINT;
        visuals.widgets.active.bg_stroke = egui::Stroke::new(1.0, BORDER);
        visuals.widgets.active.fg_stroke.color = FOREGROUND;
        visuals.widgets.open.bg_fill = Color32::from_rgb(246, 246, 246);
        visuals.widgets.open.weak_bg_fill = Color32::from_rgb(246, 246, 246);
        visuals.widgets.open.bg_stroke = egui::Stroke::new(1.0, BORDER);
        visuals.widgets.open.fg_stroke.color = FOREGROUND;
        for widget in [
            &mut visuals.widgets.noninteractive,
            &mut visuals.widgets.inactive,
            &mut visuals.widgets.hovered,
            &mut visuals.widgets.active,
            &mut visuals.widgets.open,
        ] {
            widget.corner_radius = egui::CornerRadius::same(4);
        }

        let mut style = (*cc.egui_ctx.style_of(egui::Theme::Light)).clone();
        style.visuals = visuals;
        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
        style.spacing.button_padding = egui::vec2(9.0, 5.0);
        style.spacing.interact_size = egui::vec2(32.0, 28.0);
        cc.egui_ctx.set_style_of(egui::Theme::Light, style);
        cc.egui_ctx.set_theme(egui::Theme::Light);
        cc.egui_ctx.options_mut(|options| {
            options.input_options.max_double_click_delay = 0.5;
        });

        let (search_tx, search_rx) = mpsc::channel();
        let (config, warning) = AppConfig::load();
        let mut app = Self {
            config,
            settings_draft: None,
            query: String::new(),
            last_submitted_query: String::new(),
            query_deadline: None,
            results: Vec::new(),
            selected: None,
            status: String::new(),
            search_started_at: None,
            feedback: None,
            error: warning,
            searching: false,
            search_tx,
            search_rx,
            search_generation: Arc::new(AtomicU64::new(0)),
            pending_action: None,
            settings_open: false,
            rename_target: None,
            rename_value: String::new(),
            confirm_delete: None,
            search_focus_requested: false,
            scroll_to_path: None,
        };
        app.start_search();
        app
    }

    fn start_search(&mut self) {
        let generation = search::next_generation(&self.search_generation);
        let query = self.query.clone();
        let roots = self.config.search_paths();
        let search_type = self.config.search_type;
        let tx = self.search_tx.clone();
        let latest = Arc::clone(&self.search_generation);

        self.results.clear();
        self.selected = None;
        self.scroll_to_path = None;
        self.error = None;
        self.last_submitted_query = query.clone();
        self.query_deadline = None;
        if query.trim().is_empty() {
            self.results.clear();
            self.selected = None;
            self.searching = false;
            self.search_started_at = None;
            self.status.clear();
            return;
        }
        if roots.is_empty() {
            self.results.clear();
            self.selected = None;
            self.searching = false;
            self.search_started_at = None;
            self.status = "No locations included".to_owned();
            return;
        }
        self.searching = true;
        self.status = "Searching…".to_owned();
        self.search_started_at = Some(Instant::now());

        std::thread::spawn(move || {
            let result = search::scan(&roots, &query, search_type, generation, &latest);
            let _ = tx.send(SearchMessage { generation, result });
        });
    }

    fn query_edited(&mut self) {
        let _ = search::next_generation(&self.search_generation);
        self.results.clear();
        self.selected = None;
        self.scroll_to_path = None;
        self.searching = false;
        self.search_started_at = None;
        self.status.clear();
        self.error = None;
        if self.query.trim().is_empty() {
            self.last_submitted_query.clear();
            self.query_deadline = None;
        } else {
            self.query_deadline = Some(Instant::now() + Duration::from_millis(220));
        }
    }

    fn save_config(&mut self) {
        if let Err(error) = self.config.save() {
            self.error = Some(format!("Could not save settings: {error}"));
        }
    }

    fn poll_search(&mut self) {
        while let Ok(message) = self.search_rx.try_recv() {
            if message.generation != self.search_generation.load(Ordering::Relaxed) {
                continue;
            }
            self.searching = false;
            let duration_ms = self
                .search_started_at
                .take()
                .map(|started| started.elapsed().as_millis())
                .unwrap_or_default();
            match message.result {
                Ok(results) => {
                    let count = results.len();
                    self.results = results;
                    if self
                        .selected
                        .as_ref()
                        .is_some_and(|path| !self.results.iter().any(|item| &item.path == path))
                    {
                        self.selected = None;
                    }
                    if self.selected.is_none() {
                        self.selected = self.results.first().map(|item| item.path.clone());
                    }
                    self.status = format!(
                        "{count} result{} · {duration_ms} ms",
                        if count == 1 { "" } else { "s" }
                    );
                    self.error = None;
                }
                Err(error) => {
                    self.results.clear();
                    self.selected = None;
                    self.status = "Search failed".to_owned();
                    self.error = Some(error);
                }
            }
        }
    }

    fn selected_result(&self) -> Option<SearchResult> {
        let selected = self.selected.as_ref()?;
        self.results
            .iter()
            .find(|result| &result.path == selected)
            .cloned()
    }

    fn relative_location(&self, path: &PathBuf) -> String {
        let root_match = self
            .config
            .search_roots
            .iter()
            .filter(|root| root.enabled)
            .filter_map(|root| {
                let root_path = root.search_path();
                path.strip_prefix(&root_path).ok().map(|relative| {
                    (
                        root_path.components().count(),
                        root_path,
                        relative.to_path_buf(),
                    )
                })
            })
            .max_by_key(|(depth, _, _)| *depth);

        let Some((_, root, relative)) = root_match else {
            return path.parent().unwrap_or(path).display().to_string();
        };
        let parent = relative
            .parent()
            .unwrap_or_else(|| std::path::Path::new(""));
        if parent.as_os_str().is_empty() {
            root.file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| root.display().to_string())
        } else {
            parent.display().to_string()
        }
    }

    fn queue_action(&mut self, kind: FileActionKind, path: PathBuf) {
        self.selected = Some(path.clone());
        self.pending_action = Some(FileAction { kind, path });
    }

    fn set_feedback(&mut self, message: &str) {
        self.feedback = Some((message.to_owned(), Instant::now() + Duration::from_secs(3)));
    }

    fn run_pending_action(&mut self, ctx: &egui::Context) {
        let Some(action) = self.pending_action.take() else {
            return;
        };
        let path = action.path;

        let result = match action.kind {
            FileActionKind::Open => actions::open_path(&path).map(|_| "Opened item"),
            FileActionKind::CopyPath => {
                actions::copy_text(path.display().to_string()).map(|_| "Path copied")
            }
            FileActionKind::CopyFilename => {
                actions::copy_text(format!("\"{}\"", actions::filename(&path)))
                    .map(|_| "Filename copied")
            }
            FileActionKind::CopyFile => actions::copy_file(&path).map(|_| "Item copied"),
            FileActionKind::Reveal => {
                actions::reveal_in_file_manager(&path).map(|_| "Opened in file manager")
            }
            FileActionKind::Touch => actions::touch(&path).map(|_| "Updated modification time"),
            FileActionKind::OpenWithEditor => {
                actions::open_with_editor(&path, &self.config.editor())
                    .map(|_| "Opened with editor")
            }
            FileActionKind::NormalizeName => match actions::spaces_to_underscores(&path) {
                Ok(new_path) => {
                    self.selected = Some(new_path);
                    self.start_search();
                    Ok("Renamed item")
                }
                Err(error) => Err(error),
            },
            FileActionKind::Rename => {
                self.rename_value = actions::filename(&path);
                self.rename_target = Some(path);
                return;
            }
            FileActionKind::Delete => {
                self.confirm_delete = Some(path);
                return;
            }
            FileActionKind::Archive => {
                match actions::move_to_archive(&path, &self.config.archive_path()) {
                    Ok(_) => {
                        self.selected = None;
                        self.start_search();
                        Ok("Moved to archive")
                    }
                    Err(error) => Err(error),
                }
            }
        };

        match result {
            Ok(message) => {
                self.error = None;
                if matches!(
                    action.kind,
                    FileActionKind::Open | FileActionKind::OpenWithEditor
                ) {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                }
                if matches!(action.kind, FileActionKind::Touch) {
                    self.start_search();
                }
                self.set_feedback(message);
            }
            Err(error) => self.error = Some(error),
        }
    }

    fn show_context_menu(
        ui: &mut egui::Ui,
        item: &SearchResult,
        pending_action: &mut Option<FileAction>,
    ) {
        let mut queue = |ui: &mut egui::Ui, label: &str, kind| {
            if ui.button(label).clicked() {
                *pending_action = Some(FileAction {
                    kind,
                    path: item.path.clone(),
                });
                ui.close();
            }
        };

        queue(ui, "Open", FileActionKind::Open);
        ui.separator();
        queue(ui, "Copy Path", FileActionKind::CopyPath);
        queue(ui, "Copy Filename", FileActionKind::CopyFilename);
        if cfg!(windows) {
            queue(ui, "Copy File", FileActionKind::CopyFile);
        }
        queue(ui, "Open in File Manager", FileActionKind::Reveal);
        ui.separator();
        queue(ui, "Touch", FileActionKind::Touch);
        if !item.is_folder {
            queue(ui, "Open with Editor", FileActionKind::OpenWithEditor);
        }
        queue(ui, "Spaces to Underscores", FileActionKind::NormalizeName);
        queue(ui, "Rename…", FileActionKind::Rename);
        queue(ui, "Move to Recycle Bin…", FileActionKind::Delete);
        queue(ui, "Move to Archive", FileActionKind::Archive);
    }

    fn show_settings(&mut self, ctx: &egui::Context) {
        if !self.settings_open {
            return;
        }
        let mut open = self.settings_open;
        let mut save = false;
        let mut cancel = false;
        egui::Window::new("Settings")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .show(ctx, |ui| {
                let Some(draft) = self.settings_draft.as_mut() else {
                    return;
                };

                ui.label("Archive Directory");
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.archive_directory)
                            .desired_width(360.0),
                    );
                    if ui
                        .button(format!("{}  Browse…", phosphor::FOLDER_OPEN))
                        .clicked()
                    {
                        if let Some(path) = rfd::FileDialog::new()
                            .set_directory(draft.archive_path())
                            .pick_folder()
                        {
                            draft.archive_directory = path.to_string_lossy().into_owned();
                        }
                    }
                });

                ui.add_space(8.0);
                ui.label("Editor application or script");
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut draft.editor_path).desired_width(360.0));
                    if ui.button(format!("{}  Browse…", phosphor::FILE)).clicked() {
                        let mut dialog = rfd::FileDialog::new();
                        if !draft.editor().as_os_str().is_empty() {
                            if let Some(name) =
                                draft.editor().file_name().and_then(|name| name.to_str())
                            {
                                dialog = dialog.set_file_name(name);
                            }
                        }
                        if let Some(path) = dialog.pick_file() {
                            draft.editor_path = path.to_string_lossy().into_owned();
                        }
                    }
                });

                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if ui.button("Save Settings").clicked() {
                        save = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            });
        self.settings_open = open && !cancel;

        if cancel || !open {
            self.settings_draft = None;
        }
        if save {
            if let Some(mut draft) = self.settings_draft.clone() {
                draft.search_roots = self.config.search_roots.clone();
                draft.search_type = self.config.search_type;
                if let Err(error) = draft.save() {
                    self.error = Some(format!("Could not save settings: {error}"));
                    self.settings_open = true;
                } else {
                    self.config = draft;
                    self.settings_draft = None;
                    self.settings_open = false;
                    self.error = None;
                    self.start_search();
                }
            }
        }
    }

    fn show_rename_dialog(&mut self, ctx: &egui::Context) {
        let Some(target) = self.rename_target.clone() else {
            return;
        };
        let mut open = true;
        let mut save = false;
        let mut cancel = false;
        egui::Window::new("Rename")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .show(ctx, |ui| {
                ui.label("Enter a new file or folder name:");
                let response = ui.text_edit_singleline(&mut self.rename_value);
                if response.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter)) {
                    save = true;
                }
                ui.horizontal(|ui| {
                    if ui.button("Rename").clicked() {
                        save = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            });

        if cancel || !open {
            self.rename_target = None;
        }
        if save {
            match actions::rename(&target, &self.rename_value) {
                Ok(new_path) => {
                    self.selected = Some(new_path);
                    self.rename_target = None;
                    self.start_search();
                    self.error = None;
                    self.set_feedback("Renamed item");
                }
                Err(error) => self.error = Some(error),
            }
        }
    }

    fn show_delete_confirmation(&mut self, ctx: &egui::Context) {
        let Some(path) = self.confirm_delete.clone() else {
            return;
        };
        let mut open = true;
        let mut confirm = false;
        let mut cancel = false;
        egui::Window::new("Move to Recycle Bin")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .show(ctx, |ui| {
                ui.label(format!(
                    "Move this item to the recycle bin?\n{}",
                    path.display()
                ));
                ui.horizontal(|ui| {
                    if ui.button("Move to Recycle Bin").clicked() {
                        confirm = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            });

        if cancel || !open {
            self.confirm_delete = None;
        } else if confirm {
            match actions::move_to_recycle_bin(&path) {
                Ok(()) => {
                    self.confirm_delete = None;
                    self.selected = None;
                    self.start_search();
                    self.error = None;
                    self.set_feedback("Moved to Recycle Bin");
                }
                Err(error) => self.error = Some(error),
            }
        }
    }

    fn move_selection(&mut self, delta: isize) {
        if self.results.is_empty() {
            self.selected = None;
            return;
        }
        let current = self
            .selected
            .as_ref()
            .and_then(|path| self.results.iter().position(|item| &item.path == path));
        let next = match current {
            Some(current) => {
                (current as isize + delta).clamp(0, self.results.len() as isize - 1) as usize
            }
            None if delta < 0 => self.results.len() - 1,
            None => 0,
        };
        self.selected = Some(self.results[next].path.clone());
    }
}

impl eframe::App for SearchApp {
    fn ui(&mut self, root_ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = root_ui.ctx().clone();
        self.poll_search();

        let mut add_location = false;
        let mut remove_location = None;
        let mut roots_changed = false;
        let mut filter_changed = false;
        let search_id = root_ui.make_persistent_id("search-query");

        root_ui
            .painter()
            .rect_filled(root_ui.max_rect(), egui::CornerRadius::ZERO, CANVAS);

        egui::Frame::new()
            .fill(SURFACE)
            .stroke(egui::Stroke::new(1.0, BORDER))
            .corner_radius(egui::CornerRadius::same(8))
            .inner_margin(egui::Margin::same(14))
            .show(root_ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.set_min_height(ui.available_height());
                ui.spacing_mut().item_spacing = egui::vec2(8.0, 6.0);

                let mut query_changed = false;
                egui::Frame::new()
                    .fill(Color32::WHITE)
                    .stroke(egui::Stroke::new(1.0, BORDER))
                    .corner_radius(egui::CornerRadius::same(6))
                    .inner_margin(egui::Margin::symmetric(9, 4))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            paint_search_icon(ui, MUTED);
                            let text_width = (ui.available_width() - 32.0).max(100.0);
                            let search = ui.add_sized(
                                [text_width, 30.0],
                                egui::TextEdit::singleline(&mut self.query)
                                    .id(search_id)
                                    .frame(egui::Frame::NONE)
                                    .margin(egui::Margin::symmetric(0, 0))
                                    .horizontal_align(egui::Align::Min)
                                    .vertical_align(egui::Align::Center)
                                    .hint_text("Search files and folders"),
                            );
                            if !self.search_focus_requested {
                                search.request_focus();
                                self.search_focus_requested = true;
                            }
                            if search.gained_focus()
                                && ui.input(|input| input.key_pressed(Key::Tab))
                                && let Some(mut state) =
                                    egui::text_edit::TextEdit::load_state(ui.ctx(), search.id)
                            {
                                state
                                    .cursor
                                    .set_char_range(Some(egui::text::CCursorRange::two(
                                        egui::text::CCursor::new(0),
                                        egui::text::CCursor::new(self.query.chars().count()),
                                    )));
                                state.store(ui.ctx(), search.id);
                            }
                            query_changed = search.changed();

                            if !self.query.is_empty() {
                                let clear = ui.add_sized(
                                    [24.0, 26.0],
                                    egui::Button::new(
                                        RichText::new(phosphor::X).size(14.0).color(MUTED),
                                    )
                                    .frame(false),
                                );
                                if clear.clicked() {
                                    self.query.clear();
                                    query_changed = true;
                                    search.request_focus();
                                }
                            }
                        });
                    });

                if query_changed {
                    self.query_edited();
                }

                ui.add_space(5.0);
                ui.horizontal(|ui| {
                    for (search_type, label) in [
                        (SearchType::All, "All"),
                        (SearchType::Folders, "Folders"),
                        (SearchType::Files, "Files"),
                    ] {
                        let selected = self.config.search_type == search_type;
                        let response = ui.add(
                            egui::Button::new(label)
                                .selected(selected)
                                .frame(false)
                                .corner_radius(egui::CornerRadius::same(5)),
                        );
                        if selected {
                            let rect = response.rect;
                            ui.painter().hline(
                                rect.x_range(),
                                rect.max.y - 1.0,
                                egui::Stroke::new(2.0, BLUE),
                            );
                        }
                        if response.clicked() && !selected {
                            self.config.search_type = search_type;
                            filter_changed = true;
                        }
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let settings = ui
                            .button(RichText::new(phosphor::GEAR).size(16.0).color(MUTED))
                            .on_hover_text("Settings");
                        if settings.clicked() {
                            self.settings_draft = Some(self.config.clone());
                            self.settings_open = true;
                        }

                        ui.add_space(6.0);
                        let enabled_count = self
                            .config
                            .search_roots
                            .iter()
                            .filter(|root| root.enabled)
                            .count();
                        let root_count = self.config.search_roots.len();
                        ui.menu_button(
                            format!("{enabled_count} of {root_count} locations"),
                            |ui| {
                                ui.set_min_width(340.0);
                                ui.label(RichText::new("Search locations").strong());
                                ui.separator();

                                if self.config.search_roots.is_empty() {
                                    ui.label(
                                        RichText::new("No locations added yet")
                                            .color(MUTED)
                                            .small(),
                                    );
                                }

                                for (index, root) in self.config.search_roots.iter_mut().enumerate()
                                {
                                    let display_name = root
                                        .search_path()
                                        .file_name()
                                        .map(|name| name.to_string_lossy().into_owned())
                                        .unwrap_or_else(|| root.path.clone());
                                    let path = root.path.clone();
                                    ui.horizontal(|ui| {
                                        ui.scope(|ui| {
                                            let checkbox_stroke =
                                                egui::Stroke::new(1.0, CHECKBOX_BORDER);
                                            let widgets = &mut ui.visuals_mut().widgets;
                                            widgets.inactive.bg_stroke = checkbox_stroke;
                                            widgets.hovered.bg_stroke = checkbox_stroke;
                                            widgets.active.bg_stroke = checkbox_stroke;
                                            if ui.checkbox(&mut root.enabled, "").changed() {
                                                roots_changed = true;
                                            }
                                        });
                                        ui.vertical(|ui| {
                                            ui.add(egui::Label::new(display_name).truncate());
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(&path).color(MUTED).small(),
                                                )
                                                .truncate(),
                                            );
                                        });
                                        ui.menu_button(phosphor::DOTS_THREE_VERTICAL, |ui| {
                                            if ui.button("Remove location").clicked() {
                                                remove_location = Some(index);
                                                ui.close();
                                            }
                                        });
                                    });
                                }

                                ui.separator();
                                if ui
                                    .button(format!("{}  Add location", phosphor::PLUS))
                                    .clicked()
                                {
                                    add_location = true;
                                    ui.close();
                                }
                            },
                        );
                        ui.add_space(5.0);
                        paint_item_icon(ui, true);
                    });
                });

                ui.add_space(4.0);
                ui.separator();

                if let Some(error) = self.error.clone() {
                    ui.horizontal(|ui| {
                        ui.colored_label(RED, error);
                        if ui.small_button(phosphor::X).clicked() {
                            self.error = None;
                        }
                    });
                }

                let query_is_empty = self.query.trim().is_empty();
                let result_height = (ui.available_height() - 34.0).max(70.0);
                ui.allocate_ui_with_layout(
                    egui::vec2(ui.available_width(), result_height),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        if query_is_empty {
                            return;
                        }

                        let selected_index = self.scroll_to_path.as_ref().and_then(|path| {
                            self.results.iter().position(|item| &item.path == path)
                        });
                        let mut scroll_area = egui::ScrollArea::vertical()
                            .id_salt("search-results")
                            .auto_shrink([false, false]);
                        if let Some(index) = selected_index {
                            scroll_area = scroll_area.vertical_scroll_offset(index as f32 * 50.0);
                        }

                        if self.results.is_empty() {
                            scroll_area.show(ui, |ui| {
                                ui.centered_and_justified(|ui| {
                                    if self.searching {
                                        ui.horizontal(|ui| {
                                            ui.spinner();
                                            ui.label(RichText::new("Searching…").color(MUTED));
                                        });
                                    } else {
                                        ui.label(
                                            RichText::new("No matching files or folders")
                                                .color(MUTED),
                                        );
                                    }
                                });
                            });
                        } else {
                            scroll_area.show_rows(
                                ui,
                                44.0,
                                self.results.len(),
                                |ui, visible_rows| {
                                    for index in visible_rows {
                                        let Some(item) = self.results.get(index).cloned() else {
                                            continue;
                                        };
                                        let selected = self.selected.as_ref() == Some(&item.path);
                                        let (_, rect) = ui
                                            .allocate_space(egui::vec2(ui.available_width(), 44.0));
                                        let row_fill = if selected {
                                            Color32::from_rgb(238, 238, 238)
                                        } else if ui.rect_contains_pointer(rect) {
                                            Color32::from_rgb(246, 246, 246)
                                        } else {
                                            Color32::TRANSPARENT
                                        };
                                        if row_fill != Color32::TRANSPARENT {
                                            ui.painter().rect_filled(
                                                rect,
                                                egui::CornerRadius::same(5),
                                                row_fill,
                                            );
                                        }

                                        let mut row_ui = ui.new_child(
                                            egui::UiBuilder::new()
                                                .id_salt(("search-result", index))
                                                .max_rect(rect)
                                                .layout(egui::Layout::left_to_right(
                                                    egui::Align::Center,
                                                )),
                                        );
                                        row_ui.add_space(8.0);
                                        paint_item_icon(&mut row_ui, item.is_folder);
                                        row_ui.add_space(7.0);
                                        row_ui.vertical(|ui| {
                                            ui.set_width(ui.available_width());
                                            ui.spacing_mut().item_spacing.y = 1.0;
                                            ui.add(
                                                egui::Label::new(highlighted_name(
                                                    &item.name,
                                                    &self.query,
                                                ))
                                                .truncate(),
                                            );
                                            let location = self.relative_location(&item.path);
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(location).color(MUTED).size(12.0),
                                                )
                                                .truncate()
                                                .sense(egui::Sense::hover()),
                                            );
                                        });

                                        let response = ui.interact(
                                            rect,
                                            ui.make_persistent_id((
                                                "search-result-row",
                                                &item.path,
                                            )),
                                            egui::Sense::click(),
                                        );
                                        if response.clicked() {
                                            self.selected = Some(item.path.clone());
                                        }
                                        if response.double_clicked() {
                                            self.pending_action = Some(FileAction {
                                                kind: FileActionKind::Open,
                                                path: item.path.clone(),
                                            });
                                        }
                                        response.context_menu(|ui| {
                                            Self::show_context_menu(
                                                ui,
                                                &item,
                                                &mut self.pending_action,
                                            );
                                        });
                                    }
                                },
                            );
                            if selected_index.is_some() {
                                self.scroll_to_path = None;
                            }
                        }
                    },
                );

                ui.separator();
                ui.horizontal(|ui| {
                    if let Some((message, expires)) = &self.feedback {
                        if Instant::now() < *expires {
                            ui.label(RichText::new(phosphor::CHECK).color(GREEN).strong());
                            ui.label(RichText::new(message).color(GREEN).small());
                        } else {
                            ui.label(RichText::new(&self.status).color(MUTED).small());
                        }
                    } else {
                        ui.label(RichText::new(&self.status).color(MUTED).small());
                    }
                });
            });

        if let Some(index) = remove_location {
            self.config.search_roots.remove(index);
            roots_changed = true;
        }
        if add_location && let Some(path) = rfd::FileDialog::new().pick_folder() {
            let path = path.to_string_lossy().into_owned();
            if self
                .config
                .search_roots
                .iter()
                .any(|root| root.search_path() == PathBuf::from(&path))
            {
                self.set_feedback("Location is already in the list");
            } else {
                self.config.search_roots.push(SearchRoot {
                    path,
                    enabled: true,
                });
                roots_changed = true;
            }
        }
        if roots_changed || filter_changed {
            self.save_config();
            self.start_search();
        }

        let popup_open = ctx.any_popup_open();
        let modal_open =
            self.settings_open || self.rename_target.is_some() || self.confirm_delete.is_some();
        if !popup_open && !modal_open {
            if ctx.input(|input| input.key_pressed(Key::ArrowDown)) {
                self.move_selection(1);
                self.scroll_to_path = self.selected.clone();
            } else if ctx.input(|input| input.key_pressed(Key::ArrowUp)) {
                self.move_selection(-1);
                self.scroll_to_path = self.selected.clone();
            }

            if ctx.input(|input| input.key_pressed(Key::Enter)) {
                if self.query.trim().is_empty() {
                    // An empty query never opens a result.
                } else if self.query != self.last_submitted_query || self.query_deadline.is_some() {
                    self.start_search();
                } else if let Some(item) = self.selected_result() {
                    self.queue_action(FileActionKind::Open, item.path);
                }
            }
        }

        self.run_pending_action(&ctx);
        self.show_settings(&ctx);
        self.show_rename_dialog(&ctx);
        self.show_delete_confirmation(&ctx);

        if self.searching {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
        if let Some(deadline) = self.query_deadline
            && self.query != self.last_submitted_query
        {
            if Instant::now() >= deadline {
                self.start_search();
            } else {
                ctx.request_repaint_after(Duration::from_millis(40));
            }
        }
        if self
            .feedback
            .as_ref()
            .is_some_and(|(_, expires)| Instant::now() < *expires)
        {
            ctx.request_repaint_after(Duration::from_millis(100));
        } else {
            self.feedback = None;
        }
    }
}
fn main() -> eframe::Result<()> {
    env_logger::init();
    let icon_image =
        image::load_from_memory(include_bytes!("../assets/logo/search-app-icon-256.png"))
            .expect("the bundled Search app icon should be a valid PNG")
            .into_rgba8();
    let (icon_width, icon_height) = icon_image.dimensions();
    let app_icon = egui::IconData {
        rgba: icon_image.into_raw(),
        width: icon_width,
        height: icon_height,
    };

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Search")
            .with_icon(app_icon)
            .with_inner_size([800.0, 450.0])
            .with_min_inner_size([620.0, 340.0]),
        centered: true,
        ..Default::default()
    };
    eframe::run_native(
        "Search",
        options,
        Box::new(|cc| Ok(Box::new(SearchApp::new(cc)))),
    )
}
