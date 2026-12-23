use uuid::{Builder, Uuid};

use super::ToolError;
use super::hash::HashAlgorithm;
use crate::model::Timestamp;
use crate::random;

/// The namespaces of RFC 9562 by name, as an alternative to typing the UUID.
pub(super) fn named_namespace(name: &str) -> Option<[u8; 16]> {
    let namespace = match name.trim().to_ascii_lowercase().as_str() {
        "dns" => Uuid::NAMESPACE_DNS,
        "url" => Uuid::NAMESPACE_URL,
        "oid" => Uuid::NAMESPACE_OID,
        "x500" => Uuid::NAMESPACE_X500,
        _ => return None,
    };
    Some(namespace.into_bytes())
}

pub(super) fn v3(namespace: &[u8], data: &[u8]) -> Uuid {
    Builder::from_md5_bytes(hashed(HashAlgorithm::Md5, namespace, data)).into_uuid()
}

pub(super) fn v5(namespace: &[u8], data: &[u8]) -> Uuid {
    Builder::from_sha1_bytes(hashed(HashAlgorithm::Sha1, namespace, data)).into_uuid()
}

pub(super) fn v4() -> Result<Uuid, ToolError> {
    let random = random::array().map_err(|_| ToolError::Random)?;
    Ok(Builder::from_random_bytes(random).into_uuid())
}

pub(super) fn v7() -> Result<Uuid, ToolError> {
    let random = random::array().map_err(|_| ToolError::Random)?;
    let millis = u64::try_from(Timestamp::now().as_millis()).unwrap_or(0);
    Ok(Builder::from_unix_timestamp_millis(millis, &random).into_uuid())
}

fn hashed(algorithm: HashAlgorithm, namespace: &[u8], data: &[u8]) -> [u8; 16] {
    let digest = algorithm.hash(&[namespace, data].concat());
    let mut first = [0; 16];
    for (to, from) in first.iter_mut().zip(digest) {
        *to = from;
    }
    first
}
