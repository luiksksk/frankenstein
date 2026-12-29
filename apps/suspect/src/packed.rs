//! Files the program carries deflated (`build.rs`'s `pack`): the D3D12 runtime and the
//! game's Windows program, inflated where they are written out. Kept this way, suspect-native.exe fits
//! the 50 MB a chat upload takes.

/// `packed` inflated.
pub(crate) fn inflate(packed: &[u8]) -> std::io::Result<Vec<u8>> {
    miniz_oxide::inflate::decompress_to_vec(packed).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e.to_string()))
}

#[cfg(test)]
mod tests {
    #[test]
    fn inflates_what_was_deflated() {
        let data: Vec<u8> = (0..100_000u32).map(|i| (i % 251) as u8).collect();
        let packed = miniz_oxide::deflate::compress_to_vec(&data, 9);
        assert_eq!(super::inflate(&packed).unwrap(), data);
        assert!(super::inflate(&packed[..packed.len() / 2]).is_err());
    }
}
