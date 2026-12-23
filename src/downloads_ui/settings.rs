//! The part of the settings about downloads.

use super::*;

const LIMITS: [(u32, &str); 6] = [
    (0, "No limit"),
    (500, "500 KB/s"),
    (1000, "1 MB/s"),
    (2000, "2 MB/s"),
    (5000, "5 MB/s"),
    (10000, "10 MB/s"),
];

/// What is said about yt-dlp.
fn about_tool(version: Option<&str>, updates: bool) -> String {
    match version {
        Some(v) if updates => format!("Version {v}. Looks for updates weekly."),
        Some(v) => format!("Version {v}. Automatic updates are off."),
        None => "HomeTube fetches it with your first download.".into(),
    }
}

impl App {
    pub fn tab_downloads(&mut self, ui: &mut Ui, s: &mut Settings) {
        let pal = self.pal;
        panel_card(ui, &pal, "Download folder", "tab-dl-folder", |ui| {
            let root = self.download_root();
            let own = !s.download_dir.trim().is_empty();
            let mut list: Vec<Doing> = Vec::new();
            if own {
                list.push((None, "Reset", Tone::Plain));
            }
            list.push((Some(ICON_OPEN_IN_NEW), "Open", Tone::Soft));
            list.push((Some(ICON_FOLDER_OPEN.outlined()), "Change", Tone::Soft));
            let mut b = action_row(ui, "Saved in", &downloads::short_path(&root), &list, &pal);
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
            note(
                ui,
                if !root.is_dir() {
                    "HomeTube makes this folder with your first download."
                } else {
                    "Downloads shows every video and song in this folder, also ones you put there yourself."
                },
                &pal,
            );
        });
        ui.add_space(16.0);
        panel_card(ui, &pal, "Defaults", "tab-dl-usual", |ui| {
            toggle_row(
                ui,
                "Ask before each download",
                "Off starts at once with the defaults below",
                &mut s.dl_ask,
                &pal,
            );
            ui.add_space(8.0);
            options_form(ui, &pal, &mut s.dl, None, false, true);
        });
        ui.add_space(16.0);
        panel_card(ui, &pal, "Speed", "tab-dl-speed", |ui| {
            let mut at_once = s.dl_at_once.clamp(1, 5) as f32;
            let at_once_label = format!("{}", s.dl_at_once.clamp(1, 5));
            if slider_row(
                ui,
                "dl-at-once",
                "Downloads at the same time",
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
            Row::menu("dl-limit", "Speed limit for each download").show(
                ui,
                &LIMITS,
                0,
                &mut s.dl_limit,
                &pal,
            );
        });
        ui.add_space(16.0);
        panel_card(ui, &pal, "Downloader", "tab-dl-tool", |ui| {
            let version = self.downloads.version();
            let about = about_tool(version.as_deref(), s.auto_update_tools);
            let label = match (&self.saving.update, &version) {
                (Some(_), _) => "Working…",
                (_, Some(_)) => "Check for an update",
                _ => "Get it now",
            };
            if action_row(
                ui,
                "yt-dlp",
                &about,
                &[(Some(ICON_REFRESH), label, Tone::Soft)],
                &pal,
            )[0]
            .clicked()
                && self.saving.update.is_none()
                && self.downloads.allowed
            {
                let d = self.downloads.clone();
                self.saving.update = Some(Fetch::run(ui.ctx(), move || d.update_tool()));
            }
            ui.add_space(4.0);
            note(
                ui,
                "Downloads come straight from YouTube, not through your server. A proxy set in Advanced is used here too.",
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_says_whether_yt_dlp_is_kept_new() {
        assert!(about_tool(Some("2026.1"), true).ends_with("Looks for updates weekly."));
        assert!(about_tool(Some("2026.1"), false).ends_with("updates are off."));
        // Before the first download there is no version, whatever the setting is.
        assert_eq!(about_tool(None, true), about_tool(None, false));
    }
}
