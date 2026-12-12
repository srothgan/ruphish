//! Shared request decoding, response envelopes, timestamps, and JSON encoding.

use ruphish_domain::datetime;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Decode a JSON object within its byte budget using the request type's field rules.
pub fn decode_request<T: serde::de::DeserializeOwned>(
    bytes: &[u8],
    max_bytes: usize,
) -> Result<T, serde_json::Error> {
    if bytes.len() > max_bytes {
        return Err(<serde_json::Error as serde::de::Error>::custom(
            "JSON request exceeds the byte limit",
        ));
    }
    if bytes.iter().find(|byte| !byte.is_ascii_whitespace()) != Some(&b'{') {
        return Err(<serde_json::Error as serde::de::Error>::custom(
            "Expected a JSON object",
        ));
    }
    serde_json::from_slice(bytes)
}

/// Existing success/error envelope; absent payloads serialize as explicit null.
#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct Envelope<T> {
    /// Whether the operation succeeded.
    pub success: bool,
    /// Existing public message.
    pub message: String,
    /// Optional payload, always present on the wire.
    pub data: Option<T>,
}

/// An explicit RFC3339 instant, normalized to UTC on output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Timestamp(pub datetime::Timestamp);

impl Serialize for Timestamp {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        datetime::utc(self.0).serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Timestamp {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        datetime::parse(&value)
            .map(Self)
            .map_err(serde::de::Error::custom)
    }
}

/// Serialize JSON using Go's HTML/line-separator escaping convention.
pub fn json<T: Serialize>(value: &T) -> Result<Vec<u8>, serde_json::Error> {
    let value = serde_json::to_string_pretty(value)?;
    Ok(value
        .replace('&', "\\u0026")
        .replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
        .into_bytes())
}
/// Expected revision for an explicit management action.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Revision {
    /// Required saved revision reviewed by the caller.
    pub revision: i64,
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    reason = "Independent request decoding assertions"
)]
mod request_tests {
    use super::*;

    #[test]
    fn request_byte_budget_includes_whitespace_and_accepts_the_exact_boundary() {
        let request = br#"{"revision":7}"#;
        assert_eq!(decode_request::<Revision>(request, 14).unwrap().revision, 7);
        assert!(decode_request::<Revision>(request, 13).is_err());
        assert!(decode_request::<Revision>(br#" {"revision":7}"#, 14).is_err());
        assert!(decode_request::<Revision>(br#"{"revision":7} "#, 14).is_err());
    }

    #[test]
    fn request_budget_counts_utf8_bytes_and_preserves_valid_fields() {
        let request = "{\"name\":\"Zoë\"}".as_bytes();
        let decoded = decode_request::<serde_json::Value>(request, 15).unwrap();
        assert_eq!(decoded["name"], "Zoë");
        assert!(decode_request::<serde_json::Value>(request, 14).is_err());
    }

    #[test]
    fn request_decoding_rejects_positional_arrays_malformed_json_and_invalid_fields() {
        for request in [
            "",
            "[7]",
            "null",
            "7",
            "{",
            "{\"revision\":7} null",
            "{\"revision\":\"7\"}",
            "{\"revision\":7,\"revision\":8}",
            "{\"revision\":7,\"role\":\"admin\"}",
        ] {
            assert!(
                decode_request::<Revision>(request.as_bytes(), 64).is_err(),
                "{request}"
            );
        }
        assert_eq!(
            decode_request::<Revision>(b" \n{\"revision\":7}", 64)
                .unwrap()
                .revision,
            7
        );
    }
}
