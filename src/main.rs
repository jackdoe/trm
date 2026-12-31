#[macro_use]
mod ffi;
mod fallback;
mod pty;
#[forbid(unsafe_code)]
mod settings;
mod surface;
mod view;
#[cfg(test)]
mod tests;
#[forbid(unsafe_code)]
mod font;
#[forbid(unsafe_code)]
mod input;
#[forbid(unsafe_code)]
mod render;
#[forbid(unsafe_code)]
mod vt;

use ffi::*;
use input::Act;
use render::{Atlas, Palette};
use pty::Pty;
use std::cell::RefCell;
use settings::Settings;
use surface::Surfaces;
use std::ffi::{c_char, c_void, CStr, CString};
use std::mem::transmute;
use std::ptr::{null, null_mut};
use vt::Term;

const COLS: usize = 100;
const ROWS: usize = 30;
const SCROLLBACK: usize = 10000;
const FG: u32 = 0xffffff;
const BG: u32 = 0x000000;

pub fn sel(s: &str) -> SEL {
    let c = CString::new(s).unwrap();
    unsafe { sel_registerName(c.as_ptr()) }
}

fn cls(s: &str) -> Id {
    let c = CString::new(s).unwrap();
    unsafe { objc_getClass(c.as_ptr()) }
}

fn nsstr(s: &str) -> Id {
    let c = CString::new(s.replace('\0', "")).unwrap();
    unsafe { msg![Id: cls("NSString"), "stringWithUTF8String:", *const c_char: c.as_ptr()] }
}

struct App {
    t: Term,
    atlas: Atlas,
    surfaces: Surfaces,
    palette: Palette,
    win: Id,
    layer: Id,
    view: Id,
    scale: usize,
    settings: Settings,
    pty: Pty,
    fdref: *mut c_void,
    frame_scheduled: bool,
    sync_since: f64,
    clip_timer: Id,
    sel: input::Sel,
    drag_pt: CGPoint,
    autoscroll: bool,
    last_motion: Option<(usize, usize)>,
    scroll_acc: f64,
    focused: bool,
    view_w: f64,
    view_h: f64,
    cwd: String,
    cmd: String,
}

impl App {
    fn cell(&self, p: CGPoint) -> (usize, usize) {
        let pad = self.atlas.pad();
        let scale = self.scale as f64;
        let x = ((p.x * scale) as usize).saturating_sub(pad) / self.atlas.cw;
        let y = ((p.y * scale) as usize).saturating_sub(pad) / self.atlas.ch;
        (x.min(self.t.cols - 1), y.min(self.t.rows - 1))
    }
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> R {
    APP.with_borrow_mut(|state| f(state.as_mut().expect("window initialized")))
}

fn pty_write(buf: &[u8]) {
    with_app(|a| {
        a.pty.write(buf);
        if a.pty.queued() { unsafe { CFFileDescriptorEnableCallBacks(a.fdref, FD_WRITE_CB) } }
    })
}

fn send(buf: &[u8]) {
    with_app(|a| {
        if a.t.view != 0 {
            a.t.view = 0;
            a.t.invalidate();
            a.schedule_frame();
        }
    });
    pty_write(buf);
}

fn timer(delay: f64, interval: f64, cb: extern "C" fn(Id, Id)) -> Id {
    unsafe {
        let t = CFRunLoopTimerCreate(null(), CFAbsoluteTimeGetCurrent() + delay, interval, 0, 0, cb, null_mut());
        CFRunLoopAddTimer(CFRunLoopGetMain(), t, kCFRunLoopCommonModes);
        CFRelease(t);
        t
    }
}

extern "C" fn frame_cb(_: Id, _: Id) {
    with_app(|a| {
        a.frame_scheduled = false;
        if a.t.modes.sync {
            let now = unsafe { CFAbsoluteTimeGetCurrent() };
            if a.sync_since == 0.0 { a.sync_since = now }
            if now - a.sync_since < 0.15 {
                a.schedule_frame();
                return;
            }
        }
        a.sync_since = 0.0;
        a.present();
    })
}

impl App {
    fn schedule_frame(&mut self) {
        if self.frame_scheduled || !self.t.changed() { return }
        self.frame_scheduled = true;
        timer(0.008, 0.0, frame_cb);
    }

    fn present(&mut self) {
        if !self.t.changed() { return }
        let pad = self.atlas.pad();
        let presented = self.surfaces.present(self.layer, pad, |fb, surface| {
            render::frame(&mut self.t, &mut self.atlas, fb, &self.sel.on, self.focused, &self.palette, surface)
        });
        if !presented { self.schedule_frame() }
    }

    fn relayout(&mut self) {
        let fbw = ((self.view_w * self.scale as f64) as usize).max(self.atlas.cw * 2);
        let fbh = ((self.view_h * self.scale as f64) as usize).max(self.atlas.ch * 2);
        if !self.surfaces.resize(fbw, fbh) { return }
        let pad = self.atlas.pad();
        let (cw, ch) = (self.atlas.cw, self.atlas.ch);
        self.t.resize(fbw.saturating_sub(2 * pad) / cw, fbh.saturating_sub(2 * pad) / ch);
        self.pty.resize(self.t.cols, self.t.rows, cw, ch);
        self.sel = input::Sel::default();
        self.t.invalidate();
        self.present();
    }

    fn set_font(&mut self, pt: f64) {
        let pt = Settings::font_size(pt);
        if pt == self.settings.font_pt { return }
        self.settings.font_pt = pt;
        self.atlas = Atlas::new(pt * self.scale as f64);
        self.relayout();
        self.settings.save();
    }

    fn recolor(&mut self, gamma: f64, phosphor: usize) {
        self.settings.gamma = Settings::brightness(gamma);
        self.settings.phosphor = phosphor;
        self.palette = Palette::new(self.settings.gamma as f32, phosphor);
        self.t.invalidate();
        self.schedule_frame();
        self.settings.save();
    }
}

fn pasteboard_set(text: &[u8]) {
    unsafe {
        let pb: Id = msg![Id: cls("NSPasteboard"), "generalPasteboard"];
        let _: i64 = msg![i64: pb, "clearContents"];
        let s = nsstr(&String::from_utf8_lossy(text));
        let _: bool = msg![bool: pb, "setString:forType:", Id: s, Id: NSPasteboardTypeString];
    }
}

fn copy_selection() {
    let (text, win, title) = with_app(|a| {
        let selection = a.sel.text(&a.t);
        let pending = a.t.clip.take();
        a.clip_timer = null_mut();
        (selection.or(pending), a.win, tilde(&a.cwd))
    });
    if let Some(text) = text {
        pasteboard_set(&text);
        unsafe { msg![(): win, "setTitle:", Id: nsstr(&title)] }
    }
}

fn paste() {
    let payload = unsafe {
        let pb: Id = msg![Id: cls("NSPasteboard"), "generalPasteboard"];
        let s: Id = msg![Id: pb, "stringForType:", Id: NSPasteboardTypeString];
        if s.is_null() { return }
        let u: *const c_char = msg![*const c_char: s, "UTF8String"];
        if u.is_null() { return }
        let raw = CStr::from_ptr(u).to_bytes();
        if raw.len() > pty::QUEUE_LIMIT - 12 { return }
        input::clean_paste(raw, with_app(|a| a.t.modes.paste))
    };
    send(&payload);
}

extern "C" fn pty_cb(fdref: Id, flags: u64, _: Id) {
    let (prompt, tracking) = with_app(|a| {
        let motion = |t: &Term| t.modes.mouse == 1003 && t.modes.sgr_mouse;
        let was_tracking = motion(&a.t);
        if flags & FD_WRITE_CB != 0 { a.pty.flush() }
        let mut prompt = None;
        if flags & FD_READ_CB != 0 {
            let mut buf = [0u8; 65536];
            let start = std::time::Instant::now();
            let before = a.t.clip.is_some();
            loop {
                match a.pty.read(&mut buf) {
                    Ok(0) => std::process::exit(0),
                    Ok(n) => {
                        a.t.feed(&buf[..n]);
                        if !a.t.out.is_empty() {
                            a.pty.write(&a.t.out);
                            a.t.out.clear();
                        }
                        if start.elapsed().as_millis() >= 4 { break }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                    Err(_) => std::process::exit(0),
                }
            }
            if a.t.changed() && a.sel.on.is_some() && !a.sel.dragging {
                a.sel.on = None;
                a.t.invalidate();
            }
            if !before && a.t.clip.is_some() { prompt = Some(a.win) }
            a.schedule_frame();
        }
        let write = if a.pty.queued() { FD_WRITE_CB } else { 0 };
        unsafe { CFFileDescriptorEnableCallBacks(fdref, FD_READ_CB | write) }
        let tracking = motion(&a.t);
        if tracking != was_tracking { a.last_motion = None }
        (prompt, (tracking != was_tracking).then_some((a.win, tracking)))
    });
    if let Some((win, enabled)) = tracking {
        unsafe { msg![(): win, "setAcceptsMouseMovedEvents:", bool: enabled] }
    }
    if let Some(win) = prompt {
        unsafe { msg![(): win, "setTitle:", Id: nsstr("Clipboard request — ⌘C to accept")] }
        with_app(|a| a.clip_timer = timer(10.0, 0.0, expire_clip));
    }
}

extern "C" fn expire_clip(timer: Id, _: Id) {
    let Some((win, title)) = with_app(|a| {
        if a.clip_timer != timer { return None }
        a.clip_timer = null_mut();
        a.t.clip = None;
        Some((a.win, tilde(&a.cwd)))
    }) else { return };
    unsafe { msg![(): win, "setTitle:", Id: nsstr(&title)] }
}

fn quit() {
    if let Some(cmd) = with_app(|a| a.pty.command()) {
        let keep = unsafe {
            let alert: Id = msg![Id: msg![Id: cls("NSAlert"), "alloc"], "init"];
            msg![(): alert, "setMessageText:", Id: nsstr(&format!("{} is still running", cmd))];
            msg![(): alert, "setInformativeText:", Id: nsstr("Quitting will end it.")];
            let _: Id = msg![Id: alert, "addButtonWithTitle:", Id: nsstr("Cancel")];
            let _: Id = msg![Id: alert, "addButtonWithTitle:", Id: nsstr("Quit")];
            let resp: i64 = msg![i64: alert, "runModal"];
            msg![(): alert, "release"];
            resp == 1000
        };
        if keep { return }
    }
    std::process::exit(0);
}

fn tilde(p: &str) -> String {
    match std::env::var("HOME") {
        Ok(h) if p == h => "~".into(),
        Ok(h) if p.starts_with(&h) && p.as_bytes().get(h.len()) == Some(&b'/') => format!("~{}", &p[h.len()..]),
        _ => p.into(),
    }
}

unsafe fn icon_attrs(pt: f64, dim: bool) -> Id {
    let font: Id = msg![Id: cls("NSFont"), "monospacedSystemFontOfSize:weight:", f64: pt, f64: 0.4];
    let (r, g, b) = render::PHOSPHORS[with_app(|a| a.settings.phosphor.min(render::COLOR - 1))];
    let l = if dim { 0.6 } else { 1.0 };
    let color: Id = msg![Id: cls("NSColor"), "colorWithSRGBRed:green:blue:alpha:",
        f64: r as f64 * l / 255.0, f64: g as f64 * l / 255.0, f64: b as f64 * l / 255.0, f64: 1.0];
    let keys = [NSFontAttributeName, NSForegroundColorAttributeName];
    let vals = [font, color];
    msg![Id: cls("NSDictionary"), "dictionaryWithObjects:forKeys:count:",
        *const Id: vals.as_ptr(), *const Id: keys.as_ptr(), u64: 2]
}

fn icon8(text: &str) -> String {
    if text.chars().count() <= 8 { return text.into() }
    let mut s: String = text.chars().take(7).collect();
    s.push('~');
    s
}

unsafe fn set_app_icon(dir: &str, cmd: Option<&str>) {
    let img: Id = msg![Id: msg![Id: cls("NSImage"), "alloc"], "initWithSize:", CGSize: CGSize { w: 512.0, h: 512.0 }];
    msg![(): img, "lockFocus"];
    msg![(): msg![Id: cls("NSColor"), "blackColor"], "setFill"];
    let rect = CGRect { origin: CGPoint { x: 32.0, y: 32.0 }, size: CGSize { w: 448.0, h: 448.0 } };
    let path: Id = msg![Id: cls("NSBezierPath"), "bezierPathWithRoundedRect:xRadius:yRadius:", CGRect: rect, f64: 96.0, f64: 96.0];
    msg![(): path, "fill"];
    let probe: CGSize = msg![CGSize: nsstr("00000000"), "sizeWithAttributes:", Id: icon_attrs(100.0, false)];
    let dir_pt = 100.0 * 380.0 / probe.w;
    let cmd_pt = dir_pt * 0.55;
    let (dir_h, cmd_h) = (probe.h * dir_pt / 100.0, probe.h * cmd_pt / 100.0);
    let top = (512.0 + dir_h + cmd_h) / 2.0;
    for (text, pt, dim, y) in [(dir, dir_pt, false, top - dir_h), (cmd.unwrap_or(""), cmd_pt, true, top - dir_h - cmd_h)] {
        if text.is_empty() { continue }
        let attrs = icon_attrs(pt, dim);
        let s = nsstr(text);
        let sz: CGSize = msg![CGSize: s, "sizeWithAttributes:", Id: attrs];
        msg![(): s, "drawAtPoint:withAttributes:", CGPoint: CGPoint { x: (512.0 - sz.w) / 2.0, y }, Id: attrs];
    }
    msg![(): img, "unlockFocus"];
    let nsapp: Id = msg![Id: cls("NSApplication"), "sharedApplication"];
    msg![(): nsapp, "setApplicationIconImage:", Id: img];
    msg![(): img, "release"];
}

extern "C" fn poll_cb(_t: *mut c_void, _info: *mut c_void) {
    let changed = with_app(|a| {
        let cwd = a.pty.cwd()?;
        let cmd = a.pty.command().unwrap_or_default();
        if cwd == a.cwd && cmd == a.cmd { return None }
        let dir_changed = cwd != a.cwd;
        a.cwd = cwd;
        a.cmd = cmd;
        let title = tilde(&a.cwd);
        let base = title.rsplit('/').next().filter(|s| !s.is_empty()).unwrap_or("/");
        Some((a.win, dir_changed, icon8(base), icon8(&a.cmd), title, a.t.clip.is_some()))
    });
    let Some((win, dir_changed, base, cmd, title, pending)) = changed else { return };
    unsafe {
        if dir_changed {
            if !pending { msg![(): win, "setTitle:", Id: nsstr(&title)] }
            _LSSetApplicationInformationItem(-2, _LSGetCurrentApplicationASN(), _kLSDisplayNameKey, nsstr(&title), null_mut());
        }
        set_app_icon(&base, Some(&cmd));
    }
}

fn main() {
    unsafe {
        signal(SIGCHLD, SIG_IGN);
        signal(SIGPIPE, SIG_IGN);
        let nsapp: Id = msg![Id: cls("NSApplication"), "sharedApplication"];
        let _: bool = msg![bool: nsapp, "setActivationPolicy:", i64: 0];

        let screen: Id = msg![Id: cls("NSScreen"), "mainScreen"];
        let sf: f64 = if screen.is_null() { 2.0 } else { msg![f64: screen, "backingScaleFactor"] };
        let scale = if sf > 1.5 { 2usize } else { 1 };
        let settings = Settings::load();
        let Settings { font_pt, gamma, phosphor } = settings;
        let atlas = Atlas::new(font_pt * scale as f64);

        let pad = atlas.pad();
        let w = (COLS * atlas.cw + 2 * pad) as f64 / scale as f64;
        let h = (ROWS * atlas.ch + 2 * pad) as f64 / scale as f64;
        let rect = CGRect { origin: CGPoint { x: 0.0, y: 0.0 }, size: CGSize { w, h } };

        let vc = view::make_view_class();
        let view: Id = msg![Id: msg![Id: vc, "alloc"], "initWithFrame:", CGRect: rect];
        let win: Id = msg![Id: msg![Id: cls("NSWindow"), "alloc"],
            "initWithContentRect:styleMask:backing:defer:",
            CGRect: rect, u64: 15, u64: 2, bool: false];
        msg![(): win, "setReleasedWhenClosed:", bool: false];
        msg![(): win, "setTitle:", Id: nsstr("trm")];
        msg![(): win, "setContentView:", Id: view];
        msg![(): win, "setDelegate:", Id: view];
        let _: bool = msg![bool: win, "makeFirstResponder:", Id: view];
        let drag_types: Id = msg![Id: cls("NSArray"), "arrayWithObject:", Id: NSPasteboardTypeFileURL];
        msg![(): view, "registerForDraggedTypes:", Id: drag_types];
        msg![(): view, "setWantsLayer:", bool: true];
        let layer: Id = msg![Id: view, "layer"];
        msg![(): layer, "setContentsGravity:", Id: kCAGravityTopLeft];
        msg![(): layer, "setContentsScale:", f64: scale as f64];

        let t = Term::new(COLS, ROWS, SCROLLBACK, FG, BG);
        let pty = Pty::shell(COLS, ROWS).expect("login shell");
        let fdref = CFFileDescriptorCreate(null(), pty.fd(), false, pty_cb, null_mut());
        APP.set(Some(App {
            t, atlas,
            surfaces: Surfaces::default(),
            palette: Palette::new(gamma as f32, phosphor),
            win, layer, view,
            scale, settings,
            pty, fdref,
            frame_scheduled: false, sync_since: 0.0, clip_timer: null_mut(),
            sel: input::Sel::default(),
            drag_pt: CGPoint { x: 0.0, y: 0.0 },
            autoscroll: false,
            last_motion: None,
            scroll_acc: 0.0, focused: true,
            view_w: w, view_h: h,
            cwd: String::new(),
            cmd: String::new(),
        }));

        let src = CFFileDescriptorCreateRunLoopSource(null(), fdref, 0);
        CFRunLoopAddSource(CFRunLoopGetMain(), src, kCFRunLoopCommonModes);
        CFRelease(src);
        CFFileDescriptorEnableCallBacks(fdref, FD_READ_CB);

        timer(0.0, 0.5, poll_cb);
        with_app(App::relayout);
        msg![(): win, "center"];
        msg![(): win, "makeKeyAndOrderFront:", Id: null_mut()];
        msg![(): nsapp, "activateIgnoringOtherApps:", bool: true];
        msg![(): nsapp, "run"];
    }
}
