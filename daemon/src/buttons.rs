use enumset::EnumSet;
use goxlr_usb::buttonstate::Buttons;

/// Merges the buttons pressed on the GoXLR with those pressed via hotkeys, so that a button is
/// only released once nothing is holding it.
#[derive(Debug, Default)]
pub struct ButtonSources {
    hardware: EnumSet<Buttons>,
    hotkeys: EnumSet<Buttons>,
    handled: EnumSet<Buttons>,
}

impl ButtonSources {
    pub fn set_hardware(&mut self, buttons: EnumSet<Buttons>) {
        self.hardware = buttons;
    }

    pub fn set_hotkeys(&mut self, buttons: EnumSet<Buttons>) {
        self.hotkeys = buttons;
    }

    /// The buttons which are down, as of the last call to `take_changes`
    pub fn held(&self) -> EnumSet<Buttons> {
        self.handled
    }

    /// Returns the buttons (pressed, released) since the last call
    pub fn take_changes(&mut self) -> (EnumSet<Buttons>, EnumSet<Buttons>) {
        let current = self.hardware | self.hotkeys;
        let previous = std::mem::replace(&mut self.handled, current);
        (current - previous, previous - current)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: EnumSet<Buttons> = EnumSet::empty();

    #[test]
    fn either_source_presses_and_releases() {
        let cough = EnumSet::only(Buttons::MicrophoneMute);
        let mut sources = ButtonSources::default();

        sources.set_hotkeys(cough);
        assert_eq!(sources.take_changes(), (cough, NONE));
        assert_eq!(sources.take_changes(), (NONE, NONE));
        sources.set_hotkeys(NONE);
        assert_eq!(sources.take_changes(), (NONE, cough));

        sources.set_hardware(cough);
        assert_eq!(sources.take_changes(), (cough, NONE));
        assert_eq!(sources.held(), cough);
    }

    #[test]
    fn button_stays_down_until_both_release() {
        let cough = EnumSet::only(Buttons::MicrophoneMute);
        let mut sources = ButtonSources::default();

        sources.set_hardware(cough);
        sources.take_changes();
        sources.set_hotkeys(cough);
        assert_eq!(sources.take_changes(), (NONE, NONE));
        sources.set_hardware(NONE);
        assert_eq!(sources.take_changes(), (NONE, NONE));
        sources.set_hotkeys(NONE);
        assert_eq!(sources.take_changes(), (NONE, cough));
    }
}
