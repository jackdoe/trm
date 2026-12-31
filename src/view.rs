use super::*;

unsafe fn first_char(s: Id) -> u32 {
    if s.is_null() || msg![u64: s, "length"] == 0 { return 0 }
    let u: *const c_char = msg![*const c_char: s, "UTF8String"];
    if u.is_null() { return 0 }
    CStr::from_ptr(u).to_str().ok().and_then(|s| s.chars().next()).map_or(0, |c| c as u32)
}

unsafe fn ev_point(ev: Id) -> CGPoint {
    let p: CGPoint = msg![CGPoint: ev, "locationInWindow"];
    msg![CGPoint: with_app(|a| a.view), "convertPoint:fromView:", CGPoint: p, Id: null_mut()]
}

extern "C" fn v_flipped(_s: Id, _c: SEL) -> bool { true }
extern "C" fn v_first_responder(_s: Id, _c: SEL) -> bool { true }
extern "C" fn v_has_marked(_s: Id, _c: SEL) -> bool { false }
extern "C" fn v_range(_s: Id, _c: SEL) -> NSRange { NSRange { loc: u64::MAX >> 1, len: 0 } }
extern "C" fn v_attr_sub(_s: Id, _c: SEL, _r: NSRange, _a: *mut NSRange) -> Id { null_mut() }
extern "C" fn v_valid_attrs(_s: Id, _c: SEL) -> Id { unsafe { msg![Id: cls("NSArray"), "array"] } }
extern "C" fn v_first_rect(_s: Id, _c: SEL, _r: NSRange, _a: *mut NSRange) -> CGRect {
    CGRect { origin: CGPoint { x: 0.0, y: 0.0 }, size: CGSize { w: 0.0, h: 0.0 } }
}
extern "C" fn v_char_index(_s: Id, _c: SEL, _p: CGPoint) -> u64 { 0 }
extern "C" fn v_unmark(_s: Id, _c: SEL) {}
extern "C" fn v_set_marked(_s: Id, _c: SEL, _t: Id, _a: NSRange, _b: NSRange) {}

extern "C" fn v_drag_entered(_s: Id, _c: SEL, _info: Id) -> u64 { 1 }
extern "C" fn v_drag_prepare(_s: Id, _c: SEL, _info: Id) -> bool { true }

extern "C" fn v_drag_perform(_s: Id, _c: SEL, info: Id) -> bool {
    let paths = unsafe {
        let pb: Id = msg![Id: info, "draggingPasteboard"];
        if pb.is_null() { return false }
        let classes: Id = msg![Id: cls("NSArray"), "arrayWithObject:", Id: cls("NSURL")];
        let urls: Id = msg![Id: pb, "readObjectsForClasses:options:", Id: classes, Id: null_mut()];
        if urls.is_null() { return false }
        let n: u64 = msg![u64: urls, "count"];
        if n > 4096 { return false }
        let mut paths = Vec::new();
        for i in 0..n {
            let url: Id = msg![Id: urls, "objectAtIndex:", u64: i];
            if !msg![bool: url, "isFileURL"] { continue }
            let path: Id = msg![Id: url, "path"];
            if path.is_null() { continue }
            let u: *const c_char = msg![*const c_char: path, "UTF8String"];
            if u.is_null() { continue }
            paths.push(CStr::from_ptr(u).to_string_lossy().into_owned());
        }
        paths
    };
    if paths.is_empty() { return false }
    let payload = input::drop_paths(paths, with_app(|a| a.t.modes.paste));
    send(&payload);
    true
}

extern "C" fn v_key(this: Id, cmd: SEL, ev: Id) {
    let mods = unsafe { msg![u64: ev, "modifierFlags"] };
    let release = unsafe { CStr::from_ptr(sel_getName(cmd)) }.to_bytes() == b"keyUp:";
    handle_key(this, ev, mods, release);
}

extern "C" fn v_equivalent(this: Id, _: SEL, ev: Id) -> bool {
    let mods = unsafe { msg![u64: ev, "modifierFlags"] };
    mods & input::CMD != 0 && handle_key(this, ev, mods, false)
}

fn handle_key(this: Id, ev: Id, mods: u64, release: bool) -> bool {
    let (ch, shifted, kind) = unsafe {
        let shifted = first_char(msg![Id: ev, "charactersIgnoringModifiers"]);
        let ch = if mods & input::SHIFT != 0 {
            first_char(msg![Id: ev, "charactersByApplyingModifiers:", u64: 0])
        } else { shifted };
        let ch = match msg![u16: ev, "keyCode"] {
            36 | 76 => 13,
            48 => 9,
            51 => 127,
            53 => 27,
            _ => ch,
        };
        let kind = if release {
            input::Event::Release
        } else if msg![bool: ev, "isARepeat"] {
            input::Event::Repeat
        } else { input::Event::Press };
        (ch, shifted, kind)
    };
    let act = with_app(|a| {
        let erase = if ch == 127 { a.pty.erase() } else { 127 };
        input::key(ch, shifted, mods, kind, &a.t.modes, erase)
    });
    match act {
        Act::Write(b) if kind == input::Event::Release => pty_write(&b),
        Act::Write(b) => send(&b),
        Act::SelectAll => with_app(|a| {
            a.sel.dragging = false;
            a.sel.on = a.t.contents();
            a.t.invalidate();
            a.schedule_frame();
        }),
        Act::Copy => copy_selection(),
        Act::Paste => paste(),
        Act::Font(d) => with_app(|a| a.set_font(a.settings.font_pt + d)),
        Act::ResetFont => with_app(|a| a.set_font(Settings::DEFAULT_FONT_PT)),
        Act::Gamma(d) => with_app(|a| a.recolor(a.settings.gamma + d, a.settings.phosphor)),
        Act::Phosphor => {
            with_app(|a| {
                a.recolor(a.settings.gamma, (a.settings.phosphor + 1) % (render::COLOR + 1));
                a.cwd.clear();
            });
            poll_cb(null_mut(), null_mut());
        }
        Act::NewWindow => {
            if let Ok(exe) = std::env::current_exe() {
                let mut cmd = std::process::Command::new(exe);
                let cwd = with_app(|a| {
                    a.settings.inherit(&mut cmd);
                    a.pty.cwd()
                });
                if let Some(dir) = cwd.filter(|d| std::path::Path::new(d).is_dir()) { cmd.current_dir(dir); }
                let _ = cmd.spawn();
            }
        }
        Act::Quit => quit(),
        Act::Eat => return false,
        Act::Pass => unsafe {
            let arr: Id = msg![Id: cls("NSArray"), "arrayWithObject:", Id: ev];
            msg![(): this, "interpretKeyEvents:", Id: arr]
        },
    }
    true
}

extern "C" fn v_insert_text(_s: Id, _c: SEL, mut text: Id, _r: NSRange) {
    unsafe {
        if msg![bool: text, "isKindOfClass:", Id: cls("NSAttributedString")] {
            text = msg![Id: text, "string"];
        }
        let u: *const c_char = msg![*const c_char: text, "UTF8String"];
        if !u.is_null() { send(CStr::from_ptr(u).to_bytes()) }
    }
}

extern "C" fn v_do_command(_s: Id, _c: SEL, cmd: SEL) {
    let name = unsafe { CStr::from_ptr(sel_getName(cmd)) }.to_bytes();
    match name {
        b"insertNewline:" | b"insertLineBreak:" => send(b"\r"),
        b"insertTab:" => send(b"\t"),
        b"deleteBackward:" => send(&[with_app(|a| a.pty.erase())]),
        b"cancelOperation:" => send(b"\x1b"),
        _ => {}
    }
}

extern "C" fn autoscroll_cb(_t: *mut c_void, _info: *mut c_void) {
    with_app(|a| a.autoscroll = false);
    drag_sel();
}

fn drag_sel() {
    with_app(|a| {
        if !a.sel.dragging { return }
        let step = a.atlas.ch as f64 / a.scale as f64;
        let lines = if a.t.alt != 0 {
            0
        } else if a.drag_pt.y < 0.0 {
            ((-a.drag_pt.y / step) as i64 + 1).min(30)
        } else if a.drag_pt.y > a.view_h {
            (((a.view_h - a.drag_pt.y) / step) as i64 - 1).max(-30)
        } else {
            0
        };
        a.t.view = (a.t.view as i64 + lines).clamp(0, a.t.sb.len() as i64) as usize;
        let (gx, gy) = a.cell(a.drag_pt);
        a.sel.drag(&a.t, a.t.line_id(gy), gx);
        a.t.invalidate();
        if lines != 0 && !a.autoscroll {
            a.autoscroll = true;
            timer(0.05, 0.0, autoscroll_cb);
        }
        a.schedule_frame();
    });
}

extern "C" fn v_mouse(_s: Id, cmd: SEL, ev: Id) {
    let name = unsafe { CStr::from_ptr(sel_getName(cmd)) }.to_bytes();
    let btn: i64 = match name[0] {
        b'r' => 2,
        b'o' => 1,
        _ => 0,
    };
    let kind = if name == b"mouseMoved:" { input::MOVE } else if name.ends_with(b"Down:") { input::DOWN } else if name.ends_with(b"Up:") { input::UP } else { input::DRAG };
    let (p, mods) = unsafe { (ev_point(ev), msg![u64: ev, "modifierFlags"]) };
    let clicks: i64 = if kind == input::DOWN { unsafe { msg![i64: ev, "clickCount"] } } else { 0 };
    let report = with_app(|a| {
        let (gx, gy) = a.cell(p);
        let reporting = a.t.modes.reporting() && mods & input::SHIFT == 0 && a.t.view == 0 && !a.sel.dragging;
        if kind == input::MOVE {
            if !reporting || a.t.modes.mouse != 1003 || a.last_motion == Some((gx, gy)) { return None }
            a.last_motion = Some((gx, gy));
            return input::mouse_report(3, kind, mods, gx, gy, &a.t.modes)
        }
        a.last_motion = None;
        if reporting {
            input::mouse_report(btn, kind, mods, gx, gy, &a.t.modes)
        } else {
            if btn == 0 {
                a.drag_pt = p;
                let id = a.t.line_id(gy);
                match kind {
                    input::DOWN => a.sel.begin(&a.t, id, gx, clicks),
                    input::DRAG => {}
                    _ => a.sel.finish(id, gx),
                }
                a.t.invalidate();
            }
            None
        }
    });
    if btn == 0 && kind == input::DRAG && report.is_none() { drag_sel() }
    match report {
        Some(b) => pty_write(&b),
        None => with_app(App::schedule_frame),
    }
}

extern "C" fn v_scroll(_s: Id, _c: SEL, ev: Id) {
    let (p, dy, precise, mods) = unsafe {
        (
            ev_point(ev),
            msg![f64: ev, "scrollingDeltaY"],
            msg![bool: ev, "hasPreciseScrollingDeltas"],
            msg![u64: ev, "modifierFlags"],
        )
    };
    let out = with_app(|a| {
        let step = a.atlas.ch as f64 / a.scale as f64;
        a.scroll_acc += if precise { dy } else { dy * 3.0 * step };
        let lines = (a.scroll_acc / step) as i64;
        a.scroll_acc -= lines as f64 * step;
        if lines == 0 { return None }
        let n = lines.unsigned_abs().min(30) as usize;
        if a.t.modes.reporting() && mods & input::SHIFT == 0 && a.t.view == 0 {
            let (gx, gy) = a.cell(p);
            let btn = if lines > 0 { input::WHEEL_UP } else { input::WHEEL_DOWN };
            input::mouse_report(btn, input::DOWN, mods, gx, gy, &a.t.modes).map(|b| b.repeat(n))
        } else if a.t.alt != 0 {
            if !a.t.modes.alt_scroll { return None }
            let arrow: &[u8] = match (lines > 0, a.t.modes.ckm) {
                (true, true) => b"\x1bOA",
                (true, false) => b"\x1b[A",
                (false, true) => b"\x1bOB",
                (false, false) => b"\x1b[B",
            };
            Some(arrow.repeat(n))
        } else {
            let v = (a.t.view as i64 + lines).clamp(0, a.t.sb.len() as i64) as usize;
            if v != a.t.view {
                a.t.view = v;
                a.t.invalidate();
            }
            None
        }
    });
    match out {
        Some(b) => pty_write(&b),
        None => with_app(App::schedule_frame),
    }
}

extern "C" fn v_set_frame_size(this: Id, cmd: SEL, size: CGSize) {
    unsafe {
        let sup = ObjcSuper { receiver: this, class: class_getSuperclass(object_getClass(this)) };
        let f: extern "C" fn(*const ObjcSuper, SEL, CGSize) = transmute(objc_msgSendSuper as *const c_void);
        f(&sup, cmd, size);
    }
    APP.with_borrow_mut(|state| {
        let Some(a) = state else { return };
        a.view_w = size.w;
        a.view_h = size.h;
        a.relayout();
    });
}

extern "C" fn v_backing_changed(this: Id, _c: SEL) {
    let scale = unsafe {
        let win: Id = msg![Id: this, "window"];
        if win.is_null() { return }
        if msg![f64: win, "backingScaleFactor"] > 1.5 { 2 } else { 1 }
    };
    APP.with_borrow_mut(|state| {
        let Some(a) = state else { return };
        if scale == a.scale { return }
        a.scale = scale;
        a.atlas = Atlas::new(a.settings.font_pt * scale as f64);
        unsafe { msg![(): a.layer, "setContentsScale:", f64: scale as f64] }
        a.relayout();
    });
}

extern "C" fn w_should_close(_: Id, _: SEL, _: Id) -> bool {
    quit();
    false
}

extern "C" fn w_focus(_s: Id, cmd: SEL, _n: Id) {
    let became = unsafe { CStr::from_ptr(sel_getName(cmd)) }.to_bytes() == b"windowDidBecomeKey:";
    let notify = with_app(|a| {
        a.focused = became;
        a.t.mark(a.t.y);
        a.schedule_frame();
        a.t.modes.focus
    });
    if notify { pty_write(if became { b"\x1b[I" } else { b"\x1b[O" }) }
}

pub(super) fn make_view_class() -> Id {
    unsafe {
        let name = CString::new("TrmView").unwrap();
        let c = objc_allocateClassPair(cls("NSView"), name.as_ptr(), 0);
        let add = |s: &str, imp: *const c_void, ty: &str| {
            let t = CString::new(ty).unwrap();
            class_addMethod(c, sel(s), imp, t.as_ptr());
        };
        add("isFlipped", v_flipped as *const c_void, "c@:");
        add("acceptsFirstResponder", v_first_responder as *const c_void, "c@:");
        add("performKeyEquivalent:", v_equivalent as *const c_void, "c@:@");
        add("keyDown:", v_key as *const c_void, "v@:@");
        add("keyUp:", v_key as *const c_void, "v@:@");
        add("insertText:replacementRange:", v_insert_text as *const c_void, "v@:@{_NSRange=QQ}");
        add("doCommandBySelector:", v_do_command as *const c_void, "v@::");
        add("setMarkedText:selectedRange:replacementRange:", v_set_marked as *const c_void, "v@:@{_NSRange=QQ}{_NSRange=QQ}");
        add("unmarkText", v_unmark as *const c_void, "v@:");
        add("selectedRange", v_range as *const c_void, "{_NSRange=QQ}@:");
        add("markedRange", v_range as *const c_void, "{_NSRange=QQ}@:");
        add("hasMarkedText", v_has_marked as *const c_void, "c@:");
        add("attributedSubstringForProposedRange:actualRange:", v_attr_sub as *const c_void, "@@:{_NSRange=QQ}^{_NSRange=QQ}");
        add("validAttributesForMarkedText", v_valid_attrs as *const c_void, "@@:");
        add("firstRectForCharacterRange:actualRange:", v_first_rect as *const c_void, "{CGRect={CGPoint=dd}{CGSize=dd}}@:{_NSRange=QQ}^{_NSRange=QQ}");
        add("characterIndexForPoint:", v_char_index as *const c_void, "Q@:{CGPoint=dd}");
        for s in [
            "mouseMoved:", "mouseDown:", "mouseDragged:", "mouseUp:",
            "rightMouseDown:", "rightMouseDragged:", "rightMouseUp:",
            "otherMouseDown:", "otherMouseDragged:", "otherMouseUp:",
        ] {
            add(s, v_mouse as *const c_void, "v@:@");
        }
        add("scrollWheel:", v_scroll as *const c_void, "v@:@");
        add("draggingEntered:", v_drag_entered as *const c_void, "Q@:@");
        add("prepareForDragOperation:", v_drag_prepare as *const c_void, "c@:@");
        add("performDragOperation:", v_drag_perform as *const c_void, "c@:@");
        add("setFrameSize:", v_set_frame_size as *const c_void, "v@:{CGSize=dd}");
        add("viewDidChangeBackingProperties", v_backing_changed as *const c_void, "v@:");
        add("windowShouldClose:", w_should_close as *const c_void, "c@:@");
        add("windowDidBecomeKey:", w_focus as *const c_void, "v@:@");
        add("windowDidResignKey:", w_focus as *const c_void, "v@:@");
        let pname = CString::new("NSTextInputClient").unwrap();
        let proto = objc_getProtocol(pname.as_ptr());
        if !proto.is_null() { class_addProtocol(c, proto); }
        objc_registerClassPair(c);
        c
    }
}
