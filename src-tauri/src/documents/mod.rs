pub(crate) mod pdf;
pub(crate) mod store;

use sha2::{Digest, Sha256};
use std::path::Path;

use crate::error::AppResult;

pub fn compute_file_hash(path: &Path) -> AppResult<String> {
    Ok(hash_of(&std::fs::read(path)?))
}

fn hash_of(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
