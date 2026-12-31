use super::*;
use std::process::Command;
use std::time::{Duration, Instant};

fn row(t: &Term, y: usize) -> String {
    let mut s = String::new();
    for c in &t.line(y).cells {
        if c.attr & vt::TAIL != 0 { continue }
        s.push(char::from_u32(if c.cp == 0 { '.' as u32 } else { c.cp }).unwrap_or('?'));
    }
    s.trim_end_matches('.').to_string()
}

#[test]
fn icon_truncate() {
    assert_eq!(icon8("trm"), "trm");
    assert_eq!(icon8("12345678"), "12345678");
    assert_eq!(icon8("superpowers"), "superpo~");
    assert_eq!(icon8("customer-match"), "custome~");
    assert_eq!(icon8("~"), "~");
}

#[test]
fn tilde_abbrev() {
    let h = std::env::var("HOME").unwrap();
    assert_eq!(tilde(&h), "~");
    assert_eq!(tilde(&format!("{}/work", h)), "~/work");
    assert_eq!(tilde(&format!("{}work", h)), format!("{}work", h));
    assert_eq!(tilde("/tmp"), "/tmp");
}

struct Session {
    pty: Pty,
    t: Term,
}

impl Session {
    fn new(mut cmd: Command) -> Self {
        cmd.env("TERM", "xterm-256color").env("LANG", "en_US.UTF-8");
        Self {
            pty: Pty::spawn(cmd, COLS, ROWS).unwrap(),
            t: Term::new(COLS, ROWS, 100, FG, BG),
        }
    }

    fn pump(&mut self, done: impl Fn(&Term) -> bool) -> bool {
        let start = Instant::now();
        let mut buf = [0; 65536];
        while start.elapsed() < Duration::from_secs(8) {
            match self.pty.read(&mut buf) {
                Ok(0) => return false,
                Ok(n) => {
                    self.t.feed(&buf[..n]);
                    self.pty.write(&self.t.out);
                    self.t.out.clear();
                    if done(&self.t) { return true }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(5)),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) if e.raw_os_error() == Some(5) => return false,
                Err(e) => panic!("PTY read failed: {e}"),
            }
        }
        panic!("PTY timeout")
    }

    fn until(&mut self, done: impl Fn(&Term) -> bool) {
        if self.pump(done) { return }
        panic!("unexpected screen at {},{}\n{}", self.t.x, self.t.y,
            (0..self.t.rows).map(|y| row(&self.t, y)).collect::<Vec<_>>().join("\n"))
    }

    fn key(&mut self, ch: u32, mods: u64) {
        let Act::Write(b) = input::key(ch, ch, mods, input::Event::Press, &self.t.modes, self.pty.erase()) else { panic!() };
        self.pty.write(&b);
    }
}

fn python(exe: &str, arg: &str) -> Option<Session> {
    if !std::path::Path::new(exe).exists() { return None }
    let mut command = Command::new(exe);
    command.env_clear().env("HOME", std::env::var("HOME").unwrap()).arg(arg);
    let mut session = Session::new(command);
    session.until(|t| row(t, t.y).contains(">>> ") || row(t, t.y).contains("In [1]: "));
    Some(session)
}

fn backspace(mut session: Session, prompt: &str) {
    session.pty.write(b"print('x\\n' * 40)\r");
    session.until(|t| t.y == t.rows - 1 && row(t, t.y) == prompt);
    session.pty.write(b"abc");
    session.until(|t| row(t, t.y).ends_with("abc"));
    session.key(127, 0);
    session.until(|t| row(t, t.y) == format!("{prompt}ab") && t.x == prompt.len() + 2);
}

#[test]
fn python_backspace_e2e() {
    for exe in ["/opt/homebrew/bin/python3", "/usr/bin/python3"] {
        if let Some(session) = python(exe, "-q") { backspace(session, ">>> ") }
    }
}

#[test]
fn ipython_backspace_e2e() {
    if let Some(session) = python("/opt/homebrew/bin/ipython", "--no-banner") { backspace(session, "In [2]: ") }
}

#[test]
fn python_wrapped_backspace_e2e() {
    let Some(mut session) = python("/opt/homebrew/bin/python3", "-q") else { return };
    session.pty.write(&[b'a'; 110]);
    let line = |t: &Term| (0..=t.y).map(|y| row(t, y)).collect::<String>().replace('\\', "");
    session.until(|t| line(t).ends_with(&"a".repeat(110)));
    for _ in 0..20 { session.key(127, 0); }
    session.until(|t| line(t).ends_with(&format!(">>> {}", "a".repeat(90))) && t.x == 94);
}

#[test]
fn python_backspace_stty_erase_e2e() {
    if !std::path::Path::new("/opt/homebrew/bin/python3").exists() { return }
    let mut command = Command::new("/bin/sh");
    command.env_clear().args(["-c", "/bin/stty erase '^H'; exec /opt/homebrew/bin/python3 -q"]);
    let mut session = Session::new(command);
    session.until(|t| row(t, t.y) == ">>> ");
    assert_eq!(session.pty.erase(), 8);
    backspace(session, ">>> ");
}

#[test]
#[ignore = "requires an installed Codex CLI"]
fn codex_offline() {
    let dir = std::env::temp_dir().join(format!("trm-codex-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let dir = dir.canonicalize().unwrap();
    let home = dir.join(".codex");
    std::fs::create_dir(&home).unwrap();
    std::fs::write(home.join("config.toml"), format!(r#"
model_provider = "offline"
model = "local"
check_for_update_on_startup = false
[model_providers.offline]
name = "Offline"
base_url = "http://127.0.0.1:1/v1"
wire_api = "responses"
[projects."{}"]
trust_level = "trusted"
[analytics]
enabled = false
"#, dir.display())).unwrap();
    for inline in [false, true] {
        let mut cmd = Command::new("codex");
        cmd.env_clear().env("PATH", std::env::var_os("PATH").unwrap())
            .env("HOME", &dir).env("CODEX_HOME", &home).env("COLORTERM", "truecolor")
            .current_dir(&dir).arg("--no-daemon");
        if inline { cmd.arg("--no-alt-screen"); }
        let mut session = Session::new(cmd);
        session.until(|t| row(t, t.y).contains("Ask Codex"));
        assert_eq!(session.t.alt, usize::from(!inline));
        assert!(session.t.modes.paste && session.t.modes.keys.enabled(vt::Keyboard::DISAMBIGUATE));
        session.pty.write(b"hello");
        session.until(|t| row(t, t.y).contains("hello"));
        session.key(13, input::SHIFT);
        session.until(|t| t.y > 0 && row(t, t.y - 1).contains("hello") && t.x == 2);
        session.pty.write(&input::clean_paste(b"world", session.t.modes.paste));
        session.until(|t| row(t, t.y).contains("world"));
        session.t.resize(80, 24);
        session.pty.resize(80, 24, 12, 24);
        session.until(|t| t.y > 0 && t.y < 23 && row(t, t.y).contains("world") && row(t, t.y - 1).contains("hello"));
        session.key(127, 0);
        session.until(|t| row(t, t.y).trim_end().ends_with("worl"));
        session.key('c' as u32, input::CTRL);
        session.until(|t| row(t, t.y).contains("Ask Codex"));
        session.key('c' as u32, input::CTRL);
        session.until(|t| !t.modes.paste && !t.modes.keys.enabled(vt::Keyboard::DISAMBIGUATE) && t.alt == 0);
        session.pump(|_| false);
    }
    std::fs::remove_dir_all(dir).unwrap();
}
