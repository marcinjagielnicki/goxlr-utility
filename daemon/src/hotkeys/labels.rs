use goxlr_ipc::Hotkey;

/// A human-readable name for a hotkey, for example `Ctrl + F1`
pub fn label(hotkey: &Hotkey) -> String {
    let mut parts = Vec::new();
    for (held, name) in [
        (hotkey.ctrl, "Ctrl"),
        (hotkey.alt, "Alt"),
        (hotkey.shift, "Shift"),
        (hotkey.win, "Win"),
    ] {
        if held {
            parts.push(name.to_string());
        }
    }
    parts.push(key_name(hotkey.key));
    parts.join(" + ")
}

fn key_name(key: u16) -> String {
    let name = match key {
        0x01 => "Lewy przycisk myszy",
        0x02 => "Prawy przycisk myszy",
        0x04 => "Środkowy przycisk myszy",
        0x05 => "Mysz 4",
        0x06 => "Mysz 5",
        0x08 => "Backspace",
        0x09 => "Tab",
        0x0C => "Num 5 (bez Num Lock)",
        0x0D => "Enter",
        0x10 => "Shift",
        0x11 => "Ctrl",
        0x12 => "Alt",
        0x13 => "Pause",
        0x14 => "Caps Lock",
        0x1B => "Esc",
        0x20 => "Spacja",
        0x21 => "Page Up",
        0x22 => "Page Down",
        0x23 => "End",
        0x24 => "Home",
        0x25 => "Strzałka w lewo",
        0x26 => "Strzałka w górę",
        0x27 => "Strzałka w prawo",
        0x28 => "Strzałka w dół",
        0x2C => "Print Screen",
        0x2D => "Insert",
        0x2E => "Delete",
        0x5B => "Lewy Win",
        0x5C => "Prawy Win",
        0x5D => "Menu",
        0x6A => "Num *",
        0x6B => "Num +",
        0x6D => "Num -",
        0x6E => "Num ,",
        0x6F => "Num /",
        0x90 => "Num Lock",
        0x91 => "Scroll Lock",
        0xA0 => "Lewy Shift",
        0xA1 => "Prawy Shift",
        0xA2 => "Lewy Ctrl",
        0xA3 => "Prawy Ctrl",
        0xA4 => "Lewy Alt",
        0xA5 => "Prawy Alt",
        0xAD => "Wycisz dźwięk",
        0xAE => "Ciszej",
        0xAF => "Głośniej",
        0xB0 => "Następny utwór",
        0xB1 => "Poprzedni utwór",
        0xB2 => "Stop",
        0xB3 => "Odtwarzaj / Pauza",
        // The codes for 0-9 and A-Z match ASCII
        0x30..=0x39 | 0x41..=0x5A => return char::from(key as u8).to_string(),
        0x60..=0x69 => return format!("Num {}", key - 0x60),
        0x70..=0x87 => return format!("F{}", key - 0x6F),
        _ => {
            // Punctuation depends on the keyboard layout
            return layout_name(key).unwrap_or_else(|| format!("Klawisz {key}"));
        }
    };
    name.to_string()
}

#[cfg(windows)]
fn layout_name(key: u16) -> Option<String> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{MAPVK_VK_TO_CHAR, MapVirtualKeyW};

    // The top bit flags a dead key, the low word is the character
    let value = unsafe { MapVirtualKeyW(key as u32, MAPVK_VK_TO_CHAR) } & 0xFFFF;
    char::from_u32(value)
        .filter(|c| !c.is_control() && !c.is_whitespace())
        .map(String::from)
}

#[cfg(not(windows))]
fn layout_name(_key: u16) -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels() {
        let hotkey = |key, ctrl, shift| Hotkey {
            key,
            ctrl,
            shift,
            ..Default::default()
        };
        assert_eq!(label(&hotkey(0x05, false, false)), "Mysz 4");
        assert_eq!(label(&hotkey(0x41, true, true)), "Ctrl + Shift + A");
        assert_eq!(label(&hotkey(0x7C, false, false)), "F13");
        assert_eq!(label(&hotkey(0x65, false, false)), "Num 5");
    }
}
