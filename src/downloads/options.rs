//! What can be chosen for a download, and how yt-dlp is told.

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
            from: String::new(),
            to: String::new(),
            exact: String::new(),
        }
    }
}

impl DlOptions {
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

/// The yt-dlp options for a download. `ffmpeg` says whether joining and converting is possible.
/// Files go to the folder yt-dlp is started in. Naming that folder here wouldn't do: yt-dlp cleans
/// the names of folders it is told, so "My: videos" would become another one.
pub(super) fn arguments(o: &DlOptions, r: &Rules, ffmpeg: bool) -> Result<Vec<String>, String> {
    let mut a: Vec<String> = Vec::new();
    let mut add = |x: &[&str]| a.extend(x.iter().map(|s| s.to_string()));
    let lang = o.audio_lang.trim();
    let lang_ok = !lang.is_empty() && lang.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    let clip = o.clip()?;
    if clip.is_some() && !ffmpeg {
        return Err("Saving a part of a video needs ffmpeg, which isn't installed.".into());
    }
    if !o.exact.is_empty() {
        add(&["-f", &o.exact]);
        if !o.audio_only && ffmpeg {
            add(&["--merge-output-format", &format!("{}/mkv", o.container)]);
        }
    } else if o.audio_only {
        let f = if lang_ok {
            format!("ba[language^={lang}]/ba/b")
        } else {
            "ba/b".into()
        };
        add(&["-f", &f]);
        if o.audio_format == "m4a" {
            add(&["-S", "lang,acodec:aac"]);
        }
        if ffmpeg {
            let f = match o.audio_format.as_str() {
                "original" => "best",
                f => f,
            };
            let rate = match o.audio_rate {
                0 => "0".into(),
                n => format!("{n}K"),
            };
            add(&["-x", "--audio-format", f, "--audio-quality", &rate]);
        }
    } else {
        let mut f = String::new();
        if ffmpeg {
            if o.container == "webm" {
                if lang_ok {
                    f += &format!("bv*[ext=webm]+ba[ext=webm][language^={lang}]/");
                }
                f += "bv*[ext=webm]+ba[ext=webm]/";
            }
            if lang_ok {
                f += &format!("bv*+ba[language^={lang}]/");
            }
            f += "bv*+ba/";
        }
        f += "b";
        add(&["-f", &f]);
        // Leading entries weigh most. A codec that was asked for goes before the size, since
        // it is usually asked for because a device can't play the others.
        let mut sort = Vec::new();
        if !lang_ok {
            sort.push("lang".to_string());
        }
        if !o.codec.is_empty() {
            sort.push(format!("vcodec:{}", o.codec));
        }
        sort.push(match o.height {
            0 => "res".into(),
            h => format!("res:{h}"),
        });
        sort.push(if o.cap_30 { "fps:30" } else { "fps" }.into());
        if o.codec.is_empty() && o.container == "mp4" {
            sort.push("vcodec:h264".into());
        }
        if o.container == "mp4" {
            sort.push("acodec:aac".into());
        }
        add(&["-S", &sort.join(",")]);
        if ffmpeg {
            add(&[
                "--merge-output-format",
                &match o.container.as_str() {
                    "mkv" => "mkv".into(),
                    c => format!("{c}/mkv"),
                },
            ]);
            if o.container != "webm" {
                add(&["--remux-video", &o.container]);
            }
        }
    }
    if o.subs {
        add(&["--write-subs", "--sub-langs", &sub_pattern(&o.sub_langs)]);
        if o.sub_auto && !o.sub_langs.to_lowercase().contains("all") {
            add(&["--write-auto-subs"]);
        }
        if ffmpeg {
            add(&["--convert-subs", "srt"]);
            if o.sub_embed && !o.audio_only {
                add(&["--embed-subs"]);
            }
        }
    }
    if ffmpeg {
        // WAV has no place for a picture.
        if o.cover && !(o.audio_only && o.audio_format == "wav") {
            add(&["--embed-thumbnail"]);
        }
        if o.meta {
            add(&["--embed-metadata"]);
        }
        add(&[if o.chapters {
            "--embed-chapters"
        } else {
            "--no-embed-chapters"
        }]);
        if o.sponsor > 0 && clip.is_none() {
            add(&["--sponsorblock-api", &r.sponsor_api]);
            if o.sponsor == 1 {
                add(&["--sponsorblock-mark", "all", "--embed-chapters"]);
            } else if !r.cut.is_empty() {
                add(&["--sponsorblock-remove", &r.cut.join(",")]);
            }
        }
    }
    let mut suffix = String::new();
    if let Some((from, to)) = clip {
        let to = to.map(|t| t.to_string()).unwrap_or("inf".into());
        add(&["--download-sections", &format!("*{from}-{to}")]);
        if o.exact_cuts {
            add(&["--force-keyframes-at-cuts"]);
        }
        suffix = format!(" (part {from}-{to})");
    }
    if r.limit > 0 {
        add(&["--limit-rate", &format!("{}K", r.limit)]);
    }
    for x in way_out(&r.proxy)? {
        add(&[&x]);
    }
    if !r.browser.is_empty() {
        add(&["--cookies-from-browser", &r.browser]);
    }
    let name = match o.naming {
        1 => "%(channel,uploader|Unknown).50B - %(title).120B",
        2 => "%(upload_date>%Y-%m-%d|0000)s - %(title).140B",
        _ => "%(title).150B",
    };
    let folder = if o.channel_folder {
        "%(channel,uploader|Unknown).80B/"
    } else {
        ""
    };
    add(&[
        "--output",
        &format!("{folder}{name}{suffix}.%(ext)s"),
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
    Ok(a)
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
