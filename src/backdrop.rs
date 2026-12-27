//! What is behind the see-through parts of the window. Windows only; elsewhere the window stays solid.

use winit::window::Window;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Backdrop {
    Solid,
    /// The windows behind, blurred.
    Glass,
    /// Windows 11: the wallpaper, very soft.
    Mica,
}

#[cfg(not(windows))]
pub fn set(_: &Window, _: Backdrop, _dark: bool) {}

#[cfg(windows)]
pub fn set(window: &Window, kind: Backdrop, dark: bool) {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    if let Ok(RawWindowHandle::Win32(h)) = window.window_handle().map(|h| h.as_raw()) {
        // None: an old Windows without these effects
        let _ = unsafe { system::set(h.hwnd.get(), kind, dark) };
    }
}

#[cfg(windows)]
mod system {
    use super::Backdrop;
    use std::ffi::{c_void, CStr};
    use std::mem::transmute;

    extern "system" {
        fn LoadLibraryA(name: *const i8) -> isize;
        fn GetProcAddress(library: isize, name: *const i8) -> *const c_void;
    }

    /// None if this version of Windows doesn't have it.
    unsafe fn find(library: &CStr, name: &CStr) -> Option<*const c_void> {
        let l = LoadLibraryA(library.as_ptr().cast());
        let f = if l == 0 { std::ptr::null() } else { GetProcAddress(l, name.as_ptr().cast()) };
        (!f.is_null()).then_some(f)
    }

    #[repr(C)]
    struct BlurBehind {
        flags: u32,
        enable: i32,
        region: isize,
        maximized: i32,
    }
    /// The first four are ACCENT_POLICY.
    #[repr(C)]
    struct Accent {
        state: u32,
        flags: u32,
        /// 0xAABBGGRR
        tint: u32,
        animation: u32,
    }
    #[repr(C)]
    struct Composition {
        attribute: u32,
        data: *const c_void,
        size: usize,
    }

    type Attribute = unsafe extern "system" fn(isize, u32, *const c_void, u32) -> i32;
    type Extend = unsafe extern "system" fn(isize, *const [i32; 4]) -> i32;
    type Blur = unsafe extern "system" fn(isize, *const BlurBehind) -> i32;
    type Compose = unsafe extern "system" fn(isize, *const Composition) -> i32;
    type Region = unsafe extern "system" fn(i32, i32, i32, i32) -> isize;
    type Delete = unsafe extern "system" fn(isize) -> i32;
    type Get = unsafe extern "system" fn(isize, i32) -> isize;
    type Set = unsafe extern "system" fn(isize, i32, isize) -> isize;

    pub unsafe fn set(hwnd: isize, kind: Backdrop, dark: bool) -> Option<()> {
        let get: Get = transmute(find(c"user32.dll", c"GetWindowLongPtrW")?);
        let put: Set = transmute(find(c"user32.dll", c"SetWindowLongPtrW")?);
        let attribute: Attribute = transmute(find(c"dwmapi.dll", c"DwmSetWindowAttribute")?);
        let extend: Extend = transmute(find(c"dwmapi.dll", c"DwmExtendFrameIntoClientArea")?);

        // first the glass, because switching it off also switches mica off
        // an empty region: no blur of its own, but the alpha of our pixels counts
        let blur: Blur = transmute(find(c"dwmapi.dll", c"DwmEnableBlurBehindWindow")?);
        let region: Region = transmute(find(c"gdi32.dll", c"CreateRectRgn")?);
        let delete: Delete = transmute(find(c"gdi32.dll", c"DeleteObject")?);
        let empty = region(0, 0, -1, -1);
        let on = (kind == Backdrop::Glass) as i32;
        blur(hwnd, &BlurBehind { flags: if on == 1 { 3 } else { 1 }, enable: on, region: empty, maximized: 0 });
        delete(empty);

        const ACCENT_POLICY: u32 = 19;
        const ACRYLIC: u32 = 4;
        let compose: Compose = transmute(find(c"user32.dll", c"SetWindowCompositionAttribute")?);
        let accent = Accent {
            state: if on == 1 { ACRYLIC } else { 0 },
            flags: 0,
            tint: if dark { 0x3a23_2323 } else { 0x60f0_f0f0 },
            animation: 0,
        };
        compose(hwnd, &Composition { attribute: ACCENT_POLICY, data: (&raw const accent).cast(), size: size_of::<Accent>() });
        // Tools that make every window see-through (Windhawk's "Translucent Windows") replace what a program
        // asks for by their own effect. Here the user chose in the app, so the app decides. Those tools
        // leave windows with this style alone, and it is only set during the two calls.
        const EX_STYLE: i32 = -20;
        const NO_ACTIVATE: isize = 0x0800_0000;
        let style = get(hwnd, EX_STYLE);
        put(hwnd, EX_STYLE, style | NO_ACTIVATE);
        let (auto, none, mica) = (0u32, 1u32, 2u32);
        let wanted = match kind {
            Backdrop::Solid => none,
            Backdrop::Glass => auto,
            Backdrop::Mica => mica,
        };
        const SYSTEM_BACKDROP: u32 = 38;
        attribute(hwnd, SYSTEM_BACKDROP, (&raw const none).cast(), 4); // or it is not drawn again
        let known = attribute(hwnd, SYSTEM_BACKDROP, (&raw const wanted).cast(), 4) >= 0;
        extend(hwnd, &[if kind == Backdrop::Solid { 0 } else { -1 }; 4]);
        put(hwnd, EX_STYLE, style);
        // a solid window has a solid title bar, in the colour of the panels
        const CAPTION_COLOR: u32 = 35;
        let caption = match (kind, dark) {
            (Backdrop::Solid, true) => 0x1b_1b1bu32,
            (Backdrop::Solid, false) => 0xf6_f6f6,
            _ => u32::MAX, // the system's own
        };
        attribute(hwnd, CAPTION_COLOR, (&raw const caption).cast(), 4);
        if kind == Backdrop::Mica && !known {
            return set(hwnd, Backdrop::Glass, dark); // Windows 10
        }
        Some(())
    }
}
