//! The one way to put a dialog on screen.

use dioxus::prelude::*;

/// Lets each [`Modal`] take the keyboard and give it back (`modal.js`).
/// Called once, by the shell.
pub fn use_modal_keyboard() {
    use_hook(|| {
        let _ = crate::platform::eval(include_str!("../../assets/modal.js"));
    });
}

/// A dialog over the page, or over another dialog. The topmost one has the
/// keyboard: Tab goes round inside it, Escape dismisses it, and what had the
/// keyboard before gets it back once it closes. On opening the keyboard goes
/// to the field marked `autofocus`, else to the dialog itself, so no button is
/// one Enter away.
#[component]
pub fn Modal(
    /// What a screen reader calls it: as a rule its heading, which `children`
    /// draw.
    title: String,
    /// What its own Cancel or Close does. Escape does the same. One that must
    /// not be left now, as that button is disabled, does nothing here.
    on_dismiss: EventHandler<()>,
    /// Whether a press outside it dismisses it too. Android's Back is one.
    #[props(default = true)]
    outside: bool,
    /// Classes beside `modal`.
    #[props(default)]
    class: String,
    /// Classes beside `modal-backdrop`.
    #[props(default)]
    backdrop: &'static str,
    /// `alertdialog` for a question that interrupts.
    #[props(default = "dialog")]
    role: &'static str,
    children: Element,
) -> Element {
    rsx! {
        div {
            class: "modal-backdrop {backdrop}",
            onclick: move |_| {
                if outside {
                    on_dismiss.call(());
                }
            },
            div {
                class: "modal {class}",
                role,
                aria_modal: "true",
                aria_label: "{title}",
                tabindex: "-1",
                // What `modal.js` knows it by.
                "data-modal": "true",
                onclick: move |evt| evt.stop_propagation(),
                onkeydown: move |evt: KeyboardEvent| {
                    if evt.key() != Key::Escape {
                        return;
                    }
                    // A dialog it opened from is not dismissed with it, nor
                    // by a key held down.
                    evt.stop_propagation();
                    evt.prevent_default();
                    if !evt.is_auto_repeating() && !evt.is_composing() {
                        on_dismiss.call(());
                    }
                },
                {children}
            }
        }
    }
}

/// What a dialog does with a key or a press. Where the keyboard goes is
/// `modal.js`, which takes a page: the `dialogs` scenario of
/// `scripts/drive-desktop.mjs` drives it.
#[cfg(test)]
mod tests {
    use super::*;
    use dioxus::dioxus_core::{ElementId, Event, Mutation, Mutations, VirtualDom};
    use dioxus::html::geometry::ClientPoint;
    use dioxus::html::input_data::MouseButtonSet;
    use dioxus::html::{
        set_event_converter, PlatformEventData, SerializedHtmlEventConverter,
        SerializedKeyboardData, SerializedMouseData,
    };
    use std::cell::RefCell;
    use std::rc::Rc;

    type Dismissed = Rc<RefCell<Vec<&'static str>>>;

    /// A dialog drawn inside another, as a wallet's Settings draw theirs.
    fn app(dismissed: Dismissed) -> Element {
        let (under, over) = (dismissed.clone(), dismissed);
        rsx! {
            Modal {
                title: "Settings of Main",
                on_dismiss: move |_| under.borrow_mut().push("under"),
                Modal {
                    title: "Remove Main",
                    role: "alertdialog",
                    outside: false,
                    on_dismiss: move |_| over.borrow_mut().push("over"),
                }
            }
        }
    }

    struct Page {
        dom: VirtualDom,
        drawn: Mutations,
        dismissed: Dismissed,
    }

    impl Page {
        fn new() -> Self {
            set_event_converter(Box::new(SerializedHtmlEventConverter));
            let dismissed = Dismissed::default();
            let mut dom = VirtualDom::new_with_props(app, dismissed.clone());
            let drawn = dom.rebuild_to_vec();
            Self {
                dom,
                drawn,
                dismissed,
            }
        }

        fn attributes(&self, of: &str) -> Vec<String> {
            let mut found: Vec<_> = self
                .drawn
                .edits
                .iter()
                .filter_map(|edit| match edit {
                    Mutation::SetAttribute { name, value, .. } if *name == of => {
                        Some(format!("{value:?}"))
                    }
                    _ => None,
                })
                .collect();
            found.sort();
            found
        }

        /// The dialog called `title`, and the backdrop it is on.
        fn dialog(&self, title: &str) -> (ElementId, ElementId) {
            let dialog = self
                .drawn
                .edits
                .iter()
                .find_map(|edit| match edit {
                    Mutation::SetAttribute {
                        name, value, id, ..
                    } if *name == "aria-label" && format!("{value:?}").contains(title) => Some(*id),
                    _ => None,
                })
                .expect("a dialog of that name");
            // The backdrop's press is listened to right before its dialog's.
            let presses: Vec<_> = self
                .drawn
                .edits
                .iter()
                .filter_map(|edit| match edit {
                    Mutation::NewEventListener { name, id } if name == "click" => Some(*id),
                    _ => None,
                })
                .collect();
            let at = presses.iter().position(|id| *id == dialog).unwrap();
            (dialog, presses[at - 1])
        }

        fn send(&self, name: &str, data: PlatformEventData, to: ElementId) -> Vec<&'static str> {
            let event = Event::new(Rc::new(data) as Rc<dyn std::any::Any>, true);
            self.dom.runtime().handle_event(name, event, to);
            self.dismissed.take()
        }

        fn key(&self, key: Key, held: bool, to: ElementId) -> Vec<&'static str> {
            let data = SerializedKeyboardData::new(
                key,
                Code::Escape,
                Location::Standard,
                held,
                Modifiers::empty(),
                false,
            );
            self.send("keydown", PlatformEventData::new(Box::new(data)), to)
        }

        fn press(&self, to: ElementId) -> Vec<&'static str> {
            let data = SerializedMouseData::new(
                None,
                MouseButtonSet::empty(),
                dioxus::html::geometry::Coordinates::new(
                    Default::default(),
                    ClientPoint::default(),
                    Default::default(),
                    Default::default(),
                ),
                Modifiers::empty(),
            );
            self.send("click", PlatformEventData::new(Box::new(data)), to)
        }
    }

    #[test]
    fn escape_dismisses_only_the_dialog_it_was_pressed_in() {
        let page = Page::new();
        let (over, _) = page.dialog("Remove Main");
        let (under, _) = page.dialog("Settings of Main");
        assert_eq!(page.key(Key::Escape, false, over), ["over"]);
        assert_eq!(page.key(Key::Escape, false, under), ["under"]);
        // Held down, it does not go on through the dialogs under it.
        assert!(page.key(Key::Escape, true, over).is_empty());
        assert!(page.key(Key::Enter, false, over).is_empty());
    }

    #[test]
    fn a_press_outside_dismisses_unless_told_not_to() {
        let page = Page::new();
        let (dialog, backdrop) = page.dialog("Settings of Main");
        assert!(page.press(dialog).is_empty());
        assert_eq!(page.press(backdrop), ["under"]);
        // Nor does it reach the dialog under it.
        let (_, backdrop) = page.dialog("Remove Main");
        assert!(page.press(backdrop).is_empty());
    }

    #[test]
    fn it_says_what_it_is_and_what_it_is_called() {
        let page = Page::new();
        assert_eq!(
            page.attributes("aria-label"),
            [r#"Text("Remove Main")"#, r#"Text("Settings of Main")"#]
        );
        assert_eq!(
            page.attributes("role"),
            [r#"Text("alertdialog")"#, r#"Text("dialog")"#]
        );
    }
}
