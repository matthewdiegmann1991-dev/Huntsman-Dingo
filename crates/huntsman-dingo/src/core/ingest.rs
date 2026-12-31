#![forbid(unsafe_code)]

const SECRET_KEYS: [&str; 9] = [
    "password",
    "passwd",
    "secret",
    "api_key",
    "apikey",
    "token",
    "recovery_code",
    "authorization",
    "bearer ",
];

pub fn is_safe_archive_path(entry_path: &str) -> bool {
    if entry_path.is_empty()
        || entry_path.contains('\0')
        || entry_path.contains("//")
        || entry_path.contains('\\')
        || entry_path.contains(':')
        || entry_path.ends_with('/')
        || entry_path.starts_with('/')
        || entry_path.starts_with('\\')
    {
        return false;
    }
    let bytes = entry_path.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return false;
    }
    !entry_path
        .split('/')
        .any(|seg| seg == ".." || seg == "." || seg.is_empty())
}

pub fn within_decompression_budget(
    compressed_bytes: u64,
    uncompressed_bytes: u64,
    max_ratio: u64,
    max_total_bytes: u64,
) -> bool {
    if uncompressed_bytes > max_total_bytes {
        return false;
    }
    if compressed_bytes == 0 {
        return uncompressed_bytes == 0;
    }
    compressed_bytes
        .checked_mul(max_ratio)
        .is_some_and(|limit| uncompressed_bytes <= limit)
}

pub fn contains_secret_indicator(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    SECRET_KEYS.iter().any(|k| {
        lower.match_indices(*k).any(|(pos, _)| {
            let after = lower[pos + k.len()..].trim_start_matches([' ', '\t']);
            k.ends_with(' ') || after.starts_with(['=', ':', '"'])
        })
    })
}

pub fn redact_sensitive_lines(input: &str) -> (String, usize) {
    let mut kept = Vec::new();
    let mut redacted = 0_usize;
    for line in input.lines() {
        if contains_secret_indicator(line) {
            redacted += 1;
            kept.push("[REDACTED_SENSITIVE_FIELD]".to_string());
        } else {
            kept.push(line.to_string());
        }
    }
    (kept.join("\n"), redacted)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_archive_path_traversal_and_double_slashes() {
        assert!(is_safe_archive_path("records/2026/sample.json"));
        assert!(!is_safe_archive_path("../etc/passwd"));
        assert!(!is_safe_archive_path("a/../../b"));
        assert!(!is_safe_archive_path("a//b"));
        assert!(!is_safe_archive_path("a\\\\b"));
        assert!(!is_safe_archive_path("/abs/path"));
        assert!(!is_safe_archive_path("C:\\windows\\system32"));
        assert!(!is_safe_archive_path("bad\0name"));
        assert!(!is_safe_archive_path("a/./b"));
        assert!(!is_safe_archive_path("./a"));
        assert!(!is_safe_archive_path("a/"));
        assert!(!is_safe_archive_path("records/file.txt:alternate"));
        assert!(!is_safe_archive_path("records/a:b"));
        assert!(is_safe_archive_path("a/.hidden/file.txt"));
    }

    #[test]
    fn archive_path_validation_rejects_aliases_at_every_segment() {
        for prefix in ["", "parent/", "parent/child/"] {
            for suffix in ["", "/tail"] {
                for segment in [".", "..", "a:b", "a\\\\b"] {
                    let path = format!("{prefix}{segment}{suffix}");
                    assert!(!is_safe_archive_path(&path), "accepted alias: {path:?}");
                }
            }
        }
        for path in [
            "one/two/three.json",
            "one/.hidden/file",
            "one/file name.txt",
            "unicode/資料.json",
        ] {
            assert!(is_safe_archive_path(path), "rejected valid path: {path:?}");
        }
    }

    #[test]
    fn guards_against_decompression_bombs() {
        assert!(within_decompression_budget(1_000, 10_000, 20, 100_000));
        assert!(!within_decompression_budget(1_000, 50_000, 20, 100_000));
        assert!(!within_decompression_budget(10_000, 200_000, 50, 100_000));
        assert!(!within_decompression_budget(0, 10, 20, 100));
        assert!(!within_decompression_budget(u64::MAX, 1, 2, u64::MAX));
        assert!(within_decompression_budget(u64::MAX, u64::MAX, 1, u64::MAX));
        assert!(!within_decompression_budget(1, 1, 0, 100));
    }

    #[test]
    fn redacts_secret_lines_before_indexing() {
        let sample = "host=example.org\napi_key=abc123\npassword: hidden\ntitle=public report\n";
        let (clean, count) = redact_sensitive_lines(sample);
        assert_eq!(count, 2);
        assert!(clean.contains("host=example.org"));
        assert!(clean.contains("title=public report"));
        assert!(!clean.contains("abc123"));
        assert!(!clean.contains("hidden"));
    }

    #[test]
    fn preserves_benign_text_without_false_redaction() {
        let sample = "status=verified\nsource=data.gov.au\n";
        let (clean, count) = redact_sensitive_lines(sample);
        assert_eq!(count, 0);
        assert_eq!(clean, "status=verified\nsource=data.gov.au");
    }
    #[test]
    fn redacts_sensitive_fields_after_repeated_mentions_and_whitespace() {
        for line in [
            "password policy; password=synthetic",
            "token\t=synthetic",
            "API_KEY   : synthetic",
            "secret note; SECRET : synthetic",
            "authorization\t : synthetic",
        ] {
            let (clean, count) = redact_sensitive_lines(line);
            assert_eq!(count, 1, "synthetic field must be removed");
            assert_eq!(clean, "[REDACTED_SENSITIVE_FIELD]");
        }
        for line in ["password policy", "token status", "key rotation guidance"] {
            assert_eq!(redact_sensitive_lines(line), (line.to_string(), 0));
        }
    }
}
