pub(crate) mod pdf;
pub(crate) mod report_files;
pub(crate) mod store;

use sha2::{Digest, Sha256};
#[cfg(test)]
use std::path::Path;

#[cfg(test)]
use crate::error::AppResult;

#[cfg(test)]
pub fn compute_file_hash(path: &Path) -> AppResult<String> {
    Ok(hash_of(&std::fs::read(path)?))
}

fn hash_of(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// The hash and the size of what is left to read of an open file.
fn hash_and_size(file: &mut std::fs::File) -> std::io::Result<(String, i64)> {
    let mut hash = Sha256::new();
    let size = std::io::copy(file, &mut hash)?;
    Ok((format!("{:x}", hash.finalize()), size as i64))
}
