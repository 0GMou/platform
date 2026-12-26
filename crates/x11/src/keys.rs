//! What lets a program into a screen.

/// The keys that the system leaves to the programs of the learner for a screen: the kind of each one, and
/// the key itself.
pub fn keys(mut content: &[u8], screen: &str) -> Vec<(Vec<u8>, Vec<u8>)> {
    let mut found = Vec::new();
    // Each one has the kind of its address, the address, the number of its screen, its kind and itself.
    while let Some((_, rest)) = content.split_at_checked(2) {
        content = rest;
        let mut parts: [&[u8]; 4] = [&[]; 4];
        for part in &mut parts {
            let Some((size, rest)) = content.split_at_checked(2) else {
                return found;
            };
            let size = usize::from(u16::from_be_bytes([size[0], size[1]]));
            let Some((own, rest)) = rest.split_at_checked(size) else {
                return found;
            };
            (*part, content) = (own, rest);
        }
        let [_, number, kind, key] = parts;
        if number.is_empty() || number == screen.as_bytes() {
            found.push((kind.to_vec(), key.to_vec()));
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_keys_of_other_screens_are_not_said() {
        let part = |content: &[u8]| [&(content.len() as u16).to_be_bytes(), content].concat();
        let one = |screen: &[u8], key: &[u8]| {
            let parts = [part(b"here"), part(screen), part(b"KIND"), part(key)].concat();
            [vec![1, 0], parts].concat()
        };
        let content = [one(b"0", b"a"), one(b"1", b"b"), one(b"", b"c")].concat();
        let own = |key: &[u8]| (b"KIND".to_vec(), key.to_vec());
        assert_eq!(keys(&content, "1"), [own(b"b"), own(b"c")]);
        // One that is not whole does not spoil the others.
        assert_eq!(keys(&content[..content.len() - 1], "0"), [own(b"a")]);
    }
}
