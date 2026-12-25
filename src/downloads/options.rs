//! What can be chosen for a download, and how yt-dlp is told.

use super::files::clean_name;
use super::folders::{clean_folder, join};
use crate::sponsor::{KINDS, SKIP};
use crate::store::Settings;
use serde::{Deserialize, Serialize};

/// Everything that can be chosen for a download.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DlOptions {
    pub audio_only: bool,
    /// Tallest picture wanted; 0 is the best there is.
    pub height: i64,
    pub cap_30: bool,
    /// "", "h264", "vp9" or "av01".
    pub codec: String,
    /// "mp4", "mkv" or "webm".
    pub container: String,
    /// "original", "mp3", "m4a", "opus", "flac" or "wav".
    pub audio_format: String,
    /// In kbit/s; 0 is the best.
    pub audio_rate: u32,
    /// Such as "es"; empty is the video's own language.
    pub audio_lang: String,
    pub subs: bool,
    /// Such as "en, fr", or "all".
    pub sub_langs: String,
    pub sub_auto: bool,
    pub sub_embed: bool,
    pub cover: bool,
    pub meta: bool,
    pub chapters: bool,
    /// 0 leaves segments alone, 1 marks them as chapters, 2 cuts them out.
    pub sponsor: u8,
    pub exact_cuts: bool,
    /// 0 title, 1 channel and title, 2 date and title.
    pub naming: u8,
    pub channel_folder: bool,
    pub playlist_folder: bool,
    /// The person's own folder inside the download folder that things go to.
    #[serde(default)]
    pub into: String,
    // Only for one download, never remembered.
    #[serde(skip)]
    pub from: String,
    #[serde(skip)]
    pub to: String,
    #[serde(skip)]
    pub exact: String,
}

impl Default for DlOptions {
    fn default() -> Self {
        Self {
            audio_only: false,
            height: 1080,
            cap_30: false,
            codec: String::new(),
            container: "mp4".into(),
            audio_format: "mp3".into(),
            audio_rate: 0,
            audio_lang: String::new(),
            subs: false,
            sub_langs: "en".into(),
            sub_auto: true,
            sub_embed: true,
            cover: true,
            meta: true,
            chapters: true,
            sponsor: 0,
            exact_cuts: true,
            naming: 0,
            channel_folder: false,
            playlist_folder: true,
            into: String::new(),
            from: String::new(),
            to: String::new(),
            exact: String::new(),
        }
    }
}

impl DlOptions {
    /// The folder a playlist of this name goes to, inside the download folder.
    pub fn folder_for(&self, title: &str) -> String {
        let into = clean_folder(&self.into);
        match clean_name(title) {
            own if self.playlist_folder && !own.is_empty() => join(&into, &own),
            _ => into,
        }
    }

    /// "0:10" to "1:30", or what is wrong with it.
    pub fn clip(&self) -> Result<Option<(f64, Option<f64>)>, String> {
        let read = |s: &str, name: &str| match s.trim() {
            "" => Ok(None),
            t => t
                .parse::<f64>()
                .ok()
                .filter(|n| *n >= 0.0 && n.is_finite())
                .or_else(|| crate::api::parse_clock(t))
                .map(Some)
                .ok_or(format!("The {name} time should look like 1:30.")),
        };
        let (from, to) = (read(&self.from, "start")?, read(&self.to, "end")?);
        if from.is_none() && to.is_none() {
            return Ok(None);
        }
        let a = from.unwrap_or(0.0);
        if to.is_some_and(|b| b <= a) {
            return Err("The end has to come after the start.".into());
        }
        Ok(Some((a, to)))
    }

    /// A few words for the list of running downloads.
    pub fn label(&self) -> String {
        if !self.exact.is_empty() {
            return format!("Stream {}", self.exact);
        }
        if self.audio_only {
            return match self.audio_format.as_str() {
                "original" => "Audio".into(),
                f => f.to_uppercase(),
            };
        }
        let q = match self.height {
            0 => "Best quality".into(),
            h => format!("{h}p"),
        };
        format!("{q} {}", self.container.to_uppercase())
    }
}

/// Settings of the queue as a whole, copied from the person's settings when they change.
#[derive(Clone, Debug, PartialEq)]
pub struct Rules {
    pub at_once: usize,
    /// In KB/s; 0 is no limit.
    pub limit: u32,
    pub proxy: String,
    pub browser: String,
    pub sponsor_api: String,
    pub cut: Vec<String>,
    pub auto_update_tools: bool,
}

impl Default for Rules {
    fn default() -> Self {
        Self {
            at_once: 0,
            limit: 0,
            proxy: String::new(),
            browser: String::new(),
            sponsor_api: String::new(),
            cut: Vec::new(),
            auto_update_tools: true,
        }
    }
}

impl Rules {
    pub fn of(s: &Settings) -> Self {
        Self {
            at_once: s.dl_at_once.clamp(1, 5),
            limit: s.dl_limit,
            proxy: s.proxy.trim().into(),
            browser: s.dl_browser.clone(),
            sponsor_api: s.sponsor_server.trim_end_matches('/').into(),
            cut: KINDS
                .iter()
                .enumerate()
                .filter(|(i, k)| {
                    s.sponsor_mode(*i) == SKIP
                        && !matches!(k.key, "poi_highlight" | "chapter" | "exclusive_access")
                })
                .map(|(_, k)| k.key.to_string())
                .collect(),
            auto_update_tools: s.auto_update_tools,
        }
    }
}

fn sub_pattern(langs: &str) -> String {
    let langs: Vec<String> = langs
        .split([',', ' '])
        .filter(|l| !l.is_empty())
        .map(|l| l.to_string())
        .collect();
    if langs.is_empty() || langs.iter().any(|l| l.eq_ignore_ascii_case("all")) {
        return "all,-live_chat".into();
    }
    langs
        .iter()
        .map(|l| {
            if l.contains('-') || l.contains('*') {
                l.clone()
            } else {
                // Regional kinds and the original automatic ones, but not machine translations.
                format!("{l}(-orig|-[A-Z][A-Z])?")
            }
        })
        .collect::<Vec<_>>()
        .join(",")
}

/// How yt-dlp is told to reach the internet, wherever it is started. It leaves parts of videos,
/// livestreams and some that come in pieces to ffmpeg, which goes around every proxy but a plain
/// HTTP one. So it gets the app's own, which leads to the real one. That also keeps the real
/// one's password out of the list of programs, which others on the computer can read. A proxy
/// that can't be used is an error: yt-dlp must not start then.
pub(super) fn way_out(proxy: &str) -> Result<Vec<String>, String> {
    Ok(match crate::net::for_ffmpeg(proxy)? {
        Some(p) => vec!["--proxy".into(), p],
        None => Vec::new(),
    })
}

/// What yt-dlp is told, word by word.
#[derive(Default)]
struct Words(Vec<String>);

impl Words {
    fn add(&mut self, words: &[&str]) {
        self.0.extend(words.iter().map(|w| w.to_string()));
    }
}

impl DlOptions {
    /// The spoken language that was asked for, if it can be a language at all.
    fn lang(&self) -> Option<&str> {
        let l = self.audio_lang.trim();
        let ok = l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
        (ok && !l.is_empty()).then_some(l)
    }

    /// Which streams to take.
    fn streams(&self, a: &mut Words, ffmpeg: bool) {
        if !self.exact.is_empty() {
            a.add(&["-f", &self.exact]);
            if !self.audio_only && ffmpeg {
                a.add(&["--merge-output-format", &format!("{}/mkv", self.container)]);
            }
        } else if self.audio_only {
            self.sound(a, ffmpeg);
        } else {
            self.film(a, ffmpeg);
        }
    }

    fn sound(&self, a: &mut Words, ffmpeg: bool) {
        match self.lang() {
            Some(l) => a.add(&["-f", &format!("ba[language^={l}]/ba/b")]),
            None => a.add(&["-f", "ba/b"]),
        }
        if self.audio_format == "m4a" {
            a.add(&["-S", "lang,acodec:aac"]);
        }
        if ffmpeg {
            let format = match self.audio_format.as_str() {
                "original" => "best",
                f => f,
            };
            let rate = match self.audio_rate {
                0 => "0".into(),
                n => format!("{n}K"),
            };
            a.add(&["-x", "--audio-format", format, "--audio-quality", &rate]);
        }
    }

    fn film(&self, a: &mut Words, ffmpeg: bool) {
        let mut f = String::new();
        if ffmpeg {
            if self.container == "webm" {
                if let Some(l) = self.lang() {
                    f += &format!("bv*[ext=webm]+ba[ext=webm][language^={l}]/");
                }
                f += "bv*[ext=webm]+ba[ext=webm]/";
            }
            if let Some(l) = self.lang() {
                f += &format!("bv*+ba[language^={l}]/");
            }
            f += "bv*+ba/";
        }
        f += "b";
        a.add(&["-f", &f, "-S", &self.order()]);
        if ffmpeg {
            let into = match self.container.as_str() {
                "mkv" => "mkv".into(),
                c => format!("{c}/mkv"),
            };
            a.add(&["--merge-output-format", &into]);
            if self.container != "webm" {
                a.add(&["--remux-video", &self.container]);
            }
        }
    }

    /// What counts most when several streams would do. Leading entries weigh most. A codec that
    /// was asked for goes before the size, since it is usually asked for because a device can't
    /// play the others.
    fn order(&self) -> String {
        let mut sort = Vec::new();
        if self.lang().is_none() {
            sort.push("lang".to_string());
        }
        if !self.codec.is_empty() {
            sort.push(format!("vcodec:{}", self.codec));
        }
        sort.push(match self.height {
            0 => "res".into(),
            h => format!("res:{h}"),
        });
        sort.push(if self.cap_30 { "fps:30" } else { "fps" }.into());
        if self.container == "mp4" {
            if self.codec.is_empty() {
                sort.push("vcodec:h264".into());
            }
            sort.push("acodec:aac".into());
        }
        sort.join(",")
    }

    fn subtitles(&self, a: &mut Words, ffmpeg: bool) {
        if !self.subs {
            return;
        }
        a.add(&["--write-subs", "--sub-langs", &sub_pattern(&self.sub_langs)]);
        if self.sub_auto && !self.sub_langs.to_lowercase().contains("all") {
            a.add(&["--write-auto-subs"]);
        }
        if ffmpeg {
            a.add(&["--convert-subs", "srt"]);
            if self.sub_embed && !self.audio_only {
                a.add(&["--embed-subs"]);
            }
        }
    }

    /// What is put into the file besides picture and sound. Only ffmpeg can do that.
    fn extras(&self, a: &mut Words, r: &Rules, whole: bool) {
        // WAV has no place for a picture.
        if self.cover && !(self.audio_only && self.audio_format == "wav") {
            a.add(&["--embed-thumbnail"]);
        }
        if self.meta {
            a.add(&["--embed-metadata"]);
        }
        a.add(&[if self.chapters {
            "--embed-chapters"
        } else {
            "--no-embed-chapters"
        }]);
        // The times of segments don't fit a part of a video.
        if self.sponsor > 0 && whole {
            a.add(&["--sponsorblock-api", &r.sponsor_api]);
            if self.sponsor == 1 {
                a.add(&["--sponsorblock-mark", "all", "--embed-chapters"]);
            } else if !r.cut.is_empty() {
                a.add(&["--sponsorblock-remove", &r.cut.join(",")]);
            }
        }
    }

    /// The name of the file, with yt-dlp's own places to fill in.
    fn name(&self, suffix: &str) -> String {
        let name = match self.naming {
            1 => "%(channel,uploader|Unknown).50B - %(title).120B",
            2 => "%(upload_date>%Y-%m-%d|0000)s - %(title).140B",
            _ => "%(title).150B",
        };
        let folder = if self.channel_folder {
            "%(channel,uploader|Unknown).80B/"
        } else {
            ""
        };
        format!("{folder}{name}{suffix}.%(ext)s")
    }
}

/// The yt-dlp options for a download. `ffmpeg` says whether joining and converting is possible.
/// Files go to the folder yt-dlp is started in. Naming that folder here wouldn't do: yt-dlp cleans
/// the names of folders it is told, so "My: videos" would become another one.
pub(super) fn arguments(o: &DlOptions, r: &Rules, ffmpeg: bool) -> Result<Vec<String>, String> {
    let clip = o.clip()?;
    if clip.is_some() && !ffmpeg {
        return Err("Saving a part of a video needs ffmpeg, which isn't installed.".into());
    }
    let mut a = Words::default();
    o.streams(&mut a, ffmpeg);
    o.subtitles(&mut a, ffmpeg);
    if ffmpeg {
        o.extras(&mut a, r, clip.is_none());
    }
    let mut suffix = String::new();
    if let Some((from, to)) = clip {
        let to = to.map(|t| t.to_string()).unwrap_or("inf".into());
        a.add(&["--download-sections", &format!("*{from}-{to}")]);
        if o.exact_cuts {
            a.add(&["--force-keyframes-at-cuts"]);
        }
        suffix = format!(" (part {from}-{to})");
    }
    if r.limit > 0 {
        a.add(&["--limit-rate", &format!("{}K", r.limit)]);
    }
    a.0.extend(way_out(&r.proxy)?);
    if !r.browser.is_empty() {
        a.add(&["--cookies-from-browser", &r.browser]);
    }
    a.add(&[
        "--output",
        &o.name(&suffix),
        "--write-thumbnail",
        "--output",
        "thumbnail:cover/%(id)s.%(ext)s",
        "--windows-filenames",
        "--concurrent-fragments",
        "4",
        // Otherwise a piece that can't be had is left out without a word.
        "--abort-on-unavailable-fragments",
        // yt-dlp keeps ffmpeg silent, but `left_out` has to hear of the pieces it can't have.
        "--downloader-args",
        "ffmpeg:-loglevel warning",
    ]);
    Ok(a.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(o: &DlOptions) -> String {
        let r = Rules {
            sponsor_api: "https://s".into(),
            cut: vec!["sponsor".into(), "intro".into()],
            ..Default::default()
        };
        arguments(o, &r, true).unwrap().join(" ")
    }

    #[test]
    fn options_become_arguments() {
        let a = args(&DlOptions::default());
        assert!(a.contains("res:1080") && a.contains("--merge-output-format mp4/mkv"));
        assert!(!a.contains("--write-subs") && !a.contains("sponsorblock"));
        let a = args(&DlOptions {
            audio_only: true,
            audio_format: "mp3".into(),
            audio_rate: 192,
            ..Default::default()
        });
        assert!(a.contains("-x --audio-format mp3 --audio-quality 192K"));
        let a = args(&DlOptions {
            subs: true,
            sponsor: 2,
            from: "1:30".into(),
            ..Default::default()
        });
        assert!(a.contains("en(-orig|-[A-Z][A-Z])?") && a.contains("*90-inf"));
        // Segment times don't fit a part of a video.
        assert!(!a.contains("sponsorblock"));
        let a = args(&DlOptions {
            sponsor: 2,
            ..Default::default()
        });
        assert!(a.contains("--sponsorblock-remove sponsor,intro"));
    }

    /// The word after `name`.
    fn after<'a>(all: &'a [String], name: &str) -> Option<&'a str> {
        let at = all.iter().position(|a| a == name)?;
        all.get(at + 1).map(|s| s.as_str())
    }

    #[test]
    fn without_ffmpeg_nothing_is_joined_or_converted() {
        let mut o = DlOptions {
            subs: true,
            sub_embed: true,
            sponsor: 1,
            ..Default::default()
        };
        for audio_only in [false, true] {
            o.audio_only = audio_only;
            let a = arguments(&o, &Rules::default(), false).unwrap();
            let f = after(&a, "-f").unwrap();
            assert!(!f.contains('+'), "{f}");
            for needs in [
                "--merge",
                "--remux",
                "--embed",
                "--convert",
                "-x",
                "--sponsor",
            ] {
                assert!(!a.iter().any(|w| w.starts_with(needs)), "{needs}");
            }
            assert!(a.iter().any(|w| w == "--write-subs"));
        }
        o.to = "0:10".into();
        assert!(arguments(&o, &Rules::default(), false).is_err());
    }

    #[test]
    fn a_wanted_codec_counts_more_than_the_size() {
        let order = |codec: &str, container: &str| {
            DlOptions {
                codec: codec.into(),
                container: container.into(),
                ..Default::default()
            }
            .order()
        };
        assert_eq!(order("av01", "mkv"), "lang,vcodec:av01,res:1080,fps");
        // Without a wish, MP4 takes what plays everywhere, but not in a smaller size.
        let usual = "lang,res:1080,fps,vcodec:h264,acodec:aac";
        assert_eq!(order("", "mp4"), usual);
    }

    #[test]
    fn what_is_no_language_does_not_get_into_the_choice_of_streams() {
        for (typed, wanted) in [
            ("es", Some("es")),
            (" es-419 ", Some("es-419")),
            ("", None),
            ("es]/b[x", None),
            ("e s", None),
        ] {
            let o = DlOptions {
                audio_lang: typed.into(),
                ..Default::default()
            };
            assert_eq!(o.lang(), wanted, "{typed}");
            let a = arguments(&o, &Rules::default(), true).unwrap();
            let asked = after(&a, "-f").unwrap().contains("language");
            assert_eq!(asked, wanted.is_some(), "{typed}");
        }
    }

    #[test]
    fn clips_are_checked() {
        let clip = |a: &str, b: &str| {
            DlOptions {
                from: a.into(),
                to: b.into(),
                ..Default::default()
            }
            .clip()
        };
        assert_eq!(clip("", ""), Ok(None));
        assert_eq!(clip("0:10", "1:05"), Ok(Some((10.0, Some(65.0)))));
        assert_eq!(clip("12.5", ""), Ok(Some((12.5, None))));
        assert!(clip("1:00", "0:10").is_err());
        assert!(clip("soon", "").is_err());
    }
}
