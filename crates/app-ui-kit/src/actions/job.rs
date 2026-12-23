//! One run of something a screen started that takes time.

use crate::state::forms::{Asked, SignForm};
use crate::state::session::Session;
use dioxus::prelude::*;

/// Holds the busy flag of the button that started it, and knows what it was
/// started for: the transaction on the Sign screen, its bytes and the network.
/// Dropping it frees the flag, however the run ends.
///
/// Whether leaving the screen ends the run is where it is spawned: `spawn` ends
/// it with the pane or dialog, `spawn_app_task` lets it go on.
pub struct Job {
    form: SignForm,
    busy: Signal<bool>,
    asked: Asked,
    wire: Option<Vec<u8>>,
}

impl Job {
    /// `None` while another run holds `busy`, or once the pane or dialog `busy`
    /// belongs to is gone.
    pub fn start(session: Session, mut busy: Signal<bool>) -> Option<Self> {
        if busy.try_peek().map_or(true, |busy| *busy) {
            return None;
        }
        busy.set(true);
        let form = session.forms.sign;
        let wire = form.wire.peek().clone();
        Some(Self {
            form,
            busy,
            asked: form.asked(),
            wire,
        })
    }

    /// The transaction it was started for is on screen, on any network, and
    /// maybe with a signature added since.
    pub fn still_on_screen(&self) -> bool {
        self.form.still_on_screen(self.asked.generation)
    }

    /// The same, on the network it was started on.
    pub fn still_asked(&self) -> bool {
        self.form.still_asked(self.asked)
    }

    /// The same, byte for byte: what was made from it can take its place.
    pub fn unchanged(&self) -> bool {
        self.still_asked() && *self.form.wire.peek() == self.wire
    }

    /// Show `why`, if what it is about is still asked.
    pub fn report(&self, why: String) {
        if self.still_asked() {
            let mut error = self.form.error;
            error.set(Some(why));
        }
    }

    /// End it. Answers whether the pane or dialog that started it is still
    /// there to be told: its signals are gone with it.
    pub fn finish(self) -> bool {
        self.busy.try_peek().is_ok()
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        // Checked first: once `busy` is gone, the form can be too.
        if self.busy.try_peek().is_err() {
            return;
        }
        // The form freed its own flag when what this was for left the screen,
        // and another run may hold it by now.
        if self.form.is_own_flag(self.busy) && !self.still_asked() {
            return;
        }
        if let Ok(mut busy) = self.busy.try_write() {
            *busy = false;
        }
    }
}
