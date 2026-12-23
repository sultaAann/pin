use super::cipher::Cipher;

/// Why a tool has no result; shown to the user, so it never quotes a value.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ToolError {
    #[error("Fill in {0}")]
    Missing(String),
    #[error("{field} is not valid {encoding}")]
    Encoding {
        field: &'static str,
        encoding: &'static str,
    },
    #[error("{} needs a key of {} bytes, this one has {got}", .cipher.label(), .cipher.key_sizes())]
    KeyLength { cipher: Cipher, got: usize },
    #[error("{} needs a nonce of {} bytes, this one has {got}", .cipher.label(), .cipher.nonce_len())]
    NonceLength { cipher: Cipher, got: usize },
    #[error("Data is too short for these settings")]
    TooShort,
    #[error("Wrong key or settings: the data does not decrypt")]
    Rejected,
    #[error("The result is not text; choose another output such as Hex")]
    NotText,
    #[error("The result is not 16 bytes long, so it is not a UUID")]
    NotUuid,
    #[error("Data is too large")]
    TooLarge,
    #[error("The system random generator failed")]
    Random,
}

impl ToolError {
    /// Whether a value is simply not entered yet, as opposed to wrong.
    pub const fn is_missing(&self) -> bool {
        matches!(self, Self::Missing(_))
    }
}
