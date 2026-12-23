//! Every choice there is for a download, in its window and in Settings.

use super::*;

const USUAL: [i64; 8] = [2160, 1440, 1080, 720, 480, 360, 240, 144];
const CONTAINERS: [(&str, &str); 3] = [("mp4", "MP4"), ("mkv", "MKV"), ("webm", "WebM")];
const CODECS: [(&str, &str); 4] = [
    ("", "Auto"),
    ("h264", "H.264"),
    ("vp9", "VP9"),
    ("av01", "AV1"),
];
const AUDIO: [(&str, &str); 6] = [
    ("mp3", "MP3"),
    ("m4a", "M4A"),
    ("opus", "Opus"),
    ("flac", "FLAC"),
    ("wav", "WAV"),
    ("original", "Original"),
];
const RATES: [(u32, &str); 5] = [
    (0, "Best"),
    (320, "320 kbps"),
    (256, "256 kbps"),
    (192, "192 kbps"),
    (128, "128 kbps"),
];

fn pick<T: PartialEq + Clone>(
    ui: &mut Ui,
    pal: &Pal,
    label: &str,
    about: &str,
    options: &[(T, &str)],
    value: &mut T,
) {
    let names: Vec<&str> = options.iter().map(|o| o.1).collect();
    let on = options
        .iter()
        .position(|o| o.0 == *value)
        .unwrap_or(usize::MAX);
    if let Some(i) = segmented_row(ui, label, label, about, &names, on, pal) {
        *value = options[i].0.clone();
    }
}

/// Every choice there is for a download. `probe` is what one particular video offers.
pub(super) fn options_form(
    ui: &mut Ui,
    pal: &Pal,
    o: &mut DlOptions,
    probe: Option<&Probe>,
    one: bool,
    more: bool,
) {
    let mut kind = o.audio_only as usize;
    if let Some(i) = segmented_row(
        ui,
        "dl-kind",
        "Save as",
        "",
        &["Video", "Audio only"],
        kind,
        pal,
    ) {
        kind = i;
        if o.audio_only != (i == 1) {
            o.exact.clear();
        }
    }
    o.audio_only = kind == 1;
    if o.audio_only {
        let fmt_labels: Vec<&str> = AUDIO.iter().map(|(_, l)| *l).collect();
        let fmt_on = AUDIO
            .iter()
            .position(|(k, _)| *k == o.audio_format)
            .unwrap_or(0);
        if let Some(i) = dropdown_row(ui, "dl-audio-fmt", "Format", "", &fmt_labels, fmt_on, pal) {
            o.audio_format = AUDIO[i].0.into();
        }
        if matches!(o.audio_format.as_str(), "mp3" | "m4a" | "opus") {
            let rate_labels: Vec<&str> = RATES.iter().map(|(_, l)| *l).collect();
            let rate_on = RATES
                .iter()
                .position(|(r, _)| *r == o.audio_rate)
                .unwrap_or(0);
            if let Some(i) = dropdown_row(
                ui,
                "dl-audio-rate",
                "Quality",
                "",
                &rate_labels,
                rate_on,
                pal,
            ) {
                o.audio_rate = RATES[i].0;
            }
        }
        if let Some(p) = probe.filter(|p| p.audio_size > 0) {
            let size = bytes_text(p.audio_size);
            note(ui, &format!("The original sound is {size}."), pal);
            ui.add_space(6.0);
        }
    } else {
        let offered: Vec<(i64, u64)> = probe
            .map(|p| p.heights.clone())
            .filter(|h| !h.is_empty())
            .unwrap_or_else(|| USUAL.iter().map(|h| (*h, 0)).collect());
        let mut names = vec!["Best".to_string()];
        names.extend(offered.iter().map(|(h, size)| {
            if *size > 0 {
                format!("{h}p · {}", bytes_text(*size))
            } else {
                format!("{h}p")
            }
        }));
        let name_refs: Vec<&str> = names.iter().map(|s| s.as_str()).collect();
        let on = if !o.exact.is_empty() {
            usize::MAX
        } else if o.height == 0 {
            0
        } else {
            offered
                .iter()
                .position(|x| x.0 <= o.height)
                .unwrap_or(offered.len() - 1)
                + 1
        };
        if let Some(i) = dropdown_row(ui, "dl-quality", "Quality", "", &name_refs, on, pal) {
            o.exact.clear();
            o.height = if i == 0 { 0 } else { offered[i - 1].0 };
        }
        let c_labels: Vec<&str> = CONTAINERS.iter().map(|(_, l)| *l).collect();
        let c_on = CONTAINERS
            .iter()
            .position(|(k, _)| *k == o.container)
            .unwrap_or(0);
        if let Some(i) = segmented_row(ui, "dl-container", "Format", "", &c_labels, c_on, pal) {
            o.container = CONTAINERS[i].0.into();
        }
    }
    if !more {
        return;
    }
    ui.add_space(4.0);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 13.0), Sense::hover());
    ui.painter()
        .hline(r.x_range(), r.top(), Stroke::new(1.0, pal.line));
    if !o.audio_only {
        let names: Vec<&str> = CODECS.iter().map(|c| c.1).collect();
        let on = CODECS.iter().position(|c| c.0 == o.codec).unwrap_or(0);
        if let Some(i) = segmented_row(
            ui,
            "dl-codec",
            "Video codec",
            "H.264 plays everywhere, AV1 is the smallest",
            &names,
            on,
            pal,
        ) {
            o.codec = CODECS[i].0.into();
        }
        pick(
            ui,
            pal,
            "Frame rate",
            "",
            &[(false, "As uploaded"), (true, "Up to 30")],
            &mut o.cap_30,
        );
    }
    if one {
        field_row(
            ui,
            "Start at",
            "Empty saves from the beginning",
            "0:30",
            &mut o.from,
            pal,
        );
        field_row(
            ui,
            "Stop at",
            "Empty saves to the end",
            "1:45",
            &mut o.to,
            pal,
        );
        if !o.from.trim().is_empty() || !o.to.trim().is_empty() {
            toggle_row(
                ui,
                "Cut at the exact moment",
                "Slower. Without it, a part can begin a few seconds early.",
                &mut o.exact_cuts,
                pal,
            );
        }
        if let Some(p) = probe.filter(|p| !p.streams.is_empty()) {
            let shown = p
                .streams
                .iter()
                .find(|s| !o.exact.is_empty() && s.pick == o.exact)
                .map(|s| s.label.clone())
                .unwrap_or("Automatic".into());
            let b = action_row(
                ui,
                "Exact stream",
                "Overrides quality and codec",
                &[(Some(ICON_TUNE), &shown, Tone::Soft)],
                pal,
            )
            .remove(0);
            dropdown(&b, 380.0, pal, |ui| {
                egui::ScrollArea::vertical()
                    .max_height(300.0)
                    .show(ui, |ui| {
                        let auto = o.exact.is_empty();
                        if menu_item(ui, auto.then_some(ICON_CHECK), "Automatic", pal) {
                            o.exact.clear();
                        }
                        for s in p.streams.iter().filter(|s| s.audio == o.audio_only) {
                            let on = s.pick == o.exact;
                            let label = format!("{}   #{}", s.label, s.id);
                            if menu_item(ui, on.then_some(ICON_CHECK), &label, pal) {
                                o.exact = s.pick.clone();
                            }
                        }
                    });
            });
        }
    }
    language_row(
        ui,
        "dl-audio-lang",
        "Spoken language",
        "For videos dubbed in several languages",
        Some("Original"),
        &mut o.audio_lang,
        pal,
    );
    toggle_row(
        ui,
        "Subtitles",
        "Saved next to the file, and ready when you watch offline.",
        &mut o.subs,
        pal,
    );
    if o.subs {
        field_row(
            ui,
            "Subtitle languages",
            "Codes with commas between them, or all",
            "en, fr",
            &mut o.sub_langs,
            pal,
        );
        if let Some(p) = probe.filter(|p| !p.langs.is_empty()) {
            let some: Vec<&str> = p.langs.iter().take(14).map(|s| s.as_str()).collect();
            note(
                ui,
                &format!(
                    "This video has: {}{}",
                    some.join(", "),
                    if p.langs.len() > 14 { "…" } else { "" }
                ),
                pal,
            );
        }
        toggle_row(
            ui,
            "Use automatic subtitles too",
            "When nobody wrote any for the video.",
            &mut o.sub_auto,
            pal,
        );
        if !o.audio_only {
            toggle_row(
                ui,
                "Put subtitles inside the video as well",
                "So other players find them too.",
                &mut o.sub_embed,
                pal,
            );
        }
    }
    pick(
        ui,
        pal,
        "Sponsor parts",
        "Marked ones become chapters you can jump past",
        &[(0u8, "Keep"), (1, "Mark"), (2, "Cut out")],
        &mut o.sponsor,
    );
    toggle_row(
        ui,
        "Cover picture",
        "Puts the thumbnail inside the file.",
        &mut o.cover,
        pal,
    );
    toggle_row(
        ui,
        "Title, channel and date",
        "Writes them into the file for other players.",
        &mut o.meta,
        pal,
    );
    toggle_row(
        ui,
        "Chapters",
        "Keeps the video's chapters in the file.",
        &mut o.chapters,
        pal,
    );
    let names = ["Title", "Channel - Title", "Date - Title"];
    if let Some(i) = dropdown_row(
        ui,
        "dl-naming",
        "File name",
        "",
        &names,
        o.naming as usize,
        pal,
    ) {
        o.naming = i as u8;
    }
    toggle_row(
        ui,
        "A folder for each channel",
        "Inside your download folder.",
        &mut o.channel_folder,
        pal,
    );
}
