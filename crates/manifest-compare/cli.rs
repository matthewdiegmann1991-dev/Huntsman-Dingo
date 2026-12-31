use std::ffi::OsString;
use std::io::{Read, Write};

const HELP: &str = "Usage: manifest-compare [--html | --serve | --help]
  No options   Read a JSON manifest on stdin and write JSON
  --html       Read the same input and write an offline HTML report
  --serve      Start the local interface and print its loopback URL
  -h, --help   Show this help

Input limit: 65536 bytes, 1 to 256 records. Fields: artifact, source, sha256.
The comparison uses declared hashes only.";

#[derive(Debug, PartialEq)]
enum Mode {
    Json,
    Html,
    Serve,
    Help,
}

fn parse(mut args: impl Iterator<Item = OsString>) -> Result<Mode, &'static str> {
    match (args.next().as_deref(), args.next()) {
        (None, None) => Ok(Mode::Json),
        (Some(a), None) if a == "--html" => Ok(Mode::Html),
        (Some(a), None) if a == "--serve" => Ok(Mode::Serve),
        (Some(a), None) if a == "--help" || a == "-h" => Ok(Mode::Help),
        _ => Err("Invalid arguments. Run manifest-compare --help for usage."),
    }
}

pub(super) fn run(
    args: impl Iterator<Item = OsString>,
    input: impl Read,
    mut output: impl Write,
) -> Result<(), Box<dyn std::error::Error>> {
    match parse(args)? {
        Mode::Help => writeln!(output, "{HELP}")?,
        Mode::Serve => return Ok(crate::web::serve()?),
        mode @ (Mode::Json | Mode::Html) => {
            let mut data = Vec::new();
            input.take(65537).read_to_end(&mut data)?;
            let result = crate::compare(&data)?;
            if mode == Mode::Json {
                return Ok(crate::emit(output, &result)?);
            }
            output.write_all(crate::report::render(&result).as_bytes())?;
        }
    }
    Ok(output.flush()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct NoInput;
    impl Read for NoInput {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            panic!("unexpected stdin read")
        }
    }

    #[test]
    fn help_without_input() -> Result<(), Box<dyn std::error::Error>> {
        for flag in ["-h", "--help"] {
            let mut out = Vec::new();
            run([flag.into()].into_iter(), NoInput, &mut out)?;
            assert!(out.starts_with(b"Usage:"));
        }
        Ok(())
    }

    #[test]
    fn invalid_without_input() {
        for flags in [vec!["--bad"], vec!["--serve", "--html"], vec!["-h", "-h"]] {
            let args = flags.into_iter().map(OsString::from);
            assert!(run(args, NoInput, Vec::new()).is_err());
        }
    }

    #[test]
    fn exact_cli_fixtures() -> Result<(), Box<dyn std::error::Error>> {
        let input = include_bytes!("fixtures/case.json").as_slice();
        let mut out = Vec::new();
        run(std::iter::empty(), input, &mut out)?;
        let actual: serde_json::Value = serde_json::from_slice(&out)?;
        let expected: serde_json::Value =
            serde_json::from_str(include_str!("fixtures/expected.json"))?;
        assert_eq!(actual, expected);

        out.clear();
        run(["--html".into()].into_iter(), input, &mut out)?;
        assert_eq!(out.as_slice(), include_bytes!("fixtures/sample.html"));
        Ok(())
    }

    #[test]
    fn invalid_manifest_produces_no_output() {
        for flags in [vec![], vec!["--html"]] {
            let args = flags.into_iter().map(OsString::from);
            let mut out = Vec::new();
            assert!(run(args, b"[]".as_slice(), &mut out).is_err());
            assert!(out.is_empty());
        }
    }

    #[test]
    fn output_flush_errors_propagate() {
        struct FailFlush;
        impl Write for FailFlush {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Err(std::io::Error::other("fixture flush failure"))
            }
        }
        for flags in [vec![], vec!["--html"], vec!["--help"]] {
            let args = flags.into_iter().map(OsString::from);
            let err = run(
                args,
                include_bytes!("fixtures/case.json").as_slice(),
                FailFlush,
            )
            .expect_err("output flush failure must propagate");
            assert_eq!(err.to_string(), "fixture flush failure");
        }
    }

    #[test]
    fn server_mode() {
        assert_eq!(parse(["--serve".into()].into_iter()), Ok(Mode::Serve));
    }
}
