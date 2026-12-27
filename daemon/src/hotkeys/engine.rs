// The platform independent part of hotkey handling. Key events go in, and the set of GoXLR
// buttons which should be considered 'pressed' comes out.
//
// Nothing in here should ever log a key code, we see everything the user types.

use anyhow::{Result, bail};
use enumset::EnumSet;
use goxlr_ipc::{Hotkey, HotkeyAction};
use goxlr_usb::buttonstate::Buttons;
use std::collections::BTreeMap;
use tokio::sync::oneshot;

pub const VK_LBUTTON: u16 = 0x01;
pub const VK_RBUTTON: u16 = 0x02;
const VK_ESCAPE: u16 = 0x1B;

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
