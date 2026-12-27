use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// The GoXLR buttons which can be driven by a global hotkey.
#[derive(Debug, Copy, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub enum HotkeyAction {
    Cough,
    FaderA,
    FaderB,
    FaderC,
    FaderD,
}

/// A key or mouse button, `key` is a Windows Virtual-Key code (these cover mouse buttons too).
#[derive(Debug, Default, Copy, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Hotkey {
    pub key: u16,
    #[serde(default)]
    pub ctrl: bool,
    #[serde(default)]
    pub alt: bool,
    #[serde(default)]
    pub shift: bool,
    #[serde(default)]
    pub win: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HotkeyBinding {
    pub hotkey: Hotkey,
    pub label: String,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HotkeyStatus {
    /// Whether the daemon is able to listen for hotkeys on this platform
    pub supported: bool,
    pub bindings: BTreeMap<HotkeyAction, HotkeyBinding>,
}
