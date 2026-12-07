//! Argument parsing for the `arxiv-converter` binary.

use std::path::PathBuf;

use crate::convert::Options;
use crate::error::Error;

/// Parsed CLI invocation.
#[derive(Debug)]
pub enum Parsed {
    Help,
    Run(Options),
}

pub fn help_text() -> &'static str {
    "\
Package a LaTeX project into an arXiv-ready directory.

Usage:
  arxiv-converter [options] <src_dir>

Arguments:
  src_dir                 Project directory containing main.tex or Main.tex

Options:
  -d, --dest-dir, --dest_dir <dir>
                          Directory to write. Default: <src_dir>-converted
  -o, --overwrite         Replace the destination directory if it exists
      --remove-hyperref   Comment out a sole \\usepackage{hyperref}
  -h, --help              Show this help

The tool inlines \\input and \\include, strips full-line comments, flattens
figures to fig1.pdf, fig2.pdf, ..., converts EPS figures with epstopdf, and
runs pdflatex and bibtex (shell escape disabled) so the .bbl can be inlined.
Local .sty files are copied. The bundle must be at most 10 MB.

Requires pdflatex and bibtex, plus epstopdf when a figure is EPS.
"
}

/// Destination used when the CLI is not given `-d`.
pub fn default_dest_dir(src: &std::path::Path) -> PathBuf {
    let raw = src.to_string_lossy();
    let trimmed = raw.trim_end_matches(['/', '\\']);
    let base = if trimmed.is_empty() {
        raw.as_ref()
    } else {
        trimmed
    };
    PathBuf::from(format!("{base}-converted"))
}

pub fn parse_args<I, S>(args: I) -> Result<Parsed, Error>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut src: Option<PathBuf> = None;
    let mut dest: Option<PathBuf> = None;
    let mut overwrite = false;
    let mut remove_hyperref = false;
    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        match arg.as_ref() {
            "-h" | "--help" => return Ok(Parsed::Help),
            "-o" | "--overwrite" => overwrite = true,
            "--remove-hyperref" => remove_hyperref = true,
            "-d" | "--dest-dir" | "--dest_dir" => {
                let Some(value) = iter.next() else {
                    return Err(Error::Usage {
                        message: "--dest-dir requires a directory".into(),
                    });
                };
                dest = Some(PathBuf::from(value.as_ref()));
            }
            flag if flag.starts_with('-') => {
                return Err(Error::Usage {
                    message: format!("unknown argument {flag}"),
                });
            }
            positional => {
                if src.is_some() {
                    return Err(Error::Usage {
                        message: format!("unexpected extra argument {positional}"),
                    });
                }
                src = Some(PathBuf::from(positional));
            }
        }
    }
    let Some(src_dir) = src else {
        return Err(Error::Usage {
            message: "missing source directory".into(),
        });
    };
    let dest_dir = dest.unwrap_or_else(|| default_dest_dir(&src_dir));
    let mut options = Options::new(src_dir, dest_dir);
    options.overwrite = overwrite;
    options.remove_hyperref = remove_hyperref;
    Ok(Parsed::Run(options))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_flags_and_default_destination() {
        let parsed = parse_args(["papers/my-paper", "--remove-hyperref", "-o"]).unwrap();
        match parsed {
            Parsed::Run(options) => {
                assert_eq!(options.src_dir, PathBuf::from("papers/my-paper"));
                assert_eq!(options.dest_dir, PathBuf::from("papers/my-paper-converted"));
                assert!(options.overwrite);
                assert!(options.remove_hyperref);
                assert_eq!(options.max_bytes, crate::ARXIV_SIZE_LIMIT_BYTES);
            }
            Parsed::Help => panic!("expected a run"),
        }
    }

    #[test]
    fn dest_flag_and_help() {
        let parsed = parse_args(["-d", "out", "src"]).unwrap();
        match parsed {
            Parsed::Run(options) => assert_eq!(options.dest_dir, PathBuf::from("out")),
            Parsed::Help => panic!("expected a run"),
        }
        assert!(matches!(parse_args(["--help", "src"]), Ok(Parsed::Help)));
        assert!(parse_args(["--dest-dir"]).is_err());
        assert!(parse_args(["src", "extra"]).is_err());
        assert_eq!(
            default_dest_dir(std::path::Path::new("paper/")),
            PathBuf::from("paper-converted")
        );
    }
}
