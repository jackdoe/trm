use super::*;

fn dump(t: &Term) -> String {
    let mut s = String::new();
    for y in 0..t.rows {
        let mut row = String::new();
        let mut keep = 0;
        for c in &t.line(y).cells {
            if c.attr & TAIL != 0 { continue }
            if c.cp == 0 { row.push('.') } else {
                row.push(char::from_u32(c.cp).unwrap());
                keep = row.len();
            }
        }
        row.truncate(keep);
        s.push_str(&row);
        if y < t.rows - 1 { s.push('\n') }
    }
    s + &format!("@{},{}", t.y, t.x)
}

fn run(cols: usize, rows: usize, input: &str) -> Term {
    let mut t = Term::new(cols, rows, 100, 0xffffff, 0);
    t.feed(input.as_bytes());
    t
}

#[test]
fn golden() {
    for (cols, rows, input, want) in [
        (10, 3, "hello", "hello\n\n@0,5"),
        (10, 3, "ab\r\ncd", "ab\ncd\n@1,2"),
        (10, 3, "0123456789X", "0123456789\nX\n@1,1"),
        (10, 3, "0123456789", "0123456789\n\n@0,9"),
        (10, 3, "\x1b[2;2HX", "\n.X\n@1,2"),
        (10, 3, "junk\x1b[2J\x1b[2;2HX", "\n.X\n@1,2"),
        (10, 3, "abcdef\x1b[1;3H\x1b[K", "ab\n\n@0,2"),
        (10, 4, "\x1b[2;3r\x1b[3;1Ha\nb", "\na\n.b\n@2,2"),
        (10, 3, "A\x1b[?1049hZAP\x1b[?1049l", "A\n\n@0,1"),
        (10, 3, "abcd\r\x1b[2@\x1b[2P", "abcd\n\n@0,0"),
        (10, 4, "a\r\nb\r\nc\x1b[2;1H\x1b[1L", "a\n\nb\nc@1,0"),
        (8, 3, "漢X", "漢X\n\n@0,3"),
        (4, 3, "abc漢", "abc\n漢\n@1,2"),
        (10, 3, "\u{1b}(0qx\u{1b}(B", "─│\n\n@0,2"),
        (10, 3, "a\x1b[3b", "aaaa\n\n@0,4"),
    ] {
        assert_eq!(dump(&run(cols, rows, input)), want, "input {:?}", input);
    }
    let mut t = Term::new(10, 3, 100, 0xffffff, 0);
    t.feed(b"\xc3(z");
    assert_eq!(dump(&t), "\u{fffd}(z\n\n@0,3");
}

#[test]
fn pyrepl_backspace() {
    let session: &[&[u8]] = &[
        b"\x1b[?2004h\x1b[?1h\x1b=\x1b[?25l\x1b[1A\n\x1b[1;35m>>> \x1b[0m\x1b[4D\x1b[?12l\x1b[?25h\x1b[4C",
        b"\x1b[?25l\x1b[4D\x1b[1;35m>>> \x1b[0ma\x1b[5D\x1b[?12l\x1b[?25h\x1b[5C",
        b"\x1b[?25l\x1b[5D\x1b[1;35m>>> \x1b[0mab\x1b[6D\x1b[?12l\x1b[?25h\x1b[6C",
        b"\x1b[?25l\x1b[6D\x1b[1;35m>>> \x1b[0mabc\x1b[7D\x1b[?12l\x1b[?25h\x1b[7C",
        b"\x1b[?25l\x1b[7D\x1b[K\x1b[1;35m>>> \x1b[0mab\x1b[6D\x1b[?12l\x1b[?25h\x1b[6C",
    ];
    let mut whole = Term::new(100, 30, 100, 0xffffff, 0);
    let mut split = Term::new(100, 30, 100, 0xffffff, 0);
    for chunk in session {
        whole.feed(chunk);
        for b in chunk.iter() { split.feed(&[*b]) }
    }
    for t in [&whole, &split] {
        assert_eq!(dump(t).lines().nth(1).unwrap(), ">>> ab");
        assert_eq!((t.y, t.x), (1, 6));
    }
}

#[test]
fn responses() {
    for (input, want) in [
        ("\x1b[c", "\x1b[?6c"),
        ("\x1b[>c", "\x1b[>0;0;0c"),
        ("\x1b[5n", "\x1b[0n"),
        ("\x1b[5;7H\x1b[6n", "\x1b[5;7R"),
        ("\x1b[?2026$p", "\x1b[?2026;2$y"),
        ("\x1b[?2026h\x1b[?2026$p", "\x1b[?2026;1$y"),
        ("\x1b[?999$p", "\x1b[?999;0$y"),
    ] {
        let t = run(80, 24, input);
        assert_eq!(String::from_utf8_lossy(&t.out), want, "input {:?}", input);
    }
}

#[test]
fn osc52_clipboard() {
    let t = run(10, 2, "\x1b]52;c;aGVsbG8=\x07");
    assert_eq!(t.clip.as_deref(), Some(&b"hello"[..]));
    let t = run(10, 2, "\x1b]52;c;aGVsbG8=\x07\x1b]52;c;aGk=\x07");
    assert_eq!(t.clip.as_deref(), Some(&b"hello"[..]));

    let t = run(10, 2, "\x1b]52;c;?\x07");
    assert_eq!(t.clip, None);
    assert_eq!(t.out, b"");

    let t = run(10, 2, "\x1b]52;;aGk=\x07");
    assert_eq!(t.clip.as_deref(), Some(&b"hi"[..]));

    let t = run(10, 2, "\x1b]52;c;!!notbase64!!\x07");
    assert_eq!(t.clip, None);

    let t = run(10, 2, "\x1b]52;c;\x07");
    assert_eq!(t.clip, None);
}

#[test]
fn colors_scrollback_title() {
    let t = run(10, 2, "\x1b[31mA\x1b[48;2;1;2;3mB\x1b[38;5;255mC\x1b[38:2::10:20:30mD");
    let row = &t.line(0).cells;
    assert_eq!(row[0].fg, 0xcd3131);
    assert_eq!(row[1].bg, 0x010203);
    assert_eq!(row[2].fg, 0xeeeeee);
    assert_eq!(row[3].fg, 0x0a141e);

    let t = run(10, 2, "a\r\nb\r\nc");
    assert_eq!(t.sb.len(), 1);
    assert_eq!(t.sb[0].cells[0].cp, b'a' as u32);

    let t = run(10, 2, &format!("\x1b]2;{}界\x07ok", "a".repeat(254)));
    assert_eq!(dump(&t), "ok\n@0,2");
}

#[test]
fn bench_feed() {
    let mut t = Term::new(120, 40, 1000, 0xffffff, 0);
    let line = "the quick brown fox jumps over the lazy dog 0123456789 !@#$%^&*() ~fin\r\n".repeat(1000);
    let n = 200;
    let start = std::time::Instant::now();
    for _ in 0..n { t.feed(line.as_bytes()) }
    let mbs = (line.len() * n) as f64 / start.elapsed().as_secs_f64() / 1e6;
    println!("feed: {:.0} MB/s", mbs);
}

#[test]
fn fuzz_smoke() {
    let mut state = 0x9e3779b97f4a7c15u64;
    let mut rng = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for _ in 0..2000 {
        let n = 512 + (rng() % 2048) as usize;
        let buf: Vec<u8> = (0..n).map(|_| (rng() >> 8) as u8).collect();
        let mut t = Term::new((rng() % 120 + 2) as usize, (rng() % 60 + 2) as usize, 50, 0xffffff, 0);
        t.feed(b"\x1b[");
        t.feed(&buf);
        t.resize((rng() % 120 + 2) as usize, (rng() % 60 + 2) as usize);
        t.feed(&buf[..n / 2]);
    }
}

#[test]
fn codex_probes() {
    let probe = b"\x1b[?2004h\x1b[>4;0m\x1b[>7u\x1b[?1004h\x1b[?u\x1b[8$p\x1b[?1007$p\x1b[c\x1b[6n\x1b]10;?\x1b\\\x1b]11;?\x1b\\";
    for n in 1..=probe.len() {
        let mut t = run(80, 24, "hello");
        for chunk in probe.chunks(n) { t.feed(chunk) }
        assert_eq!(t.out, b"\x1b[?7u\x1b[8;0$y\x1b[?1007;1$y\x1b[?6c\x1b[1;6R\x1b]10;rgb:ffff/ffff/ffff\x1b\\\x1b]11;rgb:0000/0000/0000\x1b\\");
        assert!(t.modes.paste && t.modes.focus);
        assert_eq!(t.x, 5);
    }
}

#[test]
fn scoped_keyboard() {
    let mut t = run(80, 24, "\x1b[>7u\x1b[?1049h\x1b[?u\x1b[>1u\x1b[=2;2u\x1b[?u\x1b[=1;3u\x1b[?u\x1b[<u\x1b[?u\x1b[?1049l\x1b[?u\x1b[<1u\x1b[?u");
    assert_eq!(t.out, b"\x1b[?0u\x1b[?3u\x1b[?2u\x1b[?0u\x1b[?7u\x1b[?0u");
    for _ in 0..100 { t.feed(b"\x1b[>31u") }
    assert_eq!(t.modes.keys.flags, 7);
    assert_eq!(t.modes.keys.stack.len(), 16);
    t.feed(b"\x1b[<65535u");
    assert_eq!(t.modes.keys.flags, 0);
}

#[test]
fn region_and_reports() {
    let t = run(80, 24, "\x1b[5;10r\x1b[?6h\x1b[3;4H\x1b[8G\x1b[6n\x1b[?1007l\x1b[?1007$p\x1b[18t");
    assert_eq!((t.y,t.x), (6,7));
    assert_eq!(t.out, b"\x1b[3;8R\x1b[?1007;2$y\x1b[8;24;80t");
    let t = run(10, 4, "first\x1b[65535Elast\x1b[65535F");
    assert_eq!(dump(&t), "first\n\n\nlast@0,0");
}

#[test]
fn trim_and_restore_rows() {
    let mut t = run(10, 4, "a\r\nb\r\nc\r\nd");
    t.resize(10, 2);
    assert_eq!(dump(&t), "c\nd@1,1");
    assert_eq!(t.sb.len(), 2);
    t.feed(b"\x1b[?1049h");
    t.resize(10, 4);
    t.feed(b"\x1b[?1049l");
    assert_eq!(dump(&t), "a\nb\nc\nd@3,1");
    assert!(t.sb.is_empty());
}

#[test]
fn wide_edits() {
    for seq in ["\x1b[K", "\x1b[1K", "\x1b[2P", "\x1b[1@", "\x1b[X", "a", "🎉"] {
        for x in 1..=10 {
            let mut t = run(10, 2, &format!("字😀a字界b\x1b[{x}G{seq}"));
            for cols in (2..=10).rev() {
                t.resize(cols, 2);
                for line in &t.screens[t.alt] {
                    for (i,c) in line.cells.iter().enumerate() {
                        assert_eq!(c.attr & WIDE != 0, line.cells.get(i+1).is_some_and(|c| c.attr & TAIL != 0), "{seq:?} {x} {cols}");
                        assert!(i > 0 || c.attr & TAIL == 0);
                    }
                }
            }
        }
    }
}

#[test]
fn reject_bad_clipboard_requests() {
    for body in ["c;Z", "c;Zg=", "c;Zg===", "c;Zh==", "c;AA==", "c;/w==", "p;aGk=", "c;?"] {
        let t = run(10, 2, &format!("\x1b]52;{body}\x07"));
        assert!(t.clip.is_none() && t.out.is_empty(), "{body}");
    }
    let mut t = run(10, 2, "\x1b]52;c;");
    t.feed(&vec![b'Y'; 1_500_001]);
    t.feed(b"\x07ok");
    assert!(t.clip.is_none());
    assert_eq!(dump(&t), "ok\n@0,2");
}

#[test]
fn fragmented_transcript() {
    let parts: &[&[u8]] = &[
        b"\x1b[?1049h", b"\x1b[?1049l", b"\x1b[?6h", b"\x1b[?6l", b"\x1b[3;9r", b"\x1b[12;9H",
        b"\x1b[3X", b"\x1b[2P", b"\x1b[2@", b"\x1b[64S", b"\x1b[9T", b"\x1b[K", b"\x1b[2J",
        b"\x1b[?7l", b"\x1b[?7h", b"\x1b[2b", b"\x1b[38:2::10:20:30m", b"\x1b[0m", b"\r\n",
        b"\x1b[999999999999999999;1H", b"\x1b[6n", b"\x1b[?u", b"\x1b]11;?\x1b\\", b"\x1b[?2026$p",
        b"\x1b7", b"\x1b8", b"\x1b[>7u", b"\x1b[<u", b"alpha beta ", "界👩🏽‍💻e\u{301}".as_bytes(),
    ];
    let mut a = run(40, 12, "");
    let mut b = run(40, 12, "");
    let mut seed = 1342u32;
    for i in 0..8192 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let seq = parts[seed as usize % parts.len()];
        a.feed(seq);
        for byte in seq { b.feed(&[*byte]) }
        if i % 31 == 0 {
            assert_eq!(dump(&a), dump(&b));
            assert_eq!(a.out, b.out);
            for t in [&mut a, &mut b] {
                assert!(t.x < t.cols && t.y < t.rows);
                assert!(t.view <= t.sb.len() && t.sb.len() <= t.sb_cap);
                assert!(t.screens.iter().flatten().all(|l| l.cells.len() == t.cols));
                t.resize(2 + seed as usize % 80, 2 + i % 17);
                t.out.clear();
            }
        }
    }
}
