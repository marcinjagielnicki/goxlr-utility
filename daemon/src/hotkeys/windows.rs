// Listens for keyboard and mouse input using Raw Input. Unlike a low level hook, this doesn't sit
// between the hardware and other applications, so it can't add input latency to games.

use super::HotkeyHandle;
use super::engine::Modifiers;
use anyhow::{Result, bail};
use log::{debug, error};
use std::mem::{self, MaybeUninit};
use std::thread;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, MAPVK_VSC_TO_VK_EX, MapVirtualKeyW, VK_CONTROL, VK_LCONTROL, VK_LMENU,
    VK_LWIN, VK_MBUTTON, VK_MENU, VK_RCONTROL, VK_RMENU, VK_RWIN, VK_SHIFT, VK_XBUTTON1,
    VK_XBUTTON2,
};
use windows::Win32::UI::Input::{
    GetRawInputData, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER, RAWKEYBOARD, RAWMOUSE,
    RID_INPUT, RIDEV_INPUTSINK, RIM_TYPEKEYBOARD, RIM_TYPEMOUSE, RegisterRawInputDevices,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DispatchMessageW, GetMessageW, HWND_MESSAGE, KillTimer, MSG, SetTimer,
    WINDOW_EX_STYLE, WINDOW_STYLE, WM_INPUT, WM_TIMER,
};
use windows::core::w;

use super::engine::{VK_LBUTTON, VK_RBUTTON};

const HELD_CHECK_TIMER: usize = 1;
const HELD_CHECK_MS: u32 = 100;

// RAWKEYBOARD.Flags
const KEY_BREAK: u16 = 0x01;
const KEY_E0: u16 = 0x02;

// VKey for the filler events which are part of an extended key sequence
const FAKE_KEY: u16 = 0xFF;

// RAWMOUSE.usButtonFlags, as (Down, Up, Key)
const MOUSE_BUTTONS: [(u16, u16, u16); 5] = [
    (0x0001, 0x0002, VK_LBUTTON),
    (0x0004, 0x0008, VK_RBUTTON),
    (0x0010, 0x0020, VK_MBUTTON.0),
    (0x0040, 0x0080, VK_XBUTTON1.0),
    (0x0100, 0x0200, VK_XBUTTON2.0),
];

pub fn spawn(handle: HotkeyHandle) {
    // This thread is never joined, it ends along with the process.
    let result = thread::Builder::new()
        .name("hotkeys".into())
        .spawn(move || {
            if let Err(error) = listen(&handle) {
                error!("Hotkeys are unavailable: {error}");
            }
        });
    if let Err(error) = result {
        error!("Unable to start the hotkey thread: {error}");
    }
}

fn listen(handle: &HotkeyHandle) -> Result<()> {
    let window = create_window()?;
    debug!("Listening for Hotkeys");

    let mut message = MSG::default();
    loop {
        match unsafe { GetMessageW(&mut message, None, 0, 0) }.0 {
            0 => return Ok(()),
            -1 => bail!(windows::core::Error::from_thread()),
            _ => {}
        }

        match message.message {
            WM_INPUT => {
                if let Some(input) = read_input(HRAWINPUT(message.lParam.0 as *mut _)) {
                    handle_input(handle, window, &input);
                }
            }
            WM_TIMER if message.wParam.0 == HELD_CHECK_TIMER => check_held(handle, window),
            _ => {}
        }

        // Raw Input requires the default handler to run so it can clean up
        unsafe { DispatchMessageW(&message) };
    }
}

fn create_window() -> Result<HWND> {
    unsafe {
        // A message-only window using a built-in class, all messages are handled in the loop above
        let window = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("STATIC"),
            w!("GoXLR Utility Hotkeys"),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            None,
            None,
        )?;

        // Usage page 1 is 'Generic Desktop', where 2 is a Mouse, and 6 is a Keyboard
        let devices = [2, 6].map(|usage| RAWINPUTDEVICE {
            usUsagePage: 1,
            usUsage: usage,
            dwFlags: RIDEV_INPUTSINK,
            hwndTarget: window,
        });
        RegisterRawInputDevices(&devices, mem::size_of::<RAWINPUTDEVICE>() as u32)?;
        Ok(window)
    }
}

fn read_input(handle: HRAWINPUT) -> Option<RAWINPUT> {
    // Keyboard and mouse input always fits in RAWINPUT, only other HID devices need more space.
    let mut input = MaybeUninit::<RAWINPUT>::zeroed();
    let mut size = mem::size_of::<RAWINPUT>() as u32;
    let read = unsafe {
        GetRawInputData(
            handle,
            RID_INPUT,
            Some(input.as_mut_ptr().cast()),
            &mut size,
            mem::size_of::<RAWINPUTHEADER>() as u32,
        )
    };

    // RAWINPUT is plain data, so is valid when zeroed
    (read != 0 && read != u32::MAX).then(|| unsafe { input.assume_init() })
}

fn handle_input(handle: &HotkeyHandle, window: HWND, input: &RAWINPUT) {
    // dwType tells us which member of the union is present
    if input.header.dwType == RIM_TYPEKEYBOARD.0 {
        let keyboard = unsafe { &input.data.keyboard };
        if let Some(key) = keyboard_key(keyboard) {
            on_key(handle, window, key, keyboard.Flags & KEY_BREAK == 0);
        }
    } else if input.header.dwType == RIM_TYPEMOUSE.0 {
        for (key, pressed) in mouse_buttons(unsafe { &input.data.mouse }) {
            on_key(handle, window, key, pressed);
        }
    }
}

fn keyboard_key(keyboard: &RAWKEYBOARD) -> Option<u16> {
    let extended = keyboard.Flags & KEY_E0 != 0;
    let key = keyboard.VKey;
    if key == 0 || key >= FAKE_KEY {
        return None;
    }

    // Raw Input doesn't say which side a modifier is on, but we can work it out.
    Some(if key == VK_SHIFT.0 {
        match unsafe { MapVirtualKeyW(keyboard.MakeCode as u32, MAPVK_VSC_TO_VK_EX) } {
            0 => key,
            sided => sided as u16,
        }
    } else if key == VK_CONTROL.0 {
        if extended {
            VK_RCONTROL.0
        } else {
            VK_LCONTROL.0
        }
    } else if key == VK_MENU.0 {
        if extended { VK_RMENU.0 } else { VK_LMENU.0 }
    } else {
        key
    })
}

fn mouse_buttons(mouse: &RAWMOUSE) -> impl Iterator<Item = (u16, bool)> {
    let flags = unsafe { mouse.Anonymous.Anonymous.usButtonFlags };
    MOUSE_BUTTONS.into_iter().flat_map(move |(down, up, key)| {
        let pressed = (flags & down != 0).then_some((key, true));
        let released = (flags & up != 0).then_some((key, false));
        pressed.into_iter().chain(released)
    })
}

fn on_key(handle: &HotkeyHandle, window: HWND, key: u16, pressed: bool) {
    let modifiers = Modifiers {
        ctrl: is_down(VK_CONTROL.0),
        alt: is_down(VK_MENU.0),
        shift: is_down(VK_SHIFT.0),
        win: is_down(VK_LWIN.0) || is_down(VK_RWIN.0),
    };

    let changed = handle.update(|engine| engine.on_key(key, pressed, modifiers));
    if changed && pressed {
        unsafe { SetTimer(Some(window), HELD_CHECK_TIMER, HELD_CHECK_MS, None) };
    }
}

/// We aren't told about a key being released if (for example) a UAC prompt or a window running as
/// administrator has taken focus, so while something is held make sure that it really still is.
fn check_held(handle: &HotkeyHandle, window: HWND) {
    let held: Vec<u16> = handle.engine().held_keys().collect();
    if held.is_empty() {
        let _ = unsafe { KillTimer(Some(window), HELD_CHECK_TIMER) };
        return;
    }

    for key in held.into_iter().filter(|key| !is_down(*key)) {
        handle.update(|engine| engine.on_key(key, false, Modifiers::default()));
    }
}

fn is_down(key: u16) -> bool {
    // The top bit is set while the key is down, which makes the value negative
    unsafe { GetAsyncKeyState(key as i32) < 0 }
}
