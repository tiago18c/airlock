//! What the wallet answers a request with, whoever asked: a site through the
//! extension, or an app on the phone. The extension reads it as the bytes of
//! one frame, and [`Reply::encode`] is the only place that writes them.

use base64::Engine;
use serde_json::{json, Value};

/// The answer to one request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reply {
    /// To a `status`: who answers.
    Ready { role: &'static str },
    /// Done, with nothing to give back.
    Done,
    /// The accounts the site may see, exactly these.
    Connected(Vec<SiteAccount>),
    /// To a `signTransaction`: its transactions signed, in the order the site
    /// sent them.
    Signed(Vec<Vec<u8>>),
    /// To a `signAndSendTransaction`: the signature of each transaction sent,
    /// in the order the site sent them.
    Sent(Vec<[u8; 64]>),
    /// To a `signAndSendAllTransactions`, one for each transaction: its
    /// signature, or why there is none.
    SentEach(Vec<Result<[u8; 64], SendError>>),
    /// The user approved sending, and there is no signature to give back.
    NotSent(SendError),
    /// To a `signMessage`: the bytes signed, and the signature over them.
    MessageSigned {
        signed: Vec<u8>,
        signature: [u8; 64],
    },
    /// To a `signIn`: `account` signed `signed`, and `accounts` are what the
    /// site may see now, `account` first.
    SignedIn {
        account: [u8; 32],
        accounts: Vec<SiteAccount>,
        signed: Vec<u8>,
        signature: [u8; 64],
    },
    /// None of it. `message` is what the extension shows.
    Refused { code: Code, message: String },
}

/// Why a request was refused, as the extension branches on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Code {
    /// `bridge-host` found no app on the socket.
    AppNotRunning,
    BadRequest,
    /// The app is still starting.
    Busy,
    Expired,
    NotImplemented,
    Rejected,
    TooManyRequests,
}

impl Code {
    fn as_str(self) -> &'static str {
        match self {
            Self::AppNotRunning => "app_not_running",
            Self::BadRequest => "bad_request",
            Self::Busy => "busy",
            Self::Expired => "expired",
            Self::NotImplemented => "not_implemented",
            Self::Rejected => "rejected",
            Self::TooManyRequests => "too_many_requests",
        }
    }
}

impl Reply {
    pub fn refused(code: Code, message: impl Into<String>) -> Self {
        Self::Refused {
            code,
            message: message.into(),
        }
    }

    /// The user turned the request down in the app.
    pub fn rejected() -> Self {
        Self::refused(Code::Rejected, "Rejected in Airlock.")
    }

    /// The frame that answers request `id`.
    pub fn encode(&self, id: &str) -> Vec<u8> {
        let result = match self {
            Self::Ready { role } => json!({ "ready": true, "role": role }),
            Self::Done => json!({}),
            Self::Connected(accounts) => json!({ "accounts": accounts_json(accounts) }),
            Self::Signed(wires) => json!({ "signedTransactions": base64_each(wires) }),
            Self::Sent(signatures) => json!({ "signatures": base64_each(signatures) }),
            Self::SentEach(results) => {
                let results: Vec<Value> = results
                    .iter()
                    .map(|one| match one {
                        Ok(signature) => json!({ "signature": base64(signature) }),
                        Err(why) => json!({ "error": why.body() }),
                    })
                    .collect();
                json!({ "results": results })
            }
            Self::MessageSigned { signed, signature } => {
                json!({ "signedMessage": base64(signed), "signature": base64(signature) })
            }
            Self::SignedIn {
                account,
                accounts,
                signed,
                signature,
            } => json!({
                "account": base64(account),
                "accounts": accounts_json(accounts),
                "signedMessage": base64(signed),
                "signature": base64(signature),
            }),
            Self::NotSent(why) => return failed(id, why.body()),
            Self::Refused { code, message } => {
                return failed(id, json!({ "code": code.as_str(), "message": message }))
            }
        };
        encode(&json!({ "v": 1, "id": id, "result": result }))
    }
}

/// What becomes of one request.
pub enum Answer<T = Vec<u8>> {
    /// The reply, ready now.
    Now(T),
    /// A reply that waits for someone. It gets a thread of its own, so it holds
    /// up nothing else: match replies by their id.
    Later(Box<dyn FnOnce() -> T + Send>),
}

impl<T: 'static> Answer<T> {
    pub fn map<U>(self, change: impl FnOnce(T) -> U + Send + 'static) -> Answer<U> {
        match self {
            Self::Now(reply) => Answer::Now(change(reply)),
            Self::Later(wait) => Answer::Later(Box::new(move || change(wait()))),
        }
    }

    /// The reply, however long it takes.
    pub fn wait(self) -> T {
        match self {
            Self::Now(reply) => reply,
            Self::Later(wait) => wait(),
        }
    }
}

/// An account a site is shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SiteAccount {
    pub pubkey: [u8; 32],
    /// Left out of the reply when empty.
    pub label: String,
    /// A key on this device can sign a message as this account. No key signs
    /// as a programmatic signer or a Squads vault.
    pub signs_messages: bool,
}

fn accounts_json(accounts: &[SiteAccount]) -> Vec<Value> {
    accounts
        .iter()
        .map(|site| {
            let mut account = json!({ "publicKey": base64(&site.pubkey) });
            if !site.label.is_empty() {
                account["label"] = json!(site.label);
            }
            if site.signs_messages {
                account["signsMessages"] = json!(true);
            }
            account
        })
        .collect()
}

/// Why a site gets no signature for a transaction it asked to have sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SendError {
    /// It did not go out, the node refused it, or it landed and failed.
    Failed(String),
    /// It may still land, so sending it again as a new transaction could do the
    /// same thing twice. `signature` is what to look for.
    Unknown { signature: [u8; 64], why: String },
}

impl SendError {
    fn code(&self) -> &'static str {
        match self {
            Self::Failed(_) => "send_failed",
            Self::Unknown { .. } => "send_unknown",
        }
    }

    fn message(&self) -> &str {
        match self {
            Self::Failed(message) | Self::Unknown { why: message, .. } => message,
        }
    }

    /// The `error` of a reply or of one result, with the signature of one that
    /// may still land.
    fn body(&self) -> Value {
        let mut body = json!({ "code": self.code(), "message": self.message() });
        if let Self::Unknown { signature, .. } = self {
            body["signature"] = json!(base64(signature));
        }
        body
    }
}

/// Not a reply: tells the extension what `origin`'s pages may now see, the
/// account they should act as first. Empty when the site is disconnected.
pub fn accounts_changed(origin: &str, accounts: &[SiteAccount]) -> Vec<u8> {
    encode(&json!({
        "v": 1,
        "method": "accountsChanged",
        "origin": origin,
        "params": { "accounts": accounts_json(accounts) },
    }))
}

fn failed(id: &str, error: Value) -> Vec<u8> {
    encode(&json!({ "v": 1, "id": id, "error": error }))
}

fn base64_each(all: &[impl AsRef<[u8]>]) -> Vec<String> {
    all.iter().map(|one| base64(one.as_ref())).collect()
}

fn base64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn encode(value: &Value) -> Vec<u8> {
    serde_json::to_vec(value).unwrap_or_else(|_| {
        br#"{"v":1,"id":"","error":{"code":"internal","message":"could not encode the reply"}}"#
            .to_vec()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(bytes: &[u8]) -> Value {
        serde_json::from_slice(bytes).unwrap()
    }

    #[test]
    fn a_send_that_may_still_land_is_told_from_one_that_failed() {
        let failed = SendError::Failed("no".into());
        let unknown = SendError::Unknown {
            signature: [2; 64],
            why: "perhaps".into(),
        };
        assert_eq!(
            read(&Reply::NotSent(failed.clone()).encode("a"))["error"]["code"],
            "send_failed"
        );
        let reply = read(&Reply::NotSent(unknown.clone()).encode("a"));
        assert_eq!(reply["error"]["code"], "send_unknown");
        assert_eq!(reply["error"]["message"], "perhaps");
        assert_eq!(reply["error"]["signature"], base64(&[2; 64]));

        let each = read(&Reply::SentEach(vec![Ok([1; 64]), Err(failed), Err(unknown)]).encode("a"));
        assert!(each["result"]["results"][0]["signature"].is_string());
        assert_eq!(each["result"]["results"][1]["error"]["code"], "send_failed");
        assert!(each["result"]["results"][1]["error"]
            .get("signature")
            .is_none());
        assert_eq!(
            each["result"]["results"][2]["error"]["signature"],
            base64(&[2; 64])
        );
        assert_eq!(
            each["result"]["results"][2]["error"]["code"],
            "send_unknown"
        );
    }

    #[test]
    fn a_connect_reply_lists_only_the_given_accounts() {
        let reply = read(
            &Reply::Connected(vec![
                SiteAccount {
                    pubkey: [1; 32],
                    label: "Treasury".into(),
                    signs_messages: true,
                },
                SiteAccount {
                    pubkey: [2; 32],
                    label: String::new(),
                    signs_messages: false,
                },
            ])
            .encode("c1"),
        );
        assert_eq!(reply["id"], "c1");
        let accounts = reply["result"]["accounts"].as_array().unwrap();
        assert_eq!(accounts.len(), 2);
        assert_eq!(accounts[0]["label"], "Treasury");
        assert_eq!(accounts[0]["publicKey"], base64(&[1; 32]));
        assert!(accounts[1].get("label").is_none());
        assert_eq!(accounts[0]["signsMessages"], true);
        assert!(accounts[1].get("signsMessages").is_none());
    }

    #[test]
    fn a_signed_reply_carries_the_wire_and_a_rejection_its_code() {
        let reply = read(&Reply::Signed(vec![vec![0x81, 1], vec![0x81, 2]]).encode("s1"));
        assert_eq!(reply["result"]["signedTransactions"][0], base64(&[0x81, 1]));
        assert_eq!(reply["result"]["signedTransactions"][1], base64(&[0x81, 2]));
        assert_eq!(
            read(&Reply::rejected().encode("s1"))["error"]["code"],
            "rejected"
        );
    }
}
