//! Requests from outside the app: a site's, through the browser extension, and
//! another app's on the phone, through Mobile Wallet Adapter. [`bridge`] reads
//! and checks each one, queues it and gives the answer back. The rest is what
//! the user sees: the request modal ([`BridgeRequests`]) and the sites that
//! are connected ([`ConnectionsHost`]).
//!
//! The desktop app and the phone link this, and Airlock Offline does not. The
//! socket a browser reaches the desktop app on is in `app-desktop`.

pub mod bridge;
mod ui;

pub use ui::{
    use_request_modal, BridgeRequests, ConnectionsCard, ConnectionsHost, ConnectionsModal,
    RequestModal, RequestToast,
};
