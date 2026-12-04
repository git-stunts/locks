//! Parse `git cat-file --batch` output with exact byte lengths.

use std::collections::BTreeMap;

use crate::ReadError;

/// Whether `oid` is a lowercase hexadecimal SHA-1 or SHA-256 object ID.
pub fn valid_oid(oid: &str) -> bool {
    matches!(oid.len(), 40 | 64)
        && oid
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn corrupt(detail: impl Into<String>) -> ReadError {
    ReadError::Corrupt(detail.into())
}

/// Parse the response to `requested` object IDs, sent in that order. Every
/// response must be `<oid> blob <size>`, then exactly `size` bytes, then a
/// newline; anything else, including a short read or trailing bytes, is refused.
pub fn parse(output: &[u8], requested: &[String]) -> Result<BTreeMap<String, Vec<u8>>, ReadError> {
    let mut blobs = BTreeMap::new();
    let mut rest = output;
    for oid in requested {
        let end = rest
            .iter()
            .position(|byte| *byte == b'\n')
            .ok_or_else(|| corrupt(format!("cat-file --batch response for {oid} is truncated")))?;
        let header = std::str::from_utf8(&rest[..end])
            .map_err(|_| corrupt(format!("cat-file --batch header for {oid} is not text")))?;
        rest = &rest[end + 1..];
        let fields: Vec<&str> = header.split(' ').collect();
        let [found, kind, size] = fields.as_slice() else {
            return Err(corrupt(format!(
                "cat-file --batch header does not parse: {header}"
            )));
        };
        if *found != oid.as_str() {
            return Err(corrupt(format!(
                "cat-file --batch answered {found} for {oid}"
            )));
        }
        if *kind != "blob" {
            return Err(corrupt(format!("object {oid} is a {kind}, not a blob")));
        }
        if size.is_empty() || !size.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(corrupt(format!(
                "cat-file --batch size does not parse: {header}"
            )));
        }
        let size: usize = size
            .parse()
            .map_err(|_| corrupt(format!("cat-file --batch size is too large: {header}")))?;
        if rest.len() <= size {
            return Err(corrupt(format!("cat-file --batch object {oid} is short")));
        }
        if rest[size] != b'\n' {
            return Err(corrupt(format!(
                "cat-file --batch object {oid} is not newline terminated"
            )));
        }
        blobs.insert(oid.clone(), rest[..size].to_vec());
        rest = &rest[size + 1..];
    }
    if !rest.is_empty() {
        return Err(corrupt("cat-file --batch output has trailing bytes"));
    }
    Ok(blobs)
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "a111111111111111111111111111111111111111";
    const B: &str = "2222222222222222222222222222222222222222";

    fn requested() -> Vec<String> {
        vec![A.to_owned(), B.to_owned()]
    }

    fn valid() -> Vec<u8> {
        let mut output = format!("{A} blob 5\n").into_bytes();
        output.extend_from_slice(b"a\0\nb\n\n");
        output.extend_from_slice(format!("{B} blob 0\n\n").as_bytes());
        output
    }

    fn refused(output: &[u8], requested: &[String]) -> ReadError {
        parse(output, requested).expect_err("malformed batch output must be refused")
    }

    #[test]
    fn exact_lengths_keep_newlines_and_nul_bytes() {
        let blobs = parse(&valid(), &requested()).expect("valid batch output");
        assert_eq!(blobs.len(), 2);
        assert_eq!(blobs[A], b"a\0\nb\n");
        assert_eq!(blobs[B], b"");
    }

    #[test]
    fn sha256_object_ids_are_accepted() {
        let oid = "3".repeat(64);
        let output = format!("{oid} blob 2\nhi\n").into_bytes();
        let blobs = parse(&output, std::slice::from_ref(&oid)).expect("sha256 batch output");
        assert_eq!(blobs[&oid], b"hi");
    }

    #[test]
    fn every_truncation_is_refused_as_corrupt() {
        let output = valid();
        for length in 0..output.len() {
            assert!(
                matches!(
                    refused(&output[..length], &requested()),
                    ReadError::Corrupt(_)
                ),
                "truncation at {length} was not refused as corrupt"
            );
        }
    }

    #[test]
    fn malformed_responses_are_refused_as_corrupt() {
        let one = vec![A.to_owned()];
        let cases: Vec<(String, Vec<u8>)> = vec![
            (
                "missing object".into(),
                format!("{A} missing\n").into_bytes(),
            ),
            (
                "non-blob object".into(),
                format!("{A} tree 0\n\n").into_bytes(),
            ),
            (
                "signed size".into(),
                format!("{A} blob +1\nx\n").into_bytes(),
            ),
            ("empty size".into(), format!("{A} blob \n\n").into_bytes()),
            (
                "overflowing size".into(),
                format!("{A} blob 99999999999999999999999\nx\n").into_bytes(),
            ),
            (
                "size beyond output".into(),
                format!("{A} blob 18446744073709551615\nx\n").into_bytes(),
            ),
            (
                "wrong object".into(),
                format!("{B} blob 1\nx\n").into_bytes(),
            ),
            (
                "uppercase object".into(),
                format!("{} blob 1\nx\n", A.to_uppercase()).into_bytes(),
            ),
            (
                "body not newline terminated".into(),
                format!("{A} blob 1\nxy").into_bytes(),
            ),
            (
                "trailing bytes".into(),
                format!("{A} blob 1\nx\n\n").into_bytes(),
            ),
            (
                "extra field".into(),
                format!("{A} blob 1 2\nx\n").into_bytes(),
            ),
            (
                "carriage return".into(),
                format!("{A} blob 1\r\nx\n").into_bytes(),
            ),
            ("no response".into(), Vec::new()),
        ];
        for (label, output) in cases {
            assert!(
                matches!(refused(&output, &one), ReadError::Corrupt(_)),
                "{label} was not refused as corrupt"
            );
        }
        assert!(
            matches!(
                refused(&valid(), &[B.to_owned(), A.to_owned()]),
                ReadError::Corrupt(_)
            ),
            "out of order"
        );
    }

    /// A small deterministic generator: the fuzz cases are reproducible.
    struct XorShift(u64);

    impl XorShift {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }

        fn below(&mut self, bound: usize) -> usize {
            usize::try_from(self.next() % u64::try_from(bound).expect("bound fits u64"))
                .expect("index fits usize")
        }
    }

    #[test]
    fn random_and_mutated_output_never_panics() {
        let mut random = XorShift(0x9e37_79b9_7f4a_7c15);
        let alphabet = format!("{A}{B} blobtreemissing0123456789\n\0\r+-");
        let alphabet = alphabet.as_bytes();
        for _ in 0..20_000 {
            let length = random.below(160);
            let bytes: Vec<u8> = (0..length)
                .map(|_| {
                    if random.below(2) == 0 {
                        alphabet[random.below(alphabet.len())]
                    } else {
                        u8::try_from(random.next() & 0xff).expect("masked to a byte")
                    }
                })
                .collect();
            let _ = parse(&bytes, &requested());
            let mut mutated = valid();
            for _ in 0..=random.below(4) {
                let at = random.below(mutated.len());
                mutated[at] = u8::try_from(random.next() & 0xff).expect("masked to a byte");
            }
            let _ = parse(&mutated, &requested());
        }
    }
}
