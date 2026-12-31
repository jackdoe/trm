use crate::vt::{self, Modes, Span, Term};

pub const SHIFT: u64 = 1 << 17;
pub const CTRL: u64 = 1 << 18;
pub const ALT: u64 = 1 << 19;
pub const CMD: u64 = 1 << 20;

pub const DOWN: u8 = 0;
pub const DRAG: u8 = 1;
pub const UP: u8 = 2;
pub const MOVE: u8 = 3;
pub const WHEEL_UP: i64 = 64;
pub const WHEEL_DOWN: i64 = 65;

pub enum Act {
    Write(Vec<u8>),
    SelectAll,
    Copy,
    Paste,
    Font(f64),
    ResetFont,
    Gamma(f64),
    Phosphor,
    NewWindow,
    Quit,
    Eat,
    Pass,
}

fn mod_code(m: u64) -> u32 {
    1 + (m & SHIFT != 0) as u32 + 2 * (m & ALT != 0) as u32 + 4 * (m & CTRL != 0) as u32
}

fn write(s: String) -> Act {
    Act::Write(s.into_bytes())
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Event {
    Press,
    Repeat,
    Release,
}

fn command(ch: u32, shifted: u32, mods: u64, event: Event) -> Act {
    if event == Event::Release || mods & (ALT | CTRL) != 0 { return Act::Eat }
    let c = if mods & SHIFT != 0 { shifted } else { ch };
    let Some(c) = char::from_u32(c) else { return Act::Eat };
    match c.to_ascii_lowercase() {
        '+' | '=' => Act::Font(1.0),
        _ if mods & SHIFT != 0 => Act::Eat,
        '-' => Act::Font(-1.0),
        ']' => Act::Gamma(-0.05),
        '[' => Act::Gamma(0.05),
        _ if event == Event::Repeat => Act::Eat,
        'a' => Act::SelectAll,
        'c' => Act::Copy,
        'v' => Act::Paste,
        '0' => Act::ResetFont,
        'p' => Act::Phosphor,
        'n' => Act::NewWindow,
        'w' | 'q' => Act::Quit,
        _ => Act::Eat,
    }
}

pub fn key(ch: u32, shifted: u32, mods: u64, event: Event, m: &Modes, erase: u8) -> Act {
    use vt::Keyboard;
    if mods & CMD != 0 { return command(ch, shifted, mods, event) }
    let release = event == Event::Release;
    let extended = m.keys.enabled(Keyboard::DISAMBIGUATE);
    let kind = if m.keys.enabled(Keyboard::EVENTS) {
        match event { Event::Press => "", Event::Repeat => ":2", Event::Release => ":3" }
    } else if release {
        return Act::Eat
    } else {
        ""
    };
    let code = mod_code(mods);
    let modified = code != 1 || !kind.is_empty();
    let function = |number: u32, last: char, app: bool| {
        if modified {
            write(format!("\x1b[{number};{code}{kind}{last}"))
        } else if last == '~' {
            write(format!("\x1b[{number}~"))
        } else {
            write(format!("\x1b{}{last}", if app && !extended { 'O' } else { '[' }))
        }
    };
    match ch {
        0xf700..=0xf703 => function(1, ['A', 'B', 'D', 'C'][(ch - 0xf700) as usize], m.ckm),
        0xf729 => function(1, 'H', m.ckm),
        0xf72b => function(1, 'F', m.ckm),
        0xf706 if extended => function(13, '~', false),
        0xf704..=0xf707 => function(1, ['P', 'Q', 'R', 'S'][(ch - 0xf704) as usize], true),
        0xf708..=0xf70f => function([15, 17, 18, 19, 20, 21, 23, 24][(ch - 0xf708) as usize], '~', false),
        0xf727 => function(2, '~', false),
        0xf728 => function(3, '~', false),
        0xf72c => function(5, '~', false),
        0xf72d => function(6, '~', false),
        0xf710..=0xf8ff => Act::Eat,
        9 | 13 | 127 if release => Act::Eat,
        _ if extended && (ch == 27 || (code > 1 && matches!(ch, 9 | 13 | 127)) || mods & (ALT | CTRL) != 0) => {
            if ch == 0 { return Act::Eat }
            let mut s = format!("\x1b[{ch}");
            if m.keys.enabled(Keyboard::ALTERNATES) && mods & SHIFT != 0 && shifted != ch && shifted >= 32 && shifted != 127 {
                s.push_str(&format!(":{shifted}"));
            }
            if modified { s.push_str(&format!(";{code}{kind}")) }
            s.push('u');
            write(s)
        }
        _ if release => Act::Eat,
        0x0d => Act::Write(if mods & ALT != 0 { b"\x1b\r".into() } else { b"\r".into() }),
        0x09 if mods & SHIFT != 0 => Act::Write(b"\x1b[Z".into()),
        0x09 => Act::Write(b"\t".into()),
        0x7f if mods & ALT != 0 => Act::Write(vec![0x1b, erase]),
        0x7f if mods & CTRL != 0 => Act::Write(b"\x08".into()),
        0x7f => Act::Write(vec![erase]),
        0x1b if mods & ALT != 0 => Act::Write(b"\x1b\x1b".into()),
        0x1b => Act::Write(b"\x1b".into()),
        _ if mods & CTRL != 0 => {
            let b = match u8::try_from(ch).unwrap_or(0) {
                b' ' | b'@' | b'2' => 0,
                c @ (b'a'..=b'z' | b'A'..=b'Z' | b'[' | b'\\' | b']' | b'^' | b'_') => c & 0x1f,
                b'/' => 0x1f,
                b'?' => 0x7f,
                _ => return Act::Eat,
            };
            Act::Write(if mods & ALT != 0 { vec![0x1b, b] } else { vec![b] })
        }
        _ if mods & ALT != 0 && ch >= 0x20 => {
            let mut buf = vec![0x1b];
            vt::encode_utf8(shifted, &mut buf);
            Act::Write(buf)
        }
        _ => Act::Pass,
    }
}

pub fn clean_paste(raw: &[u8], bracketed: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(raw.len() + 12);
    if bracketed { out.extend(b"\x1b[200~") }
    let mut i = 0;
    while i < raw.len() {
        let c = raw[i];
        i += 1;
        match c {
            b'\r' if raw.get(i) == Some(&b'\n') => {}
            b'\n' => out.push(b'\r'),
            0x7f => {}
            0..=0x1f if c != b'\t' && c != b'\r' => {}
            0xc2 if matches!(raw.get(i), Some(0x80..=0x9f)) => i += 1,
            _ => out.push(c),
        }
    }
    if bracketed { out.extend(b"\x1b[201~") }
    out
}

fn shell_quote(s: &str) -> String {
    if !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-./+:@%=,".contains(&b)) {
        return s.into();
    }
    let mut q = String::with_capacity(s.len() + 2);
    q.push('\'');
    for c in s.chars() {
        if c == '\'' { q.push_str("'\\''") } else { q.push(c) }
    }
    q.push('\'');
    q
}

pub fn drop_paths<I: IntoIterator<Item = String>>(paths: I, bracketed: bool) -> Vec<u8> {
    let joined: String = paths
        .into_iter()
        .map(|p| {
            let clean: String = p.chars().filter(|c| !c.is_control()).collect();
            shell_quote(&clean)
        })
        .collect::<Vec<_>>()
        .join(" ");
    clean_paste(format!("{joined} ").as_bytes(), bracketed)
}

pub fn mouse_report(btn: i64, kind: u8, mods: u64, gx: usize, gy: usize, m: &Modes) -> Option<Vec<u8>> {
    if !m.reporting() { return None }
    let mut b = btn;
    if mods & SHIFT != 0 { b += 4 }
    if mods & ALT != 0 { b += 8 }
    if mods & CTRL != 0 { b += 16 }
    if kind == DRAG || kind == MOVE {
        if m.mouse < 1002 || (kind == MOVE && m.mouse != 1003) { return None }
        b += 32;
    }
    let fin = if kind == UP { 'm' } else { 'M' };
    Some(format!("\x1b[<{};{};{}{}", b, gx + 1, gy + 1, fin).into_bytes())
}

#[derive(Default)]
pub struct Sel {
    pub on: Span,
    pub dragging: bool,
    anchor: (u64, usize),
    mode: u8,
}

fn word_char(cp: u32) -> bool {
    cp > 127 || (cp as u8 as char).is_ascii_alphanumeric() || b"_-./~+@$%".contains(&(cp as u8))
}

impl Sel {
    pub fn begin(&mut self, t: &Term, l: u64, c: usize, clicks: i64) {
        self.mode = (clicks.clamp(1, 3) - 1) as u8;
        self.anchor = (l, c);
        self.dragging = true;
        self.update(t, l, c);
    }

    pub fn drag(&mut self, t: &Term, l: u64, c: usize) {
        if self.dragging { self.update(t, l, c) }
    }

    pub fn finish(&mut self, l: u64, c: usize) {
        if !self.dragging { return }
        self.dragging = false;
        if self.mode == 0 && self.on == Some(((l, c), (l, c))) { self.on = None }
    }

    fn update(&mut self, t: &Term, l: u64, c: usize) {
        let (mut lo, mut hi) = if (l, c) < self.anchor { ((l, c), self.anchor) } else { (self.anchor, (l, c)) };
        if self.mode == 2 {
            lo.1 = 0;
            hi.1 = t.cols - 1;
        } else if self.mode == 1 {
            if let Some(line) = t.line_at(lo.0) {
                while lo.1 > 0 && lo.1 <= line.cells.len() && word_char(line.cells[lo.1 - 1].cp) { lo.1 -= 1 }
            }
            if let Some(line) = t.line_at(hi.0) {
                while hi.1 + 1 < line.cells.len() && word_char(line.cells[hi.1 + 1].cp) { hi.1 += 1 }
            }
        }
        self.on = Some((lo, hi));
    }

    pub fn text(&self, t: &Term) -> Option<Vec<u8>> {
        let ((al, ac), (bl, bc)) = self.on?;
        let mut out = Vec::new();
        for id in al..=bl {
            let Some(line) = t.line_at(id) else { break };
            if line.cells.is_empty() {
                if id != bl { out.push(b'\n') }
                continue;
            }
            let x0 = if id == al { ac.min(line.cells.len() - 1) } else { 0 };
            let x1 = if id == bl { bc.min(line.cells.len() - 1) } else { line.cells.len() - 1 };
            let mut keep = out.len();
            let x0 = if line.cells[x0].attr & vt::TAIL != 0 { x0.saturating_sub(1) } else { x0 };
            for (i, c) in line.cells[x0..=x1].iter().enumerate() {
                if c.attr & vt::TAIL != 0 { continue }
                let cp = if c.cp == 0 { b' ' as u32 } else { c.cp };
                if let Some(text) = line.cluster(x0 + i) {
                    out.extend(text.as_bytes());
                } else {
                    vt::encode_utf8(cp, &mut out);
                }
                if cp != b' ' as u32 || (line.wrapped && c.cp != 0 && id != bl) { keep = out.len() }
            }
            out.truncate(keep);
            if id != bl && !line.wrapped { out.push(b'\n') }
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests;
