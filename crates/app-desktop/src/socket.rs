//! The socket the browser's native host connects to. What arrives on it is
//! `app_requests`' to check, queue and answer.
//!
//! A launch that cannot bind the socket sends `show` to whatever holds it, and
//! exits if that answers. Anything else holding it does not stop the app: what
//! keeps two processes off one data folder is the folder's own lock
//! (`app_core::storage::claim_data_dir`), which holds even when the socket
//! cannot be named. The app then runs without the bridge, and says so.

use std::sync::{mpsc, Arc};
use std::time::Duration;
use std::{io, thread};

use app_requests::bridge::{Bridge, Peer, Push};
use bridge_host::endpoint::Endpoint;
use bridge_host::relay::{Connection, FrameSender};
use bridge_host::reply::Answer;

/// How long a launch waits for what holds the socket to answer. An app that is
/// running does at once, and whatever else holds it may never.
const SHOW_TIMEOUT: Duration = Duration::from_secs(5);

/// Result of claiming the bridge socket before the UI starts.
pub enum Bootstrap {
    /// This process goes on. It serves the socket, unless
    /// [`Bridge::unavailable`] says why not.
    Primary(Bridge),
    /// Another instance is running; it was asked to show its window.
    AlreadyRunning,
}

/// One connection to the socket.
struct Socket(Peer);

impl Connection for Socket {
    fn answer(&self, message: &[u8]) -> Answer {
        self.0.answer(message)
    }

    fn closed(&self) {
        self.0.closed();
    }
}

/// Bind the bridge socket or ask the running instance to show. Call from
/// `main` before `dioxus::launch`.
pub fn claim_socket() -> Bootstrap {
    let bridge = Bridge::new();
    match bridge_host::endpoint::desktop_endpoint() {
        Ok(endpoint) => claim(bridge, &endpoint, SHOW_TIMEOUT),
        Err(err) => without_socket(bridge, &err, cannot_set_up(&err)),
    }
}

/// Serve `endpoint`, or find out what holds it.
fn claim(bridge: Bridge, endpoint: &Endpoint, show_timeout: Duration) -> Bootstrap {
    if let Err(err) = bridge_host::endpoint::prepare_directory(endpoint) {
        return without_socket(bridge, &err, cannot_set_up(&err));
    }
    let listener = match bridge_host::endpoint::bind_endpoint(endpoint) {
        Ok(listener) => listener,
        Err(bind_error) => {
            return match ask_to_show(endpoint, show_timeout) {
                Ok(()) => Bootstrap::AlreadyRunning,
                Err(err) => {
                    tracing::warn!(
                        target: "airlock::bridge",
                        error = %bind_error,
                        "could not bind the bridge socket"
                    );
                    without_socket(bridge, &err, HELD_BY_SOMETHING_ELSE.to_owned())
                }
            };
        }
    };
    let serving = bridge.clone();
    thread::spawn(move || {
        let accept = move |sender: FrameSender| -> Arc<dyn Connection> {
            let push: Push = Arc::new(move |frame| {
                let _ = sender.send(frame);
            });
            Arc::new(Socket(Peer::new(serving.clone(), Some(push))))
        };
        if let Err(err) = bridge_host::relay::serve_connections(listener, accept) {
            tracing::error!(
                target: "airlock::bridge",
                error = %err,
                "bridge server failed"
            );
        }
    });
    tracing::info!(target: "airlock::bridge", "listening");
    Bootstrap::Primary(bridge)
}

/// Go on with no socket, and `why` for the user.
fn without_socket(bridge: Bridge, err: &io::Error, why: String) -> Bootstrap {
    tracing::error!(target: "airlock::bridge", error = %err, "no bridge socket");
    bridge.set_unavailable(why);
    Bootstrap::Primary(bridge)
}

const HELD_BY_SOMETHING_ELSE: &str = "Something other than Airlock holds its connection to the browser, so sites cannot reach this window. Close it, then start Airlock again.";

fn cannot_set_up(err: &io::Error) -> String {
    format!("Airlock could not set up its connection to the browser: {err}.")
}

/// Ask what holds `endpoint` to show its window. Fine only if it answers within
/// `timeout`, which an app that is running does. A read of a pipe cannot time out
/// by itself, so this one runs apart, and is left behind if it never ends.
fn ask_to_show(endpoint: &Endpoint, timeout: Duration) -> io::Result<()> {
    use bridge_host::frame::{read_frame, write_frame};
    let name = endpoint.name.clone();
    let (done, finished) = mpsc::channel();
    thread::spawn(move || {
        let answered = bridge_host::endpoint::connect(&name).and_then(|mut stream| {
            write_frame(&mut stream, br#"{"v":1,"id":"show","method":"show"}"#)?;
            read_frame(&mut stream)?.ok_or_else(|| io::ErrorKind::UnexpectedEof.into())
        });
        let _ = done.send(answered.map(|_| ()));
    });
    finished
        .recv_timeout(timeout)
        .unwrap_or_else(|_| Err(io::ErrorKind::TimedOut.into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn endpoint(label: &str) -> Endpoint {
        let endpoint = bridge_host::endpoint::test_endpoint(label).unwrap();
        bridge_host::endpoint::prepare_directory(&endpoint).unwrap();
        endpoint
    }

    const SHORT: Duration = Duration::from_millis(500);

    #[test]
    fn a_second_launch_asks_the_app_that_holds_the_socket_to_show() {
        let endpoint = endpoint("second-launch");
        let Bootstrap::Primary(first) = claim(Bridge::new(), &endpoint, SHOW_TIMEOUT) else {
            panic!("the socket was free");
        };
        assert_eq!(first.unavailable(), None);
        let show = first.subscribe_show();

        assert!(matches!(
            claim(Bridge::new(), &endpoint, SHOW_TIMEOUT),
            Bootstrap::AlreadyRunning
        ));
        assert!(show.has_changed().unwrap());
    }

    #[test]
    fn what_holds_the_socket_and_does_not_answer_does_not_stop_the_app() {
        use interprocess::local_socket::traits::Listener as _;
        let endpoint = endpoint("silent");
        let holder = bridge_host::endpoint::bind(&endpoint.name).unwrap();
        std::thread::spawn(move || {
            let mut held = Vec::new();
            while let Ok(stream) = holder.accept() {
                held.push(stream);
            }
        });

        let Bootstrap::Primary(bridge) = claim(Bridge::new(), &endpoint, SHORT) else {
            panic!("nothing answered, so no app is running");
        };
        assert_eq!(bridge.unavailable(), Some(HELD_BY_SOMETHING_ELSE));
        // Nothing is listening, and the window still answers what it can.
        let status = br#"{"v":1,"id":"s","method":"status"}"#;
        assert_eq!(
            Peer::new(bridge, None).answer(status).wait(),
            br#"{"id":"s","result":{"ready":true,"role":"desktop"},"v":1}"#
        );
    }

    #[test]
    fn what_holds_the_socket_and_hangs_up_is_not_a_running_app() {
        use interprocess::local_socket::traits::Listener as _;
        let endpoint = endpoint("hangs-up");
        let holder = bridge_host::endpoint::bind(&endpoint.name).unwrap();
        std::thread::spawn(move || {
            while let Ok(stream) = holder.accept() {
                drop(stream);
            }
        });
        let Bootstrap::Primary(bridge) = claim(Bridge::new(), &endpoint, SHOW_TIMEOUT) else {
            panic!("nothing answered, so no app is running");
        };
        assert!(bridge.unavailable().is_some());
    }
}
