//! Failures returned by the packager.

use std::fmt;
use std::io;
use std::path::PathBuf;

/// Error from argument parsing or packaging.
#[derive(Debug)]
pub enum Error {
    Io {
        path: Option<PathBuf>,
        source: io::Error,
    },
    MainFileNotFound {
        dir: PathBuf,
    },
    DestExists {
        path: PathBuf,
    },
    NotADirectory {
        path: PathBuf,
    },
    OverlappingPaths {
        src: PathBuf,
        dest: PathBuf,
    },
    UnsafeDestination {
        path: PathBuf,
    },
    PathEscape {
        relative: String,
    },
    MissingFile {
        path: String,
    },
    NotAFile {
        path: String,
    },
    Cycle {
        file: String,
    },
    MultipleBibliographies {
        files: Vec<String>,
    },
    UnsupportedFigure {
        path: String,
    },
    ToolMissing {
        tool: String,
    },
    ToolFailed {
        tool: String,
        detail: String,
    },
    EmptyToolOutput {
        tool: String,
        path: String,
    },
    DocumentTooLarge {
        bytes: u64,
        limit: u64,
    },
    Usage {
        message: String,
    },
}

impl Error {
    pub(crate) fn io(path: &std::path::Path, source: io::Error) -> Self {
        Error::Io {
            path: Some(path.to_path_buf()),
            source,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io { path, source } => match path {
                Some(path) => write!(f, "io error at {}: {source}", path.display()),
                None => write!(f, "io error: {source}"),
            },
            Error::MainFileNotFound { dir } => write!(
                f,
                "failed to find main.tex or Main.tex in {}",
                dir.display()
            ),
            Error::DestExists { path } => write!(
                f,
                "target directory {} already exists (pass --overwrite to replace it)",
                path.display()
            ),
            Error::NotADirectory { path } => {
                write!(f, "source is not a directory: {}", path.display())
            }
            Error::OverlappingPaths { src, dest } => write!(
                f,
                "source {} and destination {} must be separate directories",
                src.display(),
                dest.display()
            ),
            Error::UnsafeDestination { path } => {
                write!(f, "refusing to use {} as the destination", path.display())
            }
            Error::PathEscape { relative } => write!(
                f,
                "refusing to access a path outside the project: {relative}"
            ),
            Error::MissingFile { path } => {
                write!(f, "missing file referenced by the project: {path}")
            }
            Error::NotAFile { path } => write!(f, "expected a file, found something else: {path}"),
            Error::Cycle { file } => write!(f, "cyclic \\input or \\include while reading {file}"),
            Error::MultipleBibliographies { files } => write!(
                f,
                "found more than one bibliography ({}); arXiv packaging keeps a single .bib",
                files.join(", ")
            ),
            Error::UnsupportedFigure { path } => write!(
                f,
                "unsupported figure {path} (only .eps and .pdf are packaged)"
            ),
            Error::ToolMissing { tool } => write!(
                f,
                "{tool} was not found on PATH (install a TeX distribution that provides it)"
            ),
            Error::ToolFailed { tool, detail } => write!(f, "{tool} failed: {detail}"),
            Error::EmptyToolOutput { tool, path } => {
                write!(f, "{tool} did not produce {path}")
            }
            Error::DocumentTooLarge { bytes, limit } => write!(
                f,
                "document is too large ({bytes} bytes; limit is {limit} bytes)"
            ),
            Error::Usage { message } => write!(f, "{message}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

impl From<io::Error> for Error {
    fn from(source: io::Error) -> Self {
        Error::Io { path: None, source }
    }
}
