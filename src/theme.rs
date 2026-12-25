//! Colours, popular theme presets (Catppuccin, Dracula, Nord, Tokyo Night, Gruvbox,
//! Rosé Pine, One Dark, Solarized, Everforest, AMOLED, YouTube Dark/Light), fonts and text drawing.

use eframe::egui::text::{LayoutJob, TextFormat, TextWrapping};
use eframe::egui::{
    self, Color32, Context, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Galley,
    Painter, Pos2, Stroke,
};
use egui_material_icons::MaterialIcon;
use std::sync::{Arc, LazyLock};

#[derive(Clone, Copy, PartialEq)]
pub struct Pal {
    pub dark: bool,
    pub bg: Color32,
    pub text: Color32,
    pub sub: Color32,
    /// Buttons, chips and boxes that sit on the page.
    pub fill: Color32,
    pub fill_hover: Color32,
    /// Large panels, a shade quieter than the buttons on them.
    pub card: Color32,
    /// The strongest button: white on dark, black on light.
    pub strong: Color32,
    pub on_strong: Color32,
    pub menu: Color32,
    pub line: Color32,
    pub link: Color32,
    pub red: Color32,
    /// Words about something that went wrong or will be gone: a red that can be read.
    pub warn: Color32,
    pub field: Color32,
    pub field_line: Color32,
    pub field_button: Color32,
    pub skeleton: Color32,
}

#[derive(Clone, Copy)]
pub struct ThemePreset {
    pub id: &'static str,
    pub name: &'static str,
    pub dark: bool,
    pub pal: Pal,
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb(
        ((hex >> 16) & 0xff) as u8,
        ((hex >> 8) & 0xff) as u8,
        (hex & 0xff) as u8,
    )
}

/// The colours of a theme: page, card, button, button under the pointer, menu, line, text, quieter
/// text, link, red, and the inside of a field.
const fn make_pal(dark: bool, colors: [u32; 11]) -> Pal {
    let [bg, card, fill, fill_hover, menu, line, text, sub, link, red, field] = colors;
    Pal {
        dark,
        bg: rgb(bg),
        text: rgb(text),
        sub: rgb(sub),
        fill: rgb(fill),
        fill_hover: rgb(fill_hover),
        card: rgb(card),
        strong: rgb(text),
        on_strong: rgb(bg),
        menu: rgb(menu),
        line: rgb(line),
        link: rgb(link),
        red: rgb(red),
        warn: rgb(if dark { 0xff7875 } else { 0xc41e20 }),
        field: rgb(field),
        field_line: rgb(line),
        field_button: rgb(fill),
        skeleton: rgb(card),
    }
}

pub const THEMES: [ThemePreset; 16] = [
    ThemePreset {
        id: "youtube-dark",
        name: "YouTube Dark",
        dark: true,
        pal: make_pal(
            true,
            [
                0x0f0f0f, 0x1a1a1a, 0x272727, 0x3f3f3f, 0x282828, 0x3a3a3a, 0xf1f1f1, 0xaaaaaa,
                0x3ea6ff, 0xff0033, 0x121212,
            ],
        ),
    },
    ThemePreset {
        id: "youtube-light",
        name: "YouTube Light",
        dark: false,
        pal: make_pal(
            false,
            [
                0xffffff, 0xf9f9f9, 0xf2f2f2, 0xe0e0e0, 0xffffff, 0xe0e0e0, 0x0f0f0f, 0x606060,
                0x065fd4, 0xff0033, 0xffffff,
            ],
        ),
    },
    ThemePreset {
        id: "amoled",
        name: "AMOLED Black",
        dark: true,
        pal: make_pal(
            true,
            [
                0x000000, 0x101010, 0x1c1c1c, 0x2e2e2e, 0x161616, 0x282828, 0xf5f5f5, 0x9e9e9e,
                0x3ea6ff, 0xff0033, 0x080808,
            ],
        ),
    },
    ThemePreset {
        id: "catppuccin-mocha",
        name: "Catppuccin Mocha",
        dark: true,
        pal: make_pal(
            true,
            [
                0x1e1e2e, 0x181825, 0x313244, 0x45475a, 0x242438, 0x45475a, 0xcdd6f4, 0xa6adc8,
                0xcba6f7, 0xf38ba8, 0x11111b,
            ],
        ),
    },
    ThemePreset {
        id: "catppuccin-macchiato",
        name: "Catppuccin Macchiato",
        dark: true,
        pal: make_pal(
            true,
            [
                0x24273a, 0x1e2030, 0x363a4f, 0x494d64, 0x2a2e45, 0x494d64, 0xcad3f5, 0xa5adcb,
                0xc6a0f6, 0xed8796, 0x181926,
            ],
        ),
    },
    ThemePreset {
        id: "catppuccin-frappe",
        name: "Catppuccin Frappé",
        dark: true,
        pal: make_pal(
            true,
            [
                0x303446, 0x292c3c, 0x414559, 0x51576d, 0x363a4f, 0x51576d, 0xc6d0f5, 0xa5adce,
                0xca9ee6, 0xe78284, 0x232634,
            ],
        ),
    },
    ThemePreset {
        id: "catppuccin-latte",
        name: "Catppuccin Latte",
        dark: false,
        pal: make_pal(
            false,
            [
                0xeff1f5, 0xe6e9ef, 0xdce0e8, 0xccd0da, 0xf5f7fa, 0xbcc0cc, 0x4c4f69, 0x6c6f85,
                0x8839ef, 0xd20f39, 0xffffff,
            ],
        ),
    },
    ThemePreset {
        id: "dracula",
        name: "Dracula",
        dark: true,
        pal: make_pal(
            true,
            [
                0x282a36, 0x21222c, 0x383a59, 0x44475a, 0x2c2f3f, 0x44475a, 0xf8f8f2, 0xb6b8d6,
                0xbd93f9, 0xff5555, 0x1e1f29,
            ],
        ),
    },
    ThemePreset {
        id: "nord",
        name: "Nord",
        dark: true,
        pal: make_pal(
            true,
            [
                0x2e3440, 0x272c36, 0x3b4252, 0x4c566a, 0x323947, 0x434c5e, 0xeceff4, 0xb8c2d6,
                0x88c0d0, 0xbf616a, 0x242933,
            ],
        ),
    },
    ThemePreset {
        id: "tokyo-night",
        name: "Tokyo Night",
        dark: true,
        pal: make_pal(
            true,
            [
                0x1a1b26, 0x16161e, 0x24283b, 0x343b58, 0x1f2335, 0x3b4261, 0xc0caf5, 0x9aa5ce,
                0x7aa2f7, 0xf7768e, 0x13141c,
            ],
        ),
    },
    ThemePreset {
        id: "gruvbox-dark",
        name: "Gruvbox Dark",
        dark: true,
        pal: make_pal(
            true,
            [
                0x282828, 0x1d2021, 0x3c3836, 0x504945, 0x32302f, 0x504945, 0xebdbb2, 0xbdae93,
                0xfabd2f, 0xfb4934, 0x1d2021,
            ],
        ),
    },
    ThemePreset {
        id: "rose-pine",
        name: "Rosé Pine",
        dark: true,
        pal: make_pal(
            true,
            [
                0x191724, 0x1f1d2e, 0x26233a, 0x403d52, 0x211f32, 0x403d52, 0xe0def4, 0x908caa,
                0xc4a7e7, 0xeb6f92, 0x14121d,
            ],
        ),
    },
    ThemePreset {
        id: "rose-pine-dawn",
        name: "Rosé Pine Dawn",
        dark: false,
        pal: make_pal(
            false,
            [
                0xfaf4ed, 0xfffaf3, 0xf2e9e1, 0xdfdad9, 0xfffaf3, 0xdfdad9, 0x575279, 0x797593,
                0x907aa9, 0xb4637a, 0xffffff,
            ],
        ),
    },
    ThemePreset {
        id: "one-dark",
        name: "One Dark",
        dark: true,
        pal: make_pal(
            true,
            [
                0x282c34, 0x21252b, 0x323842, 0x3e4451, 0x2c313a, 0x3e4451, 0xd7dae0, 0x9da5b4,
                0x61afef, 0xe06c75, 0x1e2127,
            ],
        ),
    },
    ThemePreset {
        id: "solarized-dark",
        name: "Solarized Dark",
        dark: true,
        pal: make_pal(
            true,
            [
                0x002b36, 0x073642, 0x0e424f, 0x175363, 0x073642, 0x1c5563, 0xeee8d5, 0x93a1a1,
                0x268bd2, 0xdc322f, 0x00212b,
            ],
        ),
    },
    ThemePreset {
        id: "everforest-dark",
        name: "Everforest Dark",
        dark: true,
        pal: make_pal(
            true,
            [
                0x2d353b, 0x272e33, 0x374145, 0x475258, 0x343f44, 0x475258, 0xd3c6aa, 0x9da9a0,
                0xa7c080, 0xe67e80, 0x232a2e,
            ],
        ),
    },
];

pub const ACCENTS: [(&str, Option<Color32>); 8] = [
    ("Theme", None),
    ("Blue", Some(rgb(0x3ea6ff))),
    ("Red", Some(rgb(0xff3b5c))),
    ("Mauve", Some(rgb(0xcba6f7))),
    ("Teal", Some(rgb(0x2dd4bf))),
    ("Green", Some(rgb(0x4ade80))),
    ("Orange", Some(rgb(0xfb923c))),
    ("Pink", Some(rgb(0xf472b6))),
];

impl Pal {
    pub fn new(dark: bool) -> Self {
        Self::for_theme(
            if dark {
                "youtube-dark"
            } else {
                "youtube-light"
            },
            0,
        )
    }

    pub fn for_theme(theme_id: &str, accent_idx: usize) -> Self {
        // Worked out once, as this is asked for with every picture.
        static ALL: LazyLock<[[Pal; ACCENTS.len()]; THEMES.len()]> =
            LazyLock::new(|| THEMES.map(|t| ACCENTS.map(|a| t.pal.with_accent(a.1).readable())));
        let theme = THEMES.iter().position(|t| t.id == theme_id);
        let all = &ALL[theme.unwrap_or(0)];
        *all.get(accent_idx).unwrap_or(&all[0])
    }

    fn with_accent(self, accent: Option<Color32>) -> Self {
        Self {
            link: accent.unwrap_or(self.link),
            ..self
        }
    }

    /// The same colours, but those of small words and thin lines as much nearer to the text's as
    /// it takes to see them well on everything they are drawn on.
    fn readable(self) -> Self {
        let pages = [self.bg, self.card, self.menu, self.field];
        let on = |c: Color32, want: f32, backs: &dyn Fn(Color32) -> Vec<Color32>| {
            let steps = (0..=25).map(|i| mix(c, self.text, i as f32 * 0.04));
            let seen = |c: &Color32| backs(*c).iter().all(|b| contrast(*c, *b) >= want);
            steps.into_iter().find(seen).unwrap_or(self.text)
        };
        // Also drawn on a hint of itself.
        let tinted = |c: Color32, much: f32| {
            let tints = pages.map(|p| mix(p, c, much));
            [pages, tints].concat()
        };
        Self {
            sub: on(self.sub, 4.5, &|_| [&pages[..], &[self.fill]].concat()),
            link: on(self.link, 4.5, &|c| tinted(c, 0.16)),
            warn: on(self.warn, 4.5, &|c| tinted(c, 0.16)),
            field_line: on(self.field_line, 3.0, &|_| pages.to_vec()),
            ..self
        }
    }
}

pub fn regular(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

pub fn medium(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("medium".into()))
}

pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}

const ROBOTO: &[u8] = include_bytes!("../assets/Roboto-Regular.ttf");
const ROBOTO_BOLD: &[u8] = include_bytes!("../assets/Roboto-Bold.ttf");

/// Puts the app's own font where the video engine can find it for subtitles. Most computers
/// don't have Roboto, and the engine would quietly draw some other font.
pub fn share_fonts(dir: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    for (name, bytes) in [
        ("Roboto-Regular.ttf", ROBOTO),
        ("Roboto-Bold.ttf", ROBOTO_BOLD),
    ] {
        let file = dir.join(name);
        // Also replaces one that was only written halfway.
        if !std::fs::metadata(&file).is_ok_and(|m| m.len() == bytes.len() as u64) {
            std::fs::write(&file, bytes)?;
        }
    }
    Ok(())
}

pub fn install_fonts(ctx: &Context) {
    install_fonts_for(ctx, 0);
}

/// `window` counts the windows that were opened one after the other: each draws its letters anew.
pub fn install_fonts_for(ctx: &Context, window: u32) {
    let mut defs = FontDefinitions::default();
    let fallback = defs
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    // egui does nothing when it gets what it has already.
    let again = FontFamily::Name(format!("window {window}").into());
    defs.families.insert(again, fallback.clone());
    let mut add = |name: &str, bytes: &'static [u8], family: FontFamily| {
        defs.font_data
            .insert(name.into(), Arc::new(FontData::from_static(bytes)));
        let mut stack = vec![name.to_string()];
        stack.extend(fallback.clone());
        defs.families.insert(family, stack);
    };
    add("roboto", ROBOTO, FontFamily::Proportional);
    add(
        "roboto-medium",
        include_bytes!("../assets/Roboto-Medium.ttf"),
        FontFamily::Name("medium".into()),
    );
    add("roboto-bold", ROBOTO_BOLD, FontFamily::Name("bold".into()));
    for icons in [
        egui_material_icons::font_insert(),
        egui_material_icons::font_insert_outlined(),
    ] {
        defs.font_data
            .insert(icons.name.clone(), Arc::new(icons.data));
        for f in icons.families {
            if f.family != FontFamily::Proportional {
                defs.families
                    .entry(f.family)
                    .or_default()
                    .insert(0, icons.name.clone());
            }
        }
    }
    ctx.set_fonts(defs);
}

pub fn apply(ctx: &Context, pal: &Pal) {
    crate::focus::install(ctx);
    let mut v = if pal.dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    v.panel_fill = pal.bg;
    v.window_fill = pal.menu;
    v.window_stroke = Stroke::NONE;
    v.window_corner_radius = CornerRadius::same(12);
    v.menu_corner_radius = CornerRadius::same(12);
    v.extreme_bg_color = pal.field;
    v.override_text_color = Some(pal.text);
    v.hyperlink_color = pal.link;
    v.selection.bg_fill = pal.link.gamma_multiply(if pal.dark { 0.35 } else { 0.25 });
    v.selection.stroke = Stroke::new(1.0, pal.text);
    let theme = if pal.dark {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    };
    ctx.set_theme(theme);
    ctx.set_visuals_of(theme, v);
    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = egui::Vec2::ZERO;
        s.spacing.scroll = egui::style::ScrollStyle {
            bar_width: 8.0,
            kinetic: egui::style::KineticScrollStyle {
                rubber_band: false,
                ..egui::style::KineticScrollStyle::default()
            },
            ..egui::style::ScrollStyle::floating()
        };
        s.interaction.selectable_labels = false;
        s.animation_time = 0.12;
    });
}

pub struct TextSpec {
    pub font: FontId,
    pub color: Color32,
    pub width: f32,
    pub rows: usize,
    pub line: f32,
}

pub fn spec(font: FontId, color: Color32, width: f32, rows: usize, line: f32) -> TextSpec {
    TextSpec {
        font,
        color,
        width,
        rows,
        line,
    }
}

pub fn galley(p: &Painter, text: &str, s: &TextSpec) -> Arc<Galley> {
    crate::bidi::lay(p, job_of(text, s)).galley
}

/// Draws text with each of its lines in the middle of `x`, and says how high it is.
pub fn text_in_middle(p: &Painter, x: f32, top: f32, text: &str, s: &TextSpec) -> f32 {
    let mut job = job_of(text, s);
    job.halign = egui::Align::Center;
    let g = crate::bidi::lay(p, job).galley;
    let height = g.size().y;
    p.galley(Pos2::new(x, top), g, s.color);
    height
}

fn job_of(text: &str, s: &TextSpec) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.append(
        text,
        0.0,
        TextFormat {
            font_id: s.font.clone(),
            color: s.color,
            line_height: Some(s.line),
            valign: egui::Align::Center,
            ..Default::default()
        },
    );
    job.wrap = TextWrapping {
        max_width: s.width.max(1.0),
        max_rows: s.rows,
        // One-line text is cut anywhere; longer text keeps its words whole.
        break_anywhere: s.rows == 1,
        overflow_character: Some('…'),
    };
    job
}

/// Draws text with its top left corner at `pos` and says how much room it took.
pub fn text(p: &Painter, pos: Pos2, text: &str, s: TextSpec) -> egui::Vec2 {
    if text.is_empty() {
        return egui::Vec2::ZERO;
    }
    let g = galley(p, text, &s);
    let size = g.size();
    p.galley(pos, g, s.color);
    size
}

pub fn icon_font(icon: MaterialIcon, size: f32) -> FontId {
    let family = match icon.style {
        egui_material_icons::IconStyle::Outlined => egui_material_icons::FONT_FAMILY_OUTLINED,
        _ => egui_material_icons::FONT_FAMILY,
    };
    FontId::new(size, FontFamily::Name(family.into()))
}

pub fn icon(p: &Painter, center: Pos2, icon: MaterialIcon, size: f32, color: Color32) {
    p.text(
        center,
        egui::Align2::CENTER_CENTER,
        icon.codepoint,
        icon_font(icon, size),
        color,
    );
}

/// How well one colour stands out on another: 1 not at all, 21 the most. Words need 4.5, and
/// shapes 3.
pub fn contrast(a: Color32, b: Color32) -> f32 {
    let bright = |c: Color32| {
        let [r, g, b, _] = egui::Rgba::from(c).to_array();
        0.2126 * r + 0.7152 * g + 0.0722 * b + 0.05
    };
    let (a, b) = (bright(a), bright(b));
    a.max(b) / a.min(b)
}

pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    a.lerp_to_gamma(b, t.clamp(0.0, 1.0))
}

/// The same theme family in the other brightness, for Light/Dark/System switching.
pub fn counterpart(id: &str, dark: bool) -> &'static str {
    if let Some(t) = THEMES.iter().find(|t| t.id == id && t.dark == dark) {
        return t.id;
    }
    let pairs = [
        ("youtube-light", "youtube-dark"),
        ("catppuccin-latte", "catppuccin-mocha"),
        ("catppuccin-latte", "catppuccin-macchiato"),
        ("catppuccin-latte", "catppuccin-frappe"),
        ("rose-pine-dawn", "rose-pine"),
    ];
    for (light, dark_id) in pairs {
        if id == light || id == dark_id {
            return if dark { dark_id } else { light };
        }
    }
    if dark {
        "youtube-dark"
    } else {
        "youtube-light"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_all_presets_and_accent_overrides() {
        for preset in THEMES {
            let p = Pal::for_theme(preset.id, 0);
            assert_eq!(p.dark, preset.dark);
            assert_eq!(p.bg, preset.pal.bg);
        }
        let custom = Pal::for_theme("catppuccin-mocha", 4);
        assert_eq!(custom.link, ACCENTS[4].1.unwrap());
    }

    #[test]
    fn everything_can_be_read_in_every_theme_with_every_accent() {
        for t in THEMES {
            for (accent, _) in ACCENTS.iter().enumerate() {
                let p = Pal::for_theme(t.id, accent);
                let pages = [p.bg, p.card, p.menu, p.field];
                let check = |what: &str, ink: Color32, back: Color32, want: f32| {
                    let got = contrast(ink, back);
                    assert!(got >= want, "{} {accent}: {what} has {got:.2}", t.id);
                };
                check("a strong button", p.on_strong, p.strong, 4.5);
                check("a button", p.text, p.fill_hover, 4.5);
                check("a quiet button", p.sub, p.fill, 4.5);
                check("the knob of a switch", p.sub, p.fill_hover, 3.0);
                for back in pages {
                    check("text", p.text, back, 4.5);
                    check("grey text", p.sub, back, 4.5);
                    check("a link", p.link, back, 4.5);
                    check("the time of a note", p.link, mix(back, p.link, 0.16), 4.5);
                    check("a warning", p.warn, back, 4.5);
                    check("Delete", p.warn, mix(back, p.warn, 0.16), 4.5);
                    check("the edge of a field", p.field_line, back, 3.0);
                }
            }
        }
    }

    #[test]
    fn pairs_light_and_dark_themes() {
        assert_eq!(counterpart("catppuccin-latte", true), "catppuccin-mocha");
        assert_eq!(counterpart("catppuccin-frappe", false), "catppuccin-latte");
        assert_eq!(counterpart("rose-pine", false), "rose-pine-dawn");
        assert_eq!(counterpart("nord", true), "nord");
        assert_eq!(counterpart("nord", false), "youtube-light");
        assert_eq!(counterpart("nonsense", true), "youtube-dark");
    }
}
