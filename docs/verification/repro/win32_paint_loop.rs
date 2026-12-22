// Evidence for ADR 0002 (failure model, "A host window that clips the editor"). Not part of the build.
// A child window larger than its parent's client area whose WM_PAINT handler validates only the rectangle
// GetUpdateRect reported, as baseview 0.4.2 does. Arguments: parent client width, parent x, mode (0: as baseview;
// 1: also validate the whole window after a draw; 2: also on an empty rectangle), child x, script (1: resize, move,
// hide and redraw while clipped). Needs windows-sys with Win32_Foundation, Win32_UI_WindowsAndMessaging,
// Win32_System_LibraryLoader and Win32_Graphics_Gdi. `600 60 0` floods; `600 60 1` does not.
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

static PAINTS: AtomicU32 = AtomicU32::new(0);
static EMPTY: AtomicU32 = AtomicU32::new(0);
static TIMERS: AtomicU32 = AtomicU32::new(0);
static MODE: AtomicU32 = AtomicU32::new(0); // 1: validate the whole window after a draw; 2: also on an empty rect

unsafe extern "system" fn parent_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    DefWindowProcW(h, m, w, l)
}
unsafe extern "system" fn child_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_PAINT => {
            let n = PAINTS.fetch_add(1, Relaxed);
            let mut r: RECT = std::mem::zeroed();
            let got = GetUpdateRect(h, &mut r, 0);
            let empty = got == 0 || r.right <= r.left || r.bottom <= r.top;
            if n < 6 {
                println!("  WM_PAINT {n}: GetUpdateRect -> {got}, ({}, {}, {}, {})", r.left, r.top, r.right, r.bottom);
            }
            if !empty {
                ValidateRect(h, &r);
                if MODE.load(Relaxed) >= 1 {
                    ValidateRect(h, std::ptr::null());
                }
            } else {
                EMPTY.fetch_add(1, Relaxed);
                if MODE.load(Relaxed) >= 2 {
                    ValidateRect(h, std::ptr::null());
                }
            }
            0
        }
        WM_TIMER => {
            TIMERS.fetch_add(1, Relaxed);
            InvalidateRect(h, std::ptr::null(), 0);
            0
        }
        _ => DefWindowProcW(h, m, w, l),
    }
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}
fn main() {
    let args: Vec<String> = std::env::args().collect();
    let parent_w: i32 = args.get(1).and_then(|a| a.parse().ok()).unwrap_or(600);
    let x: i32 = args.get(2).and_then(|a| a.parse().ok()).unwrap_or(60);
    MODE.store(args.get(3).and_then(|a| a.parse().ok()).unwrap_or(0), Relaxed);
    unsafe {
        let inst = GetModuleHandleW(std::ptr::null());
        let (pc, cc) = (wide("PaintLoopParent"), wide("PaintLoopChild"));
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(parent_proc), hInstance: inst, lpszClassName: pc.as_ptr(), ..std::mem::zeroed() });
        RegisterClassW(&WNDCLASSW { style: CS_OWNDC, lpfnWndProc: Some(child_proc), hInstance: inst, lpszClassName: cc.as_ptr(), ..std::mem::zeroed() });
        let parent = CreateWindowExW(0, pc.as_ptr(), pc.as_ptr(), WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, x, 60, parent_w + 16, 400 + 39, std::ptr::null_mut(), std::ptr::null_mut(), inst, std::ptr::null());
        ShowWindow(parent, SW_SHOWNOACTIVATE);
        let child = CreateWindowExW(0, cc.as_ptr(), cc.as_ptr(), WS_CHILD | WS_VISIBLE, args.get(4).and_then(|a| a.parse().ok()).unwrap_or(0), 0, 800, 300, parent, std::ptr::null_mut(), inst, std::ptr::null());
        SetTimer(child, 1, 15, None);
        let mut pr: RECT = std::mem::zeroed();
        GetClientRect(parent, &mut pr);
        println!("parent client {}x{} at x={x}, child 800x300, mode {}", pr.right, pr.bottom, MODE.load(Relaxed));
        let start = std::time::Instant::now();
        let mut msg: MSG = std::mem::zeroed();
        let mut drained = 0u32;
        let script: u32 = args.get(5).and_then(|a| a.parse().ok()).unwrap_or(0);
        let mut step = 0;
        while start.elapsed().as_millis() < 1000 {
            let t = start.elapsed().as_millis();
            // Changes a host or the plugin can make while the editor is partly clipped.
            if script == 1 && step == 0 && t > 250 {
                step = 1;
                SetWindowPos(child, std::ptr::null_mut(), 0, 0, 1000, 300, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE); // the child grows inside the clipped part
            }
            if script == 1 && step == 1 && t > 450 {
                step = 2;
                SetWindowPos(parent, std::ptr::null_mut(), 0, 0, 400 + 16, 400 + 39, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE); // the parent shrinks
            }
            if script == 1 && step == 2 && t > 650 {
                step = 3;
                SetWindowPos(child, std::ptr::null_mut(), -300, 0, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE); // clipped on both sides
            }
            if script == 1 && step == 3 && t > 800 {
                step = 4;
                ShowWindow(child, SW_HIDE);
                ShowWindow(child, SW_SHOWNOACTIVATE);
                RedrawWindow(parent, std::ptr::null(), std::ptr::null_mut(), RDW_INVALIDATE | RDW_ALLCHILDREN | RDW_ERASE);
            }
            // One message at a time, so the experiment itself cannot be starved.
            if PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            } else {
                drained += 1;
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        }
        println!("  in 1 s: {} WM_PAINT ({} with an empty update rectangle), {} WM_TIMER, queue found empty {drained} times", PAINTS.load(Relaxed), EMPTY.load(Relaxed), TIMERS.load(Relaxed));
        DestroyWindow(parent);
    }
}
