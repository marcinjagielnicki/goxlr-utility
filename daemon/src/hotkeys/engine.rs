// The platform independent part of hotkey handling. Key events go in, and the set of GoXLR
// buttons which should be considered 'pressed' comes out.
//
// Nothing in here should ever log a key code, we see everything the user types.

use anyhow::{Result, bail};
use enumset::EnumSet;
use goxlr_ipc::{Hotkey, HotkeyAction};
use goxlr_usb::buttonstate::Buttons;
use std::collections::{BTreeMap, HashMap};
use std::time::{Duration, Instant};
use tokio::sync::oneshot;

pub const VK_LBUTTON: u16 = 0x01;
pub const VK_RBUTTON: u16 = 0x02;
const VK_ESCAPE: u16 = 0x1B;
const VK_LWIN: u16 = 0x5B;
const VK_RWIN: u16 = 0x5C;
const VK_LSHIFT: u16 = 0xA0;
const VK_RSHIFT: u16 = 0xA1;
const VK_LCONTROL: u16 = 0xA2;
const VK_RCONTROL: u16 = 0xA3;
const VK_LMENU: u16 = 0xA4;
const VK_RMENU: u16 = 0xA5;

// (Scan Code, Key, Key without Num Lock)
const NUMPAD: [(u16, u16, u16); 11] = [
    (0x47, 0x67, 0x24),
    (0x48, 0x68, 0x26),
    (0x49, 0x69, 0x21),
    (0x4B, 0x64, 0x25),
    (0x4C, 0x65, 0x0C),
    (0x4D, 0x66, 0x27),
    (0x4F, 0x61, 0x23),
    (0x50, 0x62, 0x28),
    (0x51, 0x63, 0x22),
    (0x52, 0x60, 0x2D),
    (0x53, 0x6E, 0x2E),
];

pub type Bindings = BTreeMap<HotkeyAction, Hotkey>;

/// Resolves to None if the user cancelled.
pub type CaptureSender = oneshot::Sender<Option<Hotkey>>;

#[derive(Debug, Default, Copy, Clone, PartialEq, Eq)]
pub struct Modifiers {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
}

/// Macros can press and release a whole combination before we've handled the first event, so the
/// live state of a modifier isn't enough. This remembers modifiers which were pressed moments ago,
/// and expires them so that a release we never saw can't leave one stuck.
#[derive(Default)]
pub struct RecentModifiers {
    pressed: HashMap<u16, Instant>,
}

impl RecentModifiers {
    const EXPIRY: Duration = Duration::from_millis(100);

    pub fn on_key(&mut self, key: u16, pressed: bool, now: Instant) {
        if !pressed {
            self.pressed.remove(&key);
        } else if is_modifier(key) {
            self.pressed.insert(key, now);
        }
    }

    /// Combines recent presses with the live state of each key
    pub fn current(&self, now: Instant, is_down: impl Fn(u16) -> bool) -> Modifiers {
        let held = |key| {
            is_down(key)
                || self
                    .pressed
                    .get(&key)
                    .is_some_and(|time| now.duration_since(*time) < Self::EXPIRY)
        };

        // Windows reports AltGr as Left Ctrl + Right Alt, which shouldn't count as Ctrl
        let right_alt = held(VK_RMENU);
        Modifiers {
            ctrl: held(VK_RCONTROL) || (held(VK_LCONTROL) && !right_alt),
            alt: held(VK_LMENU) || right_alt,
            shift: held(VK_LSHIFT) || held(VK_RSHIFT),
            win: held(VK_LWIN) || held(VK_RWIN),
        }
    }
}

/// The number pad reports different keys depending on Shift and Num Lock, so use the scan code to
/// get the same one every time.
pub fn numpad_key(scan_code: u16, extended: bool) -> Option<u16> {
    // With the extended flag, these are the dedicated arrow / navigation keys
    if extended {
        return None;
    }
    NUMPAD
        .iter()
        .find(|(code, _, _)| *code == scan_code)
        .map(|(_, key, _)| *key)
}

/// The key that's reported in place of a number pad key when Num Lock isn't in effect
pub fn numpad_alternative(key: u16) -> Option<u16> {
    NUMPAD
        .iter()
        .find(|(_, numpad, _)| *numpad == key)
        .map(|(_, _, alternative)| *alternative)
}

struct Capture {
    id: u64,
    candidate: Option<Hotkey>,
    sender: CaptureSender,
}

#[derive(Default)]
pub struct HotkeyEngine {
    bindings: Bindings,

    // Actions currently being held, and the key that's holding them
    active: BTreeMap<HotkeyAction, u16>,

    capture: Option<Capture>,
    next_capture_id: u64,
}

impl HotkeyEngine {
    pub fn new(bindings: Bindings) -> Self {
        Self {
            bindings,
            ..Default::default()
        }
    }

    /// Handles a key changing state, returns the new set of pressed buttons if it changed.
    pub fn on_key(&mut self, key: u16, pressed: bool, mods: Modifiers) -> Option<EnumSet<Buttons>> {
        if self.capture.is_some() {
            self.capture_key(key, pressed, mods);
            return None;
        }

        if !pressed {
            let before = self.active.len();
            self.active.retain(|_, held| *held != key);
            return (self.active.len() != before).then(|| self.pressed_buttons());
        }

        // Windows repeats key down events while a key is held
        if self.held_keys().any(|held| held == key) {
            return None;
        }

        // Extra modifiers are fine (Shift is often held in games), but if multiple bindings share
        // this key, the one needing the most modifiers is the one the user meant.
        let action = self
            .bindings
            .iter()
            .filter(|(_, hotkey)| hotkey.key == key && modifiers_held(hotkey, mods))
            .max_by_key(|(_, hotkey)| modifier_count(hotkey))
            .map(|(action, _)| *action)?;

        self.active.insert(action, key);
        Some(self.pressed_buttons())
    }

    /// The keys which are currently holding an action
    pub fn held_keys(&self) -> impl Iterator<Item = u16> + '_ {
        self.active.values().copied()
    }

    pub fn set_bindings(&mut self, bindings: Bindings) -> Option<EnumSet<Buttons>> {
        self.bindings = bindings;
        self.release_all()
    }

    pub fn release_all(&mut self) -> Option<EnumSet<Buttons>> {
        if self.active.is_empty() {
            return None;
        }
        self.active.clear();
        Some(EnumSet::empty())
    }

    /// Reports the next hotkey pressed to `sender`. No actions trigger until it's done.
    pub fn start_capture(&mut self, sender: CaptureSender) -> (u64, Option<EnumSet<Buttons>>) {
        let id = self.next_capture_id;
        self.next_capture_id += 1;

        // Any existing capture is dropped here, which its receiver sees as an error
        self.capture = Some(Capture {
            id,
            candidate: None,
            sender,
        });
        (id, self.release_all())
    }

    /// Does nothing if the capture has completed, or been replaced by a newer one.
    pub fn cancel_capture(&mut self, id: u64) {
        self.capture.take_if(|capture| capture.id == id);
    }

    /// Ends any capture, reporting it as cancelled by the user.
    pub fn abort_capture(&mut self) {
        self.finish_capture(None);
    }

    fn capture_key(&mut self, key: u16, pressed: bool, mods: Modifiers) {
        let Some(capture) = &mut self.capture else {
            return;
        };

        if pressed {
            if key == VK_ESCAPE {
                self.finish_capture(None);
                return;
            }

            // A lone modifier is a valid hotkey, so it's a candidate until something else is
            // pressed alongside it.
            let mods = if is_modifier(key) {
                Modifiers::default()
            } else {
                mods
            };
            let hotkey = Hotkey {
                key,
                ctrl: mods.ctrl,
                alt: mods.alt,
                shift: mods.shift,
                win: mods.win,
            };
            if !is_bare_click(&hotkey) {
                capture.candidate = Some(hotkey);
            }
            return;
        }

        // We finish on release, otherwise key repeat could immediately trigger the new binding.
        if let Some(candidate) = capture.candidate
            && candidate.key == key
        {
            self.finish_capture(Some(candidate));
        }
    }

    fn finish_capture(&mut self, result: Option<Hotkey>) {
        if let Some(capture) = self.capture.take() {
            let _ = capture.sender.send(result);
        }
    }

    fn pressed_buttons(&self) -> EnumSet<Buttons> {
        self.active.keys().map(|action| button(*action)).collect()
    }
}

/// Checks whether a hotkey can be assigned to an action
pub fn validate(bindings: &Bindings, action: HotkeyAction, hotkey: &Hotkey) -> Result<()> {
    if hotkey.key == 0 || hotkey.key > 0xFE {
        bail!("Nieprawidłowy klawisz");
    }
    if is_bare_click(hotkey) {
        bail!("Lewy i prawy przycisk myszy wymagają klawisza Ctrl, Alt, Shift lub Win");
    }
    if bindings
        .iter()
        .any(|(other, existing)| *other != action && existing == hotkey)
    {
        bail!("Ten skrót jest już przypisany do innej akcji");
    }
    Ok(())
}

fn button(action: HotkeyAction) -> Buttons {
    match action {
        HotkeyAction::Cough => Buttons::MicrophoneMute,
        HotkeyAction::FaderA => Buttons::Fader1Mute,
        HotkeyAction::FaderB => Buttons::Fader2Mute,
        HotkeyAction::FaderC => Buttons::Fader3Mute,
        HotkeyAction::FaderD => Buttons::Fader4Mute,
    }
}

fn modifiers_held(hotkey: &Hotkey, mods: Modifiers) -> bool {
    (!hotkey.ctrl || mods.ctrl)
        && (!hotkey.alt || mods.alt)
        && (!hotkey.shift || mods.shift)
        && (!hotkey.win || mods.win)
}

fn modifier_count(hotkey: &Hotkey) -> usize {
    [hotkey.ctrl, hotkey.alt, hotkey.shift, hotkey.win]
        .into_iter()
        .filter(|held| *held)
        .count()
}

fn is_bare_click(hotkey: &Hotkey) -> bool {
    matches!(hotkey.key, VK_LBUTTON | VK_RBUTTON) && modifier_count(hotkey) == 0
}

fn is_modifier(key: u16) -> bool {
    // Shift, Ctrl, Alt, then Left / Right Win, then the Left / Right variants of the first three
    matches!(key, 0x10..=0x12 | 0x5B | 0x5C | 0xA0..=0xA5)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MOUSE_4: u16 = 0x05;
    const F1: u16 = 0x70;
    const F13: u16 = 0x7C;
    const LEFT_CTRL: u16 = 0xA2;
    const RIGHT_CTRL: u16 = 0xA3;

    const NONE: Modifiers = Modifiers {
        ctrl: false,
        alt: false,
        shift: false,
        win: false,
    };
    const CTRL: Modifiers = Modifiers { ctrl: true, ..NONE };
    const SHIFT: Modifiers = Modifiers {
        shift: true,
        ..NONE
    };

    fn key(key: u16) -> Hotkey {
        Hotkey {
            key,
            ..Default::default()
        }
    }

    fn ctrl(key: u16) -> Hotkey {
        Hotkey {
            key,
            ctrl: true,
            ..Default::default()
        }
    }

    fn engine(bindings: &[(HotkeyAction, Hotkey)]) -> HotkeyEngine {
        HotkeyEngine::new(bindings.iter().copied().collect())
    }

    fn cough() -> Option<EnumSet<Buttons>> {
        Some(EnumSet::only(Buttons::MicrophoneMute))
    }

    fn released() -> Option<EnumSet<Buttons>> {
        Some(EnumSet::empty())
    }

    #[test]
    fn press_and_release() {
        let mut engine = engine(&[(HotkeyAction::Cough, key(MOUSE_4))]);
        assert_eq!(engine.on_key(F1, true, NONE), None);
        assert_eq!(engine.on_key(MOUSE_4, true, NONE), cough());
        assert_eq!(engine.on_key(F1, false, NONE), None);
        assert_eq!(engine.on_key(MOUSE_4, false, NONE), released());
    }

    #[test]
    fn repeats_are_ignored() {
        let mut engine = engine(&[(HotkeyAction::Cough, key(F13))]);
        assert_eq!(engine.on_key(F13, true, NONE), cough());
        assert_eq!(engine.on_key(F13, true, NONE), None);
        assert_eq!(engine.on_key(F13, true, NONE), None);
        assert_eq!(engine.on_key(F13, false, NONE), released());
    }

    #[test]
    fn extra_modifiers_do_not_block() {
        let mut engine = engine(&[(HotkeyAction::Cough, key(MOUSE_4))]);
        assert_eq!(engine.on_key(MOUSE_4, true, SHIFT), cough());
    }

    #[test]
    fn required_modifiers_must_be_held() {
        let mut engine = engine(&[(HotkeyAction::Cough, ctrl(F1))]);
        assert_eq!(engine.on_key(F1, true, NONE), None);
        assert_eq!(engine.on_key(F1, true, SHIFT), None);
        assert_eq!(engine.on_key(F1, true, CTRL), cough());
    }

    #[test]
    fn releasing_modifier_first_keeps_action_held() {
        let mut engine = engine(&[(HotkeyAction::Cough, ctrl(F1))]);
        assert_eq!(engine.on_key(F1, true, CTRL), cough());
        assert_eq!(engine.on_key(LEFT_CTRL, false, NONE), None);
        assert_eq!(engine.on_key(F1, true, NONE), None);
        assert_eq!(engine.on_key(F1, false, NONE), released());
    }

    #[test]
    fn most_specific_binding_wins() {
        let mut engine = engine(&[
            (HotkeyAction::Cough, key(F1)),
            (HotkeyAction::FaderA, ctrl(F1)),
        ]);
        assert_eq!(
            engine.on_key(F1, true, CTRL),
            Some(EnumSet::only(Buttons::Fader1Mute))
        );
        assert_eq!(engine.on_key(F1, false, CTRL), released());
        assert_eq!(engine.on_key(F1, true, NONE), cough());
    }

    #[test]
    fn multiple_actions_can_be_held() {
        let mut engine = engine(&[
            (HotkeyAction::Cough, key(F1)),
            (HotkeyAction::FaderD, key(F13)),
        ]);
        engine.on_key(F1, true, NONE);
        assert_eq!(
            engine.on_key(F13, true, NONE),
            Some(Buttons::MicrophoneMute | Buttons::Fader4Mute)
        );
        assert_eq!(engine.on_key(F13, false, NONE), cough());
    }

    #[test]
    fn rebinding_and_release_all_let_go() {
        let mut engine = engine(&[(HotkeyAction::Cough, key(F1))]);
        assert_eq!(engine.release_all(), None);

        engine.on_key(F1, true, NONE);
        assert_eq!(engine.release_all(), released());
        assert_eq!(engine.on_key(F1, false, NONE), None);

        engine.on_key(F1, true, NONE);
        assert_eq!(engine.set_bindings(Bindings::new()), released());
        assert_eq!(engine.on_key(F1, true, NONE), None);
    }

    #[test]
    fn capture_reports_on_release_without_triggering() {
        let mut engine = engine(&[(HotkeyAction::Cough, key(F1))]);
        let (tx, mut rx) = oneshot::channel();
        engine.start_capture(tx);

        assert_eq!(engine.on_key(F1, true, NONE), None);
        assert!(rx.try_recv().is_err());
        assert_eq!(engine.on_key(F1, false, NONE), None);
        assert_eq!(rx.try_recv(), Ok(Some(key(F1))));

        assert_eq!(engine.on_key(F1, true, NONE), cough());
    }

    #[test]
    fn capture_handles_modifiers() {
        let mut engine = engine(&[]);

        let (tx, mut rx) = oneshot::channel();
        engine.start_capture(tx);
        engine.on_key(LEFT_CTRL, true, CTRL);
        engine.on_key(F1, true, CTRL);
        engine.on_key(LEFT_CTRL, false, NONE);
        engine.on_key(F1, false, NONE);
        assert_eq!(rx.try_recv(), Ok(Some(ctrl(F1))));

        let (tx, mut rx) = oneshot::channel();
        engine.start_capture(tx);
        engine.on_key(RIGHT_CTRL, true, CTRL);
        engine.on_key(RIGHT_CTRL, false, NONE);
        assert_eq!(rx.try_recv(), Ok(Some(key(RIGHT_CTRL))));
    }

    #[test]
    fn capture_ignores_bare_clicks_and_stops_on_escape() {
        let mut engine = engine(&[]);
        let (tx, mut rx) = oneshot::channel();
        engine.start_capture(tx);
        engine.on_key(VK_LBUTTON, true, NONE);
        engine.on_key(VK_LBUTTON, false, NONE);
        assert!(rx.try_recv().is_err());
        engine.on_key(VK_ESCAPE, true, NONE);
        assert_eq!(rx.try_recv(), Ok(None));
    }

    #[test]
    fn capture_releases_held_actions_and_can_be_cancelled() {
        let mut engine = engine(&[(HotkeyAction::Cough, key(F1))]);
        engine.on_key(F1, true, NONE);

        let (first, change) = engine.start_capture(oneshot::channel().0);
        assert_eq!(change, released());
        let (second, _) = engine.start_capture(oneshot::channel().0);

        // Cancelling the replaced capture must not touch the current one
        engine.cancel_capture(first);
        assert_eq!(engine.on_key(F1, true, NONE), None);
        engine.cancel_capture(second);
        assert_eq!(engine.on_key(F1, true, NONE), cough());
    }

    #[test]
    fn aborted_capture_resumes_hotkeys() {
        let mut engine = engine(&[(HotkeyAction::Cough, key(F1))]);
        let (tx, mut rx) = oneshot::channel();
        engine.start_capture(tx);
        engine.abort_capture();
        assert_eq!(rx.try_recv(), Ok(None));
        assert_eq!(engine.on_key(F1, true, NONE), cough());
    }

    #[test]
    fn modifiers_combine_live_and_recent_state() {
        let start = Instant::now();
        let mut recent = RecentModifiers::default();
        let up = |_| false;

        // Already released by the time we look, but the release hasn't been handled yet
        recent.on_key(LEFT_CTRL, true, start);
        assert_eq!(recent.current(start, up), CTRL);

        // We never saw a release
        assert_eq!(recent.current(start + Duration::from_secs(1), up), NONE);

        recent.on_key(LEFT_CTRL, false, start);
        assert_eq!(recent.current(start, up), NONE);
        assert_eq!(recent.current(start, |key| key == VK_RSHIFT), SHIFT);
    }

    #[test]
    fn alt_gr_is_not_ctrl() {
        let recent = RecentModifiers::default();
        let mods = recent.current(Instant::now(), |key| matches!(key, LEFT_CTRL | VK_RMENU));
        assert!(mods.alt && !mods.ctrl);
    }

    #[test]
    fn numpad_keys_are_stable() {
        assert_eq!(numpad_key(0x4B, false), Some(0x64));
        assert_eq!(numpad_key(0x4B, true), None);
        assert_eq!(numpad_key(0x1E, false), None);
        assert_eq!(numpad_alternative(0x64), Some(0x25));
        assert_eq!(numpad_alternative(F1), None);
    }

    #[test]
    fn validation() {
        let bindings = Bindings::from([(HotkeyAction::Cough, key(F1))]);
        let check = |action, hotkey| validate(&bindings, action, &hotkey).is_ok();

        assert!(check(HotkeyAction::Cough, key(F1)));
        assert!(!check(HotkeyAction::FaderA, key(F1)));
        assert!(check(HotkeyAction::FaderA, ctrl(F1)));
        assert!(!check(HotkeyAction::FaderA, key(VK_LBUTTON)));
        assert!(!check(HotkeyAction::FaderA, key(VK_RBUTTON)));
        assert!(check(HotkeyAction::FaderA, ctrl(VK_RBUTTON)));
        assert!(!check(HotkeyAction::FaderA, key(0)));
    }
}
