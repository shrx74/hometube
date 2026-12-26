//! Keyboard shortcuts: what can be done, the usual keys for it, and the person's own.

use eframe::egui::{Key, Modifiers};
use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Do {
    Pause,
    BackSmall,
    ForwardSmall,
    BackBig,
    ForwardBig,
    Start,
    Live,
    FrameBack,
    FrameForward,
    Faster,
    Slower,
    FineSlower,
    FineFaster,
    Next,
    Previous,
    Louder,
    Quieter,
    Mute,
    Subtitles,
    Full,
    Theater,
    Mini,
    Shot,
    Note,
    Transcript,
    Nerds,
    Search,
    Back,
    Forward,
    Refresh,
    Stats,
    Lock,
    NewTab,
    NewWindow,
    CloseTab,
    ReopenTab,
    NextTab,
    PreviousTab,
}

pub struct Def {
    pub does: Do,
    /// Names it in the settings file.
    pub id: &'static str,
    pub label: &'static str,
    pub group: &'static str,
    pub usual: &'static [&'static str],
}

const fn def(
    does: Do,
    id: &'static str,
    label: &'static str,
    group: &'static str,
    usual: &'static [&'static str],
) -> Def {
    Def {
        does,
        id,
        label,
        group,
        usual,
    }
}

pub const GROUPS: [&str; 5] = [
    "Playback",
    "Sound & subtitles",
    "View",
    "Getting around",
    "Tabs",
];

pub const ALL: [Def; 38] = [
    def(
        Do::Pause,
        "pause",
        "Play / pause",
        GROUPS[0],
        &["Space", "K"],
    ),
    def(
        Do::BackSmall,
        "back-small",
        "Small jump back",
        GROUPS[0],
        &["Left"],
    ),
    def(
        Do::ForwardSmall,
        "forward-small",
        "Small jump forward",
        GROUPS[0],
        &["Right"],
    ),
    def(Do::BackBig, "back-big", "Big jump back", GROUPS[0], &["J"]),
    def(
        Do::ForwardBig,
        "forward-big",
        "Big jump forward",
        GROUPS[0],
        &["L"],
    ),
    def(
        Do::Start,
        "start",
        "Jump to the start",
        GROUPS[0],
        &["Home"],
    ),
    def(Do::Live, "live", "Jump to live", GROUPS[0], &["End"]),
    def(
        Do::FrameBack,
        "frame-back",
        "One picture back (paused)",
        GROUPS[0],
        &["Comma"],
    ),
    def(
        Do::FrameForward,
        "frame-forward",
        "One picture forward (paused)",
        GROUPS[0],
        &["Period"],
    ),
    def(Do::Faster, "faster", "Faster", GROUPS[0], &["Shift+Period"]),
    def(Do::Slower, "slower", "Slower", GROUPS[0], &["Shift+Comma"]),
    def(
        Do::FineFaster,
        "fine-faster",
        "A little faster",
        GROUPS[0],
        &["CloseBracket"],
    ),
    def(
        Do::FineSlower,
        "fine-slower",
        "A little slower",
        GROUPS[0],
        &["OpenBracket"],
    ),
    def(Do::Next, "next", "Next video", GROUPS[0], &["Shift+N"]),
    def(
        Do::Previous,
        "previous",
        "Previous video",
        GROUPS[0],
        &["Shift+P"],
    ),
    def(Do::Louder, "louder", "Volume up", GROUPS[1], &["Up"]),
    def(Do::Quieter, "quieter", "Volume down", GROUPS[1], &["Down"]),
    def(Do::Mute, "mute", "Mute", GROUPS[1], &["M"]),
    def(
        Do::Subtitles,
        "subtitles",
        "Subtitles on / off",
        GROUPS[1],
        &["C"],
    ),
    def(
        Do::Transcript,
        "transcript",
        "Transcript",
        GROUPS[1],
        &["R"],
    ),
    def(Do::Full, "full", "Full screen", GROUPS[2], &["F"]),
    def(Do::Theater, "theater", "Theater mode", GROUPS[2], &["T"]),
    def(Do::Mini, "mini", "Small player", GROUPS[2], &["I"]),
    def(Do::Shot, "shot", "Save a screenshot", GROUPS[2], &["S"]),
    def(Do::Note, "note", "Save with a note", GROUPS[2], &["B"]),
    def(Do::Search, "search", "Search", GROUPS[3], &["Slash"]),
    def(Do::Back, "back", "Back", GROUPS[3], &["Alt+Left"]),
    def(Do::Forward, "forward", "Forward", GROUPS[3], &["Alt+Right"]),
    def(
        Do::Refresh,
        "refresh",
        "Refresh the page",
        GROUPS[3],
        &["Ctrl+R", "F5"],
    ),
    def(Do::Stats, "stats", "Stats", GROUPS[3], &[]),
    def(Do::Lock, "lock", "Lock HomeTube", GROUPS[3], &["Ctrl+L"]),
    def(Do::NewTab, "new-tab", "New tab", GROUPS[4], &["Ctrl+T"]),
    def(
        Do::NewWindow,
        "new-window",
        "New window",
        GROUPS[4],
        &["Ctrl+N"],
    ),
    def(
        Do::CloseTab,
        "close-tab",
        "Close the tab",
        GROUPS[4],
        &["Ctrl+W"],
    ),
    def(
        Do::ReopenTab,
        "reopen-tab",
        "Reopen the last closed tab",
        GROUPS[4],
        &["Ctrl+Shift+T"],
    ),
    def(
        Do::NextTab,
        "next-tab",
        "Next tab",
        GROUPS[4],
        &["Ctrl+Tab", "Ctrl+PageDown"],
    ),
    def(
        Do::PreviousTab,
        "previous-tab",
        "Previous tab",
        GROUPS[4],
        &["Ctrl+Shift+Tab", "Ctrl+PageUp"],
    ),
    // Last, so that whoever uses these keys for something else keeps that.
    def(
        Do::Nerds,
        "nerds",
        "Stats for nerds",
        GROUPS[2],
        &["Shift+I"],
    ),
];

pub type Own = BTreeMap<String, Vec<String>>;

/// "Ctrl+Shift+N"; the same text always means the same keys.
pub fn write(key: Key, m: Modifiers) -> String {
    let mut out = String::new();
    if m.ctrl || m.command {
        out += "Ctrl+";
    }
    if m.alt {
        out += "Alt+";
    }
    if m.shift {
        out += "Shift+";
    }
    out + key.name()
}

/// The parts of a combination as they are printed on keys.
pub fn caps(combo: &str) -> Vec<String> {
    combo
        .split('+')
        .map(|part| {
            match part {
                "Left" => "←",
                "Right" => "→",
                "Up" => "↑",
                "Down" => "↓",
                "Comma" => ",",
                "Period" => ".",
                "Slash" => "/",
                "Backslash" => "\\",
                "Semicolon" => ";",
                "Quote" => "'",
                "Minus" => "−",
                "Equals" => "=",
                "Backtick" => "`",
                "OpenBracket" => "[",
                "CloseBracket" => "]",
                "Questionmark" => "?",
                "Exclamationmark" => "!",
                "Colon" => ":",
                "Pipe" => "|",
                other => other,
            }
            .to_string()
        })
        .collect()
}

/// The keys for one thing: the person's own if they chose any, else the usual ones.
pub fn of(own: &Own, d: &Def) -> Vec<String> {
    match own.get(d.id) {
        Some(k) => k.clone(),
        None => d.usual.iter().map(|k| k.to_string()).collect(),
    }
}

fn find(own: &Own, combo: &str) -> Option<&'static Def> {
    ALL.iter().find(|d| match own.get(d.id) {
        Some(k) => k.iter().any(|c| c == combo),
        None => d.usual.contains(&combo),
    })
}

/// What a press means. With Shift held, a key that has no meaning of its own counts as without.
pub fn meaning(own: &Own, key: Key, m: Modifiers) -> Option<Do> {
    find(own, &write(key, m))
        .or_else(|| {
            let plain = m.shift && !m.ctrl && !m.command && !m.alt;
            plain
                .then(|| find(own, &write(key, Modifiers::NONE)))
                .flatten()
        })
        .map(|d| d.does)
}

/// Works while typing too: a combination nobody types into a text field.
pub fn while_typing(key: Key, m: Modifiers) -> bool {
    m.ctrl
        || m.command
        || m.alt
        || key.name().len() > 1
            && key.name().starts_with('F')
            && key.name()[1..].chars().all(|c| c.is_ascii_digit())
}

/// Keys that always do the same thing, so they can't be given another meaning.
pub fn fixed(key: Key, m: Modifiers) -> bool {
    use Key::*;
    if m.ctrl || m.command {
        // Size of everything, tabs by number, and what text fields need.
        return matches!(key, Plus | Equals | Minus | Num0 | A | C | V | X | Z | Y)
            || tab_number(key, m).is_some();
    }
    matches!(
        key,
        Escape
            | Tab
            | Enter
            | Backspace
            | Delete
            | PageUp
            | PageDown
            | Num0
            | Num1
            | Num2
            | Num3
            | Num4
            | Num5
            | Num6
            | Num7
            | Num8
            | Num9
    )
}

/// Ctrl+1 to Ctrl+9 go to a tab.
pub fn tab_number(key: Key, m: Modifiers) -> Option<usize> {
    use Key::*;
    let n = [Num1, Num2, Num3, Num4, Num5, Num6, Num7, Num8, Num9];
    ((m.ctrl || m.command) && !m.alt && !m.shift)
        .then(|| n.iter().position(|k| *k == key))
        .flatten()
        .map(|i| i + 1)
}

/// Gives `combo` to `id`, in place of `old` or as another one. Returns what it did before.
pub fn assign(own: &mut Own, id: &str, old: Option<&str>, combo: &str) -> Option<&'static str> {
    let me = ALL.iter().find(|d| d.id == id)?;
    let mut taken = None;
    for d in &ALL {
        let mut keys = of(own, d);
        if d.id != id && keys.iter().any(|k| k == combo) {
            keys.retain(|k| k != combo);
            taken = Some(d.label);
            set(own, d, keys);
        }
    }
    let mut keys = of(own, me);
    if !keys.iter().any(|k| k == combo) {
        match old.and_then(|o| keys.iter().position(|k| k == o)) {
            Some(i) => keys[i] = combo.into(),
            None => keys.push(combo.into()),
        }
    }
    set(own, me, keys);
    taken
}

pub fn take_away(own: &mut Own, id: &str, combo: &str) {
    if let Some(d) = ALL.iter().find(|d| d.id == id) {
        let mut keys = of(own, d);
        keys.retain(|k| k != combo);
        set(own, d, keys);
    }
}

/// Only what differs from the usual keys is kept.
fn set(own: &mut Own, d: &Def, keys: Vec<String>) {
    if keys.iter().map(String::as_str).eq(d.usual.iter().copied()) {
        own.remove(d.id);
    } else {
        own.insert(d.id.into(), keys);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHIFT: Modifiers = Modifiers::SHIFT;
    const NONE: Modifiers = Modifiers::NONE;

    #[test]
    fn usual_keys_are_real_and_never_clash() {
        let mut seen = std::collections::HashSet::new();
        let mut ids = std::collections::HashSet::new();
        for d in &ALL {
            assert!(ids.insert(d.id));
            assert!(GROUPS.contains(&d.group));
            for combo in d.usual {
                assert!(seen.insert(*combo), "{combo} is used twice");
                let key = Key::from_name(combo.rsplit('+').next().unwrap());
                let key = key.unwrap_or_else(|| panic!("{combo}"));
                let m = Modifiers {
                    shift: combo.contains("Shift+"),
                    alt: combo.contains("Alt+"),
                    ctrl: combo.contains("Ctrl+"),
                    ..NONE
                };
                assert_eq!(write(key, m), *combo);
                assert_eq!(meaning(&Own::new(), key, m), Some(d.does));
                assert!(!fixed(key, m), "{combo}");
            }
        }
    }

    #[test]
    fn numbers_go_to_tabs_only_with_ctrl() {
        assert_eq!(tab_number(Key::Num1, Modifiers::CTRL), Some(1));
        assert_eq!(tab_number(Key::Num9, Modifiers::CTRL), Some(9));
        assert_eq!(tab_number(Key::Num0, Modifiers::CTRL), None);
        assert_eq!(tab_number(Key::Num1, NONE), None);
        assert!(fixed(Key::Num3, Modifiers::CTRL));
    }

    #[test]
    fn a_key_moves_from_one_thing_to_another() {
        let mut own = Own::new();
        assert_eq!(
            assign(&mut own, "mute", Some("M"), "F"),
            Some("Full screen")
        );
        assert_eq!(meaning(&own, Key::F, NONE), Some(Do::Mute));
        assert_eq!(meaning(&own, Key::M, NONE), None);
        assert!(of(&own, ALL.iter().find(|d| d.id == "full").unwrap()).is_empty());
        // One more key for the same thing, then away with it again.
        assert_eq!(assign(&mut own, "mute", None, "M"), None);
        assert_eq!(meaning(&own, Key::M, NONE), Some(Do::Mute));
        take_away(&mut own, "mute", "F");
        assert!(
            !own.contains_key("mute"),
            "back to usual is not kept as a change"
        );
        assign(&mut own, "full", None, "F");
        assert!(own.is_empty());
    }

    #[test]
    fn shift_only_matters_where_it_has_a_meaning() {
        let own = Own::new();
        assert_eq!(meaning(&own, Key::N, SHIFT), Some(Do::Next));
        assert_eq!(meaning(&own, Key::N, NONE), None);
        assert_eq!(meaning(&own, Key::K, SHIFT), Some(Do::Pause));
        assert_eq!(meaning(&own, Key::K, Modifiers::CTRL), None);
        assert_eq!(meaning(&own, Key::Period, SHIFT), Some(Do::Faster));
        assert!(while_typing(Key::F5, NONE) && !while_typing(Key::F, NONE));
    }
}
