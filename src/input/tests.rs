use super::*;

fn press(ch: u16, mods: u64, m: &Modes, erase: u8) -> Act {
    super::key(ch as u32, ch as u32, mods, Event::Press, m, erase)
}

fn bytes(a: Act) -> Vec<u8> {
    match a {
        Act::Write(b) => b,
        _ => panic!("expected write"),
    }
}

#[test]
fn paste_hygiene() {
    assert_eq!(clean_paste(b"ab\x1b[201~cd", false), b"ab[201~cd");
    assert_eq!(clean_paste(b"a\xc2\x9b0;1mb", false), b"a0;1mb");
    assert_eq!(clean_paste(b"a\r\nb\nc\td", false), b"a\rb\rc\td");
    assert_eq!(clean_paste(b"x", true), b"\x1b[200~x\x1b[201~");
    assert_eq!(clean_paste(b"\xc2\xa9", false), b"\xc2\xa9");
}

#[test]
fn quoting() {
    assert_eq!(shell_quote("/usr/bin/cc"), "/usr/bin/cc");
    assert_eq!(shell_quote("/tmp/my file.txt"), "'/tmp/my file.txt'");
    assert_eq!(shell_quote("/a/it's"), "'/a/it'\\''s'");
}

#[test]
fn command_shortcuts() {
    let m = Modes::default();
    let cmd = |c: char| press(c as u16, CMD, &m, 127);
    assert!(matches!(cmd('a'), Act::SelectAll));
    assert!(matches!(cmd('c'), Act::Copy));
    assert!(matches!(cmd('V'), Act::Paste));
    assert!(matches!(cmd('n'), Act::NewWindow));
    assert!(matches!(cmd('p'), Act::Phosphor));
    assert!(matches!(cmd('w'), Act::Quit));
    assert!(matches!(cmd('q'), Act::Quit));
    assert!(matches!(cmd('='), Act::Font(1.0)));
    assert!(matches!(cmd('+'), Act::Font(1.0)));
    assert!(matches!(cmd('-'), Act::Font(-1.0)));
    assert!(matches!(cmd('0'), Act::ResetFont));
    assert!(matches!(cmd(']'), Act::Gamma(-0.05)));
    assert!(matches!(cmd('['), Act::Gamma(0.05)));
    assert!(matches!(cmd('ű'), Act::Eat));
    assert!(matches!(key(61, 43, CMD | SHIFT, Event::Press, &m, 127), Act::Font(1.0)));
    assert!(matches!(key(61, 43, CMD | SHIFT, Event::Repeat, &m, 127), Act::Font(1.0)));
}

#[test]
fn command_stays_local_with_extended_keys() {
    let mut t = Term::new(80, 24, 10, 0xffffff, 0);
    t.feed(b"\x1b[>7u");
    let send = |c: char, mods, event| key(c as u32, c as u32, mods, event, &t.modes, 127);
    assert!(matches!(send('c', CMD, Event::Press), Act::Copy));
    assert!(matches!(send('v', CMD, Event::Press), Act::Paste));
    for c in "acvwnqp0".chars() {
        assert!(matches!(send(c, CMD, Event::Repeat), Act::Eat));
        assert!(matches!(send(c, CMD, Event::Release), Act::Eat));
    }
    for mods in [CMD | SHIFT, CMD | ALT, CMD | CTRL] {
        assert!(matches!(send('v', mods, Event::Press), Act::Eat));
    }
    assert_eq!(bytes(send('c', CTRL, Event::Press)), b"\x1b[99;5u");
    assert_eq!(bytes(send('c', CTRL | SHIFT, Event::Press)), b"\x1b[99;6u");
    assert_eq!(bytes(send('v', CTRL | SHIFT, Event::Press)), b"\x1b[118;6u");
    assert_eq!(bytes(send('p', ALT, Event::Press)), b"\x1b[112;3u");
}

#[test]
fn option_is_meta_and_control_reaches_the_shell() {
    let m = Modes::default();
    for c in b"cvnqp=[]-" {
        assert_eq!(bytes(press(*c as u16, ALT, &m, 127)), [0x1b, *c]);
    }
    assert_eq!(bytes(press(b'c' as u16, CTRL, &m, 127)), b"\x03");
    assert_eq!(bytes(press(b'v' as u16, CTRL | SHIFT, &m, 127)), b"\x16");
}

#[test]
fn select_all_respects_the_active_screen() {
    let mut t = Term::new(6, 3, 2, 0xffffff, 0);
    let all = |t: &Term| Sel { on: t.contents(), ..Sel::default() }.text(t);
    assert!(all(&t).is_none());
    t.feed(b"lost\r\none\r\ntwo\r\nthree\r\nfour\r\n");
    t.view = 1;
    assert_eq!(all(&t).unwrap(), b"one\ntwo\nthree\nfour");
    t.feed(b"\x1b[?1049h\x1b[Hcodex");
    assert_eq!(all(&t).unwrap(), b"codex");
    t.feed(b"\x1b[?1049l");
    assert_eq!(all(&t).unwrap(), b"one\ntwo\nthree\nfour");
}

#[test]
fn drop_security() {
    assert_eq!(drop_paths(["/bin/ls".into()], false), b"/bin/ls ");
    assert_eq!(drop_paths(["/t/$(reboot);x".into()], false), b"'/t/$(reboot);x' ");
    let evil = drop_paths(["a\nrm -rf ~".into()], false);
    assert!(!evil.contains(&b'\n') && !evil.contains(&b'\r'));
    assert_eq!(evil, "'arm -rf ~' ".as_bytes());
    assert_eq!(drop_paths(["/a".into()], true), b"\x1b[200~/a \x1b[201~");
}

#[test]
fn selection_text() {
    let mut t = Term::new(10, 3, 10, 0xffffff, 0);
    t.feed(b"hello \r\nworld");
    let mut s = Sel::default();
    s.begin(&t, t.line_id(0), 0, 1);
    s.drag(&t, t.line_id(1), 4);
    s.finish(t.line_id(1), 4);
    assert_eq!(s.text(&t).unwrap(), b"hello\nworld");
    let mut s = Sel::default();
    s.begin(&t, t.line_id(1), 2, 2);
    assert_eq!(s.text(&t).unwrap(), b"world");
}

#[test]
fn extended_keys() {
    let mut t = Term::new(80, 24, 10, 0xffffff, 0);
    t.feed(b"\x1b[>7u");
    for (c, shifted, mods, event, expected) in [
        (13,13,SHIFT, Event::Press, "\x1b[13;2u"),
        (13,13,0, Event::Press, "\r"),
        (9,25,SHIFT, Event::Press, "\x1b[9;2u"),
        (27,27,0, Event::Press, "\x1b[27u"),
        (99,99,CTRL, Event::Press, "\x1b[99;5u"),
        (97,65,CTRL|SHIFT, Event::Press, "\x1b[97:65;6u"),
        (0xf700,0xf700,0, Event::Repeat, "\x1b[1;1:2A"),
        (0xf702,0xf702,CTRL, Event::Release, "\x1b[1;5:3D"),
        (127,127,ALT, Event::Press, "\x1b[127;3u"),
    ] {
        let Act::Write(got) = key(c, shifted, mods, event, &t.modes, 127) else { panic!() };
        assert_eq!(got, expected.as_bytes());
    }
    assert!(matches!(key(13, 13, SHIFT, Event::Release, &t.modes, 127), Act::Eat));
    assert!(matches!(key(97, 65, SHIFT, Event::Press, &t.modes, 127), Act::Pass));
    assert!(!matches!(key(0x171, 0x171, ALT, Event::Press, &t.modes, 127), Act::Quit));
}

#[test]
fn mouse_tracking() {
    let mut t = Term::new(80, 24, 10, 0xffffff, 0);
    t.feed(b"\x1b[?1003;1006h");
    assert_eq!(mouse_report(3, MOVE, 0, 0, 6, &t.modes).unwrap(), b"\x1b[<35;1;7M");
    assert_eq!(mouse_report(0, UP, CTRL, 1, 2, &t.modes).unwrap(), b"\x1b[<16;2;3m");
    t.feed(b"\x1b[?1002h");
    assert!(mouse_report(3, MOVE, 0, 0, 6, &t.modes).is_none());
    assert_eq!(mouse_report(0, DRAG, 0, 0, 1, &t.modes).unwrap(), b"\x1b[<32;1;2M");
}

#[test]
fn cluster_selection() {
    let mut t = Term::new(40, 4, 10, 0xffffff, 0);
    let text = "e\u{301} 界 🇳🇱 👩🏽‍💻";
    for byte in text.as_bytes() { t.feed(&[*byte]) }
    assert_eq!(t.x, 10);
    let mut sel = Sel::default();
    sel.begin(&t, 0, 0, 3);
    assert_eq!(sel.text(&t).unwrap(), text.as_bytes());
    t.feed(b"\r\x1b[P");
    assert_eq!(sel.text(&t).unwrap(), " 界 🇳🇱 👩🏽‍💻".as_bytes());
    t.feed(b"\x1b[K");
    assert!(sel.text(&t).unwrap().is_empty());
}
