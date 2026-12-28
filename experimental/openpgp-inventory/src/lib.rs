//! Parses GnuPG --with-colons --fingerprint --fingerprint public-key listings.
//! This is a metadata parser, NOT a cryptographic signature verifier.
//! Run GnuPG in an isolated, read-only evidence workflow before consuming its output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    TooLarge,
    TooManyRecords,
    MalformedLine(usize),
    MissingPrimaryFingerprint,
    MissingSubkeyFingerprint,
    InvalidFingerprint(usize),
    UnexpectedFingerprint(usize),
    ConflictingFingerprint(usize),
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Limits {
    pub max_bytes: usize,
    pub max_records: usize,
    pub max_line_bytes: usize,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            max_bytes: 4 * 1024 * 1024,
            max_records: 20_000,
            max_line_bytes: 16_384,
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subkey {
    pub key_id: String,
    pub fingerprint: String,
    pub algorithm_code: String,
    pub created_epoch: Option<u64>,
    pub expires_epoch: Option<u64>,
    pub validity_code: String,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrimaryKey {
    pub key_id: String,
    pub fingerprint: String,
    pub algorithm_code: String,
    pub created_epoch: Option<u64>,
    pub expires_epoch: Option<u64>,
    pub validity_code: String,
    pub user_ids: Vec<String>,
    pub subkeys: Vec<Subkey>,
}
fn epoch(s: &str) -> Option<u64> {
    s.parse().ok()
}
fn fingerprint(s: &str) -> bool {
    (s.len() == 40 || s.len() == 64) && s.bytes().all(|b| b.is_ascii_hexdigit())
}
/// Input must be the output of a trusted GnuPG invocation with --with-colons.
/// The output itself is untrusted evidence; this function does not verify signatures.
pub fn parse_colons(data: &[u8], limits: &Limits) -> Result<Vec<PrimaryKey>, Error> {
    if data.len() > limits.max_bytes {
        return Err(Error::TooLarge);
    }
    let text = std::str::from_utf8(data).map_err(|_| Error::MalformedLine(0))?;
    let mut keys: Vec<PrimaryKey> = Vec::new();
    let mut pending_subkey: Option<Subkey> = None;
    let mut record_count = 0usize;
    for (idx, line) in text.lines().enumerate() {
        let line_no = idx + 1;
        if line.len() > limits.max_line_bytes {
            return Err(Error::MalformedLine(line_no));
        }
        if line.is_empty() {
            continue;
        }
        record_count += 1;
        if record_count > limits.max_records {
            return Err(Error::TooManyRecords);
        }
        let fields: Vec<&str> = line.split(':').collect();
        if fields.len() < 10 {
            return Err(Error::MalformedLine(line_no));
        }
        let field = |i: usize| fields.get(i).copied().unwrap_or("");
        match field(0) {
            "pub" => {
                if let Some(sub) = pending_subkey.take() {
                    if sub.fingerprint.is_empty() {
                        return Err(Error::MissingSubkeyFingerprint);
                    }
                    if let Some(key) = keys.last_mut() {
                        key.subkeys.push(sub);
                    }
                }
                if keys.last().is_some_and(|key| key.fingerprint.is_empty()) {
                    return Err(Error::MissingPrimaryFingerprint);
                }
                keys.push(PrimaryKey {
                    key_id: field(4).to_owned(),
                    fingerprint: String::new(),
                    algorithm_code: field(3).to_owned(),
                    created_epoch: epoch(field(5)),
                    expires_epoch: epoch(field(6)),
                    validity_code: field(1).to_owned(),
                    user_ids: Vec::new(),
                    subkeys: Vec::new(),
                });
            }
            "sub" => {
                if let Some(sub) = pending_subkey.take() {
                    if sub.fingerprint.is_empty() {
                        return Err(Error::MissingSubkeyFingerprint);
                    }
                    if let Some(key) = keys.last_mut() {
                        key.subkeys.push(sub);
                    }
                }
                if keys.is_empty() {
                    return Err(Error::MalformedLine(line_no));
                }
                pending_subkey = Some(Subkey {
                    key_id: field(4).to_owned(),
                    fingerprint: String::new(),
                    algorithm_code: field(3).to_owned(),
                    created_epoch: epoch(field(5)),
                    expires_epoch: epoch(field(6)),
                    validity_code: field(1).to_owned(),
                });
            }
            "fpr" => {
                let value = field(9);
                if !fingerprint(value) {
                    return Err(Error::InvalidFingerprint(line_no));
                }
                if let Some(sub) = pending_subkey.as_mut() {
                    if !sub.fingerprint.is_empty() {
                        return Err(Error::ConflictingFingerprint(line_no));
                    }
                    sub.fingerprint = value.to_ascii_uppercase();
                } else if let Some(key) = keys.last_mut() {
                    if !key.fingerprint.is_empty() {
                        return Err(Error::ConflictingFingerprint(line_no));
                    }
                    key.fingerprint = value.to_ascii_uppercase();
                } else {
                    return Err(Error::UnexpectedFingerprint(line_no));
                }
            }
            "uid" => {
                if let Some(key) = keys.last_mut() {
                    key.user_ids.push(field(9).to_owned());
                } else {
                    return Err(Error::MalformedLine(line_no));
                }
            }
            _ => {}
        }
    }
    if let Some(sub) = pending_subkey {
        if sub.fingerprint.is_empty() {
            return Err(Error::MissingSubkeyFingerprint);
        }
        if let Some(key) = keys.last_mut() {
            key.subkeys.push(sub);
        }
    }
    if keys.iter().any(|key| key.fingerprint.is_empty()) {
        return Err(Error::MissingPrimaryFingerprint);
    }
    Ok(keys)
}
/// A matching fingerprint is identity correlation, not proof of current control.
pub fn matching_fingerprints<'a>(keys: &'a [PrimaryKey], expected: &str) -> Vec<&'a PrimaryKey> {
    keys.iter()
        .filter(|key| {
            key.fingerprint.eq_ignore_ascii_case(expected)
                || key
                    .subkeys
                    .iter()
                    .any(|sub| sub.fingerprint.eq_ignore_ascii_case(expected))
        })
        .collect()
}
#[cfg(test)]
mod tests {
    use super::*;
    const PRIMARY: &str = "67D0E84BBAEB10507BD8AA1210AB8221D574DAD7";
    const SUB: &str = "B7EDA21D27DFA75B25ADB94BA88EBC5B76AA44D1";
    fn fixture() -> String {
        format!("pub:e:2048:1:10AB8221D574DAD7:1632000000:1695000000::::\nfpr:::::::::{PRIMARY}:\nuid:e::::::::INCD 119 <team@cyber.gov.il>:\nsub:e:2048:1:A88EBC5B76AA44D1:1632000000:1695000000::::\nfpr:::::::::{SUB}:\n")
    }
    #[test]
    fn retains_primary_subkey_and_user_id() {
        let keys = parse_colons(fixture().as_bytes(), &Limits::default()).expect("valid fixture");
        assert_eq!(keys.len(), 1);
        assert_eq!(keys[0].fingerprint, PRIMARY);
        assert_eq!(keys[0].subkeys[0].fingerprint, SUB);
        assert_eq!(
            keys[0].user_ids,
            vec!["INCD 119 <team@cyber.gov.il>".to_owned()]
        );
        assert_eq!(matching_fingerprints(&keys, SUB).len(), 1);
    }
    #[test]
    fn rejects_unbound_fingerprint() {
        assert!(matches!(
            parse_colons(
                b"fpr:::::::::67D0E84BBAEB10507BD8AA1210AB8221D574DAD7:\n",
                &Limits::default()
            ),
            Err(Error::UnexpectedFingerprint(1))
        ));
    }
    #[test]
    fn rejects_missing_subkey_fingerprint() {
        let text = format!("pub:e:2048:1:10AB8221D574DAD7:1:2::::\nfpr:::::::::{PRIMARY}:\nsub:e:2048:1:A88EBC5B76AA44D1:1:2::::\n");
        assert_eq!(
            parse_colons(text.as_bytes(), &Limits::default()),
            Err(Error::MissingSubkeyFingerprint)
        );
    }
    #[test]
    fn bounded_input() {
        assert_eq!(
            parse_colons(
                b"012345",
                &Limits {
                    max_bytes: 3,
                    ..Limits::default()
                }
            ),
            Err(Error::TooLarge)
        );
    }
}
