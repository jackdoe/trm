mod protocol;
#[cfg(test)]
mod tests;

use std::collections::VecDeque;

pub const BOLD: u32 = 1;
pub const FAINT: u32 = 2;
pub const UNDER: u32 = 8;
pub const REV: u32 = 16;
pub const STRIKE: u32 = 32;
pub const WIDE: u32 = 64;
pub const TAIL: u32 = 128;

const PALETTE: [u32; 16] = [
    0x000000, 0xcd3131, 0x0dbc79, 0xe5e510, 0x2472c8, 0xbc3fbc, 0x11a8cd, 0xe5e5e5,
    0x666666, 0xf14c4c, 0x23d18b, 0xf5f543, 0x3b8eea, 0xd670d6, 0x29b8db, 0xffffff,
];

pub type Span = Option<((u64, usize), (u64, usize))>;

#[derive(Clone, Copy)]
pub struct Cell {
    pub cp: u32,
    pub fg: u32,
    pub bg: u32,
    pub attr: u32,
}

#[derive(Clone, Default)]
pub struct Line {
    pub cells: Vec<Cell>,
    pub wrapped: bool,
    clusters: Vec<(usize, String)>,
}

impl Line {
    fn new(cols: usize, blank: Cell) -> Self {
        Self { cells: vec![blank; cols], ..Self::default() }
    }

    fn reset(&mut self, cols: usize, blank: Cell) {
        self.cells.clear();
        self.cells.resize(cols, blank);
        self.wrapped = false;
        self.clusters.clear();
    }

    pub fn cluster(&self, x: usize) -> Option<&str> {
        self.clusters.iter().find(|(col, _)| *col == x).map(|(_, text)| text.as_str())
    }

    fn extend(&mut self, x: usize, next: char) {
        if let Some((_, text)) = self.clusters.iter_mut().find(|(col, _)| *col == x) {
            if text.len() + next.len_utf8() <= 64 { text.push(next) }
        } else if self.clusters.len() < 128 {
            let mut text = String::from(char::from_u32(self.cells[x].cp).unwrap_or('�'));
            text.push(next);
            self.clusters.push((x, text));
        }
    }

    fn erase_clusters(&mut self, start: usize, end: usize) {
        if !self.clusters.is_empty() { self.clusters.retain(|(x, _)| !(start..end).contains(x)) }
    }

    fn repair(&mut self, blank: Cell) {
        for x in 0..self.cells.len() {
            let attr = self.cells[x].attr;
            if (attr & WIDE != 0 && self.cells.get(x + 1).is_none_or(|c| c.attr & TAIL == 0))
                || (attr & TAIL != 0 && (x == 0 || self.cells[x - 1].attr & WIDE == 0)) {
                self.cells[x] = blank;
            }
        }
        self.clusters.retain(|(x, _)| self.cells.get(*x).is_some_and(|c| c.cp != 0));
    }

    fn shift(&mut self, start: usize, n: usize, insert: bool, blank: Cell) {
        let end = self.cells.len();
        if insert {
            self.cells[start..].rotate_right(n);
            self.cells[start..start + n].fill(blank);
        } else {
            self.cells[start..].rotate_left(n);
            self.cells[end - n..].fill(blank);
        }
        self.clusters.retain_mut(|(x, _)| {
            if *x < start { return true }
            if insert { *x += n; *x < end }
            else if *x >= start + n { *x -= n; true }
            else { false }
        });
        self.repair(blank);
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum Cursor {
    #[default]
    Block,
    Underline,
    Bar,
}

#[derive(Default)]
pub struct Keyboard {
    flags: u8,
    stack: Vec<u8>,
}

impl Keyboard {
    pub const DISAMBIGUATE: u8 = 1;
    pub const EVENTS: u8 = 2;
    pub const ALTERNATES: u8 = 4;
    pub fn enabled(&self, flag: u8) -> bool { self.flags & flag != 0 }
}

#[derive(Default)]
pub struct Modes {
    pub keys: Keyboard,
    pub cursor: Cursor,
    pub alt_scroll: bool,
    pub ckm: bool,
    pub awm: bool,
    pub tcem: bool,
    pub origin: bool,
    pub paste: bool,
    pub focus: bool,
    pub sync: bool,
    pub mouse: u32,
    pub sgr_mouse: bool,
}

impl Modes {
    fn initial() -> Self {
        Self { awm: true, tcem: true, alt_scroll: true, ..Self::default() }
    }

    pub fn reporting(&self) -> bool {
        self.mouse != 0 && self.sgr_mouse
    }
}

#[derive(Default, Clone, Copy)]
struct Saved {
    x: usize,
    y: usize,
    fg: u32,
    bg: u32,
    attr: u32,
    g0: bool,
    g1: bool,
    cs: usize,
    origin: bool,
    set: bool,
}

#[derive(PartialEq, Clone, Copy)]
enum St {
    Ground,
    Esc,
    EscInt(u8),
    Csi,
    CsiInt,
    Osc,
    Str,
}

pub struct Term {
    pub cols: usize,
    pub rows: usize,
    screens: [Vec<Line>; 2],
    pub alt: usize,
    pub sb: VecDeque<Line>,
    sb_cap: usize,
    sb_base: u64,
    pub view: usize,
    dirty: Vec<u8>,
    other_keys: Keyboard,
    pub x: usize,
    pub y: usize,
    pub fg: u32,
    pub bg: u32,
    pub attr: u32,
    pub def_fg: u32,
    pub def_bg: u32,
    top: usize,
    bot: usize,
    pend: bool,
    pub modes: Modes,
    saved: [Saved; 2],
    tabs: Vec<bool>,
    g0: bool,
    g1: bool,
    cs: usize,
    last: u32,
    st: St,
    params: [u32; 16],
    np: usize,
    seen: bool,
    colon: u32,
    privc: u8,
    inter: u8,
    osc: Vec<u8>,
    esc_str: bool,
    ucp: u32,
    uneed: u8,
    uhave: u8,
    pub out: Vec<u8>,
    pub clip: Option<Vec<u8>>,
}

const ZERO_W: &[(u32, u32)] = &[
    (0x300, 0x36f), (0x483, 0x489), (0x591, 0x5c7), (0x610, 0x61a), (0x64b, 0x65f),
    (0x670, 0x670), (0x6d6, 0x6dc), (0x6df, 0x6e4), (0x816, 0x82d), (0x900, 0x902),
    (0x93c, 0x93c), (0x941, 0x948), (0x1ab0, 0x1aff), (0x1dc0, 0x1dff), (0x200b, 0x200f),
    (0x202a, 0x202e), (0x2060, 0x206f), (0x20d0, 0x20ff), (0xfe00, 0xfe0f),
    (0xfe20, 0xfe2f), (0xfeff, 0xfeff), (0x1f3fb, 0x1f3ff), (0xe0020, 0xe007f), (0xe0100, 0xe01ef),
];

const WIDE_W: &[(u32, u32)] = &[
    (0x1100, 0x115f), (0x2329, 0x232a), (0x2e80, 0x303e), (0x3041, 0x33ff),
    (0x3400, 0x4dbf), (0x4e00, 0x9fff), (0xa000, 0xa4cf), (0xa960, 0xa97f),
    (0xac00, 0xd7a3), (0xf900, 0xfaff), (0xfe10, 0xfe19), (0xfe30, 0xfe6f),
    (0xff00, 0xff60), (0xffe0, 0xffe6), (0x1f1e6, 0x1f1ff), (0x1f300, 0x1f64f), (0x1f680, 0x1f6ff),
    (0x1f900, 0x1faff), (0x20000, 0x2fffd), (0x30000, 0x3fffd),
];

fn in_ranges(r: &[(u32, u32)], cp: u32) -> bool {
    r.binary_search_by(|&(lo, hi)| {
        if hi < cp { std::cmp::Ordering::Less } else if lo > cp { std::cmp::Ordering::Greater } else { std::cmp::Ordering::Equal }
    })
    .is_ok()
}

pub fn width(cp: u32) -> usize {
    if cp < 0x300 { 1 } else if in_ranges(ZERO_W, cp) { 0 } else if in_ranges(WIDE_W, cp) { 2 } else { 1 }
}

pub fn encode_utf8(cp: u32, buf: &mut Vec<u8>) {
    let c = char::from_u32(cp).unwrap_or('\u{fffd}');
    let mut b = [0u8; 4];
    buf.extend(c.encode_utf8(&mut b).as_bytes());
}

const GFX: [u16; 31] = [
    0x25c6, 0x2592, 0x2409, 0x240c, 0x240d, 0x240a, 0x00b0, 0x00b1, 0x2424, 0x240b,
    0x2518, 0x2510, 0x250c, 0x2514, 0x253c, 0x23ba, 0x23bb, 0x2500, 0x23bc, 0x23bd,
    0x251c, 0x2524, 0x2534, 0x252c, 0x2502, 0x2264, 0x2265, 0x03c0, 0x2260, 0x00a3, 0x00b7,
];

impl Term {
    pub fn new(cols: usize, rows: usize, sb_cap: usize, fg: u32, bg: u32) -> Term {
        let blank = Cell { cp: 0, fg, bg, attr: 0 };
        let mk = || (0..rows).map(|_| Line::new(cols, blank)).collect();
        let mut t = Term {
            cols, rows,
            screens: [mk(), mk()],
            alt: 0,
            sb: VecDeque::new(),
            sb_cap, sb_base: 0, view: 0,
            dirty: vec![3; rows],
            other_keys: Keyboard::default(),
            x: 0, y: 0, fg, bg, attr: 0, def_fg: fg, def_bg: bg,
            top: 0, bot: rows - 1, pend: false,
            modes: Modes::initial(),
            saved: [Saved::default(); 2],
            tabs: vec![],
            g0: false, g1: false, cs: 0, last: 0,
            st: St::Ground,
            params: [0; 16], np: 0, seen: false, colon: 0, privc: 0, inter: 0,
            osc: vec![], esc_str: false,
            ucp: 0, uneed: 0, uhave: 0,
            out: vec![],
            clip: None,
        };
        t.reset_tabs();
        t
    }

    fn blank(&self) -> Cell {
        Cell { cp: 0, fg: self.fg, bg: self.bg, attr: 0 }
    }

    fn reset_tabs(&mut self) {
        self.tabs = (0..self.cols).map(|i| i % 8 == 0).collect();
    }

    pub fn mark(&mut self, y: usize) {
        if let Some(row) = self.dirty.get_mut(y + self.view) { *row = 3 }
    }

    pub fn invalidate(&mut self) {
        self.dirty.fill(3);
    }

    pub fn changed(&self) -> bool {
        self.dirty.contains(&3)
    }

    pub fn take_row(&mut self, row: usize, surface: usize) -> bool {
        let mask = 1 << surface;
        let redraw = self.dirty[row] & mask != 0;
        self.dirty[row] &= !mask;
        redraw
    }

    #[cfg(test)]
    pub fn line(&self, y: usize) -> &Line {
        &self.screens[self.alt][y]
    }

    fn line_mut(&mut self, y: usize) -> &mut Line {
        &mut self.screens[self.alt][y]
    }

    pub fn line_id(&self, d: usize) -> u64 {
        self.sb_base + (self.sb.len() - self.view + d) as u64
    }

    pub fn contents(&self) -> Span {
        let screen = self.sb_base + self.sb.len() as u64;
        let start = if self.alt == 0 { self.sb_base } else { screen };
        let end = (start..screen + self.rows as u64).rev().find(|&id| {
            self.line_at(id).is_some_and(|l| l.cells.iter().any(|c| c.cp != 0))
        })?;
        Some(((start, 0), (end, self.cols - 1)))
    }

    pub fn line_at(&self, id: u64) -> Option<&Line> {
        let rel = id.checked_sub(self.sb_base)? as usize;
        if rel < self.sb.len() { self.sb.get(rel) } else { self.screens[self.alt].get(rel - self.sb.len()) }
    }

    fn clear_cells(&mut self, y: usize, x0: usize, x1: usize) {
        let b = self.blank();
        let end = x1.min(self.cols);
        if x0 >= end { return }
        self.unlink_wide(y, x0);
        self.unlink_wide(y, end - 1);
        let full = end == self.cols;
        let line = self.line_mut(y);
        line.erase_clusters(x0, end);
        line.cells[x0..end].fill(b);
        if full { line.wrapped = false }
        self.mark(y);
    }

    fn non_blank(c: &Cell, def_bg: u32) -> bool {
        (c.cp != 0 && c.cp != b' ' as u32) || c.bg != def_bg || c.attr & (UNDER | STRIKE | REV | TAIL) != 0
    }

    fn trim_blank(cells: &mut Vec<Cell>, def_bg: u32) {
        while cells.last().is_some_and(|c| !Self::non_blank(c, def_bg)) { cells.pop(); }
    }

    fn sb_push(&mut self, mut line: Line) -> Option<Line> {
        if self.sb_cap == 0 { return Some(line) }
        if !line.wrapped { Self::trim_blank(&mut line.cells, self.def_bg) }
        let evicted = if self.sb.len() == self.sb_cap {
            self.sb_base += 1;
            self.sb.pop_front()
        } else {
            None
        };
        self.sb.push_back(line);
        if self.view > 0 { self.view = (self.view + 1).min(self.sb.len()) }
        evicted
    }

    fn scroll_up(&mut self, top: usize, bot: usize, n: usize, to_sb: bool) {
        let n = n.min(bot - top + 1);
        if n == 0 { return }
        let b = self.blank();
        if to_sb && self.alt == 0 && top == 0 && bot == self.rows - 1 {
            for i in 0..n {
                let l = std::mem::take(&mut self.screens[0][i]);
                self.screens[0][i] = self.sb_push(l).unwrap_or_default();
            }
        }
        self.screens[self.alt][top..=bot].rotate_left(n);
        for l in &mut self.screens[self.alt][bot + 1 - n..=bot] {
            l.reset(self.cols, b);
        }
        self.invalidate();
    }

    fn scroll_down(&mut self, top: usize, bot: usize, n: usize) {
        let n = n.min(bot - top + 1);
        if n == 0 { return }
        let b = self.blank();
        self.screens[self.alt][top..=bot].rotate_right(n);
        for l in &mut self.screens[self.alt][top..top + n] {
            l.reset(self.cols, b);
        }
        self.invalidate();
    }

    fn use_alt(&mut self, alt: bool) {
        if self.alt == alt as usize { return }
        std::mem::swap(&mut self.modes.keys, &mut self.other_keys);
        self.alt = alt as usize;
        self.pend = false;
        if alt {
            let b = self.blank();
            for l in &mut self.screens[1] {
                l.reset(self.cols, b);
            }
        }
        self.view = 0;
        self.invalidate();
    }

    fn move_to(&mut self, y: i64, x: i64) {
        let (ymin, ymax) = if self.modes.origin { (self.top as i64, self.bot as i64) } else { (0, self.rows as i64 - 1) };
        self.y = y.clamp(ymin, ymax) as usize;
        self.x = x.clamp(0, self.cols as i64 - 1) as usize;
        self.pend = false;
    }

    fn linefeed(&mut self) {
        if self.y == self.bot {
            self.scroll_up(self.top, self.bot, 1, true);
        } else if self.y < self.rows - 1 {
            self.y += 1;
        }
        self.pend = false;
    }

    fn reverse_index(&mut self) {
        if self.y == self.top { self.scroll_down(self.top, self.bot, 1) } else if self.y > 0 { self.y -= 1 }
        self.pend = false;
    }

    fn unlink_wide(&mut self, y: usize, x: usize) {
        let cols = self.cols;
        let line = self.line_mut(y);
        if line.cells[x].attr & TAIL != 0 && x > 0 {
            line.erase_clusters(x - 1, x);
            line.cells[x - 1].cp = b' ' as u32;
            line.cells[x - 1].attr &= !WIDE;
        }
        if line.cells[x].attr & WIDE != 0 && x + 1 < cols {
            line.cells[x + 1].cp = b' ' as u32;
            line.cells[x + 1].attr &= !TAIL;
        }
    }

    fn put_char(&mut self, cp: u32) {
        let cp = self.map_charset(cp);
        let w = width(cp);
        if (w == 0 || cp >= 0x1f000) && (self.pend || self.x > 0) {
            let y = self.y;
            let mut x = if self.pend { self.x } else { self.x - 1 };
            let line = self.line_mut(y);
            if line.cells[x].attr & TAIL != 0 { x = x.saturating_sub(1) }
            let base = line.cells[x].cp;
            let cluster = line.cluster(x);
            let flag = (0x1f1e6..=0x1f1ff).contains(&base) && (0x1f1e6..=0x1f1ff).contains(&cp) && cluster.is_none();
            if base != 0 && (w == 0 || flag || cluster.is_some_and(|s| s.ends_with('\u{200d}'))) {
                if !matches!(cp, 0x200b | 0x200e..=0x200f | 0x202a..=0x202e | 0x2060..=0x206f | 0xfeff) {
                    if let Some(c) = char::from_u32(cp) {
                        line.extend(x, c);
                        self.mark(y);
                    }
                }
                return;
            }
        }
        if w == 0 { return }
        if self.pend && self.modes.awm {
            self.line_mut(self.y).wrapped = true;
            self.x = 0;
            self.linefeed();
        }
        self.pend = false;
        if w == 2 && self.x >= self.cols - 1 {
            if self.modes.awm {
                self.line_mut(self.y).wrapped = true;
                self.x = 0;
                self.linefeed();
            } else {
                self.x = self.cols.saturating_sub(2);
            }
        }
        self.unlink_wide(self.y, self.x);
        let cell = Cell { cp, fg: self.fg, bg: self.bg, attr: self.attr | if w == 2 { WIDE } else { 0 } };
        let (x, y) = (self.x, self.y);
        self.line_mut(y).erase_clusters(x, x + w);
        self.line_mut(y).cells[x] = cell;
        if w == 2 && x + 1 < self.cols {
            self.unlink_wide(y, x + 1);
            self.line_mut(y).cells[x + 1] = Cell { cp: 0, fg: self.fg, bg: self.bg, attr: self.attr | TAIL };
        }
        self.mark(y);
        self.last = cp;
        if x + w >= self.cols {
            self.x = self.cols - 1;
            self.pend = true;
        } else {
            self.x += w;
        }
    }

    fn map_charset(&self, cp: u32) -> u32 {
        let gfx = if self.cs == 1 { self.g1 } else { self.g0 };
        if gfx && (0x60..=0x7e).contains(&cp) { GFX[(cp - 0x60) as usize] as u32 } else { cp }
    }

    fn tab_forward(&mut self, n: usize) {
        for _ in 0..n {
            self.x += 1;
            while self.x < self.cols && !self.tabs[self.x] { self.x += 1 }
            if self.x >= self.cols { self.x = self.cols - 1; break }
        }
        self.pend = false;
    }

    fn tab_back(&mut self, n: usize) {
        for _ in 0..n {
            if self.x == 0 { break }
            while self.x > 0 { self.x -= 1; if self.tabs[self.x] { break } }
        }
        self.pend = false;
    }

    fn ctrl(&mut self, b: u8) {
        match b {
            8 => { self.x = self.x.saturating_sub(1); self.pend = false }
            9 => self.tab_forward(1),
            10..=12 => self.linefeed(),
            13 => { self.x = 0; self.pend = false }
            14 => self.cs = 1,
            15 => self.cs = 0,
            _ => {}
        }
    }

    fn save_cursor(&mut self) {
        self.saved[self.alt] = Saved {
            x: self.x, y: self.y, fg: self.fg, bg: self.bg, attr: self.attr,
            g0: self.g0, g1: self.g1, cs: self.cs, origin: self.modes.origin, set: true,
        };
    }

    fn restore_cursor(&mut self) {
        let s = self.saved[self.alt];
        if !s.set { self.move_to(0, 0); return }
        self.fg = s.fg;
        self.bg = s.bg;
        self.attr = s.attr;
        self.g0 = s.g0;
        self.g1 = s.g1;
        self.cs = s.cs;
        self.modes.origin = s.origin;
        self.move_to(s.y as i64, s.x as i64);
    }

    fn sgr_reset(&mut self) {
        self.fg = self.def_fg;
        self.bg = self.def_bg;
        self.attr = 0;
    }

    fn reset_all(&mut self) {
        self.use_alt(false);
        self.sgr_reset();
        for y in 0..self.rows { self.clear_cells(y, 0, self.cols) }
        self.top = 0;
        self.bot = self.rows - 1;
        self.modes = Modes::initial();
        self.other_keys = Keyboard::default();
        self.last = 0;
        self.view = 0;
        self.g0 = false;
        self.g1 = false;
        self.cs = 0;
        self.saved = [Saved::default(); 2];
        self.reset_tabs();
        self.move_to(0, 0);
        self.invalidate();
    }

    pub fn resize(&mut self, cols: usize, rows: usize) {
        let (cols, rows) = (cols.clamp(2, 1024), rows.clamp(2, 512));
        if cols == self.cols && rows == self.rows { return }
        let blank = Cell { cp: 0, fg: self.def_fg, bg: self.def_bg, attr: 0 };
        let primary_y = if self.alt == 0 { self.y } else { self.saved[0].y.min(self.rows - 1) };
        let push = (primary_y + 1).saturating_sub(rows);
        let pull = rows.saturating_sub(self.rows).min(self.sb.len());
        if push != 0 {
            self.screens[0].rotate_left(push);
            for i in self.rows - push..self.rows {
                let line = std::mem::take(&mut self.screens[0][i]);
                self.sb_push(line);
            }
        }
        if pull != 0 {
            let lines = self.sb.drain(self.sb.len() - pull..);
            self.screens[0].splice(..0, lines);
        }
        if self.alt == 0 { self.y = primary_y - push + pull }
        if self.saved[0].set { self.saved[0].y = self.saved[0].y.saturating_sub(push) + pull }
        for scr in &mut self.screens {
            scr.resize_with(rows, || Line::new(cols, blank));
            for l in scr.iter_mut() {
                if l.cells.len() != cols {
                    l.cells.resize(cols, blank);
                    l.repair(blank);
                }
            }
        }
        self.cols = cols;
        self.rows = rows;
        self.dirty.resize(rows, 3);
        self.reset_tabs();
        self.top = 0;
        self.bot = rows - 1;
        self.x = self.x.min(cols - 1);
        self.y = self.y.min(rows - 1);
        self.view = 0;
        self.pend = false;
        self.invalidate();
    }

    fn put_run(&mut self, run: &[u8]) {
        let mut i = 0;
        while i < run.len() {
            if self.pend || self.x >= self.cols {
                self.put_char(run[i] as u32);
                i += 1;
                continue;
            }
            let n = (self.cols - self.x).min(run.len() - i);
            let (x, y) = (self.x, self.y);
            self.unlink_wide(y, x);
            self.unlink_wide(y, x + n - 1);
            let (fg, bg, attr) = (self.fg, self.bg, self.attr);
            self.line_mut(y).erase_clusters(x, x + n);
            for (cell, &b) in self.line_mut(y).cells[x..x + n].iter_mut().zip(&run[i..i + n]) {
                *cell = Cell { cp: b as u32, fg, bg, attr };
            }
            self.mark(y);
            self.last = run[i + n - 1] as u32;
            self.x += n;
            if self.x >= self.cols {
                self.x = self.cols - 1;
                self.pend = true;
            }
            i += n;
        }
    }

}
