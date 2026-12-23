//! Small calls developers otherwise write a throwaway program for: a name-based UUID, a hash, a
//! decrypt with the exact encodings and byte layout their code uses.

mod choice;
mod cipher;
mod detect;
mod encoding;
mod error;
mod form;
mod hash;
mod ids;
mod template;

pub use choice::Choice;
pub use detect::Detected;
pub use encoding::Encoding;
pub use error::ToolError;
pub use form::{Bytes, Field, Param, ToolForm, Value, Variable};

use choice::choices;

choices! {
    pub enum Tool {
        UuidV5 = "uuid-v5", "UUID v5";
        UuidV3 = "uuid-v3", "UUID v3";
        UuidV4 = "uuid-v4", "UUID v4";
        UuidV7 = "uuid-v7", "UUID v7";
        Decrypt = "decrypt", "Decrypt";
        Encrypt = "encrypt", "Encrypt";
        Hash = "hash", "Hash";
        Hmac = "hmac", "HMAC";
        Convert = "convert", "Convert Encoding";
    }
}

impl Tool {
    pub(crate) fn from_id(id: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|tool| tool.id() == id)
    }

    pub const fn description(self) -> &'static str {
        match self {
            Self::UuidV5 => "SHA-1 of a namespace and data",
            Self::UuidV3 => "MD5 of a namespace and data",
            Self::UuidV4 => "Random",
            Self::UuidV7 => "Time-ordered",
            Self::Decrypt | Self::Encrypt => "AES-GCM, CBC, CTR, ChaCha20",
            Self::Hash => "SHA-256, SHA-512, SHA-1, MD5",
            Self::Hmac => "Signature with a key",
            Self::Convert => "Hex, Base64, URL, UUID",
        }
    }

    /// Whether the result is something the user keeps encrypted, so it must not reach history.
    pub const fn reveals_secret(self) -> bool {
        matches!(self, Self::Decrypt)
    }

    /// Whether each run gives another result.
    pub const fn is_random(self) -> bool {
        matches!(self, Self::UuidV4 | Self::UuidV7 | Self::Encrypt)
    }

    /// Whether `query` finds this tool by its name, its description or the call it stands for.
    pub fn matches(self, query: &str) -> bool {
        let text = format!("{} {} {}", self.label(), self.description(), self.aliases());
        let text = text.to_lowercase();
        query
            .to_lowercase()
            .split_whitespace()
            .all(|word| text.contains(word))
    }

    const fn aliases(self) -> &'static str {
        match self {
            Self::UuidV5 => "uuid.newsha1 uuidv5 guid",
            Self::UuidV3 => "uuid.newmd5 uuidv3 guid",
            Self::UuidV4 => "uuid.new uuidv4 guid",
            Self::UuidV7 => "uuid.newv7 uuidv7 guid",
            Self::Decrypt => "open decipher",
            Self::Encrypt => "seal cipher",
            Self::Hash => "checksum digest sum",
            Self::Hmac => "sign mac",
            Self::Convert => "encode decode percent",
        }
    }
}
