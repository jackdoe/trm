use super::*;

const OSC_MAX: usize = 1_500_000;

fn b64_decode(s: &[u8]) -> Option<Vec<u8>> {
    fn v(b: u8) -> Option<u32> {
        match b {
            b'A'..=b'Z' => Some((b - b'A') as u32),
            b'a'..=b'z' => Some((b - b'a' + 26) as u32),
            b'0'..=b'9' => Some((b - b'0' + 52) as u32),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let body = s.strip_suffix(b"==").or_else(|| s.strip_suffix(b"=")).unwrap_or(s);
    if body.len() % 4 == 1 || (body.len() != s.len() && !s.len().is_multiple_of(4)) { return None }
    let s = body;
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let mut acc = 0u32;
    let mut bits = 0u32;
    for &b in s {
        acc = acc << 6 | v(b)?;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    (acc & ((1 << bits) - 1) == 0 && std::str::from_utf8(&out).is_ok() && !out.contains(&0)).then_some(out)
}

impl Keyboard {
    fn update(&mut self, op: u8, value: u32, mode: u32) {
        let flags = value as u8 & (Self::DISAMBIGUATE | Self::EVENTS | Self::ALTERNATES);
        match op {
            b'>' => {
                if self.stack.len() == 16 { self.stack.remove(0); }
                self.stack.push(self.flags);
                self.flags = flags;
            }
            b'<' => {
                let i = self.stack.len().checked_sub(value.max(1) as usize);
                self.flags = i.map_or(0, |i| self.stack[i]);
                self.stack.truncate(i.unwrap_or(0));
            }
            b'=' => match mode {
                1 => self.flags = flags,
                2 => self.flags |= flags,
                3 => self.flags &= !flags,
                _ => {}
            },
            _ => {}
        }
    }
}

impl Term {
    fn palette(&self, idx: u32) -> u32 {
        match idx {
            0..=15 => PALETTE[idx as usize],
            16..=231 => {
                let c = idx - 16;
                let f = |v: u32| if v > 0 { v * 40 + 55 } else { 0 };
                f(c / 36) << 16 | f(c / 6 % 6) << 8 | f(c % 6)
            }
            232..=255 => {
                let v = (idx - 232) * 10 + 8;
                v << 16 | v << 8 | v
            }
            _ => self.def_fg,
        }
    }

    fn param(&self, i: usize, def: u32) -> u32 {
        if i >= self.param_count() || self.params[i] == 0 { def } else { self.params[i] }
    }

    fn param_count(&self) -> usize {
        self.np + (self.seen || self.np > 0) as usize
    }

    fn colon_run(&self, i: usize) -> usize {
        (i + 1..16).take_while(|&j| self.colon >> j & 1 != 0).count()
    }

    fn sgr_color(&self, count: usize, i: usize) -> (usize, Option<u32>) {
        let run = self.colon_run(i);
        if i + 1 >= count { return (1, None) }
        match self.params[i + 1] {
            5 => (3, (i + 2 < count).then(|| self.palette(self.params[i + 2]))),
            2 => {
                let base = if run >= 5 { i + 3 } else { i + 2 };
                let rgb = (base + 2 < count).then(|| {
                    (self.params[base] & 255) << 16 | (self.params[base + 1] & 255) << 8 | (self.params[base + 2] & 255)
                });
                (base + 3 - i, rgb)
            }
            _ => (2, None),
        }
    }

    fn sgr(&mut self) {
        let count = self.param_count();
        if count == 0 { self.sgr_reset(); return }
        let mut i = 0;
        while i < count {
            match self.params[i] {
                0 => self.sgr_reset(),
                1 => self.attr |= BOLD,
                2 => self.attr |= FAINT,
                4 => {
                    let run = self.colon_run(i);
                    if run > 0 && self.params[i + 1] == 0 { self.attr &= !UNDER } else { self.attr |= UNDER }
                    i += run;
                }
                7 => self.attr |= REV,
                9 => self.attr |= STRIKE,
                21 => self.attr |= UNDER,
                22 => self.attr &= !(BOLD | FAINT),
                24 => self.attr &= !UNDER,
                27 => self.attr &= !REV,
                29 => self.attr &= !STRIKE,
                38 => { let (adv, c) = self.sgr_color(count, i); if let Some(c) = c { self.fg = c } i += adv - 1 }
                39 => self.fg = self.def_fg,
                48 => { let (adv, c) = self.sgr_color(count, i); if let Some(c) = c { self.bg = c } i += adv - 1 }
                49 => self.bg = self.def_bg,
                p @ 30..=37 => self.fg = self.palette(p - 30),
                p @ 40..=47 => self.bg = self.palette(p - 40),
                p @ 90..=97 => self.fg = self.palette(p - 82),
                p @ 100..=107 => self.bg = self.palette(p - 92),
                _ => {}
            }
            i += 1;
        }
    }

    fn mode_value(&self, m: u32) -> Option<bool> {
        Some(match m {
            1 => self.modes.ckm,
            6 => self.modes.origin,
            7 => self.modes.awm,
            25 => self.modes.tcem,
            47 | 1047 | 1049 => self.alt != 0,
            1000 | 1002 | 1003 => self.modes.mouse == m,
            1004 => self.modes.focus,
            1006 => self.modes.sgr_mouse,
            1007 => self.modes.alt_scroll,
            2004 => self.modes.paste,
            2026 => self.modes.sync,
            _ => return None,
        })
    }

    fn dec_mode(&mut self, m: u32, set: bool) {
        match m {
            1 => self.modes.ckm = set,
            6 => {
                self.modes.origin = set;
                self.move_to(if set { self.top as i64 } else { 0 }, 0);
            }
            7 => self.modes.awm = set,
            25 => self.modes.tcem = set,
            47 | 1047 => self.use_alt(set),
            1048 => if set { self.save_cursor() } else { self.restore_cursor() },
            1049 => {
                if set && self.alt == 0 { self.save_cursor(); self.use_alt(true) } else if !set && self.alt == 1 { self.use_alt(false); self.restore_cursor() }
            }
            1000 | 1002 | 1003 => {
                if set { self.modes.mouse = m } else if self.modes.mouse == m { self.modes.mouse = 0 }
            }
            1004 => self.modes.focus = set,
            1006 => self.modes.sgr_mouse = set,
            1007 => self.modes.alt_scroll = set,
            2004 => self.modes.paste = set,
            2026 => self.modes.sync = set,
            _ => {}
        }
    }

    fn csi(&mut self, fin: u8) {
        let n = self.param(0, 1) as usize;
        let ni = n as i64;
        match (self.privc, self.inter, fin) {
            (b'?', 0, b'u') => {
                self.out.extend(format!("\x1b[?{}u", self.modes.keys.flags).bytes());
                return;
            }
            (op @ (b'>' | b'<' | b'='), 0, b'u') => {
                self.modes.keys.update(op, self.param(0, 0), self.param(1, 1));
                return;
            }
            (0 | b'?', b'$', b'p') => {
                let m = self.param(0, 0);
                let (prefix, state) = if self.privc == b'?' {
                    ("?", self.mode_value(m))
                } else {
                    ("", None)
                };
                let v = match state { Some(true) => 1, Some(false) => 2, None => 0 };
                self.out.extend(format!("\x1b[{prefix}{m};{v}$y").bytes());
                return;
            }
            (0, b' ', b'q') => {
                self.modes.cursor = match n {
                    1 | 2 | 7 => Cursor::Block,
                    3 | 4 => Cursor::Underline,
                    5 | 6 => Cursor::Bar,
                    _ => return,
                };
                return;
            }
            (0, 0, _) | (0, b'!', b'p') | (b'?', 0, b'h' | b'l' | b'n') | (b'>', 0, b'c') => {}
            _ => return,
        }
        let origin = if self.modes.origin { self.top as i64 } else { 0 };
        match fin {
            b'@' | b'P' => {
                let (x, y, blank) = (self.x, self.y, self.blank());
                let n = n.min(self.cols - x);
                self.line_mut(y).shift(x, n, fin == b'@', blank);
                self.mark(y);
            }
            b'A' | b'F' => {
                let lim = if self.y >= self.top { self.top } else { 0 };
                self.y = self.y.saturating_sub(n).max(lim);
                if fin == b'F' { self.x = 0 }
                self.pend = false;
            }
            b'B' | b'e' | b'E' => {
                let lim = if self.y <= self.bot { self.bot } else { self.rows - 1 };
                self.y = (self.y + n).min(lim);
                if fin == b'E' { self.x = 0 }
                self.pend = false;
            }
            b'C' | b'a' => { self.x = (self.x + n).min(self.cols - 1); self.pend = false }
            b'D' => { self.x = self.x.saturating_sub(n); self.pend = false }
            b'G' | b'`' => self.move_to(self.y as i64, ni - 1),
            b'H' | b'f' => self.move_to(origin + ni - 1, self.param(1, 1) as i64 - 1),
            b'I' => self.tab_forward(n),
            b'J' => match self.param(0, 0) {
                0 => {
                    self.clear_cells(self.y, self.x, self.cols);
                    for y in self.y + 1..self.rows { self.clear_cells(y, 0, self.cols) }
                }
                1 => {
                    for y in 0..self.y { self.clear_cells(y, 0, self.cols) }
                    self.clear_cells(self.y, 0, self.x + 1);
                }
                2 => for y in 0..self.rows { self.clear_cells(y, 0, self.cols) },
                3 => {
                    self.sb_base += self.sb.len() as u64;
                    self.sb.clear();
                    self.view = 0;
                    self.invalidate();
                }
                _ => {}
            },
            b'K' => match self.param(0, 0) {
                0 => self.clear_cells(self.y, self.x, self.cols),
                1 => self.clear_cells(self.y, 0, self.x + 1),
                2 => self.clear_cells(self.y, 0, self.cols),
                _ => {}
            },
            b'L' => if (self.top..=self.bot).contains(&self.y) { self.scroll_down(self.y, self.bot, n) },
            b'M' => if (self.top..=self.bot).contains(&self.y) { self.scroll_up(self.y, self.bot, n, false) },
            b'S' => self.scroll_up(self.top, self.bot, n, true),
            b'T' => self.scroll_down(self.top, self.bot, n),
            b'X' => self.clear_cells(self.y, self.x, self.x + n),
            b'Z' => self.tab_back(n),
            b'b' => {
                if self.last != 0 {
                    for _ in 0..n.min(self.cols * self.rows) { self.put_char(self.last) }
                }
            }
            b'c' => {
                if self.privc == b'>' { self.out.extend(b"\x1b[>0;0;0c") }
                else if self.privc == 0 && self.param(0, 0) == 0 { self.out.extend(b"\x1b[?6c") }
            }
            b'd' => self.move_to(origin + ni - 1, self.x as i64),
            b'g' => {
                if self.param(0, 0) == 3 { self.tabs.fill(false) } else { self.tabs[self.x] = false }
            }
            b'h' | b'l' => {
                if self.privc == b'?' {
                    for i in 0..self.param_count() { self.dec_mode(self.params[i], fin == b'h') }
                }
            }
            b'm' => if self.privc == 0 { self.sgr() },
            b'n' => match self.param(0, 0) {
                5 => self.out.extend(b"\x1b[0n"),
                6 => {
                    let r = self.y.saturating_sub(origin as usize) + 1;
                    let prefix = if self.privc == b'?' { "?" } else { "" };
                    self.out.extend(format!("\x1b[{prefix}{r};{}R", self.x + 1).bytes());
                }
                _ => {}
            },
            b'p' => {
                if self.inter == b'!' {
                    self.modes.tcem = true;
                    self.modes.origin = false;
                    self.modes.awm = true;
                    self.modes.ckm = false;
                    self.top = 0;
                    self.bot = self.rows - 1;
                    self.sgr_reset();
                    self.g0 = false;
                    self.g1 = false;
                    self.cs = 0;
                    self.saved = [Saved::default(); 2];
                }
            }
            b'r' => {
                if self.privc == 0 {
                    let top = (self.param(0, 1) as usize).saturating_sub(1);
                    let bot = (self.param(1, self.rows as u32) as usize - 1).min(self.rows - 1);
                    if top < bot {
                        self.top = top;
                        self.bot = bot;
                        self.move_to(if self.modes.origin { top as i64 } else { 0 }, 0);
                    }
                }
            }
            b't' if n == 18 => self.out.extend(format!("\x1b[8;{};{}t", self.rows, self.cols).bytes()),
            b's' => self.save_cursor(),
            b'u' => self.restore_cursor(),
            _ => {}
        }
    }

    fn osc_dispatch(&mut self) {
        let osc = std::mem::take(&mut self.osc);
        if osc.len() >= OSC_MAX { return }
        let mut it = osc.splitn(2, |&b| b == b';');
        let num = it.next().unwrap_or(&[]);
        if !num.iter().all(|b| b.is_ascii_digit()) { return }
        let cmd: u32 = std::str::from_utf8(num).ok().and_then(|s| s.parse().ok()).unwrap_or(u32::MAX);
        match (cmd, it.next()) {
            (10..=12, Some(payload)) => {
                for (id, query) in (cmd..=12).zip(payload.split(|&b| b == b';')) {
                    if query != b"?" { continue }
                    let color = if id == 11 { self.def_bg } else { self.def_fg };
                    let component = |n: u32| ((color >> n) & 255) * 257;
                    self.out.extend(format!("\x1b]{id};rgb:{:04x}/{:04x}/{:04x}\x1b\\",
                        component(16), component(8), component(0)).bytes());
                }
            }
            (52, Some(payload)) => {
                let mut p = payload.splitn(2, |&b| b == b';');
                let (target, data) = (p.next().unwrap_or(&[]), p.next().unwrap_or(&[]));
                if !matches!(target, b"c" | b"") { return }
                if self.clip.is_none() && !data.is_empty() && data != b"?" {
                    if let Some(text) = b64_decode(data) { self.clip = Some(text) }
                }
            }
            _ => {}
        }
    }

    fn esc(&mut self, b: u8) {
        self.st = St::Ground;
        match b {
            b'[' => {
                self.params = [0; 16];
                self.np = 0;
                self.seen = false;
                self.colon = 0;
                self.privc = 0;
                self.inter = 0;
                self.st = St::Csi;
            }
            b']' => { self.osc.clear(); self.esc_str = false; self.st = St::Osc }
            b'P' | b'X' | b'^' | b'_' => { self.esc_str = false; self.st = St::Str }
            b'(' | b')' | b'#' => self.st = St::EscInt(b),
            b'7' => self.save_cursor(),
            b'8' => self.restore_cursor(),
            b'D' => self.linefeed(),
            b'E' => { self.x = 0; self.linefeed() }
            b'H' => self.tabs[self.x] = true,
            b'M' => self.reverse_index(),
            b'c' => self.reset_all(),
            0x1b => self.st = St::Esc,
            _ => {}
        }
    }

    fn step(&mut self, b: u8) {
        match self.st {
            St::Ground => {
                if self.uneed > 0 {
                    match self.utf8_push(b) {
                        Ok(Some(cp)) => self.put_char(cp),
                        Ok(None) => {}
                        Err(()) => {
                            self.put_char(0xfffd);
                            if !(0x80..0xc0).contains(&b) { self.step(b) }
                        }
                    }
                    return;
                }
                match b {
                    0x1b => self.st = St::Esc,
                    0..=0x1f | 0x7f => self.ctrl(b),
                    0x20..=0x7e => self.put_char(b as u32),
                    _ => match self.utf8_push(b) {
                        Ok(Some(cp)) => self.put_char(cp),
                        Ok(None) => {}
                        Err(()) => self.put_char(0xfffd),
                    },
                }
            }
            St::Esc => self.esc(b),
            St::EscInt(i) => {
                match i {
                    b'(' => self.g0 = b == b'0',
                    b')' => self.g1 = b == b'0',
                    _ => {}
                }
                self.st = St::Ground;
            }
            St::Csi | St::CsiInt => {
                match b {
                    0x1b => { self.st = St::Esc; return }
                    0x18 | 0x1a => { self.st = St::Ground; return }
                    0..=0x1f => { self.ctrl(b); return }
                    _ => {}
                }
                if self.st == St::Csi {
                    match b {
                        b'0'..=b'9' => {
                            self.params[self.np] = (self.params[self.np] * 10 + (b - b'0') as u32).min(65535);
                            self.seen = true;
                            return;
                        }
                        b';' | b':' => {
                            if self.np < 15 {
                                self.np += 1;
                                if b == b':' { self.colon |= 1 << self.np }
                            }
                            self.seen = true;
                            return;
                        }
                        b'<'..=b'?' => {
                            if !self.seen && self.np == 0 { self.privc = b }
                            return;
                        }
                        _ => {}
                    }
                }
                match b {
                    0x20..=0x2f => { self.inter = b; self.st = St::CsiInt }
                    0x40..=0x7e => { self.st = St::Ground; self.csi(b) }
                    _ => {}
                }
            }
            St::Osc => {
                if self.esc_str {
                    self.esc_str = false;
                    self.st = St::Ground;
                    if b == b'\\' { self.osc_dispatch() } else { self.st = St::Esc; self.step(b) }
                    return;
                }
                match b {
                    7 => { self.st = St::Ground; self.osc_dispatch() }
                    0x1b => self.esc_str = true,
                    0x18 | 0x1a => self.st = St::Ground,
                    _ => if self.osc.len() < OSC_MAX { self.osc.push(b) },
                }
            }
            St::Str => {
                if self.esc_str {
                    self.esc_str = b == 0x1b;
                    if !self.esc_str { self.st = St::Ground }
                    return;
                }
                match b {
                    0x1b => self.esc_str = true,
                    7 | 0x18 | 0x1a => self.st = St::Ground,
                    _ => {}
                }
            }
        }
    }

    fn utf8_push(&mut self, b: u8) -> Result<Option<u32>, ()> {
        if self.uneed == 0 {
            match b {
                0..=0x7f => return Ok(Some(b as u32)),
                0xc0..=0xdf => { self.ucp = (b & 0x1f) as u32; self.uneed = 1 }
                0xe0..=0xef => { self.ucp = (b & 0x0f) as u32; self.uneed = 2 }
                0xf0..=0xf7 => { self.ucp = (b & 0x07) as u32; self.uneed = 3 }
                _ => return Err(()),
            }
            self.uhave = 0;
            return Ok(None);
        }
        if b & 0xc0 != 0x80 { self.uneed = 0; return Err(()) }
        self.ucp = self.ucp << 6 | (b & 0x3f) as u32;
        self.uhave += 1;
        if self.uhave < self.uneed { return Ok(None) }
        let (cp, n) = (self.ucp, self.uneed);
        self.uneed = 0;
        let bad = (n == 1 && cp < 0x80) || (n == 2 && cp < 0x800) || (n == 3 && cp < 0x10000)
            || (0xd800..=0xdfff).contains(&cp) || cp > 0x10ffff;
        Ok(Some(if bad { 0xfffd } else { cp }))
    }

    pub fn feed(&mut self, buf: &[u8]) {
        let cursor = |t: &Self| t.modes.tcem.then_some((t.x, t.y, t.modes.cursor));
        let before = cursor(self);
        let mut i = 0;
        while i < buf.len() {
            let b = buf[i];
            if (0x20..0x7f).contains(&b) && self.st == St::Ground && self.uneed == 0
                && !if self.cs == 1 { self.g1 } else { self.g0 }
            {
                let end = buf[i..]
                    .iter()
                    .position(|&c| !(0x20..0x7f).contains(&c))
                    .map_or(buf.len(), |p| i + p);
                self.put_run(&buf[i..end]);
                i = end;
            } else {
                self.step(b);
                i += 1;
            }
        }

        let after = cursor(self);
        if before != after {
            for (_, y, _) in [before, after].into_iter().flatten() { self.mark(y) }
        }
    }
}
