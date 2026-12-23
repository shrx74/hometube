//! Puts Hebrew and Arabic words in the order they are read in. egui draws the letters of one word
//! the right way round, but every line from left to right.
//!
//! This follows the rules every browser uses (Unicode's UAX #9), without the marks that embed one
//! direction in another: hardly any title has them, and they are skipped.

use eframe::egui::cache::FramePublisher;
use eframe::egui::text::{ByteIndex, CCursor, LayoutJob, LayoutSection, TextFormat, TextWrapping};
use eframe::egui::{pos2, Galley, Painter, Rect, Vec2};
use eframe::epaint::text::ByteRangeExt;
use std::ops::Range;
use std::sync::Arc;

/// What a character does to the direction of a line. The names are Unicode's.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Class {
    /// Letters read from left to right.
    L,
    /// Hebrew and other letters read from right to left, and Arabic ones, which numbers follow
    /// differently.
    R,
    Al,
    /// Digits as in 1234, and Arabic ones.
    En,
    An,
    /// Plus and minus; signs that belong to a number, such as %; commas and dots inside one.
    Es,
    Et,
    Cs,
    /// Accents and points: part of the letter before.
    Nsm,
    /// Unseen.
    Bn,
    /// Spaces, and everything else.
    Ws,
    On,
}
use Class::*;

fn class(c: char) -> Class {
    match c as u32 {
        0x09
        | 0x0A..=0x0D
        | 0x1C..=0x20
        | 0x85
        | 0x1680
        | 0x2000..=0x200A
        | 0x2028
        | 0x2029
        | 0x205F
        | 0x3000 => Ws,
        0x00..=0x1B | 0x7F..=0x9F | 0xAD => Bn,
        0x2B | 0x2D | 0x207A | 0x207B | 0x208A | 0x208B | 0x2212 | 0xFB29 | 0xFE62 | 0xFE63
        | 0xFF0B | 0xFF0D => Es,
        0x2C | 0x2E | 0x2F | 0x3A | 0xA0 | 0x060C | 0x202F | 0x2044 | 0xFE50 | 0xFE52 | 0xFE55
        | 0xFF0C | 0xFF0E | 0xFF0F | 0xFF1A => Cs,
        0x23..=0x25
        | 0xA2..=0xA5
        | 0xB0
        | 0xB1
        | 0x0609
        | 0x060A
        | 0x066A
        | 0x2030..=0x2034
        | 0x20A0..=0x20CF
        | 0x212E
        | 0x2213
        | 0xFE5F
        | 0xFE69
        | 0xFE6A
        | 0xFF03..=0xFF05
        | 0xFFE0
        | 0xFFE1
        | 0xFFE5
        | 0xFFE6 => Et,
        0x30..=0x39
        | 0xB2
        | 0xB3
        | 0xB9
        | 0x06F0..=0x06F9
        | 0x2070
        | 0x2074..=0x2079
        | 0x2080..=0x2089
        | 0xFF10..=0xFF19
        | 0x1D7CE..=0x1D7FF => En,
        0x0600..=0x0605 | 0x0660..=0x0669 | 0x066B | 0x066C | 0x06DD | 0x0890 | 0x0891 | 0x08E2 => {
            An
        }
        0x0300..=0x036F
        | 0x0591..=0x05BD
        | 0x05BF
        | 0x05C1
        | 0x05C2
        | 0x05C4
        | 0x05C5
        | 0x05C7
        | 0x0610..=0x061A
        | 0x064B..=0x065F
        | 0x0670
        | 0x06D6..=0x06DC
        | 0x06DF..=0x06E4
        | 0x06E7
        | 0x06E8
        | 0x06EA..=0x06ED
        | 0x0711
        | 0x0730..=0x074A
        | 0x07A6..=0x07B0
        | 0x0897..=0x089F
        | 0x08CA..=0x08E1
        | 0x08E3..=0x08FF
        | 0x20D0..=0x20F0
        | 0xFB1E
        | 0xFE00..=0xFE0F
        | 0xFE20..=0xFE2F
        | 0xE0100..=0xE01EF => Nsm,
        0x200B..=0x200D | 0x202A..=0x202E | 0x2060..=0x206F | 0xFEFF | 0xE0000..=0xE00FF => Bn,
        0x200E => L,
        0x0606
        | 0x0607
        | 0x060E
        | 0x060F
        | 0x06DE
        | 0x06E9
        | 0xFD3E..=0xFD4F
        | 0xFDCF
        | 0xFDFD..=0xFDFF => On,
        0x0590..=0x05FF
        | 0x07C0..=0x085F
        | 0x200F
        | 0xFB1D..=0xFB4F
        | 0x10800..=0x10CFF
        | 0x1E800..=0x1EC6F => R,
        0x0600..=0x07BF
        | 0x0860..=0x08FF
        | 0xFB50..=0xFDFF
        | 0xFE70..=0xFEFE
        | 0x10D00..=0x10FFF
        | 0x1EC70..=0x1EFFF => Al,
        // Letters with accents are here too; `is_alphabetic` tells them from signs.
        0x00..=0xBF
        | 0xD7
        | 0xF7
        | 0x2010..=0x2BFF
        | 0x2E00..=0x3004
        | 0x3008..=0x3020
        | 0x3030
        | 0xFE10..=0xFE6F
        | 0xFF01..=0xFF65
        | 0xFFE2..=0xFFFD
        | 0x1F000..=0x1F0FF
        | 0x1F300..=0x1FAFF
            if !c.is_alphabetic() =>
        {
            On
        }
        _ => L,
    }
}

/// Whether a text has letters that are read from right to left. Asked for everything that is
/// drawn, so it looks at the bytes first: in Latin, Greek and Cyrillic none is that high.
fn has_right_to_left(text: &str) -> bool {
    text.bytes().any(|b| b >= 0xD6)
        && text.chars().any(|c| {
            matches!(c as u32, 0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFE
                | 0x10800..=0x10FFF | 0x1E800..=0x1EFFF)
        })
}

/// Pairs that swap when the line runs the other way. The first few also hold words together.
const PAIRS: [(char, char); 14] = [
    ('(', ')'),
    ('[', ']'),
    ('{', '}'),
    ('⟨', '⟩'),
    ('（', '）'),
    ('［', '］'),
    ('「', '」'),
    ('『', '』'),
    ('【', '】'),
    ('《', '》'),
    ('<', '>'),
    ('«', '»'),
    ('‹', '›'),
    ('≤', '≥'),
];
const BRACKETS: usize = 10;

fn mirrored(c: char) -> char {
    let other = |(a, b): &(char, char)| match c {
        _ if c == *a => Some(*b),
        _ if c == *b => Some(*a),
        _ => None,
    };
    PAIRS.iter().find_map(other).unwrap_or(c)
}

/// One paragraph, and how deep each of its characters is: even is read from left to right, odd from
/// right to left.
pub struct Paragraph {
    /// Where each character begins in the text it came from.
    chars: Vec<(usize, char)>,
    levels: Vec<u8>,
    base: u8,
}

impl Paragraph {
    /// `from` is where the text begins in the whole that places are counted in.
    pub fn new(text: &str, from: usize) -> Self {
        let chars: Vec<(usize, char)> = text.char_indices().map(|(i, c)| (from + i, c)).collect();
        // Unseen ones take no part.
        let all: Vec<usize> = (0..chars.len())
            .filter(|i| class(chars[*i].1) != Bn)
            .collect();
        let mut kinds: Vec<Class> = all.iter().map(|i| class(chars[*i].1)).collect();
        // The first real letter says which way the whole runs.
        let first = kinds.iter().find(|k| matches!(k, L | R | Al));
        let base = u8::from(matches!(first, Some(R | Al)));
        let runs = if base == 1 { R } else { L };
        settle_numbers(&mut kinds, runs);
        let signs: Vec<char> = all.iter().map(|i| chars[*i].1).collect();
        settle_brackets(&mut kinds, &signs, runs);
        settle_the_rest(&mut kinds, runs);
        let mut levels = vec![base; chars.len()];
        for (k, i) in kinds.iter().zip(&all) {
            levels[*i] = match (k, base) {
                (R, _) => 1,
                (L, 0) => 0,
                _ => 2,
            };
        }
        for i in 1..levels.len() {
            if class(chars[i].1) == Bn {
                levels[i] = levels[i - 1];
            }
        }
        Self {
            chars,
            levels,
            base,
        }
    }

    pub fn len(&self) -> usize {
        self.chars.len()
    }

    /// Whether a line may end before character `i` in the middle of a word: not between a letter
    /// and its accents, nor inside an emoji.
    pub fn splits(&self, i: usize) -> bool {
        i == 0 || i >= self.len() || !self.sticks(i)
    }

    pub fn is_space(&self, i: usize) -> bool {
        class(self.chars[i].1) == Ws
    }

    /// Belongs to the character before it.
    fn sticks(&self, i: usize) -> bool {
        let flag = |i: usize| matches!(self.chars[i].1, '\u{1F1E6}'..='\u{1F1FF}');
        let c = self.chars[i].1;
        class(c) == Nsm
            || matches!(c, '\u{200C}' | '\u{200D}' | '\u{1F3FB}'..='\u{1F3FF}' | '\u{E0020}'..='\u{E007F}')
            || self.chars[i - 1].1 == '\u{200D}'
            // Two letters make a flag.
            || flag(i) && (0..i).rev().take_while(|n| flag(*n)).count() % 2 == 1
    }

    /// The pieces of a line in the order they are drawn in, from left to right. egui has to be
    /// given each on its own, so that it turns only the letters of a word around. `more` adds the
    /// dots of a line that is cut off.
    pub fn line(&self, part: Range<usize>, more: bool) -> Vec<Piece> {
        // Spaces at the end of a line stay at its end.
        let end = part
            .clone()
            .rev()
            .find(|i| !matches!(class(self.chars[*i].1), Ws | Bn))
            .map_or(part.start, |i| i + 1);
        let level = |i: usize| if i < end { self.levels[i] } else { self.base };
        // Whole signs, so that accents stay behind their letter.
        let mut signs: Vec<(Range<usize>, u8)> = Vec::new();
        for i in part.clone() {
            match signs.last_mut() {
                Some((s, _)) if self.sticks(i) => s.end = i + 1,
                _ => signs.push((i..i + 1, level(i))),
            }
        }
        if more {
            signs.push((part.end..part.end, self.base));
        }
        // The deepest first, everything at least that deep is turned around.
        for deep in (1..=2).rev() {
            let mut i = 0;
            while i < signs.len() {
                let n = signs[i..].iter().take_while(|s| s.1 >= deep).count();
                signs[i..i + n].reverse();
                i += n.max(1);
            }
        }
        let mut out: Vec<Piece> = Vec::new();
        let mut last = Kind::Other;
        for (s, level) in signs {
            if s.is_empty() {
                let last_one = part.end.checked_sub(1).and_then(|i| self.chars.get(i));
                let at = last_one.map_or(0, |c| c.0);
                out.push(Piece::of([('…', at)]));
                last = Kind::Other;
                continue;
            }
            let c = self.chars[s.start].1;
            let kind = match class(c) {
                R | Al if level % 2 == 1 => Kind::Word,
                En | An if matches!(c, '\u{0600}'..='\u{06FF}') => Kind::Number,
                _ => Kind::Other,
            };
            if out.is_empty() || kind != last {
                out.push(Piece::default());
            }
            last = kind;
            let turned = level % 2 == 1 && kind == Kind::Other;
            let new = self.chars[s].iter().map(|(at, c)| {
                let c = if turned { mirrored(*c) } else { *c };
                (c, *at)
            });
            let Some(p) = out.last_mut() else { continue };
            match kind {
                // egui turns words around itself, and Arabic digits too, which it shouldn't.
                Kind::Word | Kind::Number => p.0.splice(0..0, new).for_each(drop),
                Kind::Other => p.0.extend(new),
            }
        }
        out
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Word,
    Number,
    Other,
}

/// Characters that are drawn together, each with its place in the text.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Piece(pub Vec<(char, usize)>);

impl Piece {
    fn of(all: impl IntoIterator<Item = (char, usize)>) -> Self {
        Self(all.into_iter().collect())
    }
}

/// Rules W1 to W7: what digits and the signs around them count as.
fn settle_numbers(k: &mut [Class], runs: Class) {
    let mut before = runs;
    for c in k.iter_mut() {
        if *c == Nsm {
            *c = before;
        }
        before = *c;
    }
    let mut letter = runs;
    for c in k.iter_mut() {
        match c {
            L | R | Al => letter = *c,
            En if letter == Al => *c = An,
            _ => {}
        }
    }
    k.iter_mut().filter(|c| **c == Al).for_each(|c| *c = R);
    for i in 1..k.len().max(1) - 1 {
        let same = k[i - 1] == k[i + 1];
        match (k[i], k[i - 1]) {
            (Es | Cs, En) if same => k[i] = En,
            (Cs, An) if same => k[i] = An,
            _ => {}
        }
    }
    let mut i = 0;
    while i < k.len() {
        let n = k[i..].iter().take_while(|c| **c == Et).count();
        let beside = i > 0 && k[i - 1] == En || k.get(i + n) == Some(&En);
        k[i..i + n].fill(if beside { En } else { On });
        i += n.max(1);
    }
    for c in k.iter_mut().filter(|c| matches!(c, Es | Cs)) {
        *c = On;
    }
    let mut letter = runs;
    for c in k.iter_mut() {
        match c {
            L | R => letter = *c,
            En if letter == L => *c = L,
            _ => {}
        }
    }
}

/// Which way something counts for what has no direction of its own. Numbers count as right to left.
fn way(c: Class) -> Option<Class> {
    match c {
        L => Some(L),
        R | En | An => Some(R),
        _ => None,
    }
}

/// Rule N0: both of a pair of brackets go the same way.
fn settle_brackets(k: &mut [Class], signs: &[char], runs: Class) {
    let mut open: Vec<(char, usize)> = Vec::new();
    let mut pairs = Vec::new();
    for (i, c) in signs.iter().enumerate().filter(|(i, _)| k[*i] == On) {
        for (a, b) in &PAIRS[..BRACKETS] {
            if c == a {
                open.push((*b, i));
            } else if c == b {
                if let Some(n) = open.iter().rposition(|o| o.0 == *b) {
                    pairs.push((open[n].1, i));
                    open.truncate(n);
                }
            }
        }
    }
    pairs.sort_unstable();
    for (from, to) in pairs {
        let inside = || k[from + 1..to].iter().filter_map(|c| way(*c));
        let goes = if inside().any(|w| w == runs) {
            runs
        } else if inside().next().is_none() {
            continue;
        } else {
            // Only the other way inside: they go that way if the text before does too.
            let before = k[..from].iter().rev().find_map(|c| way(*c));
            before.unwrap_or(runs)
        };
        (k[from], k[to]) = (goes, goes);
    }
}

/// Rules N1 and N2: spaces and signs go with what is on both sides of them, or with the line.
fn settle_the_rest(k: &mut [Class], runs: Class) {
    let mut i = 0;
    while i < k.len() {
        let n = k[i..].iter().take_while(|c| way(**c).is_none()).count();
        if n > 0 {
            let before = i.checked_sub(1).and_then(|b| way(k[b])).unwrap_or(runs);
            let after = k.get(i + n).and_then(|c| way(*c)).unwrap_or(runs);
            k[i..i + n].fill(if before == after { before } else { runs });
        }
        i += n.max(1);
    }
}

/// Text ready to be drawn.
#[derive(Clone)]
pub struct Laid {
    pub galley: Arc<Galley>,
    /// Some of it didn't fit.
    pub cut: bool,
    /// Where each section of the galley is in the text, if they aren't in its order.
    places: Option<Arc<Vec<usize>>>,
}

impl Laid {
    /// Where these letters are in the picture, counted from the first; on their first line if they
    /// go over several. None when they were cut off.
    pub fn spot(&self, from: usize, count: usize) -> Option<Rect> {
        let g = &self.galley;
        if self.places.is_some() {
            // Not known for each word here, so it is the whole text.
            return Some(g.rect);
        }
        let shown: usize = g
            .rows
            .iter()
            .map(|r| r.char_count_including_newline().0)
            .sum();
        if from >= shown {
            return None;
        }
        let at = |n: usize, prefer_next_row| {
            let index = n.into();
            g.pos_from_cursor(CCursor {
                index,
                prefer_next_row,
            })
        };
        let (start, end) = (at(from, true), at(from + count, false));
        let right = if end.top() > start.top() + 1.0 {
            g.rect.right()
        } else {
            end.right()
        };
        Some(Rect::from_min_max(start.min, pos2(right, start.bottom())))
    }

    /// Which byte of the text is at this place in the picture; of a word or a link its first.
    pub fn place(&self, p: &Painter, at: Vec2) -> usize {
        let job = &self.galley.job;
        let Some(places) = &self.places else {
            let nth = self.galley.cursor_from_pos(at).index.0;
            let nth = job.text.char_indices().nth(nth);
            return nth.map_or(job.text.len(), |(i, _)| i);
        };
        // Which letter is where can't be asked for here, but how wide each section is can.
        let row = self.galley.rows.iter().position(|r| at.y < r.max_y());
        let (mut line, mut x) = (0, 0.0);
        for (s, place) in job.sections.iter().zip(places.iter()) {
            let words = &job.text[s.byte_range.as_usize()];
            if words == "\n" {
                line += 1;
                x = 0.0;
            } else if Some(line) == row {
                let mut one = Lines::blank(job);
                push(&mut one, words, s.format.clone());
                x += p.layout_job(one).size().x;
                if at.x < x {
                    return *place;
                }
            }
        }
        usize::MAX
    }
}

/// How a text is laid out as it is, and as it is drawn. When fonts come in or the size of
/// everything changes, egui makes the first one anew, and then so are the lines.
type Kept = (Arc<Galley>, Laid);

/// Lays out text like egui does, with Hebrew and Arabic in the right order.
pub fn lay(p: &Painter, job: LayoutJob) -> Laid {
    if !has_right_to_left(&job.text) {
        let galley = p.layout_job(job);
        let cut = galley.elided;
        return Laid {
            galley,
            cut,
            places: None,
        };
    }
    let key = eframe::egui::Id::unique(("right-to-left", &job));
    let plain = p.layout_job(job.clone());
    let kept = p.ctx().memory_mut(|m| {
        let all = m.caches.cache::<FramePublisher<eframe::egui::Id, Kept>>();
        let kept = all.get(&key).filter(|k| Arc::ptr_eq(&k.0, &plain)).cloned();
        if let Some(k) = &kept {
            all.set(key, k.clone());
        }
        kept
    });
    if let Some((_, laid)) = kept {
        return laid;
    }
    let laid = Lines::of(p, &job);
    p.ctx().memory_mut(|m| {
        let all = m.caches.cache::<FramePublisher<eframe::egui::Id, Kept>>();
        all.set(key, (plain, laid.clone()));
    });
    laid
}

/// Breaks a text into lines first and orders each of them after that, so that the first words are
/// in the first line.
struct Lines<'a> {
    p: &'a Painter,
    job: &'a LayoutJob,
    out: LayoutJob,
    /// Where each section began, and how many lines there are.
    places: Vec<usize>,
    lines: usize,
}

impl Lines<'_> {
    fn of(p: &Painter, job: &LayoutJob) -> Laid {
        let mut me = Lines {
            p,
            job,
            out: Self::blank(job),
            places: Vec::new(),
            lines: 0,
        };
        let cut = me.fill();
        let galley = p.layout_job(me.out);
        Laid {
            galley,
            cut,
            places: Some(Arc::new(me.places)),
        }
    }

    fn blank(job: &LayoutJob) -> LayoutJob {
        LayoutJob {
            text: String::new(),
            sections: Vec::new(),
            wrap: TextWrapping::no_max_width(),
            ..job.clone()
        }
    }

    /// Whether something had to be left out.
    fn fill(&mut self) -> bool {
        let rows = self.job.wrap.max_rows;
        let text = &self.job.text;
        let mut from = 0;
        for words in text.split('\n') {
            let para = Paragraph::new(words, from);
            from += words.len() + 1;
            let mut at = 0;
            loop {
                if self.lines == rows {
                    return true;
                }
                let last = self.lines + 1 == rows;
                let mut end = self.fit(&para, at, false, last && self.job.wrap.break_anywhere);
                let more = last && (end < para.len() || from <= text.len());
                if more {
                    end = self.fit(&para, at, true, true);
                }
                let pieces = para.line(at..end, more);
                if self.lines > 0 {
                    let format = self.format(from);
                    push(&mut self.out, "\n", format);
                    self.places.push(from);
                }
                self.lines += 1;
                let mut out = std::mem::take(&mut self.out);
                for piece in &pieces {
                    let new = self.append(&mut out, piece);
                    self.places.extend(new);
                }
                self.out = out;
                if more {
                    return true;
                }
                at = end;
                while at < para.len() && para.is_space(at) {
                    at += 1;
                }
                if at >= para.len() {
                    break;
                }
            }
        }
        false
    }

    /// How far a line that begins at `from` gets. It ends after a word if that is possible.
    fn fit(&self, para: &Paragraph, from: usize, more: bool, anywhere: bool) -> usize {
        let fits = |to: usize| {
            let mut job = Self::blank(self.job);
            for piece in para.line(from..to, more) {
                self.append(&mut job, &piece);
            }
            self.p.layout_job(job).size().x <= self.job.wrap.max_width
        };
        // Doubles until it is too much, then halves the step.
        let (mut good, mut step) = (from, 16);
        while good < para.len() && fits((good + step).min(para.len())) {
            good = (good + step).min(para.len());
            step *= 2;
        }
        if good == para.len() {
            return good;
        }
        while step > 1 {
            step /= 2;
            if good + step < para.len() && fits(good + step) {
                good += step;
            }
        }
        let whole = (from + 1..=good).rev().find(|i| para.is_space(*i));
        if let Some(i) = whole.filter(|_| !anywhere) {
            return i;
        }
        // At least one, or it would never end.
        let split = (from + 1..=good).rev().find(|i| para.splits(*i));
        let next = (from + 1..=para.len()).find(|i| para.splits(*i));
        split.or(next).unwrap_or(para.len())
    }

    /// How the text looks at a place.
    fn format(&self, at: usize) -> TextFormat {
        let all = &self.job.sections;
        let here = all.iter().find(|s| s.byte_range.as_usize().contains(&at));
        here.or(all.last())
            .map(|s| s.format.clone())
            .unwrap_or_default()
    }

    /// Adds one piece, as more than one section if its colours differ, and
    /// says where in the text each of them begins.
    fn append(&self, job: &mut LayoutJob, piece: &Piece) -> Vec<usize> {
        let mut rest = &piece.0[..];
        let mut places = Vec::new();
        while let Some((_, at)) = rest.first() {
            let all = self.job.sections.iter().map(|s| s.byte_range.as_usize());
            let same = all.clone().find(|r| r.contains(at));
            let n = rest
                .iter()
                .take_while(|(_, i)| same.as_ref().is_none_or(|r| r.contains(i)));
            let n = n.count().max(1);
            let words: String = rest[..n].iter().map(|c| c.0).collect();
            push(job, &words, self.format(*at));
            places.push(*at);
            rest = &rest[n..];
        }
        places
    }
}

/// Always a section of its own, also after one that looks the same: letters of a section are
/// turned around together.
fn push(job: &mut LayoutJob, words: &str, format: TextFormat) {
    let from = job.text.len();
    job.text.push_str(words);
    let section = LayoutSection::new(ByteIndex(from)..ByteIndex(job.text.len()), format);
    job.sections.push(section);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The letters as they are drawn, from left to right, for each line.
    fn drawn(text: &str, width: f32, rows: usize) -> Vec<String> {
        let ctx = eframe::egui::Context::default();
        crate::theme::install_fonts(&ctx);
        let mut seen = Vec::new();
        let mut out = ctx.run_ui(Default::default(), |ui| {
            let mut job = LayoutJob::simple(
                text.into(),
                crate::theme::regular(14.0),
                Default::default(),
                width,
            );
            job.wrap.max_rows = rows;
            job.wrap.break_anywhere = rows == 1;
            let laid = lay(ui.painter(), job);
            assert!(laid.galley.size().x <= width);
            let line = |r: &eframe::egui::epaint::text::PlacedRow| {
                let mut all: Vec<_> = r.glyphs.iter().filter(|g| g.advance_width > 0.0).collect();
                all.sort_by(|a, b| a.pos.x.total_cmp(&b.pos.x));
                all.iter().map(|g| g.chr).collect::<String>()
            };
            seen = laid.galley.rows.iter().map(line).collect();
        });
        out.textures_delta.clear();
        seen
    }

    #[test]
    fn hebrew_and_arabic_are_read_from_the_right() {
        for (text, seen) in [
            ("שלום עולם", "םלוע םולש"),
            ("سعر خبز", "زبخ رعس"),
            // Numbers and English stay as they are, wherever they stand.
            (
                "לבנות iPhone 15 ב-10 דקות (חלק 2)",
                "(2 קלח) תוקד 10-ב iPhone 15 תונבל",
            ),
            ("one שלום עולם two", "one םלוע םולש two"),
            ("WOW! 50% הנחה", "WOW! 50% החנה"),
            ("רשימה 1,234.50 ₪", "₪ 1,234.50 המישר"),
            ("شهر ٢٠٢٤", "٢٠٢٤ رهش"),
            ("شهر ۲۰۲۴", "۲۰۲۴ رهش"),
        ] {
            assert_eq!(drawn(text, f32::INFINITY, 1), [seen], "{text}");
        }
    }

    #[test]
    fn hebrew_begins_in_the_first_line_and_is_cut_off_at_its_end() {
        let text = "אבגד הוזח טיכל מנסע";
        let wide = 75.0;
        let lines = drawn(text, wide, 9);
        assert!(lines.len() > 1, "{lines:?}");
        assert!(lines[0].ends_with("דגבא"), "{lines:?}");
        assert!(lines[lines.len() - 1].starts_with("עסנמ"), "{lines:?}");
        let cut = &drawn(text, wide, 1)[0];
        assert!(cut.starts_with('…') && cut.ends_with("דגבא"), "{cut}");
    }

    #[test]
    fn a_link_in_hebrew_text_is_where_it_is_seen() {
        let ctx = eframe::egui::Context::default();
        crate::theme::install_fonts(&ctx);
        let mut out = ctx.run_ui(Default::default(), |ui| {
            let mut job = LayoutJob::default();
            for part in ["שלום ", "#שבת", " עולם"] {
                job.append(part, 0.0, TextFormat::default());
            }
            let laid = lay(ui.painter(), job);
            // The first word is on the right, the link in the middle.
            let (wide, y) = (laid.galley.size().x, laid.galley.size().y / 2.0);
            let at = |part: f32| laid.place(ui.painter(), Vec2::new(wide * part, y));
            assert!(at(0.95) < 9, "{}", at(0.95));
            assert!((9..16).contains(&at(0.5)), "{}", at(0.5));
            assert!((16..25).contains(&at(0.05)), "{}", at(0.05));
            assert_eq!(at(1.1), usize::MAX);
        });
        out.textures_delta.clear();
    }

    #[test]
    fn other_text_is_left_alone() {
        for text in ["", "Plain words", "Ünïcödé 日本語 (2) 😀", "Привет, мир"] {
            assert!(!has_right_to_left(text), "{text}");
        }
        assert_eq!(drawn("Words (2) 50%", 500.0, 1), ["Words (2) 50%"]);
    }

    #[test]
    fn accents_and_emoji_stay_whole() {
        let p = Paragraph::new("ש\u{5b8}\u{5c1}ל 👨\u{200d}👩 🇮🇱", 0);
        let whole = (0..=p.len()).filter(|i| p.splits(*i)).collect::<Vec<_>>();
        assert_eq!(whole, [0, 3, 4, 5, 8, 9, 11]);
    }
}
