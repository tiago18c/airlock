use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use codama_dynamic_core::{DynamicError, DynamicResult};
use codama_errors::CodamaError;
use codama_nodes::BytesEncoding;

/// Decodes a string into bytes according to a [`BytesEncoding`].
pub fn decode_bytes(encoding: BytesEncoding, data: &str) -> DynamicResult<Vec<u8>> {
    match encoding {
        BytesEncoding::Utf8 => Ok(data.as_bytes().to_vec()),
        BytesEncoding::Base16 => hex::decode(data).map_err(invalid),
        BytesEncoding::Base58 => bs58::decode(data).into_vec().map_err(invalid),
        BytesEncoding::Base64 => BASE64.decode(data).map_err(invalid),
        _ => Err(unknown(encoding)),
    }
}

/// Encodes bytes into a string according to a [`BytesEncoding`].
pub fn encode_bytes(encoding: BytesEncoding, bytes: &[u8]) -> DynamicResult<String> {
    match encoding {
        BytesEncoding::Utf8 => String::from_utf8(bytes.to_vec()).map_err(invalid),
        BytesEncoding::Base16 => Ok(hex::encode(bytes)),
        BytesEncoding::Base58 => Ok(bs58::encode(bytes).into_string()),
        BytesEncoding::Base64 => Ok(BASE64.encode(bytes)),
        _ => Err(unknown(encoding)),
    }
}

/// The work of either, for that many bytes or characters. Base58 divides the
/// whole number again for each digit.
pub(crate) fn encoding_work(encoding: BytesEncoding, length: usize) -> usize {
    match encoding {
        BytesEncoding::Base58 => length.saturating_mul(length) / 64,
        _ => length / 16,
    }
}

fn invalid(error: impl ToString) -> DynamicError {
    CodamaError::InvalidBytesEncoding(error.to_string()).into()
}

fn unknown(encoding: BytesEncoding) -> DynamicError {
    DynamicError::InvalidType(format!("the encoding {encoding:?} is not known"))
}
