//! Global input: Windows Raw Input for keyboard/mouse transitions with a
//! polling fallback.
//!
//! A small message-only window on its own thread receives keyboard and mouse
//! events system-wide (`RIDEV_INPUTSINK`) even while another application has
//! focus. Key-down transitions are counted, so a tap shorter than one display
//! frame still reaches the overlay. If Raw Input cannot be registered, the
//! original `GetAsyncKeyState` polling stays as a fallback.

use std::mem::size_of;
use std::sync::{Mutex, Once};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicU64, Ordering};

use windows_sys::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::{
    GetRawInputData, RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER, RIDEV_INPUTSINK, RIDEV_REMOVE,
    RID_INPUT, RIM_TYPEKEYBOARD, RIM_TYPEMOUSE, RegisterRawInputDevices,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON, VK_XBUTTON1, VK_XBUTTON2,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, HWND_MESSAGE, MSG,
    RI_MOUSE_BUTTON_4_DOWN, RI_MOUSE_BUTTON_4_UP, RI_MOUSE_BUTTON_5_DOWN, RI_MOUSE_BUTTON_5_UP,
    RI_MOUSE_LEFT_BUTTON_DOWN, RI_MOUSE_LEFT_BUTTON_UP, RI_MOUSE_MIDDLE_BUTTON_DOWN,
    RI_MOUSE_MIDDLE_BUTTON_UP, RI_MOUSE_RIGHT_BUTTON_DOWN, RI_MOUSE_RIGHT_BUTTON_UP,
    RegisterClassW, TranslateMessage, WM_INPUT, WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP,
    WNDCLASSW, GetSystemMetrics, SM_SWAPBUTTON,
};

use crate::keys::{Input, MouseButton};

/// Virtual-key down bits, 256 keys in four 64-bit words.
static DOWN: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
/// Key-down transitions since the last frame took them.
static PRESSES: [AtomicU32; 256] = [const { AtomicU32::new(0) }; 256];
static RAW_ACTIVE: AtomicBool = AtomicBool::new(false);
static MOUSE_NEEDED: AtomicBool = AtomicBool::new(false);
static RAW_HWND: AtomicIsize = AtomicIsize::new(0);
static RAW_DEVICES: Mutex<()> = Mutex::new(());
static START: Once = Once::new();

fn ensure_raw_input() {
    START.call_once(|| {
        let _ = std::thread::Builder::new()
            .name("keyoverlay-raw-input".to_string())
            .spawn(raw_input_thread);
    });
}

pub fn raw_active() -> bool {
    RAW_ACTIVE.load(Ordering::Relaxed)
}

/// Drops key-down transitions accumulated while no display frame was ticked
/// (overlay hidden or the session paused), so showing the overlay does not
/// spawn stale bars for presses from another application.
pub fn discard_presses() {
    for presses in &PRESSES {
        presses.store(0, Ordering::Relaxed);
    }
}

/// Registers or drops the global mouse listener. Mouse movement arrives
/// at the polling rate of the device; keeping it registered when only
/// keyboard keys are watched wastes messages during gameplay.
pub fn set_mouse_needed(needed: bool) {
    if MOUSE_NEEDED.swap(needed, Ordering::AcqRel) == needed {
        return;
    }
    if !needed {
        clear_mouse_state();
    }
    let hwnd = RAW_HWND.load(Ordering::Acquire) as HWND;
    if hwnd.is_null() || !RAW_ACTIVE.load(Ordering::Acquire) {
        return;
    }
    let _guard = RAW_DEVICES.lock().unwrap_or_else(|error| error.into_inner());
    set_mouse_registration(hwnd, needed);
}

fn set_mouse_registration(hwnd: HWND, enabled: bool) {
    let device = if enabled {
        RAWINPUTDEVICE {
            usUsagePage: 0x01,
            usUsage: 0x02,
            dwFlags: RIDEV_INPUTSINK,
            hwndTarget: hwnd,
        }
    } else {
        RAWINPUTDEVICE {
            usUsagePage: 0x01,
            usUsage: 0x02,
            dwFlags: RIDEV_REMOVE,
            hwndTarget: std::ptr::null_mut(),
        }
    };
    let ok = unsafe {
        RegisterRawInputDevices(&device, 1, size_of::<RAWINPUTDEVICE>() as u32)
    };
    if ok == 0 {
        log::warn!("Raw Input: could not update the mouse registration");
    }
}

fn clear_mouse_state() {
    for vkey in [
        VK_LBUTTON as u32,
        VK_RBUTTON as u32,
        VK_MBUTTON as u32,
        VK_XBUTTON1 as u32,
        VK_XBUTTON2 as u32,
    ] {
        let word = &DOWN[(vkey / 64) as usize];
        let bit = 1u64 << (vkey % 64);
        word.fetch_and(!bit, Ordering::Relaxed);
        PRESSES[vkey as usize].store(0, Ordering::Relaxed);
    }
}

fn raw_bit(vkey: u32) -> bool {
    if vkey == 0 || vkey >= 256 {
        return false;
    }
    let word = &DOWN[(vkey / 64) as usize];
    let bit = 1u64 << (vkey % 64);
    (word.load(Ordering::Relaxed) & bit) != 0
}

fn set_down(vkey: u32, down: bool) {
    if vkey == 0 || vkey >= 256 {
        return;
    }
    let word = &DOWN[(vkey / 64) as usize];
    let bit = 1u64 << (vkey % 64);
    if down {
        let previous = word.fetch_or(bit, Ordering::Relaxed);
        if previous & bit == 0 {
            PRESSES[vkey as usize].fetch_add(1, Ordering::Relaxed);
        }
    } else {
        word.fetch_and(!bit, Ordering::Relaxed);
    }
}

fn take_raw_presses(vkey: u32) -> u32 {
    if vkey == 0 || vkey >= 256 {
        return 0;
    }
    PRESSES[vkey as usize].swap(0, Ordering::Relaxed)
}

fn raw_input_thread() {
    let class_name: Vec<u16> = "KeyOverlayRawInput"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let window_name: Vec<u16> = "KeyOverlayRawInput"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();

    unsafe {
        let hinstance = GetModuleHandleW(std::ptr::null());
        if hinstance.is_null() {
            return;
        }
        let class = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(raw_window_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: std::ptr::null_mut(),
            hCursor: std::ptr::null_mut(),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: class_name.as_ptr(),
        };
        if RegisterClassW(&class) == 0 {
            log::warn!("Raw Input: could not register the message window class");
            return;
        }
        let hwnd = CreateWindowExW(
            0,
            class_name.as_ptr(),
            window_name.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            std::ptr::null_mut(),
            hinstance,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            log::warn!("Raw Input: could not create the message window");
            return;
        }
        let keyboard = RAWINPUTDEVICE {
            usUsagePage: 0x01,
            usUsage: 0x06,
            dwFlags: RIDEV_INPUTSINK,
            hwndTarget: hwnd,
        };
        let guard = RAW_DEVICES.lock().unwrap_or_else(|error| error.into_inner());
        if RegisterRawInputDevices(
            &keyboard,
            1,
            size_of::<RAWINPUTDEVICE>() as u32,
        ) == 0
        {
            log::warn!("Raw Input: registration failed; using polling");
            return;
        }
        RAW_HWND.store(hwnd as isize, Ordering::Release);
        RAW_ACTIVE.store(true, Ordering::Release);
        if MOUSE_NEEDED.load(Ordering::Acquire) {
            set_mouse_registration(hwnd, true);
        }
        drop(guard);

        let mut message: MSG = std::mem::zeroed();
        while GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

unsafe extern "system" fn raw_window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_INPUT {
        handle_raw_input(lparam as windows_sys::Win32::UI::Input::HRAWINPUT);
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn handle_raw_input(handle: windows_sys::Win32::UI::Input::HRAWINPUT) {
    let mut raw = RAWINPUT::default();
    let mut size = size_of::<RAWINPUT>() as u32;
    let got = unsafe {
        GetRawInputData(
            handle,
            RID_INPUT,
            &mut raw as *mut RAWINPUT as *mut std::ffi::c_void,
            &mut size,
            size_of::<RAWINPUTHEADER>() as u32,
        )
    };
    if got == 0 || got == u32::MAX {
        return;
    }
    if raw.header.dwType == RIM_TYPEKEYBOARD {
        let keyboard = unsafe { raw.data.keyboard };
        let vkey = keyboard.VKey as u32;
        if vkey == 0 || vkey == 255 {
            return;
        }
        match keyboard.Message {
            WM_KEYDOWN | WM_SYSKEYDOWN => set_down(vkey, true),
            WM_KEYUP | WM_SYSKEYUP => set_down(vkey, false),
            _ => {}
        }
    } else if raw.header.dwType == RIM_TYPEMOUSE {
        let mouse = unsafe { raw.data.mouse };
        let flags = unsafe { mouse.Anonymous.Anonymous.usButtonFlags } as u32;
        for (down_flag, up_flag, vkey) in [
            (
                RI_MOUSE_LEFT_BUTTON_DOWN,
                RI_MOUSE_LEFT_BUTTON_UP,
                VK_LBUTTON as u32,
            ),
            (
                RI_MOUSE_RIGHT_BUTTON_DOWN,
                RI_MOUSE_RIGHT_BUTTON_UP,
                VK_RBUTTON as u32,
            ),
            (
                RI_MOUSE_MIDDLE_BUTTON_DOWN,
                RI_MOUSE_MIDDLE_BUTTON_UP,
                VK_MBUTTON as u32,
            ),
            (
                RI_MOUSE_BUTTON_4_DOWN,
                RI_MOUSE_BUTTON_4_UP,
                VK_XBUTTON1 as u32,
            ),
            (
                RI_MOUSE_BUTTON_5_DOWN,
                RI_MOUSE_BUTTON_5_UP,
                VK_XBUTTON2 as u32,
            ),
        ] {
            if flags & down_flag != 0 {
                set_down(vkey, true);
            }
            if flags & up_flag != 0 {
                set_down(vkey, false);
            }
        }
    }
}

pub struct InputState {
    swap_buttons: bool,
}

impl InputState {
    pub fn new() -> Self {
        ensure_raw_input();
        // SFML swaps left/right when the user enabled "swap primary and
        // secondary mouse buttons" in the Windows settings.
        let swap_buttons = unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0;
        Self { swap_buttons }
    }

    fn vkey(&self, input: Input) -> u32 {
        match input {
            Input::Key(vkey) => vkey,
            Input::Mouse(button) => {
                (match button {
                    MouseButton::Left => {
                        if self.swap_buttons {
                            VK_RBUTTON
                        } else {
                            VK_LBUTTON
                        }
                    }
                    MouseButton::Right => {
                        if self.swap_buttons {
                            VK_LBUTTON
                        } else {
                            VK_RBUTTON
                        }
                    }
                    MouseButton::Middle => VK_MBUTTON,
                    MouseButton::XButton1 => VK_XBUTTON1,
                    MouseButton::XButton2 => VK_XBUTTON2,
                    // SFML returns false for Mouse::ButtonCount.
                    MouseButton::ButtonCount => return 0,
                }) as u32
            }
        }
    }

    pub fn is_down(&self, input: Input) -> bool {
        let vkey = self.vkey(input);
        if vkey == 0 {
            return false;
        }
        if raw_active() {
            raw_bit(vkey)
        } else {
            vk_down(vkey)
        }
    }

    /// Key-down transitions since the previous call (Raw Input only; the
    /// polling fallback derives them from the pressed-state difference).
    pub fn take_presses(&self, input: Input) -> u32 {
        let vkey = self.vkey(input);
        if raw_active() && vkey != 0 {
            take_raw_presses(vkey)
        } else {
            0
        }
    }
}

/// State of a raw virtual key code; also used by the settings window's
/// capture modes.
pub fn vk_down(vkey: u32) -> bool {
    if vkey == 0 {
        return false;
    }
    if raw_active() {
        raw_bit(vkey)
    } else {
        unsafe { (GetAsyncKeyState(vkey as i32) as u16 & 0x8000) != 0 }
    }
}

#[allow(dead_code)]
fn _assert_hinstance(_: HINSTANCE) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discard_presses_clears_pending_transitions_but_keeps_key_state() {
        set_down(0x5A, true);
        set_down(0x5A, false);
        assert_eq!(take_raw_presses(0x5A), 1);
        set_down(0x5A, true);
        set_down(0x5A, false);
        discard_presses();
        assert_eq!(take_raw_presses(0x5A), 0);
        set_down(0x58, true);
        discard_presses();
        assert!(raw_bit(0x58));
        set_down(0x58, false);
    }
}
