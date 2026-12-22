//! How subtitles look: the same choices YouTube offers (font, colours, opacity, edges, size,
//! position), turned into the player's settings and drawn as a preview in Settings.

use serde::{Deserialize, Serialize};

/// Font family names the player looks up on this computer (with fallbacks when missing).
pub const FONTS: [(&str, &str); 5] = [
    ("Roboto", "Roboto"),
    ("Sans", "sans-serif"),
    ("Serif", "serif"),
    ("Monospace", "monospace"),
    ("Casual", "Comic Neue,Comic Sans MS,sans-serif"),
];

/// Where "Monospace" is in `FONTS`; its letters are wider.
pub const MONOSPACE: usize = 3;

pub const COLORS: [(&str, [u8; 3]); 8] = [
    ("White", [255, 255, 255]),
    ("Yellow", [255, 230, 0]),
    ("Green", [0, 230, 118]),
    ("Cyan", [0, 229, 255]),
    ("Blue", [66, 133, 244]),
    ("Magenta", [255, 64, 255]),
    ("Red", [255, 82, 82]),
    ("Black", [8, 8, 8]),
];

pub const EDGES: [&str; 4] = ["None", "Shadow", "Outline", "Glow"];

/// Bottom, a little higher, higher (the player's 0-100 position from the top).
pub const POSITIONS: [(&str, u8); 3] = [("Bottom", 100), ("Raised", 92), ("High", 84)];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SubStyle {
    pub font: usize,
    pub color: usize,
    /// Text opacity in percent.
    pub text_opacity: u8,
    pub bg_color: usize,
    pub edge: usize,
    pub bold: bool,
    pub position: usize,
    /// Show subtitles as their file has them, even when that puts two or more lines up at once.
    pub as_written: bool,
}

impl Default for SubStyle {
    fn default() -> Self {
        Self {
            font: 0,
            color: 0,
            text_opacity: 100,
            bg_color: 7,
            edge: 0,
            bold: false,
            position: 0,
            as_written: false,
        }
    }
}

fn hex(rgb: [u8; 3], opacity: u8) -> String {
    let a = (opacity.min(100) as u32 * 255 / 100) as u8;
    format!("#{a:02X}{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2])
}

impl SubStyle {
    pub fn text_rgb(&self) -> [u8; 3] {
        COLORS.get(self.color).map_or([255; 3], |c| c.1)
    }

    pub fn bg_rgb(&self) -> [u8; 3] {
        COLORS.get(self.bg_color).map_or([8; 3], |c| c.1)
    }

    /// The edge colour: dark around light text, light around dark text.
    pub fn edge_rgb(&self) -> [u8; 3] {
        let [r, g, b] = self.text_rgb();
        if (r as u32 * 299 + g as u32 * 587 + b as u32 * 114) / 1000 < 90 {
            [240, 240, 240]
        } else {
            [0, 0, 0]
        }
    }

    /// The player's settings for this look. `size` follows the player's scale (720 lines high);
    /// `bg_opacity` is a percentage, 0 meaning no box behind the text.
    pub fn mpv(&self, size: u32, bg_opacity: u8) -> Vec<(&'static str, String)> {
        let font = FONTS.get(self.font).map_or("Roboto", |f| f.1);
        let mut out = vec![
            ("sub-font", font.to_string()),
            ("sub-font-size", size.clamp(20, 80).to_string()),
            ("sub-bold", if self.bold { "yes" } else { "no" }.into()),
            ("sub-color", hex(self.text_rgb(), self.text_opacity.max(10))),
            (
                "sub-pos",
                POSITIONS
                    .get(self.position)
                    .map_or(100, |p| p.1)
                    .to_string(),
            ),
            ("sub-blur", "0".into()),
        ];
        if bg_opacity > 0 {
            // A box behind the line; in this mode the shadow's size is the room around the letters.
            out.extend([
                ("sub-border-style", "background-box".into()),
                ("sub-border-size", "0".into()),
                ("sub-shadow-offset", "6".into()),
                ("sub-back-color", hex(self.bg_rgb(), bg_opacity)),
            ]);
        } else {
            let edge = hex(self.edge_rgb(), 100);
            let (border, shadow, blur) = match self.edge {
                1 => ("0", "2", "0"),
                2 => ("2.5", "0", "0"),
                3 => ("3", "0", "4"),
                _ => ("0", "0", "0"),
            };
            out.retain(|(k, _)| *k != "sub-blur");
            out.extend([
                ("sub-border-style", "outline-and-shadow".into()),
                ("sub-border-size", border.into()),
                ("sub-border-color", edge),
                ("sub-shadow-offset", shadow.into()),
                // In this mode the "back" colour is the shadow's colour.
                ("sub-back-color", hex(self.edge_rgb(), 75)),
                ("sub-blur", blur.into()),
            ]);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get<'a>(p: &'a [(&str, String)], k: &str) -> &'a str {
        p.iter()
            .rev()
            .find(|(n, _)| *n == k)
            .map(|(_, v)| v.as_str())
            .unwrap()
    }

    #[test]
    fn default_is_white_text_on_a_dark_box() {
        let p = SubStyle::default().mpv(40, 75);
        assert_eq!(get(&p, "sub-color"), "#FFFFFFFF");
        assert_eq!(get(&p, "sub-border-style"), "background-box");
        assert_eq!(get(&p, "sub-back-color"), "#BF080808");
        assert_eq!(get(&p, "sub-pos"), "100");
    }

    #[test]
    fn no_box_uses_the_chosen_edge_and_odd_values_stay_safe() {
        let s = SubStyle {
            edge: 2,
            color: 1,
            text_opacity: 50,
            font: 99,
            position: 9,
            ..Default::default()
        };
        let p = s.mpv(500, 0);
        assert_eq!(get(&p, "sub-border-style"), "outline-and-shadow");
        assert_eq!(get(&p, "sub-border-size"), "2.5");
        assert_eq!(get(&p, "sub-color"), "#7FFFE600");
        assert_eq!(get(&p, "sub-font"), "Roboto");
        assert_eq!(get(&p, "sub-font-size"), "80");
        assert_eq!(get(&p, "sub-pos"), "100");
        // Black text gets a light outline.
        let dark = SubStyle {
            color: 7,
            edge: 2,
            ..Default::default()
        };
        assert_eq!(get(&dark.mpv(40, 0), "sub-border-color"), "#FFF0F0F0");
    }
}
