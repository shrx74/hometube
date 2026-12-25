//! The part of the settings about downloads.

use super::*;

const BROWSERS: [(&str, &str); 8] = [
    ("", "None"),
    ("firefox", "Firefox"),
    ("chrome", "Chrome"),
    ("chromium", "Chromium"),
    ("brave", "Brave"),
    ("edge", "Edge"),
    ("vivaldi", "Vivaldi"),
    ("opera", "Opera"),
];

const LIMITS: [(u32, &str); 6] = [
    (0, "No limit"),
    (500, "500 KB/s"),
    (1000, "1 MB/s"),
    (2000, "2 MB/s"),
    (5000, "5 MB/s"),
    (10000, "10 MB/s"),
];

impl App {
    pub fn tab_downloads(&mut self, ui: &mut Ui, s: &mut Settings) {
        let pal = self.pal;
        section(ui, &pal, "", "tab-dl-folder", |ui| {
            let root = self.download_root();
            let own = !s.download_dir.trim().is_empty();
            let mut list: Vec<Doing> = Vec::new();
            if own {
                list.push((None, "Reset", Tone::Plain));
            }
            list.push((Some(ICON_FOLDER_OPEN.outlined()), "Open folder", Tone::Soft));
            list.push((Some(ICON_EDIT.outlined()), "Change", Tone::Soft));
            let path = downloads::short_path(&root);
            let now = About::Now(&path);
            let mut b = action_row(ui, "Folder", now, &list, &pal);
            if b.pop().is_some_and(|r| r.clicked()) {
                self.change_download_folder(ui.ctx());
            }
            if b.pop().is_some_and(|r| r.clicked()) {
                self.acts.push(Act::Reveal(root.clone()));
            }
            if b.pop()
                .is_some_and(|r| r.on_hover_text("Back to the usual folder").clicked())
            {
                s.download_dir.clear();
            }
            toggle_row(
                ui,
                "Ask before each download",
                "Without it, downloads start at once with the choices below",
                &mut s.dl_ask,
                &pal,
            );
            word_row(
                ui,
                "dl-browser",
                "Browser sign-in",
                "For videos YouTube shows only to signed-in viewers",
                &BROWSERS,
                &mut s.dl_browser,
                &pal,
            );
        });
        section(ui, &pal, "Defaults", "tab-dl-usual", |ui| {
            options_form(ui, &pal, &mut s.dl, None, false, true);
        });
        section(ui, &pal, "Speed", "tab-dl-speed", |ui| {
            let mut at_once = s.dl_at_once.clamp(1, 5) as f32;
            let at_once_label = format!("{}", s.dl_at_once.clamp(1, 5));
            if slider_row(
                ui,
                "dl-at-once",
                "At the same time",
                "",
                &mut at_once,
                1.0,
                5.0,
                1.0,
                &at_once_label,
                &pal,
            ) {
                s.dl_at_once = (at_once.round() as usize).clamp(1, 5);
            }
            Row::menu("dl-limit", "Speed limit").show(ui, &LIMITS, 0, &mut s.dl_limit, &pal);
        });
        section(ui, &pal, "yt-dlp", "tab-dl-tool", |ui| {
            let version = self.downloads.version();
            let about = version
                .as_deref()
                .unwrap_or("Comes with your first download");
            let label = match (&self.saving.update, &version) {
                (Some(_), _) => "Working…",
                (_, Some(_)) => "Check for an update",
                _ => "Get it now",
            };
            if button_row(
                ui,
                "Version",
                About::Now(about),
                (Some(ICON_REFRESH), label, Tone::Soft),
                &pal,
            ) && self.saving.update.is_none()
                && self.downloads.allowed
            {
                let d = self.downloads.clone();
                self.saving.update = Some(Fetch::run(ui.ctx(), move || d.update_tool()));
            }
            toggle_row(
                ui,
                "Update yt-dlp automatically",
                "Asks GitHub once a week",
                &mut s.auto_update_tools,
                &pal,
            );
            if !downloads::has_ffmpeg() {
                note(
                    ui,
                    "ffmpeg isn't installed. Without it, only simple files up to 360p can be saved.",
                    &pal,
                );
            }
        });
    }
}
