//! Turn a multi-file LaTeX project into one arXiv upload directory.

use std::collections::HashSet;
use std::env;
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Component, Path, PathBuf};

use crate::error::Error;
use crate::scan::{
    collect_bibliographies, collect_local_styles, comment_hyperref, expand_inputs, find_main_file,
    insert_bbl, normalize_rel, read_text_lines, remove_full_line_comments, resolve_inside,
    rewrite_graphics,
};
use crate::toolchain::Toolchain;
use crate::ARXIV_SIZE_LIMIT_BYTES;

/// Inputs for [`convert`].
#[derive(Debug, Clone)]
pub struct Options {
    pub src_dir: PathBuf,
    pub dest_dir: PathBuf,
    pub overwrite: bool,
    pub remove_hyperref: bool,
    /// Bundle size limit in bytes. The CLI always uses [`ARXIV_SIZE_LIMIT_BYTES`].
    pub max_bytes: u64,
}

impl Options {
    pub fn new(src_dir: PathBuf, dest_dir: PathBuf) -> Self {
        Self {
            src_dir,
            dest_dir,
            overwrite: false,
            remove_hyperref: false,
            max_bytes: ARXIV_SIZE_LIMIT_BYTES,
        }
    }
}

/// What [`convert`] wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub dest_dir: PathBuf,
    pub main_file: String,
    pub figures: Vec<String>,
    pub bytes: u64,
}

/// Package `options.src_dir` into `options.dest_dir`.
///
/// `tools` runs `pdflatex`, and `bibtex` / `epstopdf` when the project needs them.
/// Shell escape is disabled. Figure and input paths must stay inside the source tree.
pub fn convert(options: &Options, tools: &dyn Toolchain) -> Result<Report, Error> {
    if options.max_bytes == 0 {
        return Err(Error::Usage {
            message: "size limit must be greater than zero".into(),
        });
    }
    let src = canonicalize_source(&options.src_dir)?;
    let expected_dest = plan_destination(&src, &options.dest_dir)?;

    let main_name = find_main_file(&src)?;
    println!("Found main file {}", src.join(&main_name).display());

    let mut lines = expand_inputs(&src, &main_name)?;
    lines = remove_full_line_comments(lines);
    let figures = rewrite_graphics(&mut lines)?;
    let bibs = collect_bibliographies(&lines)?;
    if bibs.len() > 1 {
        return Err(Error::MultipleBibliographies { files: bibs });
    }
    let styles = collect_local_styles(&src, &lines)?;

    let mut figure_bytes = 0u64;
    for figure in &figures {
        let path = resolve_inside(&src, &figure.src_rel)?;
        let len = fs::metadata(&path)
            .map_err(|err| Error::io(&path, err))?
            .len();
        figure_bytes = figure_bytes.saturating_add(len);
    }
    if figure_bytes > options.max_bytes {
        return Err(Error::DocumentTooLarge {
            bytes: figure_bytes,
            limit: options.max_bytes,
        });
    }
    if let Some(bib) = bibs.first() {
        resolve_inside(&src, bib)?;
    }

    let dest = prepare_dest(&options.dest_dir, options.overwrite, &expected_dest)?;
    println!("Writing arXiv bundle to {}", dest.display());

    let href_lines = lines.clone();
    if options.remove_hyperref {
        comment_hyperref(&mut lines);
    }
    let href_name = href_tex_name(&main_name)?;
    write_lines(&dest.join(&href_name), &href_lines)?;

    for sty in &styles {
        copy_inside(&src, &dest, sty, sty)?;
    }
    for figure in &figures {
        copy_inside(&src, &dest, &figure.src_rel, &figure.staged_name)?;
    }

    let mut output_figs = Vec::with_capacity(figures.len());
    if figures.iter().any(|figure| !is_pdf(&figure.staged_name)) {
        println!("Converting figures to pdf");
    }
    for figure in &figures {
        if is_pdf(&figure.staged_name) {
            output_figs.push(figure.staged_name.clone());
            continue;
        }
        tools.run(
            "epstopdf",
            &epstopdf_args(&figure.staged_name, &figure.output_name),
            &dest,
        )?;
        let pdf_path = join_inside(&dest, &figure.output_name)?;
        let pdf_meta = fs::metadata(&pdf_path).map_err(|_| Error::EmptyToolOutput {
            tool: "epstopdf".into(),
            path: figure.output_name.clone(),
        })?;
        if pdf_meta.len() == 0 {
            return Err(Error::EmptyToolOutput {
                tool: "epstopdf".into(),
                path: figure.output_name.clone(),
            });
        }
        let staged = join_inside(&dest, &figure.staged_name)?;
        if staged != pdf_path && staged.exists() {
            fs::remove_file(&staged).map_err(|err| Error::io(&staged, err))?;
        }
        output_figs.push(figure.output_name.clone());
    }

    if let Some(bib) = bibs.first() {
        copy_inside(&src, &dest, bib, bib)?;
    }

    println!("Running pdflatex");
    tools.run("pdflatex", &pdflatex_args(&href_name), &dest)?;

    if let Some(bib) = bibs.first() {
        let stem = href_name.trim_end_matches(".tex");
        println!("Running bibtex");
        tools.run("bibtex", &[stem.to_string()], &dest)?;
        let bbl_path = dest.join(format!("{stem}.bbl"));
        if !bbl_path.is_file() {
            return Err(Error::EmptyToolOutput {
                tool: "bibtex".into(),
                path: format!("{stem}.bbl"),
            });
        }
        let bbl_lines = read_text_lines(&bbl_path)?;
        lines = insert_bbl(&lines, &bbl_lines);
        let bib_dest = join_inside(&dest, bib)?;
        if bib_dest.is_file() {
            fs::remove_file(&bib_dest).map_err(|err| Error::io(&bib_dest, err))?;
        }
    }

    write_lines(&dest.join(&main_name), &lines)?;

    let mut keep = HashSet::new();
    keep.insert(main_name.clone());
    for figure in &output_figs {
        keep.insert(figure.clone());
    }
    for sty in &styles {
        if !sty.contains('/') {
            keep.insert(sty.clone());
        }
    }
    println!("Clean up destination directory");
    cleanup_dest(&dest, &keep)?;

    let bytes = directory_size(&dest)?;
    if bytes > options.max_bytes {
        return Err(Error::DocumentTooLarge {
            bytes,
            limit: options.max_bytes,
        });
    }

    Ok(Report {
        dest_dir: dest,
        main_file: main_name,
        figures: output_figs,
        bytes,
    })
}

pub(crate) fn pdflatex_args(tex_file: &str) -> Vec<String> {
    vec![
        "-no-shell-escape".to_string(),
        "-interaction=nonstopmode".to_string(),
        "-halt-on-error".to_string(),
        "-file-line-error".to_string(),
        tex_file.to_string(),
    ]
}

fn epstopdf_args(staged: &str, output: &str) -> Vec<String> {
    vec![format!("--outfile={output}"), staged.to_string()]
}

fn href_tex_name(main_name: &str) -> Result<String, Error> {
    let Some(stem) = main_name.strip_suffix(".tex") else {
        return Err(Error::Usage {
            message: format!("main file {main_name} does not end in .tex"),
        });
    };
    Ok(format!("{stem}_with_href.tex"))
}

fn is_pdf(name: &str) -> bool {
    name.rsplit_once('.')
        .map(|(_, ext)| ext.eq_ignore_ascii_case("pdf"))
        .unwrap_or(false)
}

fn canonicalize_source(src: &Path) -> Result<PathBuf, Error> {
    let meta = match fs::metadata(src) {
        Ok(meta) => meta,
        Err(err) if err.kind() == ErrorKind::NotFound => {
            return Err(Error::NotADirectory {
                path: src.to_path_buf(),
            });
        }
        Err(err) => return Err(Error::io(src, err)),
    };
    if !meta.is_dir() {
        return Err(Error::NotADirectory {
            path: src.to_path_buf(),
        });
    }
    src.canonicalize().map_err(|err| Error::io(src, err))
}

fn plan_destination(src_canon: &Path, dest: &Path) -> Result<PathBuf, Error> {
    if dest.as_os_str().is_empty() {
        return Err(Error::Usage {
            message: "destination path is empty".into(),
        });
    }
    let abs = absolute_dest(dest)?;
    if is_denied(&abs) || is_home(&abs) || is_sensitive(&abs) {
        return Err(Error::UnsafeDestination { path: abs });
    }

    let mut existing = abs.clone();
    let mut missing = Vec::new();
    loop {
        if existing.as_os_str().is_empty() {
            return Err(Error::UnsafeDestination { path: abs });
        }
        match fs::symlink_metadata(&existing) {
            Ok(meta) => {
                // The destination itself must not be a symlink: overwrite would
                // delete the target. Ancestors are resolved and checked below.
                if meta.file_type().is_symlink() && missing.is_empty() {
                    return Err(Error::UnsafeDestination { path: existing });
                }
                break;
            }
            Err(err) if err.kind() == ErrorKind::NotFound => {
                let Some(name) = existing.file_name().map(|name| name.to_os_string()) else {
                    return Err(Error::UnsafeDestination { path: abs });
                };
                missing.push(name);
                existing.pop();
            }
            Err(err) => return Err(Error::io(&existing, err)),
        }
    }
    missing.reverse();
    let ancestor = existing
        .canonicalize()
        .map_err(|err| Error::io(&existing, err))?;
    if missing.is_empty() && (is_denied(&ancestor) || is_home(&ancestor) || is_sensitive(&ancestor))
    {
        return Err(Error::UnsafeDestination { path: ancestor });
    }
    let mut expected = ancestor;
    for part in missing {
        expected.push(part);
    }
    if is_denied(&expected) || is_home(&expected) || is_sensitive(&expected) {
        return Err(Error::UnsafeDestination { path: expected });
    }
    if paths_overlap(src_canon, &expected) {
        return Err(Error::OverlappingPaths {
            src: src_canon.to_path_buf(),
            dest: expected,
        });
    }
    Ok(expected)
}

fn prepare_dest(dest: &Path, overwrite: bool, expected: &Path) -> Result<PathBuf, Error> {
    if let Ok(meta) = fs::symlink_metadata(dest) {
        if meta.file_type().is_symlink() {
            return Err(Error::UnsafeDestination {
                path: dest.to_path_buf(),
            });
        }
        if !overwrite {
            return Err(Error::DestExists {
                path: dest.to_path_buf(),
            });
        }
        if meta.is_dir() {
            fs::remove_dir_all(dest).map_err(|err| Error::io(dest, err))?;
        } else {
            fs::remove_file(dest).map_err(|err| Error::io(dest, err))?;
        }
    }
    fs::create_dir_all(dest).map_err(|err| Error::io(dest, err))?;
    let canon = dest.canonicalize().map_err(|err| Error::io(dest, err))?;
    if canon != expected {
        let _ = fs::remove_dir_all(dest);
        return Err(Error::UnsafeDestination { path: canon });
    }
    Ok(canon)
}

fn absolute_dest(dest: &Path) -> Result<PathBuf, Error> {
    if dest.is_absolute() {
        absolute_lexical(dest)
    } else {
        let cwd = env::current_dir()?
            .canonicalize()
            .map_err(|err| Error::Io {
                path: env::current_dir().ok(),
                source: err,
            })?;
        absolute_lexical(&cwd.join(dest))
    }
}

fn absolute_lexical(path: &Path) -> Result<PathBuf, Error> {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => out.push(prefix.as_os_str()),
            Component::RootDir => out.push(component.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(out.components().next_back(), Some(Component::Normal(_))) {
                    out.pop();
                }
            }
            Component::Normal(part) => out.push(part),
        }
    }
    Ok(out)
}

fn is_denied(path: &Path) -> bool {
    const DENY: &[&str] = &[
        "/", "/tmp", "/var", "/var/tmp", "/home", "/usr", "/etc", "/root", "/opt", "/bin", "/lib",
        "/lib64", "/proc", "/sys", "/dev", "/boot", "/run",
    ];
    DENY.iter().any(|denied| Path::new(denied) == path)
}

/// Directories the packager must not create a bundle inside, even as a child.
fn is_sensitive(path: &Path) -> bool {
    const ROOTS: &[&str] = &[
        "/etc", "/usr", "/bin", "/sbin", "/lib", "/lib64", "/proc", "/sys", "/dev", "/boot",
        "/root", "/run",
    ];
    ROOTS
        .iter()
        .any(|root| path == Path::new(root) || path.starts_with(root))
}

fn is_home(path: &Path) -> bool {
    let Some(home) = env::var_os("HOME") else {
        return false;
    };
    let home = PathBuf::from(home);
    if path == home {
        return true;
    }
    match home.canonicalize() {
        Ok(canon) => path == canon,
        Err(_) => false,
    }
}

fn paths_overlap(a: &Path, b: &Path) -> bool {
    a == b || a.starts_with(b) || b.starts_with(a)
}

fn copy_inside(
    src_root: &Path,
    dest_root: &Path,
    src_rel: &str,
    dest_rel: &str,
) -> Result<(), Error> {
    let from = resolve_inside(src_root, src_rel)?;
    let to = join_inside(dest_root, dest_rel)?;
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent).map_err(|err| Error::io(parent, err))?;
        let parent_canon = parent
            .canonicalize()
            .map_err(|err| Error::io(parent, err))?;
        if parent_canon != dest_root && !parent_canon.starts_with(dest_root) {
            return Err(Error::PathEscape {
                relative: dest_rel.to_string(),
            });
        }
    }
    fs::copy(&from, &to).map_err(|err| Error::io(&to, err))?;
    let copied = to.canonicalize().map_err(|err| Error::io(&to, err))?;
    if !copied.starts_with(dest_root) {
        let _ = fs::remove_file(&to);
        return Err(Error::PathEscape {
            relative: dest_rel.to_string(),
        });
    }
    Ok(())
}

fn join_inside(root: &Path, rel: &str) -> Result<PathBuf, Error> {
    let norm = normalize_rel(rel)?;
    let joined = root.join(&norm);
    if !joined.starts_with(root) {
        return Err(Error::PathEscape { relative: norm });
    }
    Ok(joined)
}

fn write_lines(path: &Path, lines: &[String]) -> Result<(), Error> {
    let mut file = fs::File::create(path).map_err(|err| Error::io(path, err))?;
    for line in lines {
        file.write_all(line.as_bytes())
            .map_err(|err| Error::io(path, err))?;
    }
    Ok(())
}

fn cleanup_dest(dest: &Path, keep: &HashSet<String>) -> Result<(), Error> {
    for entry in fs::read_dir(dest).map_err(|err| Error::io(dest, err))? {
        let entry = entry.map_err(|err| Error::io(dest, err))?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if keep.contains(name.as_ref()) {
            continue;
        }
        let file_type = entry
            .file_type()
            .map_err(|err| Error::io(&entry.path(), err))?;
        if file_type.is_symlink() || file_type.is_file() {
            fs::remove_file(entry.path()).map_err(|err| Error::io(&entry.path(), err))?;
        }
    }
    Ok(())
}

fn directory_size(root: &Path) -> Result<u64, Error> {
    let mut total = 0u64;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir).map_err(|err| Error::io(&dir, err))? {
            let entry = entry.map_err(|err| Error::io(&dir, err))?;
            let file_type = entry
                .file_type()
                .map_err(|err| Error::io(&entry.path(), err))?;
            if file_type.is_symlink() {
                let len = fs::symlink_metadata(entry.path())
                    .map_err(|err| Error::io(&entry.path(), err))?
                    .len();
                total = total.saturating_add(len);
            } else if file_type.is_dir() {
                stack.push(entry.path());
            } else if file_type.is_file() {
                let len = entry
                    .metadata()
                    .map_err(|err| Error::io(&entry.path(), err))?
                    .len();
                total = total.saturating_add(len);
            }
        }
    }
    Ok(total)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pdflatex_disables_shell_escape() {
        let args = pdflatex_args("main_with_href.tex");
        assert!(args.iter().any(|arg| arg == "-no-shell-escape"));
        assert!(args.iter().any(|arg| arg == "-interaction=nonstopmode"));
        assert!(args.iter().any(|arg| arg == "-halt-on-error"));
        assert_eq!(args.last().map(String::as_str), Some("main_with_href.tex"));
    }

    #[test]
    fn epstopdf_outfile_is_explicit() {
        let args = epstopdf_args("fig1.eps", "fig1.pdf");
        assert_eq!(
            args,
            vec!["--outfile=fig1.pdf".to_string(), "fig1.eps".to_string()]
        );
    }
}
