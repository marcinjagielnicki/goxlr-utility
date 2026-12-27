// Global keyboard and mouse hotkeys. These behave as if the matching button on the GoXLR was
// pressed, so all the existing hold / toggle / 'mute to' configuration applies to them.

use anyhow::{Result, anyhow, bail};
use enumset::EnumSet;
use goxlr_ipc::{Hotkey, HotkeyBinding, HotkeyStatus};
use goxlr_usb::buttonstate::Buttons;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::sync::oneshot;
use tokio::time::timeout;

pub use engine::{Bindings, validate};
pub use labels::label;

// Only Windows has a listener feeding events in
#[cfg_attr(not(windows), allow(dead_code))]
mod engine;
mod labels;
#[cfg(windows)]
mod windows;

pub const SUPPORTED: bool = cfg!(windows);
const CAPTURE_TIMEOUT: Duration = Duration::from_secs(10);

/// Receives the full set of buttons held by hotkeys, each time it changes.
pub type HotkeyReceiver = UnboundedReceiver<EnumSet<Buttons>>;

#[derive(Clone)]
pub struct HotkeyHandle {
    engine: Arc<Mutex<engine::HotkeyEngine>>,
    sender: UnboundedSender<EnumSet<Buttons>>,
}

impl HotkeyHandle {
    pub fn new(bindings: Bindings) -> (Self, HotkeyReceiver) {
        let (sender, receiver) = unbounded_channel();
        let handle = Self {
            engine: Arc::new(Mutex::new(engine::HotkeyEngine::new(bindings))),
            sender,
        };
        (handle, receiver)
    }

    /// Starts listening for input, does nothing on unsupported platforms.
    pub fn spawn_listener(&self) {
        #[cfg(windows)]
        windows::spawn(self.clone());
    }

    pub fn set_bindings(&self, bindings: Bindings) {
        self.update(|engine| engine.set_bindings(bindings));
    }

    /// Lets go of anything being held, for when we may not see the key being released.
    pub fn release_all(&self) {
        self.update(|engine| engine.release_all());
    }

    /// Waits for the user to press a hotkey, returns None if they cancel or do nothing.
    pub async fn capture(&self) -> Result<Option<Hotkey>> {
        if !SUPPORTED {
            bail!("Skróty nie są obsługiwane w tym systemie");
        }

        let (tx, rx) = oneshot::channel();
        let mut id = 0;
        self.update(|engine| {
            let (capture_id, change) = engine.start_capture(tx);
            id = capture_id;
            change
        });

        // Hotkeys are paused during capture, so always end it when we're done. This won't notice the
        // browser disconnecting, so the page calls abort_capture when it's closed.
        let _guard = CaptureGuard { handle: self, id };
        match timeout(CAPTURE_TIMEOUT, rx).await {
            Ok(result) => {
                result.map_err(|_| anyhow!("Rozpoczęto ustawianie skrótu w innym miejscu"))
            }
            Err(_) => Ok(None),
        }
    }

    /// Ends any capture in progress, as if the user cancelled it.
    pub fn abort_capture(&self) {
        self.engine().abort_capture();
    }

    fn update(
        &self,
        apply: impl FnOnce(&mut engine::HotkeyEngine) -> Option<EnumSet<Buttons>>,
    ) -> bool {
        // Send while holding the lock, so changes can't arrive out of order.
        let mut engine = self.engine();
        let change = apply(&mut engine);
        if let Some(buttons) = change {
            let _ = self.sender.send(buttons);
        }
        change.is_some()
    }

    fn engine(&self) -> MutexGuard<'_, engine::HotkeyEngine> {
        self.engine.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

struct CaptureGuard<'a> {
    handle: &'a HotkeyHandle,
    id: u64,
}

impl Drop for CaptureGuard<'_> {
    fn drop(&mut self) {
        self.handle.engine().cancel_capture(self.id);
    }
}

pub fn status(bindings: &Bindings) -> HotkeyStatus {
    HotkeyStatus {
        supported: SUPPORTED,
        bindings: bindings
            .iter()
            .map(|(action, hotkey)| {
                let binding = HotkeyBinding {
                    hotkey: *hotkey,
                    label: label(hotkey),
                };
                (*action, binding)
            })
            .collect(),
    }
}
