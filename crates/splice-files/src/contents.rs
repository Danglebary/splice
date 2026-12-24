use std::fs::{self, File};
use std::io::{self, Read};
use std::path::Path;

pub fn holds(location: &Path, text: &str) -> io::Result<bool> {
    let metadata = fs::metadata(location)?;
    if !metadata.is_file() {
        return Ok(false);
    }
    let expected = text.as_bytes();
    let bytes = read_bounded(location, byte_count(expected))?;
    Ok(bytes == expected)
}

pub fn byte_count(bytes: &[u8]) -> u64 {
    let Ok(count) = u64::try_from(bytes.len()) else {
        unreachable!("a length in memory fits 64 bits");
    };
    count
}

pub fn read_bounded(location: &Path, bytes_max: u64) -> io::Result<Vec<u8>> {
    let file = File::open(location)?;
    let bytes_expected = file.metadata()?.len().min(bytes_max);
    let Ok(capacity) = usize::try_from(bytes_expected) else {
        unreachable!("a file read whole fits in memory");
    };
    let mut bytes = Vec::with_capacity(capacity);
    let bytes_taken = bytes_max.saturating_add(1);
    file.take(bytes_taken).read_to_end(&mut bytes)?;
    Ok(bytes)
}
