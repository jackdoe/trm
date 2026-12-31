use crate::{cls, ffi::*, nsstr};
use std::ptr::null_mut;

pub fn glyph(text: &str, w: usize, h: usize) -> Option<Vec<u8>> {
    if text.is_empty() || w == 0 || h == 0 || w > 512 || h > 512 { return None }
    unsafe {
        let pool = msg![Id: cls("NSAutoreleasePool"), "new"];
        let bitmap = msg![Id: msg![Id: cls("NSBitmapImageRep"), "alloc"],
            "initWithBitmapDataPlanes:pixelsWide:pixelsHigh:bitsPerSample:samplesPerPixel:hasAlpha:isPlanar:colorSpaceName:bytesPerRow:bitsPerPixel:",
            *mut *mut u8: null_mut(), usize: w, usize: h, usize: 8, usize: 4, bool: true, bool: false,
            Id: NSDeviceRGBColorSpace, usize: w * 4, usize: 32];
        let result = if bitmap.is_null() { None } else { draw(bitmap, text, w, h) };
        msg![(): bitmap, "release"];
        msg![(): pool, "drain"];
        result
    }
}

unsafe fn draw(bitmap: Id, text: &str, w: usize, h: usize) -> Option<Vec<u8>> {
    let graphics = cls("NSGraphicsContext");
    let context = msg![Id: graphics, "graphicsContextWithBitmapImageRep:", Id: bitmap];
    let ptr = msg![*mut u8: bitmap, "bitmapData"];
    let bytes = w * h * 4;
    if context.is_null() || ptr.is_null() || msg![usize: bitmap, "bytesPerRow"] != w * 4
        || msg![usize: bitmap, "bytesPerPlane"] < bytes { return None }
    ptr.write_bytes(0, bytes);
    let s = nsstr(text);
    let attributes = |size| {
        let font = msg![Id: cls("NSFont"), "systemFontOfSize:", f64: size];
        let keys = [NSFontAttributeName, NSForegroundColorAttributeName];
        let vals = [font, msg![Id: cls("NSColor"), "whiteColor"]];
        msg![Id: cls("NSDictionary"), "dictionaryWithObjects:forKeys:count:",
            *const Id: vals.as_ptr(), *const Id: keys.as_ptr(), usize: keys.len()]
    };
    let extent = msg![CGSize: s, "sizeWithAttributes:", Id: attributes(100.0)];
    if extent.w <= 0.0 || extent.h <= 0.0 { return None }
    let size = 100.0 * (w as f64 / extent.w).min(h as f64 / extent.h);
    let attrs = attributes(size);
    let bounds = msg![CGSize: s, "sizeWithAttributes:", Id: attrs];
    let pos = CGPoint { x: ((w as f64 - bounds.w) / 2.0).round(), y: ((h as f64 - bounds.h) / 2.0).round() };
    msg![(): graphics, "saveGraphicsState"];
    msg![(): graphics, "setCurrentContext:", Id: context];
    msg![(): s, "drawAtPoint:withAttributes:", CGPoint: pos, Id: attrs];
    msg![(): graphics, "restoreGraphicsState"];
    let rgba = std::slice::from_raw_parts(ptr, bytes);
    let mask: Vec<u8> = rgba.chunks_exact(4).map(|p| {
        ((p[0] as u32 * 54 + p[1] as u32 * 183 + p[2] as u32 * 19) >> 8) as u8
    }).collect();
    mask.iter().any(|&v| v > 0).then_some(mask)
}

#[cfg(test)]
mod tests {
    #[test]
    fn fallback_ink() {
        for s in ["界", "⌛", "↳", "e\u{301}", "😀"] {
            let bytes = super::glyph(s, 32, 32).unwrap();
            assert_eq!(bytes.len(), 1024);
            assert!(bytes.iter().any(|&c| c > 80), "{s}");
            assert!(bytes.contains(&0));
        }
    }
}
