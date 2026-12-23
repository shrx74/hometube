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

const NAMES: [(u8, &str); 3] = [(0, "Title"), (1, "Channel - Title"), (2, "Date - Title")];

/// A row where one of a few things is chosen.
pub(super) struct Row<'a> {
    id: &'a str,
    label: &'a str,
    about: &'a str,
    menu: bool,
}

impl<'a> Row<'a> {
    pub(super) fn menu(id: &'a str, label: &'a str) -> Self {
        Self {
            id,
            label,
            about: "",
            menu: true,
        }
    }

    fn segments(id: &'a str, label: &'a str, about: &'a str) -> Self {
        Self {
            id,
            label,
            about,
            menu: false,
        }
    }

    /// `other` is the place that shows as chosen when the value is none of the options, as a
    /// damaged settings file can have it. With `usize::MAX` none does.
    pub(super) fn show<T: Copy, V: PartialEq<T> + From<T>>(
        &self,
        ui: &mut Ui,
        options: &[(T, &str)],
        other: usize,
        value: &mut V,
        pal: &Pal,
    ) {
        let names: Vec<&str> = options.iter().map(|o| o.1).collect();
        let on = options.iter().position(|o| *value == o.0).unwrap_or(other);
        let picked = if self.menu {
            dropdown_row(ui, self.id, self.label, self.about, &names, on, pal)
        } else {
            segmented_row(ui, self.id, self.label, self.about, &names, on, pal)
        };
        if let Some((v, _)) = picked.and_then(|i| options.get(i)) {
            *value = V::from(*v);
        }
    }
}

/// The heights to choose from, tallest first, and how much the file would weigh if that is known.
fn heights(probe: Option<&Probe>) -> Vec<(i64, u64)> {
    match probe {
        Some(p) if !p.heights.is_empty() => p.heights.clone(),
        _ => USUAL.iter().map(|h| (*h, 0)).collect(),
    }
}

fn height_names(offered: &[(i64, u64)]) -> Vec<String> {
    let each = offered.iter().map(|(h, size)| match size {
        0 => format!("{h}p"),
        s => format!("{h}p · {}", bytes_text(*s)),
    });
    std::iter::once("Best".into()).chain(each).collect()
}

/// Which line of `height_names` is chosen: the one yt-dlp would take, which is the next smaller
/// one when a video doesn't have exactly this. None when a stream of its own was picked.
fn height_on(o: &DlOptions, offered: &[(i64, u64)]) -> usize {
    if !o.exact.is_empty() {
        usize::MAX
    } else if o.height == 0 {
        0
    } else {
        let at = offered.iter().position(|x| x.0 <= o.height);
        at.map_or(offered.len(), |i| i + 1)
    }
}

fn choose_height(o: &mut DlOptions, offered: &[(i64, u64)], line: usize) {
    o.exact.clear();
    let of = line.checked_sub(1).and_then(|i| offered.get(i));
    o.height = of.map_or(0, |x| x.0);
}

/// A stream of the other kind means nothing any more.
fn choose_kind(o: &mut DlOptions, audio_only: bool) {
    if o.audio_only != audio_only {
        o.exact.clear();
    }
    o.audio_only = audio_only;
}

/// What the button for one exact stream says.
fn stream_shown<'a>(o: &DlOptions, p: &'a Probe) -> &'a str {
    let on = p.streams.iter().find(|s| s.pick == o.exact);
    on.filter(|_| !o.exact.is_empty())
        .map_or("Automatic", |s| &s.label)
}

/// The subtitles somebody wrote for this video. There can be a hundred, so only the first.
fn langs_text(langs: &[String]) -> String {
    let more = if langs.len() > 14 { "…" } else { "" };
    let some: Vec<&str> = langs.iter().take(14).map(|s| s.as_str()).collect();
    format!("This video has: {}{more}", some.join(", "))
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
    let kinds = ["Video", "Audio only"];
    let on = o.audio_only as usize;
    if let Some(i) = segmented_row(ui, "dl-kind", "Save as", "", &kinds, on, pal) {
        choose_kind(o, i == 1);
    }
    if o.audio_only {
        sound_rows(ui, pal, o, probe);
    } else {
        film_rows(ui, pal, o, probe);
    }
    if !more {
        return;
    }
    ui.add_space(4.0);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 13.0), Sense::hover());
    ui.painter()
        .hline(r.x_range(), r.top(), Stroke::new(1.0, pal.line));
    if !o.audio_only {
        let about = "H.264 plays everywhere, AV1 is the smallest";
        Row::segments("dl-codec", "Video codec", about).show(ui, &CODECS, 0, &mut o.codec, pal);
        let rates = [(false, "As uploaded"), (true, "Up to 30")];
        Row::segments("Frame rate", "Frame rate", "").show(ui, &rates, 0, &mut o.cap_30, pal);
    }
    if one {
        part_rows(ui, pal, o);
        if let Some(p) = probe.filter(|p| !p.streams.is_empty()) {
            stream_row(ui, pal, o, p);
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
    subtitle_rows(ui, pal, o, probe);
    file_rows(ui, pal, o);
}

fn sound_rows(ui: &mut Ui, pal: &Pal, o: &mut DlOptions, probe: Option<&Probe>) {
    Row::menu("dl-audio-fmt", "Format").show(ui, &AUDIO, 0, &mut o.audio_format, pal);
    if matches!(o.audio_format.as_str(), "mp3" | "m4a" | "opus") {
        Row::menu("dl-audio-rate", "Quality").show(ui, &RATES, 0, &mut o.audio_rate, pal);
    }
    if let Some(p) = probe.filter(|p| p.audio_size > 0) {
        let size = bytes_text(p.audio_size);
        note(ui, &format!("The original sound is {size}."), pal);
        ui.add_space(6.0);
    }
}

fn film_rows(ui: &mut Ui, pal: &Pal, o: &mut DlOptions, probe: Option<&Probe>) {
    let offered = heights(probe);
    let names = height_names(&offered);
    let names: Vec<&str> = names.iter().map(|s| s.as_str()).collect();
    let on = height_on(o, &offered);
    if let Some(i) = dropdown_row(ui, "dl-quality", "Quality", "", &names, on, pal) {
        choose_height(o, &offered, i);
    }
    Row::segments("dl-container", "Format", "").show(ui, &CONTAINERS, 0, &mut o.container, pal);
}

/// Where to begin and end, for only a part of a video.
fn part_rows(ui: &mut Ui, pal: &Pal, o: &mut DlOptions) {
    let about = "Empty saves from the beginning";
    field_row(ui, "Start at", about, "0:30", &mut o.from, pal);
    let about = "Empty saves to the end";
    field_row(ui, "Stop at", about, "1:45", &mut o.to, pal);
    if !o.from.trim().is_empty() || !o.to.trim().is_empty() {
        toggle_row(
            ui,
            "Cut at the exact moment",
            "Slower. Without it, a part can begin a few seconds early.",
            &mut o.exact_cuts,
            pal,
        );
    }
}

fn stream_row(ui: &mut Ui, pal: &Pal, o: &mut DlOptions, p: &Probe) {
    let button = [(Some(ICON_TUNE), stream_shown(o, p), Tone::Soft)];
    let about = "Overrides quality and codec";
    let b = action_row(ui, "Exact stream", about, &button, pal).remove(0);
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

fn subtitle_rows(ui: &mut Ui, pal: &Pal, o: &mut DlOptions, probe: Option<&Probe>) {
    toggle_row(
        ui,
        "Subtitles",
        "Saved next to the file, and ready when you watch offline.",
        &mut o.subs,
        pal,
    );
    if !o.subs {
        return;
    }
    field_row(
        ui,
        "Subtitle languages",
        "Codes with commas between them, or all",
        "en, fr",
        &mut o.sub_langs,
        pal,
    );
    if let Some(p) = probe.filter(|p| !p.langs.is_empty()) {
        note(ui, &langs_text(&p.langs), pal);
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

/// What else goes into the file, its name and its folder.
fn file_rows(ui: &mut Ui, pal: &Pal, o: &mut DlOptions) {
    let label = "Sponsor parts";
    let about = "Marked ones become chapters you can jump past";
    let ways = [(0u8, "Keep"), (1, "Mark"), (2, "Cut out")];
    Row::segments(label, label, about).show(ui, &ways, usize::MAX, &mut o.sponsor, pal);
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
    Row::menu("dl-naming", "File name").show(ui, &NAMES, usize::MAX, &mut o.naming, pal);
    toggle_row(
        ui,
        "A folder for each channel",
        "Inside your download folder.",
        &mut o.channel_folder,
        pal,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    const OFFERED: [(i64, u64); 3] = [(1080, 262_000_000), (720, 0), (360, 20_000_000)];

    fn at(height: i64) -> DlOptions {
        DlOptions {
            height,
            ..Default::default()
        }
    }

    #[test]
    fn without_an_answer_the_usual_heights_are_there() {
        let nothing = Probe::default();
        for probe in [None, Some(&nothing)] {
            let h = heights(probe);
            assert_eq!(h.len(), USUAL.len());
            assert!(h.iter().all(|x| x.1 == 0), "no size is made up");
        }
        let some = Probe {
            heights: OFFERED.to_vec(),
            ..Default::default()
        };
        assert_eq!(heights(Some(&some)), OFFERED);
    }

    #[test]
    fn a_height_says_its_size_only_when_it_is_known() {
        let names = height_names(&OFFERED);
        assert_eq!(names, ["Best", "1080p · 262 MB", "720p", "360p · 20.0 MB"]);
        assert_eq!(height_names(&[]), ["Best"]);
    }

    #[test]
    fn the_height_shown_is_the_one_that_will_be_taken() {
        for (wanted, line) in [
            (0, 0),
            (1080, 1),
            // Not there, so the next smaller one is taken.
            (1440, 1),
            (1000, 2),
            (360, 3),
            // All of them are taller: then the smallest.
            (144, 3),
        ] {
            assert_eq!(height_on(&at(wanted), &OFFERED), line, "{wanted}");
        }
        assert_eq!(height_on(&at(720), &[]), 0);
        let mut o = at(1080);
        o.exact = "137+140".into();
        let line = height_on(&o, &OFFERED);
        assert!(height_names(&OFFERED).get(line).is_none());
    }

    #[test]
    fn a_chosen_height_takes_the_place_of_an_exact_stream() {
        let mut o = at(1080);
        for (line, height) in [(2, 720), (0, 0), (3, 360), (9, 0)] {
            o.exact = "137".into();
            choose_height(&mut o, &OFFERED, line);
            assert_eq!((o.height, o.exact.as_str()), (height, ""));
        }
    }

    #[test]
    fn an_exact_stream_goes_only_when_the_kind_changes() {
        let mut o = at(0);
        o.exact = "137".into();
        choose_kind(&mut o, false);
        assert_eq!(o.exact, "137");
        choose_kind(&mut o, true);
        assert!(o.audio_only && o.exact.is_empty());
    }

    #[test]
    fn the_button_names_the_stream_that_was_picked() {
        let stream = |pick: &str, label: &str| downloads::Stream {
            pick: pick.into(),
            label: label.into(),
            ..Default::default()
        };
        let p = Probe {
            streams: vec![stream("", "Broken"), stream("137", "1080p H.264")],
            ..Default::default()
        };
        let shown = |exact: &str| {
            let mut o = at(0);
            o.exact = exact.into();
            stream_shown(&o, &p).to_string()
        };
        assert_eq!(shown("137"), "1080p H.264");
        assert_eq!(shown(""), "Automatic");
        assert_eq!(shown("gone"), "Automatic");
    }

    #[test]
    fn a_long_list_of_languages_is_cut_short() {
        let langs: Vec<String> = (0..15).map(|i| format!("l{i}")).collect();
        let all = langs_text(&langs[..14]);
        assert!(all.ends_with("l12, l13"), "{all}");
        let some = langs_text(&langs);
        assert!(some.ends_with("l12, l13…"), "{some}");
    }
}
