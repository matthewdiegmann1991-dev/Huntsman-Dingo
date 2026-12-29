//! Offline checks only. Passing a checksum does not prove registration.
#![forbid(unsafe_code)]

use serde::Serialize;
use std::io::{self, Write};
use std::process::ExitCode;

#[derive(Debug, Serialize)]
struct Identifier {
    scheme: String,
    canonical: String,
    method: &'static str,
}

fn digits(s: &[u8]) -> bool {
    !s.is_empty() && s.iter().all(u8::is_ascii_digit)
}

fn letters(s: &[u8]) -> bool {
    s.iter().all(u8::is_ascii_uppercase)
}

fn alnum(s: &[u8]) -> bool {
    s.iter().all(u8::is_ascii_alphanumeric)
}

fn value(b: u8) -> u32 {
    u32::from(if b.is_ascii_digit() {
        b - b'0'
    } else {
        b - b'A' + 10
    })
}

fn digit_sum(n: u32) -> u32 {
    n / 10 + n % 10
}

fn lei(s: &[u8]) -> bool {
    if s.len() != 20 || !alnum(s) || !digits(&s[18..]) {
        return false;
    }
    s.iter().fold(0, |acc, &b| {
        let scale = if b.is_ascii_digit() { 10 } else { 100 };
        (acc * scale + value(b)) % 97
    }) == 1
}

// Expand letters into their two decimal digits from right to left.
fn luhn(s: &[u8]) -> bool {
    let mut sum = 0;
    let mut double = false;
    let mut push = |n| {
        sum += if double { digit_sum(n * 2) } else { n };
        double = !double;
    };
    for &b in s.iter().rev() {
        let n = value(b);
        push(n % 10);
        if n >= 10 {
            push(n / 10);
        }
    }
    sum.is_multiple_of(10)
}

fn cusip(s: &[u8]) -> bool {
    if s.len() != 9 || !s[8].is_ascii_digit() {
        return false;
    }
    let mut sum = 0;
    for (i, &b) in s.iter().enumerate() {
        let n = match b {
            b'*' => 36,
            b'@' => 37,
            b'#' => 38,
            _ if b.is_ascii_alphanumeric() => value(b),
            _ => return false,
        };
        sum += digit_sum(if i % 2 == 0 { n } else { 2 * n });
    }
    sum.is_multiple_of(10)
}

fn abn(s: &[u8]) -> bool {
    const WEIGHTS: [u32; 11] = [10, 1, 3, 5, 7, 9, 11, 13, 15, 17, 19];
    if s.len() != 11 || !digits(s) || s[0] == b'0' {
        return false;
    }
    let sum: u32 = s.iter().zip(WEIGHTS).map(|(&b, w)| value(b) * w).sum();
    (sum - WEIGHTS[0]).is_multiple_of(89)
}

fn validate(kind: &str, input: &str) -> Option<Identifier> {
    if [kind, input]
        .iter()
        .any(|v| v.len() > 128 || !v.is_ascii() || v.bytes().any(|b| b.is_ascii_control()))
    {
        return None;
    }
    let scheme = kind.trim().to_ascii_lowercase();
    let mut canonical = input.trim().to_ascii_uppercase();
    if matches!(scheme.as_str(), "abn" | "ica") {
        let mut previous_digit = false;
        for b in canonical.bytes() {
            if !b.is_ascii_digit() && (!previous_digit || !matches!(b, b' ' | b'-')) {
                return None;
            }
            previous_digit = b.is_ascii_digit();
        }
        if !previous_digit {
            return None;
        }
        canonical.retain(|c| c.is_ascii_digit());
    }
    let s = canonical.as_bytes();
    if !s.iter().any(|&b| b != b'0') {
        return None;
    }
    let method = match scheme.as_str() {
        "lei" if lei(s) => "mod97",
        "isin" if s.len() == 12 && letters(&s[..2]) && s[11].is_ascii_digit() && alnum(s) => {
            if !luhn(s) {
                return None;
            }
            "luhn"
        }
        "cusip" if cusip(s) => "cusip",
        "ica" if s.len() == 9 && s[0] == b'5' && (b'1'..=b'8').contains(&s[1]) && luhn(s) => "luhn",
        "abn" if abn(s) => "mod89",
        "bic" if matches!(s.len(), 8 | 11) && letters(&s[..6]) && alnum(&s[6..]) => "format",
        "cik" => {
            let n = canonical.strip_prefix("CIK").unwrap_or(&canonical);
            if n.len() > 10 || !digits(n.as_bytes()) || n.bytes().all(|b| b == b'0') {
                return None;
            }
            canonical = format!("{n:0>10}");
            "format"
        }
        "uk" if s.len() <= 8 && digits(s) => {
            canonical = format!("{canonical:0>8}");
            "format"
        }
        "uk" if s.len() == 8
            && ((letters(&s[..2]) && digits(&s[2..])) || (s[0] == b'R' && digits(&s[1..]))) =>
        {
            "format"
        }
        _ => return None,
    };
    Some(Identifier {
        scheme,
        canonical,
        method,
    })
}

fn run() -> Option<()> {
    let mut args = std::env::args_os().skip(1);
    let kind = args.next()?;
    let input = args.next()?;
    if args.next().is_some() {
        return None;
    }
    let id = validate(kind.to_str()?, input.to_str()?)?;
    let mut out = io::stdout().lock();
    serde_json::to_writer(&mut out, &id).ok()?;
    out.write_all(b"\n").ok()
}

fn main() -> ExitCode {
    if run().is_some() {
        ExitCode::SUCCESS
    } else {
        eprintln!(
            "corporate_registry: expected a valid lei|isin|cusip|ica|abn|bic|cik|uk and value"
        );
        ExitCode::FAILURE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checksum_vectors_and_mutations() {
        for (kind, raw, expected) in [
            ("lei", "fjsunzkfnq5ypj5ot455", "FJSUNZKFNQ5YPJ5OT455"),
            ("isin", "US7134481081", "US7134481081"),
            ("isin", "IL0004750209", "IL0004750209"),
            ("cusip", "713448108", "713448108"),
            ("ica", "520-003-781", "520003781"),
            ("abn", "54 610 084 707", "54610084707"),
        ] {
            assert_eq!(validate(kind, raw).expect("valid").canonical, expected);
            let mut wrong = expected.to_string();
            wrong.pop();
            wrong.push('0');
            assert!(validate(kind, &wrong).is_none());
        }
    }

    #[test]
    fn formats_and_preserves_leading_zeroes() {
        for (kind, raw, expected) in [
            ("CIK", "cik77476", "0000077476"),
            ("uk", "12345", "00012345"),
            ("uk", "sc123456", "SC123456"),
            ("uk", "R0001234", "R0001234"),
            ("bic", "pepius33xxx", "PEPIUS33XXX"),
        ] {
            let id = validate(kind, raw).expect("valid");
            assert_eq!(id.canonical, expected);
            assert_eq!(id.method, "format");
        }
    }

    #[test]
    fn rejects_invalid_input_without_panics() {
        for (kind, raw) in [
            ("cik", "מ"),
            ("cik", "CIK"),
            ("cik", "CIK0000"),
            ("cik", "1\n"),
            ("cik", "12345678901"),
            ("abn", "04 610 084 707"),
            ("ica", "520--003781"),
            ("ica", "520003781-"),
            ("lei", "FJSUNZKFNQ5YPJ5OT4AA"),
            ("bic", "PEP1US33"),
            ("isin", "US713448108!"),
            ("cusip", "000000000"),
            ("uk", "SC12345"),
            ("other", "123"),
        ] {
            assert!(validate(kind, raw).is_none());
        }
        assert!(validate("cik", &" ".repeat(129)).is_none());
    }
}
