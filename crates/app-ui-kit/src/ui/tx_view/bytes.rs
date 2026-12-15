//! A byte string an IDL field holds: a signature, a key, a hash, a memo.
//! Its reader picks how it is written, on a card a line tall that is pulled
//! open for the rest of a long one.

use super::*;
use base64::Engine as _;

/// How a byte string is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ByteFormat {
    Base58,
    Base64,
    Hex,
    /// Each byte as a number, as an IDL that types it `[u8; N]` lists it.
    Array,
    /// As the text the bytes spell. Offered only for [`readable_text`].
    Text,
}

impl ByteFormat {
    /// The formats offered for `bytes`, in the order of the control. Text is
    /// one of them only when the bytes are text.
    pub fn offered(bytes: &[u8]) -> Vec<Self> {
        let mut formats = vec![Self::Base58, Self::Base64, Self::Hex, Self::Array];
        if readable_text(bytes).is_some() {
            formats.push(Self::Text);
        }
        formats
    }

    /// The format a string of `len` bytes starts in: base58 for 32 bytes,
    /// which is how an address or a hash is written everywhere else, and
    /// base64 for any other length.
    pub fn default_for(len: usize) -> Self {
        if len == 32 {
            Self::Base58
        } else {
            Self::Base64
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Base58 => "base58",
            Self::Base64 => "base64",
            Self::Hex => "hex",
            Self::Array => "array",
            Self::Text => "text",
        }
    }

    /// `bytes` in this format. Text that is not UTF-8 is written up to the
    /// first byte that is not.
    pub fn write(self, bytes: &[u8]) -> String {
        match self {
            Self::Base58 => bs58::encode(bytes).into_string(),
            Self::Base64 => base64::engine::general_purpose::STANDARD.encode(bytes),
            Self::Hex => hex::encode(bytes),
            Self::Array => {
                let numbers: Vec<String> = bytes.iter().map(u8::to_string).collect();
                format!("[{}]", numbers.join(", "))
            }
            Self::Text => match std::str::from_utf8(bytes) {
                Ok(text) => text.to_string(),
                Err(error) => String::from_utf8_lossy(&bytes[..error.valid_up_to()]).into_owned(),
            },
        }
    }
}

/// `bytes` as text, when they are text a person can read: UTF-8 (so ASCII
/// too), not empty, and with no control character but a line break or a tab.
pub fn readable_text(bytes: &[u8]) -> Option<&str> {
    let text = std::str::from_utf8(bytes).ok()?;
    let readable = !text.is_empty()
        && text
            .chars()
            .all(|c| !c.is_control() || matches!(c, '\n' | '\r' | '\t'));
    readable.then_some(text)
}

/// A byte string on a card of its own: all of the bytes, and under them,
/// at the left, the menu that picks how they are written (base58 to start
/// with when there are 32 of them, base64 otherwise), the copy button, which
/// copies them as written, and the count. The card starts a line tall, so a
/// long string shows its beginning: it is resized from its corner for the
/// rest, or scrolled, and the controls stay at its foot.
#[component]
pub fn ByteString(bytes: Vec<u8>) -> Element {
    let len = bytes.len();
    let mut format = use_signal(|| ByteFormat::default_for(len));
    let offered = ByteFormat::offered(&bytes);
    // The bytes may change under the same row: a format they no longer
    // offer falls back to their default.
    let chosen = if offered.contains(&format()) {
        format()
    } else {
        ByteFormat::default_for(len)
    };
    let written = chosen.write(&bytes);
    let count = group_thousands(&len.to_string());
    let choices = offered.clone();
    rsx! {
        div { class: "byte-string",
            code { class: "mono byte-value", "{written}" }
            div { class: "byte-foot",
                select { class: "byte-format",
                    aria_label: "How these bytes are written",
                    value: "{chosen.label()}",
                    onchange: move |e| {
                        let picked = e.value();
                        if let Some(option) = choices.iter().find(|o| o.label() == picked) {
                            format.set(*option);
                        }
                    },
                    for option in offered {
                        option {
                            key: "{option.label()}",
                            value: "{option.label()}",
                            selected: option == chosen,
                            "{option.label()}"
                        }
                    }
                }
                CopyButton { text: written.clone(), label: "Copy all of it, as written" }
                span { class: "muted byte-count",
                    if len == 1 {
                        "1 byte"
                    } else {
                        "{count} bytes"
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 32-byte string starts as an address is written; any other length
    /// starts in base64.
    #[test]
    fn thirty_two_bytes_start_in_base58_and_the_rest_in_base64() {
        assert_eq!(ByteFormat::default_for(32), ByteFormat::Base58);
        for len in [0, 1, 31, 33, 64, 2_420] {
            assert_eq!(ByteFormat::default_for(len), ByteFormat::Base64, "{len}");
        }
    }

    #[test]
    fn each_format_writes_the_same_bytes() {
        let bytes = [0u8, 1, 2, 255];
        assert_eq!(ByteFormat::Hex.write(&bytes), "000102ff");
        assert_eq!(ByteFormat::Base64.write(&bytes), "AAEC/w==");
        assert_eq!(ByteFormat::Base58.write(&bytes), "1LiA");
        assert_eq!(ByteFormat::Array.write(&bytes), "[0, 1, 2, 255]");
        assert_eq!(ByteFormat::Text.write("héllo".as_bytes()), "héllo");
        // Thirty-two zero bytes are the System program's address.
        assert_eq!(
            ByteFormat::Base58.write(&[0; 32]),
            "11111111111111111111111111111111"
        );
    }

    /// Text is offered for ASCII and UTF-8 a person can read, and for
    /// nothing else: not for zeros, a key, or bytes that are no UTF-8.
    #[test]
    fn text_is_offered_only_for_bytes_that_are_text() {
        let offers = |bytes: &[u8]| ByteFormat::offered(bytes).contains(&ByteFormat::Text);
        assert!(offers(b"a memo"));
        assert!(offers("ação\nline two".as_bytes()));
        assert!(!offers(b""));
        assert!(!offers(&[0; 32]));
        assert!(!offers(&[0xff, 0xfe]));
        assert!(!offers(b"bell\x07"));
    }
}
