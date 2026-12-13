/// The first 16 hexadecimal digits of a Git commit as a little-endian `u64`.
pub(crate) fn to_le_bytes(commit: &str) -> Option<[u8; 8]> {
    let prefix = commit.get(..16)?;
    if !prefix.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    u64::from_str_radix(prefix, 16).ok().map(u64::to_le_bytes)
}

#[cfg(test)]
mod tests {
    use super::to_le_bytes;

    #[test]
    fn encodes_only_the_commit_prefix_in_little_endian_order() {
        assert_eq!(
            to_le_bytes("0123456789ABCDEFf0e1d2c3b4a5968778695a4b"),
            Some([0xef, 0xcd, 0xab, 0x89, 0x67, 0x45, 0x23, 0x01]),
        );
        assert_eq!(to_le_bytes("0000000000000000"), Some([0; 8]));
    }

    #[test]
    fn rejects_a_short_or_invalid_prefix() {
        for commit in [
            "0123456789abcde",
            "+123456789abcdef",
            "0123456789abcdeg",
            "0123456789abcdeé",
        ] {
            assert_eq!(to_le_bytes(commit), None);
        }
    }
}
