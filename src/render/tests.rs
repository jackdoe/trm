use super::*;

#[test]
fn bench_full_frame() {
    let mut atlas = Atlas::new(26.0);
    let mut t = Term::new(200, 60, 100, 0xd4d4d4, 0x0e0e12);
    for _ in 0..60 {
        t.feed("│⠋⠙ hello ╭──────╮ wörld ✻ ▓▒░ 0123456789 ║═╗ ─┼─ │\r\n".as_bytes());
    }
    let (w, h) = (200 * atlas.cw + 20, 60 * atlas.ch + 20);
    let mut px = vec![0u32; w * h];
    let palette = Palette::new(0.45, 0);
    let n = 200u32;
    let start = std::time::Instant::now();
    for _ in 0..n {
        t.invalidate();
        let mut fb = Fb { px: &mut px, w, h, stride: w, ox: 10, oy: 10 };
        frame(&mut t, &mut atlas, &mut fb, &None, true, &palette, 0);
    }
    println!("full frame: {:?}", start.elapsed() / n);
}

fn draw(t: &mut Term, atlas: &mut Atlas, px: &mut [u32], surface: usize, p: &Palette, sel: &Span, focus: bool) {
    let w = t.cols * atlas.cw + 11;
    let h = t.rows * atlas.ch + 13;
    let mut fb = Fb { px, w, h, stride: w + 3, ox: 4, oy: 4 };
    frame(t, atlas, &mut fb, sel, focus, p, surface);
}

#[test]
fn incremental_render_matches_full() {
    let stream = concat!(
        "\x1b[?2004h\x1b[?1h\x1b[?25l\x1b[1A\n\x1b[1;35m>>> \x1b[0mabc\x1b[?25h",
        "\x1b[?25l\x1b[7D\x1b[K\x1b[1;35m>>> \x1b[0mab\x1b[?25h",
        "\x1b[?1049h\x1b[2J\x1b[1;1H╭────╮\x1b[2;1H│⠷›界│\x1b[3;1H╰────╯",
        "\x1b[2;4H\x1b[K\x1b[5 q\x1b[1;1H\x1b[4 q\x1b[?1049l",
        "\x1b[?2026h\x1b[?25l\x1b[38;2;125;200;30m✓\x1b[0m\x1b[?25h\x1b[?2026l",
        "\r\n2\r\n3\r\n4\r\n5\r\n6\r\n7\r\n8\x1b[2;3H\x1b[1L\x1b[2P",
    );
    for chunk in [1, 2, 3, 5, 16, 64, stream.len()] {
        let mut t = Term::new(14, 6, 100, 0xffffff, 0);
        let mut atlas = Atlas::new(13.0);
        let size = (t.cols * atlas.cw + 14) * (t.rows * atlas.ch + 13);
        let mut bufs = [vec![0; size], vec![0; size]];
        let mut full = vec![0; size];
        let mut surface = 0;
        let mut reference = Term::new(t.cols, t.rows, 100, t.def_fg, t.def_bg);
        let p = Palette::new(0.45, COLOR);
        for (i, part) in stream.as_bytes().chunks(chunk).enumerate() {
            t.feed(part);
            reference.feed(part);
            if t.changed() {
                draw(&mut t, &mut atlas, &mut bufs[surface], surface, &p, &None, true);
                surface ^= 1;
            }
            reference.invalidate();
            draw(&mut reference, &mut atlas, &mut full, 0, &p, &None, true);
            let diff = full.iter().zip(&bufs[surface ^ 1]).position(|(a,b)| a != b);
            assert_eq!(diff, None, "chunk size {chunk} step {i}");
        }
        t.view = t.sb.len();
        t.invalidate();
        let sel = Some(((t.line_id(0), 0), (t.line_id(2), 8)));
        draw(&mut t, &mut atlas, &mut bufs[surface], surface, &p, &sel, false);
        t.view = 0;
        t.invalidate();
        draw(&mut t, &mut atlas, &mut bufs[surface ^ 1], surface ^ 1, &p, &None, true);
        assert!(full == bufs[surface ^ 1]);
    }
}

#[test]
fn idle_and_incremental_damage() {
    let mut t = Term::new(80, 24, 10, 0xffffff, 0);
    let take = |t: &mut Term, i| (0..t.rows).filter(|&y| t.take_row(y, i)).collect::<Vec<_>>();
    assert_eq!(take(&mut t, 0).len(), 24);
    assert!(!t.changed());
    t.feed(b"\x1b[?2026h\x1b[?25l\x1b[39m\x1b[49m\x1b[0m\x1b[1;1H\x1b[?25h\x1b[?2026l");
    assert!(!t.changed());
    t.feed(b"hello");
    assert_eq!(take(&mut t, 1).len(), 24);
    t.feed(b"!");
    assert_eq!(take(&mut t, 0), [0]);
    t.feed(b"\x1b[4;1H");
    assert_eq!(take(&mut t, 1), [0, 3]);
    t.feed(b"\x1b[?25l");
    assert_eq!(take(&mut t, 0), [0, 3]);
    t.feed(b"\x1b[5;1Habc");
    assert_eq!(take(&mut t, 1), [3, 4]);
    assert!(!t.changed());
}

#[test]
fn bench_edit() {
    let mut t = Term::new(200, 60, 100, 0xffffff, 0);
    let mut atlas = Atlas::new(26.0);
    let p = Palette::new(0.45, 0);
    let size = (t.cols * atlas.cw + 14) * (t.rows * atlas.ch + 13);
    let mut bufs = [vec![0; size], vec![0; size]];
    let start = std::time::Instant::now();
    for i in 0..10000 {
        t.feed(b"\x1b[?2026h\x1b[?25l\x1b[57;3Hhello world\x1b[?25h\x1b[?2026l");
        draw(&mut t, &mut atlas, &mut bufs[i % 2], i % 2, &p, &None, true);
    }
    println!("single line: {:?}", start.elapsed() / 10000);
}

#[test]
fn clipped_and_cached_colors() {
    let mut t = Term::new(4, 2, 0, 0xffffff, 0);
    let mut atlas = Atlas::new(26.0);
    let (w, h) = (4 * atlas.cw - 1, 2 * atlas.ch - 1);
    let mut px = vec![0; (w + 1) * h];
    let mut fb = Fb { px: &mut px, w, h, stride: w+1, ox: 0, oy: 0 };
    let p = Palette::new(0.45, COLOR);
    for color in [0xcc0033u32, 0x11aaff, 0xcc0033] {
        t.feed(format!("\x1b[?25l\x1b[H\x1b[38;2;{};{};{}m████\r\n████",color >> 16, color >> 8 & 255, color & 255).as_bytes());
        frame(&mut t, &mut atlas, &mut fb, &None, true, &p, 0);
        for row in fb.px.chunks_exact(w+1) {
            assert!(row[..w].iter().all(|&pixel| pixel == color | 0xff000000));
            assert_eq!(row[w], 0);
        }
    }
}
