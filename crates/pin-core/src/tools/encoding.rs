use base64::Engine as _;
use base64::alphabet::{self, Alphabet};
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode_str, percent_encode};
use uuid::Uuid;
use zeroize::Zeroizing;

use super::ToolError;
use super::choice::choices;

/// What JavaScript's `encodeURIComponent` leaves as is.
const COMPONENT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'!')
    .remove(b'~')
    .remove(b'*')
    .remove(b'\'')
    .remove(b'(')
    .remove(b')');

const BASE64: GeneralPurpose = engine(&alphabet::STANDARD, true);
const BASE64_URL: GeneralPurpose = engine(&alphabet::URL_SAFE, false);

choices! {
    /// How bytes are written as text in a field or a result.
    pub enum Encoding {
        Text = "text", "Text";
        Template = "template", "Template";
        Hex = "hex", "Hex";
        Base64 = "base64", "Base64";
        Base64Url = "base64url", "Base64 URL";
        Percent = "percent", "URL-encoded";
        Uuid = "uuid", "UUID";
    }
}

// Other languages write base64 with or without padding and don't check the unused last bits.
const fn engine(alphabet: &Alphabet, pad: bool) -> GeneralPurpose {
    GeneralPurpose::new(
        alphabet,
        GeneralPurposeConfig::new()
            .with_encode_padding(pad)
            .with_decode_padding_mode(DecodePaddingMode::Indifferent)
            .with_decode_allow_trailing_bits(true),
    )
}

impl Encoding {
    /// The bytes `text` stands for; `None` when it is not valid in this encoding. A template is
    /// read as text: its placeholders are filled in before.
    pub(crate) fn decode(self, text: &str) -> Option<Zeroizing<Vec<u8>>> {
        let bytes = match self {
            Self::Text | Self::Template => text.as_bytes().to_vec(),
            Self::Hex => {
                let digits = compact(text);
                hex::decode(digits.strip_prefix("0x").unwrap_or(&digits)).ok()?
            }
            Self::Base64 => BASE64.decode(compact(text).as_bytes()).ok()?,
            Self::Base64Url => BASE64_URL.decode(compact(text).as_bytes()).ok()?,
            Self::Percent => percent_decode_str(text).collect(),
            Self::Uuid => Uuid::try_parse(text.trim()).ok()?.into_bytes().to_vec(),
        };
        Some(Zeroizing::new(bytes))
    }

    pub(crate) fn encode(self, bytes: &[u8]) -> Result<Zeroizing<String>, ToolError> {
        let text = match self {
            Self::Text | Self::Template => std::str::from_utf8(bytes)
                .map_err(|_| ToolError::NotText)?
                .to_owned(),
            Self::Hex => hex::encode(bytes),
            Self::Base64 => BASE64.encode(bytes),
            Self::Base64Url => BASE64_URL.encode(bytes),
            Self::Percent => percent_encode(bytes, COMPONENT).to_string(),
            Self::Uuid => Uuid::from_slice(bytes)
                .map_err(|_| ToolError::NotUuid)?
                .to_string(),
        };
        Ok(Zeroizing::new(text))
    }
}

/// Copied hex and base64 often come with line breaks or a trailing newline.
fn compact(text: &str) -> Zeroizing<String> {
    let mut compact = Zeroizing::new(String::with_capacity(text.len()));
    compact.extend(text.chars().filter(|c| !c.is_whitespace()));
    compact
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn base64_is_read_with_and_without_padding() {
        for text in ["aGk=", "aGk", " aG\nk=\n"] {
            assert_eq!(**Encoding::Base64.decode(text).unwrap(), *b"hi", "{text}");
            assert_eq!(**Encoding::Base64Url.decode(text).unwrap(), *b"hi");
        }
        assert!(Encoding::Base64.decode("a-_b").is_none());
        assert_eq!(**Encoding::Base64Url.decode("_-8").unwrap(), [0xff, 0xef]);
        assert_eq!(*Encoding::Base64Url.encode(&[0xff, 0xef]).unwrap(), "_-8");
    }

    #[test]
    fn text_is_taken_exactly() {
        assert_eq!(**Encoding::Text.decode(" a\n").unwrap(), *b" a\n");
        assert_eq!(Encoding::Text.encode(&[0xff]), Err(ToolError::NotText));
    }

    #[test]
    fn percent_encoding_matches_encode_uri_component() {
        let text = "a b/c?d=\u{44F}&(e)";
        let encoded = Encoding::Percent.encode(text.as_bytes()).unwrap();
        assert_eq!(*encoded, "a%20b%2Fc%3Fd%3D%D1%8F%26(e)");
        assert_eq!(
            **Encoding::Percent.decode(&encoded).unwrap(),
            *text.as_bytes()
        );
    }

    #[test]
    fn hex_and_uuid_reject_other_text() {
        assert_eq!(**Encoding::Hex.decode("0xFF00").unwrap(), [0xff, 0]);
        assert!(Encoding::Hex.decode("xyz").is_none());
        assert!(Encoding::Uuid.decode("1234").is_none());
        assert_eq!(Encoding::Uuid.encode(b"short"), Err(ToolError::NotUuid));
    }

    proptest! {
        #[test]
        fn bytes_survive_a_round_trip(bytes in prop::collection::vec(any::<u8>(), 0..64)) {
            for encoding in [Encoding::Hex, Encoding::Base64, Encoding::Base64Url, Encoding::Percent] {
                let text = encoding.encode(&bytes).unwrap();
                prop_assert_eq!(&**encoding.decode(&text).unwrap(), &bytes);
            }
        }
    }
}
