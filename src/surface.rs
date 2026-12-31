use crate::{cls, ffi::*, render::Fb};
use std::ffi::c_void;
use std::ptr::{null, null_mut};

unsafe fn make_surface(w: usize, h: usize) -> *mut c_void {
    let vals = [w as i32, h as i32, 4, 0x42475241u32 as i32];
    let keys = [kIOSurfaceWidth, kIOSurfaceHeight, kIOSurfaceBytesPerElement, kIOSurfacePixelFormat];
    let nums = vals.each_ref().map(|v| CFNumberCreate(null(), 3, std::ptr::from_ref(v).cast()));
    let dict = CFDictionaryCreate(
        null(), keys.as_ptr(), nums.as_ptr(), 4,
        &kCFTypeDictionaryKeyCallBacks as *const c_void,
        &kCFTypeDictionaryValueCallBacks as *const c_void,
    );
    for n in nums { CFRelease(n) }
    let s = IOSurfaceCreate(dict);
    CFRelease(dict);
    s
}

#[derive(Default)]
pub struct Surfaces {
    pair: [Id; 2],
    cur: usize,
    w: usize,
    h: usize,
}

impl Drop for Surfaces {
    fn drop(&mut self) {
        for s in self.pair {
            if !s.is_null() { unsafe { CFRelease(s) } }
        }
    }
}

impl Surfaces {
    pub fn resize(&mut self, w: usize, h: usize) -> bool {
        if (w, h) == (self.w, self.h) { return true }
        if w.saturating_mul(h) > 40_000_000 { return false }
        let pair = unsafe { [make_surface(w, h), make_surface(w, h)] };
        let next = Self { pair, cur: 0, w, h };
        if pair.iter().any(|s| s.is_null()) { return false }
        *self = next;
        true
    }

    pub fn present(&mut self, layer: Id, pad: usize, paint: impl FnOnce(&mut Fb, usize)) -> bool {
        let surf = self.pair[self.cur];
        if surf.is_null() { return true }
        unsafe {
            if IOSurfaceIsInUse(surf) || IOSurfaceLock(surf, 0, null_mut()) != 0 { return false }
            let stride = IOSurfaceGetBytesPerRow(surf) / 4;
            let ptr = IOSurfaceGetBaseAddress(surf).cast::<u32>();
            let len = stride.saturating_mul(self.h);
            if ptr.is_null() || !ptr.is_aligned() || stride < self.w || len > IOSurfaceGetAllocSize(surf) / 4 {
                IOSurfaceUnlock(surf, 0, null_mut());
                return false;
            }
            let px = std::slice::from_raw_parts_mut(ptr, len);
            paint(&mut Fb { px, w: self.w, h: self.h, stride, ox: pad, oy: pad }, self.cur);
            IOSurfaceUnlock(surf, 0, null_mut());
            self.cur ^= 1;
            let cat = cls("CATransaction");
            msg![(): cat, "begin"];
            msg![(): cat, "setDisableActions:", bool: true];
            msg![(): layer, "setContents:", Id: surf];
            msg![(): cat, "commit"];
        }
        true
    }
}
