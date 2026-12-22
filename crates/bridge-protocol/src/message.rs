//! Replies the host can give without understanding the request body.

use crate::reply::{Code, Reply};
use crate::Frame;

pub fn error_reply(request: &[u8], code: Code, message: &str) -> Vec<u8> {
    let id = Frame::parse(request).map_or_else(String::new, |frame| frame.id);
    Reply::refused(code, message).encode(&id)
}

pub fn dev_stub_reply(request: &[u8]) -> Vec<u8> {
    match Frame::parse(request) {
        Some(frame) if frame.method == "status" => {
            Reply::Ready { role: "dev-stub" }.encode(&frame.id)
        }
        _ => error_reply(
            request,
            Code::NotImplemented,
            "bridge-host listen only answers status. Approval happens in the Airlock desktop app.",
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn error_keeps_the_request_id() {
        let reply = error_reply(
            br#"{"v":1,"id":"abc","method":"connect"}"#,
            Code::AppNotRunning,
            "The Airlock desktop app is not running.",
        );
        let value: Value = serde_json::from_slice(&reply).unwrap();
        assert_eq!(value["id"], "abc");
        assert_eq!(value["error"]["code"], "app_not_running");
    }

    /// The extension reads these: they change only with a reason to break one
    /// that is out there.
    #[test]
    fn what_the_host_answers_is_written_as_it_always_was() {
        let connect = br#"{"v":1,"id":"a","method":"connect"}"#;
        let status = br#"{"v":1,"id":"a","method":"status"}"#;
        let refuse = |request| error_reply(request, Code::AppNotRunning, "Not running.");
        for (frame, then) in [
            (
                refuse(connect),
                r#"{"error":{"code":"app_not_running","message":"Not running."},"id":"a","v":1}"#,
            ),
            (
                refuse(b"{"),
                r#"{"error":{"code":"app_not_running","message":"Not running."},"id":"","v":1}"#,
            ),
            (
                dev_stub_reply(status),
                r#"{"id":"a","result":{"ready":true,"role":"dev-stub"},"v":1}"#,
            ),
            (
                dev_stub_reply(connect),
                r#"{"error":{"code":"not_implemented","message":"bridge-host listen only answers status. Approval happens in the Airlock desktop app."},"id":"a","v":1}"#,
            ),
            (
                dev_stub_reply(b"{"),
                r#"{"error":{"code":"not_implemented","message":"bridge-host listen only answers status. Approval happens in the Airlock desktop app."},"id":"","v":1}"#,
            ),
        ] {
            assert_eq!(std::str::from_utf8(&frame).unwrap(), then);
        }
    }

    #[test]
    fn dev_stub_answers_status_and_rejects_signing() {
        let status = dev_stub_reply(br#"{"v":1,"id":"s","method":"status"}"#);
        let value: Value = serde_json::from_slice(&status).unwrap();
        assert_eq!(value["result"]["role"], "dev-stub");

        let sign = dev_stub_reply(br#"{"v":1,"id":"t","method":"signTransaction"}"#);
        let value: Value = serde_json::from_slice(&sign).unwrap();
        assert_eq!(value["error"]["code"], "not_implemented");
    }
}
