//! What only the online desktop shell wires up: a core that raises OS toasts
//! and takes browser requests, and the window following toast clicks and
//! second launches.

use std::sync::Arc;

use app_core::{Core, DeviceHub};
use app_requests::bridge::Bridge;
use app_ui_kit::Session;
use dioxus::prelude::*;
use tokio::sync::watch;

use crate::notifier::{DesktopNotifier, ToastClick};
use crate::shell::{run_hidden_notifier, toast_click_action, ToastClickAction};
use crate::window::reveal;

/// Open the core with OS toasts and the shell's `devices`, attach the
/// [`Bridge`] `main` provided, and start the rule that turns core events
/// into toasts while the window is hidden. Returns the core and the clicks
/// on its toasts. Call once, from the root.
pub fn use_online_core(devices: Option<Arc<dyn DeviceHub>>) -> (Core, watch::Receiver<ToastClick>) {
    let bridge = use_context::<Bridge>();
    use_hook(|| {
        let (notifier, clicks) = DesktopNotifier::pair();
        let core = app_ui_kit::open_core_with(Arc::new(notifier), devices.clone());
        bridge.attach(core.public());
        let public = core.public();
        core.ports()
            .spawner
            .spawn(Box::pin(run_hidden_notifier(public)));
        (core, clicks)
    })
}

/// Bring the window forward when a second launch asks, and when an OS toast
/// is clicked, then open what the toast is about: the request modal for a
/// request still waiting, the notification center for anything else.
/// Provides the [`RequestModal`](app_requests::RequestModal). Call once, from the root.
pub fn use_online_window(
    core: CopyValue<Core>,
    session: Session,
    clicks: watch::Receiver<ToastClick>,
) {
    let bridge = use_context::<Bridge>();
    let request_modal = app_requests::use_request_modal();
    let window = dioxus::desktop::use_window();

    use_future({
        let window = window.clone();
        move || {
            let window = window.clone();
            let mut show = bridge.subscribe_show();
            async move {
                while show.changed().await.is_ok() {
                    let _ = show.borrow_and_update();
                    reveal(&window, &core.peek());
                }
            }
        }
    });

    use_future(move || {
        let window = window.clone();
        let mut clicks = clicks.clone();
        async move {
            while clicks.changed().await.is_ok() {
                let click = *clicks.borrow_and_update();
                if click.seq == 0 {
                    continue;
                }
                reveal(&window, &core.peek());
                match toast_click_action(&core.peek().public(), click.notice_id) {
                    ToastClickAction::OpenRequestModal => request_modal.show(),
                    ToastClickAction::OpenNotices { focus } => session.open_notices(focus),
                    ToastClickAction::ShowInHistory { signature } => {
                        session.open_in_history(signature)
                    }
                }
            }
        }
    });
}
